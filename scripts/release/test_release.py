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
import json
import os
import plistlib
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest
import zipfile
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
import android_files  # noqa: E402
import release  # noqa: E402
from release import Problem, parse_tag  # noqa: E402

DMG, CLI, APK = b"disk image", b"terminal app", b"android app"
NAMES = ["Freight-Commander-1.2.3.dmg", "freight-cli-1.2.3.zip", "Freight-Commander-1.2.3.apk", "SHA256SUMS"]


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
        if path.startswith("commits/refs/tags/"):
            return {"sha": self.commit}
        if path.startswith("actions/runs/"):
            return [{"jobs": self.jobs}]
        self.changes.append((method, path, body))
        if method == self.broken:
            raise Problem("the connection broke")
        if method == "DELETE":
            del self.files[path]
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
        assert url.startswith("https://github.com/vlatkod/freight-commander/releases/download/")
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
        (self.folder / "docs/release-notes").mkdir(parents=True)
        (self.folder / "docs/release-notes/1.2.3.md").write_text("New")
        (self.folder / "android").mkdir()
        self.android("com.app", "0a" * 32)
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

    def android(self, application_id, certificate):
        (self.folder / "android/gradle.properties").write_text(
            f"a=b\nfreight.applicationId={application_id}\n# x\nfreight.certificate={certificate}\n")  # fmt: skip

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

    def test_refuses_a_version_without_release_notes(self):
        notes = self.folder / "docs/release-notes/1.2.3.md"
        for change in (lambda: notes.write_text("\n"), notes.unlink):
            change()
            self.refuses("docs/release-notes/1.2.3.md")

    def test_refuses_an_android_app_that_nobody_could_update(self):
        for application_id, certificate, text in [
            ("org.example.freightcommander", "0a" * 32, "real ID"),
            ("", "0a" * 32, "can't have the ID"),
            ("com.app; ls", "0a" * 32, "can't have the ID"),
            ("com.app", "", "certificate"),
            ("com.app", "0A" * 32, "certificate"),
            ("com.app", "0a" * 31, "certificate"),
        ]:
            with self.subTest(application_id=application_id, certificate=certificate):
                self.android(application_id, certificate)
                self.refuses(text)

    def test_the_settings_of_the_android_app_are_found(self):
        self.assertEqual(release.android_settings(), ("com.app", "0a" * 32))
        root = Path(__file__).resolve().parents[2]
        with mock.patch.object(release, "ROOT", root):
            self.assertTrue(release.android_settings()[0])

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
        (self.folder / "docs/release-notes").mkdir(parents=True)
        (self.folder / "docs/release-notes/1.2.3.md").write_text("What is new")
        patch = mock.patch.object(release, "ROOT", self.folder)
        patch.start()
        self.addCleanup(patch.stop)
        self.build(DMG)

    def build(self, dmg):
        (self.folder / NAMES[0]).write_bytes(dmg)
        (self.folder / NAMES[1]).write_bytes(CLI)
        (self.folder / NAMES[2]).write_bytes(APK)

    def publish(self, github, tag="v1.2.3"):
        release.publish(tag, self.folder, github, "c1", github.fetch)

    def test_first_run(self):
        github = FakeGitHub([public("v1.2.2")])
        self.publish(github)
        self.assertEqual([change[0] for change in github.changes], ["POST", "PATCH"])
        # It is a draft until all files are there.
        self.assertTrue(github.changes[0][2]["draft"])
        self.assertEqual(github.changes[0][2]["body"], "What is new")
        self.assertFalse(github.changes[0][2]["generate_release_notes"])
        self.assertEqual(github.changes[1][2],
                         {"draft": False, "prerelease": False, "make_latest": "true"})  # fmt: skip
        self.assertEqual(sorted(github.attached), sorted(NAMES))
        self.assertIn(hashlib.sha256(DMG).hexdigest().encode(), github.attached["SHA256SUMS"])

    def test_older_versions_and_candidates_are_not_the_latest(self):
        github = FakeGitHub([public("v1.3.0")])
        self.publish(github)
        self.assertEqual(github.changes[1][2]["make_latest"], "false")

        for name in [self.folder / name for name in NAMES[:3]]:
            name.rename(self.folder / name.name.replace("1.2.3", "1.2.3-rc.1"))
        github = FakeGitHub()
        self.publish(github, "v1.2.3-rc.1")
        self.assertTrue(github.changes[0][2]["generate_release_notes"])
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
            ("without SHA256SUMS", FakeGitHub([public("v1.2.3", names=NAMES[:3])])),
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

    def test_a_connection_that_breaks_for_a_moment(self):
        def wait(failures):
            github = FakeGitHub([public("v1.2.3")])
            answers = iter([Problem("the connection broke")] * failures + [github.all[0]])

            def find(_):
                answer = next(answers)
                if isinstance(answer, Problem):
                    raise answer
                return answer

            github.find = find
            release.wait("v1.2.3", github, 1, 1, lambda _: None)

        wait(5)
        with self.assertRaisesRegex(Problem, "connection broke"):
            wait(6)

    def test_knows_the_name_of_the_job(self):
        workflow = (release.ROOT / ".github/workflows/release.yml").read_text()
        self.assertIn(f"\n  publish:\n    name: {release.PUBLISH_JOB}\n", workflow)


class Tap(Quiet):
    def setUp(self):
        super().setUp()
        self.github, self.tap = FakeGitHub([public("v1.2.3")]), FakeGitHub()
        sums = "".join(f"{hashlib.sha256(data).hexdigest()}  {name}\n"
                       for name, data in zip(NAMES, (DMG, CLI, APK)))  # fmt: skip
        self.github.attached = dict(zip(NAMES, (DMG, CLI, APK, sums.encode())))

    def update(self):
        release.tap("v1.2.3", self.github, self.tap, "c1", self.github.fetch)
        return [Path(path).name for method, path, _ in self.tap.changes
                if method == "PUT" and path.endswith(".rb")]  # fmt: skip

    def put(self, version):
        for path, text in ((release.CASK, release.render_cask), (release.FORMULA, release.render_formula)):
            content = text(parse_tag(version), "0" * 64)
            self.tap.files[f"contents/{path}"] = base64.b64encode(content.encode()).decode()

    def test_an_empty_tap_and_again(self):
        self.assertEqual(self.update(), ["freight-commander.rb", "freight-cli.rb"])
        cask = base64.b64decode(self.tap.files["contents/Casks/freight-commander.rb"]).decode()
        self.assertIn(f'sha256 "{hashlib.sha256(DMG).hexdigest()}"', cask)
        self.assertEqual(len(self.update()), 2)

    def test_an_older_version_and_again_after_half(self):
        self.put("v1.2.2")
        self.assertEqual(len(self.update()), 2)
        self.assertEqual(self.tap.changes[0][2]["sha"], "s1")
        self.tap.changes.clear()
        del self.tap.files["contents/Formula/freight-cli.rb"]
        self.assertEqual(self.update(), ["freight-cli.rb"])

    def test_leads_from_the_old_names_to_the_new_ones(self):
        for path in release.OLD_FILES:
            self.tap.files[f"contents/{path}"] = base64.b64encode(b"old").decode()
        self.update()
        done = [(method, path.removeprefix("contents/")) for method, path, _ in self.tap.changes]
        self.assertEqual(done, [
            ("PUT", release.CASK), ("PUT", release.FORMULA),
            ("PUT", "cask_renames.json"), ("PUT", "formula_renames.json"),
            ("DELETE", "Casks/ferry.rb"), ("DELETE", "Formula/ferry-cli.rb"),
        ])  # fmt: skip
        self.assertEqual({body.get("sha") for method, _, body in self.tap.changes
                          if method == "DELETE"}, {"s1"})  # fmt: skip
        new = {Path(release.CASK).stem, Path(release.FORMULA).stem}
        self.assertEqual({name for names in release.RENAMES.values() for name in names.values()}, new)
        for path, names in release.RENAMES.items():
            self.assertEqual(json.loads(base64.b64decode(self.tap.files[f"contents/{path}"])), names)
        # Other names in there stay, and nothing is left to do for these.
        with_more = json.dumps({**release.RENAMES["cask_renames.json"], "a": "b"})
        self.tap.files["contents/cask_renames.json"] = base64.b64encode(with_more.encode()).decode()
        self.tap.changes.clear()
        self.update()
        self.assertFalse([path for _, path, _ in self.tap.changes if "renames" in path])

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

    def test_leaves_the_tap_alone_if_the_tag_was_moved(self):
        self.github.commit = "c2"
        with self.assertRaisesRegex(Problem, "moved to another commit"):
            self.update()
        self.assertEqual(self.tap.changes, [])

    def test_doesnt_overwrite_what_it_cant_read(self):
        with self.assertRaisesRegex(Problem, "no version"):
            release.tap_step("something", "new", parse_tag("v1.2.3"))


class AppStore(Quiet):
    def setUp(self):
        super().setUp()
        patch = mock.patch.object(release, "bundle_identifier", lambda: "an.app")
        patch.start()
        self.addCleanup(patch.stop)

    def upload(self, states, returncode=0, said=""):
        """States: what App Store Connect answers each time, the last one for ever."""
        answers, self.uploads, self.waited = list(states), [], 0

        def tool(*arguments):
            self.uploads.append(arguments)
            return SimpleNamespace(returncode=returncode, stdout="", stderr=said)

        def ask(*_):
            answer = answers.pop(0) if len(answers) > 1 else answers[0]
            if isinstance(answer, Problem):
                raise answer
            return "app 1", answer

        def sleep(_):
            self.waited += 1

        release.upload("a.pkg", parse_tag("v1.2.3"), "7", ask, tool, sleep)
        return len(self.uploads)

    def test_uploads_once(self):
        self.assertEqual(self.upload([["PROCESSING"]]), 0)
        self.assertEqual(self.upload([["VALID"]]), 0)
        self.assertEqual(self.upload([[], [], [], ["PROCESSING"]]), 1)
        self.assertEqual(self.waited, 2)
        self.assertEqual(
            self.uploads[0],
            ("--upload-package", "a.pkg", "--platform", "macos", "--apple-id", "app 1", "--bundle-id",
             "an.app", "--bundle-version", "7", "--bundle-short-version-string", "1.2.3"),
        )  # fmt: skip

    def test_an_answer_that_got_lost(self):
        self.assertEqual(self.upload([[], ["PROCESSING"]], returncode=1), 1)
        self.assertEqual(self.upload([[], Problem("no connection"), ["PROCESSING"]]), 1)

    def test_failures(self):
        with self.assertRaisesRegex(Problem, "upload failed"):
            self.upload([[]], returncode=1)
        with self.assertRaisesRegex(Problem, "used up"):
            self.upload([["INVALID"]])
        with self.assertRaisesRegex(Problem, "used up"):
            self.upload([[], ["INVALID"]])
        self.assertNotIn("Uploaded", self.output.getvalue())

    def test_a_warning_that_mentions_an_error(self):
        said = "No errors, 2 warnings. A non-validation error occurred during validation."
        self.assertEqual(self.upload([[], [], [], ["PROCESSING"]], said=said), 1)
        self.assertIn("Uploaded", self.output.getvalue())

    def test_a_failure_that_altool_doesnt_admit(self):
        with self.assertRaisesRegex(Problem, "upload failed"):
            self.upload([[]], said="ERROR: Failed to upload package. (409)")
        # Without a word about it, only the list shows it.
        with self.assertRaisesRegex(Problem, "doesn't list the build"):
            self.upload([[]])
        self.assertNotIn("Uploaded", self.output.getvalue())


GOOD = ["unsigned/freight"] + [
    f"unsigned/{kind}/Freight Commander.app/Contents/{name}"
    for kind in ("homebrew", "app-store")
    for name in ("MacOS/Freight Commander", "Info.plist", "PkgInfo", "_CodeSignature/CodeResources",
                 "Resources/Assets.car", "Resources/zh-Hans.lproj/Localizable.strings")
]  # fmt: skip


class Unpacking(Quiet):
    def setUp(self):
        super().setUp()
        self.folder = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.folder)

    def unpack(self, names=GOOD, folder="files", **special):
        archive = self.folder / "a.tar.gz"
        with tarfile.open(archive, "w:gz") as tar:
            for name in names:
                tar.addfile(self.member(name), io.BytesIO(b"data"))
            if special:
                member = self.member(special.pop("name"))
                member.size = 0
                for key, value in special.items():
                    setattr(member, key, value)
                tar.addfile(member)
        release.unpack(archive, self.folder / folder)

    @staticmethod
    def member(name):
        member = tarfile.TarInfo(name)
        member.size, member.mode = 4, 0o4777
        return member

    def test_takes_what_is_expected(self):
        self.unpack()
        files = self.folder / "files"
        found = [str(path.relative_to(files)) for path in files.rglob("*") if path.is_file()]
        self.assertEqual(sorted(found), sorted(GOOD))
        for name, mode in (("freight", 0o755), ("homebrew/Freight Commander.app/Contents/Info.plist", 0o644)):
            self.assertEqual((files / "unsigned" / name).stat().st_mode & 0o7777, mode)

    def test_refuses_other_names(self):
        app = "unsigned/homebrew/Freight Commander.app/Contents/"
        for number, name in enumerate([
            "scripts/release/package.sh", "unsigned/../scripts/release/release.py", "/tmp/x",
            "../x", "./unsigned/freight", "json.py", ".git/config", ".git/hooks/post-checkout",
            "unsigned/json.py", "unsigned/freight\n", app + "Resources/../../../x",
            app + "Resources/.x", app + "Frameworks/x.dylib", app + "MacOS/other",
            app + "embedded.provisionprofile", "unsigned/other/Freight Commander.app/Contents/Info.plist",
        ]):  # fmt: skip
            with self.subTest(name), self.assertRaisesRegex(Problem, "unexpected"):
                self.unpack([*GOOD, name], str(number))
        self.assertFalse((self.folder / "x").exists())

    def test_refuses_links_and_devices(self):
        for number, kind in enumerate(
            [tarfile.SYMTYPE, tarfile.LNKTYPE, tarfile.FIFOTYPE, tarfile.CHRTYPE]
        ):
            for place, link in enumerate(("/etc/hosts", "../../x", "unsigned/freight")):
                name = "unsigned/homebrew/Freight Commander.app/Contents/Resources/x"
                with self.subTest(kind=kind, link=link), self.assertRaisesRegex(Problem, "unexpected"):
                    self.unpack(GOOD[:2], f"{number}{place}", name=name, type=kind,
                                linkname=link)  # fmt: skip

    def test_refuses_a_second_or_missing_file(self):
        with self.assertRaisesRegex(Problem, "twice"):
            self.unpack([*GOOD, GOOD[1]], "1")
        with self.assertRaisesRegex(Problem, "didn't pass on unsigned/freight"):
            self.unpack(GOOD[1:], "2")

    def test_never_into_the_scripts(self):
        for folder in (release.ROOT, release.ROOT / "build/x"):
            with self.subTest(folder), self.assertRaisesRegex(Problem, "stay out"):
                release.unpack("missing", folder)


@unittest.skipUnless(sys.platform == "darwin", "only a Mac can sign apps")
class Entitlements(unittest.TestCase):
    """What check-entitlements.sh says about small apps that are signed only for the test."""

    SCRIPT = release.ROOT / "macos/check-entitlements.sh"
    LIST = release.ROOT / "macos/Config/AppStore.entitlements"

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.app = Path(folder.name, "Small.app")
        program = self.app / "Contents/MacOS/Small"
        program.parent.mkdir(parents=True)
        (self.app / "Contents/Info.plist").write_bytes(plistlib.dumps(
            {"CFBundleExecutable": "Small", "CFBundleIdentifier": "org.example.small"}))
        source = Path(folder.name, "small.c")
        source.write_text("int main(void) { return 0; }")
        subprocess.run(["cc", "-o", program, source], check=True)

    def sign(self, rights):
        file = self.app.parent / "rights"
        file.write_bytes(plistlib.dumps(rights))
        subprocess.run(["codesign", "--force", "--sign", "-", "--entitlements", file, self.app],
                       check=True, capture_output=True)

    def accepts(self, *more):
        done = subprocess.run([self.SCRIPT, self.app, *more], capture_output=True)
        return done.returncode == 0

    def test_only_the_list_is_accepted(self):
        rights = plistlib.loads(self.LIST.read_bytes())
        self.assertTrue(self.accepts(self.LIST), "it isn't signed yet")
        self.sign(rights)
        self.assertTrue(self.accepts(self.LIST))
        self.assertFalse(self.accepts(), "the Homebrew version needs none")
        for wrong in (rights | {"com.apple.security.print": True}, {},
                      rights | {"com.apple.security.temporary-exception.files.absolute-path.read-only": ["/"]}):
            self.sign(wrong)
            self.assertFalse(self.accepts(self.LIST), wrong)

    def test_a_broken_signature_hides_nothing(self):
        self.sign({"com.apple.security.print": True})
        (self.app / "Contents/Resources").mkdir()
        (self.app / "Contents/Resources/added").write_text("later")
        self.assertFalse(self.accepts(self.LIST))
        self.assertFalse(self.accepts())

    def test_the_homebrew_version_needs_none(self):
        self.sign({})
        self.assertTrue(self.accepts())


class Workflow(unittest.TestCase):
    """Reads release.yml as text, because Python has no reader for YAML."""

    def setUp(self):
        text = (release.ROOT / ".github/workflows/release.yml").read_text()
        self.text = re.sub(r"(?m)^ *#.*\n", "", text)
        parts = re.split(r"(?m)^  ([a-z-]+):\n", self.text.split("\njobs:\n")[1])
        self.jobs = dict(zip(parts[1::2], parts[2::2]))

    def test_nothing_is_unpacked_into_the_checkout(self):
        steps = re.split(r"(?m)^      - ", self.text)
        downloads = [step for step in steps if "download-artifact@" in step]
        self.assertEqual(len(downloads), 6)
        for step in downloads:
            self.assertRegex(step, r"\n          path: \$\{\{ runner\.temp \}\}/\w+\n")
        self.assertNotRegex(self.text, r"\b(tar|unzip|ditto|bsdtar|cpio)\s")
        for line in re.findall(r"release\.py unpack(?: \\\n)?.*\n.*", self.text):
            self.assertIn('"$RUNNER_TEMP/files"', line)

    def test_jobs_with_secrets_build_nothing(self):
        self.assertEqual(sorted(name for name, job in self.jobs.items() if "secrets." in job),
                         ["app-store", "sign", "sign-android", "tap"])  # fmt: skip
        for name, job in self.jobs.items():
            with self.subTest(name):
                self.assertEqual("secrets." in job, "environment: release" in job)
                if "secrets." in job:
                    self.assertNotRegex(job, r"cargo|rustup|xcodebuild|gradle|build(-android)?\.sh")

    def test_one_approval_is_enough(self):
        """GitHub asks once for all jobs that begin to wait at the same time."""
        needs = {re.search(r"needs: (.*)", job)[1] for job in self.jobs.values() if "secrets." in job}
        self.assertEqual(needs, {"[test, build, build-android]"})

    def test_only_files_of_the_signing_jobs_are_published(self):
        """Every job can upload something with any name."""
        publish = self.jobs["publish"]
        self.assertNotIn("pattern:", publish)
        self.assertNotRegex(publish, r"\n          name:")
        ids = "${{ needs.sign.outputs.downloads }},${{ needs.sign-android.outputs.downloads }}"
        self.assertIn(f"\n          artifact-ids: {ids}\n", publish)
        for name in ("sign", "sign-android"):
            with self.subTest(name):
                self.assertIn("downloads: ${{ steps.downloads.outputs.artifact-id }}\n", self.jobs[name])
                self.assertEqual(self.jobs[name].count("        id: downloads\n"), 1)
                step = self.jobs[name].split("        id: downloads\n")[1].split("\n      - ")[0]
                self.assertIn("path: build/release/downloads/\n", step)

    def test_no_expression_in_a_command(self):
        for step in re.split(r"(?m)^(?:      - |  [a-z-]+:$)", self.text):
            command = re.search(r"(?ms)^ *(?:- )?run: (.*?)(?=^        \w|\Z)", step)
            if command:
                self.assertNotIn("${{", command[1])


SPACE = "http://schemas.android.com/apk/res/android:"
APP = f"""N: android=http://schemas.android.com/apk/res/android (line=2)
  E: manifest (line=2)
    A: {SPACE}versionCode(0x0101021b)=88
    A: {SPACE}versionName(0x0101021c)="1.2.3" (Raw: "1.2.3")
    A: package="org.example.app" (Raw: "org.example.app")
      E: application (line=7)
        A: {SPACE}label(0x01010001)=@0x7f0a001c
        A: {SPACE}allowBackup(0x01010280)=false
          E: provider (line=9)
            A: {SPACE}authorities(0x01010018)="org.example.app.opened" (Raw: "org.example.app.opened")
"""
# The same in the form of a bundle.
BUNDLE = f"""N: android=http://schemas.android.com/apk/res/android (line=2)
  E: manifest (line=2)
    A: package="org.example.app" (Raw: "org.example.app")
    A: {SPACE}versionCode(0x0101021b)=88 (Raw: "88")
    A: {SPACE}versionName(0x0101021c)="1.2.3" (Raw: "1.2.3")
      T: '\\n\\n    '
      E: application (line=17)
        A: {SPACE}allowBackup(0x01010280)=false (Raw: "false")
        A: {SPACE}label(0x01010001)=@string/app_name (Raw: "@string/app_name")
          E: provider (line=19)
            A: {SPACE}authorities(0x01010018)="org.example.app.opened" (Raw: "org.example.app.opened")
"""
MANIFEST = """  manifest
    package="${applicationId}"
    versionCode(0x0101021b)=${build}
    versionName(0x0101021c)="${version}"
      application
        allowBackup(0x01010280)=false
        label(0x01010001)=@
          provider
            authorities(0x01010018)="${applicationId}.opened"
"""


class AndroidFiles(unittest.TestCase):
    def read(self, dump):
        return android_files.manifest(dump, "org.example.app", "1.2.3", "88")

    def test_app_and_bundle_give_the_same(self):
        self.assertEqual(self.read(APP), MANIFEST)
        self.assertEqual(self.read(BUNDLE), MANIFEST)

    def test_every_other_setting_is_noticed(self):
        """Also those that "aapt2 dump badging" doesn't show, or whose name is forged."""
        for line in (
            f"{SPACE}versionCodeMajor(0x01010576)=1",
            f'{SPACE}sharedUserId(0x0101000b)="a.b" (Raw: "a.b")',
            f"{SPACE}debuggable(0x0101000f)=@0x7f050001",
            f"{SPACE}debuggable(0x0101000f)=true",
            f"{SPACE}allowBackup(0x0101000f)=false",
            "debuggable=true",
        ):
            with self.subTest(line):
                changed = self.read(APP.replace("      E: application", f"    A: {line}\n      E: application"))
                self.assertEqual(len(changed.splitlines()), len(MANIFEST.splitlines()) + 1)
        for old, new in (("=88", "=89"), ('"1.2.3"', '"1.2.4"'), ("org.example.app", "org.example.application"),
                         ("=false", "=true"), ("(0x01010280)", "(0x01010281)")):  # fmt: skip
            with self.subTest(new):
                self.assertNotEqual(self.read(APP.replace(old, new)), MANIFEST)

    def test_unknown_forms_are_refused(self):
        """A name can hold quotes and new lines, to look like something else."""
        for line in (
            'A: package="a" (Raw: "b")',
            'A: package="a" (Raw: "a") (Raw: "b")',
            'A: package="a" (Raw: "b" (Raw: "a" (Raw: "b")',
            'A: package="a',
            "A: package=",
            "A: package=1 2",
            "E: activity",
            "E: activity (line=1) more",
            "T: 'text'",
            "N: tools=http://schemas.android.com/tools (line=1)",
            "",
        ):
            with self.subTest(line), self.assertRaises(android_files.Refused):
                self.read(APP + f"            {line}\n" + APP)

    def files(self, end, *files):
        with tempfile.TemporaryDirectory() as folder:
            path = f"{folder}/app{end}"
            with zipfile.ZipFile(path, "w") as archive:
                for name, content in files:
                    archive.writestr(name, content)
            android_files.check_files(path)

    def test_code_is_only_where_it_belongs(self):
        dex, library, text = b"dex\n035\0", b"\x7fELF\2", b"text"
        self.files(".apk", ("classes.dex", dex), ("classes2.dex", dex), ("lib/x86_64/libone.so", library),
                   ("assets/a.txt", text), ("assets/empty", b""))  # fmt: skip
        self.files(".aab", ("base/dex/classes.dex", dex), ("base/lib/x86_64/libone.so", library),
                   ("BundleConfig.pb", text), ("META-INF/A.SF", text),
                   ("BUNDLE-METADATA/com.android.tools.build.debugsymbols/x86_64/libone.so.dbg", library))  # fmt: skip
        for end, name, content in (
            (".apk", "assets/a.txt", dex),
            (".apk", "assets/classes.dex", dex),
            (".apk", "res/raw/a", library),
            (".apk", "assets/more.apk", b"PK\3\4"),
            (".apk", "lib/x86_64/more/libone.so", library),
            (".apk", "classes.dex\n", dex),
            (".aab", "base/assets/a", dex),
            (".aab", "base/root/a", library),
            (".aab", "more/a.txt", text),
            (".aab", "a.txt", text),
        ):
            with self.subTest(name), self.assertRaises(android_files.Refused):
                self.files(end, (name, content))

    def test_two_files_with_the_same_name_are_refused(self):
        with self.assertWarns(UserWarning), self.assertRaises(android_files.Refused):
            self.files(".apk", ("a", b"1"), ("a", b"2"))


# What package.sh calls. Each notes its arguments and does as little as possible. "arch"
# starts what it gets, so that a program from the build would leave its mark.
STUBS = {
    "security": """case $1 in
  create-keychain) for last; do :; done; touch "$last" ;;
  delete-keychain) rm "$2" ;;
  find-identity) printf '  %s) A%s "%s: Somebody (TEAM)"\\n' 1 1 "Developer ID Application" \\
    2 2 "Apple Distribution" 3 3 "3rd Party Mac Developer Installer" ;;
  cms) cat "$HOME/profile.plist" ;;
esac""",
    "codesign": """[[ $FAIL != codesign || $1 != --force ]] || exit 1
[[ $1 != --display ]] || echo 'flags=0x10000(runtime)'""",
    "xcrun": """[[ $2 != submit ]] || echo "{\\"id\\": \\"n1\\", \\"status\\": \\"$NOTARY\\"}" """,
    "arch": 'shift; exec "$@"',
    # A folder takes the place of the disk image.
    "hdiutil": """for last; do :; done
case $1 in
  create) while [[ $1 != -srcfolder ]]; do shift; done; cp -R "$2" "$last" ;;
  attach) cp -R "$last/" "${@: -2:1}" ;;
esac""",
    "productbuild": 'for last; do :; done; cp -R "${@: -3:1}" "$last"',
    "pkgutil": 'mkdir "$3"; cp -R "$2" "$3/Freight Commander.app"',
    # The upload would reach the network.
    "python3": '[[ $3 == upload ]] || exec /usr/bin/python3 "$@"',
}
SECRETS = {
    "DEVELOPER_ID_CERTIFICATE": base64.b64encode(b"secret certificate").decode(),
    "DEVELOPER_ID_CERTIFICATE_PASSWORD": "secret-password",
    "APP_STORE_CERTIFICATES": base64.b64encode(b"secret certificates").decode(),
    "APP_STORE_CERTIFICATES_PASSWORD": "secret-password-2",
    "APP_STORE_PROVISIONING_PROFILE": base64.b64encode(b"profile").decode(),
    "APP_STORE_CONNECT_KEY": "secret-key",
    "APP_STORE_CONNECT_KEY_ID": "KEYID",
    "APP_STORE_CONNECT_ISSUER_ID": "ISSUER",
}
INFO = {"CFBundleIdentifier": "an.app", "CFBundleShortVersionString": "1.2.3", "CFBundleVersion": "1"}


@unittest.skipUnless(sys.platform == "darwin", "needs the tools of macOS")
class Signing(Quiet):
    def setUp(self):
        super().setUp()
        self.folder = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.folder)
        project, stubs = self.folder / "project", self.folder / "stubs"
        scripts, unsigned = project / "scripts/release", self.folder / "unsigned"
        for path in (scripts, project / "macos/Config", unsigned, stubs, self.folder / "tmp"):
            path.mkdir(parents=True)
        for name in ("package.sh", "release.py"):
            shutil.copy(release.ROOT / "scripts/release" / name, scripts)
        shutil.copy(release.ROOT / "macos/Config/AppStore.entitlements", project / "macos/Config")
        (project / "Cargo.toml").write_text('[workspace.package]\nversion = "1.2.3"\n')
        (project / "macos/Config/Shared.xcconfig").write_text(
            "PRODUCT_BUNDLE_IDENTIFIER = an.app\nMARKETING_VERSION = 1.2.3\n"
        )
        (project / "LICENSE").write_text("MPL")
        (project / "macos/Ferry/About").mkdir(parents=True)
        (project / "macos/Ferry/About/Licenses.txt").write_text("others")
        shutil.copytree(release.ROOT / "tui/generated", project / "tui/generated")
        self.script(project / "macos/check-app-store.sh", "")
        # Everything from the build leaves a mark if it is ever started.
        self.mark = self.folder / "started"
        self.script(unsigned / "freight", f"touch '{self.mark}'; echo freight 1.2.3")
        for kind in ("homebrew", "app-store"):
            contents = unsigned / kind / "Freight Commander.app/Contents"
            (contents / "MacOS").mkdir(parents=True)
            (contents / "Resources").mkdir()
            self.script(contents / "MacOS/Freight Commander", f"touch '{self.mark}'")
            self.script(contents / "Resources/tool", f"touch '{self.mark}'")
            (contents / "Info.plist").write_bytes(plistlib.dumps(INFO))
        (self.folder / "profile.plist").write_bytes(plistlib.dumps({
            "TeamIdentifier": ["TEAM"],
            "Entitlements": {"com.apple.application-identifier": "TEAM.an.app"},
        }))  # fmt: skip
        subprocess.run(
            "git init -q && git -c user.name=t -c user.email=t@example.com -c commit.gpgsign=false"
            " -c core.hooksPath=/dev/null commit -q --allow-empty -m 1",
            shell=True, cwd=project, check=True,
        )  # fmt: skip
        self.log = self.folder / "log"
        for name, body in STUBS.items():
            self.script(stubs / name, f'echo "{name} $*" >>"{self.log}"\n{body}')
        self.project = project
        self.env = {
            "PATH": f"{stubs}:/usr/bin:/bin", "HOME": str(self.folder),
            "TMPDIR": str(self.folder / "tmp"), "SIGN": "release", "GITHUB_ACTIONS": "true",
            "UNSIGNED": str(unsigned), "FAIL": "", "NOTARY": "Accepted", **SECRETS,
        }  # fmt: skip

    @staticmethod
    def script(path, body):
        path.write_text(f"#!/bin/bash\n{body}\n")
        path.chmod(0o755)

    def package(self, what="cli", **changes):
        self.log.write_text("")
        result = subprocess.run(
            [str(self.project / "scripts/release/package.sh"), what],
            env={**self.env, **changes}, capture_output=True, text=True,
        )  # fmt: skip
        self.calls = self.log.read_text()
        # Whatever happened, no key is left and none was shown.
        self.assertEqual(os.listdir(self.folder / "tmp"), [])
        self.assertEqual("create-keychain" in self.calls, "delete-keychain" in self.calls)
        self.assertNotIn("secret-", result.stdout + result.stderr)
        return result

    def test_success_without_starting_what_was_built(self):
        for what, identity, output in [
            ("homebrew", "A1", "downloads/Freight-Commander-1.2.3.dmg"),
            ("cli", "A1", "downloads/freight-cli-1.2.3.zip"),
            ("app-store", "A2", "app-store/Freight-Commander-1.2.3.pkg"),
        ]:
            with self.subTest(what):
                result = self.package(what)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertRegex(self.calls, f"--sign {identity} .*--options runtime")
                self.assertTrue((self.project / "build/release" / output).exists())
                self.assertFalse(self.mark.exists(), "something from the build was started")
        # The keychain is gone before the upload.
        self.assertRegex(self.calls, r"(?s)delete-keychain.*release\.py upload")

    def test_the_terminal_app_comes_with_completions_and_manual(self):
        self.assertEqual(self.package().returncode, 0)
        with zipfile.ZipFile(self.project / "build/release/downloads/freight-cli-1.2.3.zip") as file:
            names = {name.partition("/")[2] for name in file.namelist() if not name.endswith("/")}
        pages = {path.name for path in (release.ROOT / "tui/generated").glob("*.1")}
        self.assertIn("freight.1", pages)
        # Whatever the formula installs has to be there.
        self.assertEqual(names, {
            "freight", "LICENSE", "Licenses.txt", "completions/_freight", "completions/freight.bash",
            "completions/freight.fish", *(f"man/{page}" for page in pages),
        })  # fmt: skip
        formula = release.render_formula("1.2.3", "0" * 64)
        for name in re.findall(r'"(completions/[^"]+)"', formula):
            self.assertIn(name, names)
        self.assertIn('man1.install Dir["man/*.1"]', formula)
        # Homebrew only finds LICENSE by itself.
        self.assertIn('prefix.install "Licenses.txt"', formula)

    def test_the_mark_works(self):
        result = self.package(SIGN="dry-run")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue(self.mark.exists())
        self.assertNotIn("security", self.calls)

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

    def test_never_uses_the_keychain_of_a_person(self):
        result = self.package(GITHUB_ACTIONS="")
        self.assertIn("only on GitHub", result.stderr)
        self.assertNotIn("security", self.calls)

    def test_refuses_a_build_among_the_scripts(self):
        inside = self.project / "build/files"
        shutil.copytree(self.env["UNSIGNED"], inside)
        for unsigned in (str(inside), "build/files", ""):
            with self.subTest(unsigned):
                self.assertIn("UNSIGNED", self.package(UNSIGNED=unsigned).stderr)
                self.assertNotIn("security", self.calls)

    def test_refuses_an_app_with_another_name_or_version(self):
        info = Path(self.env["UNSIGNED"], "app-store/Freight Commander.app/Contents/Info.plist")
        for key in INFO:
            info.write_bytes(plistlib.dumps({**INFO, key: "other"}))
            with self.subTest(key):
                self.assertIn(f"{key} in Info.plist", self.package("app-store").stderr)


if __name__ == "__main__":
    unittest.main()
