import json
import tempfile
import unittest
from pathlib import Path

from short_lists import make


def write(path: Path, rows: list[dict]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("".join(json.dumps(row) + "\n" for row in rows), encoding="utf-8")


class ShortLists(unittest.TestCase):
    def setUp(self) -> None:
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        # The passages of each file: `few` needs its parent, `many` is too long.
        files = {"a/few/x.txt": 4, "a/y.txt": 20, "a/z.txt": 1, "many/w.txt": 300}
        write(self.root / "corpus/corpus.jsonl", [{"_id": path, "metadata": {"relative_path": path}} for path in files])
        write(
            self.root / "corpus/passages.jsonl",
            [{"document_id": path} for path, count in files.items() for _ in range(count)],
        )
        question = {"text": "words", "category": "known_item", "kind": "title", "answer": "file", "filters": None}
        write(
            self.root / "set/queries.dev.jsonl",
            [question | {"_id": name} for name in ("short", "long", "none")]
            + [question | {"_id": "filtered", "filters": {"extensions": ["txt"]}}],
        )
        judgments = [
            ("short", "a/few/x.txt", 3),
            ("short", "a/y.txt", 0),
            ("short", "many/w.txt", 2),
            ("long", "many/w.txt", 3),
            ("none", "a/y.txt", 0),
            ("filtered", "a/y.txt", 3),
        ]
        rows = [
            {"query_id": query, "document_id": document, "grade": grade, "judgment_set_id": "set"}
            for query, document, grade in judgments
        ]
        for unit in ("documents", "passages"):
            write(self.root / f"set/qrels.dev.{unit}.jsonl", rows)
        manifest = {"split_seed": "seed", "compatible_corpus_hashes": ["hash"]}
        (self.root / "set/judgment-set.json").write_text(json.dumps(manifest), encoding="utf-8")

    def test_only_questions_with_an_answer_in_a_small_folder_stay(self) -> None:
        output = self.root / "folders"
        self.assertEqual(make(self.root / "corpus", self.root / "set", output)["questions"], 1)
        rows = [json.loads(line) for line in (output / "queries.dev.jsonl").read_text(encoding="utf-8").splitlines()]
        self.assertEqual([row["_id"] for row in rows], ["short"])
        self.assertEqual(rows[0]["filters"], {"folder_prefix": "a"})
        self.assertEqual((rows[0]["category"], rows[0]["kind"]), ("mixed_semantic_metadata", None))

    def test_judgments_outside_the_folder_go(self) -> None:
        output = self.root / "folders"
        make(self.root / "corpus", self.root / "set", output)
        lines = (output / "qrels.dev.documents.jsonl").read_text(encoding="utf-8").splitlines()
        kept = [json.loads(line) for line in lines]
        self.assertEqual([row["document_id"] for row in kept], ["a/few/x.txt", "a/y.txt"])
        self.assertEqual({row["judgment_set_id"] for row in kept}, {"folders"})


if __name__ == "__main__":
    unittest.main()
