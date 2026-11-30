"""``prepare-review`` tests plus the ``apply-review`` integration (SPEC-0004 R21).

The integration test runs the real ``qrels_drafter.review.apply_review`` over a
synthetic pool and review log in a temporary directory, then validates the
resulting set with the generator and assembles it -- the three steps the sdc-v2
pipeline performs, offline and with no committed corpus text.
"""

from __future__ import annotations

import hashlib
import json
import tempfile
import unittest
from pathlib import Path

import support

from qrels_drafter.review import apply_review, prompt_sha256
from sdc_v2.assemble import Options, assemble
from sdc_v2.check import check, run_validate
from sdc_v2.errors import AssemblyError
from sdc_v2.jsonio import jsonl_bytes, pretty_json_bytes
from sdc_v2.prepare import (
    POOL_FILES,
    PrepareOptions,
    format_report,
    next_command,
    prepare_review,
)

REVIEW_PROMPT = support.REPO_ROOT / "docs" / "benchmarks" / "judgment-review-prompt.md"


def _sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


class PrepareReviewTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)
        self.corpus = support.write_corpus(self.root / "corpus")
        self.v1 = support.write_v1(self.root / "v1")
        self.pool = support.write_raw_pool(self.root / "pool")
        self.work = support.draft_output(self.root, "sdc-v2-review")

    def options(self, **kwargs) -> PrepareOptions:
        return PrepareOptions(
            v1=kwargs.pop("v1", self.v1),
            pool=kwargs.pop("pool", self.pool),
            output=kwargs.pop("output", self.work),
            **kwargs,
        )

    def test_prepare_review_writes_a_state_draft_working_set(self) -> None:
        report = prepare_review(self.options())

        self.assertEqual(
            sorted(path.name for path in self.work.iterdir()),
            ["judgment-set.json", "pools.draft.jsonl", "qrels.draft.documents.jsonl", "qrels.draft.passages.jsonl", "queries.draft.jsonl"],
        )
        manifest = json.loads((self.work / "judgment-set.json").read_text(encoding="utf-8"))
        self.assertEqual(manifest["judgment_set_id"], "sdc-v2")
        self.assertEqual(manifest["state"], "draft")
        self.assertEqual(manifest["supersedes"], "sdc-v1")
        self.assertEqual(manifest["compatible_corpus_hashes"], [support.CORPUS_HASH])
        self.assertEqual(manifest["query_counts"], {"dev": 2, "test": 0})
        self.assertEqual(manifest["split_seed"], support.SPLIT_SEED)
        self.assertEqual(manifest["query_file_sha256"], {})
        self.assertEqual(manifest["file_sha256"], {})
        self.assertEqual(report["queries"], {"dev": 2, "test": 0})

    def test_prepare_review_presents_the_dev_queries_as_drafts(self) -> None:
        prepare_review(self.options())
        queries = support.read_rows(self.work / "queries.draft.jsonl")

        self.assertEqual([row["_id"] for row in queries], ["q-sdc-v1-000001", "q-sdc-v1-000002"])
        self.assertTrue(all(row["split"] == "dev" for row in queries))
        for row in queries:
            self.assertEqual(row["provenance"]["state"], "draft")
            self.assertEqual(row["provenance"]["verified_by"], [])
            self.assertIsNone(row["provenance"]["adjudicated_by"])
            # Who drafted it, and with which prompt/config, is not rewritten.
            if row["category"] == "known_item":
                self.assertEqual(row["provenance"]["drafted_by"], "tool:qrels-drafter@0.1.0")
                self.assertEqual(row["provenance"]["tool_config_sha256"], support.TOOL_HASH)
            else:
                self.assertEqual(
                    row["provenance"]["drafted_by"], "llm:claude-opus-5-5@claude-opus-5-5"
                )
                self.assertEqual(row["provenance"]["llm_prompt_sha256"], support.TOOL_HASH)

    def test_prepare_review_copies_the_pool_judgments_unchanged(self) -> None:
        report = prepare_review(self.options())

        for name in POOL_FILES:
            self.assertEqual(
                _sha((self.work / name).read_bytes()),
                _sha((self.pool / name).read_bytes()),
                name,
            )
        rows = support.read_rows(self.work / "qrels.draft.documents.jsonl") + support.read_rows(
            self.work / "qrels.draft.passages.jsonl"
        )
        self.assertTrue(rows)
        self.assertEqual({row["provenance"]["state"] for row in rows}, {"draft"})
        self.assertEqual(report["judgments"]["states"], {"draft": len(rows)})
        self.assertEqual(report["judgments"]["documents"], 5)
        self.assertEqual(report["judgments"]["passages"], 2)
        self.assertEqual(report["pools"], len(support.pool_rows()))

    def test_prepare_review_prints_the_apply_review_command(self) -> None:
        report = prepare_review(
            self.options(
                corpus=self.corpus,
                review=self.root / "review.jsonl",
                reviewer=support.REVIEWER,
            )
        )
        command = report["next_command"]
        self.assertEqual(
            command,
            "python -m qrels_drafter apply-review "
            f"--corpus {self.corpus} --set {self.work} "
            f"--review {self.root / 'review.jsonl'} --reviewer {support.REVIEWER}",
        )
        self.assertIn("apply-review", format_report(report))

    def test_prepare_review_leaves_placeholders_in_the_command_by_default(self) -> None:
        command = next_command(self.options())
        self.assertIn("--corpus <sdc-s tree>", command)
        self.assertIn("--review <review log>", command)
        self.assertIn("--reviewer llm:<model-id>@<immutable-revision>", command)

    def test_prepare_review_refuses_a_pool_a_review_already_touched(self) -> None:
        with self.assertRaises(AssemblyError) as caught:
            prepare_review(self.options(pool=support.write_pool(self.root / "pool-reviewed")))
        self.assertEqual(caught.exception.code, "INELIGIBLE")
        self.assertIn("assemble", caught.exception.message)

    def test_prepare_review_refuses_a_pool_row_from_the_test_split(self) -> None:
        rows = support.pool_rows()
        rows[0] = dict(rows[0], query_id="q-sdc-v1-000003")
        pool = support.write_pool(self.root / "pool-test", rows=rows)
        with self.assertRaises(AssemblyError) as caught:
            prepare_review(self.options(pool=pool))
        self.assertEqual(caught.exception.code, "POOL_INVALID")

    def test_prepare_review_refuses_a_foreign_pool_system(self) -> None:
        rows = support.pool_rows()
        rows[0] = dict(rows[0], system_id="b0-filename-only")
        pool = support.write_pool(self.root / "pool-foreign", rows=rows)
        with self.assertRaises(AssemblyError) as caught:
            prepare_review(self.options(pool=pool))
        self.assertEqual(caught.exception.code, "POOL_INVALID")
        self.assertEqual(caught.exception.field, "system_id")

    def test_prepare_review_refuses_an_existing_output(self) -> None:
        prepare_review(self.options())
        with self.assertRaises(AssemblyError) as caught:
            prepare_review(self.options())
        self.assertEqual(caught.exception.code, "OUTPUT_EXISTS")

    def test_prepare_review_refuses_output_outside_the_quarantine(self) -> None:
        with self.assertRaises(AssemblyError) as caught:
            prepare_review(self.options(output=self.root / "elsewhere"))
        self.assertEqual(caught.exception.code, "SCHEMA_INVALID")

    def test_prepare_review_dry_run_writes_nothing(self) -> None:
        report = prepare_review(self.options(dry_run=True))
        self.assertFalse(self.work.exists())
        self.assertEqual(report["written"], [])
        self.assertTrue(report["dry_run"])


class ApplyReviewIntegrationTest(unittest.TestCase):
    """The real pipeline: prepare-review, apply-review, validate, assemble."""

    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)
        self.corpus = support.write_corpus(self.root / "corpus")
        self.v1 = support.write_v1(self.root / "v1")
        self.pool = support.write_raw_pool(self.root / "pool")
        self.work = support.draft_output(self.root, "sdc-v2-review")
        prepare_review(PrepareOptions(v1=self.v1, pool=self.pool, output=self.work))
        self.log = support.write_review_log(self.root)

    def test_apply_review_accepts_the_prepared_working_set(self) -> None:
        summary = apply_review(
            self.corpus,
            self.work,
            self.log,
            support.REVIEWER,
            prompt_sha256(REVIEW_PROMPT),
        )

        self.assertEqual(summary["accept"], 1)
        self.assertEqual(summary["fix_grades"], 1)
        self.assertGreater(summary["verified_records"], 0)
        self.assertEqual(summary["out_of_scope"], [])

        queries = support.read_rows(self.work / "queries.draft.jsonl")
        self.assertTrue(all(row["provenance"]["state"] == "verified" for row in queries))
        self.assertTrue(
            all(row["provenance"]["verified_by"] == [support.REVIEWER] for row in queries)
        )

        documents = {
            (row["query_id"], row["document_id"]): row
            for row in support.read_rows(self.work / "qrels.draft.documents.jsonl")
        }
        accepted = documents[("q-sdc-v1-000001", "doc-beta")]
        self.assertEqual(accepted["provenance"]["state"], "verified")
        self.assertEqual(accepted["grade"], 2)
        self.assertEqual(accepted["provenance"]["drafted_by"], support.POOL_DRAFTER)

        changed = documents[("q-sdc-v1-000002", "doc-alpha")]
        self.assertEqual(changed["grade"], 2)
        self.assertEqual(changed["evidence_passage_ids"], ["doc-alpha:p:b-0001"])
        # A changed grade is the reviewer's own draft, never an instant verify.
        self.assertEqual(changed["provenance"]["state"], "draft")
        self.assertEqual(changed["provenance"]["drafted_by"], support.REVIEWER)
        self.assertEqual(changed["provenance"]["verified_by"], [])

    def test_the_reviewed_set_validates_with_the_generator(self) -> None:
        apply_review(
            self.corpus, self.work, self.log, support.REVIEWER, prompt_sha256(REVIEW_PROMPT)
        )
        validation = run_validate(self.work, self.corpus, allow_draft=True)
        self.assertEqual(validation["returncode"], 0, validation["stderr"])
        self.assertEqual(validation["summary"]["state"], "draft")
        self.assertEqual(validation["summary"]["queries"], 2)
        self.assertEqual(validation["summary"]["documents"], 5)

    def test_the_reviewed_working_set_feeds_assemble(self) -> None:
        apply_review(
            self.corpus, self.work, self.log, support.REVIEWER, prompt_sha256(REVIEW_PROMPT)
        )
        output = support.draft_output(self.root)
        report = assemble(Options(v1=self.v1, pool=self.work, output=output))

        # The four accepted pairs are added; the reviewer's own draft is not.
        self.assertEqual(report["added"], {"documents": 4, "passages": 1})
        self.assertEqual(report["excluded_pool_rows"], {"documents": {"draft": 1}, "passages": {"draft": 1}})
        self.assertEqual(report["unjudged_pairs_detail"], [["q-sdc-v1-000002", "doc-alpha"]])
        states = {
            row["provenance"]["state"]
            for row in support.read_rows(output / "qrels.draft.documents.jsonl")
        }
        self.assertEqual(states, {"verified", "adjudicated"})

        checked, code = check(output, self.corpus)
        self.assertEqual(code, 0, checked["validation"]["stderr"])


if __name__ == "__main__":
    unittest.main()
