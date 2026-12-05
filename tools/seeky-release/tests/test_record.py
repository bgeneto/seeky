"""Record schema, digests, determinism, and signing-state tests (SPEC-0015).

Requirement IDs are named in each docstring so the spec's section 6.1 table can
be traced to a test.
"""

from __future__ import annotations

import contextlib
import io
import json
import tempfile
import unittest
from pathlib import Path

import support

M = support.release


class RecordTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="seeky-release-")
        self.addCleanup(self._tmp.cleanup)
        self.fixture = support.build_fixture(Path(self._tmp.name) / "tree")

    # -- helpers -----------------------------------------------------------

    def emit(self, **overrides) -> dict:
        kwargs = _emit_kwargs(self.fixture)
        kwargs.update(overrides)
        return M.emit_record(**kwargs)

    def cli(self, arguments: list[str] | None = None) -> tuple[int, str]:
        stderr = io.StringIO()
        stdout = io.StringIO()
        with contextlib.redirect_stderr(stderr), contextlib.redirect_stdout(stdout):
            code = M.main(arguments or support.record_arguments(self.fixture))
        return code, stderr.getvalue()

    def record(self) -> dict:
        code, stderr = self.cli()
        self.assertEqual(code, 0, stderr)
        return support.read_record(self.fixture)

    def write_signatures(self, declarations: dict) -> Path:
        path = self.fixture.input("signatures.json")
        support.replace_json(path, declarations)
        support.commit_all(self.fixture.root)
        return path

    # -- R7 ---------------------------------------------------------------

    def test_release_record_roundtrips(self) -> None:
        """R7: the emitted record is strict JSON with every required block."""

        record = self.record()
        text = (self.fixture.out / "release.json").read_text(encoding="utf-8")
        self.assertEqual(json.loads(text), record)
        self.assertEqual(record["schema"], 1)
        self.assertEqual(record["product"], "seeky")
        self.assertEqual(record["version"], support.VERSION)
        self.assertEqual(record["tag"], f"v{support.VERSION}")
        self.assertEqual(len(record["commit"]), 40)
        self.assertEqual(len(record["builds"]), 4)
        self.assertEqual(len(record["artifacts"]), 6)
        M.validate_record(record)

    def test_release_record_is_deterministic(self) -> None:
        """R7, R22: two runs over the same inputs produce identical bytes."""

        self.assertEqual(self.cli()[0], 0)
        first = (self.fixture.out / "release.json").read_bytes()
        sums = (self.fixture.out / "SHA256SUMS").read_bytes()
        self.assertEqual(self.cli()[0], 0)
        self.assertEqual((self.fixture.out / "release.json").read_bytes(), first)
        self.assertEqual((self.fixture.out / "SHA256SUMS").read_bytes(), sums)
        self.assertNotIn(b"generated_at", first)

    def test_release_record_rejects_unknown_fields(self) -> None:
        """R7: parsing is strict; an unknown field fails the record."""

        record = self.record()
        record["timestamp"] = "2026-11-29T00:00:00Z"
        with self.assertRaises(M.ReleaseError) as caught:
            M.validate_record(record)
        self.assertEqual(caught.exception.code, M.PROVENANCE_INCOMPLETE)

        record = self.record()
        record["artifacts"][0]["unsigned_by_default"] = True
        with self.assertRaises(M.ReleaseError):
            M.validate_record(record)

    def test_release_record_requires_both_note_locales_with_digests(self) -> None:
        """R7: `en` and `pt` notes are both linked by digest."""

        record = self.record()
        self.assertEqual(sorted(record["notes"]), ["en", "pt"])
        for locale in ("en", "pt"):
            reference = record["notes"][locale]
            self.assertEqual(reference["file"], f"notes.{locale}.md")
            path = self.fixture.input("notes") / reference["file"]
            self.assertEqual(reference["sha256"], M.sha256_bytes(path.read_bytes()))

        broken = self.record()
        del broken["notes"]["pt"]
        with self.assertRaises(M.ReleaseError):
            M.validate_record(broken)

    def test_release_record_omits_host_paths_and_identifiers(self) -> None:
        """R7, R30: no host path, user name, or identifier in any string."""

        record = self.record()
        serialized = json.dumps(record)
        for forbidden in ("C:\\", "\\\\", "/home/", "/Users/", "file://"):
            self.assertNotIn(forbidden, serialized)
        self.assertNotIn(self.fixture.root.name, serialized)

        broken = self.record()
        broken["notes"]["en"]["file"] = "../../notes.en.md"
        with self.assertRaises(M.ReleaseError) as caught:
            M.validate_record(broken)
        self.assertEqual(caught.exception.code, M.PROVENANCE_INCOMPLETE)

    # -- R9 ---------------------------------------------------------------

    def test_digest_mismatch_fails_the_release(self) -> None:
        """R9: an upstream digest that disagrees with the file fails."""

        path = self.fixture.extra / "expectations.json"
        support.replace_json(
            path,
            {
                "schema": 1,
                "artifacts": [
                    {
                        "file": support.ARTIFACT_NAMES["linux-x86_64"]["deb"],
                        "bytes": 1,
                        "sha256": "0" * 64,
                    }
                ],
            },
        )
        with self.assertRaises(M.ReleaseError) as caught:
            self.emit(expectations_path=path)
        self.assertEqual(caught.exception.code, M.DIGEST_MISMATCH)

        support.replace_json(
            path,
            {
                "schema": 1,
                "artifacts": [
                    {"file": "Seeky_9.9.9_missing.deb", "bytes": 1, "sha256": "0" * 64}
                ],
            },
        )
        with self.assertRaises(M.ReleaseError) as caught:
            self.emit(expectations_path=path)
        self.assertEqual(caught.exception.code, M.ARTIFACT_MISSING)

    def test_sha256sums_is_sorted_and_path_free(self) -> None:
        """R9: one LF line per artifact, sorted, two spaces, no path or marker."""

        self.record()
        text = (self.fixture.out / "SHA256SUMS").read_text(encoding="utf-8")
        self.assertNotIn("\r", text)
        self.assertNotIn("*", text)
        self.assertTrue(text.endswith("\n"))
        lines = text.splitlines()
        names = [line.split("  ")[1] for line in lines]
        self.assertEqual(names, sorted(names))
        for line in lines:
            digest, name = line.split("  ")
            self.assertRegex(digest, r"^[0-9a-f]{64}$")
            self.assertNotIn("/", name)
            self.assertNotIn("\\", name)

    def test_sha256sums_is_emitted_by_the_release_tool(self) -> None:
        """R9: the tool writes the list itself, so no `*` marker can appear."""

        record = self.record()
        text = (self.fixture.out / "SHA256SUMS").read_text(encoding="utf-8")
        self.assertEqual(text, M.sha256sums_text(record["artifacts"]))
        self.assertEqual(len(text.splitlines()), len(record["artifacts"]))
        by_name = {artifact["file"]: artifact for artifact in record["artifacts"]}
        for line in text.splitlines():
            digest, name = line.split("  ")
            self.assertFalse(name.startswith("*"))
            path = _artifact_path(self.fixture, by_name[name])
            self.assertEqual(digest, M.sha256_bytes(path.read_bytes()))

    # -- R5 ---------------------------------------------------------------

    def test_installer_size_gate_reports_exact_bytes(self) -> None:
        """R5: the record carries the exact on-disk byte count per artifact."""

        record = self.record()
        for artifact in record["artifacts"]:
            path = _artifact_path(self.fixture, artifact)
            self.assertEqual(artifact["bytes"], path.stat().st_size)
            self.assertEqual(artifact["sha256"], M.sha256_bytes(path.read_bytes()))

    def test_installer_budget_uses_the_release_key(self) -> None:
        """R5: the D1 threshold comes from release.installer_budget_bytes."""

        config = M.load_config(support.TOOL_DIR / "release.config.json")
        self.assertEqual(config.installer_budget_bytes, 200_000_000)
        artifact = {"file": "a.msi", "bytes": 10}
        self.assertEqual(M.d1_verdict(artifact, 10)["verdict"], "pass")
        miss = M.d1_verdict(artifact, 9)
        self.assertEqual(miss["verdict"], "miss")
        self.assertEqual(miss["bytes"], 10)
        self.assertEqual(miss["budget_bytes"], 9)

    def test_appimage_at_measured_size_passes_d1(self) -> None:
        """ADR-0062: the measured 89,856,504 B AppImage fits the 200 MB budget."""

        config = M.load_config(support.TOOL_DIR / "release.config.json")
        artifact = {"file": "seeky_1.0.0_amd64.AppImage", "bytes": 89_856_504}
        verdict = M.d1_verdict(artifact, config.installer_budget_bytes)
        self.assertEqual(verdict["verdict"], "pass")
        self.assertEqual(verdict["budget_bytes"], 200_000_000)

    def test_d1_miss_exits_one_and_keeps_the_record(self) -> None:
        """R5: a miss is reported as a miss, never rounded in the client's favour."""

        config = json.loads((support.TOOL_DIR / "release.config.json").read_text(encoding="utf-8"))
        config["installer_budget_bytes"] = 40
        path = self.fixture.extra / "small-budget.json"
        support.replace_json(path, config)
        arguments = support.record_arguments(self.fixture) + ["--config", str(path)]
        code, stderr = self.cli(arguments)
        self.assertEqual(code, M.EXIT_GATE)
        self.assertIn("D1 missed", stderr)
        record = support.read_record(self.fixture)
        self.assertTrue(any(artifact["bytes"] > 40 for artifact in record["artifacts"]))

    # -- R12, R14, R16 ----------------------------------------------------

    def test_release_record_separates_artifact_signature_from_asset_trust(self) -> None:
        """R12: installer signature and asset trust are separate blocks."""

        self.write_signatures(support.signed_signatures(not_after="2028-01-01"))
        record = self.record()
        trust = record["asset_trust"]
        self.assertEqual(
            sorted(trust),
            [
                "channel",
                "manifest_id",
                "minimum_app_version",
                "signing_key_id",
                "trusted_keys",
                "trusted_keys_sha256",
            ],
        )
        identities = set()
        for artifact in record["artifacts"]:
            signature = artifact["signature"]
            self.assertNotIn("trusted_keys", signature)
            self.assertNotIn("manifest_id", signature)
            if signature["state"] == "signed":
                identities.add(signature["identity"])
        self.assertEqual(identities, {"Seeky"})
        self.assertNotIn("Seeky", json.dumps(trust["trusted_keys"]))

    def test_signature_state_must_be_declared(self) -> None:
        """R14: a partial declaration fails; every artifact needs a state."""

        declarations = support.signed_signatures(not_after="2028-01-01")
        del declarations["artifacts"]["linux-x86_64/deb"]
        del declarations["artifacts"]["linux-x86_64/appimage"]
        self.write_signatures(declarations)
        with self.assertRaises(M.ReleaseError) as caught:
            self.emit()
        self.assertEqual(caught.exception.code, M.SIGNATURE_UNDECLARED)

    def test_unsigned_artifact_requires_a_reason(self) -> None:
        """R14: the unsigned path is explicit and carries its reason."""

        record = self.record()
        for artifact in record["artifacts"]:
            self.assertEqual(artifact["signature"]["state"], "unsigned")
            self.assertTrue(artifact["signature"]["reason"])

        self.write_signatures(
            {"schema": 1, "release_date": "2026-11-29", "default": {"state": "unsigned"}}
        )
        with self.assertRaises(M.ReleaseError) as caught:
            self.emit()
        self.assertEqual(caught.exception.code, M.SIGNATURE_UNDECLARED)

    def test_unknown_signature_state_fails(self) -> None:
        """R14: an invented state fails the release."""

        self.write_signatures(
            {
                "schema": 1,
                "release_date": "2026-11-29",
                "default": {"state": "verified", "reason": "trust me"},
            }
        )
        with self.assertRaises(M.ReleaseError) as caught:
            self.emit()
        self.assertEqual(caught.exception.code, M.SIGNATURE_UNDECLARED)

    def test_signature_state_must_be_declared_when_required(self) -> None:
        """R14: tightening the policy to `required` refuses an unsigned artifact."""

        config = json.loads((support.TOOL_DIR / "release.config.json").read_text(encoding="utf-8"))
        config["signature_policy"] = "required"
        path = self.fixture.extra / "required-policy.json"
        support.replace_json(path, config)
        arguments = support.record_arguments(self.fixture) + ["--config", str(path)]
        code, stderr = self.cli(arguments)
        self.assertEqual(code, M.EXIT_INPUT)
        self.assertIn(M.SIGNATURE_UNDECLARED, stderr)

    def test_notarization_and_timestamp_are_recorded_not_assumed(self) -> None:
        """R16: a Developer ID claim without notarization and stapling fails."""

        self.write_signatures(
            support.signed_signatures(not_after="2028-01-01", notarized=False)
        )
        with self.assertRaises(M.ReleaseError) as caught:
            self.emit()
        self.assertEqual(caught.exception.code, M.SIGNATURE_UNDECLARED)

    def test_signature_certificate_expiry_is_recorded_and_current(self) -> None:
        """R16: the certificate expiry is recorded and must be after the release."""

        self.write_signatures(support.signed_signatures(not_after="2027-06-30"))
        record = self.record()
        signed = 0
        for artifact in record["artifacts"]:
            signature = artifact["signature"]
            if signature["state"] != "signed":
                continue
            signed += 1
            self.assertEqual(signature["certificate"]["not_after"], "2027-06-30")
            kind = "authenticode" if artifact["os"] == "windows" else "apple-developer-id"
            self.assertEqual(signature["kind"], kind)
        self.assertEqual(signed, 4)

        self.write_signatures(support.signed_signatures(not_after="2026-11-28"))
        with self.assertRaises(M.ReleaseError) as caught:
            self.emit()
        self.assertEqual(caught.exception.code, M.EVIDENCE_STALE)

    def test_certificate_expiry_within_sixty_days_warns(self) -> None:
        """R16: 60 days or fewer of validity is a recorded warning, not a fail."""

        verdict, remaining = M.certificate_verdict(
            M.parse_release_date("2026-11-30"), M.parse_release_date("2026-11-29")
        )
        self.assertEqual((verdict, remaining), ("warning", 1))
        verdict, _ = M.certificate_verdict(
            M.parse_release_date("2027-06-30"), M.parse_release_date("2026-11-29")
        )
        self.assertEqual(verdict, "current")
        verdict, _ = M.certificate_verdict(
            M.parse_release_date("2026-11-28"), M.parse_release_date("2026-11-29")
        )
        self.assertEqual(verdict, "expired")

        self.write_signatures(support.signed_signatures(not_after="2026-11-30"))
        code, stderr = self.cli()
        self.assertEqual(code, 0, stderr)
        self.assertIn("expires in 1 days", stderr)
        record = support.read_record(self.fixture)
        for artifact in record["artifacts"]:
            if artifact["signature"]["state"] == "signed":
                self.assertEqual(
                    artifact["signature"]["certificate"]["not_after"], "2026-11-30"
                )

    # -- R2, R21 ----------------------------------------------------------

    def test_pdfium_is_required_and_recorded(self) -> None:
        """R2: the bundled PDFium library is required and digest-recorded."""

        record = self.record()
        for artifact in record["artifacts"]:
            self.assertEqual(len(artifact["bundled"]), 1)
            component = artifact["bundled"][0]
            self.assertEqual(component["name"], "pdfium")
            self.assertEqual(component["version"], "chromium/8179")
            self.assertRegex(component["sha256"], r"^[0-9a-f]{64}$")
        linux = next(a for a in record["artifacts"] if a["build"] == "linux-x86_64")
        staged = self.fixture.artifacts / "linux-x86_64" / "pdfium" / "libpdfium.so"
        self.assertEqual(linux["bundled"][0]["sha256"], M.sha256_bytes(staged.read_bytes()))

        (self.fixture.artifacts / "windows-x86_64" / "pdfium" / "pdfium.dll").unlink()
        support.commit_all(self.fixture.root)
        with self.assertRaises(M.ReleaseError) as caught:
            self.emit()
        self.assertEqual(caught.exception.code, M.ARTIFACT_MISSING)

    def test_opt_in_packs_are_listed_separately(self) -> None:
        """R21: a pack is never bundled; an empty list is explicit."""

        record = self.record()
        self.assertEqual(record["opt_in_packs"], [])
        broken = self.record()
        broken["opt_in_packs"] = [{"name": "pdfium", "gates": ["O1"]}]
        with self.assertRaises(M.ReleaseError) as caught:
            M.validate_record(broken)
        self.assertEqual(caught.exception.code, M.PROVENANCE_INCOMPLETE)

    # -- R31 --------------------------------------------------------------

    def test_release_record_links_record_files_by_digest(self) -> None:
        """R31: notes, notices, and the checklist are linked by digest."""

        record = self.record()
        references = [
            (record["notices"], self.fixture.input("notices.md")),
            (record["checklist"], self.fixture.input("checklist.json")),
            (record["notes"]["en"], self.fixture.input("notes") / "notes.en.md"),
            (record["notes"]["pt"], self.fixture.input("notes") / "notes.pt.md"),
        ]
        for reference, path in references:
            self.assertEqual(reference["sha256"], M.sha256_bytes(path.read_bytes()))
        M.verify_record(
            record,
            notes_dir=self.fixture.input("notes"),
            notices_path=self.fixture.input("notices.md"),
            checklist_path=self.fixture.input("checklist.json"),
        )

    def test_notes_digest_mismatch_fails_the_release(self) -> None:
        """R31: a corrected note file no longer matches the record."""

        record = self.record()
        (self.fixture.input("notes") / "notes.en.md").write_text(
            "# Changed\n", encoding="utf-8"
        )
        with self.assertRaises(M.ReleaseError) as caught:
            M.verify_record(
                record,
                notes_dir=self.fixture.input("notes"),
                notices_path=self.fixture.input("notices.md"),
                checklist_path=self.fixture.input("checklist.json"),
            )
        self.assertEqual(caught.exception.code, M.DIGEST_MISMATCH)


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


def _artifact_path(fixture: support.Fixture, artifact: dict) -> Path:
    for path in (fixture.artifacts / artifact["build"]).rglob(artifact["file"]):
        return path
    raise AssertionError(f"artifact {artifact['file']} not found")


if __name__ == "__main__":
    unittest.main()
