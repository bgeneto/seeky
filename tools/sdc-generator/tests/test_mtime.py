"""Materialized file mtimes (SPEC-0004-R4, decision log D-0095).

A corpus row declares ``metadata.modified_at``; the engine indexes the
filesystem mtime for date filters, so the rendered file must carry that
instant. Before this was enforced every file carried the generation time and
every date-windowed query was structurally unanswerable.
"""

from __future__ import annotations

import contextlib
import io
import json
import os
import time
import unittest

from support import build_mini, corpus_rows, temporary_directory

from sdc_generator.build import stamp_mtimes
from sdc_generator.cli import main as cli_main
from sdc_generator.derive import parse_iso_utc
from sdc_generator.errors import SdcError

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


# The instant the smoke-gate workflow used to pin every corpus file to.
PIN_NS = 1_577_836_800 * SECOND_NS  # 2020-01-01T00:00:00Z


def _pin_tree(root) -> None:
    for path in root.rglob("*"):
        if path.is_file():
            os.utime(path, ns=(PIN_NS, PIN_NS))


def _document_mtimes(root) -> dict[str, int]:
    return {
        row["metadata"]["relative_path"]: os.stat(
            root / row["metadata"]["relative_path"]
        ).st_mtime_ns
        for row in corpus_rows(root).values()
    }


def _run_cli(argv: list[str]) -> tuple[int, str, str]:
    out, err = io.StringIO(), io.StringIO()
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        code = cli_main(argv)
    return code, out.getvalue(), err.getvalue()


class StampMtimesTests(unittest.TestCase):
    """`stamp-mtimes` restores declared dates on an existing tree (SPEC-0003-R40, D-0095)."""

    def test_stamp_mtimes_restores_declared_dates_after_a_pin(self) -> None:
        with temporary_directory() as directory:
            root = directory / "corpus"
            build_mini(root)
            _pin_tree(root)
            rows = corpus_rows(root)
            code, stdout, _ = _run_cli(["stamp-mtimes", "--output", str(root)])
            self.assertEqual(code, 0)
            summary = json.loads(stdout)
            self.assertEqual(summary["rows"], len(rows))
            self.assertEqual(summary["stamped"], len(rows))
            self.assertEqual(summary["missing"], [])
            for row in rows.values():
                path = root / row["metadata"]["relative_path"]
                self.assertEqual(
                    os.stat(path).st_mtime_ns,
                    _declared_ns(row["metadata"]["modified_at"]),
                )

    def test_stamp_mtimes_is_idempotent(self) -> None:
        with temporary_directory() as directory:
            root = directory / "corpus"
            build_mini(root)
            before = _document_mtimes(root)
            summary = stamp_mtimes(root)
            self.assertEqual(summary["stamped"], 0)
            self.assertEqual(summary["already_declared"], len(before))
            self.assertEqual(_document_mtimes(root), before)
            _pin_tree(root)
            stamp_mtimes(root)
            again = stamp_mtimes(root)
            self.assertEqual(again["stamped"], 0)
            self.assertEqual(_document_mtimes(root), before)

    def test_stamp_mtimes_reports_missing_files_without_creating_them(self) -> None:
        with temporary_directory() as directory:
            root = directory / "corpus"
            build_mini(root)
            rows = sorted(corpus_rows(root).values(), key=lambda row: row["_id"])
            gone = rows[0]["metadata"]["relative_path"]
            (root / gone).unlink()
            _pin_tree(root)
            code, stdout, stderr = _run_cli(["stamp-mtimes", "--output", str(root)])
            self.assertEqual(code, 1)
            self.assertEqual(json.loads(stdout)["missing"], [gone])
            self.assertEqual(json.loads(stderr)["code"], "IO_ERROR")
            self.assertFalse((root / gone).exists())
            for row in rows[1:]:
                path = root / row["metadata"]["relative_path"]
                self.assertEqual(
                    os.stat(path).st_mtime_ns,
                    _declared_ns(row["metadata"]["modified_at"]),
                )

    def test_stamp_mtimes_rejects_missing_or_unparseable_modified_at(self) -> None:
        cases = {
            "missing": lambda metadata: metadata.pop("modified_at"),
            "unparseable": lambda metadata: metadata.update(modified_at="not-a-date"),
            "no_offset": lambda metadata: metadata.update(
                modified_at="2021-03-04T05:06:07"
            ),
            "escapes_tree": lambda metadata: metadata.update(
                relative_path="../outside.txt"
            ),
        }
        for name, corrupt in cases.items():
            with self.subTest(case=name), temporary_directory() as directory:
                root = directory / "corpus"
                build_mini(root)
                lines = (root / "corpus.jsonl").read_text(encoding="utf-8").splitlines()
                row = json.loads(lines[2])
                corrupt(row["metadata"])
                lines[2] = json.dumps(row, ensure_ascii=False)
                (root / "corpus.jsonl").write_text(
                    "\n".join(lines) + "\n", encoding="utf-8", newline="\n"
                )
                _pin_tree(root)
                with self.assertRaises(SdcError) as raised:
                    stamp_mtimes(root)
                self.assertEqual(raised.exception.code, "SCHEMA_INVALID")
                self.assertEqual(raised.exception.line, 3)
                for path in root.rglob("*"):
                    if path.is_file():
                        self.assertEqual(os.stat(path).st_mtime_ns, PIN_NS, path.name)


if __name__ == "__main__":
    unittest.main()
