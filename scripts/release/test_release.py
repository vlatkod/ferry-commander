# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Tests what release.py decides, and that package.sh leaves no keys behind.

Usage: python3 -I scripts/release/test_release.py

Nothing here reaches the network, a keychain or Apple: GitHub is a class with a few lists,
and the programs that package.sh calls are small scripts.
"""

import base64
import contextlib
import hashlib
import io
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
import release  # noqa: E402
from release import Problem, parse_tag  # noqa: E402

DMG, CLI = b"disk image", b"terminal app"
NAMES = ["Tether-1.2.3.dmg", "tether-cli-1.2.3.zip", "SHA256SUMS"]


def public(tag, draft=False, prerelease=False, names=NAMES, number=1):
    return {"id": number, "tag_name": tag, "draft": draft, "prerelease": prerelease,
            "assets": [{"name": name} for name in names]}  # fmt: skip


class FakeGitHub:
    """Holds releases and files, and notes what was changed."""

    def __init__(self, releases=(), files=None, commit="c1"):
        self.all, self.files, self.commit = list(releases), dict(files or {}), commit
        self.changes, self.jobs, self.attached = [], [], {}
        self.broken = None

    def releases(self):
        return self.all

    def call(self, path, method="GET", body=None, pages=False):
        if path.startswith("commits/tags/"):
            return {"sha": self.commit}
        if path.startswith("actions/runs/"):
            return [{"jobs": self.jobs}]
        self.changes.append((method, path, body))
        if method == self.broken:
            raise Problem("the connection broke")
        if method == "POST":
            self.all.append({**public(body["tag_name"], draft=True, names=[], number=9), **body})
            return self.all[-1]
        if method == "PATCH":
            found = next(r for r in self.all if path == f"releases/{r['id']}")
            found.update(body)
        if method == "PUT":
            self.files[path] = body["content"]
        return None

    def find(self, path):
        if path.startswith("contents/"):
            content = self.files.get(path)
            return content and {"content": content, "sha": "s1"}
        tag = path.rsplit("/", 1)[1]
        return next((r for r in self.all if r["tag_name"] == tag and not r["draft"]), None)

    def attach(self, tag, files):
        if self.broken == "attach":
            raise Problem("the connection broke")
        self.attached = {Path(file).name: Path(file).read_bytes() for file in files}
        found = next(r for r in self.all if r["tag_name"] == tag)
        found["assets"] = [{"name": name} for name in self.attached]

    def fetch(self, url):
        assert url.startswith("https://github.com/vlatkod/tether-commander/releases/download/")
        return self.attached[url.rsplit("/", 1)[1]]


class Quiet(unittest.TestCase):
    def setUp(self):
        self.output = io.StringIO()
        redirect = contextlib.redirect_stdout(self.output)
        redirect.__enter__()
        self.addCleanup(redirect.__exit__, None, None, None)


class Tags(Quiet):
    def test_good_tags(self):
        self.assertEqual(str(parse_tag("v1.20.3")), "1.20.3")
        candidate = parse_tag("v1.2.3-rc.1")
        self.assertEqual((str(candidate), candidate.marketing, candidate.stable),
                         ("1.2.3-rc.1", "1.2.3", False))  # fmt: skip

    def test_bad_tags(self):
        for tag in ["", "1.2.3", "v1.2", "v1.2.3.4", "v01.2.3", "v1.2.3-", "v1.2.3-test", "v1.2.3\n",
                    "v1.2.3-rc.01", "v1.2.3+1", "v1.2.3;ls", "v$(id).1.1", "v١.2.3", "V1.2.3"]:  # fmt: skip
            with self.subTest(tag), self.assertRaises(Problem):
                parse_tag(tag)

    def test_versions_of_the_project(self):
        release.check_versions(parse_tag("v1.2.3"), "1.2.3", "1.2.3")
        release.check_versions(parse_tag("v1.2.3-rc.1"), "1.2.3-rc.1", "1.2.3")
        for tag, cargo, marketing in [
            ("v1.2.4", "1.2.3", "1.2.4"),
            ("v1.2.4", "1.2.4", "1.2.3"),
            ("v1.2.3", "1.2.3-rc.1", "1.2.3"),
            ("v1.2.3-rc.2", "1.2.3-rc.1", "1.2.3"),
        ]:
            with self.subTest(tag), self.assertRaises(Problem):
                release.check_versions(parse_tag(tag), cargo, marketing)

    def test_newest_stable(self):
        def newest(tag, *releases):
            return release.is_newest_stable(parse_tag(tag), releases)

        self.assertTrue(newest("v1.0.0"))
        # As numbers, not as text.
        self.assertTrue(newest("v1.10.0", public("v1.9.9"), public("v1.2.0")))
        self.assertFalse(newest("v1.9.9", public("v1.10.0")))
        self.assertFalse(newest("v1.0.1", public("v1.1.0"), public("v1.0.0")))
        # Run again.
        self.assertTrue(newest("v1.1.0", public("v1.1.0")))
        self.assertFalse(newest("v2.0.0-rc.1", public("v1.0.0")))
        # None of these is a newer stable version.
        self.assertTrue(newest("v1.0.0", public("v2.0.0", draft=True), public("nightly-9"),
                               public("v2.0.0", prerelease=True), public("v2.0.0-rc.1")))  # fmt: skip


class Checks(Quiet):
    def setUp(self):
        super().setUp()
        self.folder = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.folder)
        (self.folder / "macos/Config").mkdir(parents=True)
        (self.folder / "Cargo.toml").write_text('[workspace.package]\nversion = "1.2.3"\n')
        (self.folder / "macos/Config/Shared.xcconfig").write_text("MARKETING_VERSION = 1.2.3\n")
        patch = mock.patch.object(release, "ROOT", self.folder)
        patch.start()
        self.addCleanup(patch.stop)
        for command in (["init", "-q"], ["add", "."], ["commit", "-qm", "1"],
                        ["update-ref", "refs/remotes/origin/main", "HEAD"], ["tag", "v1.2.3"]):  # fmt: skip
            self.git(*command)
        self.environment = {"protection_rules": [{"type": "required_reviewers"}]}
        self.policies = [{"name": "v*", "type": "tag"}]
        self.github = SimpleNamespace(find=lambda path: {"branch_policies": self.policies}
                                      if path.endswith("policies") else self.environment)  # fmt: skip

    def git(self, *arguments):
        subprocess.run(
            ["git", "-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false",
             "-c", "tag.gpgsign=false", "-c", "core.hooksPath=/dev/null", *arguments],
            cwd=self.folder, check=True, capture_output=True,
        )  # fmt: skip

    def refuses(self, text, tag="v1.2.3"):
        with self.assertRaisesRegex(Problem, text):
            release.check(tag, self.github)

    def test_accepts_a_tag_on_main(self):
        release.check("v1.2.3", self.github)
        self.assertIn("as build 1", self.output.getvalue())

    def test_refuses_a_commit_that_is_not_on_main(self):
        self.git("commit", "-q", "--allow-empty", "-m", "2")
        self.git("tag", "-f", "v1.2.3")
        self.refuses("not on main")

    def test_accepts_a_tag_with_a_message_and_newer_commits_on_main(self):
        self.git("tag", "-f", "-a", "-m", "x", "v1.2.3")
        self.git("commit", "-q", "--allow-empty", "-m", "2")
        self.git("update-ref", "refs/remotes/origin/main", "HEAD")
        self.refuses("not the commit that is checked out")
        self.git("checkout", "-q", "v1.2.3")
        release.check("v1.2.3", self.github)

    def test_refuses_another_version(self):
        self.git("tag", "v1.2.4")
        self.refuses("Cargo.toml says 1.2.3", "v1.2.4")

    def test_refuses_a_clone_without_all_commits(self):
        self.git("commit", "-q", "--allow-empty", "-m", "2")
        clone = self.folder / "clone"
        self.git("clone", "-q", "--depth", "1", f"file://{self.folder}", str(clone))
        with mock.patch.object(release, "ROOT", clone), self.assertRaisesRegex(Problem, "counted"):
            release.build_number()

    def test_refuses_an_environment_without_protection(self):
        self.environment = None
        self.refuses("approval")
        self.environment = {"protection_rules": [{"type": "branch_policy"}]}
        self.refuses("approval")
        self.environment = {"protection_rules": [{"type": "required_reviewers"}]}
        for self.policies in ([], [{"name": "v*", "type": "branch"}], [{"name": "*", "type": "tag"}],
                              [{"name": "v*", "type": "tag"}, {"name": "main", "type": "branch"}]):  # fmt: skip
            with self.subTest(policies=self.policies):
                self.refuses("limited to tags")


class Publishing(Quiet):
    def setUp(self):
        super().setUp()
        self.folder = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.folder)
        self.build(DMG)

    def build(self, dmg):
        (self.folder / NAMES[0]).write_bytes(dmg)
        (self.folder / NAMES[1]).write_bytes(CLI)

    def publish(self, github, tag="v1.2.3"):
        release.publish(tag, self.folder, github, "c1", github.fetch)

    def test_first_run(self):
        github = FakeGitHub([public("v1.2.2")])
        self.publish(github)
        self.assertEqual([change[0] for change in github.changes], ["POST", "PATCH"])
        # It is a draft until all files are there.
        self.assertTrue(github.changes[0][2]["draft"])
        self.assertEqual(github.changes[1][2],
                         {"draft": False, "prerelease": False, "make_latest": "true"})  # fmt: skip
        self.assertEqual(sorted(github.attached), sorted(NAMES))
        self.assertIn(hashlib.sha256(DMG).hexdigest().encode(), github.attached["SHA256SUMS"])

    def test_older_versions_and_candidates_are_not_the_latest(self):
        github = FakeGitHub([public("v1.3.0")])
        self.publish(github)
        self.assertEqual(github.changes[1][2]["make_latest"], "false")

        for name in list(self.folder.iterdir()):
            name.rename(self.folder / name.name.replace("1.2.3", "1.2.3-rc.1"))
        github = FakeGitHub()
        self.publish(github, "v1.2.3-rc.1")
        self.assertEqual(github.changes[1][2],
                         {"draft": False, "prerelease": True, "make_latest": "false"})  # fmt: skip

    def test_again_after_it_broke_at_each_step(self):
        for broken in ("POST", "attach", "PATCH"):
            with self.subTest(broken):
                github = FakeGitHub()
                github.broken = broken
                with self.assertRaises(Problem):
                    self.publish(github)
                self.assertFalse([r for r in github.all if not r["draft"]])
                github.broken = None
                self.publish(github)
                self.assertEqual([r["draft"] for r in github.all], [False])

    def test_again_after_it_was_published(self):
        github = FakeGitHub()
        self.publish(github)
        before = github.attached
        # Signing again gives other files, because signatures contain the time.
        self.build(b"signed again")
        self.publish(github)
        self.assertEqual(github.attached, before)
        self.assertEqual(github.changes[-1][2], {"make_latest": "true"})
        # Meanwhile a newer version came out.
        github.all.append(public("v1.3.0", number=2))
        count = len(github.changes)
        self.publish(github)
        self.assertEqual(len(github.changes), count)

    def test_refuses(self):
        for text, github in [
            ("without SHA256SUMS", FakeGitHub([public("v1.2.3", names=NAMES[:2])])),
            ("2 releases or drafts", FakeGitHub([public("v1.2.3", draft=True), public("v1.2.3")])),
            ("moved to another commit", FakeGitHub(commit="c2")),
        ]:
            with self.subTest(text), self.assertRaisesRegex(Problem, text):
                self.publish(github)
            self.assertEqual(github.changes, [])

    def test_a_broken_public_download_is_noticed(self):
        github = FakeGitHub()
        with self.assertRaisesRegex(Problem, "doesn't match"):
            release.publish("v1.2.3", self.folder, github, "c1",
                            lambda url: github.fetch(url)[:-1])  # fmt: skip


class Waiting(Quiet):
    def test_until_it_is_public(self):
        github, waited = FakeGitHub([public("v1.2.3", draft=True)]), []
        github.jobs = [{"name": release.PUBLISH_JOB, "status": "queued", "conclusion": None}]

        def sleep(seconds):
            waited.append(seconds)
            github.all[0]["draft"] = len(waited) < 3

        release.wait("v1.2.3", github, 1, 1, sleep)
        self.assertEqual(len(waited), 3)

    def test_stops_if_it_is_never_published(self):
        for conclusion in ("failure", "skipped", "cancelled"):
            github = FakeGitHub()
            github.jobs = [{"name": "Test / Mac", "status": "completed", "conclusion": "failure"},
                           {"name": release.PUBLISH_JOB, "status": "completed",
                            "conclusion": conclusion}]  # fmt: skip
            with self.subTest(conclusion), self.assertRaisesRegex(Problem, "not published"):
                release.wait("v1.2.3", github, 1, 1, self.fail)

    def test_knows_the_name_of_the_job(self):
        workflow = (release.ROOT / ".github/workflows/release.yml").read_text()
        self.assertIn(f"\n  publish:\n    name: {release.PUBLISH_JOB}\n", workflow)


class Tap(Quiet):
    def setUp(self):
        super().setUp()
        self.github, self.tap = FakeGitHub([public("v1.2.3")]), FakeGitHub()
        sums = "".join(f"{hashlib.sha256(data).hexdigest()}  {name}\n"
                       for name, data in zip(NAMES, (DMG, CLI)))  # fmt: skip
        self.github.attached = dict(zip(NAMES, (DMG, CLI, sums.encode())))

    def update(self):
        release.tap("v1.2.3", self.github, self.tap, self.github.fetch)
        return [path.rsplit("/", 1)[1] for _, path, _ in self.tap.changes]

    def put(self, version):
        for path, text in ((release.CASK, release.render_cask), (release.FORMULA, release.render_formula)):
            content = text(parse_tag(version), "0" * 64)
            self.tap.files[f"contents/{path}"] = base64.b64encode(content.encode()).decode()

    def test_an_empty_tap_and_again(self):
        self.assertEqual(self.update(), ["tether.rb", "tether-cli.rb"])
        cask = base64.b64decode(self.tap.files["contents/Casks/tether.rb"]).decode()
        self.assertIn(f'sha256 "{hashlib.sha256(DMG).hexdigest()}"', cask)
        self.assertEqual(len(self.update()), 2)

    def test_an_older_version_and_again_after_half(self):
        self.put("v1.2.2")
        self.assertEqual(len(self.update()), 2)
        self.assertEqual(self.tap.changes[0][2]["sha"], "s1")
        self.tap.changes.clear()
        del self.tap.files["contents/Formula/tether-cli.rb"]
        self.assertEqual(self.update(), ["tether-cli.rb"])

    def test_never_goes_back(self):
        self.put("v1.10.0")
        self.assertEqual(self.update(), [])
        self.tap.files.clear()
        self.github.all.append(public("v1.10.0"))
        self.assertEqual(self.update(), [])

    def test_leaves_the_tap_alone_if_a_download_is_wrong(self):
        self.github.attached[NAMES[1]] = b"something else"
        with self.assertRaisesRegex(Problem, "doesn't match"):
            self.update()
        self.assertEqual(self.tap.changes, [])

    def test_doesnt_overwrite_what_it_cant_read(self):
        with self.assertRaisesRegex(Problem, "no version"):
            release.tap_step("something", "new", parse_tag("v1.2.3"))


class AppStore(Quiet):
    def upload(self, states, returncode=0):
        """States: what App Store Connect answers each time. Returns the number of uploads."""
        answers, uploads = iter(states), []

        def tool(*arguments):
            uploads.append(arguments)
            return SimpleNamespace(returncode=returncode, stdout="", stderr="")

        release.upload("a.pkg", parse_tag("v1.2.3"), "7", lambda *_: next(answers), tool)
        return len(uploads)

    def test_uploads_once(self):
        self.assertEqual(self.upload([[]]), 1)
        self.assertEqual(self.upload([["PROCESSING"]]), 0)
        self.assertEqual(self.upload([["VALID"]]), 0)

    def test_an_answer_that_got_lost(self):
        self.assertEqual(self.upload([[], ["PROCESSING"]], returncode=1), 1)

    def test_failures(self):
        with self.assertRaisesRegex(Problem, "upload failed"):
            self.upload([[], []], returncode=1)
        with self.assertRaisesRegex(Problem, "used up"):
            self.upload([["INVALID"]])


# What package.sh calls. Each notes its arguments and does as little as possible.
STUBS = {
    "security": """case $1 in
  create-keychain) for last; do :; done; touch "$last" ;;
  delete-keychain) rm "$2" ;;
  find-identity) echo '  1) ABCDEF "Developer ID Application: Somebody (TEAM)"' ;;
esac""",
    "codesign": """[[ $FAIL != codesign || $1 != --force ]] || exit 1
[[ $1 != --display ]] || echo 'flags=0x10000(runtime)'""",
    "xcrun": """[[ $2 != submit ]] || echo "{\\"id\\": \\"n1\\", \\"status\\": \\"$NOTARY\\"}" """,
    "arch": "echo 'tether 1.2.3'",
}
SECRETS = {
    "DEVELOPER_ID_CERTIFICATE": base64.b64encode(b"secret certificate").decode(),
    "DEVELOPER_ID_CERTIFICATE_PASSWORD": "secret-password",
    "APP_STORE_CONNECT_KEY": "secret-key",
    "APP_STORE_CONNECT_KEY_ID": "KEYID",
    "APP_STORE_CONNECT_ISSUER_ID": "ISSUER",
}


@unittest.skipUnless(sys.platform == "darwin", "needs the tools of macOS")
class Signing(Quiet):
    def setUp(self):
        super().setUp()
        self.folder = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.folder)
        project, stubs = self.folder / "project", self.folder / "stubs"
        scripts = project / "scripts/release"
        for path in (scripts, project / "macos/Config", project / "build/release/unsigned", stubs,
                     self.folder / "tmp"):  # fmt: skip
            path.mkdir(parents=True)
        for name in ("package.sh", "release.py"):
            shutil.copy(release.ROOT / "scripts/release" / name, scripts)
        (project / "Cargo.toml").write_text('[workspace.package]\nversion = "1.2.3"\n')
        (project / "macos/Config/Shared.xcconfig").write_text("MARKETING_VERSION = 1.2.3\n")
        (project / "LICENSE").write_text("MPL")
        (project / "build/release/unsigned/tether").write_text("program")
        subprocess.run(
            "git init -q && git -c user.name=t -c user.email=t@example.com -c commit.gpgsign=false"
            " -c core.hooksPath=/dev/null commit -q --allow-empty -m 1",
            shell=True, cwd=project, check=True,
        )  # fmt: skip
        self.log = self.folder / "log"
        for name, body in STUBS.items():
            stub = stubs / name
            stub.write_text(f'#!/bin/bash\necho "{name} $*" >>"{self.log}"\n{body}\n')
            stub.chmod(0o755)
        self.project = project
        self.env = {
            "PATH": f"{stubs}:/usr/bin:/bin", "HOME": str(self.folder),
            "TMPDIR": str(self.folder / "tmp"), "SIGN": "release", "GITHUB_ACTIONS": "true",
            "FAIL": "", "NOTARY": "Accepted", **SECRETS,
        }  # fmt: skip

    def package(self, **changes):
        result = subprocess.run(
            [str(self.project / "scripts/release/package.sh"), "cli"],
            env={**self.env, **changes}, capture_output=True, text=True,
        )  # fmt: skip
        self.calls = self.log.read_text() if self.log.exists() else ""
        # Whatever happened, no key is left and none was shown.
        self.assertEqual(os.listdir(self.folder / "tmp"), [])
        self.assertEqual("create-keychain" in self.calls, "delete-keychain" in self.calls)
        self.assertNotIn("secret-", result.stdout + result.stderr)
        return result

    def test_success(self):
        result = self.package()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("create-keychain", self.calls)
        self.assertIn("--sign ABCDEF --options runtime", self.calls)
        self.assertTrue((self.project / "build/release/downloads/tether-cli-1.2.3.zip").exists())

    def test_cleans_up_after_failures(self):
        for changes, message in [
            ({"FAIL": "codesign"}, ""),
            ({"NOTARY": "Invalid"}, "is not notarised"),
            ({"NOTARY": "In Progress"}, "is not notarised"),
            ({"APP_STORE_CONNECT_KEY": ""}, "secret APP_STORE_CONNECT_KEY is missing"),
        ]:
            with self.subTest(changes):
                result = self.package(**changes)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(message, result.stderr)
                self.assertIn("create-keychain", self.calls)
                self.log.unlink()

    def test_never_uses_the_keychain_of_a_person(self):
        result = self.package(GITHUB_ACTIONS="")
        self.assertIn("only on GitHub", result.stderr)
        self.assertEqual(self.calls, "")


if __name__ == "__main__":
    unittest.main()
