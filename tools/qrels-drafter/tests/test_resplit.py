"""`resplit` re-pairs dev/test over the non-rejected queries (WP-1.4 C4).

`judgments freeze-split` recomputes the SPEC-0004 5.4 assignment over the
queries that are not rejected. After a review rejects queries, or after new
drafts are appended, the stored splits must be recomputed the same way, or
freezing fails with "split does not match the frozen assignment".
"""

from __future__ import annotations

import shutil
import tempfile
import unittest
from collections import Counter, defaultdict
from pathlib import Path

import support
from qrels_drafter.emit import pair_strata
from qrels_drafter.jsonio import jsonl_bytes, load_json, read_jsonl, write_bytes
from qrels_drafter.pipeline import run_resplit


def _stratum(row: dict) -> tuple[str, str, str]:
    return (row["category"], row["language_slice"], row["configuration"])


class Resplit(unittest.TestCase):
    def setUp(self):
        self.directory = Path(tempfile.mkdtemp(prefix="qrels-resplit-")) / "draft"
        shutil.copytree(support.draft_fixture(), self.directory)
        self.path = self.directory / "queries.draft.jsonl"

    def tearDown(self):
        shutil.rmtree(self.directory.parent, ignore_errors=True)

    def _reject(self, count_per_stratum: int) -> dict[str, dict]:
        rows = read_jsonl(self.path)
        seen: Counter = Counter()
        for row in rows:
            key = _stratum(row)
            if seen[key] < count_per_stratum:
                row["provenance"]["state"] = "rejected"
                seen[key] += 1
        write_bytes(self.path, jsonl_bytes(rows))
        return {row["_id"]: row for row in rows}

    def test_splits_match_the_freeze_split_recomputation(self):
        before = self._reject(2)
        summary = run_resplit(self.directory)
        after = read_jsonl(self.path)
        seed = load_json(self.directory / "judgment-set.json")["split_seed"]
        strata = defaultdict(list)
        for row in after:
            if row["provenance"]["state"] != "rejected":
                strata[_stratum(row)].append(row["_id"])
        expected = pair_strata(dict(strata), seed)
        counts = Counter()
        for row in after:
            if row["provenance"]["state"] == "rejected":
                self.assertEqual(row["split"], before[row["_id"]]["split"], row["_id"])
            else:
                self.assertEqual(row["split"], expected[row["_id"]], row["_id"])
                counts[(_stratum(row), row["split"])] += 1
        for key in strata:
            self.assertEqual(counts[(key, "dev")], counts[(key, "test")], key)
        self.assertEqual(summary["eligible"]["dev"], summary["eligible"]["test"])

    def test_only_the_split_field_changes(self):
        before = self._reject(2)
        run_resplit(self.directory)
        for row in read_jsonl(self.path):
            old = dict(before[row["_id"]])
            old.pop("split")
            new = dict(row)
            new.pop("split")
            self.assertEqual(new, old, row["_id"])

    def test_counts_cover_every_query(self):
        self._reject(2)
        run_resplit(self.directory)
        rows = read_jsonl(self.path)
        counts = load_json(self.directory / "judgment-set.json")["query_counts"]
        self.assertEqual(counts["dev"] + counts["test"], len(rows))

    def test_resplit_is_idempotent(self):
        self._reject(2)
        run_resplit(self.directory)
        first = self.path.read_bytes()
        self.assertEqual(run_resplit(self.directory)["moved"], 0)
        self.assertEqual(self.path.read_bytes(), first)

    def test_odd_stratum_is_refused_without_writing(self):
        self._reject(1)
        original = self.path.read_bytes()
        manifest = (self.directory / "judgment-set.json").read_bytes()
        with self.assertRaises(ValueError):
            run_resplit(self.directory)
        self.assertEqual(self.path.read_bytes(), original)
        self.assertEqual((self.directory / "judgment-set.json").read_bytes(), manifest)


if __name__ == "__main__":
    unittest.main()
