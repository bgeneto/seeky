"""Build the draft working set that ``qrels_drafter apply-review`` needs.

The real pipeline is:

1. ``pool-drafter`` writes the depth-20 pool and one draft judgment per unjudged
   pooled pair (``pools.draft.jsonl``, ``qrels.draft.*.jsonl``,
   ``responses.jsonl``, ``draft-summary.json``);
2. a reviewer of another model family produces a prompt-v1 log, and
   ``qrels_drafter apply-review`` rewrites the *draft set* it reviews;
3. ``sdc_v2 assemble`` turns the reviewed set plus ``sdc-v1`` into the ``sdc-v2``
   draft and ``sdc_v2 check`` validates it.

Step 2 needs a state-``draft`` judgment set: ``judgment-set.json`` plus
``queries.draft.jsonl``, ``qrels.draft.*.jsonl`` and ``pools.draft.jsonl``.
``pool-drafter`` writes only the last three. This module writes the working set:

* the ``sdc-v1`` queries of the pooled split, presented as ``state: draft`` with
  an empty ``verified_by`` (``apply-review`` promotes only draft records, and its
  ``reject`` verdict needs a draft query), keeping each row's original
  ``drafted_by`` and ``llm_prompt_sha256``/``tool_config_sha256``;
* the pool's ``qrels.draft.*`` and ``pools.draft.jsonl`` copied byte for byte, so
  every judgment stays ``state: draft`` with no grade touched;
* a header carrying ``sdc-v1``'s corpus hash and split seed, ``supersedes:
  sdc-v1``, and ``state: draft``.

Nothing is verified and no grade is invented here. The output is *not*
benchmark-eligible: it merely gives ``apply-review`` a valid draft set.
"""

from __future__ import annotations

import shutil
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from . import TOOL_ID
from .assemble import (
    DENSE_ONLY_SYSTEM_ID,
    OWNED_FILES,
    Carried,
    _load_v1,
    _require_drafts_root,
)
from .errors import INELIGIBLE, IO_ERROR, OUTPUT_EXISTS, POOL_INVALID, SCHEMA_INVALID, fail
from .jsonio import jsonl_bytes, pretty_json_bytes, read_jsonl, write_bytes
from .schema import (
    SPLITS,
    check_document_row,
    check_passage_row,
    check_pool_row,
    check_provenance,
    pool_key,
    refuse_duplicates,
)

#: The pool files copied unchanged into the working set.
POOL_FILES = (
    "qrels.draft.documents.jsonl",
    "qrels.draft.passages.jsonl",
    "pools.draft.jsonl",
)


@dataclass(frozen=True)
class PrepareOptions:
    v1: Path
    pool: Path
    output: Path
    set_id: str = "sdc-v2"
    split: str = "dev"
    depth: int = 20
    dense_only: str = DENSE_ONLY_SYSTEM_ID
    corpus: Path | None = None
    review: Path | None = None
    reviewer: str | None = None
    force: bool = False
    dry_run: bool = False
    report: Path | None = None


def _draft_query(row: dict[str, Any]) -> dict[str, Any]:
    """Present a carried query as the draft ``apply-review`` must see."""

    copy = dict(row)
    provenance = dict(row["provenance"])
    provenance["state"] = "draft"
    provenance["verified_by"] = []
    provenance["adjudicated_by"] = None
    check_provenance(provenance, file="queries.draft.jsonl")
    copy["provenance"] = provenance
    return copy


def _check_pool(root: Path, carried: Carried, options: PrepareOptions) -> dict[str, Any]:
    """Validate the fresh pool and refuse anything a review already touched."""

    rows = read_jsonl(root / "pools.draft.jsonl")
    if not rows:
        raise fail(POOL_INVALID, "the pool directory has no pool rows", file="pools.draft.jsonl")
    allowed = set(carried.manifest["test_pool_system_ids"]) | {options.dense_only}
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
                "a dev working set must not pool a test-split query",
                file="pools.draft.jsonl",
                line=number,
                field="query_id",
            )
        if options.split == "test" and query_id not in test_ids:
            raise fail(
                POOL_INVALID,
                "a test working set must not pool a dev-split query",
                file="pools.draft.jsonl",
                line=number,
                field="query_id",
            )
        if row["origin"] == "run" and row["system_id"] not in allowed:
            raise fail(
                POOL_INVALID,
                f"pool system {row['system_id']!r} is not in the pooling panel "
                f"{sorted(allowed)}",
                file="pools.draft.jsonl",
                line=number,
                field="system_id",
            )
    refuse_duplicates(
        [pool_key(row) for row in rows],
        what="pool row (query, document, passage, origin, run)",
        file="pools.draft.jsonl",
    )

    documents = read_jsonl(root / "qrels.draft.documents.jsonl", required=False)
    passages = read_jsonl(root / "qrels.draft.passages.jsonl", required=False)
    for number, row in enumerate(documents, start=1):
        check_document_row(
            row,
            set_id=options.set_id,
            file="qrels.draft.documents.jsonl",
            line=number,
            categories=carried.categories,
            query_ids=carried.query_ids,
        )
    for number, row in enumerate(passages, start=1):
        check_passage_row(
            row,
            set_id=options.set_id,
            file="qrels.draft.passages.jsonl",
            line=number,
            query_ids=carried.query_ids,
        )
    refuse_duplicates(
        [(row["query_id"], row["document_id"]) for row in documents],
        what="pool document judgment",
        file="qrels.draft.documents.jsonl",
    )
    refuse_duplicates(
        [(row["query_id"], row["document_id"], row["passage_id"]) for row in passages],
        what="pool passage judgment",
        file="qrels.draft.passages.jsonl",
    )

    # A working set is pre-review by construction: a verified row means the
    # review already ran, and `assemble` is the right next step instead.
    for name, rows_to_check in (
        ("qrels.draft.documents.jsonl", documents),
        ("qrels.draft.passages.jsonl", passages),
    ):
        for number, row in enumerate(rows_to_check, start=1):
            state = row["provenance"]["state"]
            if state != "draft":
                raise fail(
                    INELIGIBLE,
                    f"the pool already carries a {state!r} judgment; a working set "
                    "is pre-review (apply-review rewrites draft rows only), so use "
                    "`sdc_v2 assemble` on a reviewed pool instead",
                    file=name,
                    line=number,
                    field="provenance.state",
                )
    return {
        "rows": rows,
        "documents": documents,
        "passages": passages,
        "systems": sorted({row["system_id"] for row in rows if row["origin"] == "run"}),
    }


def next_command(options: PrepareOptions) -> str:
    """The exact ``apply-review`` invocation, with placeholders left visible."""

    corpus = str(options.corpus) if options.corpus is not None else "<sdc-s tree>"
    review = str(options.review) if options.review is not None else "<review log>"
    reviewer = options.reviewer or "llm:<model-id>@<immutable-revision>"
    return (
        "python -m qrels_drafter apply-review "
        f"--corpus {corpus} --set {options.output} "
        f"--review {review} --reviewer {reviewer}"
    )


def prepare_review(options: PrepareOptions) -> dict[str, Any]:
    """Write the draft working set for ``apply-review`` (or only report it)."""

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
    pool = _check_pool(options.pool, carried, options)

    queries = [_draft_query(row) for row in carried.queries if row["split"] == options.split]
    if not queries:
        raise fail(
            INELIGIBLE,
            f"--v1 carries no {options.split} queries",
            file="judgment-set.json",
            field="split",
        )
    queries.sort(key=lambda row: row["_id"])

    manifest: dict[str, Any] = {
        "schema_version": 1,
        "judgment_set_id": options.set_id,
        "state": "draft",
        "split_seed": carried.manifest["split_seed"],
        "compatible_corpus_hashes": list(carried.manifest["compatible_corpus_hashes"]),
        "query_counts": {
            "dev": len(queries) if options.split == "dev" else 0,
            "test": len(queries) if options.split == "test" else 0,
        },
        "query_file_sha256": {},
        "file_sha256": {},
        "test_pool_system_ids": list(carried.manifest["test_pool_system_ids"]),
        "supersedes": carried.set_id,
        "test_exposure": "unexposed",
    }

    # The pool's three files are copied byte for byte: "unchanged" means the
    # reviewer sees exactly what pool-drafter wrote.
    copied: dict[str, bytes] = {}
    for name in POOL_FILES:
        path = options.pool / name
        try:
            copied[name] = path.read_bytes()
        except OSError as exc:
            if name != "pools.draft.jsonl":
                # A pool with every pair already judged has no qrels files.
                copied[name] = b""
                continue
            raise fail(IO_ERROR, f"cannot read: {exc}", file=name) from exc

    files: dict[str, bytes] = {
        "queries.draft.jsonl": jsonl_bytes(queries),
        "judgment-set.json": pretty_json_bytes(manifest),
        **copied,
    }

    written: list[str] = []
    if not options.dry_run:
        _write_working_set(options.output, files, force=options.force)
        written = sorted(files)

    report: dict[str, Any] = {
        "schema_version": 1,
        "tool": TOOL_ID,
        "judgment_set_id": options.set_id,
        "supersedes": carried.set_id,
        "state": "draft",
        "split": options.split,
        "output": str(options.output),
        "corpus_hash": manifest["compatible_corpus_hashes"][0],
        "queries": dict(manifest["query_counts"]),
        "judgments": {
            "documents": len(pool["documents"]),
            "passages": len(pool["passages"]),
            "states": {"draft": len(pool["documents"]) + len(pool["passages"])},
        },
        "pools": len(pool["rows"]),
        "systems": pool["systems"],
        "next_command": next_command(options),
        "dry_run": options.dry_run,
        "written": written,
    }
    if options.report is not None:
        write_bytes(options.report, pretty_json_bytes(report))
    return report


def format_report(report: dict[str, Any]) -> str:
    states = ", ".join(
        f"{count} {state}" for state, count in sorted(report["judgments"]["states"].items())
    )
    lines = [
        f"{report['judgment_set_id']} working set ({report['state']}): "
        f"{report['queries']['dev']} dev / {report['queries']['test']} test queries, "
        f"{report['judgments']['documents']} document and "
        f"{report['judgments']['passages']} passage pool judgments ({states}), "
        f"{report['pools']} pool rows",
        f"  set: {report['output']}",
        f"  supersedes: {report['supersedes']} -- corpus hash {report['corpus_hash']}",
        "next (not run):",
        f"  {report['next_command']}",
    ]
    if report["dry_run"]:
        lines.append("dry run: nothing was written")
    return "\n".join(lines)


def _write_working_set(output: Path, files: dict[str, bytes], *, force: bool) -> None:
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
