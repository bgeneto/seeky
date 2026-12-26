"""The workflow that builds and publishes a release (SPEC-0015 R12, R25, R33, R34).

The scripts of `release.yml` run here as they are, in a temporary folder, with made-up installers
and a made-up GitHub.
"""

from __future__ import annotations

import json
import re
import shutil
import tempfile
import unittest
from pathlib import Path
from typing import Any, Callable

import support
import workflow

RELEASE = workflow.read("release.yml")
CI = workflow.read("ci.yml")
JOBS = RELEASE["jobs"]
ASSEMBLE = JOBS["assemble"]
PUBLISH = JOBS["publish"]

VERSION = "1.2.3"
TAG = f"v{VERSION}"
CHANGELOG = f"# Changelog\n\n## Unreleased\n\n## {VERSION} - 2027-01-02\n\n- A change.\n\n## 1.2.2\n"
INSTALLERS = {
    "msi": f"Seeky_{VERSION}_x64_en-US.msi",
    "nsis": f"Seeky_{VERSION}_x64-setup.exe",
    "appimage": f"Seeky_{VERSION}_amd64.AppImage",
    "deb": f"Seeky_{VERSION}_amd64.deb",
    "rpm": f"Seeky-{VERSION}-1.x86_64.rpm",
}
CONTENTS = {name: f"the contents of {name}".encode() for name in INSTALLERS.values()}
SUMS = "".join(
    f"{support.release.sha256_bytes(CONTENTS[name])}  {name}\n" for name in sorted(CONTENTS)
)
VALUES = {
    "needs.preflight.outputs.tag": TAG,
    "needs.preflight.outputs.version": VERSION,
    "needs.preflight.outputs.sha": support.COMMIT,
    "github.token": "made-up",
}
PUBLIC = {"draft": False, "notes": "from before"}
# More releases than `gh release list` gives when nobody says how many.
ASSET_RELEASES = {f"assets-stable-2026.12.11.{number}": PUBLIC for number in range(40)}


class Release:
    """The folder of the jobs that gather and publish, after good builds, and a made-up GitHub."""

    def __init__(self, folder: Path, builds: Path) -> None:
        self.github = workflow.GitHub(folder / "github")
        self.work = folder / "work"
        shutil.copytree(builds, self.work / "incoming")
        tools = self.work / "tools" / "seeky-release"
        shutil.copytree(support.TOOL_DIR, tools, ignore=shutil.ignore_patterns("tests", "__pycache__"))
        (self.work / "CHANGELOG.md").write_text(CHANGELOG, encoding="utf-8")
        self.github.change(tags={TAG: support.COMMIT})

    def assemble(self, **values: str) -> str | None:
        failure, _ = self.github.run_job(ASSEMBLE, self.work, {**VALUES, **values})
        return failure

    def publish(self) -> str | None:
        failure = self.assemble()
        if failure is None:
            failure, _ = self.github.run_job(PUBLISH, self.work, VALUES)
        return failure

    def installer(self, kind: str) -> Path:
        return next(self.work.glob(f"incoming/*/{INSTALLERS[kind]}"))

    def measured(self, kind: str) -> tuple[Path, dict[str, Any], dict[str, Any]]:
        """The measurement of a build, and in it the entry of one installer."""

        path = self.installer(kind).with_name("measure.json")
        measure = json.loads(path.read_text(encoding="utf-8"))
        return path, measure, next(a for a in measure["artifacts"] if a["format"] == kind)

    def measure(self, kind: str, **changes: Any) -> None:
        path, measure, artifact = self.measured(kind)
        artifact.update(changes)
        path.write_text(json.dumps(measure), encoding="utf-8")

    def on_github(self, *, draft: bool, files: dict[str, bytes]) -> None:
        assets = self.github.folder / "assets"
        assets.mkdir()
        for name, content in files.items():
            (assets / name).write_bytes(content)
        self.github.change(releases={TAG: {"draft": draft, "notes": "from before"}})

    def files(self) -> dict[str, bytes]:
        assets = self.github.folder / "assets"
        return {path.name: path.read_bytes() for path in assets.glob("*")}

    def is_public(self) -> bool:
        release = self.github.read()["releases"].get(TAG)
        return release is not None and not release["draft"]


class ReleaseWorkflowTest(unittest.TestCase):
    builds: Path

    @classmethod
    def setUpClass(cls) -> None:
        """Measure made-up installers with the scripts of the job that builds."""

        temporary = tempfile.TemporaryDirectory(prefix="seeky-workflow-")
        cls.addClassCleanup(temporary.cleanup)
        folder = Path(temporary.name)
        cls.builds = folder / "builds"
        github = workflow.GitHub(folder / "github")
        failure, outputs = github.run_job(JOBS["plan"], folder, {})
        assert failure is None, failure
        names = ("Measure the bundles", "Assert D1")
        steps = [step for step in JOBS["bundle"]["steps"] if step.get("name", "").startswith(names)]
        assert len(steps) == len(names)
        for build in json.loads(outputs["matrix"])["include"]:
            for kind in build["bundles"].split(","):
                made = folder / "target" / build["target"] / "release" / "bundle" / kind
                made.mkdir(parents=True)
                (made / INSTALLERS[kind]).write_bytes(CONTENTS[INSTALLERS[kind]])
            values = {**VALUES, **{f"matrix.{key}": value for key, value in build.items()}}
            job = {**JOBS["bundle"], "steps": steps}
            failure, _ = github.run_job(job, folder, values, {"ImageVersion": "20270101.1"})
            assert failure is None, failure
            measured = folder / "target" / "release-bundles" / build["id"]
            shutil.copytree(measured, cls.builds / measured.name)

    def release(self) -> Release:
        temporary = tempfile.TemporaryDirectory(prefix="seeky-workflow-")
        self.addCleanup(temporary.cleanup)
        return Release(Path(temporary.name), self.builds)

    def test_tag_push_publishes_verified_artifacts(self) -> None:
        """R33: nobody can see the release before its files were read back and compared."""

        self.assertEqual(RELEASE["on"]["push"], {"tags": ["v*"]})
        # The second time a run before it stopped in the middle, with an older installer.
        for left in (None, {INSTALLERS["msi"]: b"older"}):
            with self.subTest(left=left):
                release = self.release()
                if left is not None:
                    release.on_github(draft=True, files=left)
                self.assertIsNone(release.publish())
                self.assertTrue(release.is_public())
                self.assertEqual(release.files(), {**CONTENTS, "SHA256SUMS.txt": SUMS.encode()})
                calls = release.github.read()["calls"]
                self.assertEqual(
                    [call[0] for call in calls],
                    [
                        "release list",
                        "release create" if left is None else "release edit",
                        "release upload",
                        "release download",
                        "api",
                        "release edit",
                    ],
                )
                self.assertNotIn("--draft=false", calls[1])
                asked = f"repos/made-up/seeky/commits/tags/{TAG}"
                self.assertEqual(calls[-2][1:], [asked, "--jq", ".sha"])
                self.assertEqual(calls[-1][1:], [TAG, "--draft=false", "--latest"])
                notes = release.github.read()["releases"][TAG]["notes"]
                for part in (*INSTALLERS.values(), "## Install\n", "## Instalação\n", "A change."):
                    self.assertIn(part, notes)

    def test_release_workflow_fails_closed(self) -> None:
        """R33: whatever goes wrong, no release becomes public and a public one stays as it is."""

        def installer(change: Callable[[bytes], bytes]) -> Callable[[Release], None]:
            def apply(release: Release) -> None:
                path = release.installer("deb")
                path.write_bytes(change(path.read_bytes()))

            return apply

        def build(**changes: Any) -> Callable[[Release], None]:
            def apply(release: Release) -> None:
                path, measure, _ = release.measured("rpm")
                path.write_text(json.dumps({**measure, **changes}), encoding="utf-8")

            return apply

        def twice(release: Release) -> None:
            shutil.copytree(release.installer("msi").parent, release.work / "incoming" / "again")

        def fault(name: str) -> Callable[[Release], None]:
            return lambda release: release.github.change(fault=name)

        cases: dict[str, Callable[[Release], None]] = {
            "no build": lambda release: shutil.rmtree(release.work / "incoming"),
            "a system without a build": lambda release: shutil.rmtree(release.installer("msi").parent),
            "a build of another commit": build(commit="f" * 40),
            "a build without its image": build(
                builder={"runner_label": "ubuntu-24.04", "image_version": ""}
            ),
            "a build twice": twice,
            "an installer is missing": lambda release: release.installer("deb").unlink(),
            "an installer is cut": installer(lambda content: content[:-1]),
            "an installer is changed": installer(lambda content: content[::-1]),
            "an installer is too large": lambda release: release.measure("deb", d1="fail"),
            "a kind nobody expects": lambda release: release.measure("deb", format="snap"),
            "a version without changes": lambda release: (release.work / "CHANGELOG.md").write_text(
                "# Changelog\n\n## 1.2.2\n", encoding="utf-8"
            ),
            "a claim without a report": lambda release: (release.work / "CHANGELOG.md").write_text(
                CHANGELOG.replace("A change.", "It is faster."), encoding="utf-8"
            ),
            "a signature nobody declared": lambda release: release.measure("deb", signature={}),
            "a file of another run in the draft": lambda release: release.on_github(
                draft=True, files={"Seeky_1.2.2_x64-setup.exe": b"older"}
            ),
            "the list of releases cannot be read": fault("release list"),
            "no draft": fault("release create"),
            "the upload fails": fault("release upload"),
            "the files cannot be read back": fault("release download"),
            "a file comes back damaged": fault("a damaged file"),
            "an older run comes back, whole in itself": fault("an older run"),
        }
        for name, change in cases.items():
            with self.subTest(name):
                release = self.release()
                change(release)
                self.assertIsNotNone(release.publish())
                self.assertFalse(release.is_public())

        release = self.release()
        release.on_github(draft=False, files={"SHA256SUMS.txt": b"as published"})
        self.assertIn(f"the public release {TAG} has the same version", release.publish() or "")
        self.assertEqual(release.files(), {"SHA256SUMS.txt": b"as published"})
        self.assertEqual(release.github.read()["releases"][TAG]["notes"], "from before")

        # A newer version stays the newest one. Its numbers count, not its letters.
        for newer in ("v1.2.4", "v1.10.0"):
            with self.subTest(newer=newer):
                release = self.release()
                release.github.change(releases={**ASSET_RELEASES, newer: PUBLIC})
                failure = release.publish() or ""
                self.assertIn(f"the public release {newer} is a newer version than {TAG}", failure)
                asked = [call[0] for call in release.github.read()["calls"]]
                self.assertEqual(asked, ["release list"])

        # An older version, assets, and a draft of another version do not stand in the way.
        release = self.release()
        draft = {"draft": True, "notes": ""}
        others = {"v1.2.2": PUBLIC, **ASSET_RELEASES, "v1.3.0": draft}
        release.github.change(releases=others)
        self.assertIsNone(release.publish())
        self.assertTrue(release.is_public())

        # The builds take long. The tag is read again right before the release becomes public.
        for tags, message in (({TAG: "f" * 40}, "now points at"), ({}, "cannot be read")):
            with self.subTest(tags=tags):
                release = self.release()
                release.github.change(tags=tags)
                self.assertIn(message, release.publish() or "")
                self.assertTrue(release.github.read()["releases"][TAG]["draft"])

        # A file that is damaged on the way from the job that checked it to the one that publishes.
        release = self.release()
        self.assertIsNone(release.assemble())
        damaged = release.work / "dist" / INSTALLERS["deb"]
        damaged.write_bytes(damaged.read_bytes()[::-1])
        failure, _ = release.github.run_job(PUBLISH, release.work, VALUES)
        self.assertIn("digest mismatch", failure or "")
        self.assertFalse(release.is_public())

        # A job runs only after all jobs before it, and no failure is passed over.
        self.assertEqual(JOBS["plan"]["needs"], ["preflight"])
        self.assertEqual(JOBS["bundle"]["needs"], ["preflight", "plan"])
        self.assertEqual(ASSEMBLE["needs"], ["preflight", "plan", "bundle"])
        self.assertEqual(PUBLISH["needs"], ["preflight", "assemble"])
        # Every job takes the commit that the first one looked at, and what was gathered is what
        # is published.
        for job in (JOBS["bundle"], ASSEMBLE, PUBLISH):
            checkout = next(step for step in job["steps"] if "actions/checkout" in step.get("uses", ""))
            self.assertEqual(checkout["with"]["ref"], "${{ needs.preflight.outputs.sha }}")
        kept, taken = (
            next(step["with"] for step in job["steps"] if f"{action}-artifact" in step.get("uses", ""))
            for job, action in ((ASSEMBLE, "upload"), (PUBLISH, "download"))
        )
        self.assertEqual((kept["name"], kept["path"]), (taken["name"], taken["path"]))
        for name, job in JOBS.items():
            for part in (job, *job["steps"]):
                self.assertNotIn("continue-on-error", part)
            self.assertNotRegex(job.get("if", ""), r"always|failure|cancelled")

    def test_a_trial_gathers_the_files_and_publishes_nothing(self) -> None:
        """R33: without a tag. What stands under Unreleased comes first: the version can be the one
        that is public already."""

        self.assertEqual(PUBLISH["if"], "needs.preflight.outputs.publish == 'true'")
        no_tag = {"needs.preflight.outputs.tag": ""}
        for changelog, expected in (
            (CHANGELOG, "- A change."),
            ("# Changelog\n\n## Unreleased\n\n- A new one.\n\n## 1.2.2\n\n- Old.\n", "- A new one."),
            (CHANGELOG.replace("Unreleased\n", "Unreleased\n\n- A new one.\n"), "- A new one."),
        ):
            release = self.release()
            (release.work / "CHANGELOG.md").write_text(changelog, encoding="utf-8")
            self.assertIsNone(release.assemble(**no_tag))
            files = {path.name for path in (release.work / "dist").iterdir()}
            self.assertEqual(files, {*CONTENTS, "SHA256SUMS.txt", "release-notes.md"})
            summary = (release.github.folder / "summary.md").read_text(encoding="utf-8")
            self.assertIn(f"## Changes\n\n{expected}\n\nFull changelog", summary)
            self.assertEqual(release.github.read()["calls"], [])

        # The version of a tag needs a section of its own that says something.
        for changelog in ("## Unreleased\n\n- A new one.\n", f"## {VERSION}\n\n## 1.2.2\n\n- Old.\n"):
            release = self.release()
            (release.work / "CHANGELOG.md").write_text(changelog, encoding="utf-8")
            self.assertIn("says nothing about 1.2.3", release.assemble() or "")

    def test_a_bundle_over_the_budget_fails_its_build(self) -> None:
        """R5, R33: the size is looked at where the installer is made."""

        release = self.release()
        path, measure, artifact = release.measured("msi")
        artifact["d1_budget_bytes"] = artifact["bytes"] - 1
        folder = release.work / "target" / "release-bundles" / "windows-x86_64"
        folder.mkdir(parents=True)
        (folder / path.name).write_text(json.dumps(measure), encoding="utf-8")
        steps = [s for s in JOBS["bundle"]["steps"] if s.get("name", "").startswith("Assert D1")]
        job = {**JOBS["bundle"], "steps": steps}
        values = {**VALUES, "matrix.id": "windows-x86_64"}
        failure, _ = release.github.run_job(job, release.work, values)
        self.assertIn("D1 MISS", failure or "")

    def test_build_jobs_have_read_only_tokens(self) -> None:
        """R33: only the job that publishes can write, and it builds nothing."""

        self.assertEqual(set(RELEASE["permissions"].values()), {"read"})
        writing = [
            name
            for name, job in JOBS.items()
            if "read" not in job.get("permissions", RELEASE["permissions"]).values()
            or "write" in job.get("permissions", RELEASE["permissions"]).values()
        ]
        self.assertEqual(writing, ["publish"])
        self.assertEqual(PUBLISH["permissions"], {"contents": "write"})
        for step in PUBLISH["steps"]:
            self.assertNotRegex(step.get("run", ""), r"\b(cargo|npm|rustup|apt-get)\b")
        # The token is the one that GitHub makes for the run, and the builds do not get it.
        self.assertNotIn("secrets.", json.dumps(RELEASE))
        self.assertNotIn("github.token", json.dumps(JOBS["bundle"]))

    def test_cargo_deny_licenses_green_at_tag(self) -> None:
        """R25: a green CI, which a tag needs, always includes the check of the licenses."""

        self.assertIn("main", CI["on"]["push"]["branches"])
        deny = CI["jobs"]["deny"]
        steps = [step for step in deny["steps"] if step.get("run", "").startswith("cargo deny check")]
        self.assertEqual(len(steps), 1)
        self.assertLessEqual(
            {"bans", "licenses", "advisories", "sources"}, set(steps[0]["run"].split())
        )
        # A job that is passed over leaves the run green.
        for part in (deny, steps[0]):
            self.assertNotIn("if", part)
            self.assertNotIn("continue-on-error", part)

    def test_installer_and_asset_signatures_are_distinct(self) -> None:
        """R12, R19: what signs an installer never decides which download the program accepts."""

        # The program accepts only what the manifest names that is a part of the program itself.
        provision = support.REPO_ROOT / "crates" / "seeky-provision"
        trusted = (provision / "src" / "trusted.rs").read_text(encoding="utf-8")
        parts = re.findall(r'include_bytes!\("(.*?)"\)', trusted.split("#[cfg(test)]")[0])
        self.assertEqual(parts, ["../manifests/stable.json"])
        # That manifest has no place for a signature, a certificate, or a key.
        fields: set[str] = set()

        def note(value: Any) -> None:
            if isinstance(value, dict):
                fields.update(value)
            for part in value.values() if isinstance(value, dict) else value:
                if isinstance(part, (dict, list)):
                    note(part)

        note(json.loads((provision / "manifests" / "stable.json").read_text(encoding="utf-8")))
        self.assertIn("sha256", fields)
        for field in fields:
            self.assertNotRegex(field, r"sign|cert|key|thumb")
        # No code of the program looks at the signature of an installer.
        words = "authenticode|wintrust|winverifytrust|thumbprint|codesign|notariz"
        for folder, found in (
            ("crates/seeky-provision/src", f"{words}|certificate|x509"),
            ("crates/seeky-engine/src", words),
            ("apps/desktop/src-tauri/src", words),
        ):
            sources = list((support.REPO_ROOT / folder).rglob("*.rs"))
            self.assertTrue(sources, folder)
            for source in sources:
                code = source.read_text(encoding="utf-8").lower()
                self.assertIsNone(re.search(found, code), source.relative_to(support.REPO_ROOT))


if __name__ == "__main__":
    unittest.main()
