"""Build provenance and configuration-hash tests (SPEC-0015 R10)."""

from __future__ import annotations

import json
import tempfile
import unittest
from pathlib import Path

import support

M = support.release


class ProvenanceTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="seeky-provenance-")
        self.addCleanup(self._tmp.cleanup)
        self.fixture = support.build_fixture(Path(self._tmp.name) / "tree")
        self.builds_path = self.fixture.input("builds.json")
        self.config_hash = M.sha256_bytes(M.canonical_json_bytes(support.SNAPSHOT))

    # -- helpers -----------------------------------------------------------

    def builds(self) -> dict:
        return json.loads(self.builds_path.read_text(encoding="utf-8"))

    def write_builds(self, data: dict) -> None:
        support.replace_json(self.builds_path, data)
        support.commit_all(self.fixture.root)

    def emit(self) -> dict:
        kwargs = _emit_kwargs(self.fixture)
        return M.emit_record(**kwargs)[0]

    # -- R10 --------------------------------------------------------------

    def test_builds_cover_every_target_and_every_artifact(self) -> None:
        """R10: five builds, each mapped to artifacts, each artifact to a build."""

        record = self.emit()
        self.assertEqual(
            [build["id"] for build in record["builds"]],
            sorted(M.TARGETS),
        )
        build_ids = {build["id"] for build in record["builds"]}
        produced = {artifact["build"] for artifact in record["artifacts"]}
        self.assertEqual(produced, build_ids)
        for artifact in record["artifacts"]:
            self.assertIn(artifact["build"], build_ids)

        data = self.builds()
        data["builds"] = [build for build in data["builds"] if build["id"] != "macos-x86_64"]
        self.write_builds(data)
        with self.assertRaises(M.ReleaseError) as caught:
            self.emit()
        self.assertEqual(caught.exception.code, M.PROVENANCE_INCOMPLETE)

    def test_an_orphan_build_fails(self) -> None:
        """R10: an artifact without a build entry, or a build without artifacts."""

        record = self.emit()
        broken = json.loads(json.dumps(record))
        broken["builds"] = [b for b in broken["builds"] if b["id"] != "linux-x86_64"]
        with self.assertRaises(M.ReleaseError) as caught:
            M.validate_record(broken)
        self.assertEqual(caught.exception.code, M.PROVENANCE_INCOMPLETE)

        broken = json.loads(json.dumps(record))
        broken["artifacts"] = [a for a in broken["artifacts"] if a["build"] != "windows-aarch64"]
        with self.assertRaises(M.ReleaseError) as caught:
            M.validate_record(broken)
        self.assertEqual(caught.exception.code, M.PROVENANCE_INCOMPLETE)

    def test_provenance_fields_are_complete(self) -> None:
        """R10: a missing toolchain, lockfile, builder, or command field fails."""

        for mutate in (
            lambda data: data["builds"][0]["toolchain"].pop("node"),
            lambda data: data["builds"][0]["lockfiles"].pop("npm"),
            lambda data: data["builds"][0]["builder"].pop("image"),
            lambda data: data["builds"][0].pop("command"),
        ):
            with self.subTest(mutate=mutate):
                data = self.builds()
                mutate(data)
                self.write_builds(data)
                with self.assertRaises(M.ReleaseError) as caught:
                    self.emit()
                self.assertEqual(caught.exception.code, M.PROVENANCE_INCOMPLETE)
                support.replace_json(
                    self.builds_path, support.builds_document(self.fixture.root)
                )
                support.commit_all(self.fixture.root)

    def test_provenance_omits_personal_identifiers(self) -> None:
        """R10, R30: no local path, host name, or non-public run identifier."""

        cases = {
            "image": "C:\\runners\\my-laptop",
            "run": "local-bernh",
            "workflow": "/home/bernh/release.yml",
        }
        for field, value in cases.items():
            with self.subTest(field=field):
                data = support.builds_document(self.fixture.root)
                data["builds"][0]["builder"][field] = value
                support.replace_json(self.builds_path, data)
                with self.assertRaises(M.ReleaseError) as caught:
                    M.load_builds(self.builds_path, self.config_hash)
                self.assertEqual(caught.exception.code, M.PROVENANCE_INCOMPLETE)

        data = support.builds_document(self.fixture.root)
        data["builds"][0]["command"] = "cd C:\\Users\\bernh && npm run tauri build"
        support.replace_json(self.builds_path, data)
        with self.assertRaises(M.ReleaseError) as caught:
            M.load_builds(self.builds_path, self.config_hash)
        self.assertEqual(caught.exception.code, M.PROVENANCE_INCOMPLETE)

    def test_config_hash_is_the_evaluation_snapshot_digest(self) -> None:
        """R10: config_hash is the canonical snapshot digest, not a lockfile."""

        record = self.emit()
        self.assertEqual(record["builds"][0]["config_hash"], self.config_hash)

        pretty = (self.fixture.input("config.snapshot.json")).read_bytes()
        self.assertNotEqual(record["builds"][0]["config_hash"], M.sha256_bytes(pretty))
        for build in record["builds"]:
            self.assertNotIn(build["config_hash"], build["lockfiles"].values())
        # The snapshot is re-serialized canonically, so key order in the file
        # does not change the digest.
        reordered = dict(reversed(list(support.SNAPSHOT.items())))
        other = self.fixture.input("config.snapshot.reordered.json")
        support.replace_json(other, reordered)
        self.assertEqual(M.config_snapshot_hash(other), self.config_hash)

    def test_build_config_hashes_agree(self) -> None:
        """R10: a build entry that reports another snapshot digest fails."""

        data = self.builds()
        data["builds"][0]["config_hash"] = "f" * 64
        data["builds"][1]["config_hash"] = self.config_hash
        support.replace_json(self.builds_path, data)
        with self.assertRaises(M.ReleaseError) as caught:
            M.load_builds(self.builds_path, self.config_hash)
        self.assertEqual(caught.exception.code, M.EVIDENCE_STALE)

        data = support.builds_document(self.fixture.root)
        for build in data["builds"]:
            build["config_hash"] = self.config_hash
        support.replace_json(self.builds_path, data)
        support.commit_all(self.fixture.root)
        record = self.emit()
        hashes = {build["config_hash"] for build in record["builds"]}
        self.assertEqual(hashes, {self.config_hash})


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
