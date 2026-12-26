"""What a commit needs before anything is built from it (SPEC-0015 R26, R33, R34)."""

from __future__ import annotations

import json
import re
import shutil
import subprocess
import tempfile
import unittest
from datetime import date
from pathlib import Path

import support
import tag_release
import workflow

RELEASE = workflow.read("release.yml")
CI = workflow.read("ci.yml")
SMOKE = workflow.read("smoke-gate.yml")
VERSION = "1.2.3"
TAG = f"v{VERSION}"


class Repository:
    """A made-up repository whose `main` ends with the commit of a release, and its GitHub."""

    def __init__(self, folder: Path) -> None:
        self.github = workflow.GitHub(folder / "github")
        self.work = folder / "candidate"
        shutil.copytree(
            support.TOOL_DIR,
            self.work / "tools" / "seeky-release",
            ignore=shutil.ignore_patterns("tests", "__pycache__"),
        )
        self.write_exception("Approved by somebody until 2999-12-31; remove after an update")
        self.git("init", "--quiet", "--initial-branch=main")
        self.write_version("1.2.2")
        self.first = self.save("the version before")
        self.write_version(VERSION)
        self.commit = self.save("the release")
        self.git("tag", TAG)
        origin = folder / "origin.git"
        subprocess.run(["git", "clone", "--quiet", "--bare", self.work, origin], check=True)
        self.git("remote", "add", "origin", str(origin))
        self.runs()

    def git(self, *arguments: str) -> str:
        identity = ["-c", "user.name=made-up", "-c", "user.email=made-up@example.com"]
        done = subprocess.run(
            ["git", *identity, *arguments], cwd=self.work, check=True, capture_output=True, text=True
        )
        return done.stdout.strip()

    def save(self, message: str) -> str:
        self.git("add", "--all")
        self.git("commit", "--quiet", "-m", message)
        return self.git("rev-parse", "HEAD")

    def write_exception(self, reason: str) -> None:
        text = f'[advisories]\nignore = [{{ id = "RUSTSEC-2027-0001", reason = "{reason}" }}]\n'
        (self.work / "deny.toml").write_text(text, encoding="utf-8")

    def write_version(self, cargo: str, frontend: str | None = None) -> None:
        (self.work / "apps" / "desktop").mkdir(parents=True, exist_ok=True)
        text = f'[workspace.package]\nversion = "{cargo}"\n'
        (self.work / "Cargo.toml").write_text(text, encoding="utf-8")
        package = json.dumps({"version": frontend or cargo})
        (self.work / "apps" / "desktop" / "package.json").write_text(package, encoding="utf-8")

    def runs(self, **changes: dict[str, str] | None) -> None:
        """A green run of each workflow for the commit, but for what a test changes."""

        runs = []
        for name, change in {"ci": {}, "smoke": {}, **changes}.items():
            if change is not None:
                run = {"headSha": self.commit, "event": "push", "conclusion": "success"}
                kind = {"ci": "ci.yml", "smoke": "smoke-gate.yml"}[name]
                runs.append({"workflow": kind, "headBranch": "main", **run, **change})
        self.github.change(runs=runs)

    def preflight(self, tag: str = TAG) -> tuple[str | None, dict[str, str]]:
        """The first job, as a tag starts it."""

        return self._preflight("push", {"inputs.tag": "", "inputs.publish": ""}, tag)

    def by_hand(self, tag: str, publish: str) -> tuple[str | None, dict[str, str]]:
        """The first job, as somebody starts it on a branch."""

        return self._preflight(
            "workflow_dispatch", {"inputs.tag": tag, "inputs.publish": publish}, "a-branch"
        )

    def _preflight(
        self, event: str, inputs: dict[str, str], name: str
    ) -> tuple[str | None, dict[str, str]]:
        values = {"github.token": "made-up", "github.event_name": event, **inputs}
        job = RELEASE["jobs"]["preflight"]
        return self.github.run_job(job, self.work, values, {"GITHUB_REF_NAME": name})


class PreflightTest(unittest.TestCase):
    def repository(self) -> Repository:
        temporary = tempfile.TemporaryDirectory(prefix="seeky-preflight-", ignore_cleanup_errors=True)
        self.addCleanup(temporary.cleanup)
        return Repository(Path(temporary.name))

    def test_release_requires_green_ci_at_tag(self) -> None:
        """R34: a commit of `main` where CI and the smoke gate passed, each with a run of its own."""

        repository = self.repository()
        built = {"tag": TAG, "version": VERSION, "sha": repository.commit, "publish": "true"}
        for event in ("push", "workflow_dispatch"):
            repository.runs(ci={"event": event}, smoke={"event": event})
            failure, outputs = repository.preflight()
            self.assertIsNone(failure)
            self.assertEqual(outputs, built)

        # Both run for each commit of `main`, and nothing of what the spec names is passed over
        # there. A step that a pull request leaves out runs on `main`.
        for runs in (CI, SMOKE):
            self.assertEqual(runs["on"]["push"], {"branches": ["main"]})
        commands = {
            "format": ("cargo fmt --all --check", "npm run format:check"),
            "lint": (
                "cargo clippy --workspace --all-targets -- -D warnings",
                "cargo clippy --workspace --all-targets --features hw-tests -- -D warnings",
            ),
            "test": ("cargo test --workspace",),
            "deny": ("cargo deny check bans licenses advisories sources",),
            "web": ("npm run build", "npm run i18n:check"),
        }
        for name, expected in commands.items():
            job = CI["jobs"][name]
            self.assertIn(job.get("if"), (None, "github.event_name != 'pull_request'"))
            steps = {step["run"]: step for step in job["steps"] if "run" in step}
            for command in expected:
                self.assertIn(command, steps)
                self.assertNotIn("if", steps[command])
            for part in (job, *job["steps"]):
                self.assertNotIn("continue-on-error", part)

    def test_tag_workflow_blocks_on_red_ci(self) -> None:
        """R34: without those runs the first job fails, and all others wait for it."""

        repository = self.repository()
        for name in ("ci", "smoke"):
            for change in (
                None,
                {"conclusion": "failure"},
                {"conclusion": "cancelled"},
                # It still runs.
                {"conclusion": ""},
                # It passes over the tests.
                {"event": "pull_request", "headBranch": "a-branch"},
                {"headSha": repository.first},
            ):
                with self.subTest(name, change=change):
                    repository.runs(**{name: change})
                    failure, outputs = repository.preflight()
                    self.assertIn("has no green run", failure or "")
                    self.assertEqual(outputs, {})
        repository.runs()
        repository.github.change(fault="run list")
        self.assertIsNotNone(repository.preflight()[0])
        for name, job in RELEASE["jobs"].items():
            if name != "preflight":
                self.assertIn("preflight", job["needs"])

    def test_deny_ignores_have_justification_and_expiry(self) -> None:
        """R26: an exception for a known defect says who approved it, until when, and what ends
        it. After that day nothing is built, not even a trial."""

        # Without the day of today, so that no build of CI turns red by the calendar.
        real = (support.REPO_ROOT / "deny.toml").read_text(encoding="utf-8")
        tag_release.refuse_exceptions(real, date.min)

        text = '[advisories]\nignore = [{ id = "a", reason = "%s" }]'
        good = "Approved by somebody until 2027-03-31; remove after an update"
        tag_release.refuse_exceptions("[advisories]", date.min)
        tag_release.refuse_exceptions(text % good, date(2027, 3, 31))
        with self.assertRaisesRegex(SystemExit, "for a ended on 2027-03-31"):
            tag_release.refuse_exceptions(text % good, date(2027, 4, 1))
        for bad in (
            text % "Approved by somebody; remove after an update",
            text % "Approved until 2027-03-31; remove after an update",
            text % "Approved by somebody until 2027-03-31",
            text % "Approved by somebody until 2027-02-30; remove after an update",
            '[advisories]\nignore = ["RUSTSEC-2027-0001"]',
            '[advisories]\nignore = [{ id = "a" }]',
            '[advisories]\nignore = [{ crate = "a@1.0.0" }]',
        ):
            with self.subTest(bad), self.assertRaisesRegex(SystemExit, "why and until when"):
                tag_release.refuse_exceptions(bad, date.min)

        repository = self.repository()
        repository.write_exception("Approved by somebody until 2000-01-01; remove after an update")
        self.assertIn("ended on", repository.preflight()[0] or "")
        self.assertIn("ended on", repository.by_hand("", "false")[0] or "")

    def test_a_tag_that_does_not_fit_is_refused(self) -> None:
        """R33: the form of the tag, both versions, `main`, and no public release yet."""

        repository = self.repository()
        for tag, version in (("v1.2", "1.2"), ("1.2.3", VERSION), ("v1.2.3-rc.1", "1.2.3-rc.1")):
            with self.subTest(tag):
                repository.write_version(version)
                self.assertIn("is not v<major>", repository.preflight(tag)[0] or "")
        for cargo, frontend in ((VERSION, "1.2.2"), ("1.2.2", VERSION)):
            repository.write_version(cargo, frontend)
            self.assertIn("disagrees", repository.preflight()[0] or "")
        repository.write_version(VERSION)
        repository.github.change(release={"tag": TAG, "draft": False, "notes": ""})
        self.assertIn("already has a public release", repository.preflight()[0] or "")
        repository.github.change(release={"tag": TAG, "draft": True, "notes": ""})
        self.assertIsNone(repository.preflight()[0])

        repository.commit = repository.git("commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", "aside")
        repository.git("checkout", "--quiet", repository.commit)
        repository.runs()
        self.assertIn("commit on main", repository.preflight()[0] or "")

    def test_a_trial_needs_no_tag_and_only_a_tag_can_be_published(self) -> None:
        """R33: a release can be tried before its tag exists, from any branch."""

        repository = self.repository()
        for tag, publish in ((TAG, "false"), (TAG, "true")):
            failure, outputs = repository.by_hand(tag, publish)
            self.assertIsNone(failure)
            self.assertEqual((outputs["tag"], outputs["publish"]), (tag, publish))

        aside = repository.git("commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", "beside main")
        repository.git("checkout", "--quiet", aside)
        repository.runs(ci=None, smoke=None)
        failure, outputs = repository.by_hand("", "false")
        self.assertIsNone(failure)
        self.assertEqual(outputs, {"tag": "", "version": VERSION, "sha": aside, "publish": "false"})
        self.assertIn("only a tag", repository.by_hand("", "true")[0] or "")
        repository.write_version(VERSION, "1.2.2")
        self.assertIn("disagrees", repository.by_hand("", "false")[0] or "")

    def test_builder_images_are_pinned_and_recorded(self) -> None:
        """R34: no image that changes its name's meaning, and the notes say which ones it were."""

        repository = self.repository()
        failure, outputs = repository.github.run_job(RELEASE["jobs"]["plan"], repository.work, {})
        self.assertIsNone(failure)
        builds = json.loads(outputs["matrix"])["include"]
        self.assertEqual(RELEASE["jobs"]["bundle"]["runs-on"], "${{ matrix.runner }}")
        images = [build["runner"] for build in builds]
        images += [job["runs-on"] for name, job in RELEASE["jobs"].items() if name != "bundle"]
        for image in images:
            self.assertRegex(image, r"^(windows|ubuntu)-\d+(\.\d+)?$")
        artifacts = [
            {
                "build": build["id"],
                "format": kind,
                "file": f"seeky.{kind}",
                "signature": {"state": "unsigned", "reason": "no certificate"},
                "builder": {"runner_label": build["runner"], "image_version": f"2027.{number}"},
            }
            for number, build in enumerate(builds)
            for kind in build["bundles"].split(",")
        ]
        text = tag_release.notes(VERSION, repository.commit, artifacts, "- A change.")
        self.assertTrue(
            text.endswith(
                f"\nBuilt from {repository.commit} on `ubuntu-24.04` (2027.1) and"
                " `windows-2025` (2027.0).\n"
            ),
            text[-200:],
        )

    def test_smoke_gate_on_main_compares_with_the_last_commit_that_passed(self) -> None:
        """R34: a drop that was merged all the same does not become what the next one is measured
        by, and a change that a pull request was allowed to make stays allowed."""

        steps = [step for step in SMOKE["jobs"]["smoke-gate"]["steps"] if step.get("id") == "state"]
        job = {**SMOKE["jobs"]["smoke-gate"], "steps": steps}
        repository = self.repository()
        passed = {"smoke": {"headSha": repository.first}}
        red = {"smoke": {"conclusion": "failure"}}
        fork = {"smoke": {"headSha": repository.first, "event": "pull_request"}}
        allowed = {"labels": ["smoke-rebaseline"], "body": "Text\nsmoke-rebaseline: ADR-0123\n"}
        asked = {**allowed, "labels": []}

        def resolve(event: str, adr: str = "") -> tuple[str | None, dict[str, str]]:
            values = {
                "github.event_name": event,
                "github.token": "made-up",
                "inputs.allow_config_change": adr,
                "contains(github.event.pull_request.labels.*.name, 'smoke-rebaseline')": "false",
                "github.event.pull_request.body": "",
            }
            environment = {"SMOKE_SET": "Cargo.toml"}
            return repository.github.run_job(job, repository.work.parent, values, environment)

        second = repository.commit
        third = repository.git("commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", "a third")
        repository.git("reset", "--quiet", "--hard", third)
        repository.git("push", "--quiet", "origin", "HEAD:main")
        for name, event, runs, pull, expected in (
            ("the last one that passed", "push", passed, None, (repository.first, "")),
            ("by hand on main", "workflow_dispatch", passed, None, (repository.first, "")),
            ("none passed yet", "push", red, None, (second, "")),
            ("a green run of a pull request", "push", fork, None, (second, "")),
            ("a change that was allowed", "push", passed, allowed, (repository.first, "ADR-0123")),
            ("a change that was not", "push", passed, asked, (repository.first, "")),
        ):
            with self.subTest(name):
                repository.runs(ci=None, **runs)
                repository.github.change(pulls={third: [pull]} if pull else {})
                failure, outputs = resolve(event)
                self.assertIsNone(failure)
                found = (outputs["main_sha"], outputs["allow_config_change"])
                self.assertEqual(found, expected)

        # A pull request, and a run by hand on its branch, are compared with `main` as it is.
        aside = repository.git("commit-tree", "HEAD^{tree}", "-p", second, "-m", "beside main")
        repository.git("checkout", "--quiet", aside)
        for event in ("pull_request", "workflow_dispatch"):
            failure, outputs = resolve(event, "ADR-0456" if event == "workflow_dispatch" else "")
            self.assertIsNone(failure)
            self.assertEqual(outputs["main_sha"], third)
        self.assertEqual(outputs["allow_config_change"], "ADR-0456")


if __name__ == "__main__":
    unittest.main()
