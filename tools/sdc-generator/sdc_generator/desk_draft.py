"""``judgments draft``: a draft of ``sdc-desk-v1`` (SPEC-0004-R30 to R32) from
the questions that ``seeky-bench desk-questions`` made, and from those that a
model wrote.

A draft is candidate data: nothing in it is verified (ADR-0026). It has no two
questions with one text, since ``freeze-split`` refuses them.
"""

from __future__ import annotations

import os
import shutil
from collections import Counter
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from .errors import (
    IO_ERROR,
    OUTPUT_EXISTS,
    PROVENANCE_INCOMPLETE,
    QREL_TARGET_STALE,
    SCHEMA_INVALID,
    SdcError,
)
from .jsonio import (
    jsonl_bytes,
    load_json_bytes,
    read_jsonl_file,
    sha256_bytes,
    write_bytes,
    write_json_file,
)
from .judgments import (
    _EMPTY_TEXT_SHA256,
    _is_hex,
    _LLM,
    DRAFT_FILES,
    KINDS,
    LLM_PROVENANCE_KEY,
    NEGATIVE_DRAFT_FILE,
    NEGATIVE_REASONS,
    NO_ANSWER,
    SPLITS,
    TOOL_PROVENANCE_KEY,
    _Corpus,
    _is_under_drafts,
    _load_corpus,
    _question_text,
    family_splits,
    negative_split,
    validate_judgment_set,
)

DRAFTER = "tool:desk-questions@1"
# SPEC-0004-R31: a model writes these kinds, not a rule.
WRITTEN_KINDS = ("conceptual", "two_languages", "code")
_FILE_KEYS = {
    "schema_version",
    "kind",
    "corpus_id",
    "corpus_hash",
    "seed",
    "per_kind",
    "questions",
    "without_answer",
}
_QUESTION_KEYS = {"kind", "text", "language", "answer", "target_document_ids", "evidence"}
# The file of a model also names the model and its prompt.
_MODEL_KEYS = {"drafted_by", LLM_PROVENANCE_KEY}
_NEGATIVE_KEYS = {"reason", "text", "language"}


def _bad(message: str, file: str, *, line: int | None = None, field: str | None = None) -> None:
    raise SdcError(SCHEMA_INVALID, message, file=file, line=line, field=field)


def _object(value: Any, keys: set[str], file: str, line: int | None = None) -> dict[str, Any]:
    if not isinstance(value, dict) or set(value) != keys:
        _bad(f"field mismatch: expected {sorted(keys)}", file, line=line)
    return value


@dataclass(frozen=True)
class _File:
    """One file of questions, and who wrote them."""

    name: str
    questions: list[Any]
    without_answer: list[Any]
    provenance: dict[str, Any]
    by_model: bool


def _unreviewed(drafted_by: str, hash_key: str, hash_value: str) -> dict[str, Any]:
    return {
        "drafted_by": drafted_by,
        hash_key: hash_value,
        "verified_by": [],
        "state": "draft",
        "adjudicated_by": None,
    }


def _read_questions(path: Path, corpus_hash: str) -> _File:
    name = path.name
    try:
        data = path.read_bytes()
    except OSError as exc:
        raise SdcError(IO_ERROR, f"cannot read: {exc}", file=name) from exc
    value = load_json_bytes(data, file=name)
    by_model = isinstance(value, dict) and _MODEL_KEYS <= set(value)
    made = _object(value, _FILE_KEYS | _MODEL_KEYS if by_model else _FILE_KEYS, name)
    if made["schema_version"] != 1 or made["kind"] != "desk_questions":
        _bad("not a file of desk questions, schema 1", name, field="schema_version")
    if made["corpus_hash"] != corpus_hash:
        raise SdcError(
            QREL_TARGET_STALE,
            "the questions were made from another corpus",
            file=name,
            field="corpus_hash",
        )
    if not by_model:
        provenance = _unreviewed(DRAFTER, TOOL_PROVENANCE_KEY, sha256_bytes(data))
    else:
        drafted_by, prompt = made["drafted_by"], made[LLM_PROVENANCE_KEY]
        if not (isinstance(drafted_by, str) and _LLM.match(drafted_by) and _is_hex(prompt)):
            raise SdcError(
                PROVENANCE_INCOMPLETE,
                "a file of a model needs drafted_by llm:<id>@<revision> and llm_prompt_sha256",
                file=name,
                field="drafted_by",
            )
        # Its questions without an answer would have no author.
        if made["without_answer"]:
            _bad("a file of a model has no without_answer", name, field="without_answer")
        provenance = _unreviewed(drafted_by, LLM_PROVENANCE_KEY, prompt)
    return _File(name, made["questions"], made["without_answer"], provenance, by_model)


class _Texts:
    """What the draft needs of each document beside its hashes."""

    def __init__(self, root: Path, corpus: _Corpus) -> None:
        self.corpus = corpus
        self.languages: dict[str, list[str]] = {
            row["_id"]: row["metadata"]["languages"]
            for row in read_jsonl_file(root / "corpus.jsonl", display="corpus.jsonl")
        }
        # Passage IDs in the order of the text, and those that are no heading.
        self.passages: dict[str, list[str]] = {}
        self.body: dict[str, list[str]] = {}
        rows = read_jsonl_file(root / "passages.jsonl", display="passages.jsonl")
        for row in sorted(rows, key=lambda row: (row["document_id"], row["start_utf8"])):
            self.passages.setdefault(row["document_id"], []).append(row["_id"])
            if row["kind"] != "heading":
                self.body.setdefault(row["document_id"], []).append(row["_id"])
        self.families: dict[str, set[str]] = {}
        for document_id, content in corpus.contents.items():
            self.families.setdefault(content, set()).add(document_id)


def _check_question(value: Any, texts: _Texts, file: _File, line: int) -> dict[str, Any]:
    name = file.name
    question = _object(value, _QUESTION_KEYS, name, line)
    kind = question["kind"]
    if kind not in KINDS or (kind in WRITTEN_KINDS) != file.by_model:
        author = "a model writes" if file.by_model else "a rule makes"
        _bad(f"kind is not one that {author}: {kind!r}", name, line=line, field="kind")
    if question["answer"] != KINDS[kind][1]:
        _bad(f'the kind {kind} has answer = "{KINDS[kind][1]}"', name, line=line, field="answer")
    targets = question["target_document_ids"]
    documents = texts.corpus.documents
    if not (
        isinstance(targets, list)
        and targets
        and all(isinstance(item, str) and item in documents for item in targets)
        and len(set(targets)) == len(targets)
    ):
        _bad(
            "target_document_ids must name distinct documents of the corpus",
            name,
            line=line,
            field="target_document_ids",
        )
    if question["answer"] == "family":
        for document_id in targets:
            if not texts.families[texts.corpus.contents[document_id]] <= set(targets):
                _bad(
                    f"target_document_ids misses a copy of {document_id}",
                    name,
                    line=line,
                    field="target_document_ids",
                )
    evidence = question["evidence"]
    if evidence is not None and not (
        isinstance(evidence, dict)
        and set(evidence) == {"document_id", "passage_id"}
        and evidence["document_id"] in targets
        and evidence["passage_id"] in texts.passages.get(evidence["document_id"], [])
    ):
        _bad("evidence must be a passage of a target", name, line=line, field="evidence")
    if not isinstance(question["language"], str) or not isinstance(question["text"], str):
        _bad("text and language must be strings", name, line=line, field="text")
    return question


def _passage_of(
    question: dict[str, Any], document_id: str, texts: _Texts
) -> tuple[str, int]:
    """The passage of a target that is its evidence, and its grade."""

    contents = texts.corpus.contents
    evidence = question["evidence"]
    if evidence is not None and contents[document_id] == contents[evidence["document_id"]]:
        # A copy has the passage at the same place.
        place = texts.passages[evidence["document_id"]].index(evidence["passage_id"])
        return texts.passages[document_id][place], 3
    # A name or a title says which file; the passage is only its text.
    passages = texts.body.get(document_id) or texts.passages.get(document_id)
    if not passages:
        _bad(f"{document_id} has text and no passage", "passages.jsonl")
    return passages[0], 1


def _write(
    output: Path,
    corpus_root: Path,
    manifest: dict[str, Any],
    rows: dict[str, list[dict[str, Any]]],
) -> None:
    """Write the draft whole or not at all, and only when it validates."""

    temporary = output.parent / f".{output.name}.tmp"
    try:
        output.parent.mkdir(parents=True, exist_ok=True)
        if temporary.exists():
            shutil.rmtree(temporary)
        temporary.mkdir()
        write_json_file(temporary / "judgment-set.json", manifest)
        for name, content in rows.items():
            write_bytes(temporary / name, jsonl_bytes(content))
        validate_judgment_set(temporary, corpus_root, allow_draft=True)
        os.rename(temporary, output)
    except OSError as exc:
        raise SdcError(IO_ERROR, "cannot write the draft", file=output.name) from exc
    finally:
        shutil.rmtree(temporary, ignore_errors=True)


def draft(
    questions_paths: list[Path],
    corpus_root: Path,
    set_id: str,
    output_dir: Path,
    *,
    missing_drafted_by: str | None = None,
    missing_prompt_sha256: str | None = None,
) -> dict[str, Any]:
    """Make the draft set ``set_id`` in ``output_dir``; return its numbers."""

    output = Path(output_dir)
    if output.exists():
        raise SdcError(OUTPUT_EXISTS, f"output already exists: {output.name}", file=output.name)
    if not _is_under_drafts(output):
        _bad("--output must be a folder of bench/qrels/sdc/drafts", output.name, field="output")
    corpus = _load_corpus(Path(corpus_root))
    files = [_read_questions(Path(path), corpus.corpus_hash) for path in questions_paths]
    texts = _Texts(Path(corpus_root), corpus)
    seed = f"{set_id}-split-v1"
    splits = family_splits(corpus.contents, seed)

    # The order of KINDS, then the number: the first of a text is the one kept.
    placed: list[tuple[int, int, str, dict[str, Any], _File]] = []
    queries: list[dict[str, Any]] = []
    documents: list[dict[str, Any]] = []
    passages: list[dict[str, Any]] = []
    numbers: Counter[str] = Counter()
    left_out: Counter[str] = Counter()
    same_text: Counter[str] = Counter()
    seen: set[str] = set()
    # Kind to the file that has it: its numbers are the places in that file.
    file_of: dict[str, int] = {}
    for position, file, line, value in (
        (position, file, line, value)
        for position, file in enumerate(files)
        for line, value in enumerate(file.questions, start=1)
    ):
        question = _check_question(value, texts, file, line)
        kind, targets = question["kind"], question["target_document_ids"]
        if file_of.setdefault(kind, position) != position:
            _bad(f"the kind {kind} is in two files", file.name, line=line, field="kind")
        # The number is the place in the file, also of a question that is left out.
        numbers[kind] += 1
        in_splits = {splits[document_id] for document_id in targets}
        if len(in_splits) > 1:
            left_out[kind] += 1
            continue
        order = list(KINDS).index(kind)
        placed.append((order, numbers[kind], in_splits.pop(), question, file))

    for _, number, split, question, file in sorted(placed, key=lambda item: item[:2]):
        kind, targets = question["kind"], sorted(question["target_document_ids"])
        text = _question_text(question["text"])
        if text in seen:
            same_text[kind] += 1
            continue
        seen.add(text)
        query_id = f"q-desk-{kind.replace('_', '-')}-{number:04d}"
        language = question["language"]
        primary = language.split("-")[0].lower()
        of_targets = {
            tag for document_id in targets for tag in texts.languages[document_id]
        } - {"und"}
        queries.append(
            {
                "_id": query_id,
                "text": question["text"],
                "language": language,
                "target_languages": sorted(of_targets) or [language],
                "language_slice": "cross_lingual"
                if kind == "two_languages"
                else primary
                if primary in ("pt", "en")
                else "other",
                "category": KINDS[kind][0],
                "configuration": "code_enabled" if kind == "code" else "default",
                "split": split,
                "filters": None,
                "kind": kind,
                "answer": question["answer"],
                "provenance": file.provenance,
            }
        )
        for document_id in targets:
            judgment = {
                "judgment_set_id": set_id,
                "query_id": query_id,
                "document_id": document_id,
            }
            text_sha256 = corpus.documents[document_id]
            evidence: list[str] = []
            if text_sha256 != _EMPTY_TEXT_SHA256:
                passage_id, grade = _passage_of(question, document_id, texts)
                evidence = [passage_id]
                passages.append(
                    judgment
                    | {
                        "passage_id": passage_id,
                        "passage_text_sha256": corpus.passages[passage_id][1],
                        "grade": grade,
                        "evidence_spans": [],
                        "provenance": file.provenance,
                    }
                )
            documents.append(
                judgment
                | {
                    "document_text_sha256": text_sha256,
                    "grade": 3,
                    "evidence_passage_ids": evidence,
                    "subtopic_labels": [],
                    "provenance": file.provenance,
                }
            )

    negatives: list[dict[str, Any]] = []
    for file, line, value in (
        (file, line, value)
        for file in files
        for line, value in enumerate(file.without_answer, start=1)
    ):
        row = _object(value, _NEGATIVE_KEYS, file.name, line)
        reason = row["reason"]
        if reason not in NEGATIVE_REASONS:
            _bad(f"unknown reason: {reason!r}", file.name, line=line, field="reason")
        provenance = file.provenance
        if reason == "subject_missing":
            if not (_LLM.match(missing_drafted_by or "") and missing_prompt_sha256):
                raise SdcError(
                    PROVENANCE_INCOMPLETE,
                    "a model wrote the missing subjects: pass --missing-drafted-by "
                    "llm:<id>@<revision> and --missing-prompt-sha256",
                    file=file.name,
                    line=line,
                )
            provenance = _unreviewed(
                missing_drafted_by, LLM_PROVENANCE_KEY, missing_prompt_sha256
            )
        if not isinstance(row["text"], str):
            _bad("text must be a string", file.name, line=line, field="text")
        numbers[reason] += 1
        text = _question_text(row["text"])
        if text in seen:
            same_text[NO_ANSWER] += 1
            continue
        seen.add(text)
        question_id = f"n-desk-{reason.replace('_', '-')}-{numbers[reason]:04d}"
        negatives.append(
            {
                "_id": question_id,
                "text": row["text"],
                "language": row["language"],
                "kind": NO_ANSWER,
                "reason": reason,
                "split": negative_split(question_id, seed),
                "provenance": provenance,
            }
        )

    manifest = {
        "schema_version": 1,
        "judgment_set_id": set_id,
        "state": "draft",
        "split_seed": seed,
        "split_by": "family",
        "compatible_corpus_hashes": [corpus.corpus_hash],
        "query_counts": {split: 0 for split in SPLITS},
        "negative_query_counts": {split: 0 for split in SPLITS},
        "query_file_sha256": {},
        "file_sha256": {},
        "test_pool_system_ids": [],
        "supersedes": None,
        "test_exposure": "unexposed",
    }
    _write(
        output,
        Path(corpus_root),
        manifest,
        {
            DRAFT_FILES[0]: sorted(queries, key=lambda row: row["_id"]),
            DRAFT_FILES[1]: sorted(
                documents, key=lambda row: (row["query_id"], row["document_id"])
            ),
            DRAFT_FILES[2]: sorted(
                passages,
                key=lambda row: (row["query_id"], row["document_id"], row["passage_id"]),
            ),
            DRAFT_FILES[3]: [],
            NEGATIVE_DRAFT_FILE: sorted(negatives, key=lambda row: row["_id"]),
        },
    )

    in_split = Counter((row["kind"], row["split"]) for row in queries)
    return {
        "judgment_set_id": set_id,
        "queries": {split: sum(in_split[kind, split] for kind in KINDS) for split in SPLITS},
        "kinds": {
            kind: {split: in_split[kind, split] for split in SPLITS}
            | {"left_out": left_out[kind]}
            for kind in KINDS
        },
        "negative_queries": {
            split: sum(1 for row in negatives if row["split"] == split) for split in SPLITS
        },
        "left_out_same_text": dict(same_text),
    }
