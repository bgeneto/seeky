"""Synthetic ``sdc-v1`` and depth-20 pool fixtures in a temporary directory.

Everything here is invented: no committed corpus text, no model output, no
network. The corpus is four one-passage documents, ``sdc-v1`` has three
queries (two dev, one test) and three verified judgments, and the pool adds
four more pooled pairs in every state a review can leave behind:

===========  ======================  ===========================
pair         pool judgment           expected assembler result
===========  ======================  ===========================
000001/beta  verified                carried (provenance intact)
000002/alpha draft                   excluded, disclosed unjudged
000001/gamma rejected                excluded, disclosed unjudged
000002/gamma (none)                  disclosed unjudged
000002/delta (none, known_target)    disclosed unjudged
000001/alpha judged by sdc-v1        not re-judged (already judged)
===========  ======================  ===========================
"""

from __future__ import annotations

import hashlib
import json
import sys
from pathlib import Path

TESTS_DIR = Path(__file__).resolve().parent
TOOL_ROOT = TESTS_DIR.parent
REPO_ROOT = TOOL_ROOT.parents[1]
sys.path.insert(0, str(TOOL_ROOT))
sys.path.insert(0, str(REPO_ROOT / "tools" / "sdc-generator"))
sys.path.insert(0, str(REPO_ROOT / "tools" / "qrels-drafter"))

from sdc_v2.jsonio import jsonl_bytes, pretty_json_bytes  # noqa: E402

CORPUS_HASH = "3dbc2e22" + "0" * 56
SPLIT_SEED = "sdc-v1-split-v1"
POOL_DRAFTER = "llm:thinkingmachines/Inkling-2-Mini@c9d028302cd0f035fdf8e7e91f089a4ce94d2195"
POOL_REVIEWER = "llm:google-neon@google-neon-2026-11-28"
BRIEF_HASH = "b" * 64
TOOL_HASH = "c" * 64

DOCUMENTS = {
    "doc-alpha": {
        "title": "Alpha reports",
        "text": "Alpha quarterly report. Revenue rose in the alpha region.",
        "passage": "Alpha quarterly report. Revenue rose in the alpha region.",
    },
    "doc-beta": {
        "title": "Beta notes",
        "text": "Beta notes describe the beta migration plan.",
        "passage": "Beta notes describe the beta migration plan.",
    },
    "doc-gamma": {
        "title": "Gamma memo",
        "text": "Gamma memo records the gamma safety review.",
        "passage": "Gamma memo records the gamma safety review.",
    },
    "doc-delta": {
        "title": "Delta brief",
        "text": "Delta brief lists the delta suppliers.",
        "passage": "Delta brief lists the delta suppliers.",
    },
}

QUERIES = (
    {
        "_id": "q-sdc-v1-000001",
        "text": "alpha quarterly revenue",
        "language": "en",
        "target_languages": ["en"],
        "language_slice": "en",
        "category": "known_item",
        "configuration": "default",
        "split": "dev",
        "filters": None,
    },
    {
        "_id": "q-sdc-v1-000002",
        "text": "plano de migração beta",
        "language": "pt",
        "target_languages": ["pt"],
        "language_slice": "pt",
        "category": "conceptual",
        "configuration": "default",
        "split": "dev",
        "filters": None,
    },
    {
        "_id": "q-sdc-v1-000003",
        "text": "gamma safety review memo",
        "language": "en",
        "target_languages": ["en"],
        "language_slice": "en",
        "category": "known_item",
        "configuration": "default",
        "split": "test",
        "filters": None,
    },
)


def _sha(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def _passage_id(document_id: str) -> str:
    return f"{document_id}:p:b-0001"


def _verified_by_tool() -> dict:
    return {
        "adjudicated_by": None,
        "drafted_by": "tool:qrels-drafter@0.1.0",
        "state": "verified",
        "tool_config_sha256": TOOL_HASH,
        "verified_by": ["llm:deepseek-flash@2026-11-28"],
    }


def _verified_by_model() -> dict:
    return {
        "adjudicated_by": None,
        "drafted_by": "llm:claude-opus-5-5@claude-opus-5-5",
        "llm_prompt_sha256": TOOL_HASH,
        "state": "verified",
        "verified_by": ["llm:deepseek-flash@2026-11-28"],
    }


def _query_provenance(category: str) -> dict:
    """A tool drafts only the template-faithful categories (SPEC-0004 4.6)."""

    return _verified_by_tool() if category == "known_item" else _verified_by_model()


def _adjudicated() -> dict:
    return {
        "adjudicated_by": "human:reviewer-b",
        "drafted_by": "human:reviewer-a",
        "state": "adjudicated",
        "verified_by": ["human:reviewer-a", "human:reviewer-b"],
    }


def _pool_draft() -> dict:
    return {
        "adjudicated_by": None,
        "drafted_by": POOL_DRAFTER,
        "llm_prompt_sha256": BRIEF_HASH,
        "state": "draft",
        "verified_by": [],
    }


def _pool_verified() -> dict:
    return {
        "adjudicated_by": None,
        "drafted_by": POOL_DRAFTER,
        "llm_prompt_sha256": BRIEF_HASH,
        "state": "verified",
        "verified_by": [POOL_REVIEWER],
    }


def _pool_rejected() -> dict:
    provenance = _pool_draft()
    provenance["state"] = "rejected"
    provenance["verified_by"] = [POOL_REVIEWER]
    return provenance


def _document_row(query_id: str, document_id: str, grade: int, provenance: dict, set_id: str) -> dict:
    evidence = [] if grade == 0 else [_passage_id(document_id)]
    return {
        "document_id": document_id,
        "document_text_sha256": _sha(DOCUMENTS[document_id]["text"]),
        "evidence_passage_ids": evidence,
        "grade": grade,
        "judgment_set_id": set_id,
        "provenance": provenance,
        "query_id": query_id,
        "subtopic_labels": [],
    }


def _passage_row(query_id: str, document_id: str, grade: int, provenance: dict, set_id: str) -> dict:
    return {
        "document_id": document_id,
        "evidence_spans": [],
        "grade": grade,
        "judgment_set_id": set_id,
        "passage_id": _passage_id(document_id),
        "passage_text_sha256": _sha(DOCUMENTS[document_id]["passage"]),
        "provenance": provenance,
        "query_id": query_id,
    }


def _write(path: Path, data: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)


def _write_jsonl(path: Path, rows: list[dict]) -> None:
    _write(path, jsonl_bytes(rows))


def write_corpus(root: Path) -> Path:
    root.mkdir(parents=True, exist_ok=True)
    corpus_rows = [
        {
            "_id": document_id,
            "metadata": {
                "byte_count": len(document["text"].encode("utf-8")),
                "duplicate_cluster_ids": [],
                "file_class": "document",
                "format": "txt",
                "is_latest": True,
                "languages": ["en"],
                "modified_at": "2026-01-01T00:00:00Z",
                "relative_path": f"files/{document_id}.txt",
                "source_item_id": f"synth-{document_id}",
                "text_sha256": _sha(document["text"]),
                "version_group_id": None,
                "version_number": None,
            },
            "text": document["text"],
            "title": document["title"],
        }
        for document_id, document in DOCUMENTS.items()
    ]
    passage_rows = [
        {
            "_id": _passage_id(document_id),
            "boilerplate_family_id": None,
            "document_id": document_id,
            "end_utf8": len(document["passage"].encode("utf-8")),
            "kind": "body",
            "start_utf8": 0,
            "text": document["passage"],
            "text_sha256": _sha(document["passage"]),
        }
        for document_id, document in DOCUMENTS.items()
    ]
    _write_jsonl(root / "corpus.jsonl", corpus_rows)
    _write_jsonl(root / "passages.jsonl", passage_rows)
    # The qrels-drafter corpus reader also wants these two sidecars.
    _write_jsonl(root / "duplicate-clusters.jsonl", [])
    _write_jsonl(root / "versions.jsonl", [])
    manifest = {
        "corpus_hash": CORPUS_HASH,
        "sidecars": {
            "corpus.jsonl": hashlib.sha256(jsonl_bytes(corpus_rows)).hexdigest(),
            "passages.jsonl": hashlib.sha256(jsonl_bytes(passage_rows)).hexdigest(),
        },
    }
    _write(root / "manifest.json", pretty_json_bytes(manifest))
    return root


def write_v1(root: Path, *, state: str = "frozen", extra_query: bool = False) -> Path:
    """A published ``sdc-v1`` tree: two dev queries, one test query."""

    root.mkdir(parents=True, exist_ok=True)
    queries = list(QUERIES)
    if extra_query:
        queries.append(
            {
                "_id": "q-sdc-v1-000004",
                "text": "extra synthetic query",
                "language": "en",
                "target_languages": ["en"],
                "language_slice": "en",
                "category": "conceptual",
                "configuration": "default",
                "split": "dev",
                "filters": None,
            }
        )
    files: dict[str, bytes] = {}
    query_counts: dict[str, int] = {}
    for split in ("dev", "test"):
        rows = [
            dict(query, provenance=_query_provenance(query["category"]))
            for query in queries
            if query["split"] == split
        ]
        rows.sort(key=lambda row: row["_id"])
        query_counts[split] = len(rows)
        files[f"queries.{split}.jsonl"] = jsonl_bytes(rows)

    categories = {query["_id"]: query["category"] for query in queries}

    def qrel_provenance(query_id: str) -> dict:
        return _verified_by_tool() if categories[query_id] == "known_item" else _verified_by_model()

    dev_documents = [
        _document_row("q-sdc-v1-000001", "doc-alpha", 3, _adjudicated(), "sdc-v1"),
        _document_row("q-sdc-v1-000002", "doc-beta", 0, qrel_provenance("q-sdc-v1-000002"), "sdc-v1"),
    ]
    if extra_query:
        dev_documents.append(
            _document_row("q-sdc-v1-000004", "doc-delta", 1, _adjudicated(), "sdc-v1")
        )
    test_documents = [
        _document_row("q-sdc-v1-000003", "doc-gamma", 2, qrel_provenance("q-sdc-v1-000003"), "sdc-v1")
    ]
    dev_passages = [
        _passage_row("q-sdc-v1-000001", "doc-alpha", 3, _adjudicated(), "sdc-v1"),
    ]
    if extra_query:
        dev_passages.append(
            _passage_row("q-sdc-v1-000004", "doc-delta", 1, _adjudicated(), "sdc-v1")
        )
    test_passages = [
        _passage_row("q-sdc-v1-000003", "doc-gamma", 2, qrel_provenance("q-sdc-v1-000003"), "sdc-v1")
    ]

    files["qrels.dev.documents.jsonl"] = jsonl_bytes(
        sorted(dev_documents, key=lambda row: (row["query_id"], row["document_id"]))
    )
    files["qrels.dev.passages.jsonl"] = jsonl_bytes(
        sorted(dev_passages, key=lambda row: (row["query_id"], row["document_id"], row["passage_id"]))
    )
    files["qrels.test.documents.jsonl"] = jsonl_bytes(test_documents)
    files["qrels.test.passages.jsonl"] = jsonl_bytes(test_passages)
    files["pools.dev.jsonl"] = b""
    files["pools.test.jsonl"] = b""
    for name, data in files.items():
        _write(root / name, data)

    manifest = {
        "schema_version": 1,
        "judgment_set_id": "sdc-v1",
        "state": state,
        "split_seed": SPLIT_SEED,
        "compatible_corpus_hashes": [CORPUS_HASH],
        "query_counts": query_counts,
        "query_file_sha256": {
            split: hashlib.sha256(files[f"queries.{split}.jsonl"]).hexdigest()
            for split in ("dev", "test")
        },
        "file_sha256": {
            name: hashlib.sha256(data).hexdigest() for name, data in files.items()
        },
        "test_pool_system_ids": ["b0-poc-cpu", "b0-poc-lexical"],
        "supersedes": None,
        "test_exposure": "unexposed",
    }
    _write(root / "judgment-set.json", pretty_json_bytes(manifest))
    return root


def pool_rows() -> list[dict]:
    rows = [
        {
            "corpus_hash": CORPUS_HASH,
            "document_id": "doc-beta",
            "origin": "run",
            "passage_id": None,
            "query_id": "q-sdc-v1-000001",
            "rank": 1,
            "run_id": "b0-mtime-cpu",
            "system_id": "b0-poc-cpu",
        },
        {
            "corpus_hash": CORPUS_HASH,
            "document_id": "doc-alpha",
            "origin": "run",
            "passage_id": None,
            "query_id": "q-sdc-v1-000001",
            "rank": 1,
            "run_id": "b0-mtime-dense",
            "system_id": "b0-dense-only",
        },
        {
            "corpus_hash": CORPUS_HASH,
            "document_id": "doc-alpha",
            "origin": "run",
            "passage_id": None,
            "query_id": "q-sdc-v1-000002",
            "rank": 2,
            "run_id": "b0-mtime-lexical",
            "system_id": "b0-poc-lexical",
        },
        {
            "corpus_hash": CORPUS_HASH,
            "document_id": "doc-gamma",
            "origin": "run",
            "passage_id": None,
            "query_id": "q-sdc-v1-000002",
            "rank": 3,
            "run_id": "b0-mtime-cpu",
            "system_id": "b0-poc-cpu",
        },
        {
            "corpus_hash": CORPUS_HASH,
            "document_id": "doc-gamma",
            "origin": "run",
            "passage_id": None,
            "query_id": "q-sdc-v1-000001",
            "rank": 4,
            "run_id": "b0-mtime-lexical",
            "system_id": "b0-poc-lexical",
        },
        {
            "corpus_hash": CORPUS_HASH,
            "document_id": "doc-delta",
            "origin": "known_target",
            "passage_id": None,
            "query_id": "q-sdc-v1-000002",
            "rank": None,
            "run_id": None,
            "system_id": None,
        },
    ]
    rows.sort(
        key=lambda row: (
            row["query_id"],
            row["document_id"],
            row["passage_id"] or "",
            row["origin"],
            row["run_id"] or "",
        )
    )
    return rows


def pool_documents() -> list[dict]:
    return [
        _document_row("q-sdc-v1-000001", "doc-beta", 2, _pool_verified(), "sdc-v2"),
        _document_row("q-sdc-v1-000002", "doc-alpha", 1, _pool_draft(), "sdc-v2"),
        _document_row("q-sdc-v1-000001", "doc-gamma", 0, _pool_rejected(), "sdc-v2"),
    ]


def pool_passages() -> list[dict]:
    return [
        _passage_row("q-sdc-v1-000001", "doc-beta", 2, _pool_verified(), "sdc-v2"),
        _passage_row("q-sdc-v1-000002", "doc-alpha", 1, _pool_draft(), "sdc-v2"),
    ]


def write_pool(
    root: Path,
    *,
    rows: list[dict] | None = None,
    documents: list[dict] | None = None,
    passages: list[dict] | None = None,
    summary: dict | None = None,
) -> Path:
    root.mkdir(parents=True, exist_ok=True)
    _write_jsonl(root / "pools.draft.jsonl", rows if rows is not None else pool_rows())
    _write_jsonl(
        root / "qrels.draft.documents.jsonl",
        documents if documents is not None else pool_documents(),
    )
    _write_jsonl(
        root / "qrels.draft.passages.jsonl",
        passages if passages is not None else pool_passages(),
    )
    payload = {
        "schema_version": 1,
        "judgment_set_id": "sdc-v2",
        "split": "dev",
        "depth": 20,
        "drafted_by": POOL_DRAFTER,
        "pool": {"pool_rows": len(rows if rows is not None else pool_rows())},
        "missing_pairs": 2,
        "complete": False,
    }
    if summary:
        payload.update(summary)
    _write(root / "draft-summary.json", pretty_json_bytes(payload))
    return root


def draft_output(root: Path, name: str = "sdc-v2") -> Path:
    """A SPEC-0004 4.7 quarantine path: <root>/bench/qrels/sdc/drafts/<name>."""

    return root / "bench" / "qrels" / "sdc" / "drafts" / name


def raw_pool_documents() -> list[dict]:
    """The pool-drafter shape: one draft judgment per unjudged pooled pair."""

    return [
        _document_row("q-sdc-v1-000001", "doc-beta", 2, _pool_draft(), "sdc-v2"),
        _document_row("q-sdc-v1-000001", "doc-gamma", 0, _pool_draft(), "sdc-v2"),
        _document_row("q-sdc-v1-000002", "doc-alpha", 1, _pool_draft(), "sdc-v2"),
        _document_row("q-sdc-v1-000002", "doc-gamma", 0, _pool_draft(), "sdc-v2"),
        _document_row("q-sdc-v1-000002", "doc-delta", 0, _pool_draft(), "sdc-v2"),
    ]


def raw_pool_passages() -> list[dict]:
    return [
        _passage_row("q-sdc-v1-000001", "doc-beta", 2, _pool_draft(), "sdc-v2"),
        _passage_row("q-sdc-v1-000002", "doc-alpha", 1, _pool_draft(), "sdc-v2"),
    ]


def write_raw_pool(root: Path) -> Path:
    """A fresh ``pool-drafter`` directory: drafts only, no review applied."""

    return write_pool(
        root,
        documents=raw_pool_documents(),
        passages=raw_pool_passages(),
        summary={"complete": True, "missing_pairs": 0},
    )


REVIEWER = "llm:test-reviewer@2026-11-30"


def review_log() -> list[dict]:
    """A prompt-v1 style log: one accept, one fix_grades."""

    return [
        {"query_id": "q-sdc-v1-000001", "verdict": "accept"},
        {
            "query_id": "q-sdc-v1-000002",
            "verdict": "fix_grades",
            "document_grades": [
                {
                    "document_id": "doc-alpha",
                    "grade": 2,
                    "evidence_passage_ids": ["doc-alpha:p:b-0001"],
                    "subtopic_labels": [],
                }
            ],
            "passage_grades": [
                {"passage_id": "doc-alpha:p:b-0001", "grade": 2}
            ],
        },
    ]


def write_review_log(root: Path) -> Path:
    path = root / "review.jsonl"
    path.write_bytes(jsonl_bytes(review_log()))
    return path


def build(root: Path) -> tuple[Path, Path, Path]:
    """Write the corpus, the published v1 set, and the reviewed pool."""

    corpus = write_corpus(root / "corpus")
    v1 = write_v1(root / "v1")
    pool = write_pool(root / "pool")
    return corpus, v1, pool


def read_rows(path: Path) -> list[dict]:
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line]
