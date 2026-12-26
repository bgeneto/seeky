"""The lists of ``seeky-bench blind`` as runs, and the passages of their hits.

A file of lists has, for each query, the files that a system shows, in order.
The place of a file is its rank. Its hits say which part of a long file the
system found, so that a request holds that part and not the whole file.
"""

from __future__ import annotations

import json
from dataclasses import dataclass, replace
from functools import lru_cache
from pathlib import Path

from .draft import DraftError, stream_jsonl
from .judge import Document
from .pool import PoolError, PoolRow, RunSpec
from .words import words

LISTS_KIND = "blind_lists"
# The most characters of the passages of one file in a request.
FILE_CHARS = 8000


@dataclass(frozen=True)
class ListedFile:
    query_id: str
    document_id: str
    rank: int
    hits: tuple[tuple[int, str], ...]  # (start, snippet)


@dataclass(frozen=True)
class Lists:
    depth: int
    files: tuple[ListedFile, ...]


def corpus_paths(corpus_dir: Path) -> dict[str, str]:
    """``relative_path`` to document id."""

    try:
        return {row["metadata"]["relative_path"]: row["_id"] for row in stream_jsonl(corpus_dir / "corpus.jsonl")}
    except (KeyError, TypeError) as exc:
        raise DraftError("corpus.jsonl: a row without _id and metadata.relative_path") from exc


def lists_data(path: Path) -> dict:
    """The JSON object of a file of lists."""

    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except OSError as exc:
        raise PoolError(f"cannot read lists {path.name}: {exc}") from exc
    except ValueError as exc:
        raise PoolError(f"{path.name}: malformed lists") from exc
    if not isinstance(data, dict) or data.get("kind") != LISTS_KIND:
        raise PoolError(f"{path.name} is not a file of lists of seeky-bench blind")
    return data


def listed_document(entry: dict, paths: dict[str, str]) -> str | None:
    """The corpus document of a list entry: an indexed folder and a path below it."""

    parts = f"{entry['folder']}/{entry['path']}".replace("\\", "/").split("/")
    for start in range(len(parts)):
        found = paths.get("/".join(parts[start:]))
        if found is not None:
            return found
    return None


def read_lists(path: Path, paths: dict[str, str], queries: dict[str, dict]) -> Lists:
    """Every file of the lists as a corpus document; refuses what the set or the corpus does not have.

    A message names a query and a place, never a path or a text: lists can also
    be made from the index of a person.
    """

    data = lists_data(path)
    if data.get("schema_version") != 1:
        raise PoolError(f"{path.name} has lists of another schema version")
    listed: list[ListedFile] = []
    seen_queries: set[str] = set()
    try:
        depth = int(data["depth"])
        for query in data["queries"]:
            query_id, text = query["id"], query["text"]
            if query_id not in queries:
                raise PoolError(f"{path.name}: query {query_id!r}, which the set does not have")
            if query_id in seen_queries:
                raise PoolError(f"{path.name}: query {query_id} is there twice")
            seen_queries.add(query_id)
            if text != queries[query_id]["text"]:
                raise PoolError(f"{path.name}: query {query_id} has another text than in the set")
            documents: set[str] = set()
            for rank, item in enumerate(query["files"], 1):
                document_id = listed_document(item, paths)
                if document_id is None:
                    raise PoolError(f"{path.name}: query {query_id}, place {rank}: a file the corpus does not have")
                if document_id in documents:
                    raise PoolError(f"{path.name}: query {query_id}, place {rank}: a document listed twice")
                documents.add(document_id)
                hits = tuple((int(hit["start"]), str(hit["snippet"])) for hit in item["hits"])
                listed.append(ListedFile(query_id, document_id, rank, hits))
    except PoolError:
        raise
    except (KeyError, TypeError, ValueError, AttributeError) as exc:
        raise PoolError(f"{path.name}: malformed lists") from exc
    return Lists(depth, tuple(listed))


def pool_rows(spec: RunSpec, lists: Lists, depth: int, corpus_hash: str) -> list[PoolRow]:
    """The rows that a TREC run of the same files would give."""

    if lists.depth < depth:
        raise PoolError(f"{spec.path.name} has lists of {lists.depth} files; the pool needs {depth}")
    return [
        PoolRow(item.query_id, item.document_id, spec.run_id, spec.system_id, item.rank, corpus_hash)
        for item in lists.files
        if item.rank <= depth
    ]


def hits_by_pair(all_lists: list[Lists]) -> dict[tuple[str, str], list[tuple[int, str]]]:
    hits: dict[tuple[str, str], list[tuple[int, str]]] = {}
    for lists in all_lists:
        for item in lists.files:
            hits.setdefault((item.query_id, item.document_id), []).extend(item.hits)
    return hits


@lru_cache(maxsize=None)
def _word_set(text: str) -> frozenset[str]:
    return frozenset(words(text))


def _passage_of_hit(passages: list[tuple[str, str]], offsets: list[int], start: int, snippet: str) -> int:
    """The passage with most words of the snippet; then the one nearest to the start.

    The offsets of the application are of its own extraction and its passages
    are cut in another way, so neither can be taken as they are.
    """

    wanted = _word_set(snippet)
    return max(
        range(len(passages)),
        key=lambda index: (len(wanted & _word_set(passages[index][1])), -abs(offsets[index] - start)),
    )


def excerpt(
    passages: list[tuple[str, str]],
    hits: list[tuple[int, str]],
    first: tuple[str, ...],
    file_chars: int,
    passage_chars: int,
) -> set[str] | None:
    """The passages to send of a file that does not fit; ``None`` when the whole file fits.

    ``first`` (what a draft already cites), then the passages of the hits, then
    their neighbours, up to ``file_chars``, each passage counted as at most
    ``passage_chars``. A file without any of them sends its start.
    """

    if sum(len(text) for _, text in passages) <= file_chars:
        return None
    offsets, offset = [], 0
    for _, text in passages:
        offsets.append(offset)
        offset += len(text) + 2
    position = {passage_id: index for index, (passage_id, _) in enumerate(passages)}
    found = [position[passage_id] for passage_id in first if passage_id in position]
    found += [_passage_of_hit(passages, offsets, start, snippet) for start, snippet in hits]
    wanted = found + [index + step for index in found for step in (-1, 1)]
    chosen: set[int] = set()
    budget = file_chars
    for index in wanted or range(len(passages)):
        if index in chosen or not 0 <= index < len(passages):
            continue
        size = min(len(passages[index][1]), passage_chars)
        if size > budget:
            break
        budget -= size
        chosen.add(index)
    return {passages[index][0] for index in chosen}


def excerpt_documents(
    targets: list[tuple[str, str]],
    documents: dict[str, Document],
    hits: dict[tuple[str, str], list[tuple[int, str]]],
    file_chars: int,
    passage_chars: int,
) -> dict[tuple[str, str], Document]:
    """For each pair with a file that does not fit, the file as it is sent."""

    passage_chars = min(passage_chars, file_chars)
    shown = {}
    for pair in targets:
        document = documents[pair[1]]
        passages = [(pid, text) for pid, _, text in document.passages]
        chosen = excerpt(passages, hits.get(pair, []), (), file_chars, passage_chars)
        if chosen is not None:
            shown[pair] = replace(
                document,
                excerpt=True,
                passages=tuple(
                    (pid, sha, text[:passage_chars]) for pid, sha, text in document.passages if pid in chosen
                ),
            )
    return shown
