"""Depth-k run pooling against an existing judgment set (SPEC-0004 R24, 5.6).

Reads TREC runs, keeps ranks 1..depth, and splits the union into the pairs
the judgment set already covers and the pairs that still need a judgment.
Pure and deterministic: no network, no clock.
"""

from __future__ import annotations

import argparse
import json
from dataclasses import dataclass
from pathlib import Path


# The kinds of question that other files may answer too (SPEC-0004 R31).
POOL_KINDS = ("conceptual", "two_languages", "code")


class PoolError(ValueError):
    pass


def parse_kinds(text: str) -> tuple[str, ...]:
    """The ``--kinds`` argument."""

    kinds = tuple(part.strip() for part in text.split(",") if part.strip())
    if not kinds or set(kinds) - set(POOL_KINDS):
        raise argparse.ArgumentTypeError(f"choose among {','.join(POOL_KINDS)}")
    return kinds


@dataclass(frozen=True)
class RunSpec:
    system_id: str
    path: Path
    run_id: str | None = None  # overrides the TREC tag column when given


@dataclass(frozen=True)
class PoolRow:
    query_id: str
    document_id: str
    run_id: str
    system_id: str
    rank: int
    corpus_hash: str

    def as_dict(self) -> dict:
        # Document-only systems: passage_id is null (SPEC-0004 4.6).
        return {
            "corpus_hash": self.corpus_hash,
            "document_id": self.document_id,
            "origin": "run",
            "passage_id": None,
            "query_id": self.query_id,
            "rank": self.rank,
            "run_id": self.run_id,
            "system_id": self.system_id,
        }

    def sort_key(self) -> tuple:
        # (query, document, passage, origin, run) with null as "" (SPEC-0004 4.6).
        return (self.query_id, self.document_id, "", "run", self.run_id)


def parse_run_spec(text: str, flag: str = "--run") -> RunSpec:
    """``SYSTEM_ID=PATH`` or ``SYSTEM_ID:RUN_ID=PATH``."""

    label, sep, path = text.partition("=")
    system_id, _, run_id = label.partition(":")
    if not sep or not system_id.strip() or not path.strip() or (":" in label and not run_id.strip()):
        raise PoolError(f"{flag} must be SYSTEM_ID[:RUN_ID]=PATH, got {text!r}")
    return RunSpec(system_id.strip(), Path(path.strip()), run_id.strip() or None)


def read_run(spec: RunSpec, depth: int, corpus_hash: str) -> list[PoolRow]:
    """Rows of one TREC run through ``depth``; refuses malformed lines."""

    if depth < 1 or depth > 20:
        raise PoolError("depth must be in 1..=20 (SPEC-0004 4.6)")
    try:
        lines = spec.path.read_text(encoding="utf-8").splitlines()
    except OSError as exc:
        raise PoolError(f"cannot read run {spec.path.name}: {exc}") from exc
    rows: list[PoolRow] = []
    seen: set[tuple[str, str]] = set()
    for number, line in enumerate(lines, 1):
        if not line.strip():
            continue
        parts = line.split()
        if len(parts) != 6:
            raise PoolError(f"{spec.path.name}:{number}: a TREC run line has 6 fields")
        query_id, _q0, document_id, rank_text, _score, run_tag = parts
        run_id = spec.run_id or run_tag
        try:
            rank = int(rank_text)
        except ValueError as exc:
            raise PoolError(f"{spec.path.name}:{number}: rank is not an integer") from exc
        if rank < 1:
            raise PoolError(f"{spec.path.name}:{number}: rank must be 1 or higher")
        if (query_id, document_id) in seen:
            raise PoolError(f"{spec.path.name}:{number}: document repeated for the query")
        seen.add((query_id, document_id))
        if rank <= depth:
            rows.append(PoolRow(query_id, document_id, run_id, spec.system_id, rank, corpus_hash))
    return rows


def load_judged(qrels_path: Path) -> set[tuple[str, str]]:
    """(query_id, document_id) pairs with any judgment, grade 0 included."""

    judged: set[tuple[str, str]] = set()
    with qrels_path.open(encoding="utf-8") as handle:
        for number, line in enumerate(handle, 1):
            if not line.strip():
                continue
            try:
                row = json.loads(line)
                judged.add((row["query_id"], row["document_id"]))
            except (json.JSONDecodeError, KeyError, TypeError) as exc:
                raise PoolError(f"{qrels_path.name}:{number}: malformed qrels row") from exc
    return judged


@dataclass
class Pool:
    rows: list[PoolRow]
    targets: list[tuple[str, str]]  # unjudged (query_id, document_id), sorted
    judged_hits: int

    def summary(self) -> dict:
        per_system: dict[str, int] = {}
        for row in self.rows:
            per_system[row.system_id] = per_system.get(row.system_id, 0) + 1
        pairs = {(row.query_id, row.document_id) for row in self.rows}
        return {
            "pool_rows": len(self.rows),
            "rows_per_system": dict(sorted(per_system.items())),
            "unique_pairs": len(pairs),
            "already_judged_pairs": self.judged_hits,
            "pairs_to_draft": len(self.targets),
            "queries_with_targets": len({query for query, _ in self.targets}),
        }


def build_pool(
    runs: list[RunSpec],
    depth: int,
    corpus_hash: str,
    judged: set[tuple[str, str]],
    queries: set[str] | None = None,
    scope: set[str] | None = None,
    listed: list[tuple[RunSpec, list[PoolRow]]] = (),
) -> Pool:
    """``runs`` are TREC files; ``listed`` are files that another reader turned into rows.

    A run may name only ``queries``. Rows of a query outside ``scope`` are left out.
    """

    sources = [(spec, None) for spec in runs] + list(listed)
    if not sources:
        raise PoolError("at least one --run or --lists is required")
    if len({spec.path.resolve() for spec, _ in sources}) != len(sources):
        raise PoolError("the same run file is given twice")
    rows: list[PoolRow] = []
    owner: dict[str, Path] = {}
    for spec, read in sources:
        run_rows = read_run(spec, depth, corpus_hash) if read is None else read
        if read is None and queries is not None:
            unknown = sorted({row.query_id for row in run_rows} - queries)
            if unknown:
                raise PoolError(f"run query ids absent from the judgment set: {unknown[:5]}")
        for run_id in {row.run_id for row in run_rows}:
            # run_id is part of the pool uniqueness key (SPEC-0004 4.6): two
            # runs sharing one would silently drop rows.
            if owner.setdefault(run_id, spec.path) != spec.path:
                raise PoolError(f"run_id {run_id!r} is used by two runs; give one SYSTEM_ID:RUN_ID=PATH")
        rows.extend(row for row in run_rows if scope is None or row.query_id in scope)
    keys: dict[tuple, PoolRow] = {}
    for row in rows:
        keys.setdefault(row.sort_key(), row)
    ordered = [keys[key] for key in sorted(keys)]
    pairs = sorted({(row.query_id, row.document_id) for row in ordered})
    targets = [pair for pair in pairs if pair not in judged]
    return Pool(ordered, targets, len(pairs) - len(targets))
