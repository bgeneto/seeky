"""``judgments draft``: a draft of ``sdc-desk-v1`` from the questions of
``seeky-bench desk-questions`` (SPEC-0004-R30 to R32).

The corpus and the questions file are written by hand and are synthetic; no
user data and no network are involved.
"""

from __future__ import annotations

import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from collections import Counter
from pathlib import Path
from typing import Any

from support import TOOL_ROOT, tree_digests
from test_desk_judgments import (
    NEGATIVES,
    POOLED_KINDS,
    SPLITS,
    _family_splits,
    _json,
    _jsonl,
    _negative_split,
    _rows,
)

from sdc_generator.desk_draft import draft
from sdc_generator.errors import SdcError
from sdc_generator.judgments import (
    KINDS,
    freeze_split,
    trim,
    validate_judgment_set,
)

SET_ID = "sdc-desk-v1"
RULE_KINDS = [kind for kind in KINDS if kind not in POOLED_KINDS]
LLM = {"drafted_by": "llm:writer@1", "prompt": "a" * 64}


def _sha(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


class _Desk:
    """A corpus of 12 families; the first one has two exact copies."""

    def __init__(self, root: Path) -> None:
        self.root = root
        self.documents: dict[str, dict[str, Any]] = {}
        self.passages: dict[str, list[dict[str, Any]]] = {}
        for number in range(1, 13):
            document_id = f"doc-{number:02d}"
            blocks = [
                ("heading", f"Title {number}"),
                ("paragraph", f"First block of file {number}."),
                ("paragraph", f"Second block of file {number}."),
            ]
            if number == 12:
                blocks = []
            self._add(document_id, blocks, "en-US" if number % 2 else "pt-BR")
            if number == 1:
                self._add("doc-01-copy", blocks, "en-US")
        self.documents["doc-12"]["metadata"]["languages"] = ["und"]
        self.splits = _family_splits(self.documents)
        self.hash = _sha("the corpus")
        root.mkdir(parents=True)
        _jsonl(root / "corpus.jsonl", list(self.documents.values()))
        _jsonl(root / "passages.jsonl", [p for rows in self.passages.values() for p in rows])
        sidecars = {
            name: hashlib.sha256((root / name).read_bytes()).hexdigest()
            for name in ("corpus.jsonl", "passages.jsonl")
        }
        (root / "manifest.json").write_text(
            json.dumps({"corpus_hash": self.hash, "sidecars": sidecars}), encoding="utf-8"
        )

    def _add(self, document_id: str, blocks: list[tuple[str, str]], language: str) -> None:
        text = "\n\n".join(block for _, block in blocks)
        # The copy of a file has its bytes; a file without text has its own.
        content = _sha(text or document_id)
        self.documents[document_id] = {
            "_id": document_id,
            "text": text,
            "metadata": {
                "text_sha256": _sha(text),
                "content_sha256": content,
                "languages": [language],
            },
        }
        start = 0
        self.passages[document_id] = []
        for number, (kind, block) in enumerate(blocks):
            self.passages[document_id].append(
                {
                    "_id": f"{document_id}:p:{number}",
                    "document_id": document_id,
                    "kind": kind,
                    "text": block,
                    "text_sha256": _sha(block),
                    "start_utf8": start,
                }
            )
            start += len(block) + 2

    def in_split(self, split: str) -> list[str]:
        """The documents of a split that have text and no copy."""

        return [
            document_id
            for document_id in sorted(self.documents)
            if self.splits[document_id] == split
            and self.passages[document_id]
            and not document_id.startswith("doc-01")
        ]


def _question(
    kind: str,
    text: str,
    targets: list[str],
    evidence: str | None = None,
    language: str = "en",
) -> dict[str, Any]:
    return {
        "kind": kind,
        "text": text,
        "language": language,
        "answer": KINDS[kind][1],
        "target_document_ids": sorted(targets),
        "evidence": None
        if evidence is None
        else {"document_id": evidence.split(":p:")[0], "passage_id": evidence},
    }


def _without_answer(reason: str, number: int) -> dict[str, Any]:
    return {"reason": reason, "text": f"absent {reason} {number}", "language": "pt"}


class DeskDraftTest(unittest.TestCase):
    desk: _Desk

    @classmethod
    def setUpClass(cls) -> None:
        cls._tmp = Path(tempfile.mkdtemp(prefix="sdc-desk-draft-"))
        cls.desk = _Desk(cls._tmp / "corpus")

    @classmethod
    def tearDownClass(cls) -> None:
        shutil.rmtree(cls._tmp, ignore_errors=True)

    def setUp(self) -> None:
        self.tmp = Path(tempfile.mkdtemp(dir=self._tmp))
        self.output = self.tmp / "bench" / "qrels" / "sdc" / "drafts" / SET_ID

    def questions_file(
        self,
        questions: list[dict[str, Any]],
        without_answer: list[dict[str, Any]] | None = None,
        **changes: Any,
    ) -> Path:
        name = changes.pop("name", "questions.json")
        path = self.tmp / name
        value = {
            "schema_version": 1,
            "kind": "desk_questions",
            "corpus_id": "sdc-desk",
            "corpus_hash": self.desk.hash,
            "seed": "s",
            "per_kind": 100,
            "questions": questions,
            "without_answer": without_answer or [],
        }
        path.write_text(json.dumps(value | changes), encoding="utf-8")
        return path

    def model_file(
        self, questions: list[dict[str, Any]], name: str = "written.json", **changes: Any
    ) -> Path:
        """A file of questions that a model wrote."""

        options = {"drafted_by": LLM["drafted_by"], "llm_prompt_sha256": LLM["prompt"]} | changes
        return self.questions_file(questions, name=name, **options)

    def draft(self, *paths: Path, **options: Any) -> dict[str, Any]:
        options.setdefault("missing_drafted_by", LLM["drafted_by"])
        options.setdefault("missing_prompt_sha256", LLM["prompt"])
        return draft(list(paths), self.desk.root, SET_ID, self.output, **options)

    def rows(self, name: str, query_id: str | None = None) -> list[dict[str, Any]]:
        rows = _rows(self.output / name)
        if query_id is None:
            return rows
        return [row for row in rows if row["query_id"] == query_id]

    def assert_refused(
        self, paths: Path | list[Path], code: str, word: str, **options: Any
    ) -> SdcError:
        paths = paths if isinstance(paths, list) else [paths]
        with self.assertRaises(SdcError) as caught:
            self.draft(*paths, **options)
        self.assertEqual(caught.exception.code, code, str(caught.exception))
        self.assertIn(word, str(caught.exception))
        self.assertFalse(self.output.exists())
        self.assertEqual(list(self.output.parent.glob(".*")), [])
        return caught.exception

    def test_the_draft_validates_and_names_its_sources(self) -> None:
        target = self.desk.in_split("dev")[0]
        path = self.questions_file(
            [
                _question("content", "first block", [target], f"{target}:p:1"),
                _question("no_text", "empty file", ["doc-12"], language="pt"),
                _question("other_languages", "erste seite", [target], f"{target}:p:1", "de"),
            ],
            [_without_answer("value_changed", 1), _without_answer("subject_missing", 1)],
        )
        self.draft(path)
        validate_judgment_set(self.output, self.desk.root, allow_draft=True)

        header = _json(self.output / "judgment-set.json")
        self.assertEqual(header["state"], "draft")
        self.assertEqual(header["split_by"], "family")
        self.assertEqual(header["split_seed"], f"{SET_ID}-split-v1")
        self.assertEqual(header["compatible_corpus_hashes"], [self.desk.hash])
        self.assertEqual(header["negative_query_counts"], {"dev": 0, "test": 0})
        self.assertEqual(self.rows("pools.draft.jsonl"), [])

        content, empty, german = self.rows("queries.draft.jsonl")
        tool = {
            "drafted_by": "tool:desk-questions@1",
            "tool_config_sha256": hashlib.sha256(path.read_bytes()).hexdigest(),
            "verified_by": [],
            "state": "draft",
            "adjudicated_by": None,
        }
        language = self.desk.documents[target]["metadata"]["languages"]
        self.assertEqual(
            content,
            {
                "_id": "q-desk-content-0001",
                "text": "first block",
                "language": "en",
                "target_languages": language,
                "language_slice": "en",
                "category": "needle_in_haystack",
                "configuration": "default",
                "split": "dev",
                "filters": None,
                "kind": "content",
                "answer": "family",
                "provenance": tool,
            },
        )
        self.assertEqual(empty["_id"], "q-desk-no-text-0001")
        # A file without a language says nothing: the question does.
        self.assertEqual(empty["target_languages"], ["pt"])
        self.assertEqual(empty["language_slice"], "pt")
        self.assertEqual(german["language_slice"], "other")

        changed, missing = sorted(self.rows(NEGATIVES), key=lambda r: r["reason"] != "value_changed")
        self.assertEqual(changed["_id"], "n-desk-value-changed-0001")
        self.assertEqual(changed["split"], _negative_split(changed["_id"]))
        self.assertEqual(changed["provenance"], tool)
        self.assertEqual(missing["_id"], "n-desk-subject-missing-0001")
        self.assertEqual(missing["kind"], "no_answer")
        self.assertEqual(missing["provenance"]["drafted_by"], LLM["drafted_by"])
        self.assertEqual(missing["provenance"]["llm_prompt_sha256"], LLM["prompt"])

    def test_a_copy_cites_its_own_passage_at_the_same_place(self) -> None:
        both = ["doc-01", "doc-01-copy"]
        path = self.questions_file(
            [
                _question("content", "second block", both, "doc-01:p:2"),
                _question("name", "file one", both),
                _question("no_text", "empty file", ["doc-12"]),
            ]
        )
        self.draft(path)

        for query_id, place, grade in (
            ("q-desk-content-0001", 2, 3),
            # No evidence: the first passage that is no heading, only as the text of the file.
            ("q-desk-name-0001", 1, 1),
        ):
            documents = self.rows("qrels.draft.documents.jsonl", query_id)
            passages = self.rows("qrels.draft.passages.jsonl", query_id)
            self.assertEqual([row["document_id"] for row in documents], both)
            for row, passage, document_id in zip(documents, passages, both):
                wanted = self.desk.passages[document_id][place]
                self.assertEqual(row["grade"], 3)
                self.assertEqual(row["evidence_passage_ids"], [wanted["_id"]])
                self.assertEqual(passage["passage_id"], wanted["_id"])
                self.assertEqual(passage["passage_text_sha256"], wanted["text_sha256"])
                self.assertEqual(passage["grade"], grade)
        (empty,) = self.rows("qrels.draft.documents.jsonl", "q-desk-no-text-0001")
        self.assertEqual(empty["evidence_passage_ids"], [])
        self.assertEqual(self.rows("qrels.draft.passages.jsonl", "q-desk-no-text-0001"), [])

    def test_a_question_over_both_splits_is_left_out_and_keeps_its_number(self) -> None:
        dev, test = self.desk.in_split("dev")[0], self.desk.in_split("test")[0]
        path = self.questions_file(
            [
                _question("name", "one", [dev]),
                _question("name", "two", [dev, test]),
                _question("title", "three", [test], f"{test}:p:0"),
                _question("name", "four", [test]),
            ]
        )
        summary = self.draft(path)
        self.assertEqual(
            [(row["_id"], row["split"]) for row in self.rows("queries.draft.jsonl")],
            [
                ("q-desk-name-0001", "dev"),
                ("q-desk-name-0003", "test"),
                ("q-desk-title-0001", "test"),
            ],
        )
        self.assertEqual(summary["kinds"]["name"], {"dev": 1, "test": 1, "left_out": 1})
        self.assertEqual(summary["kinds"]["title"], {"dev": 0, "test": 1, "left_out": 0})
        self.assertEqual(self.rows("qrels.draft.documents.jsonl", "q-desk-name-0002"), [])
        validate_judgment_set(self.output, self.desk.root, allow_draft=True)

    def test_of_questions_with_one_text_only_one_is_drafted(self) -> None:
        dev = self.desk.in_split("dev")
        test = self.desk.in_split("test")
        first, second = dev[0], dev[1]
        path = self.questions_file(
            [
                # Later in KINDS than "name", and earlier in the file.
                _question("title", "Same  W\u00f3rds", [second], f"{second}:p:1"),
                _question("name", "same words", [first]),
                _question("content", "twice", [first], f"{first}:p:1"),
                _question("content", "TWICE", [second], f"{second}:p:1"),
                # Over both splits: it is left out, so it takes no text away.
                _question("copies", "once", [first, test[0]]),
                _question("folder", "once", [second]),
            ],
            [
                _without_answer("value_changed", 1) | {"text": "tw\u00edce"},
                _without_answer("value_changed", 2) | {"text": "nothing here"},
                _without_answer("value_changed", 3) | {"text": "Nothing here"},
            ],
        )
        summary = self.draft(path)

        self.assertEqual(
            [row["_id"] for row in self.rows("queries.draft.jsonl")],
            ["q-desk-content-0001", "q-desk-folder-0001", "q-desk-name-0001"],
        )
        self.assertEqual(
            [row["_id"] for row in self.rows(NEGATIVES)], ["n-desk-value-changed-0002"]
        )
        judged = {row["query_id"] for row in self.rows("qrels.draft.documents.jsonl")}
        self.assertEqual(len(judged), 3)
        self.assertEqual(
            summary["left_out_same_text"], {"title": 1, "content": 1, "no_answer": 2}
        )
        self.assertEqual(summary["kinds"]["copies"]["left_out"], 1)

    def full_questions(self) -> list[Path]:
        """55 questions of each kind in each split, from the file of the tool
        and from that of a model, and 80 without an answer for each reason."""

        def made(kinds: list[str]) -> list[dict[str, Any]]:
            questions = []
            for kind in kinds:
                for split in SPLITS:
                    targets = self.desk.in_split(split)
                    for number in range(55):
                        target = targets[number % len(targets)]
                        text = f"{kind} {split} {number}"
                        # Half in each main language, for the floor of a language (R31).
                        language = "en" if number % 2 else "pt"
                        questions.append(_question(kind, text, [target], f"{target}:p:1", language))
            return questions

        without_answer = [
            _without_answer(reason, number)
            for reason in ("value_changed", "subject_missing")
            for number in range(80)
        ]
        return [
            self.questions_file(made(RULE_KINDS), without_answer),
            self.model_file(made(list(POOLED_KINDS))),
        ]

    def review(self) -> None:
        """What a review does: another model verifies every record."""

        for name in (
            "queries.draft.jsonl",
            "qrels.draft.documents.jsonl",
            "qrels.draft.passages.jsonl",
            NEGATIVES,
        ):
            rows = self.rows(name)
            for row in rows:
                row["provenance"] |= {"verified_by": ["llm:reviewer@1"], "state": "verified"}
            _jsonl(self.output / name, rows)

    def test_a_reviewed_draft_can_be_trimmed_and_frozen(self) -> None:
        self.draft(*self.full_questions())
        self.review()
        validate_judgment_set(self.output, self.desk.root, allow_draft=True)
        summary = trim(self.output, per_kind=50)
        self.assertEqual(summary["kept"], 50 * 2 * len(KINDS))
        freeze_split(self.output, self.desk.root)
        queries = self.rows("queries.draft.jsonl")
        self.assertEqual(
            set(Counter((row["kind"], row["split"]) for row in queries).values()), {50}
        )
        # The lowest numbers stay, which is the order of the maker.
        self.assertIn("q-desk-name-0001", {row["_id"] for row in queries})
        self.assertNotIn("q-desk-name-0055", {row["_id"] for row in queries})

    def test_questions_of_another_corpus_are_refused(self) -> None:
        path = self.questions_file([], corpus_hash="0" * 64)
        self.assert_refused(path, "QREL_TARGET_STALE", "corpus")

    def test_a_wrong_question_is_refused(self) -> None:
        dev = self.desk.in_split("dev")[0]
        good = _question("content", "first block", [dev], f"{dev}:p:1")
        other = self.desk.in_split("dev")[1]
        for wrong, word in (
            (good | {"answer": "file"}, "answer"),
            (good | {"kind": "conceptual"}, "kind"),
            (good | {"target_document_ids": ["doc-99"]}, "target_document_ids"),
            (good | {"target_document_ids": []}, "target_document_ids"),
            (good | {"text": 5}, "text"),
            # One copy without the other.
            (_question("name", "file one", ["doc-01"]), "target_document_ids"),
            (good | {"evidence": {"document_id": other, "passage_id": f"{other}:p:1"}}, "evidence"),
            (good | {"evidence": {"document_id": dev, "passage_id": f"{dev}:p:9"}}, "evidence"),
            ({"kind": "content"}, "field"),
        ):
            with self.subTest(word=word, wrong=wrong):
                error = self.assert_refused(self.questions_file([wrong]), "SCHEMA_INVALID", word)
                self.assertEqual(error.file, "questions.json")
        path = self.questions_file([], [_without_answer("value_changed", 1) | {"text": 5}])
        self.assert_refused(path, "SCHEMA_INVALID", "text")

    def test_the_questions_of_a_model_keep_its_provenance(self) -> None:
        dev = self.desk.in_split("dev")[0]
        tool = self.questions_file(
            [_question("content", "first block", [dev], f"{dev}:p:1")],
            [_without_answer("value_changed", 1)],
        )
        written = self.model_file(
            [
                _question("conceptual", "an idea", [dev], f"{dev}:p:2", "pt"),
                _question("two_languages", "o primeiro bloco", [dev], f"{dev}:p:1", "pt"),
                _question("code", "what adds numbers", [dev], f"{dev}:p:1"),
                _question("conceptual", "another idea", [dev], f"{dev}:p:2"),
            ]
        )
        summary = self.draft(tool, written)
        validate_judgment_set(self.output, self.desk.root, allow_draft=True)
        self.assertEqual(summary["kinds"]["conceptual"], {"dev": 2, "test": 0, "left_out": 0})

        rows = {row["_id"]: row for row in self.rows("queries.draft.jsonl")}
        self.assertEqual(
            sorted(rows),
            [
                "q-desk-code-0001",
                "q-desk-conceptual-0001",
                "q-desk-conceptual-0002",
                "q-desk-content-0001",
                "q-desk-two-languages-0001",
            ],
        )
        fields = ("category", "configuration", "language_slice")
        self.assertEqual(
            {query_id: tuple(row[name] for name in fields) for query_id, row in rows.items()},
            {
                "q-desk-code-0001": ("code_search", "code_enabled", "en"),
                "q-desk-conceptual-0001": ("conceptual", "default", "pt"),
                "q-desk-conceptual-0002": ("conceptual", "default", "en"),
                "q-desk-content-0001": ("needle_in_haystack", "default", "en"),
                "q-desk-two-languages-0001": ("cross_language", "default", "cross_lingual"),
            },
        )
        self.assertEqual(
            rows["q-desk-two-languages-0001"]["target_languages"],
            self.desk.documents[dev]["metadata"]["languages"],
        )
        common = {"verified_by": [], "state": "draft", "adjudicated_by": None}
        by_model = common | {"drafted_by": LLM["drafted_by"], "llm_prompt_sha256": LLM["prompt"]}
        by_tool = common | {
            "drafted_by": "tool:desk-questions@1",
            "tool_config_sha256": hashlib.sha256(tool.read_bytes()).hexdigest(),
        }
        for name in (
            "queries.draft.jsonl",
            "qrels.draft.documents.jsonl",
            "qrels.draft.passages.jsonl",
        ):
            for row in self.rows(name):
                query_id = row.get("query_id", row["_id"] if "_id" in row else None)
                wanted = by_tool if query_id == "q-desk-content-0001" else by_model
                self.assertEqual(row["provenance"], wanted, (name, query_id))
        (negative,) = self.rows(NEGATIVES)
        self.assertEqual(negative["provenance"], by_tool)

    def test_a_kind_in_two_files_is_refused(self) -> None:
        dev = self.desk.in_split("dev")[0]
        question = _question("conceptual", "an idea", [dev], f"{dev}:p:1")
        first = self.model_file([question], name="first.json")
        second = self.model_file([question | {"text": "another"}], name="second.json")
        error = self.assert_refused([first, second], "SCHEMA_INVALID", "two files")
        self.assertEqual(error.file, "second.json")

    def test_each_file_has_only_the_kinds_of_its_author(self) -> None:
        dev = self.desk.in_split("dev")[0]
        for kind in POOLED_KINDS:
            with self.subTest(kind=kind, file="tool"):
                path = self.questions_file([_question(kind, "a", [dev], f"{dev}:p:1")])
                self.assert_refused(path, "SCHEMA_INVALID", "kind")
        with self.subTest(file="model"):
            path = self.model_file([_question("content", "a", [dev], f"{dev}:p:1")])
            self.assert_refused(path, "SCHEMA_INVALID", "kind")
        with self.subTest(file="model", part="without_answer"):
            path = self.model_file([], without_answer=[_without_answer("value_changed", 1)])
            self.assert_refused(path, "SCHEMA_INVALID", "without_answer")

    def test_a_file_of_a_model_names_the_model_and_its_prompt(self) -> None:
        for changes, code in (
            ({"drafted_by": "human:someone"}, "PROVENANCE_INCOMPLETE"),
            ({"llm_prompt_sha256": "abc"}, "PROVENANCE_INCOMPLETE"),
        ):
            with self.subTest(changes=changes):
                self.assert_refused(self.model_file([], **changes), code, "llm")
        with self.subTest(changes="one field only"):
            path = self.questions_file([], drafted_by=LLM["drafted_by"])
            self.assert_refused(path, "SCHEMA_INVALID", "field")

    def test_files_of_different_corpora_are_refused(self) -> None:
        first = self.questions_file([])
        second = self.model_file([], corpus_hash="0" * 64)
        self.assert_refused([first, second], "QREL_TARGET_STALE", "corpus")

    def test_a_missing_subject_needs_the_model_that_wrote_it(self) -> None:
        path = self.questions_file([], [_without_answer("subject_missing", 1)])
        for options in (
            {"missing_drafted_by": None},
            {"missing_prompt_sha256": None},
            {"missing_drafted_by": "human:someone"},
        ):
            with self.subTest(options=options):
                self.assert_refused(path, "PROVENANCE_INCOMPLETE", "missing", **options)

    def test_an_output_that_exists_is_refused_and_not_touched(self) -> None:
        path = self.questions_file([])
        self.output.mkdir(parents=True)
        (self.output / "mine.txt").write_text("keep", encoding="utf-8")
        with self.assertRaises(SdcError) as caught:
            self.draft(path)
        self.assertEqual(caught.exception.code, "OUTPUT_EXISTS")
        self.assertEqual([entry.name for entry in self.output.iterdir()], ["mine.txt"])

    def test_an_output_outside_the_drafts_folder_is_refused(self) -> None:
        self.output = self.tmp / "elsewhere" / SET_ID
        self.assert_refused(self.questions_file([]), "SCHEMA_INVALID", "drafts")
        self.assertFalse(self.output.parent.exists())

    def test_a_draft_that_does_not_validate_leaves_nothing(self) -> None:
        dev = self.desk.in_split("dev")[0]
        path = self.questions_file([_question("name", "one", [dev], language="not a tag")])
        self.assert_refused(path, "SCHEMA_INVALID", "language")

    def test_the_same_input_gives_the_same_bytes(self) -> None:
        paths = self.full_questions()
        self.draft(*paths)
        first = tree_digests(self.output)
        shutil.rmtree(self.output)
        self.draft(*paths)
        self.assertEqual(tree_digests(self.output), first)

    def test_the_command_drafts_and_prints_numbers_only(self) -> None:
        dev = self.desk.in_split("dev")[0]
        path = self.questions_file(
            [_question("name", "secret words", [dev])], [_without_answer("subject_missing", 1)]
        )
        written = self.model_file([_question("conceptual", "secret idea", [dev])])
        run = subprocess.run(
            [sys.executable, "-m", "sdc_generator", "judgments", "draft"]
            + ["--questions", str(path), "--questions", str(written)]
            + ["--corpus", str(self.desk.root)]
            + ["--set-id", SET_ID, "--output", str(self.output)]
            + ["--missing-drafted-by", LLM["drafted_by"]]
            + ["--missing-prompt-sha256", LLM["prompt"]],
            capture_output=True,
            text=True,
            env=os.environ | {"PYTHONPATH": str(TOOL_ROOT)},
            check=False,
        )
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertEqual(json.loads(run.stdout)["queries"], {"dev": 2, "test": 0})
        self.assertNotIn("secret", run.stdout)
        validate_judgment_set(self.output, self.desk.root, allow_draft=True)


if __name__ == "__main__":
    unittest.main()
