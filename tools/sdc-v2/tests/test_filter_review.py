"""SPEC-0004 5.6 / D-0116: filtering review rejections before apply-review."""

from __future__ import annotations

import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from sdc_v2.errors import AssemblyError  # noqa: E402
from sdc_v2.filter_review import FilterOptions, filter_review  # noqa: E402


def row(query_id: str, verdict: str) -> str:
    return json.dumps({"query_id": query_id, "verdict": verdict}, sort_keys=True)


class FilterReviewTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        self.review = self.root / "review.jsonl"
        self.output = self.root / "filtered.jsonl"

    def write(self, *lines: str) -> None:
        self.review.write_text("".join(line + "\n" for line in lines), encoding="utf-8")

    def test_rejects_are_dropped_and_the_rest_are_kept_byte_for_byte(self):
        self.write(row("q1", "accept"), row("q2", "reject"), row("q3", "fix_grades"))
        report = filter_review(FilterOptions(review=self.review, output=self.output))
        kept = self.output.read_text(encoding="utf-8").splitlines()
        self.assertEqual(kept, [row("q1", "accept"), row("q3", "fix_grades")])
        self.assertEqual(report["reviewed_queries"], 3)
        self.assertEqual(report["kept_queries"], 2)
        self.assertEqual(report["dropped_queries"], 1)
        self.assertEqual(report["dropped_sample"], ["q2"])
        self.assertEqual(report["verdict_counts"]["reject"], 1)

    def test_the_dropped_rows_are_written_for_adjudication(self):
        rejects = self.root / "rejects.jsonl"
        self.write(row("q1", "accept"), row("q2", "reject"), row("q3", "reject"))
        report = filter_review(
            FilterOptions(review=self.review, output=self.output, rejects=rejects)
        )
        self.assertEqual(rejects.read_text(encoding="utf-8"),
                         row("q2", "reject") + "\n" + row("q3", "reject") + "\n")
        self.assertEqual(report["rejects"], "rejects.jsonl")
        self.assertEqual(self.output.read_text(encoding="utf-8"), row("q1", "accept") + "\n")

    def test_the_kept_and_dropped_logs_must_differ(self):
        self.write(row("q1", "reject"))
        with self.assertRaises(AssemblyError):
            filter_review(
                FilterOptions(review=self.review, output=self.output,
                              rejects=self.output, force=True)
            )

    def test_a_report_is_written_when_asked(self):
        self.write(row("q1", "accept"), row("q2", "reject"))
        report_path = self.root / "report.json"
        filter_review(
            FilterOptions(review=self.review, output=self.output, report=report_path)
        )
        self.assertEqual(json.loads(report_path.read_text(encoding="utf-8"))["dropped_queries"], 1)

    def test_an_existing_output_is_refused_without_force(self):
        self.write(row("q1", "accept"))
        self.output.write_text("", encoding="utf-8")
        with self.assertRaises(AssemblyError):
            filter_review(FilterOptions(review=self.review, output=self.output))
        filter_review(FilterOptions(review=self.review, output=self.output, force=True))
        self.assertEqual(self.output.read_text(encoding="utf-8"), row("q1", "accept") + "\n")

    def test_an_unknown_verdict_is_refused(self):
        self.write(row("q1", "maybe"))
        with self.assertRaises(AssemblyError):
            filter_review(FilterOptions(review=self.review, output=self.output))

    def test_a_duplicate_query_is_refused(self):
        self.write(row("q1", "accept"), row("q1", "reject"))
        with self.assertRaises(AssemblyError):
            filter_review(FilterOptions(review=self.review, output=self.output))

    def test_the_input_cannot_be_the_output(self):
        self.write(row("q1", "reject"))
        with self.assertRaises(AssemblyError):
            filter_review(
                FilterOptions(review=self.review, output=self.review, force=True)
            )

    def test_dropping_everything_writes_an_empty_log(self):
        self.write(row("q1", "reject"))
        report = filter_review(
            FilterOptions(review=self.review, output=self.output, drop=("reject",))
        )
        self.assertEqual(self.output.read_text(encoding="utf-8"), "")
        self.assertEqual(report["kept_queries"], 0)


if __name__ == "__main__":
    unittest.main()
