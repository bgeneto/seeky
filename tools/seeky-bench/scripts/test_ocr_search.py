#!/usr/bin/env python3
"""Tests of ocr_search.py: made-up texts, no network, no seeky-bench."""

from __future__ import annotations

import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import ocr_search  # noqa: E402


def having(own: str, **others: str) -> dict:
    return ocr_search.index_texts([("page", own), *others.items()])


def page_text(*, first: str = "alpha bravo delta gamma", second: str = "Um fim. one two three four five six") -> str:
    """A first and a second half of about the same length."""
    width = max(len(first), len(second)) + 1
    return first.ljust(width) + "\n" + second.ljust(width - 1)


class Words(unittest.TestCase):
    def ask(self, text: str, **others: str) -> tuple[str, int]:
        return ocr_search.question_words(text, "page", having(text, **others))

    def test_takes_the_rarest_words_in_the_order_of_the_page(self) -> None:
        text = page_text(first="Common Zebra usual Quartz Vulto")
        question, refused = self.ask(text, a="common usual", b="common usual")
        self.assertEqual((question, refused), ("zebra quartz vulto", 0))

    def test_the_first_on_the_page_wins_a_tie(self) -> None:
        self.assertEqual(self.ask(page_text(first="delta alpha gamma bravo"))[0], "delta alpha gamma")

    def test_short_words_and_accents(self) -> None:
        question, _ = self.ask(page_text(first="ora São Árvore arvore maçã Ímpar"))
        self.assertEqual(question, "árvore maçã ímpar")

    def test_a_cut_word_is_never_used(self) -> None:
        text = page_text(first="extraordi-\nnarily alpha bravo delta gamma")
        self.assertEqual(self.ask(text)[0], "alpha bravo delta")
        cut = [word.text for word in ocr_search.words_of("uma pala-\n  vra -- dita --\nsim e-\n\"nao")]
        self.assertEqual(cut, ["uma", "pala", "vra", "dita", "sim", "e", "nao"])
        flags = [word.cut for word in ocr_search.words_of("uma pala-\n  vra -- dita --\nsim e-\n\"nao")]
        self.assertEqual(flags, [False, True, True, False, False, True, False])

    def test_only_the_first_half_counts(self) -> None:
        question, _ = self.ask(page_text(second="Fim. zyxwv utsrq ponml kjihg fedcb azert"))
        self.assertEqual(question, "alpha bravo delta")

    def test_words_that_another_text_has_are_made_again(self) -> None:
        question, refused = self.ask(page_text(), other="ALPHA brávo delta", more="gamma")
        self.assertEqual((question, refused), ("alpha bravo gamma", 1))

    def test_a_page_that_others_answer_wholly_is_an_error(self) -> None:
        with self.assertRaises(ValueError):
            self.ask(page_text(), other=page_text())


class Piece(unittest.TestCase):
    def ask(self, text: str, **others: str) -> tuple[str, int, bool]:
        return ocr_search.question_piece(text, "page", having(text, **others))

    def test_takes_six_words_after_the_first_sentence_end_of_the_second_half(self) -> None:
        first = "No. we are not here, and it is long enough"
        second = "fill up. A Casa é de um só, meu bom amigo"
        self.assertEqual(self.ask(page_text(first=first, second=second)), ("a casa é de um só", 0, False))

    def test_without_a_sentence_end_the_half_starts(self) -> None:
        question, refused, without_end = self.ask(page_text(first="x " * 30, second="one two, three four five six"))
        self.assertEqual((question, refused, without_end), ("one two three four five six", 0, True))

    def test_a_sentence_end_with_nothing_after_it_does_not_count(self) -> None:
        question, _, without_end = self.ask(page_text(first="x " * 30, second="one two three four five six ?»"))
        self.assertEqual((question, without_end), ("one two three four five six", True))

    def test_runs_over_two_lines_but_not_three_and_not_over_a_cut_word(self) -> None:
        second = "aa. bb cc\ndd ee\nff gg hh ii-\njj kk ll mm nn oo\npp"
        question, _, _ = self.ask("x " * 24 + "\n" + second)
        self.assertEqual(question, "kk ll mm nn oo pp")
        question, _, _ = self.ask("x " * 20 + "\naa. bb cc dd\nee ff gg hh")
        self.assertEqual(question, "bb cc dd ee ff gg")

    def test_a_piece_that_another_text_has_moves_one_word_on(self) -> None:
        text = page_text(first="x " * 30, second="Um. one two three four five six seven")
        question, refused, _ = self.ask(text, other="six five four three two one")
        self.assertEqual((question, refused), ("two three four five six seven", 1))


def make_inputs(root: Path) -> tuple[Path, Path]:
    """A made-up desk corpus of one file, and one made-up page for each damage."""
    desk, pages = root / "desk", root / "pages"
    (desk / "files" / "documents").mkdir(parents=True)
    (desk / "files" / "documents" / "note.txt").write_bytes(b"common words only")
    text_hash = ocr_search.sha256(b"common words only")
    rows = {
        "corpus.jsonl": [{"_id": "doc-1", "text": "common words only"}],
        "passages.jsonl": [{"_id": "doc-1:p:b-1", "text": "common words only"}],
        "extraction-truth.jsonl": [{"document_id": "doc-1"}],
        "duplicate-clusters.jsonl": [],
        "versions.jsonl": [],
    }
    manifest = {
        "corpus_id": "sdc-desk",
        "default_roots": ["files/documents"],
        "code_enabled_roots": ["files/documents", "files/code"],
        "files": [{"path": "files/documents/note.txt", "byte_count": 17, "sha256": text_hash}],
        "sidecars": {name: ocr_search.write_rows(desk / name, value) for name, value in rows.items()},
        "document_count": 1,
        "passage_count": 1,
    }
    manifest["corpus_hash"] = ocr_search.corpus_hash(manifest)
    (desk / "manifest.json").write_text(json.dumps(manifest), encoding="utf-8")
    for index, (damage, suffix) in enumerate((("clean", "png"), ("poor", "jpg"), ("scan", "jpg"))):
        folder = pages / f"print-{damage}"
        folder.mkdir(parents=True)
        (folder / f"pt-0{index}.{suffix}").write_bytes(f"picture {damage}".encode())
        start = "abc"[index]
        truth = page_text(
            first=f"{start}lpha {start}ravo {start}elta {start}amma",
            second=f"Fim. {start}1 um {start} dois {start} três {start} quatro",
        )
        (folder / "truth.json").write_text(json.dumps({f"pt-0{index}.{suffix}": truth}), encoding="utf-8")
    return desk, pages


class Corpus(unittest.TestCase):
    def setUp(self) -> None:
        self.folder = tempfile.TemporaryDirectory()
        self.addCleanup(self.folder.cleanup)
        self.root = Path(self.folder.name).resolve()
        self.desk, self.pages = make_inputs(self.root)

    def make(self, name: str) -> Path:
        counts = ocr_search.make_corpus(self.desk, self.pages, self.root / name, "human:tester")
        self.assertEqual((counts["questions"], counts["pages"], counts["documents"]), (6, 3, 4))
        return self.root / name / "bench"

    def test_the_same_input_gives_the_same_shuffle_and_files(self) -> None:
        one, two = self.make("one"), self.make("two")
        files = sorted(path.relative_to(one) for path in one.rglob("*") if path.is_file())
        self.assertEqual(files, sorted(path.relative_to(two) for path in two.rglob("*") if path.is_file()))
        for path in files:
            self.assertEqual((one / path).read_bytes(), (two / path).read_bytes(), path)
        numbers = [page.number for page in ocr_search.load_pages(self.pages)]
        self.assertEqual(numbers, [1, 2, 3])
        names = [page.source.name for page in ocr_search.load_pages(self.pages)]
        self.assertEqual(names, [page.source.name for page in ocr_search.load_pages(self.pages)])

    def test_the_corpus_and_the_judgments_fit_each_other(self) -> None:
        bench = self.make("out")
        corpus = bench / "corpora" / "sdc" / "sdc-desk"
        manifest = json.loads((corpus / "manifest.json").read_text(encoding="utf-8"))
        self.assertEqual(manifest["corpus_hash"], ocr_search.corpus_hash(manifest))
        paths = [entry["path"] for entry in manifest["files"]]
        self.assertEqual(paths, sorted(paths))
        self.assertIn("files/documents/Scans/p-001", " ".join(paths))
        for entry in manifest["files"]:
            self.assertEqual(ocr_search.sha256((corpus / entry["path"]).read_bytes()), entry["sha256"])
        for name, digest in manifest["sidecars"].items():
            self.assertEqual(ocr_search.sha256((corpus / name).read_bytes()), digest)
        for row in ocr_search.read_rows(corpus / "corpus.jsonl")[1:]:
            path = corpus / row["metadata"]["relative_path"]
            number = int(path.stem.split("-")[1])
            self.assertEqual(path.stat().st_mtime, ocr_search.modified_at(number).timestamp())
        judgments = bench / "qrels" / "sdc" / "ocr-print-v1"
        published = json.loads((judgments / "judgment-set.json").read_text(encoding="utf-8"))
        self.assertEqual(published["compatible_corpus_hashes"], [manifest["corpus_hash"]])
        for name, digest in published["file_sha256"].items():
            self.assertEqual(ocr_search.sha256((judgments / name).read_bytes()), digest)
        ids = [row["_id"] for row in ocr_search.read_rows(judgments / "queries.dev.jsonl")]
        self.assertEqual(len(set(ids)), 6)
        self.assertTrue(all(ocr_search.QUESTION_ID.fullmatch(identifier) for identifier in ids))

    def test_refuses_a_checkout_and_a_second_write(self) -> None:
        self.make("out")
        with self.assertRaises(ValueError):
            ocr_search.make_corpus(self.desk, self.pages, self.root / "out", "human:tester")
        (self.root / "checkout" / ".git").mkdir(parents=True)
        with self.assertRaises(ValueError):
            ocr_search.make_corpus(self.desk, self.pages, self.root / "checkout" / "out", "human:tester")


class Scores(unittest.TestCase):
    def test_the_bootstrap_on_known_numbers(self) -> None:
        self.assertEqual(ocr_search.bootstrap([[3.0]] * 20), (3.0, 3.0))
        # The mean of 100 halves of 0 and 1 has the standard error 0.05.
        low, high = ocr_search.bootstrap([[0.0], [1.0]] * 50)
        self.assertAlmostEqual(low, 0.40, delta=0.011)
        self.assertAlmostEqual(high, 0.60, delta=0.011)
        self.assertEqual(ocr_search.bootstrap([[0.0], [1.0]] * 50), (low, high))

    def test_two_questions_of_a_page_are_drawn_together(self) -> None:
        self.assertEqual(
            ocr_search.page_of("q-ocr-words-clean-pt-01"), ocr_search.page_of("q-ocr-piece-clean-pt-01")
        )
        self.assertNotEqual(
            ocr_search.page_of("q-ocr-words-clean-pt-01"), ocr_search.page_of("q-ocr-words-clean-pt-02")
        )
        self.assertEqual(ocr_search.page_of("q-desk-words-1"), "q-desk-words-1")
        # A pair that always agrees says no more than one question.
        self.assertEqual(
            ocr_search.bootstrap([[0.0, 0.0], [1.0, 1.0]] * 50), ocr_search.bootstrap([[0.0], [1.0]] * 50)
        )

    def test_groups_and_differences_of_a_pair(self) -> None:
        def report(values: list[float]) -> str:
            ids = ["q-ocr-words-clean-pt-01", "q-ocr-piece-poor-de-01", "q-desk-1"]
            rows = [
                {"query_id": query, "kind": kind, "language_slice": "en", "metrics": {"ndcg_10": value}}
                for query, kind, value in zip(ids, (None, None, "scan"), values)
            ]
            dataset = {"fingerprint": "f", "judgment_set_id": "set-v1"}
            return json.dumps({"dataset": dataset, "quality": {"per_query": rows}})

        with tempfile.TemporaryDirectory() as folder:
            old, new, out = Path(folder, "old.json"), Path(folder, "new.json"), Path(folder, "out")
            old.write_text(report([1.0, 0.5, 0.0]), encoding="utf-8")
            new.write_text(report([0.5, 0.5, 1.0]), encoding="utf-8")
            self.assertEqual(ocr_search.main(["scores", "--pair", f"{old},{new}", "--output", str(out)]), 0)
            rows = json.loads((out / "scores.json").read_text(encoding="utf-8"))["rows"]
            found = {(row["group"], row["value"]): (row["questions"], row["difference"]) for row in rows}
            self.assertEqual(found["all", "all"][0], 3)
            self.assertAlmostEqual(found["all", "all"][1], 50 / 3)
            self.assertEqual(found["kind", "words"], (1, -50.0))
            self.assertEqual(found["kind", "scan"], (1, 100.0))
            self.assertEqual(found["damage", "poor"], (1, 0.0))
            self.assertEqual(found["language", "de"], (1, 0.0))
            self.assertIn("kind: piece", (out / "scores.md").read_text(encoding="utf-8"))
            other = report([1.0, 0.5, 0.0]).replace('"f"', '"g"')
            new.write_text(other, encoding="utf-8")
            self.assertEqual(ocr_search.main(["scores", "--pair", f"{old},{new}", "--output", str(out)]), 1)


if __name__ == "__main__":
    unittest.main()
