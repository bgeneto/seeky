"""Judgment commands and validation (SPEC-0004-R14, sections 4.5-4.7, 5.4).

Every test names its requirement IDs. Fixtures are synthetic and built in a
temporary directory; no user data and no network are involved.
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

from support import (
    REPO_ROOT,
    SMOKE_DIR,
    SOURCES_DIR,
    TESTMINI_PROFILE,
    TOOL_ROOT,
    build_mini,
    corpus_rows,
    manifest,
    refresh_manifest,
    sidecar_rows,
    temporary_directory,
)

from sdc_generator.errors import SdcError
from sdc_generator.judgments import (
    POOL_DEPTH,
    _validate_provenance,
    freeze_split,
    publish,
    unjudged_pool_rows,
    validate_judgment_set,
    validate_pool_rows,
)

CATEGORIES = (
    "known_item",
    "conceptual",
    "exact_identifier",
    "cross_language",
    "needle_in_haystack",
    "exploratory",
    "mixed_semantic_metadata",
    "code_search",
    "filename_partial",
)

SLICE_LANGUAGES = {
    "pt": ("pt-BR", ["pt"]),
    "en": ("en-US", ["en"]),
    "cross_lingual": ("pt-BR", ["en"]),
    "other": ("es-ES", ["es"]),
    "non_latin_non_regression": ("ja-JP", ["ja"]),
}


def _digest(seed: str, purpose: str, stable_key: str) -> bytes:
    payload = b"SDC1\0" + seed.encode("ascii") + b"\0" + purpose.encode("ascii")
    payload += b"\0" + stable_key.encode("ascii")
    return hashlib.sha256(payload).digest()


def _unit(seed: str, purpose: str, stable_key: str) -> float:
    return int.from_bytes(_digest(seed, purpose, stable_key)[:8], "big") / (1 << 64)


def split_assignment(queries: list[dict[str, Any]], split_seed: str) -> dict[str, str]:
    """Independent reference implementation of SPEC-0004 section 5.4."""

    strata: dict[tuple[str, str, str], list[str]] = {}
    for query in queries:
        key = (
            query["category"],
            query["language_slice"],
            query["configuration"],
        )
        strata.setdefault(key, []).append(query["_id"])
    result: dict[str, str] = {}
    for ids in strata.values():
        ordered = sorted(ids, key=lambda qid: (_digest(split_seed, "query-split-order", qid), qid))
        for index in range(0, len(ordered), 2):
            first, second = ordered[index], ordered[index + 1]
            direction = min(first, second)
            if _unit(split_seed, "query-split-direction", direction) < 0.5:
                result[first], result[second] = "dev", "test"
            else:
                result[first], result[second] = "test", "dev"
    return result


def _write_jsonl(path: Path, rows: list[dict[str, Any]]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    data = "".join(
        json.dumps(row, sort_keys=True, separators=(",", ":"), ensure_ascii=False) + "\n"
        for row in rows
    )
    path.write_text(data, encoding="utf-8", newline="\n")


def _read_jsonl(path: Path) -> list[dict[str, Any]]:
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]


def _write_json(path: Path, value: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        json.dumps(value, sort_keys=True, indent=2, ensure_ascii=False) + "\n",
        encoding="utf-8",
        newline="\n",
    )


def _human_provenance() -> dict[str, Any]:
    return {
        "drafted_by": "human:reviewer-a",
        "verified_by": ["human:reviewer-a"],
        "state": "verified",
        "adjudicated_by": None,
    }


def _manifest(
    *,
    set_id: str,
    state: str,
    corpus_hash: str,
    split_seed: str | None = None,
    test_pool_system_ids: list[str] | None = None,
    test_exposure: str = "unexposed",
) -> dict[str, Any]:
    return {
        "schema_version": 1,
        "judgment_set_id": set_id,
        "state": state,
        "split_seed": split_seed or f"{set_id}-split-v1",
        "compatible_corpus_hashes": [corpus_hash],
        "query_counts": {"dev": 0, "test": 0},
        "query_file_sha256": {},
        "file_sha256": {},
        "test_pool_system_ids": test_pool_system_ids or [],
        "supersedes": None,
        "test_exposure": test_exposure,
    }


def _query(
    *,
    qid: str,
    index: int,
    category: str,
    language_slice: str,
    split: str,
    configuration: str = "default",
    filters: dict[str, Any] | None = None,
    provenance: dict[str, Any] | None = None,
) -> dict[str, Any]:
    language, targets = SLICE_LANGUAGES[language_slice]
    if language_slice == "cross_lingual" and index % 2:
        language, targets = "en-US", ["pt"]
    return {
        "_id": qid,
        "text": f"synthetic query {index} for {category}",
        "language": language,
        "target_languages": targets,
        "language_slice": language_slice,
        "category": category,
        "configuration": configuration,
        "split": split,
        "filters": filters,
        "provenance": provenance or _human_provenance(),
    }


def smoke_queries() -> list[dict[str, Any]]:
    """Forty-five dev queries, five per category (SPEC-0004-R26)."""

    slices = ("pt", "en", "cross_lingual", "other", "non_latin_non_regression")
    rows: list[dict[str, Any]] = []
    index = 1
    for category in CATEGORIES:
        for position in range(5):
            language_slice = slices[position]
            configuration = "code_enabled" if category == "code_search" else "default"
            filters = {"extensions": ["pdf"]} if category == "mixed_semantic_metadata" else None
            rows.append(
                _query(
                    qid=f"q-sdc-smoke-v1-{index:06d}",
                    index=index,
                    category=category,
                    language_slice=language_slice,
                    split="dev",
                    configuration=configuration,
                    filters=filters,
                )
            )
            index += 1
    return rows


def full_queries() -> list[dict[str, Any]]:
    """Six hundred queries meeting the SPEC-0004-R16/R17 minima."""

    sizes = [66, 66, 66, 66, 66, 66, 68, 68, 68]
    small = (
        ("pt", 12),
        ("en", 12),
        ("cross_lingual", 8),
        ("other", 32),
        ("non_latin_non_regression", 2),
    )
    large = (
        ("pt", 12),
        ("en", 12),
        ("cross_lingual", 4),
        ("other", 40),
        ("non_latin_non_regression", 0),
    )
    draft: list[dict[str, Any]] = []
    index = 1
    for category, size in zip(CATEGORIES, sizes, strict=True):
        allocation = small if size == 66 else large
        for language_slice, count in allocation:
            for _ in range(count):
                configuration = "code_enabled" if category == "code_search" else "default"
                filters = {"extensions": ["pdf"]} if category == "mixed_semantic_metadata" else None
                draft.append(
                    _query(
                        qid=f"q-sdc-v1-{index:06d}",
                        index=index,
                        category=category,
                        language_slice=language_slice,
                        split="dev",
                        configuration=configuration,
                        filters=filters,
                    )
                )
                index += 1
    assignment = split_assignment(draft, "sdc-v1-split-v1")
    for query in draft:
        query["split"] = assignment[query["_id"]]
    for query in draft:
        if query["language_slice"] == "other":
            query["language"] = ("es-ES", "fr-FR", "de-DE")[int(query["_id"][-2:]) % 3]
            query["target_languages"] = [query["language"][:2]]
    return draft


def _qrels(
    queries: list[dict[str, Any]],
    document: dict[str, Any],
    passage: dict[str, Any],
) -> tuple[list[dict[str, Any]], list[dict[str, Any]]]:
    documents: list[dict[str, Any]] = []
    passages: list[dict[str, Any]] = []
    for query in queries:
        subtopics = ["overview"] if query["category"] == "exploratory" else []
        documents.append(
            {
                "judgment_set_id": "",
                "query_id": query["_id"],
                "document_id": document["_id"],
                "document_text_sha256": document["metadata"]["text_sha256"],
                "grade": 3,
                "evidence_passage_ids": [passage["_id"]],
                "subtopic_labels": subtopics,
                "provenance": _human_provenance(),
            }
        )
        passages.append(
            {
                "judgment_set_id": "",
                "query_id": query["_id"],
                "document_id": document["_id"],
                "passage_id": passage["_id"],
                "passage_text_sha256": passage["text_sha256"],
                "grade": 3,
                "evidence_spans": [],
                "provenance": _human_provenance(),
            }
        )
    return documents, passages


def _pools(queries: list[dict[str, Any]], document_id: str, corpus_hash: str) -> list[dict[str, Any]]:
    return [
        {
            "query_id": query["_id"],
            "document_id": document_id,
            "passage_id": None,
            "origin": "known_target",
            "run_id": None,
            "system_id": None,
            "rank": None,
            "corpus_hash": corpus_hash,
        }
        for query in queries
    ]


def _draft_root(base: Path, set_id: str) -> Path:
    return base / "bench" / "qrels" / "sdc" / "drafts" / set_id


def _write_smoke_draft(
    root: Path,
    *,
    corpus_root: Path,
    queries: list[dict[str, Any]] | None = None,
    write_qrels: bool = True,
    include_pool: bool = False,
) -> dict[str, Any]:
    rows = corpus_rows(corpus_root)
    document = rows[sorted(rows)[0]]
    passage = next(
        item for item in sidecar_rows(corpus_root, "passages.jsonl")
        if item["document_id"] == document["_id"]
    )
    query_rows = queries if queries is not None else smoke_queries()
    set_id = "sdc-smoke-v1"
    corpus_hash = manifest(corpus_root)["corpus_hash"]
    data = _manifest(set_id=set_id, state="draft", corpus_hash=corpus_hash)
    _write_json(root / "judgment-set.json", data)
    _write_json(
        root / "reviewers.json",
        {
            "schema_version": 1,
            "reviewers": [
                {"reviewer_id": "reviewer-a", "roles": ["verifier"]},
                {"reviewer_id": "reviewer-b", "roles": ["verifier", "adjudicator"]},
            ],
        },
    )
    _write_jsonl(root / "queries.draft.jsonl", sorted(query_rows, key=lambda row: row["_id"]))
    if write_qrels:
        documents, passages = _qrels(query_rows, document, passage)
        for row in documents:
            row["judgment_set_id"] = set_id
        for row in passages:
            row["judgment_set_id"] = set_id
        _write_jsonl(
            root / "qrels.draft.documents.jsonl",
            sorted(documents, key=lambda row: (row["query_id"], row["document_id"])),
        )
        _write_jsonl(
            root / "qrels.draft.passages.jsonl",
            sorted(
                passages,
                key=lambda row: (row["query_id"], row["document_id"], row["passage_id"]),
            ),
        )
    if include_pool:
        _write_jsonl(
            root / "pools.draft.jsonl",
            sorted(
                _pools(query_rows, document["_id"], corpus_hash),
                key=lambda row: (
                    row["query_id"],
                    row["document_id"],
                    row["passage_id"] or "",
                    row["origin"],
                    row["run_id"] or "",
                ),
            ),
        )
    return {"document": document, "passage": passage, "corpus_hash": corpus_hash}


class JudgmentTestCase(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.tmp = Path(tempfile.mkdtemp(prefix="sdc-judgments-"))
        cls.corpus = cls.tmp / "corpus"
        build_mini(cls.corpus)

    @classmethod
    def tearDownClass(cls) -> None:
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def test_draft_validate_requires_allow_draft(self) -> None:
        # SPEC-0004-R14, R22: a quarantined draft is not benchmark-eligible.
        root = _draft_root(self.tmp, "draft-only")
        _write_smoke_draft(root, corpus_root=self.corpus)
        with self.assertRaises(SdcError) as caught:
            validate_judgment_set(root, self.corpus)
        self.assertEqual(caught.exception.code, "TEST_NOT_ELIGIBLE")
        summary = validate_judgment_set(root, self.corpus, allow_draft=True)
        self.assertEqual(summary["state"], "draft")
        self.assertEqual(summary["queries"], 45)

    def test_allow_draft_is_rejected_outside_the_draft_area(self) -> None:
        # SPEC-0004 sections 4.1 and 4.7: only bench/qrels/sdc/drafts qualifies.
        bad_roots = (
            self.tmp / "drafts" / "x",
            self.tmp / "bench" / "qrels" / "drafts" / "x",
            self.tmp / "bench" / "qrels" / "sdc" / "published",
        )
        for index, bad_root in enumerate(bad_roots):
            with self.subTest(index=index):
                _write_smoke_draft(bad_root, corpus_root=self.corpus)
                with self.assertRaises(SdcError) as caught:
                    validate_judgment_set(bad_root, self.corpus, allow_draft=True)
                self.assertEqual(caught.exception.code, "SCHEMA_INVALID")

        canonical = _draft_root(self.tmp, "canonical")
        _write_smoke_draft(canonical, corpus_root=self.corpus)
        summary = validate_judgment_set(canonical, self.corpus, allow_draft=True)
        self.assertEqual(summary["state"], "draft")

    def test_freeze_split_records_query_hashes_and_smoke_minima(self) -> None:
        # SPEC-0004-R14, R26, section 5.4.
        root = _draft_root(self.tmp, "freeze-smoke")
        _write_smoke_draft(root, corpus_root=self.corpus)
        summary = freeze_split(root)
        self.assertEqual(summary["state"], "split_frozen")
        data = json.loads((root / "judgment-set.json").read_text(encoding="utf-8"))
        self.assertEqual(data["state"], "split_frozen")
        self.assertEqual(data["query_counts"], {"dev": 45, "test": 0})
        self.assertEqual(sorted(data["query_file_sha256"]), ["dev"])
        self.assertEqual(len(data["query_file_sha256"]["dev"]), 64)
        self.assertEqual(data["file_sha256"], {})
        # The recorded digest is over the exact bytes publication will write.
        expected = "".join(
            json.dumps(row, sort_keys=True, separators=(",", ":"), ensure_ascii=False) + "\n"
            for row in sorted(smoke_queries(), key=lambda row: row["_id"])
        ).encode("utf-8")
        self.assertEqual(data["query_file_sha256"]["dev"], hashlib.sha256(expected).hexdigest())
        with self.assertRaises(SdcError):
            freeze_split(root)

    def test_freeze_split_rejects_a_full_set_below_minima(self) -> None:
        # SPEC-0004-R16, R17.
        root = _draft_root(self.tmp, "below-minima")
        rows = full_queries()[:20]
        assignment = split_assignment(rows, "sdc-v1-split-v1")
        for row in rows:
            row["split"] = assignment[row["_id"]]
        _write_json(
            root / "judgment-set.json",
            _manifest(set_id="sdc-v1", state="draft", corpus_hash="0" * 64),
        )
        _write_jsonl(root / "queries.draft.jsonl", sorted(rows, key=lambda row: row["_id"]))
        with self.assertRaises(SdcError) as caught:
            freeze_split(root)
        self.assertIn("minimum", caught.exception.message)

    def test_freeze_split_accepts_full_minima_and_rejects_reassignment(self) -> None:
        # SPEC-0004-R16, R17, section 5.4.
        root = _draft_root(self.tmp, "full-set")
        rows = full_queries()
        _write_json(
            root / "judgment-set.json",
            _manifest(set_id="sdc-v1", state="draft", corpus_hash="0" * 64),
        )
        _write_jsonl(root / "queries.draft.jsonl", sorted(rows, key=lambda row: row["_id"]))
        summary = freeze_split(root)
        self.assertEqual(summary["state"], "split_frozen")
        self.assertEqual(summary["queries"], 600)
        data = json.loads((root / "judgment-set.json").read_text(encoding="utf-8"))
        self.assertEqual(data["query_counts"], {"dev": 300, "test": 300})
        self.assertEqual(sorted(data["query_file_sha256"]), ["dev", "test"])

        other = _draft_root(self.tmp, "reassigned")
        changed = [dict(row) for row in rows]
        changed[0]["split"] = "test" if changed[0]["split"] == "dev" else "dev"
        _write_json(
            other / "judgment-set.json",
            _manifest(set_id="sdc-v1", state="draft", corpus_hash="0" * 64),
        )
        _write_jsonl(other / "queries.draft.jsonl", sorted(changed, key=lambda row: row["_id"]))
        with self.assertRaises(SdcError) as caught:
            freeze_split(other)
        self.assertIn("split", caught.exception.message)

    def test_freeze_split_rejects_pool_rows(self) -> None:
        # SPEC-0004-R16/R23: split freeze precedes any run pool.
        root = _draft_root(self.tmp, "pooled-too-early")
        fixture = _write_smoke_draft(root, corpus_root=self.corpus)
        _write_jsonl(
            root / "pools.draft.jsonl",
            [
                {
                    "query_id": "q-sdc-smoke-v1-000001",
                    "document_id": fixture["document"]["_id"],
                    "passage_id": None,
                    "origin": "run",
                    "run_id": "run-1",
                    "system_id": "baseline",
                    "rank": 1,
                    "corpus_hash": fixture["corpus_hash"],
                }
            ],
        )
        with self.assertRaises(SdcError) as caught:
            freeze_split(root)
        self.assertEqual(caught.exception.code, "TEST_NOT_ELIGIBLE")

    def test_publish_requires_split_frozen(self) -> None:
        root = _draft_root(self.tmp, "publish-draft")
        _write_smoke_draft(root, corpus_root=self.corpus)
        with self.assertRaises(SdcError) as caught:
            publish(root, self.tmp / "out")
        self.assertEqual(caught.exception.code, "TEST_NOT_ELIGIBLE")

    def test_publish_requires_a_predeclared_test_pool_panel(self) -> None:
        # SPEC-0004-R24: test pooling precedes exposure and names its systems.
        root = _draft_root(self.tmp, "panel")
        rows = full_queries()
        _write_json(
            root / "judgment-set.json",
            _manifest(set_id="sdc-v1", state="draft", corpus_hash="0" * 64),
        )
        _write_jsonl(root / "queries.draft.jsonl", sorted(rows, key=lambda row: row["_id"]))
        _write_jsonl(root / "qrels.draft.documents.jsonl", [])
        _write_jsonl(root / "qrels.draft.passages.jsonl", [])
        freeze_split(root)
        with self.assertRaises(SdcError) as caught:
            publish(root, self.tmp / "out-panel")
        self.assertEqual(caught.exception.code, "TEST_NOT_ELIGIBLE")

    def test_publish_refuses_unverified_and_missing_provenance(self) -> None:
        # SPEC-0004-R20-R22.
        root = _draft_root(self.tmp, "publish-provenance")
        _write_smoke_draft(root, corpus_root=self.corpus)
        freeze_split(root)
        qrels_path = root / "qrels.draft.documents.jsonl"
        rows = [json.loads(line) for line in qrels_path.read_text(encoding="utf-8").splitlines()]
        rows[0]["provenance"]["state"] = "draft"
        rows[0]["provenance"]["verified_by"] = []
        _write_jsonl(qrels_path, rows)
        with self.assertRaises(SdcError) as caught:
            publish(root, self.tmp / "out-unverified")
        self.assertIn(caught.exception.code, {"TEST_NOT_ELIGIBLE", "PROVENANCE_INCOMPLETE"})

        root2 = _draft_root(self.tmp, "publish-missing-provenance")
        _write_smoke_draft(root2, corpus_root=self.corpus)
        freeze_split(root2)
        qrels_path2 = root2 / "qrels.draft.documents.jsonl"
        rows2 = [json.loads(line) for line in qrels_path2.read_text(encoding="utf-8").splitlines()]
        del rows2[0]["provenance"]["verified_by"]
        _write_jsonl(qrels_path2, rows2)
        with self.assertRaises(SdcError) as caught:
            publish(root2, self.tmp / "out-missing")
        self.assertEqual(caught.exception.code, "PROVENANCE_INCOMPLETE")

    def test_tool_draft_provenance_requires_a_config_hash(self) -> None:
        # SPEC-0004-R20: tool drafts carry an immutable version and config hash.
        base = {"verified_by": [], "state": "draft", "adjudicated_by": None}
        accepted = {
            "drafted_by": "tool:qrels-drafter@v1",
            "tool_config_sha256": "a" * 64,
            **base,
        }
        _validate_provenance(accepted, file="probe.jsonl")

        missing = {"drafted_by": "tool:qrels-drafter@v1", **base}
        with self.assertRaises(SdcError) as caught:
            _validate_provenance(missing, file="probe.jsonl")
        self.assertEqual(caught.exception.code, "PROVENANCE_INCOMPLETE")

        misplaced = {
            "drafted_by": "human:reviewer-a",
            "tool_config_sha256": "a" * 64,
            **base,
        }
        with self.assertRaises(SdcError) as caught:
            _validate_provenance(misplaced, file="probe.jsonl")
        self.assertEqual(caught.exception.code, "SCHEMA_INVALID")

        llm = {
            "drafted_by": "llm:local-model@rev1",
            "llm_prompt_sha256": "b" * 64,
            **base,
        }
        _validate_provenance(llm, file="probe.jsonl")

    def test_model_reviewer_may_verify_but_not_its_own_draft(self) -> None:
        # SPEC-0004-R20, ADR-0026: an llm: reviewer verifies, never its own draft.
        reviewer = "llm:claude-opus-5-5@claude-opus-5-5"
        tool_draft = {
            "drafted_by": "tool:qrels-drafter@v1",
            "tool_config_sha256": "a" * 64,
            "verified_by": [reviewer],
            "state": "verified",
            "adjudicated_by": None,
        }
        _validate_provenance(tool_draft, file="probe.jsonl")

        other_model_draft = {
            "drafted_by": "llm:qwen3-0.6b@rev1",
            "llm_prompt_sha256": "b" * 64,
            "verified_by": [reviewer],
            "state": "verified",
            "adjudicated_by": None,
        }
        _validate_provenance(other_model_draft, file="probe.jsonl")

        own_draft = {
            "drafted_by": reviewer,
            "llm_prompt_sha256": "b" * 64,
            "verified_by": [reviewer],
            "state": "verified",
            "adjudicated_by": None,
        }
        with self.assertRaises(SdcError) as caught:
            _validate_provenance(own_draft, file="probe.jsonl")
        self.assertEqual(caught.exception.code, "PROVENANCE_INCOMPLETE")

        adjudicated = {
            "drafted_by": "tool:qrels-drafter@v1",
            "tool_config_sha256": "a" * 64,
            "verified_by": [reviewer, "human:reviewer-a"],
            "state": "adjudicated",
            "adjudicated_by": reviewer,
        }
        _validate_provenance(adjudicated, file="probe.jsonl")

        for bad in ("model:claude", "llm:no-revision", "bot:x"):
            with self.assertRaises(SdcError) as caught:
                _validate_provenance({**tool_draft, "verified_by": [bad]}, file="probe.jsonl")
            self.assertEqual(caught.exception.code, "PROVENANCE_INCOMPLETE")

    def test_tool_draft_has_no_grade_authority(self) -> None:
        # SPEC-0004-R20/R21 and section 5.4: a tool grade never publishes.
        root = _draft_root(self.tmp, "tool-authority")
        _write_smoke_draft(root, corpus_root=self.corpus)
        qrels_path = root / "qrels.draft.documents.jsonl"
        rows = [json.loads(line) for line in qrels_path.read_text(encoding="utf-8").splitlines()]
        rows[0]["provenance"] = {
            "drafted_by": "tool:qrels-drafter@v1",
            "tool_config_sha256": "c" * 64,
            "verified_by": [],
            "state": "draft",
            "adjudicated_by": None,
        }
        _write_jsonl(qrels_path, rows)

        summary = validate_judgment_set(root, self.corpus, allow_draft=True)
        self.assertEqual(summary["state"], "draft")
        freeze_split(root)
        with self.assertRaises(SdcError) as caught:
            publish(root, self.tmp / "out-tool-authority")
        self.assertIn(caught.exception.code, {"TEST_NOT_ELIGIBLE", "PROVENANCE_INCOMPLETE"})

    def test_tool_draft_is_limited_to_template_faithful_categories(self) -> None:
        # SPEC-0004-R20 and section 4.6: a tool never drafts a semantic
        # paraphrase or a pt<->en pair; those need human: or llm: provenance.
        tool = {
            "drafted_by": "tool:qrels-drafter@v1",
            "tool_config_sha256": "d" * 64,
            "verified_by": [],
            "state": "draft",
            "adjudicated_by": None,
        }
        queries = {row["_id"]: row for row in smoke_queries()}

        def draft(name: str, file: str, chosen: Any) -> Path:
            root = _draft_root(self.tmp, name)
            _write_smoke_draft(root, corpus_root=self.corpus)
            path = root / file
            rows = [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]
            for row in rows:
                query = queries[row["query_id"] if "query_id" in row else row["_id"]]
                if chosen(query):
                    row["provenance"] = dict(tool)
            _write_jsonl(path, rows)
            return root

        faithful = draft(
            "tool-faithful",
            "queries.draft.jsonl",
            lambda q: q["category"] not in ("conceptual", "exploratory", "cross_language")
            and q["language_slice"] != "cross_lingual",
        )
        validate_judgment_set(faithful, self.corpus, allow_draft=True)

        rejected = {
            "tool-conceptual-query": (
                "queries.draft.jsonl",
                lambda q: q["category"] == "conceptual",
            ),
            "tool-cross-lingual-slice": (
                "queries.draft.jsonl",
                lambda q: q["category"] == "known_item" and q["language_slice"] == "cross_lingual",
            ),
            "tool-exploratory-qrel": (
                "qrels.draft.documents.jsonl",
                lambda q: q["category"] == "exploratory",
            ),
            "tool-cross-language-passage": (
                "qrels.draft.passages.jsonl",
                lambda q: q["category"] == "cross_language",
            ),
        }
        for name, (file, chosen) in rejected.items():
            with self.subTest(name):
                root = draft(name, file, chosen)
                with self.assertRaises(SdcError) as caught:
                    validate_judgment_set(root, self.corpus, allow_draft=True)
                self.assertEqual(caught.exception.code, "SCHEMA_INVALID")
                self.assertEqual(caught.exception.field, "drafted_by")

    def test_publish_refuses_an_existing_output_and_is_atomic(self) -> None:
        # SPEC-0004-R14, section 4.1.
        root = _draft_root(self.tmp, "publish-once")
        fixture = _write_smoke_draft(root, corpus_root=self.corpus)
        freeze_split(root)
        _write_jsonl(
            root / "pools.draft.jsonl",
            _pools(smoke_queries(), fixture["document"]["_id"], fixture["corpus_hash"]),
        )
        output = self.tmp / "published" / "sdc-smoke-v1"
        digest = publish(root, output)
        self.assertEqual(len(digest), 64)
        self.assertEqual(manifest_like(output)["state"], "frozen")
        with self.assertRaises(SdcError) as caught:
            publish(root, output)
        self.assertEqual(caught.exception.code, "OUTPUT_EXISTS")

    def test_publish_rejects_a_query_edit_after_freeze(self) -> None:
        # SPEC-0004-R23: frozen query membership and split assignment are immutable.
        root = _draft_root(self.tmp, "publish-frozen-query")
        _write_smoke_draft(root, corpus_root=self.corpus)
        freeze_split(root)
        path = root / "queries.draft.jsonl"
        rows = [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]
        rows[0]["text"] = "reworded after freeze"
        _write_jsonl(path, rows)
        with self.assertRaises(SdcError) as caught:
            publish(root, self.tmp / "out-edited")
        self.assertEqual(caught.exception.code, "SCHEMA_INVALID")

    def test_publish_omits_rejected_records(self) -> None:
        # SPEC-0004-R22: rejected records remain quarantined and are never published.
        root = _draft_root(self.tmp, "publish-rejected")
        _write_smoke_draft(root, corpus_root=self.corpus)
        freeze_split(root)
        path = root / "qrels.draft.documents.jsonl"
        rows = [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]
        rejected = dict(rows[0])
        rejected["provenance"] = {
            "drafted_by": "human:reviewer-a",
            "verified_by": [],
            "state": "rejected",
            "adjudicated_by": None,
        }
        rows[0] = rejected
        _write_jsonl(path, rows)
        output = self.tmp / "published" / "rejected"
        publish(root, output)
        published = [
            json.loads(line)
            for line in (output / "qrels.dev.documents.jsonl").read_text(encoding="utf-8").splitlines()
        ]
        self.assertNotIn(rejected["query_id"], {row["query_id"] for row in published})
        self.assertEqual(len(published), len(smoke_queries()) - 1)

    def test_publish_refuses_incomplete_pool_coverage(self) -> None:
        # SPEC-0004-R24, section 5.6.
        root = _draft_root(self.tmp, "pool-incomplete")
        fixture = _write_smoke_draft(root, corpus_root=self.corpus, include_pool=False)
        freeze_split(root)
        _write_jsonl(
            root / "pools.draft.jsonl",
            [
                {
                    "query_id": "q-sdc-smoke-v1-000001",
                    "document_id": fixture["document"]["_id"],
                    "passage_id": fixture["passage"]["_id"],
                    "origin": "run",
                    "run_id": "run-1",
                    "system_id": "baseline",
                    "rank": 1,
                    "corpus_hash": fixture["corpus_hash"],
                }
            ],
        )
        path = root / "qrels.draft.passages.jsonl"
        rows = [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]
        rows = [row for row in rows if row["query_id"] != "q-sdc-smoke-v1-000001"]
        _write_jsonl(path, rows)
        document_path = root / "qrels.draft.documents.jsonl"
        document_rows = [
            json.loads(line)
            for line in document_path.read_text(encoding="utf-8").splitlines()
        ]
        for row in document_rows:
            if row["query_id"] == "q-sdc-smoke-v1-000001":
                row["grade"] = 1
                row["evidence_passage_ids"] = []
        _write_jsonl(document_path, document_rows)
        with self.assertRaises(SdcError) as caught:
            publish(root, self.tmp / "out-pool")
        self.assertEqual(caught.exception.code, "POOL_INCOMPLETE")

    def test_validate_frozen_checks_corpus_target_hashes(self) -> None:
        # SPEC-0004-R19, R25.
        root = _draft_root(self.tmp, "frozen-validate")
        _write_smoke_draft(root, corpus_root=self.corpus)
        freeze_split(root)
        output = self.tmp / "published" / "frozen"
        publish(root, output)
        summary = validate_judgment_set(output, self.corpus)
        self.assertEqual(summary["state"], "frozen")
        self.assertEqual(summary["queries"], 45)
        path = output / "qrels.dev.passages.jsonl"
        rows = [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]
        rows[0]["passage_text_sha256"] = "f" * 64
        _write_jsonl(path, rows)
        refresh_frozen_file_hashes(output)
        with self.assertRaises(SdcError) as caught:
            validate_judgment_set(output, self.corpus)
        self.assertEqual(caught.exception.code, "QREL_TARGET_STALE")

    def test_frozen_set_rejects_draft_and_rejected_records(self) -> None:
        # SPEC-0004-R22: no unverified item is benchmark-eligible.
        root = _draft_root(self.tmp, "frozen-draft")
        _write_smoke_draft(root, corpus_root=self.corpus)
        freeze_split(root)
        output = self.tmp / "published" / "frozen-draft"
        publish(root, output)
        path = output / "qrels.dev.documents.jsonl"
        rows = [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]
        rows[0]["provenance"]["state"] = "draft"
        rows[0]["provenance"]["verified_by"] = []
        _write_jsonl(path, rows)
        refresh_frozen_file_hashes(output)
        with self.assertRaises(SdcError) as caught:
            validate_judgment_set(output, self.corpus)
        self.assertIn(caught.exception.code, {"TEST_NOT_ELIGIBLE", "PROVENANCE_INCOMPLETE"})

    def test_malformed_inputs_are_typed_and_location_bearing(self) -> None:
        # SPEC-0004-R13/R14: no panic, stable code, relative file and line.
        root = _draft_root(self.tmp, "malformed")
        _write_smoke_draft(root, corpus_root=self.corpus)
        (root / "queries.draft.jsonl").write_bytes(b"\xff\n")
        with self.assertRaises(SdcError) as caught:
            validate_judgment_set(root, self.corpus, allow_draft=True)
        self.assertEqual(caught.exception.code, "SCHEMA_INVALID")
        self.assertEqual(caught.exception.file, "queries.draft.jsonl")
        self.assertNotIn(str(root), caught.exception.file or "")

    def test_malformed_grades_ids_and_spans(self) -> None:
        cases = {
            "bool-grade": lambda rows: rows[0].__setitem__("grade", True),
            "float-grade": lambda rows: rows[0].__setitem__("grade", 2.0),
            "bad-span": lambda rows: rows[0].__setitem__(
                "evidence_spans", [{"start_utf8": 10, "end_utf8": 5}]
            ),
            "duplicate-query": lambda rows: rows[1].__setitem__(
                "query_id", rows[0]["query_id"]
            ),
            "missing-order-key": lambda rows: rows[0].pop("query_id"),
        }
        for name, mutate in cases.items():
            with self.subTest(name=name):
                root = _draft_root(self.tmp, f"malformed-{name}")
                _write_smoke_draft(root, corpus_root=self.corpus)
                path = root / "qrels.draft.passages.jsonl"
                rows = [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]
                mutate(rows)
                _write_jsonl(path, rows)
                with self.assertRaises(SdcError) as caught:
                    validate_judgment_set(root, self.corpus, allow_draft=True)
                self.assertIn(caught.exception.code, {"SCHEMA_INVALID", "QREL_TARGET_STALE"})
                self.assertIsNotNone(caught.exception.file)

    def test_duplicate_query_ids_are_rejected(self) -> None:
        root = _draft_root(self.tmp, "duplicate-ids")
        rows = smoke_queries()
        rows[1]["_id"] = rows[0]["_id"]
        _write_smoke_draft(root, corpus_root=self.corpus, queries=rows)
        with self.assertRaises(SdcError) as caught:
            validate_judgment_set(root, self.corpus, allow_draft=True)
        self.assertEqual(caught.exception.code, "SCHEMA_INVALID")

    def _assert_refused(self, root: Path, *, file: str, field: str) -> None:
        with self.assertRaises(SdcError) as caught:
            validate_judgment_set(root, self.corpus, allow_draft=True)
        self.assertEqual(
            (caught.exception.code, caught.exception.file, caught.exception.field),
            ("SCHEMA_INVALID", file, field),
        )

    def test_query_schema_accepts_all_nine_categories(self) -> None:
        # SPEC-0004-R15: the nine values of section 4.5, and no other.
        root = _draft_root(self.tmp, "nine-categories")
        _write_smoke_draft(root, corpus_root=self.corpus)
        path = root / "queries.draft.jsonl"
        rows = _read_jsonl(path)
        self.assertEqual({row["category"] for row in rows}, set(CATEGORIES))
        validate_judgment_set(root, self.corpus, allow_draft=True)

        rows[0]["category"] = "navigational"
        _write_jsonl(path, rows)
        self._assert_refused(root, file=path.name, field="category")

    def test_mixed_metadata_queries_have_structured_filters(self) -> None:
        # SPEC-0004-R15: a filter that is only in the text of a query is not one.
        root = _draft_root(self.tmp, "mixed-filters")
        _write_smoke_draft(root, corpus_root=self.corpus)
        path = root / "queries.draft.jsonl"
        rows = _read_jsonl(path)
        mixed = next(row for row in rows if row["category"] == "mixed_semantic_metadata")
        for name, filters in {
            "none": None,
            "empty": {},
            "prose": "only PDF files",
            "unknown-key": {"author": "someone"},
        }.items():
            with self.subTest(name):
                mixed["filters"] = filters
                _write_jsonl(path, rows)
                self._assert_refused(root, file=path.name, field="filters")

    def test_odd_split_stratum_is_rejected_before_freeze(self) -> None:
        # SPEC-0004-R16: every minimum stays met, so only the odd stratum can
        # refuse the set.
        root = _draft_root(self.tmp, "odd-stratum")
        rows = full_queries()
        rows.append(dict(rows[0], _id="q-sdc-v1-000601"))
        _write_json(
            root / "judgment-set.json",
            _manifest(set_id="sdc-v1", state="draft", corpus_hash="0" * 64),
        )
        _write_jsonl(root / "queries.draft.jsonl", sorted(rows, key=lambda row: row["_id"]))
        with self.assertRaises(SdcError) as caught:
            freeze_split(root)
        self.assertEqual(caught.exception.code, "SCHEMA_INVALID")
        self.assertIn("odd number", caught.exception.message)
        self.assertEqual(manifest_like(root)["state"], "draft")

    def test_split_assignment_is_stratified_deterministic_and_predates_pools(self) -> None:
        # SPEC-0004-R16, section 5.4. A swap keeps every count, so only the
        # assignment itself can refuse it.
        rows = full_queries()

        def draft(name: str, queries: list[dict[str, Any]], seed: str | None = None) -> Path:
            root = _draft_root(self.tmp, name)
            _write_json(
                root / "judgment-set.json",
                _manifest(set_id="sdc-v1", state="draft", corpus_hash=POOL_HASH, split_seed=seed),
            )
            _write_jsonl(root / "queries.draft.jsonl", sorted(queries, key=lambda row: row["_id"]))
            return root

        def assert_not_assigned(root: Path) -> None:
            with self.assertRaises(SdcError) as caught:
                freeze_split(root)
            self.assertIn("frozen assignment", caught.exception.message)

        def stratum(row: dict[str, Any]) -> tuple[str, str, str]:
            return (row["category"], row["language_slice"], row["configuration"])

        first = rows[0]
        second = next(
            row
            for row in rows
            if stratum(row) == stratum(first) and row["split"] != first["split"]
        )
        swapped = [dict(row) for row in rows]
        swapped[0]["split"] = second["split"]
        swapped[rows.index(second)]["split"] = first["split"]
        assert_not_assigned(draft("split-swapped", swapped))
        assert_not_assigned(draft("split-other-seed", rows, seed="another-seed"))

        root = draft("split-pooled", rows)
        _write_jsonl(
            root / "pools.draft.jsonl",
            [_pool_row(first["_id"], "doc-a", run_id="run-1", system_id="s", rank=1)],
        )
        with self.assertRaises(SdcError) as caught:
            freeze_split(root)
        self.assertEqual(
            (caught.exception.code, caught.exception.file),
            ("TEST_NOT_ELIGIBLE", "pools.draft.jsonl"),
        )

        self.assertEqual(freeze_split(draft("split-as-assigned", rows))["state"], "split_frozen")

    def test_document_qrels_validate_grades_and_references(self) -> None:
        # SPEC-0004-R18.
        root = _draft_root(self.tmp, "document-qrels")
        _write_smoke_draft(root, corpus_root=self.corpus)
        path = root / "qrels.draft.documents.jsonl"
        good = _read_jsonl(path)

        rows = [dict(row) for row in good]
        rows[0].update(grade=0, evidence_passage_ids=[])
        rows[1].update(grade=1, evidence_passage_ids=[])
        rows[2].update(grade=2)
        _write_jsonl(path, rows)
        validate_judgment_set(root, self.corpus, allow_draft=True)

        other_passage = next(
            row["_id"]
            for row in sidecar_rows(self.corpus, "passages.jsonl")
            if row["document_id"] != good[0]["document_id"]
        )
        # The last row takes the unknown query, so the rows stay sorted.
        cases: list[tuple[str, int, dict[str, Any], str]] = [
            ("grade-above", 0, {"grade": 4}, "grade"),
            ("grade-below", 0, {"grade": -1}, "grade"),
            ("grade-boolean", 0, {"grade": True}, "grade"),
            ("grade-float", 0, {"grade": 2.0}, "grade"),
            ("unknown-query", -1, {"query_id": "q-unknown"}, "query_id"),
            ("unknown-document", 0, {"document_id": "doc-unknown"}, "document_id"),
            (
                "unknown-evidence",
                0,
                {"evidence_passage_ids": [good[0]["document_id"] + ":p:none"]},
                "evidence_passage_ids",
            ),
            (
                "evidence-of-another-document",
                0,
                {"evidence_passage_ids": [other_passage]},
                "evidence_passage_ids",
            ),
            ("zero-with-evidence", 0, {"grade": 0}, "evidence_passage_ids"),
            ("two-without-evidence", 0, {"grade": 2, "evidence_passage_ids": []}, "evidence_passage_ids"),
        ]
        for name, index, change, field in cases:
            with self.subTest(name):
                rows = [dict(row) for row in good]
                rows[index].update(change)
                _write_jsonl(path, rows)
                self._assert_refused(root, file=path.name, field=field)

        with self.subTest("evidence-judged-zero"):
            _write_jsonl(path, good)
            passage_path = root / "qrels.draft.passages.jsonl"
            passages = _read_jsonl(passage_path)
            passages[0]["grade"] = 0
            _write_jsonl(passage_path, passages)
            self._assert_refused(root, file=path.name, field="evidence_passage_ids")

    def test_known_item_duplicates_and_multiple_relevant_docs_are_representable(self) -> None:
        # SPEC-0004-R18: a copy of a known item and several documents of one
        # exploratory question are all published, each with its grade.
        root = _draft_root(self.tmp, "many-relevant")
        fixture = _write_smoke_draft(root, corpus_root=self.corpus)
        corpus = corpus_rows(self.corpus)
        first_passage: dict[str, dict[str, Any]] = {}
        for row in sidecar_rows(self.corpus, "passages.jsonl"):
            first_passage.setdefault(row["document_id"], row)
        cluster = next(
            row
            for row in sidecar_rows(self.corpus, "duplicate-clusters.jsonl")
            if row["kind"] == "exact_byte"
        )
        target, copy = cluster["member_document_ids"][:2]
        others = [
            document_id
            for document_id in sorted(first_passage)
            if document_id not in (fixture["document"]["_id"], target, copy)
        ][:2]
        queries = smoke_queries()
        known = next(row for row in queries if row["category"] == "known_item")
        exploratory = next(row for row in queries if row["category"] == "exploratory")
        extra = {
            known["_id"]: (known, {target: 3, copy: 3}),
            exploratory["_id"]: (exploratory, {others[0]: 3, others[1]: 2}),
        }

        document_path = root / "qrels.draft.documents.jsonl"
        passage_path = root / "qrels.draft.passages.jsonl"
        documents = _read_jsonl(document_path)
        passages = _read_jsonl(passage_path)
        for query, grades in extra.values():
            for document_id, grade in grades.items():
                # The first judgment of every query is already there.
                if document_id == fixture["document"]["_id"]:
                    continue
                more_documents, more_passages = _qrels(
                    [query], corpus[document_id], first_passage[document_id]
                )
                more_documents[0].update(grade=grade, judgment_set_id="sdc-smoke-v1")
                more_passages[0].update(grade=grade, judgment_set_id="sdc-smoke-v1")
                documents += more_documents
                passages += more_passages
        _write_jsonl(
            document_path,
            sorted(documents, key=lambda row: (row["query_id"], row["document_id"])),
        )
        _write_jsonl(
            passage_path,
            sorted(
                passages,
                key=lambda row: (row["query_id"], row["document_id"], row["passage_id"]),
            ),
        )

        freeze_split(root)
        output = self.tmp / "published" / "many-relevant"
        publish(root, output)
        validate_judgment_set(output, self.corpus)
        published = _read_jsonl(output / "qrels.dev.documents.jsonl")
        for query_id, (_, grades) in extra.items():
            expected = {fixture["document"]["_id"]: 3, **grades}
            self.assertEqual(
                {
                    row["document_id"]: row["grade"]
                    for row in published
                    if row["query_id"] == query_id
                },
                expected,
            )

    def test_passage_qrels_validate_grades_and_target_hashes(self) -> None:
        # SPEC-0004-R19, R25.
        root = _draft_root(self.tmp, "passage-qrels")
        _write_smoke_draft(root, corpus_root=self.corpus)
        path = root / "qrels.draft.passages.jsonl"
        good = _read_jsonl(path)
        documents_path = root / "qrels.draft.documents.jsonl"
        documents = _read_jsonl(documents_path)

        documents[0].update(grade=0, evidence_passage_ids=[])
        _write_jsonl(documents_path, documents)
        for grade in (0, 1, 2, 3):
            rows = [dict(row) for row in good]
            rows[0]["grade"] = grade
            _write_jsonl(path, rows)
            validate_judgment_set(root, self.corpus, allow_draft=True)

        for name, change, field in (
            ("grade-above", {"grade": 4}, "grade"),
            ("grade-below", {"grade": -1}, "grade"),
            ("grade-boolean", {"grade": True}, "grade"),
            ("grade-float", {"grade": 2.0}, "grade"),
            ("unknown-passage", {"passage_id": good[0]["document_id"] + ":p:none"}, "passage_id"),
            ("passage-of-no-document", {"passage_id": "doc-unknown:p:b-0001"}, "passage_id"),
            ("malformed-hash", {"passage_text_sha256": "abc"}, "passage_text_sha256"),
        ):
            with self.subTest(name):
                rows = [dict(row) for row in good]
                rows[0].update(change)
                _write_jsonl(path, rows)
                self._assert_refused(root, file=path.name, field=field)

        rows = [dict(row) for row in good]
        rows[0]["passage_text_sha256"] = "f" * 64
        _write_jsonl(path, rows)
        with self.assertRaises(SdcError) as caught:
            validate_judgment_set(root, self.corpus, allow_draft=True)
        self.assertEqual(caught.exception.code, "QREL_TARGET_STALE")

    def test_snippet_spans_are_ordered_in_bounds_and_exact(self) -> None:
        # SPEC-0004-R19: UTF-8 byte offsets into the text of the passage.
        root = _draft_root(self.tmp, "snippet-spans")
        _write_smoke_draft(root, corpus_root=self.corpus)
        passage = next(
            row
            for row in sidecar_rows(self.corpus, "passages.jsonl")
            if not row["text"].isascii() and row["text"][0].isascii()
        )
        text = passage["text"]
        wide = next(index for index, char in enumerate(text) if not char.isascii())
        start = len(text[:wide].encode("utf-8"))
        end = start + len(text[wide].encode("utf-8"))
        length = len(text.encode("utf-8"))

        path = root / "qrels.draft.passages.jsonl"
        passages = _read_jsonl(path)
        documents_path = root / "qrels.draft.documents.jsonl"
        documents = _read_jsonl(documents_path)
        more_documents, more_passages = _qrels(
            [smoke_queries()[0]], corpus_rows(self.corpus)[passage["document_id"]], passage
        )
        documents[0] = dict(more_documents[0], judgment_set_id="sdc-smoke-v1")
        passages[0] = dict(more_passages[0], judgment_set_id="sdc-smoke-v1")
        _write_jsonl(documents_path, documents)

        def spans(*pairs: tuple[Any, Any]) -> None:
            passages[0]["evidence_spans"] = [
                {"start_utf8": first, "end_utf8": last} for first, last in pairs
            ]
            _write_jsonl(path, passages)

        spans((0, start), (start, end), (end, length))
        validate_judgment_set(root, self.corpus, allow_draft=True)
        for name, pairs in {
            "out-of-order": ((start, end), (0, start)),
            "overlapping": ((0, end), (start, length)),
            "empty": ((start, start),),
            "reversed": ((end, start),),
            "negative": ((-1, start),),
            "boolean": ((0, True),),
            "past-the-end": ((0, length + 1),),
            "splits-a-character": ((0, start + 1),),
        }.items():
            with self.subTest(name):
                spans(*pairs)
                self._assert_refused(root, file=path.name, field="evidence_spans")

    def test_provenance_is_complete_for_human_llm_and_tool_drafts(self) -> None:
        # SPEC-0004-R20: each kind of draft, and each kind of record.
        verified = {
            "verified_by": ["human:reviewer-b"],
            "state": "verified",
            "adjudicated_by": None,
        }
        drafts = {
            "human": {"drafted_by": "human:reviewer-a", **verified},
            "llm": {"drafted_by": "llm:local-model@rev1", "llm_prompt_sha256": "b" * 64, **verified},
            "tool": {"drafted_by": "tool:qrels-drafter@v1", "tool_config_sha256": "a" * 64, **verified},
        }
        for kind, record in drafts.items():
            _validate_provenance(record, file="probe.jsonl")
            for field in record:
                with self.subTest(kind=kind, without=field):
                    partial = {key: value for key, value in record.items() if key != field}
                    with self.assertRaises(SdcError) as caught:
                        _validate_provenance(partial, file="probe.jsonl")
                    self.assertEqual(caught.exception.code, "PROVENANCE_INCOMPLETE")
        for drafted_by in ("", "reviewer-a", "llm:no-revision", "tool:no-version"):
            with self.subTest(drafted_by=drafted_by):
                with self.assertRaises(SdcError) as caught:
                    _validate_provenance(
                        {**drafts["human"], "drafted_by": drafted_by}, file="probe.jsonl"
                    )
                self.assertEqual(caught.exception.code, "PROVENANCE_INCOMPLETE")

        for name in (
            "queries.draft.jsonl",
            "qrels.draft.documents.jsonl",
            "qrels.draft.passages.jsonl",
        ):
            with self.subTest(name):
                root = _draft_root(self.tmp, f"unsigned-{name.removesuffix('.jsonl')}")
                _write_smoke_draft(root, corpus_root=self.corpus)
                rows = _read_jsonl(root / name)
                del rows[0]["provenance"]["drafted_by"]
                _write_jsonl(root / name, rows)
                with self.assertRaises(SdcError) as caught:
                    validate_judgment_set(root, self.corpus, allow_draft=True)
                self.assertEqual(
                    (caught.exception.code, caught.exception.file),
                    ("PROVENANCE_INCOMPLETE", name),
                )

    def test_adjudication_requires_two_distinct_reviewers_and_an_adjudicator(self) -> None:
        # SPEC-0004-R20, ADR-0026.
        first, second = "human:reviewer-a", "llm:claude-opus-5-5@claude-opus-5-5"
        record = {
            "drafted_by": "human:reviewer-a",
            "verified_by": [first, second],
            "state": "adjudicated",
            "adjudicated_by": second,
        }
        _validate_provenance(record, file="probe.jsonl")
        for name, change in {
            "one-reviewer": {"verified_by": [second]},
            "one-reviewer-twice": {"verified_by": [second, second]},
            "no-adjudicator": {"adjudicated_by": None},
            "adjudicator-took-no-part": {"adjudicated_by": "human:reviewer-c"},
            "adjudicator-without-adjudication": {"state": "verified"},
        }.items():
            with self.subTest(name):
                with self.assertRaises(SdcError) as caught:
                    _validate_provenance({**record, **change}, file="probe.jsonl")
                self.assertEqual(caught.exception.code, "PROVENANCE_INCOMPLETE")

    def test_llm_draft_cannot_be_promoted_without_verification(self) -> None:
        # SPEC-0004-R21, R22: the query intent and every grade.
        unverified = {
            "drafted_by": "llm:local-model@rev1",
            "llm_prompt_sha256": "b" * 64,
            "verified_by": [],
            "state": "draft",
            "adjudicated_by": None,
        }
        verified = {
            **unverified,
            "verified_by": ["llm:claude-opus-5-5@claude-opus-5-5"],
            "state": "verified",
        }
        for name in (
            "queries.draft.jsonl",
            "qrels.draft.documents.jsonl",
            "qrels.draft.passages.jsonl",
        ):
            with self.subTest(name):
                stem = name.removesuffix(".jsonl")
                root = _draft_root(self.tmp, f"llm-{stem}")
                _write_smoke_draft(root, corpus_root=self.corpus)
                rows = _read_jsonl(root / name)
                output = self.tmp / "published" / f"llm-{stem}"

                rows[0]["provenance"] = unverified
                _write_jsonl(root / name, rows)
                with self.assertRaises(SdcError) as caught:
                    # A query is refused at the freeze, a grade at publication.
                    freeze_split(root)
                    publish(root, output)
                self.assertEqual(caught.exception.code, "TEST_NOT_ELIGIBLE")
                self.assertEqual(caught.exception.file, name)
                self.assertFalse(output.exists())

                rows[0]["provenance"] = verified
                _write_jsonl(root / name, rows)
                if manifest_like(root)["state"] == "draft":
                    freeze_split(root)
                publish(root, output)

    def test_unverified_item_never_enters_test(self) -> None:
        # SPEC-0004-R22: a query or a grade of the test split is verified or it
        # is not published.
        document = {"_id": "doc-a", "metadata": {"text_sha256": "0" * 64}}
        passage = {"_id": "doc-a:p:1", "text_sha256": "1" * 64}
        unverified = {
            "drafted_by": "human:reviewer-a",
            "verified_by": [],
            "state": "draft",
            "adjudicated_by": None,
        }

        def draft(name: str, queries: list[dict[str, Any]]) -> Path:
            root = _draft_root(self.tmp, name)
            _write_json(
                root / "judgment-set.json",
                _manifest(
                    set_id="sdc-v1",
                    state="draft",
                    corpus_hash=POOL_HASH,
                    test_pool_system_ids=["b0-poc-cpu"],
                ),
            )
            _write_jsonl(root / "queries.draft.jsonl", sorted(queries, key=lambda row: row["_id"]))
            return root

        queries = full_queries()
        next(row for row in queries if row["split"] == "test")["provenance"] = unverified
        with self.assertRaises(SdcError) as caught:
            freeze_split(draft("test-query", queries))
        self.assertEqual(caught.exception.code, "TEST_NOT_ELIGIBLE")

        queries = full_queries()
        test_query = next(row for row in queries if row["split"] == "test")
        root = draft("test-grades", queries)
        documents, passages = _qrels([test_query], document, passage)
        documents[0]["judgment_set_id"] = passages[0]["judgment_set_id"] = "sdc-v1"
        _write_jsonl(root / "qrels.draft.documents.jsonl", documents)
        _write_jsonl(root / "qrels.draft.passages.jsonl", passages)
        freeze_split(root)
        output = self.tmp / "published" / "test-grades"
        for name, rows in (
            ("qrels.draft.documents.jsonl", documents),
            ("qrels.draft.passages.jsonl", passages),
        ):
            with self.subTest(name):
                _write_jsonl(root / name, [dict(rows[0], provenance=unverified)])
                with self.assertRaises(SdcError) as caught:
                    publish(root, output)
                self.assertEqual(
                    (caught.exception.code, caught.exception.file),
                    ("TEST_NOT_ELIGIBLE", name),
                )
                self.assertFalse(output.exists())
                _write_jsonl(root / name, rows)

        rejected = dict(unverified, state="rejected")
        _write_jsonl(root / "qrels.draft.documents.jsonl", [dict(documents[0], provenance=rejected)])
        _write_jsonl(root / "qrels.draft.passages.jsonl", [dict(passages[0], provenance=rejected)])
        publish(root, output)
        self.assertEqual(_read_jsonl(output / "qrels.test.documents.jsonl"), [])
        self.assertEqual(_read_jsonl(output / "qrels.test.passages.jsonl"), [])

    def test_changed_target_text_invalidates_qrel(self) -> None:
        # SPEC-0004-R25: the judgment is as it was; the text under it is not.
        root = _draft_root(self.tmp, "changed-target")
        fixture = _write_smoke_draft(root, corpus_root=self.corpus)
        for name, target, field in (
            ("corpus.jsonl", fixture["document"]["_id"], "document_text_sha256"),
            ("passages.jsonl", fixture["passage"]["_id"], "passage_text_sha256"),
        ):
            with self.subTest(name):
                changed = self.tmp / f"changed-{field}"
                shutil.copytree(self.corpus, changed)
                rows = _read_jsonl(changed / name)
                row = next(row for row in rows if row["_id"] == target)
                row["text"] += " changed"
                digest = hashlib.sha256(row["text"].encode("utf-8")).hexdigest()
                if name == "corpus.jsonl":
                    row["metadata"]["text_sha256"] = digest
                else:
                    row["text_sha256"] = digest
                _write_jsonl(changed / name, rows)
                data = manifest_like(root)
                data["compatible_corpus_hashes"] = [refresh_manifest(changed)["corpus_hash"]]
                _write_json(root / "judgment-set.json", data)

                with self.assertRaises(SdcError) as caught:
                    validate_judgment_set(root, changed, allow_draft=True)
                self.assertEqual(
                    (caught.exception.code, caught.exception.field),
                    ("QREL_TARGET_STALE", field),
                )

    def test_code_queries_require_code_enabled_configuration(self) -> None:
        # SPEC-0004-R12: the default root has no source code to find.
        root = _draft_root(self.tmp, "code-configuration")
        _write_smoke_draft(root, corpus_root=self.corpus)
        path = root / "queries.draft.jsonl"
        rows = _read_jsonl(path)
        code = next(row for row in rows if row["category"] == "code_search")
        self.assertEqual(code["configuration"], "code_enabled")
        validate_judgment_set(root, self.corpus, allow_draft=True)

        code["configuration"] = "default"
        _write_jsonl(path, rows)
        self._assert_refused(root, file=path.name, field="configuration")


def manifest_like(root: Path) -> dict[str, Any]:
    return json.loads((root / "judgment-set.json").read_text(encoding="utf-8"))


def refresh_frozen_file_hashes(root: Path) -> None:
    """Recompute file_sha256 after a test deliberately tampers with a frozen set."""

    data = manifest_like(root)
    data["file_sha256"] = {
        name: hashlib.sha256((root / name).read_bytes()).hexdigest()
        for name in data["file_sha256"]
    }
    _write_json(root / "judgment-set.json", data)


class PublishedSmokeTests(unittest.TestCase):
    """SPEC-0004-R26: the committed ``sdc-smoke-v1`` set."""

    root = REPO_ROOT / "bench" / "qrels" / "sdc" / "sdc-smoke-v1"

    def test_smoke_queries_cover_every_category_five_times(self) -> None:
        # SPEC-0004-R26: five verified dev queries per category, each with
        # document and passage judgments. The validator checks that every
        # record is verified and that the files are the published ones.
        validate_judgment_set(self.root, SMOKE_DIR)
        judged = [
            {row["query_id"] for row in _read_jsonl(self.root / f"qrels.dev.{unit}.jsonl")}
            for unit in ("documents", "passages")
        ]
        counts = Counter(
            query["category"]
            for query in _read_jsonl(self.root / "queries.dev.jsonl")
            if all(query["_id"] in ids for ids in judged)
        )
        for category in CATEGORIES:
            self.assertGreaterEqual(counts[category], 5, category)

    def test_smoke_has_no_test_split(self) -> None:
        # SPEC-0004-R26.
        self.assertEqual([path.name for path in self.root.iterdir() if ".test." in path.name], [])
        data = manifest_like(self.root)
        self.assertEqual(data["query_counts"]["test"], 0)
        self.assertNotIn("test", data["query_file_sha256"])
        self.assertEqual([name for name in data["file_sha256"] if ".test." in name], [])
        self.assertEqual(data["test_exposure"], "not-applicable")
        queries = _read_jsonl(self.root / "queries.dev.jsonl")
        self.assertEqual({query["split"] for query in queries}, {"dev"})


class CommandTests(unittest.TestCase):
    """End-to-end CLI tests for the three judgment commands (R14)."""

    @classmethod
    def setUpClass(cls) -> None:
        cls.tmp = Path(tempfile.mkdtemp(prefix="sdc-judgment-cli-"))
        cls.corpus = cls.tmp / "corpus"
        build_mini(cls.corpus)

    @classmethod
    def tearDownClass(cls) -> None:
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def _run(self, *args: str, pythonpath: str | None = None) -> subprocess.CompletedProcess[str]:
        env = dict(os.environ)
        env["PYTHONPATH"] = pythonpath or str(TOOL_ROOT)
        return subprocess.run(
            [sys.executable, "-m", "sdc_generator", *args],
            capture_output=True,
            text=True,
            env=env,
            timeout=300,
        )

    def test_judgment_command_smoke(self) -> None:
        # SPEC-0004-R14 command smoke tests.
        root = _draft_root(self.tmp, "cli")
        _write_smoke_draft(root, corpus_root=self.corpus)
        validate = self._run(
            "judgments", "validate", "--set", str(root),
            "--corpus", str(self.corpus), "--allow-draft",
        )
        self.assertEqual(validate.returncode, 0, validate.stderr)
        freeze = self._run("judgments", "freeze-split", "--draft", str(root))
        self.assertEqual(freeze.returncode, 0, freeze.stderr)
        output = self.tmp / "published" / "cli"
        publish = self._run(
            "judgments", "publish", "--draft", str(root), "--output", str(output)
        )
        self.assertEqual(publish.returncode, 0, publish.stderr)
        self.assertEqual(len(publish.stdout.strip()), 64)
        frozen = self._run(
            "judgments", "validate", "--set", str(output), "--corpus", str(self.corpus)
        )
        self.assertEqual(frozen.returncode, 0, frozen.stderr)

    def test_build_verify_and_judgment_validation_never_access_network(self) -> None:
        # SPEC-0004-R14: only fetch may open a network connection.
        with temporary_directory("sdc-network-") as directory:
            blocker = directory / "blocker"
            blocker.mkdir()
            (blocker / "sitecustomize.py").write_text(
                "import socket\n"
                "def _deny(*args, **kwargs):\n"
                "    raise OSError('network disabled by SPEC-0004-R14 test')\n"
                "socket.socket = _deny\n"
                "socket.create_connection = _deny\n"
                "socket.getaddrinfo = _deny\n",
                encoding="utf-8",
            )
            path = os.pathsep.join([str(blocker), str(TOOL_ROOT)])
            probe = subprocess.run(
                [sys.executable, "-c", "import socket; socket.socket()"],
                capture_output=True,
                text=True,
                env={**os.environ, "PYTHONPATH": path},
                timeout=60,
            )
            self.assertNotEqual(probe.returncode, 0, "network blocker failed to engage")
            output = directory / "corpus"
            for args in (
                (
                    "build", "--profile", str(TESTMINI_PROFILE), "--seed", "net-v1",
                    "--sources", str(SOURCES_DIR), "--cache", str(directory / "cache"),
                    "--output", str(output),
                ),
                ("verify", "--output", str(output)),
            ):
                result = self._run(*args, pythonpath=path)
                self.assertEqual(result.returncode, 0, result.stderr)
            root = directory / "bench" / "qrels" / "sdc" / "drafts" / "sdc-smoke-v1"
            _write_smoke_draft(root, corpus_root=output)
            result = self._run(
                "judgments", "validate", "--set", str(root),
                "--corpus", str(output), "--allow-draft", pythonpath=path,
            )
            self.assertEqual(result.returncode, 0, result.stderr)


class DependencyInspectionTests(unittest.TestCase):
    def test_runtime_dependency_set_is_empty_and_stdlib_only(self) -> None:
        # SPEC-0004-R14 dependency/license inspection.
        lock = (TOOL_ROOT / "requirements.lock").read_text(encoding="utf-8")
        self.assertIn("Runtime dependency set: EMPTY", lock)
        import ast

        package = TOOL_ROOT / "sdc_generator"
        for path in package.rglob("*.py"):
            tree = ast.parse(path.read_text(encoding="utf-8"), filename=str(path))
            for node in ast.walk(tree):
                if isinstance(node, ast.Import):
                    names = [alias.name for alias in node.names]
                elif isinstance(node, ast.ImportFrom) and node.level == 0 and node.module:
                    names = [node.module]
                else:
                    continue
                for name in names:
                    top = name.split(".")[0]
                    self.assertTrue(
                        top in sys.stdlib_module_names or top == "sdc_generator",
                        f"unexpected dependency {name!r} in {path.name}",
                    )
                    if top in {"socket", "ssl", "urllib", "http", "ftplib", "smtplib"}:
                        self.assertEqual(path.name, "sources.py", f"network import in {path.name}")


POOL_HASH = "a" * 64
POOL_QUERY_ONE = "q-sdc-v1-000001"
POOL_QUERY_TWO = "q-sdc-v1-000002"


def _hit(
    query_id: str,
    document_id: str,
    system_id: str,
    run_id: str,
    rank: int,
    *,
    passage_id: str | None = None,
    corpus_hash: str = POOL_HASH,
) -> dict[str, Any]:
    return {
        "query_id": query_id,
        "document_id": document_id,
        "passage_id": passage_id,
        "system_id": system_id,
        "run_id": run_id,
        "rank": rank,
        "corpus_hash": corpus_hash,
    }


def _pool_row(
    query_id: str,
    document_id: str,
    *,
    origin: str = "run",
    run_id: str | None = None,
    system_id: str | None = None,
    rank: int | None = None,
    passage_id: str | None = None,
    corpus_hash: str = POOL_HASH,
) -> dict[str, Any]:
    return {
        "query_id": query_id,
        "document_id": document_id,
        "passage_id": passage_id,
        "origin": origin,
        "run_id": run_id,
        "system_id": system_id,
        "rank": rank,
        "corpus_hash": corpus_hash,
    }


def _pool_key_of(row: dict[str, Any]) -> tuple[Any, ...]:
    return (
        row["query_id"],
        row["document_id"],
        row["passage_id"],
        row["origin"],
        row["run_id"],
    )


class PoolingTests(unittest.TestCase):
    """SPEC-0004-R24: the depth-20 pool, its origins, coverage, and panel."""

    @classmethod
    def setUpClass(cls) -> None:
        cls.tmp = Path(tempfile.mkdtemp(prefix="sdc-pooling-"))
        cls.corpus = cls.tmp / "corpus"
        build_mini(cls.corpus)

    @classmethod
    def tearDownClass(cls) -> None:
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def test_pool_is_depth_20_union_of_all_systems(self) -> None:
        # SPEC-0004-R24, sections 4.6 and 5.6: the pool is the union of every
        # system's documents and passages through depth 20, and repeated
        # discoveries stay separate rows with their system and run ids.
        self.assertEqual(POOL_DEPTH, 20)
        hits = [
            _hit(POOL_QUERY_ONE, "doc-a", "b0-poc-lexical", "run-lexical", 1),
            _hit(POOL_QUERY_ONE, "doc-b", "b0-poc-lexical", "run-lexical", 2),
            _hit(
                POOL_QUERY_ONE,
                "doc-beyond",
                "b0-poc-lexical",
                "run-lexical",
                POOL_DEPTH + 1,
            ),
            _hit(POOL_QUERY_ONE, "doc-b", "b0-poc-cpu", "run-cpu", 1),
            _hit(POOL_QUERY_ONE, "doc-c", "b0-poc-cpu", "run-cpu", 3),
            _hit(POOL_QUERY_TWO, "doc-d", "b0-dense-only", "run-dense", POOL_DEPTH),
        ]
        rows = [
            _pool_row(
                POOL_QUERY_ONE,
                "doc-a",
                run_id="run-lexical",
                system_id="b0-poc-lexical",
                rank=1,
            ),
            _pool_row(
                POOL_QUERY_ONE,
                "doc-b",
                run_id="run-lexical",
                system_id="b0-poc-lexical",
                rank=2,
            ),
            _pool_row(
                POOL_QUERY_ONE,
                "doc-b",
                run_id="run-cpu",
                system_id="b0-poc-cpu",
                rank=1,
            ),
            _pool_row(
                POOL_QUERY_ONE,
                "doc-c",
                run_id="run-cpu",
                system_id="b0-poc-cpu",
                rank=3,
            ),
            _pool_row(
                POOL_QUERY_TWO,
                "doc-d",
                run_id="run-dense",
                system_id="b0-dense-only",
                rank=POOL_DEPTH,
            ),
        ]
        counts = validate_pool_rows(rows, hits=hits)
        self.assertEqual(
            counts,
            {"rows": 5, "run": 5, "known_target": 0, "manual": 0, "systems": 3},
        )
        expected_pairs = {
            (hit["query_id"], hit["document_id"])
            for hit in hits
            if hit["rank"] <= POOL_DEPTH
        }
        self.assertEqual(
            {(row["query_id"], row["document_id"]) for row in rows}, expected_pairs
        )
        self.assertEqual(len({_pool_key_of(row) for row in rows}), len(rows))
        shared = [
            row
            for row in rows
            if (row["query_id"], row["document_id"]) == (POOL_QUERY_ONE, "doc-b")
        ]
        self.assertEqual(len(shared), 2)
        self.assertEqual(
            sorted((row["system_id"], row["run_id"]) for row in shared),
            [("b0-poc-cpu", "run-cpu"), ("b0-poc-lexical", "run-lexical")],
        )

        # A hit beyond depth 20 must not enter the pool (rank is 1..=20).
        with self.assertRaises(SdcError) as caught:
            validate_pool_rows(
                rows
                + [
                    _pool_row(
                        POOL_QUERY_ONE,
                        "doc-beyond",
                        run_id="run-lexical",
                        system_id="b0-poc-lexical",
                        rank=POOL_DEPTH + 1,
                    )
                ],
                hits=hits,
            )
        self.assertEqual(caught.exception.code, "SCHEMA_INVALID")
        self.assertEqual(caught.exception.field, "rank")

        # A pair no supplied run discovered is not part of the union either.
        with self.assertRaises(SdcError) as caught:
            validate_pool_rows(
                rows
                + [
                    _pool_row(
                        POOL_QUERY_ONE,
                        "doc-extra",
                        run_id="run-cpu",
                        system_id="b0-poc-cpu",
                        rank=5,
                    )
                ],
                hits=hits,
            )
        self.assertEqual(caught.exception.code, "POOL_INCOMPLETE")
        self.assertIn("union", caught.exception.message)

        # One system's row missing: the union is incomplete.
        with self.assertRaises(SdcError) as caught:
            validate_pool_rows(rows[:-1], hits=hits)
        self.assertEqual(caught.exception.code, "POOL_INCOMPLETE")
        self.assertIn("missing", caught.exception.message)

        # An exact duplicate pair row is refused.
        with self.assertRaises(SdcError) as caught:
            validate_pool_rows(rows + [rows[0]], hits=hits)
        self.assertEqual(caught.exception.code, "SCHEMA_INVALID")

        # A row must preserve the system, run, and rank it was found with.
        changed = [dict(row) for row in rows]
        changed[4]["system_id"] = "b0-poc-cpu"
        with self.assertRaises(SdcError) as caught:
            validate_pool_rows(changed, hits=hits)
        self.assertEqual(caught.exception.code, "POOL_INCOMPLETE")
        self.assertIn("preserve", caught.exception.message)

        with self.assertRaises(SdcError) as caught:
            validate_pool_rows(rows, hits=hits, depth=POOL_DEPTH + 1)
        self.assertEqual(caught.exception.code, "SCHEMA_INVALID")

    def test_known_targets_and_manual_candidates_are_pooled(self) -> None:
        # SPEC-0004-R24, section 5.6: both splits also include known targets
        # and manual discoveries, even when no run retrieved them.
        hits = [_hit(POOL_QUERY_ONE, "doc-retrieved", "b0-poc-cpu", "run-cpu", 1)]
        known_targets = [
            {
                "query_id": POOL_QUERY_ONE,
                "document_id": "doc-known",
                "corpus_hash": POOL_HASH,
            }
        ]
        manual_candidates = [
            {
                "query_id": POOL_QUERY_TWO,
                "document_id": "doc-manual",
                "passage_id": "doc-manual:p:0001",
                "corpus_hash": POOL_HASH,
            }
        ]
        rows = [
            _pool_row(
                POOL_QUERY_ONE,
                "doc-retrieved",
                run_id="run-cpu",
                system_id="b0-poc-cpu",
                rank=1,
            ),
            _pool_row(POOL_QUERY_ONE, "doc-known", origin="known_target"),
            _pool_row(
                POOL_QUERY_TWO,
                "doc-manual",
                origin="manual",
                passage_id="doc-manual:p:0001",
            ),
        ]
        counts = validate_pool_rows(
            rows,
            hits=hits,
            known_targets=known_targets,
            manual_candidates=manual_candidates,
        )
        self.assertEqual(counts["known_target"], 1)
        self.assertEqual(counts["manual"], 1)
        retrieved = {(hit["query_id"], hit["document_id"]) for hit in hits}
        self.assertNotIn((POOL_QUERY_ONE, "doc-known"), retrieved)
        self.assertNotIn((POOL_QUERY_TWO, "doc-manual"), retrieved)
        origins = {(row["document_id"], row["origin"]) for row in rows}
        self.assertIn(("doc-known", "known_target"), origins)
        self.assertIn(("doc-manual", "manual"), origins)
        for row in rows[1:]:
            self.assertIsNone(row["run_id"])
            self.assertIsNone(row["system_id"])
            self.assertIsNone(row["rank"])

        # Neither origin may be dropped just because no run found it.
        with self.assertRaises(SdcError) as caught:
            validate_pool_rows(
                rows[1:],
                hits=hits,
                known_targets=known_targets,
                manual_candidates=manual_candidates,
            )
        self.assertEqual(caught.exception.code, "POOL_INCOMPLETE")
        with self.assertRaises(SdcError) as caught:
            validate_pool_rows(
                rows[:2],
                hits=hits,
                known_targets=known_targets,
                manual_candidates=manual_candidates,
            )
        self.assertEqual(caught.exception.code, "POOL_INCOMPLETE")

        # A known target must keep its own origin, never masquerade as a run.
        disguised = [
            rows[0],
            dict(
                rows[1],
                origin="run",
                run_id="run-cpu",
                system_id="b0-poc-cpu",
                rank=2,
            ),
            rows[2],
        ]
        with self.assertRaises(SdcError) as caught:
            validate_pool_rows(
                disguised,
                hits=hits,
                known_targets=known_targets,
                manual_candidates=manual_candidates,
            )
        self.assertEqual(caught.exception.code, "POOL_INCOMPLETE")

    def test_frozen_pool_has_no_unjudged_candidate(self) -> None:
        # SPEC-0004-R24, sections 4.6 and 5.6: every pooled candidate needs an
        # explicit judgment before freezing, and an unjudged pair is reported
        # as unjudged, never recorded as grade 0.
        root = _draft_root(self.tmp, "pool-unjudged")
        fixture = _write_smoke_draft(root, corpus_root=self.corpus)
        corpus_documents = corpus_rows(self.corpus)
        other = next(
            document_id
            for document_id in sorted(corpus_documents)
            if document_id != fixture["document"]["_id"]
        )
        query_id = "q-sdc-smoke-v1-000001"
        pool_row = _pool_row(
            query_id,
            other,
            run_id="run-1",
            system_id="b0-poc-cpu",
            rank=1,
            corpus_hash=fixture["corpus_hash"],
        )
        freeze_split(root)
        _write_jsonl(root / "pools.draft.jsonl", [pool_row])

        summary = validate_judgment_set(root, self.corpus, allow_draft=True)
        self.assertEqual(summary["pool_unjudged"], 1)
        document_path = root / "qrels.draft.documents.jsonl"
        judged = [
            json.loads(line)
            for line in document_path.read_text(encoding="utf-8").splitlines()
        ]
        self.assertNotIn(
            (query_id, other),
            {(row["query_id"], row["document_id"]) for row in judged},
        )
        with self.assertRaises(SdcError) as caught:
            publish(root, self.tmp / "out-unjudged")
        self.assertEqual(caught.exception.code, "POOL_INCOMPLETE")
        self.assertFalse((self.tmp / "out-unjudged").exists())

        # An explicit grade 0, not an inferred one, makes the pair judged.
        judged.append(
            {
                "judgment_set_id": "sdc-smoke-v1",
                "query_id": query_id,
                "document_id": other,
                "document_text_sha256": corpus_documents[other]["metadata"][
                    "text_sha256"
                ],
                "grade": 0,
                "evidence_passage_ids": [],
                "subtopic_labels": [],
                "provenance": _human_provenance(),
            }
        )
        _write_jsonl(
            document_path,
            sorted(judged, key=lambda row: (row["query_id"], row["document_id"])),
        )
        self.assertEqual(
            validate_judgment_set(root, self.corpus, allow_draft=True)[
                "pool_unjudged"
            ],
            0,
        )
        output = self.tmp / "published" / "pool-judged"
        publish(root, output)
        self.assertEqual(validate_judgment_set(output, self.corpus)["pool_unjudged"], 0)

    def test_pool_panel_precedes_exposure(self) -> None:
        # SPEC-0004-R23/R24, sections 4.7 and 5.6: the test pooling panel is
        # validated against the pooled systems before the first test exposure;
        # an invalid or unknown panel fails closed.
        root = _draft_root(self.tmp, "panel-before-exposure")
        rows = full_queries()
        panel = ["b0-poc-cpu", "b0-poc-lexical"]
        _write_json(
            root / "judgment-set.json",
            _manifest(
                set_id="sdc-v1",
                state="draft",
                corpus_hash=POOL_HASH,
                test_pool_system_ids=panel,
            ),
        )
        _write_jsonl(root / "queries.draft.jsonl", sorted(rows, key=lambda row: row["_id"]))
        _write_jsonl(root / "qrels.draft.documents.jsonl", [])
        _write_jsonl(root / "qrels.draft.passages.jsonl", [])
        freeze_split(root)
        test_query = next(row["_id"] for row in rows if row["split"] == "test")
        cpu_row = _pool_row(
            test_query,
            "doc-1",
            run_id="run-cpu",
            system_id="b0-poc-cpu",
            rank=1,
            corpus_hash=POOL_HASH,
        )
        _write_jsonl(root / "pools.draft.jsonl", [cpu_row])

        output = self.tmp / "published" / "panel-partial"
        with self.assertRaises(SdcError) as caught:
            publish(root, output)
        self.assertEqual(caught.exception.code, "TEST_NOT_ELIGIBLE")
        self.assertIn("panel", caught.exception.message)
        self.assertFalse(output.exists())
        data = manifest_like(root)
        self.assertEqual(data["state"], "split_frozen")
        self.assertEqual(data["test_exposure"], "unexposed")

        # With every panel system pooled the panel check passes, and the
        # remaining failure is still coverage, before any exposure.
        lexical_row = _pool_row(
            test_query,
            "doc-2",
            run_id="run-lexical",
            system_id="b0-poc-lexical",
            rank=1,
            corpus_hash=POOL_HASH,
        )
        _write_jsonl(root / "pools.draft.jsonl", [cpu_row, lexical_row])
        with self.assertRaises(SdcError) as caught:
            publish(root, output)
        self.assertEqual(caught.exception.code, "POOL_INCOMPLETE")

        for bad_panel in (
            [" b0-poc-cpu", "b0-poc-lexical"],
            ["b0-poc-cpu", "b0-poc-cpu"],
            ["ghost-system"],
        ):
            data = manifest_like(root)
            data["test_pool_system_ids"] = bad_panel
            _write_json(root / "judgment-set.json", data)
            with self.assertRaises(SdcError) as caught:
                publish(root, output)
            self.assertIn(
                caught.exception.code, {"SCHEMA_INVALID", "TEST_NOT_ELIGIBLE"}
            )
        self.assertEqual(manifest_like(root)["test_exposure"], "unexposed")


class PublishedSdcV2Tests(unittest.TestCase):
    """The published depth-20 pool; skipped until SPEC-0004 0.8 publishes it."""

    def test_published_sdc_v2_pool_is_fully_judged(self) -> None:
        # SPEC-0004-R24, section 5.6: the same coverage rule the synthetic
        # tests prove, applied to the real sdc-v2 set once it exists.
        root = REPO_ROOT / "bench" / "qrels" / "sdc" / "sdc-v2"
        if not (root / "judgment-set.json").is_file():
            self.skipTest(
                "bench/qrels/sdc/sdc-v2/ is not published yet (SPEC-0004 0.8, "
                "section 5.6)"
            )
        data = manifest_like(root)
        document_judged: set[tuple[str, str]] = set()
        passage_judged: set[tuple[str, str, str]] = set()
        test_queries: set[str] = set()
        pools: list[dict[str, Any]] = []
        for split in ("dev", "test"):
            for line in (root / f"qrels.{split}.documents.jsonl").read_text(
                encoding="utf-8"
            ).splitlines():
                row = json.loads(line)
                document_judged.add((row["query_id"], row["document_id"]))
            for line in (root / f"qrels.{split}.passages.jsonl").read_text(
                encoding="utf-8"
            ).splitlines():
                row = json.loads(line)
                passage_judged.add(
                    (row["query_id"], row["document_id"], row["passage_id"])
                )
            for line in (root / f"pools.{split}.jsonl").read_text(
                encoding="utf-8"
            ).splitlines():
                pools.append(json.loads(line))
            if split == "test":
                for line in (root / "queries.test.jsonl").read_text(
                    encoding="utf-8"
                ).splitlines():
                    test_queries.add(json.loads(line)["_id"])
        self.assertEqual(
            unjudged_pool_rows(pools, document_judged, passage_judged), []
        )
        test_systems = {
            row["system_id"]
            for row in pools
            if row["origin"] == "run" and row["query_id"] in test_queries
        }
        if test_systems:
            self.assertEqual(test_systems, set(data["test_pool_system_ids"]))


if __name__ == "__main__":
    unittest.main()
