"""Judgment tools for the set ``sdc-desk-v1`` (SPEC-0004-R30 to R32).

Kinds of questions, a split by family of files, questions without an answer,
and ``judgments trim``. Fixtures are synthetic and built in a temporary
directory; no user data and no network are involved.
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
from unittest import mock

from support import (
    REPO_ROOT,
    SMOKE_DIR,
    TOOL_ROOT,
    build_mini,
    corpus_rows,
    manifest,
    sidecar_rows,
    tree_digests,
)

from sdc_generator import add_pool as add_pool_module
from sdc_generator import judgments
from sdc_generator.add_pool import POOLED_KINDS, add_pool
from sdc_generator.errors import SdcError
from sdc_generator.judgments import (
    KINDS,
    NO_ANSWER,
    freeze_split,
    publish,
    trim,
    validate_judgment_set,
)

SEED = "sdc-desk-v1-split-v1"
SPLITS = ("dev", "test")
PANEL = ["app", "app-meaning", "app-text"]
SPEC = REPO_ROOT / "docs" / "specs" / "SPEC-0004-sdc-corpus-and-judgments.md"
NEGATIVES = "negative_queries.draft.jsonl"


def _digest(purpose: str, key: str) -> bytes:
    payload = b"SDC1\0" + SEED.encode() + b"\0" + purpose.encode() + b"\0" + key.encode()
    return hashlib.sha256(payload).digest()


def _family_splits(documents: dict[str, dict[str, Any]]) -> dict[str, str]:
    """Independent reference of the split by family (SPEC-0004 section 5.4)."""

    families: dict[str, list[str]] = {}
    for document_id, row in documents.items():
        families.setdefault(row["metadata"]["content_sha256"], []).append(document_id)
    ordered = sorted(
        families.values(), key=lambda ids: _digest("desk-family-split", min(ids))
    )
    return {
        document_id: SPLITS[position % 2]
        for position, ids in enumerate(ordered)
        for document_id in ids
    }


def _negative_split(question_id: str) -> str:
    value = int.from_bytes(_digest("negative-query-split", question_id)[:8], "big")
    return "dev" if value / (1 << 64) < 0.5 else "test"


def _provenance(state: str = "verified") -> dict[str, Any]:
    return {
        "drafted_by": "human:reviewer-a",
        "verified_by": ["human:reviewer-a"] if state != "rejected" else [],
        "state": state,
        "adjudicated_by": None,
    }


def _jsonl(path: Path, rows: list[dict[str, Any]]) -> None:
    path.write_bytes(
        "".join(
            json.dumps(row, sort_keys=True, separators=(",", ":"), ensure_ascii=False) + "\n"
            for row in rows
        ).encode("utf-8")
    )


def _rows(path: Path) -> list[dict[str, Any]]:
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]


def _json(path: Path) -> dict[str, Any]:
    return json.loads(path.read_text(encoding="utf-8"))


def _write_json(path: Path, value: Any) -> None:
    path.write_bytes((json.dumps(value, sort_keys=True, indent=2) + "\n").encode("utf-8"))


class _Corpus:
    def __init__(self, root: Path) -> None:
        self.root = root
        self.documents = corpus_rows(root)
        self.hash = manifest(root)["corpus_hash"]
        self.passages: dict[str, dict[str, Any]] = {}
        for row in sidecar_rows(root, "passages.jsonl"):
            self.passages.setdefault(row["document_id"], row)
        self.split = _family_splits(self.documents)
        self.copies: dict[str, list[str]] = {}
        for document_id, row in sorted(self.documents.items()):
            self.copies.setdefault(row["metadata"]["content_sha256"], []).append(document_id)

    def family(self, document_id: str) -> list[str]:
        return self.copies[self.documents[document_id]["metadata"]["content_sha256"]]

    def targets(self, split: str) -> list[str]:
        return [
            document_id
            for document_id in sorted(self.documents)
            if self.split[document_id] == split and document_id in self.passages
        ]

    def copy_family(self) -> list[str]:
        """The members of one family that has exact copies."""

        return next(
            ids for ids in self.copies.values() if len(ids) > 1 and ids[0] in self.passages
        )


class _Draft:
    """A full draft: every kind, ``per_kind`` questions in each split."""

    def __init__(self, corpus: _Corpus, per_kind: int = 50, negatives: int = 50) -> None:
        self.corpus = corpus
        self.queries: list[dict[str, Any]] = []
        self.documents: list[dict[str, Any]] = []
        self.passages: list[dict[str, Any]] = []
        self.pools: list[dict[str, Any]] = []
        self.negatives: list[dict[str, Any]] = []
        for split in SPLITS:
            targets = corpus.targets(split)
            for kind in KINDS:
                for index in range(1, per_kind + 1):
                    query = self.add_query(kind, split, index)
                    self.judge(query, targets[(index - 1) % len(targets)])
        counts = Counter()
        number = 0
        while min(counts["dev"], counts["test"]) < negatives:
            number += 1
            row = self.add_negative(number)
            counts[row["split"]] += 1

    def add_query(self, kind: str, split: str, index: int) -> dict[str, Any]:
        category, answer = KINDS[kind]
        # Half of each kind in each main language, for the floor of a language (R31).
        language, language_slice = ("en-US", "en") if index % 2 else ("pt-BR", "pt")
        query = {
            "_id": f"q-desk-{kind}-{split}-{index:03d}",
            "text": f"synthetic {kind} {split} {index}",
            "language": language,
            "target_languages": [language_slice],
            "language_slice": language_slice,
            "category": category,
            "configuration": "code_enabled" if kind == "code" else "default",
            "split": split,
            "filters": None,
            "kind": kind,
            "answer": answer,
            "provenance": _provenance(),
        }
        self.queries.append(query)
        return query

    def add_negative(self, number: int) -> dict[str, Any]:
        question_id = f"q-desk-none-{number:04d}"
        row = {
            "_id": question_id,
            "text": f"synthetic absent subject {number}",
            "language": "pt-BR",
            "kind": "no_answer",
            "reason": "subject_missing" if number % 2 else "value_changed",
            "split": _negative_split(question_id),
            "provenance": _provenance(),
        }
        self.negatives.append(row)
        return row

    def query(self, kind: str, split: str, index: int = 1) -> dict[str, Any]:
        wanted = f"q-desk-{kind}-{split}-{index:03d}"
        return next(row for row in self.queries if row["_id"] == wanted)

    def judge(self, query: dict[str, Any], document_id: str, grade: int = 3) -> None:
        passage = self.corpus.passages[document_id]
        common = {
            "judgment_set_id": "sdc-desk-v1",
            "query_id": query["_id"],
            "document_id": document_id,
            "grade": grade,
        }
        self.documents.append(
            common
            | {
                "document_text_sha256": self.corpus.documents[document_id]["metadata"][
                    "text_sha256"
                ],
                "evidence_passage_ids": [passage["_id"]] if grade else [],
                "subtopic_labels": [],
                "provenance": _provenance(),
            }
        )
        self.passages.append(
            common
            | {
                "passage_id": passage["_id"],
                "passage_text_sha256": passage["text_sha256"],
                "evidence_spans": [],
                "provenance": _provenance(),
            }
        )

    def unjudge(self, query: dict[str, Any]) -> None:
        for rows in (self.documents, self.passages):
            rows[:] = [row for row in rows if row["query_id"] != query["_id"]]

    def pool(
        self,
        query: dict[str, Any],
        document_id: str,
        origin: str = "known_target",
        system: str | None = None,
    ) -> None:
        self.pools.append(
            {
                "query_id": query["_id"],
                "document_id": document_id,
                "passage_id": None,
                "origin": origin,
                "run_id": None if system is None else f"run-{system}",
                "system_id": system,
                "rank": None if system is None else 1,
                "corpus_hash": self.corpus.hash,
            }
        )

    def pool_the_pooled_kinds(self) -> None:
        """The pools of R31: the known target and the lists of three systems."""

        judged = {row["query_id"]: row["document_id"] for row in self.documents}
        for query in self.queries:
            if query["kind"] not in POOLED_KINDS or query["_id"] not in judged:
                continue
            self.pool(query, judged[query["_id"]])
            for system in PANEL:
                self.pool(query, judged[query["_id"]], "run", system)

    def write(self, base: Path, *, state: str = "draft") -> Path:
        root = base / "bench" / "qrels" / "sdc" / "drafts" / "sdc-desk-v1"
        root.mkdir(parents=True, exist_ok=True)
        if state == "draft":
            _write_json(
                root / "judgment-set.json",
                {
                    "schema_version": 1,
                    "judgment_set_id": "sdc-desk-v1",
                    "state": "draft",
                    "split_seed": SEED,
                    "split_by": "family",
                    "compatible_corpus_hashes": [self.corpus.hash],
                    "query_counts": {"dev": 0, "test": 0},
                    "negative_query_counts": {"dev": 0, "test": 0},
                    "query_file_sha256": {},
                    "file_sha256": {},
                    "test_pool_system_ids": PANEL,
                    "supersedes": None,
                    "test_exposure": "unexposed",
                },
            )
        _jsonl(root / "queries.draft.jsonl", sorted(self.queries, key=lambda r: r["_id"]))
        _jsonl(root / NEGATIVES, sorted(self.negatives, key=lambda r: r["_id"]))
        _jsonl(
            root / "qrels.draft.documents.jsonl",
            sorted(self.documents, key=lambda r: (r["query_id"], r["document_id"])),
        )
        _jsonl(
            root / "qrels.draft.passages.jsonl",
            sorted(
                self.passages,
                key=lambda r: (r["query_id"], r["document_id"], r["passage_id"]),
            ),
        )
        _jsonl(
            root / "pools.draft.jsonl",
            sorted(
                self.pools,
                key=lambda r: (
                    r["query_id"],
                    r["document_id"],
                    r["origin"],
                    r["run_id"] or "",
                ),
            ),
        )
        return root


class DeskTestCase(unittest.TestCase):
    corpus: _Corpus

    @classmethod
    def setUpClass(cls) -> None:
        cls._tmp = Path(tempfile.mkdtemp(prefix="sdc-desk-judgments-"))
        build_mini(cls._tmp / "corpus")
        cls.corpus = _Corpus(cls._tmp / "corpus")

    @classmethod
    def tearDownClass(cls) -> None:
        shutil.rmtree(cls._tmp, ignore_errors=True)

    def setUp(self) -> None:
        self.tmp = Path(tempfile.mkdtemp(dir=self._tmp))

    def assert_refused(self, action: Any, *words: str) -> SdcError:
        with self.assertRaises(SdcError) as caught:
            action()
        for word in words:
            self.assertIn(word, caught.exception.message)
        return caught.exception

    def freeze(self, draft: _Draft, name: str) -> Path:
        root = draft.write(self.tmp / name)
        freeze_split(root, self.corpus.root)
        return root

    def assert_freeze_refused(self, draft: _Draft, name: str, *words: str) -> SdcError:
        root = draft.write(self.tmp / name)
        return self.assert_refused(lambda: freeze_split(root, self.corpus.root), *words)

    def validate_draft(self, draft: _Draft, name: str) -> dict[str, Any]:
        root = draft.write(self.tmp / name)
        return validate_judgment_set(root, self.corpus.root, allow_draft=True)

    def publish_pooled(
        self,
        draft: _Draft,
        name: str,
        found: tuple[tuple[dict[str, Any], str, int], ...] = (),
    ) -> Path:
        """Freeze without pools, add the pools and what they found, publish."""

        pools, draft.pools = draft.pools, []
        root = self.freeze(draft, name)
        draft.pools = pools
        for query, document_id, grade in found:
            draft.judge(query, document_id, grade)
        draft.write(self.tmp / name, state="split_frozen")
        output = self.tmp / name / "published"
        publish(root, output, self.corpus.root)
        return output


class KindTests(DeskTestCase):
    def test_the_kinds_are_the_table_of_the_spec(self) -> None:
        # SPEC-0004-R30: the table of section 4.5 and the constant are one list.
        table = SPEC.read_text(encoding="utf-8").split("**Kinds (v0.10, R30).**")[1]
        lines = [line for line in table.split("\n\n")[1].splitlines() if line.startswith("| `")]
        rows = {}
        for line in lines:
            kind, _, category, answer = (cell.strip() for cell in line.strip("|").split("|"))
            rows[kind.strip("`")] = (category.strip("`"), answer.strip("`"))
        self.assertEqual(rows.pop(NO_ANSWER)[1], "none")
        self.assertEqual(rows, KINDS)
        self.assertEqual(len(KINDS), 19)

    def validate_split_by_question(self, draft: _Draft, name: str) -> dict[str, Any]:
        """A set where a question may lack a kind or an answer."""

        root = draft.write(self.tmp / name)
        data = _json(root / "judgment-set.json")
        del data["split_by"]
        _write_json(root / "judgment-set.json", data)
        return validate_judgment_set(root, self.corpus.root, allow_draft=True)

    def test_a_kind_goes_with_its_category_and_its_answer(self) -> None:
        # SPEC-0004-R30.
        draft = _Draft(self.corpus, per_kind=1, negatives=1)
        del draft.query("folder", "dev")["answer"]  # absent means "file"
        self.assertEqual(self.validate_split_by_question(draft, "good")["queries"], 38)
        for name, kind, change, words in (
            ("category", "name", {"category": "known_item"}, "filename_partial"),
            ("answer", "name", {"answer": "file"}, "family"),
            ("absent", "name", {"answer": None}, "family"),
            ("unit", "name", {"answer": "folder"}, "unknown answer"),
            ("unknown", "name", {"kind": "guess"}, "kind"),
            ("typed", "name", {"kind": ["name"]}, "kind"),
            ("none", "name", {"kind": "no_answer"}, NEGATIVES),
        ):
            draft = _Draft(self.corpus, per_kind=1, negatives=1)
            draft.query(kind, "dev").update(change)
            with self.subTest(name):
                self.assert_refused(lambda: self.validate_split_by_question(draft, name), words)

    def test_only_a_typed_filter_question_has_no_filter_object(self) -> None:
        # SPEC-0004-R15, R30.
        draft = _Draft(self.corpus, per_kind=1, negatives=1)
        typed = draft.query("typed_filter", "dev")
        self.validate_draft(draft, "good")

        typed["filters"] = {"extensions": ["pdf"]}
        self.assert_refused(lambda: self.validate_draft(draft, "object"), "typed_filter")

        typed["filters"] = None
        del typed["kind"]
        self.assert_refused(
            lambda: self.validate_split_by_question(draft, "no-kind"), "filters"
        )

    def test_a_set_split_by_family_gives_every_question_a_kind_and_an_answer(self) -> None:
        # SPEC-0004-R31.
        for name in ("kind", "answer"):
            draft = _Draft(self.corpus, per_kind=1, negatives=1)
            del draft.query("name", "dev")[name]
            with self.subTest(name):
                self.assert_refused(lambda: self.validate_draft(draft, name), "kind and an answer")

    def test_a_set_is_split_by_question_or_by_family(self) -> None:
        # SPEC-0004-R31.
        root = _Draft(self.corpus, per_kind=1, negatives=1).write(self.tmp)
        data = _json(root / "judgment-set.json")
        for value in ("question", None):
            data["split_by"] = value
            _write_json(root / "judgment-set.json", data)
            with self.subTest(value=value):
                error = self.assert_refused(
                    lambda: validate_judgment_set(root, self.corpus.root, allow_draft=True)
                )
                self.assertEqual(error.field, "split_by")


def _set_slice(draft: _Draft, split: str, language_slice: str, count: int) -> None:
    """Leave ``count`` questions of a language in a split; the others get "other"."""

    found = [q for q in draft.queries if (q["split"], q["language_slice"]) == (split, language_slice)]
    for query in found[count:]:
        query["language_slice"] = "other"


class LanguageFloorTests(DeskTestCase):
    def assert_floor(self, language_slice: str, language: str, split: str) -> None:
        # SPEC-0004-R31.
        draft = _Draft(self.corpus)
        _set_slice(draft, split, language_slice, 200)
        self.freeze(draft, "at-the-floor")

        draft = _Draft(self.corpus)
        _set_slice(draft, split, language_slice, 199)
        # A rejected question does not count.
        draft.add_query("name", split, 51 if language_slice == "en" else 52)["provenance"] = _provenance("rejected")
        error = self.assert_freeze_refused(
            draft, "under", f"minimum not met for {language} in {split}: 199 < 200"
        )
        self.assertEqual(error.field, "language_slice")

    def test_each_split_has_two_hundred_portuguese_questions(self) -> None:
        self.assert_floor("pt", "Portuguese", "dev")

    def test_each_split_has_two_hundred_english_questions(self) -> None:
        self.assert_floor("en", "English", "test")


class DisagreementTests(DeskTestCase):
    """An open disagreement never enters a frozen set (SPEC-0004 5.5)."""

    SECOND = "human:reviewer-b"

    def dispute(self, rows: list[dict[str, Any]], query_id: str) -> None:
        row = next(row for row in rows if row.get("query_id", row.get("_id")) == query_id)
        row["provenance"] = row["provenance"] | {"disputed_by": [self.SECOND]}

    def assert_named(self, action: Any, query_id: str, root: Path) -> None:
        before = tree_digests(root)
        error = self.assert_refused(action, "a third one", query_id)
        self.assertEqual(error.field, "provenance.disputed_by")
        self.assertEqual(tree_digests(root), before)

    def test_trim_and_freeze_split_name_the_questions(self) -> None:
        query_id = "q-desk-name-dev-001"
        for part in ("queries", "documents", "passages", "negatives"):
            with self.subTest(part):
                draft = _Draft(self.corpus)
                disputed = draft.negatives[0]["_id"] if part == "negatives" else query_id
                self.dispute(getattr(draft, part), disputed)
                root = draft.write(self.tmp / part)
                validate_judgment_set(root, self.corpus.root, allow_draft=True)
                self.assert_named(lambda: trim(root, per_kind=50), disputed, root)
                self.assert_named(lambda: freeze_split(root, self.corpus.root), disputed, root)

    def test_publish_names_the_questions(self) -> None:
        draft = _Draft(self.corpus)
        draft.pool_the_pooled_kinds()
        pools, draft.pools = draft.pools, []
        root = self.freeze(draft, "d")
        draft.pools = pools
        self.dispute(draft.documents, "q-desk-code-dev-001")
        draft.write(self.tmp / "d", state="split_frozen")
        output = self.tmp / "published"
        self.assert_named(lambda: publish(root, output, self.corpus.root), "q-desk-code-dev-001", root)
        self.assertFalse(output.exists())

    def test_a_frozen_set_with_a_mark_does_not_validate(self) -> None:
        draft = _Draft(self.corpus)
        draft.pool_the_pooled_kinds()
        published = self.publish_pooled(draft, "frozen")
        name = "qrels.dev.documents.jsonl"
        rows = _rows(published / name)
        self.dispute(rows, rows[0]["query_id"])
        _jsonl(published / name, rows)
        manifest_file = _json(published / "judgment-set.json")
        manifest_file["file_sha256"][name] = hashlib.sha256((published / name).read_bytes()).hexdigest()
        _write_json(published / "judgment-set.json", manifest_file)
        self.assert_refused(
            lambda: validate_judgment_set(published, self.corpus.root), "a third one", rows[0]["query_id"]
        )

    def test_the_mark_is_checked(self) -> None:
        for name, change in (
            ("empty", {"disputed_by": []}),
            ("not a reviewer", {"disputed_by": ["someone"]}),
            ("twice", {"disputed_by": [self.SECOND, self.SECOND]}),
            ("a verifier", {"disputed_by": ["human:reviewer-a"]}),
            ("on a draft", {"disputed_by": [self.SECOND], "state": "draft"}),
        ):
            with self.subTest(name):
                draft = _Draft(self.corpus, per_kind=1, negatives=1)
                draft.queries[0]["provenance"] |= change
                self.assert_refused(lambda: self.validate_draft(draft, name), "disputed_by")


class FamilySplitTests(DeskTestCase):
    def test_the_desk_set_has_fifty_questions_of_each_kind_in_each_split(self) -> None:
        # SPEC-0004-R31
        summary = freeze_split(_Draft(self.corpus).write(self.tmp / "full"), self.corpus.root)
        self.assertEqual(summary["splits"], {"dev": 950, "test": 950})

        draft = _Draft(self.corpus, per_kind=49)
        self.assert_freeze_refused(draft, "too-few", "minimum", "49 < 50")

        draft = _Draft(self.corpus)
        query = draft.query("scan", "test", 50)
        draft.unjudge(query)
        draft.queries.remove(query)
        self.assert_freeze_refused(draft, "one-short", "scan", "49")

        draft = _Draft(self.corpus)
        for query in [row for row in draft.queries if row["kind"] == "scan"]:
            draft.unjudge(query)
            draft.queries.remove(query)
        self.assert_freeze_refused(draft, "kind-missing", "scan")

        draft = _Draft(self.corpus)
        draft.judge(draft.add_query("scan", "dev", 51), self.corpus.targets("dev")[0])
        self.assert_freeze_refused(draft, "unequal", "one number", "scan has 51")

        # Case, accents, and spaces do not make another question.
        for name, other in (("query", "queries"), ("negative", "negatives")):
            draft = _Draft(self.corpus)
            draft.query("name", "dev")["text"] = "Relatório  Final"
            rows = getattr(draft, other)
            rows[-1]["text"] = "relatorio final "
            with self.subTest(name):
                self.assert_freeze_refused(draft, f"repeat-{name}", "same text")

        draft = _Draft(self.corpus)
        row = next(row for row in draft.negatives if row["split"] == "test")
        for extra in [r for r in draft.negatives if r["split"] == "test" and r is not row][49:]:
            draft.negatives.remove(extra)
        draft.negatives.remove(row)
        self.assert_freeze_refused(draft, "negatives", "without an answer", "49 < 50")

    def test_validate_checks_the_numbers_of_a_frozen_set(self) -> None:
        # SPEC-0004-R31.
        output = self.publish_pooled(_Draft(self.corpus), "frozen")
        validate_judgment_set(output, self.corpus.root)
        data = _json(output / "judgment-set.json")
        rows = _rows(output / "negative_queries.dev.jsonl")[:49]
        _jsonl(output / "negative_queries.dev.jsonl", rows)
        data["file_sha256"]["negative_queries.dev.jsonl"] = hashlib.sha256(
            (output / "negative_queries.dev.jsonl").read_bytes()
        ).hexdigest()
        data["query_file_sha256"]["negative.dev"] = data["file_sha256"][
            "negative_queries.dev.jsonl"
        ]
        data["negative_query_counts"]["dev"] = 49
        _write_json(output / "judgment-set.json", data)
        self.assert_refused(
            lambda: validate_judgment_set(output, self.corpus.root), "without an answer"
        )

    def test_no_family_is_a_target_in_both_splits(self) -> None:
        # SPEC-0004-R31
        first, second = self.corpus.copy_family()[:2]
        split = self.corpus.split[first]
        other = "test" if split == "dev" else "dev"
        draft = _Draft(self.corpus)
        for index, document_id in ((1, first), (2, second)):
            query = draft.query("name", split, index)
            draft.unjudge(query)
            draft.judge(query, document_id)
        self.freeze(draft, "one-split")

        query = draft.query("name", other)
        draft.unjudge(query)
        draft.judge(query, second)
        error = self.assert_freeze_refused(draft, "copy", "other split", query["_id"])
        self.assertEqual(error.field, "split")

        # A pooled question: its target is the known one. Another relevant
        # file, which the pool found, may be in the other split.
        here, there = self.corpus.targets("dev")[0], self.corpus.targets("test")[0]
        draft = _Draft(self.corpus)
        query = draft.query("conceptual", "dev")
        draft.pool_the_pooled_kinds()
        for document_id in (here, there):
            draft.pool(query, document_id, "run", "found")
        self.publish_pooled(draft, "pooled", ((query, there, 2),))

        # The same files without pool rows: both are targets.
        draft.pools = []
        self.assert_freeze_refused(draft, "unpooled", "other split", query["_id"])

        # A pooled known target of the other split is refused.
        draft = _Draft(self.corpus)
        query = draft.query("conceptual", "dev")
        draft.pool_the_pooled_kinds()
        draft.pool(query, there)
        self.assert_refused(
            lambda: self.publish_pooled(draft, "known", ((query, there, 3),)), "other split"
        )

    def test_a_question_without_a_target_is_refused(self) -> None:
        # SPEC-0004-R31.
        draft = _Draft(self.corpus)
        query = draft.query("title", "dev")
        draft.unjudge(query)
        self.assert_freeze_refused(draft, "unjudged", "no target", query["_id"])
        draft.judge(query, self.corpus.targets("dev")[0], grade=0)
        self.assert_freeze_refused(draft, "zero", "no target", query["_id"])

        # A pool without a known target gives no target either.
        draft = _Draft(self.corpus)
        query = draft.query("code", "dev")
        draft.pool_the_pooled_kinds()
        draft.pools = [
            row
            for row in draft.pools
            if (row["query_id"], row["origin"]) != (query["_id"], "known_target")
        ]
        self.assert_refused(lambda: self.publish_pooled(draft, "no-known"), "no target")

    def test_the_copies_of_a_family_have_one_grade(self) -> None:
        # SPEC-0004-R30, R31: only where the family is the answer.
        first, second = self.corpus.copy_family()[:2]
        split = self.corpus.split[first]
        for kind, refused in (("name", True), ("copies", False)):
            draft = _Draft(self.corpus)
            query = draft.query(kind, split)
            draft.unjudge(query)
            draft.judge(query, first)
            draft.judge(query, second, grade=2)
            with self.subTest(kind):
                if refused:
                    self.assert_freeze_refused(draft, kind, "one grade", query["_id"])
                else:
                    self.freeze(draft, kind)

    def test_a_set_split_by_family_needs_the_corpus(self) -> None:
        # SPEC-0004-R31.
        root = _Draft(self.corpus).write(self.tmp)
        self.assert_refused(lambda: freeze_split(root), "--corpus")
        freeze_split(root, self.corpus.root)
        self.assert_refused(lambda: publish(root, self.tmp / "out"), "--corpus")
        self.assertFalse((self.tmp / "out").exists())

    def test_the_corpus_must_be_one_of_the_set(self) -> None:
        # SPEC-0004-R25, R31.
        root = _Draft(self.corpus).write(self.tmp)
        data = _json(root / "judgment-set.json")
        data["compatible_corpus_hashes"] = ["0" * 64]
        _write_json(root / "judgment-set.json", data)
        error = self.assert_refused(lambda: freeze_split(root, self.corpus.root))
        self.assertEqual(error.field, "compatible_corpus_hashes")


class NegativeQueryTests(DeskTestCase):
    def test_a_question_without_an_answer_has_its_own_rules(self) -> None:
        # SPEC-0004-R32.
        draft = _Draft(self.corpus, per_kind=1, negatives=2)
        draft.negatives[0]["provenance"] = {
            "drafted_by": "tool:desk@1",
            "tool_config_sha256": "a" * 64,
            "verified_by": ["human:reviewer-a"],
            "state": "verified",
            "adjudicated_by": None,
        }
        summary = self.validate_draft(draft, "good")
        self.assertEqual(summary["negative_queries"], len(draft.negatives))

        first = draft.negatives[0]
        wrong_split = "test" if first["split"] == "dev" else "dev"
        for name, change, field in (
            ("reason", {"reason": "other"}, "reason"),
            ("kind", {"kind": "name"}, "kind"),
            ("split", {"split": wrong_split}, "split"),
            ("language", {"language": "??"}, "language"),
            ("text", {"text": ""}, "text"),
            ("extra", {"category": "known_item"}, None),
            ("provenance", {"provenance": {}}, "provenance"),
        ):
            draft = _Draft(self.corpus, per_kind=1, negatives=2)
            draft.negatives[0].update(change)
            with self.subTest(name):
                error = self.assert_refused(lambda: self.validate_draft(draft, name))
                self.assertEqual(error.field, field)

    def test_no_query_judgment_or_pool_row_shares_an_id_with_it(self) -> None:
        # SPEC-0004-R32.
        def renamed(draft: _Draft) -> None:
            row = draft.negatives[0]
            query = draft.queries[0]
            draft.unjudge(query)
            query["_id"] = row["_id"]

        def judged(draft: _Draft) -> None:
            draft.judge(draft.negatives[0], self.corpus.targets("dev")[0])

        def pooled(draft: _Draft) -> None:
            draft.pool(draft.negatives[0], self.corpus.targets("dev")[0])

        for name, change, words in (
            ("query", renamed, "also a query"),
            ("judgment", judged, "unknown query_id"),
            ("pool", pooled, "unknown query_id"),
        ):
            draft = _Draft(self.corpus, per_kind=1, negatives=1)
            change(draft)
            with self.subTest(name):
                self.assert_refused(lambda: self.validate_draft(draft, name), words)

    def test_an_unverified_question_without_an_answer_is_never_frozen(self) -> None:
        # SPEC-0004-R22, R32.
        draft = _Draft(self.corpus)
        draft.negatives[0]["provenance"] = _provenance("draft")
        error = self.assert_freeze_refused(draft, "unverified")
        self.assertEqual(error.code, "TEST_NOT_ELIGIBLE")

    def test_the_freeze_covers_the_questions_without_an_answer(self) -> None:
        # SPEC-0004-R23, R32.
        draft = _Draft(self.corpus)
        root = self.freeze(draft, "frozen")
        data = _json(root / "judgment-set.json")
        self.assertEqual(
            sorted(data["query_file_sha256"]),
            ["dev", "negative.dev", "negative.test", "test"],
        )
        self.assertEqual(
            data["negative_query_counts"],
            dict(Counter(row["split"] for row in draft.negatives)),
        )
        draft.negatives[0]["text"] = "edited after the freeze"
        draft.write(self.tmp / "frozen", state="split_frozen")
        error = self.assert_refused(
            lambda: publish(root, self.tmp / "out", self.corpus.root)
        )
        self.assertEqual(error.field, "query_file_sha256")

    def test_a_draft_has_the_file_exactly_when_its_manifest_has_the_counts(self) -> None:
        # SPEC-0004-R32.
        root = _Draft(self.corpus, per_kind=1, negatives=1).write(self.tmp)

        def validate() -> None:
            validate_judgment_set(root, self.corpus.root, allow_draft=True)

        validate()
        rows = (root / NEGATIVES).read_bytes()
        (root / NEGATIVES).unlink()
        self.assert_refused(validate, "negative_query_counts")
        (root / NEGATIVES).write_bytes(rows)
        data = _json(root / "judgment-set.json")
        del data["negative_query_counts"]
        _write_json(root / "judgment-set.json", data)
        self.assert_refused(validate, "negative_query_counts")

    def test_a_set_without_the_counts_does_not_read_the_file(self) -> None:
        # SPEC-0004 section 4.7: an older file of this name stays as it is.
        output = self.tmp / "sdc-smoke-v1"
        shutil.copytree(REPO_ROOT / "bench" / "qrels" / "sdc" / "sdc-smoke-v1", output)
        (output / "negative_queries.dev.jsonl").write_bytes(b"not json\n")
        validate_judgment_set(output, SMOKE_DIR)


class TrimTests(DeskTestCase):
    def setUp(self) -> None:
        super().setUp()
        patched = mock.patch.object(judgments, "FAMILY_SET_MINIMUM", 2)
        patched.start()
        self.addCleanup(patched.stop)

    def _reviewed(self) -> _Draft:
        """Three questions of each kind; the first of one kind is rejected."""

        draft = _Draft(self.corpus, per_kind=3, negatives=3)
        draft.query("name", "dev", 1)["provenance"] = _provenance("rejected")
        next(row for row in draft.negatives if row["split"] == "dev")["provenance"] = (
            _provenance("rejected")
        )
        draft.pool_the_pooled_kinds()
        return draft

    def test_trim_keeps_the_first_accepted_questions_of_each_kind_and_split(self) -> None:
        # SPEC-0004-R31.
        draft = self._reviewed()
        root = draft.write(self.tmp)
        summary = trim(root)

        self.assertEqual(summary["per_kind"], 2)
        queries = _rows(root / "queries.draft.jsonl")
        self.assertEqual(
            set(Counter((row["kind"], row["split"]) for row in queries).values()), {2}
        )
        ids = {row["_id"] for row in queries}
        # The rejected one is gone; the next two in the order of the IDs stay.
        self.assertEqual(
            sorted(i for i in ids if "-name-dev-" in i),
            ["q-desk-name-dev-002", "q-desk-name-dev-003"],
        )
        self.assertNotIn("q-desk-title-dev-003", ids)
        negatives = _rows(root / NEGATIVES)
        for split in SPLITS:
            accepted = sorted(
                row["_id"]
                for row in draft.negatives
                if row["split"] == split and row["provenance"]["state"] == "verified"
            )
            self.assertEqual(
                [row["_id"] for row in negatives if row["split"] == split], accepted[:2]
            )
        self.assertEqual(summary["kept"], len(queries))
        self.assertEqual(summary["removed"], len(draft.queries) - len(queries))
        self.assertEqual(summary["negative_kept"], len(negatives))
        self.assertEqual(summary["negative_removed"], len(draft.negatives) - len(negatives))

        # Nothing is changed in what stays, and nothing of a removed one is left.
        for name, before in (
            ("queries.draft.jsonl", draft.queries),
            (NEGATIVES, draft.negatives),
        ):
            for row in _rows(root / name):
                self.assertIn(row, before)
        for name, before in (
            ("qrels.draft.documents.jsonl", draft.documents),
            ("qrels.draft.passages.jsonl", draft.passages),
            ("pools.draft.jsonl", draft.pools),
        ):
            rows = _rows(root / name)
            self.assertEqual({row["query_id"] for row in rows} - ids, set())
            self.assertEqual(len(rows), sum(row["query_id"] in ids for row in before))
        validate_judgment_set(root, self.corpus.root, allow_draft=True)

        digests = tree_digests(root)
        self.assertEqual(trim(root)["removed"], 0)
        self.assertEqual(tree_digests(root), digests)

    def test_trim_lets_the_reasons_of_no_answer_take_turns(self) -> None:
        # SPEC-0004-R31, R32.
        draft = _Draft(self.corpus, per_kind=6, negatives=0)
        for reason in ("subject_missing", "value_changed"):
            for number in range(1, 21):
                row = draft.add_negative(len(draft.negatives) + 1)
                row["_id"] = f"n-desk-{reason.replace('_', '-')}-{number:04d}"
                row["reason"] = reason
                row["split"] = _negative_split(row["_id"])
        root = draft.write(self.tmp)
        trim(root)

        kept = _rows(root / NEGATIVES)
        for split in SPLITS:
            turns = sorted(
                (row for row in draft.negatives if row["split"] == split),
                key=lambda row: (int(row["_id"][-4:]), row["_id"]),
            )[:6]
            found = [row for row in kept if row["split"] == split]
            self.assertEqual({row["_id"] for row in found}, {row["_id"] for row in turns})
            self.assertEqual(
                {row["reason"] for row in found}, {"subject_missing", "value_changed"}
            )

    def test_trim_keeps_the_number_that_is_asked_for(self) -> None:
        # SPEC-0004-R31.
        root = self._reviewed().write(self.tmp)
        before = tree_digests(root)
        for per_kind, words in ((3, "name"), (0, "1 or more")):
            with self.subTest(per_kind=per_kind):
                self.assert_refused(lambda: trim(root, per_kind=per_kind), words)
        self.assertEqual(tree_digests(root), before)
        self.assertEqual(trim(root, per_kind=1)["kept"], 38)

    def test_trim_refuses_to_remove_every_question(self) -> None:
        # SPEC-0004-R31: a kind without an accepted question.
        draft = self._reviewed()
        for index in (1, 2, 3):
            draft.query("scan", "test", index)["provenance"] = _provenance("draft")
        root = draft.write(self.tmp)
        before = tree_digests(root)
        self.assert_refused(lambda: trim(root), "scan", "test")
        self.assertEqual(tree_digests(root), before)

    def test_trim_refuses_a_set_that_would_be_too_small(self) -> None:
        # SPEC-0004-R31: every kind would be cut to a number that `freeze-split` refuses.
        root = self._reviewed().write(self.tmp)
        before = tree_digests(root)
        with mock.patch.object(judgments, "FAMILY_SET_MINIMUM", 3):
            self.assert_refused(lambda: trim(root), "name", "dev", "fewer than 3")
        self.assertEqual(tree_digests(root), before)

    def test_trim_works_on_a_draft_that_is_split_by_family(self) -> None:
        # SPEC-0004-R23, R31.
        root = self.freeze(_Draft(self.corpus), "frozen")
        self.assert_refused(lambda: trim(root), "draft")

        root = self._reviewed().write(self.tmp / "by-question")
        data = _json(root / "judgment-set.json")
        del data["split_by"]
        _write_json(root / "judgment-set.json", data)
        before = tree_digests(root)
        self.assert_refused(lambda: trim(root), "split by family")
        self.assertEqual(tree_digests(root), before)


class PublicationTests(DeskTestCase):
    def _trimmed_and_published(self, name: str) -> tuple[Path, str]:
        draft = _Draft(self.corpus, per_kind=52, negatives=53)
        draft.query("name", "dev", 1)["provenance"] = _provenance("rejected")
        draft.negatives[0]["provenance"] = _provenance("rejected")
        root = draft.write(self.tmp / name)
        self.assertEqual(trim(root)["per_kind"], 51)
        freeze_split(root, self.corpus.root)
        pooled = _Draft(self.corpus, per_kind=0, negatives=0)
        pooled.queries = _rows(root / "queries.draft.jsonl")
        pooled.documents = _rows(root / "qrels.draft.documents.jsonl")
        pooled.pool_the_pooled_kinds()
        _jsonl(
            root / "pools.draft.jsonl",
            sorted(
                pooled.pools,
                key=lambda r: (r["query_id"], r["document_id"], r["origin"], r["run_id"] or ""),
            ),
        )
        output = self.tmp / name / "published"
        return output, publish(root, output, self.corpus.root)

    def test_a_full_draft_is_trimmed_frozen_and_published(self) -> None:
        # SPEC-0004-R31, R32.
        output, digest = self._trimmed_and_published("first")
        summary = validate_judgment_set(output, self.corpus.root)
        self.assertEqual(summary["splits"], {"dev": 969, "test": 969})
        data = _json(output / "judgment-set.json")
        for split in SPLITS:
            name = f"negative_queries.{split}.jsonl"
            self.assertEqual(len(_rows(output / name)), data["negative_query_counts"][split])
            self.assertEqual(
                data["file_sha256"][name],
                hashlib.sha256((output / name).read_bytes()).hexdigest(),
            )

        again, other = self._trimmed_and_published("second")
        self.assertEqual(digest, other)
        self.assertEqual(tree_digests(output), tree_digests(again))

    def test_a_set_without_the_new_fields_keeps_its_hashes(self) -> None:
        # SPEC-0004-R30: publish the committed smoke set again from its rows.
        published = REPO_ROOT / "bench" / "qrels" / "sdc" / "sdc-smoke-v1"
        before = _json(published / "judgment-set.json")
        validate_judgment_set(published, SMOKE_DIR)
        root = self.tmp / "bench" / "qrels" / "sdc" / "drafts" / "sdc-smoke-v1"
        root.mkdir(parents=True)
        for source, target in (
            ("queries.dev.jsonl", "queries.draft.jsonl"),
            ("qrels.dev.documents.jsonl", "qrels.draft.documents.jsonl"),
            ("qrels.dev.passages.jsonl", "qrels.draft.passages.jsonl"),
            ("pools.dev.jsonl", "pools.draft.jsonl"),
        ):
            shutil.copyfile(published / source, root / target)
        _write_json(
            root / "judgment-set.json",
            before | {"state": "draft", "query_file_sha256": {}, "file_sha256": {}},
        )
        freeze_split(root)
        publish(root, self.tmp / "out")
        after = _json(self.tmp / "out" / "judgment-set.json")
        self.assertEqual(after, before)


POOL_FILES = ("pools.draft.jsonl", "qrels.draft.documents.jsonl", "qrels.draft.passages.jsonl")


def _model_provenance(state: str = "verified") -> dict[str, Any]:
    return {
        "drafted_by": "llm:model-a@1",
        "llm_prompt_sha256": "a" * 64,
        "verified_by": ["llm:model-b@2026-12-26"] if state != "draft" else [],
        "state": state,
        "adjudicated_by": None,
    }


class AddPoolTests(DeskTestCase):
    def frozen(self, name: str) -> tuple[_Draft, Path]:
        draft = _Draft(self.corpus)
        return draft, self.freeze(draft, name)

    def pool_dir(self, draft: _Draft, name: str, change: Any = None) -> Path:
        """What pool_drafter writes and a review verifies: for each pooled question, the
        lists of three systems with the known target and one other file, and the
        judgment of that other file."""

        rows, documents, passages = [], [], []
        judged = {row["query_id"]: row["document_id"] for row in draft.documents}
        for query in sorted(draft.queries, key=lambda row: row["_id"]):
            if query["kind"] not in POOLED_KINDS:
                continue
            other = self.corpus.targets("test" if query["split"] == "dev" else "dev")[0]
            for document_id, rank in ((judged[query["_id"]], 1), (other, 2)):
                rows.extend(
                    {
                        "query_id": query["_id"],
                        "document_id": document_id,
                        "passage_id": None,
                        "origin": "run",
                        "run_id": f"run-{system}",
                        "system_id": system,
                        "rank": rank,
                        "corpus_hash": self.corpus.hash,
                    }
                    for system in PANEL
                )
            passage = self.corpus.passages[other]
            common = {
                "judgment_set_id": "another-id",
                "query_id": query["_id"],
                "document_id": other,
                "grade": 2,
            }
            documents.append(
                common
                | {
                    "document_text_sha256": self.corpus.documents[other]["metadata"]["text_sha256"],
                    "evidence_passage_ids": [passage["_id"]],
                    "subtopic_labels": [],
                    "provenance": _model_provenance(),
                }
            )
            passages.append(
                common
                | {
                    "passage_id": passage["_id"],
                    "passage_text_sha256": passage["text_sha256"],
                    "evidence_spans": [],
                    "provenance": _model_provenance(),
                }
            )
        if change is not None:
            change(rows, documents, passages)
        root = self.tmp / name / "pool"
        root.mkdir(parents=True)
        for file_name, content in zip(POOL_FILES, (rows, documents, passages)):
            _jsonl(root / file_name, content)
        return root

    def test_a_small_draft_with_its_pool_is_published(self) -> None:
        # SPEC-0004-R24, R31.
        draft, root = self.frozen("add")
        before = _rows(root / "qrels.draft.documents.jsonl")
        summary = add_pool(root, self.pool_dir(draft, "add"), self.corpus.root)

        pooled = len(POOLED_KINDS) * 100
        self.assertEqual(summary["document_judgments_added"], pooled)
        self.assertEqual(summary["passage_judgments_added"], pooled)
        # Three lists with two files, and the known target.
        self.assertEqual(summary["pool_rows_added"], pooled * 7)
        self.assertEqual(summary["pooled_questions_without_a_list"], 0)
        after = _rows(root / "qrels.draft.documents.jsonl")
        self.assertEqual({row["judgment_set_id"] for row in after}, {"sdc-desk-v1"})
        self.assertTrue(all(row in after for row in before))
        known = [row for row in _rows(root / "pools.draft.jsonl") if row["origin"] == "known_target"]
        self.assertEqual(
            sorted((row["query_id"], row["document_id"]) for row in known),
            sorted(
                (row["query_id"], row["document_id"])
                for row in draft.documents
                if draft_kind(draft, row["query_id"]) in POOLED_KINDS
            ),
        )
        validate_judgment_set(root, self.corpus.root, allow_draft=True)
        output = self.tmp / "add" / "published"
        publish(root, output, self.corpus.root)
        validate_judgment_set(output, self.corpus.root)

    def test_a_judgment_of_the_draft_stays(self) -> None:
        def contradict(rows: list, documents: list, passages: list) -> None:
            known = rows[0]
            other = dict(documents[0])
            other.update(
                document_id=known["document_id"],
                document_text_sha256=self.corpus.documents[known["document_id"]]["metadata"]["text_sha256"],
                grade=0,
                evidence_passage_ids=[],
            )
            documents.insert(0, other)

        draft, root = self.frozen("stays")
        pool = self.pool_dir(draft, "stays", contradict)
        known = _rows(pool / "pools.draft.jsonl")[0]
        add_pool(root, pool, self.corpus.root)
        [row] = [
            row
            for row in _rows(root / "qrels.draft.documents.jsonl")
            if (row["query_id"], row["document_id"]) == (known["query_id"], known["document_id"])
        ]
        self.assertEqual(row["grade"], 3)

    def test_a_pool_that_does_not_fit_is_refused_and_nothing_is_written(self) -> None:
        # SPEC-0004-R24.
        draft, root = self.frozen("refused")
        unpooled = draft.query("name", "dev")["_id"]
        unjudged = "no verified or adjudicated judgment"
        cases = [
            (unjudged, lambda r, d, p: d.pop(0)),
            (unjudged, lambda r, d, p: d[0].update(provenance=_model_provenance("draft"))),
            (unjudged, lambda r, d, p: d[0].update(provenance=_model_provenance("rejected"))),
            ("of another corpus", lambda r, d, p: r[0].update(corpus_hash="0" * 64)),
            ("does not have", lambda r, d, p: d[0].update(query_id="q-desk-unknown")),
            ("kind without a pool", lambda r, d, p: r[0].update(query_id=unpooled)),
            (
                "comes from the draft",
                lambda r, d, p: r[0].update(origin="known_target", run_id=None, system_id=None, rank=None),
            ),
            ("judges a target twice", lambda r, d, p: d.append(d[0])),
            ("evidence passage", lambda r, d, p: p[0].update(provenance=_model_provenance("rejected"))),
        ]
        files = {path.name: path.read_bytes() for path in root.iterdir()}
        for number, (words, change) in enumerate(cases):
            with self.subTest(number=number, words=words):
                pool = self.pool_dir(draft, f"case-{number}", change)
                self.assert_refused(lambda: add_pool(root, pool, self.corpus.root), words)
                self.assertEqual(files, {path.name: path.read_bytes() for path in root.iterdir()})

    def test_an_open_disagreement_of_the_pool_stops_it(self) -> None:
        # SPEC-0004 5.5: the log of the pool review marks the pool directory.
        draft, root = self.frozen("disputed")
        query = draft.query("conceptual", "dev")
        mark = {"disputed_by": ["human:reviewer-b"]}
        rejected = _provenance("rejected") | {"verified_by": ["human:reviewer-a"]}

        def write(name: str, change: Any = None, question: dict[str, Any] | None = None) -> Path:
            pool = self.pool_dir(draft, name, change)
            _jsonl(pool / "queries.draft.jsonl", [query | {"provenance": question or query["provenance"]}])
            return pool

        files = tree_digests(root)
        for name, pool in (
            ("question", write("question", question=query["provenance"] | mark)),
            ("judgment", write("judgment", lambda r, d, p: d[0]["provenance"].update(mark, state="verified"))),
        ):
            with self.subTest(name):
                disputed = query["_id"] if name == "question" else _rows(pool / POOL_FILES[1])[0]["query_id"]
                self.assert_refused(lambda: add_pool(root, pool, self.corpus.root), "a third one", disputed)
                self.assertEqual(tree_digests(root), files)
        # The third reviewer rejected a question that the frozen draft has.
        pool = write("rejected", question=rejected)
        self.assert_refused(lambda: add_pool(root, pool, self.corpus.root), "rejected", query["_id"], "new draft")
        self.assertEqual(tree_digests(root), files)
        # The third reviewer upheld it.
        upheld = query["provenance"] | {
            "state": "adjudicated",
            "adjudicated_by": "human:reviewer-c",
            "verified_by": ["human:reviewer-a", "human:reviewer-b", "human:reviewer-c"],
        }
        add_pool(root, write("upheld", question=upheld), self.corpus.root)
        # A mark in the draft itself stops a pool too.
        documents = _rows(root / "qrels.draft.documents.jsonl")
        documents[0]["provenance"] |= mark
        _jsonl(root / "qrels.draft.documents.jsonl", documents)
        files = tree_digests(root)
        self.assert_refused(
            lambda: add_pool(root, write("in-the-draft"), self.corpus.root), "a third one", documents[0]["query_id"]
        )
        self.assertEqual(tree_digests(root), files)

    def test_only_a_split_frozen_draft_takes_a_pool(self) -> None:
        draft = _Draft(self.corpus)
        root = draft.write(self.tmp / "open")
        pool = self.pool_dir(draft, "open")
        self.assert_refused(lambda: add_pool(root, pool, self.corpus.root), "split_frozen")

    def test_a_second_run_and_a_run_that_stopped_give_the_same_files(self) -> None:
        draft, root = self.frozen("again")
        pool = self.pool_dir(draft, "again")
        _, clean = self.frozen("clean")
        add_pool(clean, pool, self.corpus.root)
        real = add_pool_module.write_bytes
        calls = []

        def stop_after_the_first(path: Path, data: bytes) -> None:
            if calls:
                raise KeyboardInterrupt
            calls.append(path)
            real(path, data)

        with mock.patch.object(add_pool_module, "write_bytes", stop_after_the_first):
            with self.assertRaises(KeyboardInterrupt):
                add_pool(root, pool, self.corpus.root)
        add_pool(root, pool, self.corpus.root)
        self.assertEqual(tree_digests(root), tree_digests(clean))
        summary = add_pool(root, pool, self.corpus.root)
        self.assertEqual((summary["pool_rows_added"], summary["document_judgments_added"]), (0, 0))
        self.assertEqual(tree_digests(root), tree_digests(clean))


def _tool_provenance(tool: str = "tool:pool-drafter@0.4.0") -> dict[str, Any]:
    return {
        "drafted_by": tool,
        "tool_config_sha256": "a" * 64,
        "verified_by": ["llm:local-model@1"],
        "state": "verified",
        "adjudicated_by": None,
    }


class ToolZeroTests(DeskTestCase):
    """The one judgment of a tool outside the categories that a template copies (SPEC-0004 5.6)."""

    def small_draft(self, kind: str = "conceptual") -> tuple[_Draft, dict[str, Any], dict[str, Any]]:
        """A draft, one of its questions, and a tool's zero for a file that is not its target."""

        draft = _Draft(self.corpus, per_kind=1, negatives=1)
        query = draft.query(kind, "dev")
        other = self.corpus.targets("test")[0]
        draft.judge(query, other, 0)
        draft.passages.pop()
        row = draft.documents[-1]
        row["provenance"] = _tool_provenance()
        return draft, query, row

    def test_a_tool_may_write_the_zero_of_a_pooled_file(self) -> None:
        # SPEC-0004-R20, R24, R31.
        for number, kind in enumerate(POOLED_KINDS):
            with self.subTest(kind):
                draft, _, _ = self.small_draft(kind)
                self.validate_draft(draft, f"zero-{number}")

    def assert_tool_refused(self, draft: _Draft, name: str) -> None:
        self.assert_refused(lambda: self.validate_draft(draft, name), "a tool may not draft")

    def test_a_tool_writes_no_other_judgment_of_a_meaning_question(self) -> None:
        # SPEC-0004-R20.
        for name, change in (
            ("grade-1", lambda draft, query, row: row.update(grade=1)),
            ("other-tool", lambda d, q, row: row.update(provenance=_tool_provenance("tool:qrels-drafter@1"))),
            ("question", lambda d, query, row: query.update(provenance=_tool_provenance())),
        ):
            for kind in ("conceptual", "two_languages"):
                with self.subTest(name, kind=kind):
                    draft, query, row = self.small_draft(kind)
                    change(draft, query, row)
                    self.assert_tool_refused(draft, f"{name}-{kind}")

    def test_a_tool_writes_no_passage_judgment_of_a_meaning_question(self) -> None:
        # SPEC-0004-R20.
        draft, query, row = self.small_draft()
        draft.judge(query, self.corpus.targets("test")[1], 0)
        draft.passages[-1]["provenance"] = _tool_provenance()
        self.assert_tool_refused(draft, "passage")

    def test_a_tool_writes_no_zero_without_a_pool_or_for_a_known_target(self) -> None:
        # SPEC-0004-R20, R24.
        draft, query, _ = self.small_draft("title")
        query.update(language_slice="cross_lingual")
        self.assert_tool_refused(draft, "kind-without-a-pool")

        draft, query, row = self.small_draft()
        draft.pool(query, row["document_id"])
        self.assert_tool_refused(draft, "known-target")

        draft, _, _ = self.small_draft()
        root = draft.write(self.tmp / "no-family")
        value = _json(root / "judgment-set.json")
        del value["split_by"]
        _write_json(root / "judgment-set.json", value)
        self.assert_refused(
            lambda: validate_judgment_set(root, self.corpus.root, allow_draft=True), "a tool may not draft"
        )


def draft_kind(draft: _Draft, query_id: str) -> str:
    return next(row["kind"] for row in draft.queries if row["_id"] == query_id)


class CommandTests(DeskTestCase):
    def _run(self, *args: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            [sys.executable, "-m", "sdc_generator", "judgments", *args],
            capture_output=True,
            text=True,
            env={**os.environ, "PYTHONPATH": str(TOOL_ROOT)},
            timeout=300,
        )

    def test_the_commands_take_the_corpus_and_the_number(self) -> None:
        # SPEC-0004-R14, R31.
        root = _Draft(self.corpus, per_kind=51).write(self.tmp)
        trimmed = self._run("trim", "--draft", str(root), "--per-kind", "50")
        self.assertEqual(trimmed.returncode, 0, trimmed.stderr)
        self.assertEqual(json.loads(trimmed.stdout)["removed"], 38)
        refused = self._run("freeze-split", "--draft", str(root))
        self.assertEqual(refused.returncode, 1)
        self.assertIn("--corpus", json.loads(refused.stderr)["message"])
        corpus = ("--corpus", str(self.corpus.root))
        frozen = self._run("freeze-split", "--draft", str(root), *corpus)
        self.assertEqual(frozen.returncode, 0, frozen.stderr)
        output = self.tmp / "published"
        published = self._run(
            "publish", "--draft", str(root), "--output", str(output), *corpus
        )
        self.assertEqual(published.returncode, 0, published.stderr)
        added = self._run("add-pool", "--draft", str(root), "--pool", str(self.tmp / "none"), *corpus)
        self.assertEqual(added.returncode, 1)
        self.assertIn("required file is missing", json.loads(added.stderr)["message"])


if __name__ == "__main__":
    unittest.main()
