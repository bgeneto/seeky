"""The record of a release, and the comparison of the two builds (SPEC-0015 R1, R5, R7-R10,
R12, R14, R17, R18, R35).

The steps of `release.yml` run as they are, with made-up installers and a made-up GitHub.
"""

from __future__ import annotations

import copy
import fnmatch
import json
import re
import shutil
import tempfile
import tomllib
import unittest
from pathlib import Path
from typing import Any, Callable

import support  # before the two scripts, which it makes importable
import record
import tag_release
import workflow

RELEASE = workflow.read("release.yml")
JOBS = RELEASE["jobs"]
VERSION, INSTALLERS, CONTENTS = workflow.VERSION, workflow.INSTALLERS, workflow.CONTENTS
SYSTEMS = ("windows-x86_64", "linux-x86_64")
BOTH = ("first", "second")
MANIFEST = "crates/seeky-provision/manifests/stable.json"


def system_of(kind: str) -> str:
    return SYSTEMS[0] if kind in ("msi", "nsis") else SYSTEMS[1]


def committed(name: str) -> Any:
    return json.loads((support.REPO_ROOT / name).read_text(encoding="utf-8"))

# What ADR-0110 lets differ inside an installer: its table names each with its evidence.
MADE = {"msi": {"*.msi"}}


class ReleaseRecordTest(unittest.TestCase):
    builds: Path

    @classmethod
    def setUpClass(cls) -> None:
        temporary = tempfile.TemporaryDirectory(prefix="seeky-record-")
        cls.addClassCleanup(temporary.cleanup)
        cls.builds = workflow.measured_builds(Path(temporary.name))

    def release(self) -> workflow.Release:
        temporary = tempfile.TemporaryDirectory(prefix="seeky-record-")
        self.addCleanup(temporary.cleanup)
        return workflow.Release(Path(temporary.name), self.builds)

    def assembled(self) -> workflow.Release:
        release = self.release()
        self.assertIsNone(release.assemble())
        return release

    def refused(self, change: Callable[[workflow.Release], object]) -> str:
        """What the job says when it refuses after this change. Nothing to publish is there."""

        release = self.release()
        change(release)
        failure = release.assemble()
        self.assertIsNotNone(failure)
        for name in ("release.json", "SHA256SUMS.txt", "release-notes.md"):
            self.assertFalse((release.dist / name).exists(), name)
        return failure or ""

    def rejected(self, change: Callable[[workflow.Release], object]) -> str:
        """What the check of the builds says about this change. It is the same code as `refused`
        runs, without the job around it, for the many cases of one rule."""

        release = self.release()
        change(release)
        with self.assertRaises(SystemExit) as stopped:
            tag_release.assemble(release.work / "incoming", release.dist, support.COMMIT)
        self.assertFalse(release.dist.exists())
        return str(stopped.exception)

    def test_release_record_describes_every_file(self) -> None:
        """R7, R12: each installer with its size, digest, build, signature, and Seeky's own
        files; what signs an installer stands apart from what the program trusts."""

        release = self.assembled()
        written = release.record()
        self.assertEqual(
            list(written),
            "schema product version channel tag commit pdfium builds asset_trust artifacts".split(),
        )
        self.assertEqual(
            [written[key] for key in ("schema", "product", "version", "channel", "tag", "commit")],
            [1, "seeky", VERSION, "stable", workflow.TAG, support.COMMIT],
        )
        self.assertEqual(
            [(a["build"], a["format"]) for a in written["artifacts"]], list(tag_release.INSTALLERS)
        )
        for artifact in written["artifacts"]:
            kind = artifact["format"]
            content = (release.dist / artifact["file"]).read_bytes()
            self.assertEqual(artifact["file"], INSTALLERS[kind])
            self.assertEqual(artifact["bytes"], len(content))
            self.assertEqual(artifact["sha256"], workflow.sha256(content))
            self.assertEqual(artifact["signature"]["state"], "unsigned")
            self.assertTrue(artifact["signature"]["reason"])
            listed = workflow.listed(kind)
            self.assertEqual(
                artifact["files"],
                {name: listed["files"][name]["sha256"] for name in listed["ours"]},
            )
        self.assertFalse([key for key in written["asset_trust"] if re.search("sign|cert", key)])

    def test_release_record_is_deterministic(self) -> None:
        """R7: the same builds give the same bytes, in a fixed order."""

        first = (self.assembled().dist / "release.json").read_bytes()
        release = self.release()
        # The same builds, found in another order, with their lists written in another order.
        for number, system in enumerate(reversed(SYSTEMS)):
            for build in BOTH:
                folder = release.measurement(system, build).parent
                folder.rename(folder.with_name(f"{number}-{build}"))
        for path in release.work.rglob("measure.json"):
            measure = json.loads(path.read_text(encoding="utf-8"))
            measure["artifacts"].reverse()
            for artifact in measure["artifacts"]:
                contents = artifact["contents"]
                contents["files"] = dict(reversed(contents["files"].items()))
                contents["ours"].reverse()
            path.write_text(json.dumps(measure), encoding="utf-8")
        self.assertIsNone(release.assemble())
        self.assertEqual((release.dist / "release.json").read_bytes(), first)
        self.assertNotIn(b"\r", first)
        self.assertTrue(first.startswith(b'{\n  "schema": 1,\n'))
        self.assertTrue(first.endswith(b"}\n"))

    def test_release_record_omits_host_paths_and_identifiers(self) -> None:
        """R7, R10, R30: no folder, user, or time of day, and a secret or a folder of this
        machine stops the release without being printed."""

        release = self.assembled()
        text = (release.dist / "release.json").read_text(encoding="utf-8")
        for folder in (release.work, Path.home()):
            for form in (str(folder), folder.as_posix(), str(folder).replace("\\", "\\\\")):
                self.assertNotIn(form.lower(), text.lower())
        self.assertNotRegex(text, r"\d{2}:\d{2}")

        secret = "ghp_" + "a1B2" * 9

        def toolchain(value: str) -> Callable[[workflow.Release], None]:
            return lambda r: r.change(
                SYSTEMS[1], lambda m: m["toolchain"].update(rust=value), *BOTH
            )

        def changes(value: str) -> Callable[[workflow.Release], object]:
            return lambda r: (r.work / "CHANGELOG.md").write_text(
                workflow.CHANGELOG.replace("A change.", value), encoding="utf-8"
            )

        home = str(Path.home())
        for name, change, message in (
            ("a secret in the record", toolchain(secret), "release.json has a secret"),
            ("a folder in the record", toolchain(home), "release.json has a folder of the builder"),
            ("a secret in the notes", changes(secret), "release-notes.md has a secret"),
            (
                "a folder in the notes",
                changes(f"- Built in {home}."),
                "release-notes.md has a folder of the builder",
            ),
        ):
            with self.subTest(name):
                failure = self.refused(change)
                self.assertIn(message, failure)
                self.assertNotIn(secret, failure)
                self.assertNotIn(home, failure)

    def test_release_record_declares_minimum_os_and_runtime_deps(self) -> None:
        """R6: what must be on the system already, and that nobody tried the minimum."""

        config = committed("apps/desktop/src-tauri/tauri.linux.conf.json")["bundle"]["linux"]
        webview = ["webview2-evergreen"]
        expected = {
            "msi": ("10.0.17763", webview),
            "nsis": ("10.0.17763", webview),
            "appimage": ("ubuntu-24.04", []),
            "deb": ("ubuntu-24.04", config["deb"]["depends"]),
            "rpm": ("ubuntu-24.04", config["rpm"]["depends"]),
        }
        found = {
            a["format"]: (a["minimum_os"], a["needs"])
            for a in self.assembled().record()["artifacts"]
            if a["minimum_os_verified"] is False
        }
        self.assertEqual(found, expected)

    def test_release_record_names_the_committed_manifest(self) -> None:
        """R17: the list of models that is compiled into the program, and the PDFium."""

        written = self.assembled().record()
        manifest = committed(MANIFEST)
        self.assertEqual(
            written["asset_trust"],
            {
                "channel": manifest["channel"],
                "manifest_id": manifest["manifest_id"],
                "minimum_app_version": manifest["minimum_app_version"],
                "manifest_sha256": workflow.sha256((support.REPO_ROOT / MANIFEST).read_bytes()),
                "asset_release": f"assets-{manifest['manifest_id']}",
            },
        )
        pins = committed("tools/seeky-pdfium/pins.json")
        self.assertEqual(written["pdfium"], pins["pdfium"]["version"])

    def test_manifest_minimum_app_version_not_above_release(self) -> None:
        """R18: the list of models never asks for a newer Seeky than the one released."""

        def asks(minimum: str) -> Callable[[workflow.Release], None]:
            def change(release: workflow.Release) -> None:
                path = release.work / MANIFEST
                manifest = json.loads(path.read_text(encoding="utf-8"))
                manifest["minimum_app_version"] = minimum
                path.write_text(json.dumps(manifest), encoding="utf-8")

            return change

        release = self.release()
        asks(VERSION)(release)
        self.assertIsNone(release.assemble())
        # The numbers count, not the letters.
        for newer in ("1.2.4", "1.10.0", "10.0.0"):
            with self.subTest(newer):
                failure = self.refused(asks(newer))
                self.assertIn(f"asks for Seeky {newer} or newer, and this is {VERSION}", failure)

    def test_builds_cover_every_target_and_every_artifact(self) -> None:
        """R10: one first and one second build of each system, and no installer without one."""

        written = self.assembled().record()
        self.assertEqual([build["id"] for build in written["builds"]], list(SYSTEMS))
        for build in written["builds"]:
            made = [a["format"] for a in written["artifacts"] if a["build"] == build["id"]]
            self.assertEqual(sorted(made), sorted(build["formats"]))
            self.assertTrue(made)

        def artifacts(
            of: str, change: Callable[[list], object]
        ) -> Callable[[workflow.Release], None]:
            return lambda r: r.change(SYSTEMS[1], lambda m: change(m["artifacts"]), of)

        for build in BOTH:
            which = f"the {build} build of {SYSTEMS[1]}"
            missing = lambda r: shutil.rmtree(r.measurement(SYSTEMS[1], build).parent)
            twice = lambda r: shutil.copytree(
                r.measurement(SYSTEMS[1], build).parent, r.work / "incoming" / "again"
            )
            for name, change, message in (
                ("missing", missing, f"{which} is missing"),
                ("twice", twice, f"{which} is there twice"),
                ("without one installer", artifacts(build, list.pop), f"{which} should have"),
                (
                    "with a kind nobody expects",
                    artifacts(build, lambda a: a.append({**a[0], "format": "snap"})),
                    f"{which} should have",
                ),
                (
                    "with one kind twice",
                    artifacts(build, lambda a: a.append(a[0])),
                    f"{which} should have",
                ),
                (
                    "with an installer of another build",
                    artifacts(build, lambda a: a[0].update(build=SYSTEMS[0])),
                    f"{which}: {INSTALLERS['appimage']} names another build",
                ),
                (
                    "of a system nobody expects",
                    lambda r: r.change(
                        SYSTEMS[1], lambda m: m.update(build="macos-aarch64"), build
                    ),
                    f"the {build} build of macos-aarch64 is of a system that nobody expects",
                ),
            ):
                with self.subTest(name, build=build):
                    self.assertIn(message, self.rejected(change))

    def test_provenance_fields_are_complete(self) -> None:
        """R10: tools, lock files, and image of each build; whatever is not there stops it."""

        written = self.assembled().record()
        for build in written["builds"]:
            self.assertEqual(
                list(build),
                "id os arch target formats toolchain lockfiles builder source_date_epoch".split(),
            )
            self.assertEqual(build["toolchain"], workflow.TOOLCHAIN)
            self.assertEqual(
                build["lockfiles"],
                {
                    "cargo": workflow.sha256(b"made-up crates"),
                    "npm": workflow.sha256(b"made-up packages"),
                },
            )
            runner = "windows-2025" if build["os"] == "windows" else "ubuntu-24.04"
            self.assertEqual(
                build["builder"],
                {
                    "workflow": ".github/workflows/release.yml",
                    "run": "4711",
                    "attempt": "1",
                    "image": runner,
                    "image_version": "20270101.1",
                    "second_image_version": "20270101.1",
                },
            )
            self.assertEqual(build["source_date_epoch"], 1800000000)
            self.assertTrue(build["target"].startswith(build["arch"]))

        def without(group: str | None, key: str, value: object) -> Callable[[dict], object]:
            return lambda m: (m[group] if group else m).__setitem__(key, value)

        for change, message in (
            (without(None, "target", ""), "the target"),
            (without(None, "source_date_epoch", ""), "the time of the commit"),
            (without("run", "id", ""), "the run"),
            (without("run", "attempt", ""), "the attempt"),
            (without("run", "workflow", ""), "the workflow"),
            (without("builder", "runner_label", ""), "the image"),
            (without("builder", "image_version", ""), "the version of the image"),
            (without("toolchain", "rust", "unavailable"), "the version of rust"),
            (without("toolchain", "node", ""), "the version of node"),
            (without("toolchain", "npm", None), "the version of npm"),
            (without("toolchain", "python", ""), "the version of python"),
            (without("lockfiles", "cargo", ""), "the digest of the cargo lock file"),
            (without("lockfiles", "npm", "abc"), "the digest of the npm lock file"),
        ):
            for build in BOTH:
                with self.subTest(message, build=build):
                    failure = self.rejected(lambda r: r.change(SYSTEMS[0], change, build))
                    wanted = f"the {build} build of {SYSTEMS[0]} does not record {message}"
                    self.assertIn(wanted, failure)

        for name, changes in (
            ("no size", {"bytes": "17"}),
            ("an empty file", {"bytes": 0}),
            ("no digest", {"sha256": "abc"}),
            ("no list", {"contents": {}}),
            ("no file of Seeky", {"contents": {"files": {}, "ours": []}}),
            ("a file of Seeky without digest", {"contents": {"files": {}, "ours": ["seeky"]}}),
        ):
            for build in BOTH:
                with self.subTest(name, build=build):
                    failure = self.rejected(lambda r: r.measure("msi", build, **changes))
                    self.assertIn(f"the {build} build of {SYSTEMS[0]}", failure)
                    self.assertIn(INSTALLERS["msi"], failure)

    def test_signature_state_must_be_declared(self) -> None:
        """R14: the only state is `unsigned`, with a reason."""

        failure = self.refused(lambda r: r.measure("deb", "second", signature={}))
        self.assertIn("the signature of", failure)

        for signature in (
            None,
            {},
            "unsigned",
            {"state": "unsigned"},
            {"state": "unsigned", "reason": ""},
            {"state": "signed", "reason": "no certificate"},
            {"state": "unsigned", "reason": "no certificate", "by": "somebody"},
        ):
            for build in BOTH:
                with self.subTest(signature=signature, build=build):
                    failure = self.rejected(lambda r: r.measure("deb", build, signature=signature))
                    wanted = f"the {build} build of {SYSTEMS[1]}: the signature of"
                    self.assertIn(wanted, failure)

    def test_installer_size_gate_reports_exact_bytes(self) -> None:
        """R5: one constant, the one of the program's own look at it, and the exact size."""

        budget = record.INSTALLER_BUDGET_BYTES
        self.assertEqual(budget, 200_000_000)
        rust = support.REPO_ROOT / "crates" / "seeky-provision" / "src" / "selection.rs"
        [limit] = re.findall(
            r"const INSTALLER_LIMIT_BYTES: u64 = ([0-9_]+);", rust.read_text(encoding="utf-8")
        )
        self.assertEqual(budget, int(limit))
        self.assertEqual(record.over_budget([{"file": "a.deb", "bytes": budget}]), [])
        self.assertEqual(
            record.over_budget([{"file": "a.deb", "bytes": budget + 1}]),
            ["D1 MISS: a.deb is 200000001 bytes, 1 over the budget of 200000000 bytes"],
        )
        # The job that gathers looks at it again, at both builds.
        for build in BOTH:
            with self.subTest(build):
                failure = self.rejected(lambda r: r.measure("deb", build, bytes=budget + 1))
                self.assertIn("D1 MISS: " + INSTALLERS["deb"] + " is 200000001 bytes", failure)

    def test_sha256sums_is_sorted_and_path_free(self) -> None:
        """R9: one line for each installer and one for the record, sorted by name."""

        release = self.assembled()
        content = (release.dist / "SHA256SUMS.txt").read_bytes()
        names = sorted([*CONTENTS, "release.json"])
        expected = "".join(
            f"{workflow.sha256((release.dist / name).read_bytes())}  {name}\n" for name in names
        )
        self.assertEqual(content, expected.encode())

    def test_release_artifacts_match_the_matrix(self) -> None:
        """R1: one installer for each system, architecture, and format, and no other."""

        found = [
            (a["os"], a["arch"], a["format"]) for a in self.assembled().record()["artifacts"]
        ]
        self.assertEqual(
            sorted(found),
            [
                ("linux", "x86_64", "appimage"),
                ("linux", "x86_64", "deb"),
                ("linux", "x86_64", "rpm"),
                ("windows", "x86_64", "msi"),
                ("windows", "x86_64", "nsis"),
            ],
        )

    def test_version_sources_agree(self) -> None:
        """R8: the workspace version is the only one, and the others repeat it."""

        cargo = tomllib.loads((support.REPO_ROOT / "Cargo.toml").read_text(encoding="utf-8"))
        version = cargo["workspace"]["package"]["version"]
        self.assertEqual(committed("apps/desktop/package.json")["version"], version)
        configs = list((support.REPO_ROOT / "apps" / "desktop" / "src-tauri").glob("tauri*.json"))
        self.assertTrue(configs)
        for path in configs:
            config = json.loads(path.read_text(encoding="utf-8"))
            self.assertEqual(config.get("version", version), version, path.name)
        shell = support.REPO_ROOT / "apps" / "desktop" / "src-tauri" / "Cargo.toml"
        package = tomllib.loads(shell.read_text(encoding="utf-8"))["package"]
        self.assertEqual(package["version"], {"workspace": True})

    def test_rebuild_comparison_classifies_identical_and_differs(self) -> None:
        """R35: equal builds pass; a declared difference is one, and never `reproduced`."""

        first, second = self.measured(SYSTEMS[0])
        self.assertEqual(record.differences(first, second), [])
        msi, twin = first["artifacts"][0], second["artifacts"][0]
        self.assertEqual(record.reproducibility(msi, twin), {"status": "reproduced"})
        twin["sha256"] = "0" * 64
        self.assertEqual(record.differences(first, second), [])
        self.assertEqual(
            record.reproducibility(msi, twin),
            {"status": "declared_differences", "cause": record.DECLARED["msi"]},
        )
        self.assertEqual(set(record.DECLARED), {"msi", "nsis", "deb", "rpm"})

        # A file that the packer makes may differ, and nothing else.
        twin["contents"]["files"]["added.so"]["sha256"] = "0" * 64
        self.assertEqual(len(record.differences(first, second)), 1)
        self.assertEqual({k: set(v) for k, v in record.MADE_BY_THE_PACKER.items()}, MADE)
        self.declare({"msi": {"add*": "the packer makes it"}})
        self.assertEqual(record.differences(first, second), [])
        # It has to be in both.
        del twin["contents"]["files"]["added.so"]
        self.assertEqual(len(record.differences(first, second)), 1)

    def test_undeclared_rebuild_difference_fails(self) -> None:
        """R35: every other difference stops the release, and the message lists each."""

        def files(change: Callable[[dict], object]) -> Callable[[dict], object]:
            return lambda artifact: change(artifact["contents"]["files"])

        zeros = "0" * 64
        program = workflow.listed("appimage")["files"]["seeky"]["sha256"]
        cases: dict[str, tuple[str, Callable[[dict], object], str]] = {
            "a file": (
                "appimage",
                files(lambda f: f["added.so"].update(sha256=zeros)),
                "added.so",
            ),
            "a file of Seeky": (
                "appimage",
                files(lambda f: f["seeky"].update(sha256=zeros)),
                f"seeky: {program[:12]} (may be run) and {zeros[:12]} (may be run)",
            ),
            "a file in one build only": (
                "msi",
                files(lambda f: f.pop("added.so")),
                "and not there",
            ),
            "a file more in the second": (
                "msi",
                files(lambda f: f.update(more={"sha256": zeros, "run": False})),
                "more: not there and 000000000000",
            ),
            "the right to run": (
                "deb",
                files(lambda f: f["added.so"].update(run=True)),
                "added.so",
            ),
            "where a link leads": (
                "appimage",
                files(lambda f: f["AppRun"].update(link="elsewhere")),
                "AppRun: a link to usr/bin/seeky and a link to elsewhere",
            ),
            "what a package needs": (
                "rpm",
                files(lambda f: f["(needs)"].update(sha256=zeros)),
                "(needs)",
            ),
            "which files are of Seeky": (
                "deb",
                lambda a: a["contents"]["ours"].remove("pdfium"),
                "pdfium: a file of Seeky in one build only",
            ),
            "the installer of a kind that is not declared": (
                "appimage",
                lambda a: a.update(sha256=zeros),
                "the installer itself",
            ),
            "the name of an installer": (
                "nsis",
                lambda a: a.update(file="other.exe"),
                "the second build calls it other.exe",
            ),
        }
        for name, (kind, change, message) in cases.items():
            with self.subTest(name):
                first, second = self.measured(system_of(kind))
                change(next(a for a in second["artifacts"] if a["format"] == kind))
                found = record.differences(first, second)
                self.assertEqual(len(found), 1, found)
                self.assertTrue(found[0].startswith(INSTALLERS[kind] + ": "), found)
                self.assertIn(message, found[0])

        for group, key in (("toolchain", "node"), ("lockfiles", "cargo")):
            with self.subTest(group):
                first, second = self.measured(SYSTEMS[1])
                second[group] = {**second[group], key: zeros}
                [found] = record.differences(first, second)
                self.assertIn(SYSTEMS[1], found)
                self.assertIn(key, found)
                self.assertIn(zeros[:12], found)

        # A file of Seeky can never be declared, whatever the pattern says.
        self.declare({"appimage": {"*": "the packer makes it"}})
        first, second = self.measured(SYSTEMS[1])
        listed = second["artifacts"][0]["contents"]["files"]
        listed["seeky"]["sha256"] = listed["added.so"]["sha256"] = zeros
        [found] = record.differences(first, second)
        self.assertIn(": seeky: ", found)

        # The job stops, and says it.
        failure = self.refused(lambda r: r.measure("appimage", "second", sha256=zeros))
        self.assertIn("release: the two builds differ:", failure)
        self.assertIn(f"{INSTALLERS['appimage']}: the installer itself", failure)
        self.assertNotIn("image", failure.split("differ:")[1])

        # At most twenty are listed, and two versions of the image are named.
        def many(measure: dict[str, Any]) -> None:
            measure["builder"]["image_version"] = "20270108.1"
            listed = measure["artifacts"][0]["contents"]["files"]
            listed.update({f"new-{n:02}": {"sha256": zeros, "run": False} for n in range(23)})

        failure = self.refused(lambda r: r.change(SYSTEMS[1], many, "second"))
        self.assertEqual(failure.count(": not there and "), 20)
        self.assertIn("and 3 more", failure)
        self.assertIn(
            "the two builds had different versions of the image (20270101.1, 20270108.1): "
            "start all jobs again",
            failure,
        )

        # Two versions of the image alone stop nothing.
        release = self.release()
        release.change(
            SYSTEMS[1], lambda m: m["builder"].update(image_version="20270108.1"), "second"
        )
        self.assertIsNone(release.assemble())
        build = release.record()["builds"][1]["builder"]
        self.assertEqual(
            (build["image_version"], build["second_image_version"]), ("20270101.1", "20270108.1")
        )

    def test_reproducibility_is_recorded_per_build(self) -> None:
        """R35: each installer says whether its second build gave the same bytes."""

        release = self.release()
        release.measure("msi", "second", sha256="0" * 64)
        self.assertIsNone(release.assemble())
        found = {a["format"]: a["reproducibility"] for a in release.record()["artifacts"]}
        declared = {"status": "declared_differences", "cause": record.DECLARED["msi"]}
        same = {"status": "reproduced"}
        self.assertEqual(found, {**dict.fromkeys(INSTALLERS, same), "msi": declared})
        # The first build is the one that is published.
        msi = INSTALLERS["msi"]
        self.assertEqual((release.dist / msi).read_bytes(), CONTENTS[msi])

    def test_release_workflow_builds_twice_for_comparison(self) -> None:
        """R35: two jobs for each system, alike but for what they upload."""

        temporary = tempfile.TemporaryDirectory(prefix="seeky-record-")
        self.addCleanup(temporary.cleanup)
        folder = Path(temporary.name)
        matrix = workflow.matrix(workflow.GitHub(folder / "github"), folder)
        self.assertEqual(
            sorted((build["id"], build["build"]) for build in matrix),
            sorted((system, build) for system in SYSTEMS for build in BOTH),
        )
        for system in SYSTEMS:
            first, second = (b for b in matrix if b["id"] == system)
            differing = {key for key in first if first[key] != second[key]}
            self.assertEqual(differing, {"build", "upload"})
        bundle = JOBS["bundle"]
        self.assertEqual(bundle["name"], "Bundle ${{ matrix.id }}, ${{ matrix.build }} build")
        self.assertNotIn("if", bundle)

        # Each build uploads under its own name, and both kinds are taken, and nothing else.
        [upload] = [s for s in bundle["steps"] if "upload-artifact" in s.get("uses", "")]
        self.assertEqual(upload["with"]["name"], "${{ matrix.upload }}-${{ matrix.id }}")
        uploaded = [f"{build['upload']}-{build['id']}" for build in matrix]
        self.assertEqual(len(set(uploaded)), 4)
        taken = [
            step["with"]
            for step in JOBS["assemble"]["steps"]
            if "download-artifact" in step.get("uses", "")
        ]
        for name in uploaded:
            matching = [t for t in taken if fnmatch.fnmatchcase(name, t["pattern"])]
            self.assertEqual([t["path"] for t in matching], ["incoming"], name)
        # A second attempt finds the files that the first one gathered.
        self.assertFalse([t for t in taken if fnmatch.fnmatchcase("release-files", t["pattern"])])

        # Both look inside, and the list goes where the measurement reads it.
        look = workflow.build_step("Look inside the installers")["run"]
        measure = workflow.build_step("Measure the bundles")["run"]
        for script in (look, measure):
            self.assertIn('--contents "$RUNNER_TEMP/contents"', script)
        self.assertNotIn("if", workflow.build_step("Look inside the installers"))

        # The second build keeps only its measurement.
        installers = [INSTALLERS[kind] for kind in ("appimage", "deb", "rpm")]
        kept = ["measure.json", *installers, *(f"{name}.sha256" for name in installers)]
        for upload, second, expected in (
            ("release-bundle", False, sorted(kept)),
            ("release-rebuild", True, ["measure.json"]),
        ):
            made = self.builds / f"{upload}-{SYSTEMS[1]}"
            self.assertEqual(sorted(path.name for path in made.iterdir()), expected)
            measured = json.loads((made / "measure.json").read_text(encoding="utf-8"))
            self.assertEqual(measured.get("second", False), second)

    def measured(self, system: str) -> tuple[dict[str, Any], dict[str, Any]]:
        """The measurements of the two builds of a system, alike."""

        path = self.builds / f"release-bundle-{system}" / "measure.json"
        first = json.loads(path.read_text(encoding="utf-8"))
        return first, copy.deepcopy(first)

    def declare(self, made: dict[str, dict[str, str]]) -> None:
        before = dict(record.MADE_BY_THE_PACKER)
        self.addCleanup(record.MADE_BY_THE_PACKER.update, before)
        self.addCleanup(record.MADE_BY_THE_PACKER.clear)
        record.MADE_BY_THE_PACKER.update(made)


if __name__ == "__main__":
    unittest.main()
