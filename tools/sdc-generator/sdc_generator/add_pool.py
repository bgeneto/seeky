"""Add the judged pool of a set split by family to its draft (SPEC-0004 5.6).

``freeze-split`` leaves a draft with the known target of each question only.
This adds what a pool found: its rows, a ``known_target`` row for each target,
and the pairs that the pool judged. Nothing that the draft has changes.
"""

from __future__ import annotations

from pathlib import Path
from typing import Any

from .jsonio import jsonl_bytes, write_bytes
from .judgments import (
    DOCUMENT_QREL_KEYS,
    DRAFT_FILES,
    PASSAGE_QREL_KEYS,
    POOL_KEYS,
    _bad,
    _check_keys,
    _check_manifest,
    _document_qrel_key,
    _eligible_queries,
    _family_corpus,
    _load_draft,
    _load_manifest,
    _passage_qrel_key,
    _pool,
    _pool_key,
    _read_rows,
    _require_agreement,
    _require_str,
    _Row,
    _validate_document_qrels,
    _validate_passage_qrels,
    _validate_pools,
    _validate_provenance,
    _validate_queries,
    _validate_split,
    unjudged_pool_rows,
)

# The kinds with a pool (SPEC-0004 5.6). The others ask for one known file.
POOLED_KINDS = ("conceptual", "two_languages", "code")
_QUERIES, _DOCUMENTS, _PASSAGES, _POOLS = DRAFT_FILES
_ELIGIBLE = ("verified", "adjudicated")


def _eligible(row: _Row) -> bool:
    return row.data["provenance"]["state"] in _ELIGIBLE


def add_pool(draft_dir: Path, pool_dir: Path, corpus_root: Path) -> dict[str, Any]:
    """Merge a reviewed pool into a split-frozen draft; refuses all or writes all."""

    root = Path(draft_dir)
    manifest = _load_manifest(root)
    _check_manifest(manifest, root)
    if manifest["state"] != "split_frozen":
        _bad("add-pool requires state = split_frozen", file="judgment-set.json", field="state")
    if "split_by" not in manifest:
        _bad("add-pool works on a set split by family", file="judgment-set.json", field="split_by")
    corpus = _family_corpus(manifest, corpus_root)
    names = _load_draft(root, manifest, require_qrels=True)
    queries = _validate_queries(names["queries"], manifest)
    included = {query["_id"]: query for query in _eligible_queries(queries)}
    pooled = {query_id for query_id, query in included.items() if query["kind"] in POOLED_KINDS}

    found, found_documents, found_passages = (
        _read_rows(Path(pool_dir) / name, f"pool/{name}", required=True)
        for name in (_POOLS, _DOCUMENTS, _PASSAGES)
    )
    if not found:
        _bad("the pool has no rows", file=f"pool/{_POOLS}")
    for rows, keys in (
        (found, POOL_KEYS),
        (found_documents, DOCUMENT_QREL_KEYS),
        (found_passages, PASSAGE_QREL_KEYS),
    ):
        for row in rows:
            _check_keys(row.data, keys, file=row.file, line=row.line)
            query_id = _require_str(row.data["query_id"], "query_id", file=row.file, line=row.line)
            _require_str(row.data["document_id"], "document_id", file=row.file, line=row.line)
            if query_id not in included:
                _bad(
                    f"the pool names a question that the draft does not have: {query_id}",
                    file=row.file,
                    line=row.line,
                    field="query_id",
                )
    for row in found:
        if row.data["corpus_hash"] != corpus.corpus_hash:
            _bad("the pool is of another corpus", file=row.file, line=row.line, field="corpus_hash")
        if row.data["origin"] == "known_target":
            _bad("a known target comes from the draft, not from a pool", file=row.file, line=row.line, field="origin")
        if row.data["query_id"] not in pooled:
            _bad(
                f"question {row.data['query_id']} is of a kind without a pool",
                file=row.file,
                line=row.line,
                field="query_id",
            )

    # A review of the pool also writes to the questions of the pool directory:
    # its disagreements, and what a third reviewer decided.
    found_queries = _read_rows(Path(pool_dir) / _QUERIES, f"pool/{_QUERIES}", required=False)
    for row in found_queries:
        _require_str(row.data.get("_id"), "_id", file=row.file, line=row.line)
        _validate_provenance(row.data.get("provenance"), file=row.file, line=row.line)
    _require_agreement(
        names["queries"] + names["documents"] + names["passages"]
        + found_queries + found_documents + found_passages
    )
    rejected = sorted(
        row.data["_id"]
        for row in found_queries
        if row.data["_id"] in included and row.data["provenance"]["state"] == "rejected"
    )
    if rejected:
        _bad(
            "the review of the pool rejected questions that the draft has; they need a new draft "
            f"without them (SPEC-0004 5.4): {', '.join(rejected)}",
            file=f"pool/{_QUERIES}",
        )

    pools = {_pool_key(row.data): row.data for row in names["pools"]}
    before = len(pools)
    # A question that has rows has its known targets already: after a pool was
    # added, a positive grade can also be a file that the pool found.
    without_known = pooled - {row.data["query_id"] for row in names["pools"]}
    known = [
        {
            "query_id": row.data["query_id"],
            "document_id": row.data["document_id"],
            "passage_id": None,
            "origin": "known_target",
            "run_id": None,
            "system_id": None,
            "rank": None,
            "corpus_hash": corpus.corpus_hash,
        }
        for row in names["documents"]
        if row.data.get("query_id") in without_known
        and row.data.get("grade", 0) > 0
        and row.data.get("provenance", {}).get("state") != "rejected"
    ]
    for data in [*known, *(row.data for row in found)]:
        if pools.setdefault(_pool_key(data), data) != data:
            _pool(
                f"the draft has another row for {data['query_id']} with {data['document_id']}",
                file=f"pool/{_POOLS}",
            )

    documents = {_document_qrel_key(row.data): row for row in names["documents"]}
    passages = {_passage_qrel_key(row.data): row for row in names["passages"]}
    new_pairs = {(data["query_id"], data["document_id"]) for data in pools.values()} - set(documents)
    added_documents = added_passages = 0
    for rows, merged, key_of in (
        (found_passages, passages, _passage_qrel_key),
        (found_documents, documents, _document_qrel_key),
    ):
        seen = set()
        for row in rows:
            _validate_provenance(row.data["provenance"], file=row.file, line=row.line)
            key = key_of(row.data)
            if key in seen:
                _bad("the pool judges a target twice", file=row.file, line=row.line)
            seen.add(key)
            if key[:2] in new_pairs and key not in merged and _eligible(row):
                data = row.data | {"judgment_set_id": manifest["judgment_set_id"]}
                merged[key] = _Row(data, row.file, row.line)
                if key_of is _document_qrel_key:
                    added_documents += 1
                else:
                    added_passages += 1

    missing = unjudged_pool_rows(
        [pools[key] for key in sorted(pools)],
        {key for key, row in documents.items() if _eligible(row)},
        {key for key, row in passages.items() if _eligible(row)},
    )
    if missing:
        _pool(
            f"{len(missing)} pooled row(s) have no verified or adjudicated judgment; the first is "
            f"{missing[0]['query_id']} with {missing[0]['document_id']}",
            file=f"pool/{_DOCUMENTS}",
        )

    document_rows = [documents[key] for key in sorted(documents)]
    passage_rows = [passages[key] for key in sorted(passages)]
    pool_rows = [_Row(pools[key], _POOLS, line) for line, key in enumerate(sorted(pools), 1)]
    # What publication checks of these files, before one of them is written.
    passage_grades, passage_ids = _validate_passage_qrels(passage_rows, manifest, queries, corpus)
    _validate_document_qrels(document_rows, manifest, queries, corpus, passage_grades, passage_ids)
    _validate_pools(pool_rows, manifest, queries, corpus)
    _validate_split(queries, manifest, document_rows, pool_rows, corpus, file=_QUERIES)

    # The pool rows go first: after a stop in between, they keep a second run
    # from taking a file that the pool found for a known target.
    for name, rows in ((_POOLS, pool_rows), (_PASSAGES, passage_rows), (_DOCUMENTS, document_rows)):
        write_bytes(root / name, jsonl_bytes(row.data for row in rows))
    listed = {data["query_id"] for data in pools.values() if data["origin"] == "run"}
    return {
        "judgment_set_id": manifest["judgment_set_id"],
        "pool_rows_added": len(pools) - before,
        "document_judgments_added": added_documents,
        "passage_judgments_added": added_passages,
        "pooled_questions_without_a_list": len(pooled - listed),
    }
