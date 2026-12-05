"""Fail-closed release checklist over committed evidence (SPEC-0015 R22-R34).

Every fixture is a temporary tree; nothing is downloaded, signed, or published.
Each test starts from `support.build_checklist_fixture`, which builds a release
record and a passing checklist over synthetic artifacts and reports.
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


class ChecklistTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="seeky-checklist-")
        self.addCleanup(self._tmp.cleanup)
        self.fixture = support.build_checklist_fixture(Path(self._tmp.name) / "base" / "tree")
        self.paths = support.checklist_paths(self.fixture)

    # -- helpers ----------------------------------------------------------

    def rebuild(self, name: str) -> None:
        self.fixture = support.build_checklist_fixture(
            Path(self._tmp.name) / name / "tree"
        )
        self.paths = support.checklist_paths(self.fixture)

    def run_cli(self, arguments: list[str]) -> tuple[int, str, str]:
        stdout = io.StringIO()
        stderr = io.StringIO()
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            code = M.main(arguments)
        return code, stdout.getvalue(), stderr.getvalue()

    def run_checklist(self, extra: tuple[str, ...] = ()) -> tuple[int, dict, str]:
        code, _stdout, stderr = self.run_cli(
            support.checklist_arguments(self.fixture) + list(extra)
        )
        checklist = json.loads(self.paths["out"].read_text(encoding="utf-8"))
        return code, checklist, stderr

    def item(self, checklist: dict, item_id: str) -> dict:
        for item in checklist["items"]:
            if item["id"] == item_id:
                return item
        self.fail(f"checklist has no item {item_id}")

    def mutate_evidence(self, mutate) -> None:
        evidence = json.loads(self.paths["evidence"].read_text(encoding="utf-8"))
        mutate(evidence)
        support.replace_json(self.paths["evidence"], evidence)

    def mutate_record(self, mutate) -> None:
        record = json.loads(self.paths["record"].read_text(encoding="utf-8"))
        mutate(record)
        support.replace_json(self.paths["record"], record)

    def rewrite_note(self, locale: str, text: str) -> None:
        path = self.paths["release"] / f"notes.{locale}.md"
        path.write_text(text, encoding="utf-8")
        record = json.loads(self.paths["record"].read_text(encoding="utf-8"))
        record["notes"][locale]["sha256"] = M.sha256_bytes(path.read_bytes())
        support.replace_json(self.paths["record"], record)

    def rewrite_notices(self, text: str) -> None:
        path = self.paths["release"] / "notices.md"
        path.write_text(text, encoding="utf-8")
        record = json.loads(self.paths["record"].read_text(encoding="utf-8"))
        record["notices"]["sha256"] = M.sha256_bytes(path.read_bytes())
        support.replace_json(self.paths["record"], record)

    def assert_failure(
        self, item_id: str, code_name: str, extra: tuple[str, ...] = ()
    ) -> dict:
        exit_code, checklist, stderr = self.run_checklist(extra)
        self.assertEqual(exit_code, M.EXIT_GATE)
        self.assertEqual(checklist["result"], "fail")
        item = self.item(checklist, item_id)
        self.assertEqual(item["status"], "fail")
        self.assertEqual(item["code"], code_name)
        self.assertTrue(item["message"])
        self.assertNotIn(str(self.fixture.root), stderr)
        self.assertNotIn(str(self.fixture.root), json.dumps(checklist))
        return item

    # -- R22 --------------------------------------------------------------

    def test_checklist_fails_closed(self) -> None:
        """R22: missing evidence and missing artifacts exit non-zero."""

        self.paths["evidence"].unlink()
        exit_code, checklist, _stderr = self.run_checklist()
        self.assertEqual(exit_code, M.EXIT_GATE)
        self.assertEqual(checklist["result"], "fail")
        self.assertEqual(self.item(checklist, "budget.D1")["code"], M.EVIDENCE_MISSING)

        self.rebuild("missing-artifact")
        target = self.fixture.artifacts / "linux-x86_64" / "deb"
        next(target.iterdir()).unlink()
        exit_code, checklist, _stderr = self.run_checklist()
        self.assertEqual(exit_code, M.EXIT_GATE)
        self.assertEqual(self.item(checklist, "artifacts")["status"], "fail")
        self.assertEqual(self.item(checklist, "artifacts")["code"], M.ARTIFACT_MISSING)

    def test_checklist_is_deterministic(self) -> None:
        """R22: two runs over the same inputs write identical bytes."""

        code_one, checklist_one, _ = self.run_checklist()
        first = self.paths["out"].read_bytes()
        code_two, checklist_two, _ = self.run_checklist()
        second = self.paths["out"].read_bytes()
        self.assertEqual(code_one, M.EXIT_OK)
        self.assertEqual(code_two, M.EXIT_OK)
        self.assertEqual(first, second)
        self.assertEqual(checklist_one, checklist_two)

    def test_not_applicable_requires_a_reason(self) -> None:
        """R22: not_applicable without a reason becomes a failure."""

        checklist = M.build_checklist(
            version=support.VERSION,
            commit=support.COMMIT,
            generated_at=0,
            items=[{"id": "pack.ocr", "status": "not_applicable"}],
        )
        self.assertEqual(checklist["result"], "fail")
        self.assertEqual(checklist["items"][0]["status"], "fail")
        self.assertEqual(checklist["items"][0]["code"], M.EVIDENCE_MISSING)

        passing = M.build_checklist(
            version=support.VERSION,
            commit=support.COMMIT,
            generated_at=0,
            items=[
                {
                    "id": "pack.ocr",
                    "status": "not_applicable",
                    "reason": "the OCR pack is not shipped",
                }
            ],
        )
        self.assertEqual(passing["result"], "pass")

    # -- R23 --------------------------------------------------------------

    def test_checklist_blocks_on_missing_or_stale_budget_report(self) -> None:
        """R23: a missing report or another config hash blocks the release."""

        def missing(evidence: dict) -> None:
            evidence["budgets"][0]["report"] = (
                "docs/benchmarks/results/2026-11-29-release/absent.md"
            )

        self.mutate_evidence(missing)
        item = self.assert_failure("budget.S1", M.EVIDENCE_MISSING)
        self.assertIn("missing", item["message"])

        self.rebuild("stale")

        def stale(evidence: dict) -> None:
            evidence["budgets"][0]["config_hash"] = "0" * 64

        self.mutate_evidence(stale)
        self.assert_failure("budget.S1", M.EVIDENCE_STALE)

    def test_checklist_reports_a_budget_miss_as_a_miss(self) -> None:
        """R23: a miss reports the measured value and the threshold."""

        def miss(evidence: dict) -> None:
            for entry in evidence["budgets"]:
                if entry["gate"] == "D2":
                    entry["measured_bytes"] = 400_000_000

        self.mutate_evidence(miss)
        item = self.assert_failure("budget.D2", M.GATE_FAILED)
        self.assertIn("400000000", item["measured"])
        self.assertIn("350000000", item["measured"])

    def test_checklist_reports_a_d1_miss(self) -> None:
        """R5/R23: D1 is the exact on-disk size, never rounded in the client's favour."""

        budget = 1_000
        config = json.loads(
            (support.TOOL_DIR / "release.config.json").read_text(encoding="utf-8")
        )
        config["installer_budget_bytes"] = budget
        config_path = self.fixture.extra / "tiny-budget.json"
        support.replace_json(config_path, config)

        def lower_threshold(evidence: dict) -> None:
            for entry in evidence["budgets"]:
                if entry["gate"] == "D1":
                    entry["threshold_bytes"] = budget

        self.mutate_evidence(lower_threshold)
        target = next((self.fixture.artifacts / "windows-x86_64" / "msi").iterdir())
        payload = b"x" * (budget + 1)
        target.write_bytes(payload)
        digest = M.sha256_bytes(payload)
        record = json.loads(self.paths["record"].read_text(encoding="utf-8"))
        for artifact in record["artifacts"]:
            if artifact["file"] == target.name:
                artifact["bytes"] = len(payload)
                artifact["sha256"] = digest
        support.replace_json(self.paths["record"], record)
        (self.paths["release"] / "SHA256SUMS").write_text(
            M.sha256sums_text(record["artifacts"]), encoding="utf-8", newline="\n"
        )
        item = self.assert_failure(
            "budget.D1", M.GATE_FAILED, extra=("--config", str(config_path))
        )
        self.assertIn("1001", item["measured"])
        self.assertIn("1000", item["measured"])

    def test_checklist_marks_provisional_budgets_without_omitting_them(self) -> None:
        """R23: an unlocked budget is provisional with its measured value."""

        def unlock(evidence: dict) -> None:
            for entry in evidence["budgets"]:
                if entry["gate"] == "S1":
                    entry["locked"] = False

        self.mutate_evidence(unlock)
        exit_code, checklist, _stderr = self.run_checklist()
        self.assertEqual(exit_code, M.EXIT_OK)
        item = self.item(checklist, "budget.S1")
        self.assertEqual(item["status"], "provisional")
        self.assertIn("measured", item)

    def test_checklist_reads_d2_from_the_provisioning_report(self) -> None:
        """R23: D2 is measured and owned by SPEC-0013, never recomputed here."""

        def measure(evidence: dict) -> None:
            for entry in evidence["budgets"]:
                if entry["gate"] == "D2":
                    entry["measured_bytes"] = 340_000_000

        self.mutate_evidence(measure)
        exit_code, checklist, _stderr = self.run_checklist()
        self.assertEqual(exit_code, M.EXIT_OK)
        item = self.item(checklist, "budget.D2")
        self.assertEqual(item["status"], "pass")
        self.assertIn("340000000", item["measured"])
        self.assertIn("350000000", item["measured"])

        # A report that quietly declares a larger threshold is refused.
        def override(evidence: dict) -> None:
            for entry in evidence["budgets"]:
                if entry["gate"] == "D2":
                    entry["threshold_bytes"] = 400_000_000

        self.mutate_evidence(override)
        self.assert_failure("budget.D2", M.EVIDENCE_STALE)

    def test_checklist_requires_a_tier_label(self) -> None:
        """R23: a budget report without a labelled tier is not evidence."""

        def untier(evidence: dict) -> None:
            evidence["budgets"][0].pop("tier")

        self.mutate_evidence(untier)
        self.assert_failure("budget.S1", M.EVIDENCE_STALE)

        # T2 is iteration-only and never claims a budget is met.
        self.rebuild("t2")

        def t2(evidence: dict) -> None:
            evidence["budgets"][0]["tier"] = "T2"

        self.mutate_evidence(t2)
        self.assert_failure("budget.S1", M.EVIDENCE_STALE)

    # -- R24 --------------------------------------------------------------

    def test_checklist_requires_each_quality_gate_decision(self) -> None:
        """R24: Q1-Q7 each need a decision, a report, and (on adopt) an ADR."""

        def drop(evidence: dict) -> None:
            evidence["quality"] = [
                entry for entry in evidence["quality"] if entry["gate"] != "Q1"
            ]

        self.mutate_evidence(drop)
        self.assert_failure("quality.Q1", M.EVIDENCE_MISSING)

        self.rebuild("decision")

        def no_adr(evidence: dict) -> None:
            for entry in evidence["quality"]:
                if entry["gate"] == "Q1":
                    entry.pop("adr")

        self.mutate_evidence(no_adr)
        self.assert_failure("quality.Q1", M.EVIDENCE_MISSING)

    def test_checklist_blocks_on_missing_quality_report(self) -> None:
        """R24: a quality report or the Q2 bound must be present."""

        def missing(evidence: dict) -> None:
            for entry in evidence["quality"]:
                if entry["gate"] == "Q1":
                    entry["report"] = (
                        "docs/benchmarks/results/2026-11-29-release/absent.md"
                    )

        self.mutate_evidence(missing)
        self.assert_failure("quality.Q1", M.EVIDENCE_MISSING)

        self.rebuild("q2")

        def regress(evidence: dict) -> None:
            for entry in evidence["quality"]:
                if entry["gate"] == "Q2":
                    entry["max_regression_points"] = 2.5

        self.mutate_evidence(regress)
        item = self.assert_failure("quality.Q2", M.GATE_FAILED)
        self.assertIn("2.5", item["message"])

    # -- R25 --------------------------------------------------------------

    def test_checklist_blocks_on_forbidden_or_missing_notice(self) -> None:
        """R25: a forbidden licence, a missing notice, or a deny failure stops."""

        def forbidden(evidence: dict) -> None:
            evidence["licenses"]["dependencies"][0]["spdx"] = "GPL-3.0"

        self.mutate_evidence(forbidden)
        self.assert_failure("license", M.LICENSE)

        self.rebuild("notices")
        self.rewrite_notices("# Third-party notices\n\n- serde - MIT\n")
        self.assert_failure("license", M.LICENSE)

        self.rebuild("deny-licence")

        def deny(evidence: dict) -> None:
            evidence["deny"]["licenses"] = "error"

        self.mutate_evidence(deny)
        self.assert_failure("license", M.LICENSE)

    def test_review_required_asset_passes_only_with_the_recorded_flag(self) -> None:
        """R25: review_required passes only with the explicit review flag."""

        def review(evidence: dict) -> None:
            evidence["licenses"]["assets"][0]["status"] = "review_required"

        self.mutate_evidence(review)
        self.assert_failure("license", M.LICENSE)

        self.rebuild("review-flag")

        def flag(evidence: dict) -> None:
            evidence["licenses"]["assets"][0]["status"] = "review_required"
            evidence["licenses"]["review_flag"] = True

        self.mutate_evidence(flag)
        exit_code, checklist, _stderr = self.run_checklist()
        self.assertEqual(exit_code, M.EXIT_OK)
        self.assertEqual(self.item(checklist, "license")["status"], "pass")

    # -- R26 --------------------------------------------------------------

    def test_checklist_blocks_on_open_advisory(self) -> None:
        """R26: an unignored advisory or a deny failure blocks the release."""

        def advisory(evidence: dict) -> None:
            evidence["advisories"]["unignored"] = [
                {"crate": "openssl", "id": "RUSTSEC-2026-0001", "severity": "high"}
            ]

        self.mutate_evidence(advisory)
        self.assert_failure("advisories", M.ADVISORY)

        self.rebuild("deny-advisory")

        def deny(evidence: dict) -> None:
            evidence["deny"]["advisories"] = "error"

        self.mutate_evidence(deny)
        self.assert_failure("advisories", M.ADVISORY)

    def test_native_runtime_review_is_required(self) -> None:
        """R26: every bundled native runtime has a recorded CVE review."""

        def drop(evidence: dict) -> None:
            evidence["advisories"]["runtimes"] = [
                review
                for review in evidence["advisories"]["runtimes"]
                if review["name"] != "pdfium"
            ]

        self.mutate_evidence(drop)
        self.assert_failure("advisories", M.ADVISORY)

    def test_advertised_provisioned_runtime_is_reviewed(self) -> None:
        """R26: an advertised provisioned runtime is reviewed like a bundled one."""

        def drop(evidence: dict) -> None:
            evidence["advisories"]["runtimes"] = [
                review
                for review in evidence["advisories"]["runtimes"]
                if review["name"] != "onnxruntime"
            ]

        self.mutate_evidence(drop)
        self.assert_failure("advisories", M.ADVISORY)

    # -- R27 --------------------------------------------------------------

    def test_notes_exist_in_both_locales(self) -> None:
        """R27: both locale notes exist and match the record digest."""

        (self.paths["release"] / "notes.pt.md").unlink()
        self.assert_failure("notes", M.EVIDENCE_MISSING)

        self.rebuild("notes-digest")
        note = self.paths["release"] / "notes.en.md"
        note.write_text(
            note.read_text(encoding="utf-8") + "\ntampered\n", encoding="utf-8"
        )
        self.assert_failure("notes", M.DIGEST_MISMATCH)

    def test_notes_reject_unbacked_claims(self) -> None:
        """R27: a performance claim must link a committed report."""

        note = self.paths["release"] / "notes.en.md"
        self.rewrite_note(
            "en",
            note.read_text(encoding="utf-8") + "\nThis release is 40% faster.\n",
        )
        item = self.assert_failure("notes", M.GATE_FAILED)
        self.assertIn("unbacked", item["message"])

    def test_notes_state_privacy_and_signature_status(self) -> None:
        """R27: notes state systems, signature status, and the privacy rules."""

        note = self.paths["release"] / "notes.en.md"
        self.rewrite_note(
            "en", note.read_text(encoding="utf-8").replace("telemetry", "logging")
        )
        self.assert_failure("notes", M.GATE_FAILED)

        self.rebuild("notes-signature")
        note = self.paths["release"] / "notes.pt.md"
        self.rewrite_note(
            "pt", note.read_text(encoding="utf-8").replace("assinados", "verified")
        )
        self.assert_failure("notes", M.GATE_FAILED)

    # -- R28 --------------------------------------------------------------

    def test_checklist_blocks_on_missing_artifact_or_provenance(self) -> None:
        """R28: a missing file, a changed digest, or incomplete provenance stops."""

        target = self.fixture.artifacts / "linux-x86_64" / "deb"
        next(target.iterdir()).unlink()
        self.assert_failure("artifacts", M.ARTIFACT_MISSING)

        self.rebuild("digest")

        def short(record: dict) -> None:
            record["artifacts"][0]["sha256"] = "abc123"

        self.mutate_record(short)
        self.assert_failure("artifacts", M.DIGEST_MISMATCH)

        self.rebuild("provenance")

        def provenance(record: dict) -> None:
            record["builds"][0]["builder"].pop("image")

        self.mutate_record(provenance)
        self.assert_failure("provenance", M.PROVENANCE_INCOMPLETE)

    def test_checklist_blocks_on_undeclared_signature_or_rebuild_state(self) -> None:
        """R28: an unknown signature state or an unmeasured rebuild stops."""

        def signature(record: dict) -> None:
            record["artifacts"][0]["signature"] = {"state": "maybe"}

        self.mutate_record(signature)
        self.assert_failure("artifacts", M.SIGNATURE_UNDECLARED)

        self.rebuild("rebuild")

        def rebuild(record: dict) -> None:
            record["builds"][0]["reproducibility"] = {"status": "not_run"}

        self.mutate_record(rebuild)
        self.assert_failure("rebuild", M.NOT_REPRODUCIBLE)

    # -- R29 --------------------------------------------------------------

    def test_checklist_rejects_a_foreign_version_or_channel(self) -> None:
        """R8/R23: evidence and record must name the release version and channel."""

        def version(evidence: dict) -> None:
            evidence["version"] = "9.9.9"

        self.mutate_evidence(version)
        self.assert_failure("artifacts", M.VERSION_MISMATCH)

        self.rebuild("channel")

        def channel(record: dict) -> None:
            record["channel"] = "beta"

        self.mutate_record(channel)
        self.assert_failure("artifacts", M.VERSION_MISMATCH)

    def test_checklist_fails_on_a_manifest_the_helper_rejects(self) -> None:
        """R29: the release-trust helper's rejection is final."""

        self.paths["sig"].write_text("REJECT\n", encoding="utf-8")
        self.assert_failure("manifest", M.MANIFEST_REJECTED)

    def test_helper_command_with_a_quoted_path_reaches_the_helper(self) -> None:
        """R29: `--helper-command` runs a quoted helper path that holds spaces."""

        import shutil
        import sys

        spaced = self.fixture.extra / "helper dir" / "release_trust.py"
        spaced.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(self.paths["helper"], spaced)
        arguments = support.checklist_arguments(self.fixture)
        index = arguments.index("--helper")
        arguments[index : index + 2] = [
            "--helper-command",
            f'"{sys.executable}" "{spaced}"',
        ]
        _code, _stdout, _stderr = self.run_cli(arguments)
        checklist = json.loads(self.paths["out"].read_text(encoding="utf-8"))
        self.assertEqual(self.item(checklist, "manifest")["status"], "pass")

    def test_helper_argv_strips_matching_quotes_and_keeps_backslashes(self) -> None:
        """R29: the helper command prefix splits the same way on every host."""

        self.assertEqual(
            M.helper_argv(r'"C:\Program Files\h.exe" --flag'),
            (r"C:\Program Files\h.exe", "--flag"),
        )
        self.assertEqual(
            M.helper_argv("cargo run -p seeky-provision --example release_trust --"),
            ("cargo", "run", "-p", "seeky-provision", "--example", "release_trust", "--"),
        )
        with self.assertRaises(M.ReleaseError) as caught:
            M.helper_argv("   ")
        self.assertEqual(caught.exception.code, M.HELPER_UNAVAILABLE)

    def test_checklist_blocks_on_manifest_version_or_key_mismatch(self) -> None:
        """R29: an unknown key, channel, id, or minimum version is refused."""

        manifest = json.loads(self.paths["manifest"].read_text(encoding="utf-8"))
        manifest["signing_key_id"] = "k9"
        support.replace_json(self.paths["manifest"], manifest)
        self.assert_failure("manifest", M.KEY_MISMATCH)

        manifest["signing_key_id"] = "k1"
        manifest["minimum_app_version"] = "9.0.0"
        support.replace_json(self.paths["manifest"], manifest)
        self.assert_failure("manifest", M.VERSION_MISMATCH)

        manifest["minimum_app_version"] = "0.9.0"
        manifest["manifest_id"] = "stable-other"
        support.replace_json(self.paths["manifest"], manifest)
        self.assert_failure("manifest", M.VERSION_MISMATCH)

    # -- R30 --------------------------------------------------------------

    def test_secret_and_privacy_scan_blocks_release(self) -> None:
        """R30: a secret, an endpoint, a dev override, or a host path stops."""

        artifact = next((self.fixture.artifacts / "windows-x86_64" / "nsis").iterdir())
        artifact.write_bytes(
            artifact.read_bytes() + b"\n-----BEGIN " + b"PRIVATE KEY-----\n"
        )
        self.assert_failure("secrets", M.SECRET_PATTERN)

        self.rebuild("endpoint")
        artifact = next((self.fixture.artifacts / "windows-x86_64" / "nsis").iterdir())
        artifact.write_bytes(artifact.read_bytes() + b"\nhttps://sentry.io/collect\n")
        self.assert_failure("secrets", M.SECRET_PATTERN)

        self.rebuild("host-path")
        note = self.paths["release"] / "notes.en.md"
        note.write_text(
            note.read_text(encoding="utf-8") + "\nBuilt in C:\\Users\\builder\\seeky.\n",
            encoding="utf-8",
        )
        self.assert_failure("privacy", M.SECRET_PATTERN)

        self.rebuild("dotenv")
        (self.fixture.artifacts / "windows-x86_64" / "nsis" / ".env").write_text(
            "TOKEN=not-a-real-secret\n", encoding="utf-8"
        )
        self.assert_failure("secrets", M.SECRET_PATTERN)

    # -- R34 --------------------------------------------------------------

    def test_checklist_requires_green_ci_and_pinned_images(self) -> None:
        """R34: CI must be green at the commit and builder images pinned."""

        def red(evidence: dict) -> None:
            evidence["ci"]["green"] = False

        self.mutate_evidence(red)
        self.assert_failure("ci", M.GATE_FAILED)

        self.rebuild("ci-checks")

        def missing_check(evidence: dict) -> None:
            evidence["ci"]["checks"] = [
                check for check in evidence["ci"]["checks"] if check != "deny"
            ]

        self.mutate_evidence(missing_check)
        self.assert_failure("ci", M.GATE_FAILED)

        self.rebuild("ci-commit")

        def other_commit(evidence: dict) -> None:
            evidence["ci"]["commit"] = "f" * 40

        self.mutate_evidence(other_commit)
        self.assert_failure("ci", M.EVIDENCE_STALE)

        self.rebuild("ci-image")

        def unpin(record: dict) -> None:
            record["builds"][0]["builder"]["image"] = "ubuntu-latest"

        self.mutate_record(unpin)
        self.assert_failure("ci", M.PROVENANCE_INCOMPLETE)

    # -- R21 / R23 --------------------------------------------------------

    def test_opt_in_pack_keeps_its_own_download_budget(self) -> None:
        """R21/R23: an OCR pack lists O3 and is never counted toward D1/D2."""

        def add_pack(record: dict) -> None:
            record["opt_in_packs"] = [
                {"name": "ocr", "gates": ["O1", "O2", "O3", "O4"]}
            ]

        self.mutate_record(add_pack)

        # Without an O3 entry the pack has no measured download budget.
        exit_code, checklist, _stderr = self.run_checklist()
        self.assertEqual(exit_code, M.EXIT_GATE)
        self.assertEqual(self.item(checklist, "budget.O3")["status"], "fail")
        self.assertEqual(self.item(checklist, "pack.ocr")["status"], "fail")

        # With O1-O4 recorded the pack passes and D1/D2 are unchanged.
        def add_o3(evidence: dict) -> None:
            for gate in ("O1", "O2", "O4"):
                evidence["budgets"].append(
                    {
                        "gate": gate,
                        "report": f"{support.CHECKLIST_REPORT_DIR}/s1.md",
                        "config_hash": support.CONFIG_HASH,
                        "tier": "T1",
                        "locked": True,
                        "measured": "120 units",
                        "threshold": "<= 150 units",
                        "verdict": "pass",
                    }
                )
            evidence["budgets"].append(
                {
                    "gate": "O3",
                    "report": f"{support.CHECKLIST_REPORT_DIR}/s1.md",
                    "config_hash": support.CONFIG_HASH,
                    "tier": "T1",
                    "locked": True,
                    "measured_bytes": 120_000_000,
                    "threshold_bytes": 150_000_000,
                }
            )

        self.mutate_evidence(add_o3)
        exit_code, checklist, _stderr = self.run_checklist()
        self.assertEqual(exit_code, M.EXIT_OK)
        self.assertEqual(self.item(checklist, "pack.ocr")["status"], "pass")
        self.assertEqual(self.item(checklist, "budget.O3")["status"], "pass")
        self.assertEqual(self.item(checklist, "budget.D1")["status"], "pass")

        # A pack over its own download budget fails, and D1/D2 stay untouched.
        def over_o3(evidence: dict) -> None:
            for entry in evidence["budgets"]:
                if entry["gate"] == "O3":
                    entry["measured_bytes"] = 160_000_000

        self.mutate_evidence(over_o3)
        exit_code, checklist, _stderr = self.run_checklist()
        self.assertEqual(exit_code, M.EXIT_GATE)
        self.assertEqual(self.item(checklist, "budget.O3")["status"], "fail")
        self.assertEqual(self.item(checklist, "pack.ocr")["status"], "fail")
        self.assertEqual(self.item(checklist, "budget.D1")["status"], "pass")

    # -- R32 --------------------------------------------------------------

    def test_checklist_errors_are_typed_and_path_free(self) -> None:
        """R32: malformed input exits with a typed failure and no host path."""

        self.paths["evidence"].write_bytes(b'{"schema": 1, "budgets": [}}')
        code, _stdout, stderr = self.run_cli(support.checklist_arguments(self.fixture))
        self.assertEqual(code, M.EXIT_INPUT)
        self.assertTrue(stderr.strip())
        self.assertNotIn(str(self.fixture.root), stderr)
        self.assertNotIn("C:\\", stderr)

        self.paths["evidence"].unlink()
        self.paths["record"].unlink()
        code, _stdout, stderr = self.run_cli(support.checklist_arguments(self.fixture))
        self.assertEqual(code, M.EXIT_INPUT)
        self.assertNotIn(str(self.fixture.root), stderr)
        self.assertIn("release record", stderr)

    def test_checklist_accepts_the_spec_report_flag(self) -> None:
        """SPEC-0015 section 4.5 spells the output flag `--report`."""

        arguments = support.checklist_arguments(self.fixture)
        arguments[arguments.index("--out")] = "--report"
        code, _stdout, stderr = self.run_cli(arguments)
        self.assertEqual(code, M.EXIT_OK)
        self.assertEqual(stderr, "")
        self.assertTrue(self.paths["out"].is_file())

    def test_checklist_records_one_item_per_requirement(self) -> None:
        """R22: the record carries every stable item ID in the fixed order."""

        exit_code, checklist, _stderr = self.run_checklist()
        self.assertEqual(exit_code, M.EXIT_OK)
        ids = [item["id"] for item in checklist["items"]]
        expected = [
            "ci",
            "artifacts",
            "provenance",
            "rebuild",
            "budget.S1",
            "budget.S6",
            "budget.I1",
            "budget.R1",
            "budget.D1",
            "budget.D2",
            "quality.Q1",
            "quality.Q7",
            "license",
            "advisories",
            "manifest",
            "secrets",
            "privacy",
            "notes",
            "pack.ocr",
            "pack.visual",
        ]
        for item_id in expected:
            self.assertIn(item_id, ids)
        self.assertEqual(ids[:4], ["ci", "artifacts", "provenance", "rebuild"])
        self.assertEqual(ids[-2:], ["pack.ocr", "pack.visual"])
        self.assertTrue(checklist["generated_at_unix_s"] > 0)
        self.assertEqual(checklist["result"], "pass")
        for item in checklist["items"]:
            if item["status"] == "not_applicable":
                self.assertTrue(item.get("reason"))


if __name__ == "__main__":
    unittest.main()
