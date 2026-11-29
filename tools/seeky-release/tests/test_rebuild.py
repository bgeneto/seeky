"""Rebuild comparison and reproducibility tests (SPEC-0015 R11)."""

from __future__ import annotations

import json
import tempfile
import unittest
from pathlib import Path

import support

M = support.release


class RebuildTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="seeky-rebuild-")
        self.addCleanup(self._tmp.cleanup)
        self.fixture = support.build_fixture(Path(self._tmp.name) / "tree")
        self.second = Path(self._tmp.name) / "second"
        _copy_tree(self.fixture.artifacts, self.second)

    def write(self, name: str, data: dict) -> Path:
        path = self.fixture.extra / name
        support.replace_json(path, data)
        return path

    def report(self, **kwargs) -> dict:
        return M.compare_builds(
            self.fixture.artifacts,
            self.second,
            version=support.VERSION,
            reference_run="1234567890",
            **kwargs,
        )

    # -- R11 --------------------------------------------------------------

    def test_rebuild_comparison_classifies_identical_and_differs(self) -> None:
        """R11: byte-identical is reproduced; a difference is measured."""

        report = self.report()
        self.assertEqual(report["status"], "reproduced")
        self.assertEqual(report["differences"], [])
        self.assertEqual(report["reference_run"], "1234567890")

        changed = self.second / "linux-x86_64" / "deb" / support.ARTIFACT_NAMES["linux-x86_64"]["deb"]
        changed.write_bytes(b"different bytes")
        report = self.report()
        self.assertEqual(report["status"], "undeclared")
        self.assertEqual(len(report["differences"]), 1)
        difference = report["differences"][0]
        self.assertEqual(difference["build"], "linux-x86_64")
        self.assertEqual(difference["file"], changed.name)
        self.assertNotEqual(difference["first_sha256"], difference["second_sha256"])
        self.assertEqual(difference["second_bytes"], len(b"different bytes"))
        self.assertIsNone(difference["cause"])

        declared = self.report(
            declarations={"linux-x86_64/deb/" + changed.name: "the deb archive embeds mtime"}
        )
        self.assertEqual(declared["status"], "declared_differences")
        self.assertEqual(
            declared["differences"][0]["cause"], "the deb archive embeds mtime"
        )

    def test_undeclared_rebuild_difference_fails(self) -> None:
        """R11: an undeclared difference fails the release."""

        changed = self.second / "windows-x86_64" / "msi" / support.ARTIFACT_NAMES["windows-x86_64"]["msi"]
        changed.write_bytes(b"repacked")
        with self.assertRaises(M.ReleaseError) as caught:
            M.emit_rebuild(
                first=self.fixture.artifacts,
                second=self.second,
                version=support.VERSION,
                reference_run="1234567890",
                declarations=None,
                out_path=self.fixture.extra / "rebuild.json",
            )
        self.assertEqual(caught.exception.code, M.NOT_REPRODUCIBLE)

        report = self.report()
        builds = _builds(self.fixture)
        with self.assertRaises(M.ReleaseError) as caught:
            M.apply_rebuild(builds, report)
        self.assertEqual(caught.exception.code, M.NOT_REPRODUCIBLE)

        declaration = self.write(
            "declarations.json",
            {
                "schema": 1,
                "differences": [
                    {
                        "artifact": "windows-x86_64/msi/" + changed.name,
                        "cause": "the WiX bundle records the cabinet order",
                    }
                ],
            },
        )
        emitted = M.emit_rebuild(
            first=self.fixture.artifacts,
            second=self.second,
            version=support.VERSION,
            reference_run="1234567890",
            declarations=declaration,
            out_path=self.fixture.extra / "rebuild.json",
        )
        self.assertEqual(emitted["status"], "declared_differences")

    def test_reproducibility_is_recorded_per_build(self) -> None:
        """R11: every build entry carries its own reproducibility block."""

        report = self.report()
        builds = _builds(self.fixture)
        M.apply_rebuild(builds, report)
        for build in builds:
            self.assertEqual(
                build["reproducibility"],
                {
                    "status": "reproduced",
                    "reference_run": "1234567890",
                    "differences": [],
                },
            )

        changed = self.second / "macos-aarch64" / "dmg" / support.ARTIFACT_NAMES["macos-aarch64"]["dmg"]
        changed.write_bytes(b"different dmg")
        declared = self.report(
            declarations={"macos-aarch64/dmg/" + changed.name: "the DMG records a volume id"}
        )
        builds = _builds(self.fixture)
        M.apply_rebuild(builds, declared)
        by_id = {build["id"]: build for build in builds}
        self.assertEqual(by_id["macos-aarch64"]["reproducibility"]["status"], "declared_differences")
        self.assertEqual(
            len(by_id["macos-aarch64"]["reproducibility"]["differences"]), 1
        )
        self.assertEqual(
            by_id["macos-aarch64"]["reproducibility"]["differences"][0]["build"],
            "macos-aarch64",
        )
        for other in ("linux-x86_64", "windows-x86_64", "macos-x86_64"):
            self.assertEqual(by_id[other]["reproducibility"]["status"], "reproduced")
            self.assertEqual(by_id[other]["reproducibility"]["differences"], [])

    def test_a_missing_artifact_in_the_second_build_is_a_difference(self) -> None:
        """R11: a rebuilt entry that lost an artifact is not reproducible."""

        removed = self.second / "linux-x86_64" / "appimage"
        for path in removed.iterdir():
            path.unlink()
        report = self.report()
        self.assertEqual(report["status"], "undeclared")
        self.assertEqual(report["differences"][0]["second_sha256"], None)

    def test_a_rebuild_needs_a_numeric_reference_run(self) -> None:
        """R10, R11: the reference run is a public CI run identifier."""

        with self.assertRaises(M.ReleaseError) as caught:
            M.compare_builds(
                self.fixture.artifacts,
                self.second,
                version=support.VERSION,
                reference_run="local-machine",
            )
        self.assertEqual(caught.exception.code, M.PROVENANCE_INCOMPLETE)

    def test_record_embeds_the_rebuild_comparison(self) -> None:
        """R11: the record's builds carry the comparison, or an honest not_run."""

        rebuild = self.fixture.extra / "rebuild.json"
        M.emit_rebuild(
            first=self.fixture.artifacts,
            second=self.second,
            version=support.VERSION,
            reference_run="1234567890",
            declarations=None,
            out_path=rebuild,
        )
        kwargs = _emit_kwargs(self.fixture)
        kwargs["rebuild_path"] = rebuild
        record = M.emit_record(**kwargs)[0]
        for build in record["builds"]:
            self.assertEqual(build["reproducibility"]["status"], "reproduced")

        kwargs["rebuild_path"] = None
        record = M.emit_record(**kwargs)[0]
        for build in record["builds"]:
            self.assertEqual(build["reproducibility"], {"status": "not_run"})


def _copy_tree(source: Path, destination: Path) -> None:
    import shutil

    for path in sorted(source.rglob("*")):
        relative = path.relative_to(source)
        target = destination / relative
        if path.is_dir():
            target.mkdir(parents=True, exist_ok=True)
        else:
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(path, target)


def _builds(fixture: support.Fixture) -> list[dict]:
    config_hash = M.sha256_bytes(M.canonical_json_bytes(support.SNAPSHOT))
    return M.load_builds(fixture.input("builds.json"), config_hash)


def _emit_kwargs(fixture: support.Fixture) -> dict:
    return {
        "root": fixture.root,
        "artifacts_dir": fixture.artifacts,
        "builds_path": fixture.input("builds.json"),
        "snapshot_path": fixture.input("config.snapshot.json"),
        "notes_dir": fixture.input("notes"),
        "notices_path": fixture.input("notices.md"),
        "checklist_path": fixture.input("checklist.json"),
        "trust_path": fixture.input("trusted-keys.json"),
        "asset_trust_path": fixture.input("asset-trust.json"),
        "signatures_path": fixture.input("signatures.json"),
        "rebuild_path": None,
        "out_dir": fixture.out,
        "config_path": support.TOOL_DIR / "release.config.json",
        "version": support.VERSION,
    }


if __name__ == "__main__":
    unittest.main()
