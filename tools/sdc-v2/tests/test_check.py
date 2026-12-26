"""``check`` and CLI tests: the generator gate, the plan, and the exit codes."""

from __future__ import annotations

import io
import json
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path

import support

from sdc_v2.assemble import Options, assemble
from sdc_v2.check import check, gates, plan_commands, validate_command
from sdc_v2.cli import main
from sdc_v2.jsonio import read_jsonl


class CheckTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)
        self.corpus, self.v1, self.pool = support.build(self.root)
        self.output = support.draft_output(self.root)
        assemble(Options(v1=self.v1, pool=self.pool, output=self.output))

    def test_check_runs_the_generator_validator_on_a_draft(self) -> None:
        report, code = check(self.output, self.corpus)

        self.assertEqual(code, 0, report)
        self.assertTrue(report["ok"])
        validation = report["validation"]
        self.assertTrue(validation["ran"])
        self.assertEqual(validation["returncode"], 0, validation["stderr"])
        self.assertEqual(validation["summary"]["state"], "draft")
        self.assertEqual(validation["summary"]["queries"], 3)
        self.assertEqual(validation["summary"]["documents"], 4)
        self.assertEqual(validation["summary"]["pools"], 6)
        self.assertIn("--allow-draft", validation["command"])

    def test_check_reports_the_named_spec_tests(self) -> None:
        report, _ = check(self.output, self.corpus)
        names = {gate["test"] for gate in report["gates"]}
        self.assertEqual(
            names,
            {
                "pool_is_depth_20_union_of_all_systems",
                "known_targets_and_manual_candidates_are_pooled",
                "frozen_pool_has_no_unjudged_candidate",
                "test_pool_panel_precedes_exposure",
                "unverified_item_never_enters_test",
                "provenance_is_complete_for_human_llm_and_tool_drafts",
                "explicit_zero_is_distinct_from_unjudged",
            },
        )
        by_name = {gate["test"]: gate for gate in report["gates"]}
        self.assertEqual(by_name["pool_is_depth_20_union_of_all_systems"]["status"], "pass")
        self.assertEqual(by_name["frozen_pool_has_no_unjudged_candidate"]["status"], "open")
        self.assertEqual(by_name["frozen_pool_has_no_unjudged_candidate"]["evidence"]["unjudged"], 4)
        self.assertEqual(by_name["test_pool_panel_precedes_exposure"]["status"], "pass")
        self.assertIn("b0-dense-only", by_name["test_pool_panel_precedes_exposure"]["evidence"]["panel"])
        self.assertEqual(by_name["unverified_item_never_enters_test"]["status"], "pass")

    def test_check_prints_the_freeze_and_publish_plan_without_running_it(self) -> None:
        def published() -> list[tuple[str, int]]:
            root = support.REPO_ROOT / "bench" / "qrels" / "sdc"
            return sorted((path.name, path.stat().st_mtime_ns) for path in root.rglob("*"))

        before = published()
        report, _ = check(self.output, self.corpus)
        commands = report["plan"]["commands"]
        self.assertEqual(len(commands), 4)
        self.assertIn("judgments validate --set", commands[0])
        self.assertIn("--allow-draft", commands[0])
        self.assertIn("judgments freeze-split --draft", commands[1])
        self.assertIn("judgments publish --draft", commands[2])
        self.assertIn("judgments validate --set", commands[3])
        self.assertTrue(commands[3].endswith("sdc-v2 --corpus " + str(self.corpus)))
        self.assertEqual(published(), before)
        self.assertTrue(any("freeze-split refuses" in note for note in report["plan"]["notes"]))

    def test_check_fails_when_the_generator_refuses_the_set(self) -> None:
        # Drop the passage judgment behind a document's evidence: the carrier
        # set now cites a passage it does not judge.
        passages = read_jsonl(self.output / "qrels.draft.passages.jsonl")
        kept = [
            row
            for row in passages
            if not (row["query_id"] == "q-sdc-v1-000001" and row["document_id"] == "doc-beta")
        ]
        from sdc_v2.jsonio import jsonl_bytes

        (self.output / "qrels.draft.passages.jsonl").write_bytes(jsonl_bytes(kept))
        report, code = check(self.output, self.corpus)
        self.assertEqual(code, 1)
        self.assertEqual(report["validation"]["returncode"], 1)
        self.assertIn("evidence_passage_ids", report["validation"]["stderr"])

    def test_check_reports_an_unexposed_test_split_and_the_panel(self) -> None:
        manifest = json.loads((self.output / "judgment-set.json").read_text(encoding="utf-8"))
        manifest["test_exposure"] = "exposed"
        (self.output / "judgment-set.json").write_text(json.dumps(manifest), encoding="utf-8")
        report, code = check(self.output, self.corpus, run_validator=False)
        gate = {item["test"]: item for item in report["gates"]}["test_pool_panel_precedes_exposure"]
        self.assertEqual(gate["status"], "fail")
        self.assertEqual(code, 1)

    def test_check_requires_a_corpus_when_validating(self) -> None:
        with self.assertRaises(Exception) as caught:
            check(self.output, None)
        self.assertEqual(getattr(caught.exception, "code", None), "SCHEMA_INVALID")

    def test_validate_command_shape(self) -> None:
        command = validate_command(
            Path("set"), Path("corpus"), python="py", generator=Path("gen"), allow_draft=True
        )
        self.assertEqual(
            command,
            ["py", "-m", "sdc_generator", "judgments", "validate", "--set", "set", "--corpus", "corpus", "--allow-draft"],
        )

    def test_plan_omits_the_freeze_step_for_a_split_frozen_set(self) -> None:
        split_frozen = support.draft_output(self.root, "sdc-v2-sf")
        assemble(Options(v1=self.v1, pool=self.pool, output=split_frozen, state="split_frozen"))
        manifest = json.loads((split_frozen / "judgment-set.json").read_text(encoding="utf-8"))
        commands, notes = plan_commands(split_frozen, manifest, corpus=self.corpus)
        self.assertEqual(len(commands), 3)
        self.assertFalse(any("freeze-split" in command for command in commands))
        self.assertTrue(any("must not exist yet" in note for note in notes))

    def test_plan_for_a_frozen_set_does_not_use_allow_draft(self) -> None:
        manifest = {"judgment_set_id": "sdc-v2", "state": "frozen"}
        commands, _ = plan_commands(Path("set"), manifest, corpus=None)
        self.assertEqual(len(commands), 1)
        self.assertNotIn("--allow-draft", commands[0])
        self.assertIn("judgments validate", commands[0])

    def test_gates_ignore_unjudged_pairs_in_a_frozen_set_only_when_covered(self) -> None:
        manifest, rows = _set(self.output)
        gate = {item["test"]: item for item in gates(manifest, rows)}
        self.assertEqual(gate["frozen_pool_has_no_unjudged_candidate"]["status"], "open")
        manifest["state"] = "frozen"
        gate = {item["test"]: item for item in gates(manifest, rows)}
        self.assertEqual(gate["frozen_pool_has_no_unjudged_candidate"]["status"], "fail")


class CliTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)
        self.corpus, self.v1, self.pool = support.build(self.root)
        self.output = support.draft_output(self.root)

    def _run(self, argv: list[str]) -> tuple[int, str, str]:
        out, err = io.StringIO(), io.StringIO()
        with redirect_stdout(out), redirect_stderr(err):
            code = main(argv)
        return code, out.getvalue(), err.getvalue()

    def test_assemble_prints_a_machine_readable_summary(self) -> None:
        code, out, err = self._run(
            ["assemble", "--v1", str(self.v1), "--pool", str(self.pool), "--output", str(self.output)]
        )
        self.assertEqual(code, 0, err)
        summary = json.loads(out)
        self.assertEqual(summary["judgment_set_id"], "sdc-v2")
        self.assertEqual(summary["state"], "draft")
        self.assertEqual(summary["unjudged_pairs"], 4)
        self.assertEqual(summary["documents"], 4)

    def test_assemble_prints_a_typed_error_and_exits_two(self) -> None:
        code, out, err = self._run(
            ["assemble", "--v1", str(self.v1), "--pool", str(self.root / "missing"), "--output", str(self.output)]
        )
        self.assertEqual(code, 2)
        error = json.loads(err)
        self.assertEqual(error["file"], "pools.draft.jsonl")
        self.assertEqual(out, "")

    def test_dry_run_leaves_the_tree_untouched(self) -> None:
        code, out, err = self._run(
            [
                "assemble",
                "--v1",
                str(self.v1),
                "--pool",
                str(self.pool),
                "--output",
                str(self.output),
                "--dry-run",
            ]
        )
        self.assertEqual(code, 0, err)
        self.assertFalse(self.output.exists())
        self.assertTrue(json.loads(out)["dry_run"])

    def test_check_prints_the_report_and_the_plan(self) -> None:
        self._run(["assemble", "--v1", str(self.v1), "--pool", str(self.pool), "--output", str(self.output)])
        code, out, err = self._run(
            ["check", "--set", str(self.output), "--corpus", str(self.corpus)]
        )
        self.assertEqual(code, 0, err)
        self.assertIn("sdc-v2 (draft)", out)
        self.assertIn("frozen_pool_has_no_unjudged_candidate", out)
        self.assertIn("plan (not executed):", out)
        self.assertIn("judgments publish", out)
        self.assertIn("ok", out)

    def test_check_json_flag(self) -> None:
        self._run(["assemble", "--v1", str(self.v1), "--pool", str(self.pool), "--output", str(self.output)])
        code, out, err = self._run(
            ["check", "--set", str(self.output), "--corpus", str(self.corpus), "--json"]
        )
        self.assertEqual(code, 0, err)
        report = json.loads(out)
        self.assertTrue(report["ok"])
        self.assertEqual(report["validation"]["returncode"], 0)

    def test_prepare_review_prints_the_next_command(self) -> None:
        raw = support.write_raw_pool(self.root / "raw-pool")
        work = support.draft_output(self.root, "sdc-v2-review")
        code, out, err = self._run(
            [
                "prepare-review",
                "--v1",
                str(self.v1),
                "--pool",
                str(raw),
                "--output",
                str(work),
                "--corpus",
                str(self.corpus),
                "--review",
                str(self.root / "review.jsonl"),
                "--reviewer",
                support.REVIEWER,
            ]
        )
        self.assertEqual(code, 0, err)
        self.assertIn("sdc-v2 working set (draft)", out)
        self.assertIn("next (not run):", out)
        self.assertIn("python -m qrels_drafter apply-review", out)
        self.assertIn(support.REVIEWER, out)
        self.assertTrue((work / "judgment-set.json").is_file())

    def test_prepare_review_json_flag(self) -> None:
        raw = support.write_raw_pool(self.root / "raw-pool")
        work = support.draft_output(self.root, "sdc-v2-review")
        code, out, err = self._run(
            [
                "prepare-review",
                "--v1",
                str(self.v1),
                "--pool",
                str(raw),
                "--output",
                str(work),
                "--json",
            ]
        )
        self.assertEqual(code, 0, err)
        report = json.loads(out)
        self.assertEqual(report["state"], "draft")
        self.assertEqual(report["judgments"]["states"], {"draft": 7})
        self.assertIn("<review log>", report["next_command"])

    def test_prepare_review_prints_a_typed_error(self) -> None:
        code, out, err = self._run(
            [
                "prepare-review",
                "--v1",
                str(self.v1),
                "--pool",
                str(self.root / "missing"),
                "--output",
                str(support.draft_output(self.root, "sdc-v2-review")),
            ]
        )
        self.assertEqual(code, 2)
        self.assertEqual(json.loads(err)["file"], "pools.draft.jsonl")
        self.assertEqual(out, "")


def _set(path: Path) -> tuple[dict, dict]:
    from sdc_v2.assemble import load_set

    return load_set(path)


if __name__ == "__main__":
    unittest.main()
