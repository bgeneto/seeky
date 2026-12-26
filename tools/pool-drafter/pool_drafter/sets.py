"""A judgment set as the tool reads it: published, or still a draft.

A draft or split-frozen set (SPEC-0004 4.7) keeps every record in one file, and
``split`` in the row says where it goes. A published set has one file per split.
"""

from __future__ import annotations

import json
from dataclasses import dataclass
from pathlib import Path

from .draft import DraftError, load_jsonl, stream_jsonl
from .pool import PoolError, load_judged

SPLITS = ("dev", "test")
DRAFT_STATES = ("draft", "split_frozen")


@dataclass(frozen=True)
class JudgmentSet:
    root: Path
    manifest: dict
    is_draft: bool
    splits: tuple[str, ...]
    queries: dict[str, dict]  # every query of the set
    scope: dict[str, dict]  # those of the chosen splits and kinds
    run_ids: frozenset[str]  # the query ids that a TREC run may name

    @property
    def one_copy_per_family(self) -> bool:
        """A desk draft set: a copy answers a question as much as its file does."""

        return self.is_draft and self.manifest.get("split_by") == "family"

    def judgment_files(self) -> list[Path]:
        if self.is_draft:
            # A draft has no judgment file before its first judgment.
            path = self.root / "qrels.draft.documents.jsonl"
            return [path] if path.exists() else []
        return [self.root / f"qrels.{split}.documents.jsonl" for split in self.splits]

    def judged(self) -> set[tuple[str, str]]:
        """The pairs that the set already judges."""

        return set().union(*(load_judged(path) for path in self.judgment_files()))

    def targets(self) -> set[tuple[str, str]]:
        """The judged pairs with a grade above 0, of the queries in scope."""

        return {
            (row["query_id"], row["document_id"])
            for path in self.judgment_files()
            for row in stream_jsonl(path)
            if row["grade"] > 0 and row["query_id"] in self.scope
        }


def load_set(root: Path, split: str, kinds: tuple[str, ...] | None = None) -> JudgmentSet:
    manifest = json.loads((root / "judgment-set.json").read_text(encoding="utf-8"))
    splits = SPLITS if split == "all" else (split,)
    is_draft = manifest.get("state") in DRAFT_STATES
    if is_draft:
        queries = {row["_id"]: row for row in load_jsonl(root / "queries.draft.jsonl")}
        unsplit = sorted(query_id for query_id, row in queries.items() if row.get("split") not in SPLITS)
        if unsplit:
            raise DraftError(f"queries of a draft need a split of dev or test: {unsplit[:5]}")
        chosen = {query_id: row for query_id, row in queries.items() if row["split"] in splits}
        run_ids = frozenset(queries)
    else:
        chosen, queries = {}, {}
        for name in SPLITS:
            path = root / f"queries.{name}.jsonl"
            if name not in splits and not path.exists():
                continue
            rows = {row["_id"]: row for row in load_jsonl(path)}
            queries.update(rows)
            if name in splits:
                chosen.update(rows)
        run_ids = frozenset(chosen)
    scope = {query_id: row for query_id, row in chosen.items() if kinds is None or row.get("kind") in kinds}
    return JudgmentSet(root, manifest, is_draft, splits, queries, scope, run_ids)


def first_copies(pairs: list[tuple[str, str]], metadata: dict[str, dict]) -> dict[tuple[str, str], str]:
    """For each (query, file) pair, the copy of the file that is judged for all of them.

    Copies have one ``content_sha256``. The first is that of the smallest document ID.
    """

    first: dict[tuple[str, str], str] = {}
    chosen = {}
    for query_id, document_id in sorted(set(pairs)):
        content = metadata[document_id].get("content_sha256")
        if not content:
            raise PoolError(f"{document_id} has no content_sha256 in the corpus")
        chosen[query_id, document_id] = first.setdefault((query_id, content), document_id)
    return chosen


def hits_of_copies(hits: dict, first: dict[tuple[str, str], str]) -> dict:
    """What the lists found in any copy of a file, on the copy that is judged."""

    merged = dict(hits)
    for (query_id, document_id), asked in sorted(first.items()):
        if document_id != asked:
            found = merged.get((query_id, asked), [])
            merged[query_id, asked] = found + [h for h in hits.get((query_id, document_id), []) if h not in found]
    return merged


def write_pool_draft(judgment_set: JudgmentSet, query_ids: set[str], output: Path) -> None:
    """What ``qrels-drafter apply-review`` reads beside the judgments of a pool."""

    manifest = {
        "schema_version": 1,
        "judgment_set_id": judgment_set.manifest["judgment_set_id"],
        "state": "draft",
        "compatible_corpus_hashes": judgment_set.manifest["compatible_corpus_hashes"],
    }
    (output / "judgment-set.json").write_text(
        json.dumps(manifest, indent=2, sort_keys=True) + "\n", encoding="utf-8", newline="\n"
    )
    with (output / "queries.draft.jsonl").open("w", encoding="utf-8", newline="\n") as handle:
        for query_id in sorted(query_ids):
            row = judgment_set.queries[query_id]
            handle.write(json.dumps(row, ensure_ascii=False, sort_keys=True, separators=(",", ":")) + "\n")
