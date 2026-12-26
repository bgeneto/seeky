"""The pooled files that are not synthetic: a rule drafts them, a model checks it.

The questions of the pool are about invented files. So a rule drafts the other
pairs: such a file does not answer, grade 0 (SPEC-0004 5.6). A model grades each
pair without knowing the rule. It runs on this computer, or it is a hosted one
when the maintainer has allowed it for the corpus (ADR-0108). A grade above 0
says that the rule is wrong for the question, and the question leaves the set.

The answers are appended to ``checks.jsonl`` as they arrive. Their key holds no
ID of a set or a question, so they hold when the set changes around them.
"""

from __future__ import annotations

import ipaddress
import json
import re
import sys
import threading
import urllib.parse
from concurrent.futures import ThreadPoolExecutor, as_completed
from pathlib import Path

from .client import ClientError, FatalClientError
from .draft import (
    RULE,
    SOURCE_SETS,
    DraftContext,
    DraftError,
    load_cache,
    reply_key,
    stream_jsonl,
    synthetic_set,
)
from .judge import user_message
from .review import write_rows
from .sets import JudgmentSet

CHECKS = "checks.jsonl"
REJECTS = "rejects.jsonl"
SUMMARY = "check-summary.json"
NOTE = "a file of another source satisfies it"
# Only the grade is read. A model on this computer lists every passage after it,
# which takes most of the time, so its reply is cut there.
_GRADE = re.compile(r'"grade"\s*:\s*([0-3])(?![\d.])')
_HOST = re.compile(r"(\[[0-9a-f:.]+\]|[^\[\]:]+)(:\d*)?")


def require_this_computer(url: str | None) -> str:
    """Refuse any address but a loopback one: the files that are sent are not synthetic."""

    try:
        found = _HOST.fullmatch(urllib.parse.urlsplit(url or "").netloc.lower())
        host = found[1].strip("[]") if found else ""
        local = host == "localhost" or ipaddress.ip_address(host).is_loopback
    except ValueError:  # its message quotes the address
        local = False
    if not local:
        raise DraftError(
            "check-others sends files that are not synthetic, so --base-url (or SEEKY_DRAFT_BASE_URL) "
            "must be a server on this computer: localhost, 127.0.0.1, or [::1]. Nothing was sent. "
            "After a decision of the maintainer, pass --all-sources"
        )
    return url


def _other_sets(metadata: list[dict]) -> set:
    """The source sets of these files that are not synthetic."""

    names = {row.get("source_set_id") for row in metadata}
    return {name for name in names if not synthetic_set(name, SOURCE_SETS)}


def require_invented_targets(judgment_set: JudgmentSet, corpus: Path) -> None:
    """The rule is about questions on invented files; the message has no file in it."""

    targets = judgment_set.targets()
    wanted = {document_id for _, document_id in targets}
    metadata = {
        row["_id"]: row["metadata"] for row in stream_jsonl(corpus / "corpus.jsonl") if row["_id"] in wanted
    }
    other = _other_sets([metadata.get(document_id, {}) for document_id in wanted])
    questions = sorted(
        {query_id for query_id, document_id in targets if metadata.get(document_id, {}).get("source_set_id") in other}
    )
    if questions:
        raise DraftError(
            f"{len(questions)} question(s) have a judged target that is not synthetic "
            f"({', '.join(questions[:5])}); the rule is only for questions about invented files. Nothing was sent"
        )


def of_other_sources(context: DraftContext, pairs: list[tuple[str, str]]) -> list[tuple[str, str]]:
    """The pairs whose judged copy is not synthetic."""

    asked = [pair for pair in pairs if context.asked(*pair) == pair[1]]
    other = _other_sets([context.documents[document_id].metadata for _, document_id in asked])
    return [pair for pair in asked if context.documents[pair[1]].metadata.get("source_set_id") in other]


def first_questions(queries: dict[str, dict], number: int) -> set[str]:
    """The first ``number`` questions of each kind and split, by ID."""

    groups: dict[tuple, list[str]] = {}
    for query_id in sorted(queries):
        row = queries[query_id]
        groups.setdefault((row.get("kind"), row.get("split")), []).append(query_id)
    return {query_id for group in groups.values() for query_id in group[:number]}


def check_key(context: DraftContext, checker: str, model: str, pair: tuple[str, str]) -> str:
    text = context.queries[pair[0]]["text"]
    return reply_key(context.brief, model, context.shown(*pair), checked_by=checker, query_text=text)


def grade_of(content: str) -> int | None:
    """The grade of the file in a reply, which may be cut after it."""

    try:
        whole = json.loads(content)
    except json.JSONDecodeError:
        found = _GRADE.search(content)
        return int(found[1]) if found else None
    # A whole reply may have the grades of its passages first.
    grade = whole.get("grade") if isinstance(whole, dict) else None
    return grade if type(grade) is int and 0 <= grade <= 3 else None


def check_pair(context: DraftContext, pair: tuple[str, str]) -> tuple[int, int] | None:
    """(grade, attempts) of the model for a pair; ``None`` when two replies have no grade."""

    messages = [
        {"role": "system", "content": context.brief.text},
        {"role": "user", "content": user_message(context.queries[pair[0]], context.shown(*pair))},
    ]
    for attempt in (1, 2):
        content = context.client.complete(messages).content
        grade = grade_of(content)
        if grade is not None:
            return grade, attempt
        messages = [
            *messages,
            {"role": "assistant", "content": content},
            {"role": "user", "content": "Invalid reply: no grade from 0 to 3. Reply again with the corrected "
                                        "JSON object only."},
        ]
    return None


def run_checks(
    context: DraftContext, checker: str, pairs: list[tuple[str, str]], output: Path, workers: int
) -> dict[tuple[str, str], int]:
    """The grade of each pair that has an answer, from the cache or from the model."""

    output.mkdir(parents=True, exist_ok=True)
    cache = load_cache(output, CHECKS, "grade")
    keys = {pair: check_key(context, checker, context.model, pair) for pair in pairs}
    todo = [pair for pair in pairs if keys[pair] not in cache]
    lock, stopped = threading.Lock(), threading.Event()
    with (output / CHECKS).open("a", encoding="utf-8", newline="\n") as sink:

        def work(pair):
            if stopped.is_set():
                return
            try:
                found = check_pair(context, pair)
            except FatalClientError:
                stopped.set()  # every other request would fail the same way
                raise
            except ClientError:
                return
            if found is None:
                return
            row = {
                "key": keys[pair],
                "query_id": pair[0],
                "document_id": pair[1],
                "grade": found[0],
                "attempts": found[1],
                "checked_by": checker,
                "model": context.model,
            }
            with lock:
                sink.write(json.dumps(row, ensure_ascii=False, sort_keys=True) + "\n")
                sink.flush()
                cache[keys[pair]] = row

        with ThreadPoolExecutor(max_workers=workers) as pool:
            futures = [pool.submit(work, pair) for pair in todo]
            for done, future in enumerate(as_completed(futures), 1):
                future.result()
                if done % 100 == 0 or done == len(futures):
                    print(f"checked {done}/{len(futures)}", file=sys.stderr, flush=True)
    return {pair: cache[keys[pair]]["grade"] for pair in pairs if keys[pair] in cache}


def write_results(context: DraftContext, checker: str, grades: dict[tuple[str, str], int], output: Path) -> None:
    """The rejections for ``apply-review``, and the numbers of the check."""

    worst: dict[str, int] = {}
    per_kind: dict[str, dict[str, int]] = {}
    for (query_id, _), grade in grades.items():
        worst[query_id] = max(grade, worst.get(query_id, 0))
        kind = context.queries[query_id].get("kind", "none")
        per_kind.setdefault(kind, {str(number): 0 for number in range(4)})[str(grade)] += 1
    rejected = sorted(query_id for query_id, grade in worst.items() if grade >= RULE["question_leaves_from"])

    def by_kind_and_split(query_ids) -> dict:
        counts: dict[str, dict[str, int]] = {}
        for query_id in query_ids:
            row = context.queries[query_id]
            splits = counts.setdefault(row.get("kind", "none"), {})
            splits[row["split"]] = splits.get(row["split"], 0) + 1
        return counts

    write_rows(
        output / REJECTS,
        [
            {
                "query_id": query_id,
                "verdict": "reject",
                "query_checks": {},
                "document_grades": [],
                "passage_grades": [],
                "missing_documents": [],
                "proposed_query": None,
                "notes": NOTE,
            }
            for query_id in rejected
        ],
    )
    summary = {
        "pairs": len(grades),
        "grade_counts": per_kind,
        "questions_checked": by_kind_and_split(worst),
        "questions_rejected": by_kind_and_split(rejected),
        "brief": {"version": context.brief.version, "llm_prompt_sha256": context.brief.sha256},
        "checked_by": checker,
        "model": context.model,
    }
    (output / SUMMARY).write_text(
        json.dumps(summary, indent=2, sort_keys=True) + "\n", encoding="utf-8", newline="\n"
    )


def checked_zeros(context: DraftContext, pairs: list[tuple[str, str]], folder: Path) -> dict[tuple[str, str], str]:
    """The pairs that the rule judges, each with its checker; refuses before any request."""

    lines = load_cache(folder, CHECKS, "grade")
    askers = sorted({(row["checked_by"], row["model"]) for row in lines.values()})
    ruled, unchecked, broken = {}, [], []
    for pair in of_other_sources(context, pairs):
        answers = [row for who in askers if (row := lines.get(check_key(context, *who, pair)))]
        if not answers:
            unchecked.append(pair)
        elif max(row["grade"] for row in answers) >= RULE["question_leaves_from"]:
            broken.append(pair)
        else:
            ruled[pair] = answers[0]["checked_by"]
    for found, why in (
        (unchecked, "have no answer of the check; run check-others"),
        (broken, "have a grade above 0: the question has to leave the set"),
    ):
        if found:
            questions = sorted({query_id for query_id, _ in found})
            raise DraftError(
                f"{len(found)} pair(s) with a file that is not synthetic {why}. First questions: "
                f"{', '.join(questions[:5])}. Nothing was sent"
            )
    return ruled
