# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Decides what a release has to do, and talks to GitHub, the tap and App Store Connect.

docs/releasing.md explains the whole release. The jobs in release.yml run these:

  release.py info                  prints the version, the version for macOS and the build number
  release.py unpack ARCHIVE FOLDER takes what build.sh has built, and nothing else, out of ARCHIVE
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
import shutil
import subprocess
import sys
import tarfile
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
from typing import NamedTuple, Optional

ROOT = Path(__file__).resolve().parents[2]
REPOSITORY = "vlatkod/freight-commander"
TAP = "vlatkod/homebrew-tap"
CASK = "Casks/freight-commander.rb"
FORMULA = "Formula/freight-cli.rb"
SUMS = "SHA256SUMS"
# The names until 1.0.0. Homebrew leads people from there to the new ones.
RENAMES = {
    "cask_renames.json": {"ferry": "freight-commander"},
    "formula_renames.json": {"ferry-cli": "freight-cli"},
}
OLD_FILES = ["Casks/ferry.rb", "Formula/ferry-cli.rb"]
# The name of the job in release.yml. A test compares them.
PUBLISH_JOB = "Publish the GitHub Release"
# All that build.sh passes on. The names of resources can't begin with a dot.
UNSIGNED = re.compile(
    r"unsigned/(?:freight|(?:homebrew|app-store)/Freight Commander\.app/Contents/(?:Info\.plist|PkgInfo"
    r"|MacOS/Freight Commander|_CodeSignature/CodeResources|Resources(?:/[A-Za-z0-9_-][A-Za-z0-9_. -]*)+))"
)
PROGRAMS = {"unsigned/freight"} | {
    f"unsigned/{kind}/Freight Commander.app/Contents/MacOS/Freight Commander" for kind in ("homebrew", "app-store")
}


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
    return f"Freight-Commander-{version}.dmg"


def cli_name(version):
    return f"freight-cli-{version}.zip"


def apk_name(version):
    return f"Freight-Commander-{version}.apk"


# Decisions. They only look at what they are given, so that tests can try every case.


def check_versions(version, cargo, marketing):
    if cargo != str(version):
        raise Problem(f"The tag is for {version}, but Cargo.toml says {cargo}.")
    if marketing != version.marketing:
        raise Problem(
            f"The tag is for {version.marketing}, but macos/Config/Shared.xcconfig says {marketing}."
        )


def check_android(application_id, certificate):
    """Neither can ever be corrected for people who have installed the app."""
    if not re.fullmatch(r"[a-z][a-z0-9_]*(\.[a-z][a-z0-9_]*)+", application_id):
        raise Problem(f"The Android app can't have the ID {application_id!r}.")
    if application_id.startswith("org.example."):
        raise Problem("Set the real ID of the Android app in android/gradle.properties.")
    if not re.fullmatch(r"[0-9a-f]{64}", certificate):
        raise Problem("Set the checksum of the certificate in android/gradle.properties.")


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
    return f'''cask "freight-commander" do
  version "{version}"
  sha256 "{sha256}"

  url "https://github.com/{REPOSITORY}/releases/download/v#{{version}}/Freight-Commander-#{{version}}.dmg"
  name "Freight Commander"
  desc "Move files to and from Android devices over USB"
  homepage "https://vlatkod.github.io/freight-commander/"

  depends_on macos: :sonoma

  app "Freight Commander.app"

  zap trash: [
    "~/Library/Application Support/cc.alwayscompile.ferrycommander",
    "~/Library/Preferences/cc.alwayscompile.ferrycommander.plist",
    "~/Library/Saved Application State/cc.alwayscompile.ferrycommander.savedState",
  ]
end
'''


def render_formula(version, sha256):
    return f'''class FreightCli < Formula
  desc "Move files to and from Android devices in the terminal"
  homepage "https://vlatkod.github.io/freight-commander/"
  url "https://github.com/{REPOSITORY}/releases/download/v{version}/{cli_name(version)}"
  sha256 "{sha256}"
  license "MPL-2.0"

  depends_on macos: :sonoma

  def install
    bin.install "freight"
    # The old name, for one release. It says what it is called now.
    bin.install_symlink "freight" => "ferry"
    zsh_completion.install "completions/_freight"
    bash_completion.install "completions/freight.bash" => "freight"
    fish_completion.install "completions/freight.fish"
    man1.install Dir["man/*.1"]
    prefix.install "Licenses.txt"
  end

  test do
    assert_match version.to_s, shell_output("#{{bin}}/freight --version")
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


def poll(question, every, limit=None, sleep=time.sleep):
    """Asks until there is an answer, at most as often as the limit says.

    A connection can break for a moment. Only the sixth failure in a row counts.
    """
    failures = asked = 0
    while limit is None or asked < limit:
        try:
            answer = question()
        except Problem as problem:
            failures += 1
            if failures > 5:
                raise
            print(f"Trying again, because of this: {problem}")
        else:
            if answer:
                return answer
            failures = 0
        asked += 1
        sleep(every)
    return None


def check_commit(tag, github, commit):
    """A tag that was moved meanwhile would show other code than what was built."""
    if github.call(f"commits/refs/tags/{tag}")["sha"] != commit:
        raise Problem(f"{tag} was moved to another commit since this release began.")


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


def android_settings():
    """The ID of the Android app, and the checksum of its certificate."""
    text = (ROOT / "android/gradle.properties").read_text(encoding="utf-8")
    values = dict(re.findall(r"^freight\.(applicationId|certificate)=(.*)$", text, re.M))
    return values.get("applicationId", ""), values.get("certificate", "")


def release_notes(version):
    """What people read on the page of the release. A candidate can do without."""
    path = f"docs/release-notes/{version}.md"
    try:
        notes = (ROOT / path).read_text(encoding="utf-8").strip()
    except FileNotFoundError:
        notes = ""
    if not notes and version.stable:
        raise Problem(f"Write what is new for people in {path}, and tag the commit with it.")
    return notes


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


def unpack(archive, folder):
    """The archive comes from a job that runs code of other projects, so it can hold anything.

    Only expected names and ordinary files are taken. "tar" would also follow links and
    replace files elsewhere. What the files contain can't be trusted here either.
    """
    folder = Path(folder).resolve()
    if folder == ROOT or ROOT in folder.parents:
        raise Problem("The files of the build must stay out of the folder with the scripts.")
    folder.mkdir()
    found = set()
    with tarfile.open(archive, "r:gz") as tar:
        for member in tar:
            if member.isdir():
                continue
            if not member.isreg() or not UNSIGNED.fullmatch(member.name):
                raise Problem(f"The build passed on something unexpected: {member.name!r}")
            target = folder / member.name
            target.parent.mkdir(parents=True, exist_ok=True)
            # "x" refuses a second file with the same name, also in other letters.
            try:
                with target.open("xb") as file:
                    shutil.copyfileobj(tar.extractfile(member), file)
            except FileExistsError:
                raise Problem(f"The build passed on {member.name!r} twice.") from None
            target.chmod(0o755 if member.name in PROGRAMS else 0o644)
            found.add(member.name)
    if not PROGRAMS <= found:
        raise Problem(f"The build didn't pass on {', '.join(sorted(PROGRAMS - found))}.")


def check(tag, github):
    version = parse_tag(tag)
    check_versions(version, *project_versions())
    check_android(*android_settings())
    release_notes(version)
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
    names = [dmg_name(version), cli_name(version), apk_name(version)]
    check_commit(tag, github, commit)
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
            notes = release_notes(version)
            release = github.call("releases", "POST", {
                "tag_name": tag,
                "name": f"Freight Commander {version}",
                "draft": True,
                "prerelease": not version.stable,
                # Without a text, GitHub lists the pull requests.
                "body": notes,
                "generate_release_notes": not notes,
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

    def question():
        # Drafts are not found by their tag.
        if github.find(f"releases/tags/{tag}"):
            return "public"
        pages = github.call(
            f"actions/runs/{run_id}/attempts/{attempt}/jobs?per_page=100", pages=True
        )
        return "failed" if publish_job_failed([j for page in pages for j in page["jobs"]]) else None

    if poll(question, 30, sleep=sleep) == "failed":
        raise Problem("The release was not published, so the tap stays as it is.")
    print(f"{tag} is public.")


def tap(tag, github, tap_github, commit, fetch=download):
    version = parse_tag(tag)
    if not is_newest_stable(version, github.releases()):
        print(f"{tag} is not the newest stable version, so the tap stays as it is.")
        return
    dmg, cli = dmg_name(version), cli_name(version)
    sums = public_checksums(tag, [dmg, cli], fetch)
    check_commit(tag, github, commit)
    said = {"write": "updated", "keep": "up to date already", "newer": "newer already"}
    for path, text in [
        (CASK, render_cask(version, sums[dmg])),
        (FORMULA, render_formula(version, sums[cli])),
    ]:
        there, current = tap_file(tap_github, path)
        step = tap_step(current, text, version)
        if step == "write":
            write_tap_file(tap_github, path, text, there, f"{Path(path).stem} {version}")
        print(f"{path} is {said[step]}.")
    # Only now, because these lead to the files above.
    for path, names in RENAMES.items():
        there, current = tap_file(tap_github, path)
        old = json.loads(current) if current else {}
        text = json.dumps({**old, **names}, indent=2) + "\n"
        if any(old.get(name) != new for name, new in names.items()):
            write_tap_file(tap_github, path, text, there, f"Lead to the new names in {path}")
            print(f"{path} is updated.")
    for path in OLD_FILES:
        there, _ = tap_file(tap_github, path)
        if there:
            body = {"message": f"{Path(path).stem} has a new name", "sha": there["sha"]}
            tap_github.call(f"contents/{path}", "DELETE", body)
            print(f"{path} is removed.")


def tap_file(github, path):
    there = github.find(f"contents/{path}")
    return there, base64.b64decode(there["content"]).decode() if there else None


def write_tap_file(github, path, text, there, message):
    body = {"message": message, "content": base64.b64encode(text.encode()).decode()}
    if there:
        # GitHub refuses the change if the file is another one by now.
        body["sha"] = there["sha"]
    github.call(f"contents/{path}", "PUT", body)


def app_store_get(token, path, **filters):
    url = f"https://api.appstoreconnect.apple.com/v1/{path}?{urllib.parse.urlencode(filters)}"
    request = urllib.request.Request(url, headers={"Authorization": f"Bearer {token}"})
    try:
        with urllib.request.urlopen(request, timeout=60) as response:
            return json.load(response)["data"]
    except urllib.error.HTTPError as error:
        raise Problem(f"App Store Connect refused {path}: {error.code} {error.read().decode()}")
    except (urllib.error.URLError, TimeoutError, ConnectionError) as error:
        raise Problem(f"App Store Connect doesn't answer: {error}") from error


def bundle_identifier():
    settings = (ROOT / "macos/Config/Shared.xcconfig").read_text()
    return re.search(r"^PRODUCT_BUNDLE_IDENTIFIER = (\S+)$", settings, re.M)[1]


def build_states(marketing, build):
    """The ID of the app, and what App Store Connect says about its builds with this number."""
    # Lasts 20 minutes at most, so each question gets a new one.
    output = altool("--generate-jwt")
    token = re.search(r"eyJ[\w-]+\.[\w-]+\.[\w-]+", output.stdout + output.stderr)
    if not token:
        raise Problem("altool made no token for App Store Connect. Check the key and its two IDs.")
    bundle = bundle_identifier()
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
    return apps[0]["id"], [found["attributes"]["processingState"] for found in builds]


def altool(*arguments):
    # It finds the key by its ID in the folder API_PRIVATE_KEYS_DIR.
    return subprocess.run(
        ["xcrun", "altool", *arguments, "--api-key", os.environ["APP_STORE_CONNECT_KEY_ID"],
         "--api-issuer", os.environ["APP_STORE_CONNECT_ISSUER_ID"]],
        capture_output=True, text=True,
    )  # fmt: skip


def upload(package, version, build, states=build_states, tool=altool, sleep=time.sleep):
    app, there = states(version.marketing, build)
    if build_step(there) == "keep":
        print(f"App Store Connect has {version.marketing} ({build}) already.")
        return
    result = tool(
        "--upload-package", package, "--platform", "macos", "--apple-id", app,
        "--bundle-id", bundle_identifier(), "--bundle-version", build,
        "--bundle-short-version-string", version.marketing,
    )  # fmt: skip
    print(result.stdout, result.stderr, sep="\n")
    failed = result.returncode != 0
    # Only the list proves that the build has arrived. That takes a few minutes. After a
    # failure it is asked once, because the answer to a good upload can get lost.
    there = poll(lambda: states(version.marketing, build)[1], 60, 1 if failed else 30, sleep)
    # altool was seen to end without an error although Apple had refused the file. Its
    # warnings mention errors too, so the text only decides what to say.
    failed = failed or re.search(
        r"\bERROR\b|failed to upload|upload failed", result.stdout + result.stderr, re.I
    )
    if there:
        build_step(there)
        print(f"Uploaded {version.marketing} ({build}). Submit it for review by hand.")
    elif failed:
        raise Problem(
            "The upload failed. If Apple says that the build number is used, the build has arrived "
            "but isn't listed yet: wait half an hour and run this job again."
        )
    else:
        raise Problem(
            "altool reported no error, but App Store Connect doesn't list the build after half an "
            "hour. Look for an email from Apple, then run this job again. That is safe."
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
    if command == "unpack" and len(rest) == 2:
        return unpack(*rest)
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
        return tap(tag, github, GitHub(TAP, env["HOMEBREW_TAP_TOKEN"]), env["GITHUB_SHA"])
    if command == "upload" and len(rest) == 1:
        version = parse_tag(tag)
        if not is_newest_stable(version, github.releases()):
            print(f"{tag} is not the newest stable version, so it isn't uploaded.")
            return None
        check_commit(tag, github, env["GITHUB_SHA"])
        return upload(rest[0], version, build_number())
    raise Problem(__doc__)


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except Problem as problem:
        print(f"error: {problem}", file=sys.stderr)
        sys.exit(1)
