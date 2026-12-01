"""Assemble a draft ``sdc-v2`` set from published ``sdc-v1`` plus a reviewed pool.

The assembler is the step between review and publication in SPEC-0004 5.6:

* everything ``sdc-v1`` already verified is carried over unchanged (only
  ``judgment_set_id`` is rewritten, because a new set id is a new version);
* only ``verified``/``adjudicated`` judgments from the review-applied pool
  directory are added -- a ``draft`` or ``rejected`` pool row is never promoted,
  and no grade is invented for a pair that has none;
* the depth-20 run rows become the pool, and every pooled pair left without a
  verified judgment is counted and disclosed, never given a grade;
* corrupt inputs (duplicate rows, a pool system outside the dev panel, a
  verified judgment with an unverified evidence passage, a stale target hash)
  are refused with a typed, location-bearing error.

The output is the SPEC-0004 4.7 *draft* layout
(``queries.draft.jsonl``, ``qrels.draft.*.jsonl``, ``pools.draft.jsonl``) below
``bench/qrels/sdc/drafts/``; that is the layout ``judgments validate
--allow-draft`` and ``judgments freeze-split``/``publish`` read. ``--published-
preview`` additionally writes the split-named files (``pools.dev.jsonl``,
``pools.test.jsonl``, ...) for inspection only.
"""

from __future__ import annotations

import json
import shutil
from collections import Counter
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from . import TOOL_ID
from .errors import (
    DUPLICATE,
    INELIGIBLE,
    IO_ERROR,
    OUTPUT_EXISTS,
    POOL_INVALID,
    PROVENANCE_INCOMPLETE,
    SCHEMA_INVALID,
    STALE_TARGET,
    fail,
)
from .jsonio import jsonl_bytes, pretty_json_bytes, read_json, read_jsonl, sha256_bytes, write_bytes
from .schema import (
    ELIGIBLE_STATES,
    QUERY_KEYS,
    RECORD_STATES,
    SPLITS,
    check_document_row,
    check_keys,
    check_passage_row,
    check_pool_row,
    check_provenance,
    is_int,
    pool_key,
    refuse_duplicates,
)

DRAFT_FILES = (
    "queries.draft.jsonl",
    "qrels.draft.documents.jsonl",
    "qrels.draft.passages.jsonl",
    "pools.draft.jsonl",
)
DRAFT_ROOT_SUFFIX = ("bench", "qrels", "sdc", "drafts")
SET_MANIFEST_KEYS = {
    "schema_version",
    "judgment_set_id",
    "state",
    "split_seed",
    "compatible_corpus_hashes",
    "query_counts",
    "query_file_sha256",
    "file_sha256",
    "test_pool_system_ids",
    "supersedes",
    "test_exposure",
}
OPTIONAL_MANIFEST_KEYS = {"excluded_queries"}
DENSE_ONLY_SYSTEM_ID = "b0-dense-only"
SET_STATES = ("draft", "split_frozen")
UNSUPPORTED_V1_POOLS = "UNSUPPORTED_V1_POOLS"
STALE_CORPUS = "STALE_CORPUS"

#: Files this tool owns inside the output directory (nothing else is written).
OWNED_FILES = frozenset({"judgment-set.json", *DRAFT_FILES})


@dataclass(frozen=True)
class Options:
    v1: Path
    pool: Path
    output: Path
    set_id: str = "sdc-v2"
    state: str = "draft"
    split: str = "dev"
    depth: int = 20
    dense_only: str = DENSE_ONLY_SYSTEM_ID
    force: bool = False
    dry_run: bool = False
    published_preview: Path | None = None
    report: Path | None = None
    corpus: Path | None = None
    exclude_queries: Path | None = None


@dataclass
class Carried:
    manifest: dict[str, Any]
    queries: list[dict[str, Any]] = field(default_factory=list)
    documents: list[dict[str, Any]] = field(default_factory=list)
    passages: list[dict[str, Any]] = field(default_factory=list)
    pools: list[dict[str, Any]] = field(default_factory=list)
    categories: dict[str, str] = field(default_factory=dict)
    splits: dict[str, str] = field(default_factory=dict)

    @property
    def set_id(self) -> str:
        return self.manifest["judgment_set_id"]

    @property
    def query_ids(self) -> set[str]:
        return set(self.splits)

    @property
    def test_ids(self) -> set[str]:
        return {query for query, split in self.splits.items() if split == "test"}


@dataclass
class Pooled:
    rows: list[dict[str, Any]] = field(default_factory=list)
    documents: list[dict[str, Any]] = field(default_factory=list)
    passages: list[dict[str, Any]] = field(default_factory=list)
    origin_counts: Counter = field(default_factory=Counter)
    systems: set[str] = field(default_factory=set)
    judged_pair_count: int = 0


def _require_drafts_root(output: Path) -> None:
    """SPEC-0004 4.7: a draft or split-frozen set lives under drafts/."""

    parts = output.resolve().parent.parts
    if tuple(parts[-len(DRAFT_ROOT_SUFFIX) :]) != DRAFT_ROOT_SUFFIX:
        raise fail(
            SCHEMA_INVALID,
            "the output must live under bench/qrels/sdc/drafts/ "
            "(SPEC-0004 4.7 keeps draft sets in quarantine)",
            file=output.name,
            field="output",
        )


def _load_v1(root: Path) -> Carried:
    manifest = read_json(root / "judgment-set.json")
    if not isinstance(manifest, dict):
        raise fail(SCHEMA_INVALID, "judgment-set.json must be an object", file="judgment-set.json")
    missing = SET_MANIFEST_KEYS - set(manifest)
    unknown = set(manifest) - SET_MANIFEST_KEYS - OPTIONAL_MANIFEST_KEYS
    if missing or unknown:
        raise fail(
            SCHEMA_INVALID,
            f"judgment-set.json field mismatch: missing={sorted(missing)} unknown={sorted(unknown)}",
            file="judgment-set.json",
        )
    if manifest["state"] != "frozen":
        raise fail(
            INELIGIBLE,
            f"--v1 must be a published set (state = frozen), not {manifest['state']!r}",
            file="judgment-set.json",
            field="state",
        )
    set_id = manifest["judgment_set_id"]
    if not isinstance(set_id, str) or not set_id.isascii() or not set_id:
        raise fail(SCHEMA_INVALID, "bad judgment_set_id", file="judgment-set.json", field="judgment_set_id")
    hashes = manifest["compatible_corpus_hashes"]
    if not isinstance(hashes, list) or not hashes:
        raise fail(
            SCHEMA_INVALID,
            "compatible_corpus_hashes must be a nonempty array",
            file="judgment-set.json",
            field="compatible_corpus_hashes",
        )
    counts = manifest["query_counts"]
    if not isinstance(counts, dict) or set(counts) != set(SPLITS):
        raise fail(SCHEMA_INVALID, "query_counts must name dev and test", file="judgment-set.json")
    file_sha256 = manifest["file_sha256"]
    if not isinstance(file_sha256, dict) or not file_sha256:
        raise fail(
            SCHEMA_INVALID,
            "a published set must freeze file_sha256",
            file="judgment-set.json",
            field="file_sha256",
        )

    carried = Carried(manifest=manifest)
    for split in SPLITS:
        names = (
            f"queries.{split}.jsonl",
            f"qrels.{split}.documents.jsonl",
            f"qrels.{split}.passages.jsonl",
            f"pools.{split}.jsonl",
        )
        for name in names:
            expected = file_sha256.get(name)
            if expected is None:
                raise fail(
                    SCHEMA_INVALID,
                    f"{name} is not recorded in file_sha256",
                    file="judgment-set.json",
                    field="file_sha256",
                )
            try:
                actual = sha256_bytes((root / name).read_bytes())
            except OSError as exc:
                raise fail(IO_ERROR, f"cannot read: {exc}", file=name) from exc
            if actual != expected:
                raise fail(
                    SCHEMA_INVALID,
                    f"{name} does not match the published file_sha256 (corrupt input)",
                    file=name,
                )
        query_rows = read_jsonl(root / names[0])
        for number, row in enumerate(query_rows, start=1):
            check_keys(row, QUERY_KEYS, file=names[0], line=number)
            query_id = row["_id"]
            if not isinstance(query_id, str) or not query_id.isascii() or not query_id:
                raise fail(SCHEMA_INVALID, "_id must be a nonempty ASCII string", file=names[0], line=number)
            if row["split"] != split:
                raise fail(
                    SCHEMA_INVALID,
                    f"query split disagrees with the file split ({split})",
                    file=names[0],
                    line=number,
                    field="split",
                )
            provenance = check_provenance(row["provenance"], file=names[0], line=number)
            if provenance["state"] == "rejected":
                raise fail(
                    INELIGIBLE,
                    "a published set must omit rejected queries",
                    file=names[0],
                    line=number,
                )
            carried.queries.append(row)
            carried.categories[query_id] = row["category"]
            carried.splits[query_id] = split

        refuse_duplicates(
            [row["_id"] for row in query_rows],
            what="query row",
            file=names[0],
        )

        documents = read_jsonl(root / names[1])
        for number, row in enumerate(documents, start=1):
            check_document_row(
                row,
                set_id=set_id,
                file=names[1],
                line=number,
                categories=carried.categories,
                query_ids=set(carried.splits),
            )
            if row["provenance"]["state"] not in ELIGIBLE_STATES:
                raise fail(
                    INELIGIBLE,
                    f"a published set carries only verified or adjudicated judgments, "
                    f"not {row['provenance']['state']!r}",
                    file=names[1],
                    line=number,
                )
            if row["query_id"] in carried.splits and carried.splits[row["query_id"]] != split:
                raise fail(
                    SCHEMA_INVALID,
                    "judgment split disagrees with the query split",
                    file=names[1],
                    line=number,
                    field="query_id",
                )
            carried.documents.append(row)
        refuse_duplicates(
            [(row["query_id"], row["document_id"]) for row in documents],
            what="document judgment",
            file=names[1],
        )

        passages = read_jsonl(root / names[2])
        for number, row in enumerate(passages, start=1):
            check_passage_row(
                row,
                set_id=set_id,
                file=names[2],
                line=number,
                query_ids=set(carried.splits),
            )
            if row["provenance"]["state"] not in ELIGIBLE_STATES:
                raise fail(
                    INELIGIBLE,
                    f"a published set carries only verified or adjudicated judgments, "
                    f"not {row['provenance']['state']!r}",
                    file=names[2],
                    line=number,
                )
            carried.passages.append(row)
        refuse_duplicates(
            [(row["query_id"], row["document_id"], row["passage_id"]) for row in passages],
            what="passage judgment",
            file=names[2],
        )

        pool_rows = read_jsonl(root / names[3])
        if pool_rows:
            carried.pools.extend(pool_rows)

    for split in SPLITS:
        actual = sum(1 for value in carried.splits.values() if value == split)
        if not is_int(counts[split]) or counts[split] != actual:
            raise fail(
                SCHEMA_INVALID,
                f"query_counts[{split}] ({counts[split]!r}) does not match the "
                f"{actual} carried queries",
                file="judgment-set.json",
                field="query_counts",
            )
    return carried


def _load_pool(root: Path, carried: Carried, options: Options) -> Pooled:
    pooled = Pooled()
    rows = read_jsonl(root / "pools.draft.jsonl")
    if not rows:
        raise fail(POOL_INVALID, "the pool directory has no pool rows", file="pools.draft.jsonl")

    panel = set(carried.manifest["test_pool_system_ids"])
    allowed = panel | {options.dense_only}
    test_ids = carried.test_ids

    for number, row in enumerate(rows, start=1):
        check_pool_row(
            row,
            file="pools.draft.jsonl",
            line=number,
            query_ids=carried.query_ids,
            corpus_hashes=set(carried.manifest["compatible_corpus_hashes"]),
            depth=options.depth,
        )
        query_id = row["query_id"]
        if options.split == "dev" and query_id in test_ids:
            raise fail(
                POOL_INVALID,
                "a dev pool must not contain a test-split query",
                file="pools.draft.jsonl",
                line=number,
                field="query_id",
            )
        if options.split == "test" and query_id not in test_ids:
            raise fail(
                POOL_INVALID,
                "a test pool must not contain a dev-split query",
                file="pools.draft.jsonl",
                line=number,
                field="query_id",
            )
        if row["origin"] == "run":
            system = row["system_id"]
            if system not in allowed:
                raise fail(
                    POOL_INVALID,
                    f"pool system {system!r} is not in the pooling panel "
                    f"{sorted(allowed)} (sdc-v1's test_pool_system_ids plus the "
                    "dense-only run)",
                    file="pools.draft.jsonl",
                    line=number,
                    field="system_id",
                )
            pooled.systems.add(system)
        pooled.origin_counts[row["origin"]] += 1
        pooled.rows.append(row)

    refuse_duplicates(
        [pool_key(row) for row in rows],
        what="pool row (query, document, passage, origin, run)",
        file="pools.draft.jsonl",
    )

    for name, target in (
        ("qrels.draft.documents.jsonl", pooled.documents),
        ("qrels.draft.passages.jsonl", pooled.passages),
    ):
        for number, row in enumerate(read_jsonl(root / name, required=False), start=1):
            if name.endswith("documents.jsonl"):
                check_document_row(
                    row,
                    set_id=options.set_id,
                    file=name,
                    line=number,
                    categories=carried.categories,
                    query_ids=carried.query_ids,
                )
            else:
                check_passage_row(
                    row,
                    set_id=options.set_id,
                    file=name,
                    line=number,
                    query_ids=carried.query_ids,
                )
            target.append(row)
        key = (
            (lambda row: (row["query_id"], row["document_id"]))
            if name.endswith("documents.jsonl")
            else (lambda row: (row["query_id"], row["document_id"], row["passage_id"]))
        )
        refuse_duplicates([key(row) for row in target], what="pool judgment", file=name)

    summary_path = root / "draft-summary.json"
    if summary_path.is_file():
        summary = read_json(summary_path, "draft-summary.json")
        if not isinstance(summary, dict):
            raise fail(SCHEMA_INVALID, "draft-summary.json must be an object", file="draft-summary.json")
        claimed = summary.get("judgment_set_id")
        if isinstance(claimed, str) and claimed != options.set_id:
            raise fail(
                POOL_INVALID,
                f"the pool was drafted for {claimed!r}, not {options.set_id!r}",
                file="draft-summary.json",
                field="judgment_set_id",
            )
        split = summary.get("split")
        if isinstance(split, str) and split != options.split:
            raise fail(
                POOL_INVALID,
                f"the pool is a {split!r} pool, not {options.split!r}",
                file="draft-summary.json",
                field="split",
            )
        if summary.get("complete") is True:
            judged = {(row["query_id"], row["document_id"]) for row in carried.documents}
            drafted = {(row["query_id"], row["document_id"]) for row in pooled.documents}
            missing = sorted(
                {(row["query_id"], row["document_id"]) for row in rows} - judged - drafted
            )
            if missing:
                raise fail(
                    POOL_INVALID,
                    f"draft-summary.json claims complete, but {len(missing)} pooled "
                    f"pair(s) have no judgment row, e.g. {missing[:5]}",
                    file="qrels.draft.documents.jsonl",
                )

    pooled.judged_pair_count = len(
        {(row["query_id"], row["document_id"]) for row in carried.documents}
        & {(row["query_id"], row["document_id"]) for row in rows}
    )
    return pooled


def _merge(
    carried: Carried, pooled: Pooled, options: Options
) -> tuple[list[dict[str, Any]], list[dict[str, Any]], Counter, Counter]:
    carried_keys = {(row["query_id"], row["document_id"]) for row in carried.documents}
    carried_passage_keys = {
        (row["query_id"], row["document_id"], row["passage_id"]) for row in carried.passages
    }

    for row in pooled.documents:
        key = (row["query_id"], row["document_id"])
        if key in carried_keys:
            raise fail(
                DUPLICATE,
                f"the pool judges {key}, which {carried.set_id} already judged; "
                "a pool adds new pairs only (the review-applied pool must exclude them)",
                file="qrels.draft.documents.jsonl",
            )
    for row in pooled.passages:
        key = (row["query_id"], row["document_id"], row["passage_id"])
        if key in carried_passage_keys:
            raise fail(
                DUPLICATE,
                f"the pool re-judges passage {key}, which {carried.set_id} already judged",
                file="qrels.draft.passages.jsonl",
            )

    documents: list[dict[str, Any]] = []
    excluded_documents: Counter = Counter()
    for row in carried.documents:
        copy = dict(row)
        copy["judgment_set_id"] = options.set_id
        documents.append(copy)
    for row in pooled.documents:
        state = row["provenance"]["state"]
        if state not in ELIGIBLE_STATES:
            excluded_documents[state] += 1
            continue
        copy = dict(row)
        copy["judgment_set_id"] = options.set_id
        documents.append(copy)

    passages: list[dict[str, Any]] = []
    excluded_passages: Counter = Counter()
    for row in carried.passages:
        copy = dict(row)
        copy["judgment_set_id"] = options.set_id
        passages.append(copy)
    for row in pooled.passages:
        state = row["provenance"]["state"]
        if state not in ELIGIBLE_STATES:
            excluded_passages[state] += 1
            continue
        copy = dict(row)
        copy["judgment_set_id"] = options.set_id
        passages.append(copy)

    # A verified document judgment must not cite an evidence passage that is
    # absent, unverified, or grade 0: it would claim coverage the set lacks.
    grades = {
        (row["query_id"], row["document_id"], row["passage_id"]): row["grade"]
        for row in passages
    }
    for row in documents:
        for passage_id in row["evidence_passage_ids"]:
            key = (row["query_id"], row["document_id"], passage_id)
            if grades.get(key, 0) <= 0:
                raise fail(
                    PROVENANCE_INCOMPLETE,
                    f"document judgment for {(row['query_id'], row['document_id'])} "
                    f"claims state {row['provenance']['state']!r} but its evidence "
                    f"passage {passage_id} has no verified positive passage judgment",
                    file="qrels.draft.documents.jsonl",
                    field="evidence_passage_ids",
                )

    documents.sort(key=lambda row: (row["query_id"], row["document_id"]))
    passages.sort(key=lambda row: (row["query_id"], row["document_id"], row["passage_id"]))
    return documents, passages, excluded_documents, excluded_passages


def _unjudged(pooled: Pooled, documents: list[dict[str, Any]]) -> dict[str, Any]:
    pairs = {(row["query_id"], row["document_id"]) for row in pooled.rows}
    judged = {(row["query_id"], row["document_id"]) for row in documents}
    remaining = sorted(pairs - judged)
    per_query = Counter(query_id for query_id, _ in remaining)
    return {
        "pooled_pairs": len(pairs),
        "judged_pairs": len(pairs & judged),
        "already_judged_by_v1": pooled.judged_pair_count,
        "unjudged_pairs": len(remaining),
        "queries_with_unjudged_pairs": len(per_query),
        "unjudged_sample": [list(pair) for pair in remaining[:20]],
        "disclosure": (
            "These pooled pairs have no verified judgment and were not given a "
            "grade; SPEC-0004 5.6 requires an explicit judgment before freeze."
            if remaining
            else "Every pooled pair carries an explicit verified or adjudicated judgment."
        ),
        "_pairs": remaining,
    }


def _panel(carried: Carried, pooled: Pooled, options: Options) -> list[str]:
    panel = list(carried.manifest["test_pool_system_ids"])
    if options.dense_only in pooled.systems and options.dense_only not in panel:
        panel.append(options.dense_only)
    return panel


def _query_bytes(carried: Carried) -> tuple[bytes, dict[str, str]]:
    rows = sorted(carried.queries, key=lambda row: row["_id"])
    data = jsonl_bytes(rows)
    per_split = {
        split: sha256_bytes(jsonl_bytes([row for row in rows if row["split"] == split]))
        for split in SPLITS
    }
    return data, per_split


def _load_exclusions(path: Path, carried: Carried) -> list[dict[str, str]]:
    """Read the orchestrator's recorded query exclusions (dev only)."""

    try:
        rows = [
            json.loads(line)
            for line in path.read_text(encoding="utf-8").splitlines()
            if line.strip()
        ]
    except OSError as exc:
        raise fail(IO_ERROR, f"cannot read: {exc}", file=path.name) from exc
    except json.JSONDecodeError as exc:
        raise fail(SCHEMA_INVALID, "exclusions must be JSONL", file=path.name) from exc
    out: list[dict[str, str]] = []
    seen: set[str] = set()
    for number, row in enumerate(rows, 1):
        if not isinstance(row, dict):
            raise fail(SCHEMA_INVALID, "an exclusion must be an object", file=path.name, line=number)
        query_id, reason = row.get("query_id"), row.get("reason")
        if query_id not in carried.query_ids:
            raise fail(SCHEMA_INVALID, f"{query_id!r} is not a carried query", file=path.name, line=number)
        if query_id in seen:
            raise fail(DUPLICATE, f"{query_id} is excluded twice", file=path.name, line=number)
        if carried.splits.get(query_id) != "dev":
            raise fail(SCHEMA_INVALID, "only dev queries may be excluded", file=path.name, line=number)
        if not isinstance(reason, str) or not reason.strip():
            raise fail(SCHEMA_INVALID, "an exclusion needs a reason", file=path.name, line=number)
        out.append({"query_id": query_id, "reason": reason.strip()})
        seen.add(query_id)
    return out


def _manifest(
    carried: Carried, pooled: Pooled, options: Options, excluded: list[dict[str, str]] | None = None
) -> tuple[dict[str, Any], dict[str, str]]:
    _, per_split = _query_bytes(carried)
    counts = dict(carried.manifest["query_counts"])
    if excluded:
        tally = Counter(carried.splits.values())
        counts = {split: tally.get(split, 0) for split in SPLITS}
    manifest: dict[str, Any] = {
        "schema_version": 1,
        "judgment_set_id": options.set_id,
        "state": options.state,
        "split_seed": carried.manifest["split_seed"],
        "compatible_corpus_hashes": list(carried.manifest["compatible_corpus_hashes"]),
        "query_counts": counts,
        "query_file_sha256": {},
        "file_sha256": {},
        "test_pool_system_ids": _panel(carried, pooled, options),
        "supersedes": carried.set_id,
        "test_exposure": "unexposed",
    }
    carried_excluded = list(carried.manifest.get("excluded_queries") or [])
    all_excluded = carried_excluded + list(excluded or [])
    if all_excluded:
        manifest["excluded_queries"] = all_excluded
    if options.state == "split_frozen":
        published = carried.manifest.get("query_file_sha256") or {}
        if set(published) != set(SPLITS):
            raise fail(
                SCHEMA_INVALID,
                "--v1 does not record both split query hashes; cannot inherit the freeze",
                file="judgment-set.json",
                field="query_file_sha256",
            )
        for split in SPLITS:
            if published[split] != per_split[split] and not excluded:
                raise fail(
                    SCHEMA_INVALID,
                    f"the carried {split} queries do not hash to {carried.set_id}'s "
                    "frozen membership; a new version must not rewrite query assignment",
                    file="queries.draft.jsonl",
                    field="split",
                )
        manifest["query_file_sha256"] = per_split
    return manifest, per_split


def assemble(options: Options) -> dict[str, Any]:
    """Build the set in memory, then (unless dry-run) write it atomically."""

    if options.state not in SET_STATES:
        raise fail(SCHEMA_INVALID, f"--state must be one of {SET_STATES}", field="state")
    if options.split not in SPLITS:
        raise fail(SCHEMA_INVALID, f"--split must be one of {SPLITS}", field="split")
    if not 1 <= options.depth <= 20:
        raise fail(SCHEMA_INVALID, "--depth must be in 1..=20 (SPEC-0004 4.6)", field="depth")
    _require_drafts_root(options.output)

    carried = _load_v1(options.v1)
    if options.set_id == carried.set_id:
        raise fail(
            SCHEMA_INVALID,
            f"--set-id must differ from the superseded set {carried.set_id!r}",
            field="set_id",
        )
    pooled = _load_pool(options.pool, carried, options)
    excluded: list[dict[str, str]] = []
    if options.exclude_queries is not None:
        excluded = _load_exclusions(options.exclude_queries, carried)
        removed = {row["query_id"] for row in excluded}
        carried.queries = [row for row in carried.queries if row["_id"] not in removed]
        carried.documents = [row for row in carried.documents if row["query_id"] not in removed]
        carried.passages = [row for row in carried.passages if row["query_id"] not in removed]
        carried.splits = {key: value for key, value in carried.splits.items() if key not in removed}
        carried.categories = {key: value for key, value in carried.categories.items() if key not in removed}
        pooled.rows = [row for row in pooled.rows if row["query_id"] not in removed]
        pooled.documents = [row for row in pooled.documents if row["query_id"] not in removed]
        pooled.passages = [row for row in pooled.passages if row["query_id"] not in removed]
    documents, passages, excluded_documents, excluded_passages = _merge(
        carried, pooled, options
    )
    if excluded:
        removed = {row["query_id"] for row in excluded}
        documents = [row for row in documents if row["query_id"] not in removed]
        passages = [row for row in passages if row["query_id"] not in removed]
    disclosure = _unjudged(pooled, documents)
    manifest, per_split = _manifest(carried, pooled, options, excluded)

    merged_pools_map: dict[tuple[Any, ...], dict[str, Any]] = {}
    for row in carried.pools:
        if row.get("query_id") in carried.splits:
            merged_pools_map[pool_key(row)] = row
    for row in pooled.rows:
        merged_pools_map[pool_key(row)] = row
    all_pool_rows = [merged_pools_map[k] for k in sorted(merged_pools_map)]

    query_bytes, _ = _query_bytes(carried)
    files = {
        "queries.draft.jsonl": query_bytes,
        "qrels.draft.documents.jsonl": jsonl_bytes(documents),
        "qrels.draft.passages.jsonl": jsonl_bytes(passages),
        "pools.draft.jsonl": jsonl_bytes(all_pool_rows),
        "judgment-set.json": pretty_json_bytes(manifest),
    }

    written: list[str] = []
    if not options.dry_run:
        _write_set(options.output, files, force=options.force)
        written = sorted(files)

    preview: list[str] = []
    if options.published_preview is not None:
        preview_files = _published_files(carried, documents, passages, all_pool_rows)
        if options.dry_run:
            preview = sorted(preview_files)
        else:
            _write_flat(options.published_preview, preview_files, force=options.force)
            preview = sorted(preview_files)

    unjudged_pairs = disclosure.pop("_pairs")
    report: dict[str, Any] = {
        "schema_version": 1,
        "tool": TOOL_ID,
        "judgment_set_id": options.set_id,
        "supersedes": carried.set_id,
        "state": manifest["state"],
        "split": options.split,
        "test_exposure": manifest["test_exposure"],
        "corpus_hash": manifest["compatible_corpus_hashes"][0],
        "test_pool_system_ids": manifest["test_pool_system_ids"],
        "dense_only_observed": options.dense_only in pooled.systems,
        "queries": dict(manifest["query_counts"]),
        "carried": {
            "queries": len(carried.queries),
            "documents": len(carried.documents),
            "passages": len(carried.passages),
        },
        "added": {
            "documents": len(documents) - len(carried.documents),
            "passages": len(passages) - len(carried.passages),
        },
        "excluded_pool_rows": {
            "documents": dict(excluded_documents),
            "passages": dict(excluded_passages),
        },
        "totals": {
            "documents": len(documents),
            "passages": len(passages),
            "pools": len(pooled.rows),
        },
        "pool": {
            "rows": len(pooled.rows),
            "origins": dict(sorted(pooled.origin_counts.items())),
            "systems": sorted(pooled.systems),
            "rows_per_system": dict(
                sorted(Counter(row["system_id"] for row in pooled.rows if row["origin"] == "run").items())
            ),
            "pooled_pairs": disclosure["pooled_pairs"],
            "judged_pairs": disclosure["judged_pairs"],
            "already_judged_by_v1": disclosure["already_judged_by_v1"],
            "unjudged_pairs": disclosure["unjudged_pairs"],
            "queries_with_unjudged_pairs": disclosure["queries_with_unjudged_pairs"],
            "unjudged_sample": disclosure["unjudged_sample"],
            "disclosure": disclosure["disclosure"],
        },
        "query_file_sha256": per_split,
        "dry_run": options.dry_run,
        "written": written,
        "published_preview": preview,
    }
    if options.corpus is not None:
        report["corpus"] = _corpus_crosscheck(options.corpus, manifest, documents, passages)
    if options.report is not None:
        write_bytes(options.report, pretty_json_bytes(report))
    report["unjudged_pairs_detail"] = [list(pair) for pair in unjudged_pairs]
    return report


def _corpus_crosscheck(
    corpus: Path,
    manifest: dict[str, Any],
    documents: list[dict[str, Any]],
    passages: list[dict[str, Any]],
) -> dict[str, Any]:
    """Refuse stale target hashes early when the corpus tree is at hand."""

    corpus_manifest = read_json(corpus / "manifest.json")
    corpus_hash = corpus_manifest.get("corpus_hash") if isinstance(corpus_manifest, dict) else None
    if corpus_hash not in manifest["compatible_corpus_hashes"]:
        raise fail(
            STALE_CORPUS,
            f"{corpus.name} corpus_hash is not listed in compatible_corpus_hashes",
            file="manifest.json",
            field="corpus_hash",
        )
    doc_hashes: dict[str, str] = {}
    for row in read_jsonl(corpus / "corpus.jsonl"):
        metadata = row.get("metadata") if isinstance(row, dict) else None
        if isinstance(row, dict) and isinstance(metadata, dict):
            doc_hashes[row["_id"]] = metadata.get("text_sha256")
    passage_hashes = {
        row["_id"]: row.get("text_sha256")
        for row in read_jsonl(corpus / "passages.jsonl")
        if isinstance(row, dict)
    }
    stale = 0
    for row in documents:
        if doc_hashes.get(row["document_id"]) != row["document_text_sha256"]:
            stale += 1
    for row in passages:
        if passage_hashes.get(row["passage_id"]) != row["passage_text_sha256"]:
            stale += 1
    if stale:
        raise fail(
            STALE_TARGET,
            f"{stale} judgment row(s) do not match the corpus text hashes",
            file="qrels.draft.documents.jsonl",
        )
    return {"corpus_hash": corpus_hash, "documents": len(doc_hashes), "passages": len(passage_hashes)}


def _published_files(
    carried: Carried,
    documents: list[dict[str, Any]],
    passages: list[dict[str, Any]],
    pool_rows: list[dict[str, Any]],
) -> dict[str, bytes]:
    """The split-named files of SPEC-0004 4.3, for inspection only.

    They are not a published set: no ``file_sha256`` is frozen and
    ``judgments validate --allow-draft`` reads the combined draft layout only.
    """

    splits = {query["_id"]: query["split"] for query in carried.queries}
    files: dict[str, bytes] = {}
    for split in SPLITS:
        query_rows = sorted(
            (row for row in carried.queries if row["split"] == split), key=lambda row: row["_id"]
        )
        files[f"queries.{split}.jsonl"] = jsonl_bytes(query_rows)
        files[f"qrels.{split}.documents.jsonl"] = jsonl_bytes(
            row for row in documents if splits.get(row["query_id"]) == split
        )
        files[f"qrels.{split}.passages.jsonl"] = jsonl_bytes(
            row for row in passages if splits.get(row["query_id"]) == split
        )
        files[f"pools.{split}.jsonl"] = jsonl_bytes(
            sorted(
                (row for row in pool_rows if splits.get(row["query_id"]) == split),
                key=pool_key,
            )
        )
    return files


def _write_set(output: Path, files: dict[str, bytes], *, force: bool) -> None:
    parent = output.parent
    parent.mkdir(parents=True, exist_ok=True)
    temporary = parent / f".{output.name}.tmp"
    if temporary.exists():
        shutil.rmtree(temporary)
    temporary.mkdir()
    try:
        for name, data in files.items():
            write_bytes(temporary / name, data)
        if output.exists():
            if not force:
                raise fail(
                    OUTPUT_EXISTS,
                    f"output already exists: {output.name} (refusing to overwrite)",
                    file=output.name,
                )
            extra = {entry.name for entry in output.iterdir()} - OWNED_FILES
            if extra:
                raise fail(
                    OUTPUT_EXISTS,
                    f"refusing to replace {output.name}: it holds entries this tool "
                    f"does not own: {sorted(extra)}",
                    file=output.name,
                )
            shutil.rmtree(output)
        temporary.rename(output)
    except BaseException:
        shutil.rmtree(temporary, ignore_errors=True)
        raise


def _write_flat(output: Path, files: dict[str, bytes], *, force: bool) -> None:
    if output.exists() and any(output.iterdir()) and not force:
        raise fail(
            OUTPUT_EXISTS,
            f"preview directory already exists and is not empty: {output.name}",
            file=output.name,
        )
    output.mkdir(parents=True, exist_ok=True)
    for name, data in files.items():
        write_bytes(output / name, data)


def load_set(path: Path) -> tuple[dict[str, Any], dict[str, list[dict[str, Any]]]]:
    """Read a set in either layout, for :mod:`sdc_v2.check`."""

    manifest = read_json(path / "judgment-set.json")
    if not isinstance(manifest, dict):
        raise fail(SCHEMA_INVALID, "judgment-set.json must be an object", file="judgment-set.json")
    state = manifest.get("state")
    rows: dict[str, list[dict[str, Any]]] = {"queries": [], "documents": [], "passages": [], "pools": []}
    if state in SET_STATES:
        rows["queries"] = read_jsonl(path / DRAFT_FILES[0])
        rows["documents"] = read_jsonl(path / DRAFT_FILES[1], required=False)
        rows["passages"] = read_jsonl(path / DRAFT_FILES[2], required=False)
        rows["pools"] = read_jsonl(path / DRAFT_FILES[3], required=False)
    else:
        for split in SPLITS:
            rows["queries"].extend(read_jsonl(path / f"queries.{split}.jsonl", required=False))
            rows["documents"].extend(
                read_jsonl(path / f"qrels.{split}.documents.jsonl", required=False)
            )
            rows["passages"].extend(
                read_jsonl(path / f"qrels.{split}.passages.jsonl", required=False)
            )
            rows["pools"].extend(read_jsonl(path / f"pools.{split}.jsonl", required=False))
    return manifest, rows


def dumps_report(report: dict[str, Any]) -> str:
    return json.dumps(report, sort_keys=True, indent=2)


def state_counts(manifest: dict[str, Any], rows: dict[str, list[dict[str, Any]]]) -> dict[str, Any]:
    states: Counter = Counter()
    for row in rows["documents"] + rows["passages"]:
        provenance = row.get("provenance")
        if isinstance(provenance, dict):
            states[provenance.get("state")] += 1
        else:
            states["<missing>"] += 1
    return {
        "state": manifest.get("state"),
        "record_states": {str(key): value for key, value in sorted(states.items(), key=str)},
        "record_states_known": set(states) <= set(RECORD_STATES),
    }
