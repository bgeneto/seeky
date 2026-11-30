"""Materialized file mtimes (SPEC-0004-R4, decision log D-0095).

A corpus row declares ``metadata.modified_at``; the engine indexes the
filesystem mtime for date filters, so the rendered file must carry that
instant. Before this was enforced every file carried the generation time and
every date-windowed query was structurally unanswerable.
"""

from __future__ import annotations

import os
import time
import unittest

from support import build_mini, corpus_rows, temporary_directory

from sdc_generator.derive import parse_iso_utc

SECOND_NS = 1_000_000_000
DAY_NS = 86_400 * SECOND_NS


def _declared_ns(modified_at: str) -> int:
    return int(parse_iso_utc(modified_at).timestamp()) * SECOND_NS


class MaterializedMtimeTests(unittest.TestCase):
    def test_every_rendered_file_carries_declared_modified_at(self) -> None:
        # SPEC-0004-R4: the declared date is the file's date, not the build clock.
        with temporary_directory() as directory:
            root = directory / "corpus"
            build_mini(root)
            rows = corpus_rows(root)
            self.assertEqual(len(rows), 40)
            for doc_id, row in rows.items():
                path = root / row["metadata"]["relative_path"]
                with self.subTest(doc_id=doc_id):
                    stat = os.stat(path)
                    self.assertEqual(
                        stat.st_mtime_ns,
                        _declared_ns(row["metadata"]["modified_at"]),
                    )

    def test_mtime_is_not_the_generation_clock(self) -> None:
        # Regression for D-0095: the previous behavior stamped every file with
        # the build time, so a 2018-2019 window matched nothing.
        with temporary_directory() as directory:
            root = directory / "corpus"
            started = time.time_ns()
            build_mini(root)
            rows = corpus_rows(root)
            for doc_id, row in rows.items():
                path = root / row["metadata"]["relative_path"]
                with self.subTest(doc_id=doc_id):
                    self.assertLess(os.stat(path).st_mtime_ns, started - DAY_NS)

    def test_mtime_survives_a_rebuild_and_is_repeatable(self) -> None:
        # SPEC-0004-R3: one seed, two locations, identical mtimes; a rebuild in
        # place (atomic directory replacement) keeps the declared values.
        with temporary_directory() as first, temporary_directory() as second:
            build_mini(first / "corpus", seed="mtime-v1")
            build_mini(second / "corpus", seed="mtime-v1")
            build_mini(first / "corpus", seed="mtime-v1")
            left = {
                row["metadata"]["relative_path"]: os.stat(
                    first / "corpus" / row["metadata"]["relative_path"]
                ).st_mtime_ns
                for row in corpus_rows(first / "corpus").values()
            }
            right = {
                row["metadata"]["relative_path"]: os.stat(
                    second / "corpus" / row["metadata"]["relative_path"]
                ).st_mtime_ns
                for row in corpus_rows(second / "corpus").values()
            }
            self.assertEqual(left, right)

    def test_byte_copies_carry_their_own_declared_date(self) -> None:
        # A byte copy reuses another document's bytes but not its date.
        with temporary_directory() as directory:
            root = directory / "corpus"
            build_mini(root)
            rows = corpus_rows(root)
            by_content: dict[str, list[dict]] = {}
            for row in rows.values():
                metadata = row["metadata"]
                by_content.setdefault(metadata["content_sha256"], []).append(metadata)
            copies = [
                group
                for group in by_content.values()
                if len({item["relative_path"] for item in group}) > 1
            ]
            self.assertTrue(copies, "testmini has no byte-identical files")
            for group in copies:
                mtimes = {
                    _declared_ns(item["modified_at"]): os.stat(
                        root / item["relative_path"]
                    ).st_mtime_ns
                    for item in group
                }
                for declared, actual in mtimes.items():
                    self.assertEqual(declared, actual)


if __name__ == "__main__":
    unittest.main()
