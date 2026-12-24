# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Decides what a release has to do, and talks to GitHub, the tap and App Store Connect.

docs/releasing.md explains the whole release. The jobs in release.yml run these:

  release.py info                  prints the version, the version for macOS and the build number
  release.py check                 stops unless the tag may be released
  release.py publish DIRECTORY     publishes the downloads as a GitHub Release
  release.py wait                  waits until the release is public
  release.py tap                   checks the public downloads, then updates cask and formula
  release.py upload PACKAGE        uploads to App Store Connect
  release.py render DIRECTORY      only writes cask and formula, for the dry run

Every command can be run again after a failure. It looks at what is there already, and
never replaces anything that is public.

The commands for GitHub need TAG, GITHUB_REPOSITORY and GH_TOKEN in the environment.
Standard library only, as in check_site_links.py. It has to run with Python 3.9.
"""

import base64
import hashlib
import json
import os
import re
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
from typing import NamedTuple, Optional

ROOT = Path(__file__).resolve().parents[2]
REPOSITORY = "vlatkod/tether-commander"
TAP = "vlatkod/homebrew-tap"
CASK = "Casks/tether.rb"
FORMULA = "Formula/tether-cli.rb"
SUMS = "SHA256SUMS"
# The name of the job in release.yml. A test compares them.
PUBLISH_JOB = "Publish the GitHub Release"


class Problem(Exception):
    """Something a person has to know. The message says what to do."""


class Version(NamedTuple):
    """Of a tag. Stable versions have no suffix."""

    numbers: tuple
    suffix: str

    @property
    def stable(self):
        return not self.suffix

    @property
    def marketing(self):
        """For macOS, which allows only numbers."""
        return ".".join(map(str, self.numbers))

    def __str__(self):
        return self.marketing + self.suffix


# [0-9] and not \d, which also matches the digits of other scripts.
VERSION = re.compile(
    r"v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-(?:alpha|beta|rc)\.(?:0|[1-9][0-9]*))?"
)


def parse_tag(tag) -> Version:
    match = VERSION.fullmatch(tag)
    if not match:
        raise Problem(f"The tag {tag!r} is not like v1.2.3 or v1.2.3-rc.1.")
    return Version(tuple(int(match[i]) for i in (1, 2, 3)), match[4] or "")


def dmg_name(version):
    return f"Tether-{version}.dmg"


def cli_name(version):
    return f"tether-cli-{version}.zip"


# Decisions. They only look at what they are given, so that tests can try every case.


def check_versions(version, cargo, marketing):
    if cargo != str(version):
        raise Problem(f"The tag is for {version}, but Cargo.toml says {cargo}.")
    if marketing != version.marketing:
        raise Problem(
            f"The tag is for {version.marketing}, but macos/Config/Shared.xcconfig says {marketing}."
        )


def check_environment(environment, policies):
    """GitHub makes a missing environment by itself, without any protection."""
    rules = {rule["type"] for rule in environment.get("protection_rules", [])}
    if "required_reviewers" not in rules:
        raise Problem('The environment "release" must need the approval of a person.')
    if not policies or any(
        policy.get("type") != "tag" or not policy["name"].startswith("v") for policy in policies
    ):
        raise Problem('The environment "release" must be limited to tags that begin with "v".')


def is_newest_stable(version, releases):
    """Whether no public stable release is newer. Unknown tags don't count."""
    if not version.stable:
        return False
    for release in releases:
        if release["draft"] or release["prerelease"]:
            continue
        try:
            other = parse_tag(release["tag_name"])
        except Problem:
            continue
        if other.stable and other.numbers > version.numbers:
            return False
    return True


def release_step(tag, names, releases):
    """What to do with the GitHub Release: ("create", None), ("resume", it) or ("keep", it)."""
    same = [release for release in releases if release["tag_name"] == tag]
    if not same:
        return "create", None
    if len(same) > 1:
        raise Problem(f"There are {len(same)} releases or drafts for {tag}. Delete the wrong ones.")
    release = same[0]
    if release["draft"]:
        return "resume", release
    missing = set(names) - {asset["name"] for asset in release["assets"]}
    if missing:
        raise Problem(
            f"{tag} is public already, but without {', '.join(sorted(missing))}. Nothing public is "
            "changed. Release a new version instead."
        )
    return "keep", release


def tap_step(current: Optional[str], new, version):
    """What to do with a file in the tap: "write", "keep" or "newer"."""
    if current is None:
        return "write"
    if current == new:
        return "keep"
    match = re.search(r'^\s*version "([^"]+)"|/releases/download/v([^/"#]+)/', current, re.MULTILINE)
    if not match:
        raise Problem("The file in the tap has no version that this script can read. Look at it.")
    there = parse_tag("v" + (match[1] or match[2]))
    # A stable version never gives way to an older one, also if an old release is run again.
    return "newer" if there.numbers > version.numbers else "write"


def build_step(states):
    """What to do with a build number that App Store Connect knows with these states."""
    if not states:
        return "upload"
    if any(state in ("PROCESSING", "VALID") for state in states):
        return "keep"
    raise Problem(
        f"App Store Connect has refused this build ({', '.join(states)}), and its number is used "
        "up. Read the email from Apple, correct the problem and release a new version."
    )


def publish_job_failed(jobs):
    return any(
        job["name"] == PUBLISH_JOB
        and job["status"] == "completed"
        and job["conclusion"] != "success"
        for job in jobs
    )


def render_cask(version, sha256):
    return f'''cask "tether" do
  version "{version}"
  sha256 "{sha256}"

  url "https://github.com/{REPOSITORY}/releases/download/v#{{version}}/Tether-#{{version}}.dmg"
  name "Tether"
  desc "Move files to and from Android devices over USB"
  homepage "https://vlatkod.github.io/tether-commander/"

  depends_on macos: :sonoma

  app "Tether.app"

  zap trash: [
    "~/Library/Preferences/io.github.vlatkod.tether.plist",
    "~/Library/Saved Application State/io.github.vlatkod.tether.savedState",
  ]
end
'''


def render_formula(version, sha256):
    return f'''class TetherCli < Formula
  desc "Move files to and from Android devices in the terminal"
  homepage "https://vlatkod.github.io/tether-commander/"
  url "https://github.com/{REPOSITORY}/releases/download/v{version}/{cli_name(version)}"
  sha256 "{sha256}"
  license "MPL-2.0"

  depends_on macos: :sonoma

  def install
    bin.install "tether"
  end

  test do
    assert_match version.to_s, shell_output("#{{bin}}/tether --version")
  end
end
'''


# The outside world.


def run(*command, env=None, data=None):
    result = subprocess.run(command, cwd=ROOT, env=env, input=data, capture_output=True, text=True)
    if result.returncode != 0:
        raise Problem(f"{' '.join(command[:3])} failed: {result.stderr.strip()}")
    return result.stdout


def git(*arguments):
    return run("git", *arguments).strip()


class GitHub:
    """Calls the API with gh, which takes the token from the environment."""

    def __init__(self, repository, token):
        self.repository = repository
        self.env = {**os.environ, "GH_TOKEN": token}

    def call(self, path, method="GET", body=None, pages=False):
        command = ["gh", "api", f"repos/{self.repository}/{path}", "--method", method]
        if body is not None:
            command += ["--input", "-"]
        if pages:
            command += ["--paginate", "--slurp"]
        output = run(*command, env=self.env, data=None if body is None else json.dumps(body))
        return json.loads(output) if output.strip() else None

    def find(self, path):
        """None if it doesn't exist."""
        try:
            return self.call(path)
        except Problem as problem:
            if "(HTTP 404)" in str(problem):
                return None
            raise

    def releases(self):
        """Drafts are only in there if the token may write."""
        pages = self.call("releases?per_page=100", pages=True)
        return [release for page in pages for release in page]

    def attach(self, tag, files):
        run("gh", "release", "upload", tag, *map(str, files), "--clobber",
            "--repo", self.repository, env=self.env)  # fmt: skip


def download(url):
    """As anybody could, without a token."""
    for attempt in range(5):
        try:
            with urllib.request.urlopen(url, timeout=60) as response:
                return response.read()
        except (urllib.error.URLError, TimeoutError, ConnectionError) as error:
            if attempt == 4:
                raise Problem(f"{url} can't be downloaded: {error}") from error
            time.sleep(10)


def public_checksums(tag, names, fetch=download):
    """The checksums of the public downloads, once they match the published list."""
    base = f"https://github.com/{REPOSITORY}/releases/download/{tag}/"
    listed = {}
    for line in fetch(base + SUMS).decode().splitlines():
        checksum, _, name = line.partition("  ")
        listed[name] = checksum
    result = {}
    for name in names:
        result[name] = hashlib.sha256(fetch(base + name)).hexdigest()
        if listed.get(name) != result[name]:
            raise Problem(f"The public {name} doesn't match its checksum in {SUMS}.")
        print(f"The public {name} is right: {result[name]}")
    return result


def project_versions():
    cargo = re.search(
        r'^\[workspace\.package\]\nversion = "([^"]+)"$', (ROOT / "Cargo.toml").read_text(), re.M
    )
    marketing = re.search(
        r"^MARKETING_VERSION = (\S+)$", (ROOT / "macos/Config/Shared.xcconfig").read_text(), re.M
    )
    if not cargo or not marketing:
        raise Problem("The version in Cargo.toml or Shared.xcconfig can't be found.")
    return cargo[1], marketing[1]


def build_number():
    """The number of commits, which only grows on main. The same commit always gets the same."""
    if git("rev-parse", "--is-shallow-repository") != "false":
        raise Problem("This clone doesn't have all commits, so they can't be counted.")
    return git("rev-list", "--count", "HEAD")


# The commands.


def info():
    cargo, marketing = project_versions()
    version = parse_tag("v" + cargo)
    check_versions(version, cargo, marketing)
    print(version, version.marketing, build_number())


def check(tag, github):
    version = parse_tag(tag)
    check_versions(version, *project_versions())
    head = git("rev-parse", "HEAD")
    if git("rev-parse", f"refs/tags/{tag}^{{commit}}") != head:
        raise Problem(f"{tag} is not the commit that is checked out.")
    ancestor = subprocess.run(
        ["git", "merge-base", "--is-ancestor", head, "refs/remotes/origin/main"], cwd=ROOT
    )
    if ancestor.returncode != 0:
        raise Problem(f"{tag} is not on main. Only commits on main are released.")
    check_environment(
        github.find("environments/release") or {},
        (github.find("environments/release/deployment-branch-policies") or {}).get(
            "branch_policies"
        ),
    )
    print(f"{tag} may be released, as build {build_number()}.")


def publish(tag, directory, github, commit, fetch=download):
    version = parse_tag(tag)
    names = [dmg_name(version), cli_name(version)]
    # A tag that was moved meanwhile would show other code than what was built.
    if github.call(f"commits/tags/{tag}")["sha"] != commit:
        raise Problem(f"{tag} was moved to another commit since this release began.")
    releases = github.releases()
    step, release = release_step(tag, [*names, SUMS], releases)
    newest = is_newest_stable(version, releases)
    if step == "keep":
        print(f"{tag} is public already. Its files stay as they are.")
        if newest:
            github.call(f"releases/{release['id']}", "PATCH", {"make_latest": "true"})
    else:
        folder = Path(directory).resolve()
        files = [folder / name for name in names]
        sums = folder / SUMS
        sums.write_text(
            "".join(f"{hashlib.sha256(f.read_bytes()).hexdigest()}  {f.name}\n" for f in files)
        )
        if step == "create":
            release = github.call("releases", "POST", {
                "tag_name": tag,
                "name": f"Tether {version}",
                "draft": True,
                "prerelease": not version.stable,
                "generate_release_notes": True,
            })  # fmt: skip
        # Nobody can see a draft. So the files appear all at once, or not at all.
        github.attach(tag, [*files, sums])
        github.call(f"releases/{release['id']}", "PATCH", {
            "draft": False,
            "prerelease": not version.stable,
            "make_latest": "true" if newest else "false",
        })  # fmt: skip
        print(f"{tag} is public now{', as the latest version' if newest else ''}.")
    public_checksums(tag, names, fetch)


def wait(tag, github, run_id, attempt, sleep=time.sleep):
    """Until the release is public. The job limits the time.

    This job is approved together with those that sign. If it started after them, the owner
    would have to approve a second time.
    """
    while True:
        # Drafts are not found by their tag.
        if github.find(f"releases/tags/{tag}"):
            print(f"{tag} is public.")
            return
        pages = github.call(
            f"actions/runs/{run_id}/attempts/{attempt}/jobs?per_page=100", pages=True
        )
        if publish_job_failed([job for page in pages for job in page["jobs"]]):
            raise Problem("The release was not published, so the tap stays as it is.")
        sleep(30)


def tap(tag, github, tap_github, fetch=download):
    version = parse_tag(tag)
    if not is_newest_stable(version, github.releases()):
        print(f"{tag} is not the newest stable version, so the tap stays as it is.")
        return
    dmg, cli = dmg_name(version), cli_name(version)
    sums = public_checksums(tag, [dmg, cli], fetch)
    for path, text in [
        (CASK, render_cask(version, sums[dmg])),
        (FORMULA, render_formula(version, sums[cli])),
    ]:
        there = tap_github.find(f"contents/{path}")
        current = base64.b64decode(there["content"]).decode() if there else None
        step = tap_step(current, text, version)
        if step == "write":
            body = {
                "message": f"{Path(path).stem} {version}",
                "content": base64.b64encode(text.encode()).decode(),
            }
            if there:
                # GitHub refuses the change if the file is another one by now.
                body["sha"] = there["sha"]
            tap_github.call(f"contents/{path}", "PUT", body)
        said = {"write": "updated", "keep": "up to date already", "newer": "newer already"}
        print(f"{path} is {said[step]}.")


def app_store_get(token, path, **filters):
    url = f"https://api.appstoreconnect.apple.com/v1/{path}?{urllib.parse.urlencode(filters)}"
    request = urllib.request.Request(url, headers={"Authorization": f"Bearer {token}"})
    try:
        with urllib.request.urlopen(request, timeout=60) as response:
            return json.load(response)["data"]
    except urllib.error.HTTPError as error:
        raise Problem(f"App Store Connect refused {path}: {error.code} {error.read().decode()}")


def build_states(marketing, build):
    # Lasts 20 minutes at most, so each question gets a new one.
    output = altool("--generate-jwt")
    token = re.search(r"eyJ[\w-]+\.[\w-]+\.[\w-]+", output.stdout + output.stderr)
    if not token:
        raise Problem("altool made no token for App Store Connect. Check the key and its two IDs.")
    settings = (ROOT / "macos/Config/Shared.xcconfig").read_text()
    bundle = re.search(r"^PRODUCT_BUNDLE_IDENTIFIER = (\S+)$", settings, re.M)[1]
    apps = app_store_get(token[0], "apps", **{"filter[bundleId]": bundle})
    # Apple's filter also finds longer names that begin the same.
    apps = [app for app in apps if app["attributes"]["bundleId"] == bundle]
    if not apps:
        raise Problem(f"App Store Connect has no app {bundle}. See docs/releasing.md.")
    builds = app_store_get(token[0], "builds", **{
        "filter[app]": apps[0]["id"],
        "filter[version]": build,
        "filter[preReleaseVersion.version]": marketing,
        "filter[preReleaseVersion.platform]": "MAC_OS",
    })  # fmt: skip
    return [found["attributes"]["processingState"] for found in builds]


def altool(*arguments):
    # It finds the key by its ID in the folder API_PRIVATE_KEYS_DIR.
    return subprocess.run(
        ["xcrun", "altool", *arguments, "--api-key", os.environ["APP_STORE_CONNECT_KEY_ID"],
         "--api-issuer", os.environ["APP_STORE_CONNECT_ISSUER_ID"]],
        capture_output=True, text=True,
    )  # fmt: skip


def upload(package, version, build, states=build_states, tool=altool):
    if build_step(states(version.marketing, build)) == "keep":
        print(f"App Store Connect has {version.marketing} ({build}) already.")
        return
    result = tool("--upload-app", "-f", package, "-t", "macos")
    print(result.stdout, result.stderr, sep="\n")
    if result.returncode == 0:
        print(f"Uploaded {version.marketing} ({build}). Submit it for review by hand.")
    # The upload can have arrived although the answer got lost.
    elif build_step(states(version.marketing, build)) == "upload":
        raise Problem(
            "The upload failed. If Apple says that the build number is used, the build has arrived "
            "but isn't listed yet: wait half an hour and run this job again."
        )


def render(directory):
    version = parse_tag("v" + project_versions()[0])
    for path, text in [
        (CASK, render_cask), (FORMULA, render_formula)
    ]:  # fmt: skip
        name = dmg_name(version) if path == CASK else cli_name(version)
        file = Path(directory) / name
        target = Path(directory) / Path(path).name
        target.write_text(text(version, hashlib.sha256(file.read_bytes()).hexdigest()))
        print(target)


def main(arguments):
    env = os.environ
    command, *rest = arguments or [""]
    if command == "info" and not rest:
        return info()
    if command == "render" and len(rest) == 1:
        return render(rest[0])
    if command not in ("check", "publish", "wait", "tap", "upload"):
        raise Problem(__doc__)
    if env["GITHUB_REPOSITORY"] != REPOSITORY:
        raise Problem(f"Only {REPOSITORY} makes releases. A fork needs its own names and keys.")
    tag, github = env["TAG"], GitHub(REPOSITORY, env["GH_TOKEN"])
    if command == "check" and not rest:
        return check(tag, github)
    if command == "publish" and len(rest) == 1:
        return publish(tag, rest[0], github, env["GITHUB_SHA"])
    if command == "wait" and not rest:
        return wait(tag, github, env["GITHUB_RUN_ID"], env["GITHUB_RUN_ATTEMPT"])
    if command == "tap" and not rest:
        return tap(tag, github, GitHub(TAP, env["HOMEBREW_TAP_TOKEN"]))
    if command == "upload" and len(rest) == 1:
        version = parse_tag(tag)
        if not is_newest_stable(version, github.releases()):
            print(f"{tag} is not the newest stable version, so it isn't uploaded.")
            return None
        return upload(rest[0], version, build_number())
    raise Problem(__doc__)


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except Problem as problem:
        print(f"error: {problem}", file=sys.stderr)
        sys.exit(1)
