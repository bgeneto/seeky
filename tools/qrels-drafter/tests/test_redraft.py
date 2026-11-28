"""`redraft` appends fresh tool drafts and never touches reviewed records.

C2 replaces the rejected `known_item` queries of `sdc-v1`: the review trail
(verified and rejected rows) must stay byte-for-byte, new queries get IDs after
the current maximum, and their splits pair inside each stratum (SPEC-0004 5.4).
"""

from __future__ import annotations

import shutil
import tempfile
import unittest
from collections import Counter
from dataclasses import replace
from pathlib import Path

import support
from qrels_drafter import config
from qrels_drafter.jsonio import jsonl_bytes, read_jsonl, write_bytes
from qrels_drafter.pipeline import run_redraft

_PREFIX = "q-sdc-v1-"


class Redraft(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.directory = Path(tempfile.mkdtemp(prefix="qrels-redraft-")) / "draft"
        shutil.copytree(support.draft_fixture(), cls.directory)
        queries = read_jsonl(cls.directory / "queries.draft.jsonl")
        for row in queries:
            if row["category"] == "known_item":
                row["provenance"]["state"] = "rejected"
        write_bytes(cls.directory / "queries.draft.jsonl", jsonl_bytes(queries))
        cls.before = {row["_id"]: row for row in queries}
        spec = replace(config.FULL_SET, plan=support.TEST_PLAN)
        cls.summary = run_redraft(support.CORPUS, cls.directory, ["known_item"], spec=spec)
        cls.after = read_jsonl(cls.directory / "queries.draft.jsonl")
        cls.added = [row for row in cls.after if row["_id"] not in cls.before]

    def test_existing_records_are_unchanged(self):
        after = {row["_id"]: row for row in self.after}
        for query_id, row in self.before.items():
            self.assertEqual(after[query_id], row, query_id)

    def test_new_queries_follow_the_plan_with_ids_after_the_maximum(self):
        planned = sum(support.TEST_PLAN["known_item"].values())
        self.assertEqual(len(self.added), planned)
        self.assertEqual(self.summary["added_queries"], planned)
        last = max(int(query_id.removeprefix(_PREFIX)) for query_id in self.before)
        for row in self.added:
            self.assertGreater(int(row["_id"].removeprefix(_PREFIX)), last)
            self.assertEqual(row["category"], "known_item")
            self.assertEqual(row["provenance"]["state"], "draft")
            self.assertEqual(row["provenance"]["drafted_by"], config.drafted_by_tool())
            self.assertNotIn(row["text"].casefold(), {old["text"].casefold() for old in self.before.values()})

    def test_new_strata_are_split_evenly(self):
        counts = Counter((row["language_slice"], row["split"]) for row in self.added)
        for slice_name in {row["language_slice"] for row in self.added}:
            self.assertEqual(counts[(slice_name, "dev")], counts[(slice_name, "test")], slice_name)

    def test_every_new_query_has_judgments(self):
        judged = {row["query_id"] for row in read_jsonl(self.directory / "qrels.draft.documents.jsonl")}
        for row in self.added:
            self.assertIn(row["_id"], judged)

    def test_only_template_categories_can_be_redrafted(self):
        with self.assertRaises(ValueError):
            run_redraft(support.CORPUS, self.directory, ["conceptual"])


if __name__ == "__main__":
    unittest.main()
