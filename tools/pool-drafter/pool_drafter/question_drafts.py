"""A model writes the questions that no rule can make (SPEC-0004 R31).

The kinds are ``conceptual`` (an idea in other words), ``two_languages`` (a
question in the other language than the file), and ``code`` (what a piece of
source code does). Only synthetic files are sent (R21, ADR-0028), one file in
each request, with the committed brief as the instruction.

A reply is kept only when it passes the checks of the brief that a program can
make; else the correction is sent back. Accepted replies are cached, so a run
that stopped goes on where it was and gives the same output.
"""

from __future__ import annotations

import hashlib
import json
import os
import re
import sys
import threading
from concurrent.futures import ThreadPoolExecutor, as_completed
from dataclasses import dataclass
from pathlib import Path

from .client import ChatClient, ClientError, FatalClientError, OpenAICompatibleClient
from .draft import SOURCE_SETS, DraftError, check_drafted_by, stream_jsonl, synthetic_set
from .judge import Brief, load_brief
from .pool import POOL_KINDS, parse_kinds
from .replies import reply_objects
from .words import fold

REPO_ROOT = Path(__file__).resolve().parents[3]
BRIEF = REPO_ROOT / "docs" / "benchmarks" / "desk-question-drafting-brief.md"
MAX_WORKERS = 16
MAX_ATTEMPTS = 3
SEARCH_LANGUAGES = ("pt", "en")
# Formats that hold prose. Data files, logs, configuration, and files without
# text have other formats (SPEC-0004 4.2).
PROSE_FORMATS = frozenset(
    {"docx", "eml", "epub", "html", "md", "odt", "pdf", "pptx", "rtf", "scanned-image", "scanned-pdf", "txt"}
)
_QUOTES = '"\u201c\u201d\u201e\u00ab\u00bb'
# What the search reads as a date filter in Portuguese and English
# (crates/seeky-search/src/query/filters.rs), without accents.
_RELATIVE_DATE = re.compile(
    r"(?<!\S)(hoje|ontem|anteontem|today|yesterday|esta semana|semana passada|este mes|mes passado|este ano"
    r"|ano passado|this week|last week|this month|last month|this year|last year|ultimos \d+ dias|last \d+ days)(?!\S)"
)
_ISO_DATE = re.compile(r"^\d{4}-\d\d-\d\d")


class QuestionError(ValueError):
    """The model reply does not pass; the message is the correction."""


@dataclass(frozen=True)
class SourceFile:
    document_id: str
    format: str
    language: str  # BCP-47
    family: tuple[str, ...]  # every file with the same bytes, sorted
    passages: tuple[tuple[str, str, str], ...]  # (passage_id, kind, text)

    def text(self) -> str:
        return "\n".join(text for _, _, text in self.passages)


@dataclass(frozen=True)
class Task:
    kind: str
    language: str  # of the searches
    file: SourceFile

    @property
    def id(self) -> tuple[str, str]:
        return self.kind, self.file.document_id


@dataclass(frozen=True)
class Search:
    text: str
    passage_id: str


def plan_tasks(corpus: Path, sources: Path, kinds: tuple[str, ...], seed: str, limit: int | None) -> dict[str, list[Task]]:
    """For each kind, the files to ask about, in the order of the seed."""

    try:
        return _plan_tasks(corpus, sources, kinds, seed, limit)
    except (KeyError, IndexError, TypeError, AttributeError) as exc:
        raise DraftError(f"a row of corpus.jsonl or passages.jsonl misses a field: {type(exc).__name__} {exc}") from exc


def _plan_tasks(corpus: Path, sources: Path, kinds: tuple[str, ...], seed: str, limit: int | None) -> dict[str, list[Task]]:
    metadata = {row["_id"]: row["metadata"] for row in stream_jsonl(corpus / "corpus.jsonl")}
    synthetic = {name for name in sorted({meta["source_set_id"] for meta in metadata.values()}) if synthetic_set(name, sources)}
    families: dict[str, list[str]] = {}
    for document_id, meta in metadata.items():
        families.setdefault(meta["content_sha256"], []).append(document_id)
    wanted = {document_id for document_id, meta in metadata.items() if meta["source_set_id"] in synthetic}
    passages: dict[str, list[tuple[int, str, str, str]]] = {}
    for row in stream_jsonl(corpus / "passages.jsonl"):
        if row["document_id"] in wanted:
            passages.setdefault(row["document_id"], []).append((row["start_utf8"], row["_id"], row["kind"], row["text"]))
    # A file with headings only, or with no passage, has nothing that answers.
    answering = [d for d, rows in passages.items() if any(kind != "heading" for _, _, kind, _ in rows)]
    ordered = sorted(answering, key=lambda d: hashlib.sha256(f"{seed}\0{d}".encode("utf-8")).digest())
    plan = {}
    for kind in (name for name in POOL_KINDS if name in kinds):
        tasks: list[Task] = []
        asked: set[str] = set()  # hashes of bytes and of texts
        for document_id in ordered:
            meta = metadata[document_id]
            language = meta["languages"][0]
            main = language.split("-", 1)[0]
            if kind == "code":
                if meta["file_class"] != "source_code":
                    continue
                searched = SEARCH_LANGUAGES[len(tasks) % 2]
            else:
                if meta["file_class"] != "document" or meta["format"] not in PROSE_FORMATS or main not in SEARCH_LANGUAGES:
                    continue
                searched = main if kind == "conceptual" else SEARCH_LANGUAGES[1 - SEARCH_LANGUAGES.index(main)]
            hashes = {meta["content_sha256"], meta["text_sha256"]}
            if asked & hashes:
                continue
            asked |= hashes
            file = SourceFile(
                document_id,
                meta["format"],
                language,
                tuple(sorted(families[meta["content_sha256"]])),
                tuple((pid, passage_kind, text) for _, pid, passage_kind, text in sorted(passages[document_id])),
            )
            tasks.append(Task(kind, searched, file))
        plan[kind] = tasks[:limit]
    return plan


def user_message(task: Task, count: int) -> str:
    payload = {
        "kind": task.kind,
        "language": task.language,
        "count": count,
        "file": {
            "format": task.file.format,
            "language": task.file.language,
            "passages": [{"id": pid, "text": text} for pid, _, text in task.file.passages],
        },
    }
    return json.dumps(payload, ensure_ascii=False)


def question_key(text: str) -> str:
    """A question without regard to case, accents, and spaces."""

    return "".join(fold(text).split())


def _read_as_filter_or_minus(text: str) -> bool:
    tokens = fold(text).split()
    if any(t.startswith(("ext:", "in:")) or re.match(r"-\w", t) or _ISO_DATE.match(t) for t in tokens):
        return True
    return bool(_RELATIVE_DATE.search(" ".join(token.strip(",;:.!()[]'") for token in tokens)))


def _identifiers(text: str) -> set[str]:
    """Names with ``_`` or with a capital inside a word of mixed case (not ``SQL``)."""

    return {
        fold(word)
        for word in re.findall(r"\w+", text)
        if "_" in word or (any(c.isupper() for c in word[1:]) and any(c.islower() for c in word))
    }


def _problems(task: Task, text: str) -> list[str]:
    """What breaks a rule in the words of one search."""

    problems = []
    if len(text.strip().splitlines()) > 1:
        problems.append("must be one line")
    if not 2 <= len(text.split()) <= 7:
        problems.append("must have two to seven words")
    if "?" in text:
        problems.append("must have no question mark")
    if any(mark in text for mark in _QUOTES) or any(t[0] in "'\u2018" for t in text.split()):
        problems.append("must have no quotes")
    if _read_as_filter_or_minus(text):
        problems.append("has a word that the search reads as a filter or a minus (ext:, in:, -word, a date)")
    if task.kind == "code":
        used = sorted(set(re.findall(r"\w+", fold(text))) & _identifiers(task.file.text()))
        if used:
            problems.append(f"uses an identifier of the file ({', '.join(used)}); say the task in other words")
        return problems
    if task.kind == "conceptual" and any(char.isdigit() for char in text):
        problems.append("must have no number")
    long_words = [w for w in re.findall(r"[^\W\d_]+", fold(text)) if len(w) >= 4]
    stems = {w[:5] for w in re.findall(r"[^\W\d_]+", fold(task.file.text()))}
    found = [w for w in long_words if w[:5] in stems]
    if 2 * len(found) > len(long_words):
        problems.append(f"takes too many words of the file ({', '.join(found)}); at most half may stand in the file")
    return problems


def check_reply(content: str, task: Task, count: int, taken: set[str]) -> list[Search]:
    """The searches of a reply; raise QuestionError with every correction.

    ``taken`` holds the searches of the other files.
    """

    searches = None
    for candidate in reply_objects(content):
        try:
            data = json.loads(candidate)
        except json.JSONDecodeError:
            continue
        if isinstance(data, dict) and isinstance(data.get("searches"), list):
            searches = data["searches"]
            break
    if searches is None:
        raise QuestionError('reply with one JSON object only: {"searches": [{"text": "...", "passage_id": "..."}]}')
    if len(searches) != count:
        raise QuestionError(f"write exactly {count} searches")
    kinds = {passage_id: kind for passage_id, kind, _ in task.file.passages}
    accepted: list[Search] = []
    errors: list[str] = []
    mine: set[str] = set()
    for number, item in enumerate(searches, 1):
        if not isinstance(item, dict) or not isinstance(item.get("text"), str):
            errors.append(f"search {number} needs a text and a passage_id")
            continue
        text, passage_id = item["text"], item.get("passage_id")
        problems = _problems(task, text)
        if not isinstance(passage_id, str) or passage_id not in kinds:
            problems.append("has a passage_id that is not a passage of this file")
        elif kinds[passage_id] == "heading":
            problems.append("names a heading; give the passage that answers")
        key = question_key(text)
        if key in mine:
            problems.append("is there twice")
        elif key in taken:
            problems.append("is already the search for another file; write another one")
        mine.add(key)
        errors.extend(f"search {number} {problem}" for problem in problems)
        accepted.append(Search(" ".join(text.split()), str(passage_id)))
    if errors:
        raise QuestionError("; ".join(errors))
    return accepted


class Drafter:
    """One model, one brief, one cache of accepted replies."""

    def __init__(self, brief: Brief, client: ChatClient, model: str, drafted_by: str, count: int, cache: Path):
        self.brief, self.client, self.model, self.drafted_by = brief, client, model, drafted_by
        self.count, self.cache = count, cache
        self.accepted: dict[str, str] = {}
        self.requested = self.cached = 0
        self._lock = threading.Lock()
        if cache.exists():
            with cache.open(encoding="utf-8") as handle:
                for line in handle:
                    try:
                        row = json.loads(line)
                        self.accepted[row["key"]] = row["content"]
                    except (json.JSONDecodeError, KeyError, TypeError):
                        continue  # a torn last line, or a failure kept for the reader

    def _record(self, row: dict) -> None:
        with self._lock, self.cache.open("a", encoding="utf-8", newline="\n") as sink:
            sink.write(json.dumps(row, ensure_ascii=False, sort_keys=True) + "\n")

    def messages(self, task: Task) -> list[dict]:
        return [
            {"role": "system", "content": self.brief.text},
            {"role": "user", "content": user_message(task, self.count)},
        ]

    def ask(self, task: Task, messages: list[dict], taken: set[str]) -> tuple[str, list[Search]] | None:
        """The accepted reply and its searches, or ``None`` after the last attempt."""

        material = [self.drafted_by, self.model, messages]
        key = hashlib.sha256(json.dumps(material, sort_keys=True).encode("utf-8")).hexdigest()
        if key in self.accepted:
            try:
                searches = check_reply(self.accepted[key], task, self.count, taken)
            except QuestionError:
                pass  # another file has one of these searches now
            else:
                with self._lock:
                    self.cached += 1
                return self.accepted[key], searches
        error = ""
        for _ in range(MAX_ATTEMPTS):
            with self._lock:
                self.requested += 1
            try:
                content = self.client.complete(messages).content
                searches = check_reply(content, task, self.count, taken)
            except FatalClientError:
                raise
            except ClientError as exc:
                error = str(exc)
                break
            except QuestionError as exc:
                error = str(exc)
                messages = [
                    *messages,
                    {"role": "assistant", "content": content},
                    {"role": "user", "content": f"Invalid reply: {exc}. Reply again with the corrected JSON object only."},
                ]
                continue
            self._record({"key": key, "content": content})
            self.accepted[key] = content
            return content, searches
        self._record({"kind": task.kind, "document_id": task.file.document_id, "error": error})
        return None


def draft_questions(
    drafter: Drafter, plan: dict[str, list[Task]], workers: int, progress=None
) -> tuple[dict[tuple[str, str], tuple[str, list[Search]] | None], int]:
    """The reply for every task, and how many files were asked again for a repeated search."""

    tasks = [task for of_kind in plan.values() for task in of_kind]
    results = {}
    with ThreadPoolExecutor(max_workers=workers) as pool:
        futures = {pool.submit(drafter.ask, task, drafter.messages(task), set()): task for task in tasks}
        for done, future in enumerate(as_completed(futures), 1):
            try:
                results[futures[future].id] = future.result()
            except FatalClientError:
                pool.shutdown(wait=False, cancel_futures=True)
                raise
            if progress is not None and (done % 50 == 0 or done == len(tasks)):
                print(f"asked {done}/{len(tasks)}", file=progress, flush=True)

    # One after the other, in the order of the output, so that the same replies
    # always give the same questions.
    seen: set[str] = set()
    repeated: dict[tuple[str, str], Task] = {}
    for task, index in _positions(plan, drafter.count):
        if results[task.id] is None:
            continue
        key = question_key(results[task.id][1][index].text)
        if key in seen:
            repeated.setdefault(task.id, task)
        seen.add(key)
    for task_id, task in repeated.items():
        content, searches = results[task_id]
        taken = {
            question_key(search.text)
            for other, result in results.items()
            if other != task_id and result is not None
            for search in result[1]
        }
        shared = ", ".join(repr(s.text) for s in searches if question_key(s.text) in taken)
        if not shared:
            continue  # the other file changed its search already
        correction = (
            f"Already the search for another file: {shared}. Reply again with {drafter.count} searches, "
            "with others in their place, as one JSON object only."
        )
        messages = [*drafter.messages(task), {"role": "assistant", "content": content},
                    {"role": "user", "content": correction}]
        results[task_id] = drafter.ask(task, messages, taken)
    return results, len(repeated)


def _positions(plan: dict[str, list[Task]], count: int):
    """The order of the output: a kind after the other, first searches of all files before second ones."""

    for tasks in plan.values():
        for index in range(count):
            for task in tasks:
                yield task, index


def output_document(drafter: Drafter, plan, results, manifest: dict, seed: str) -> dict:
    questions = []
    for task, index in _positions(plan, drafter.count):
        if results[task.id] is None:
            continue
        search = results[task.id][1][index]
        questions.append(
            {
                "kind": task.kind,
                "text": search.text,
                "language": task.language,
                "answer": "family",
                "target_document_ids": list(task.file.family),
                "evidence": {"document_id": task.file.document_id, "passage_id": search.passage_id},
            }
        )
    return {
        "schema_version": 1,
        "kind": "desk_questions",
        "corpus_id": manifest["corpus_id"],
        "corpus_hash": manifest["corpus_hash"],
        "seed": seed,
        "per_kind": None,
        "drafted_by": drafter.drafted_by,
        "llm_prompt_sha256": drafter.brief.sha256,
        "questions": questions,
        "without_answer": [],
    }


def add_arguments(parser) -> None:
    parser.add_argument("--corpus", required=True, type=Path, help="generated SDC tree with manifest.json, corpus.jsonl, passages.jsonl")
    parser.add_argument("--kinds", required=True, type=parse_kinds, help=",".join(POOL_KINDS))
    parser.add_argument("--per-file", type=int, default=2, choices=range(1, 6), metavar="1..5", help="searches for each file")
    parser.add_argument("--output", required=True, type=Path, help="questions file (JSON)")
    parser.add_argument("--model", required=True, help="model name the endpoint expects (may be an alias)")
    parser.add_argument("--drafted-by", required=True, help="llm:<model-id>@<immutable-revision>")
    parser.add_argument("--base-url", help="OpenAI-compatible base URL ending in /v1")
    parser.add_argument("--seed", default="sdc-desk-v1", help="order of the files")
    parser.add_argument("--workers", type=int, default=MAX_WORKERS, choices=range(1, MAX_WORKERS + 1), metavar=f"1..{MAX_WORKERS}")
    parser.add_argument("--limit", type=int, help="ask about the first N files of each kind (trial run)")
    parser.add_argument("--cache", type=Path, help="resumable reply cache (default: <output>.responses.jsonl)")
    parser.add_argument("--max-tokens", type=int, default=4096)
    parser.add_argument("--timeout", type=float, default=180.0)
    parser.add_argument("--disable-reasoning", action="store_true", help='send reasoning_effort "none"')


def run(args, key: str | None, url: str | None) -> int:
    """``draft-questions``: exit 0 complete, 3 when some file has no questions."""

    check_drafted_by(args.drafted_by, args.model)
    if args.limit is not None and args.limit < 1:
        raise DraftError("--limit must be 1 or higher")
    brief = load_brief(BRIEF)
    plan = plan_tasks(args.corpus, SOURCE_SETS, args.kinds, args.seed, args.limit)
    manifest = json.loads((args.corpus / "manifest.json").read_text(encoding="utf-8"))
    if "corpus_id" not in manifest or "corpus_hash" not in manifest:
        raise DraftError("manifest.json has no corpus_id and corpus_hash")
    if not key or not url:
        raise DraftError("set SEEKY_DRAFT_API_KEY and --base-url (or SEEKY_DRAFT_BASE_URL)")
    client = OpenAICompatibleClient(
        url, args.model, key, max_tokens=args.max_tokens, timeout=args.timeout, disable_reasoning=args.disable_reasoning
    )
    cache = args.cache or args.output.with_name(args.output.name + ".responses.jsonl")
    cache.parent.mkdir(parents=True, exist_ok=True)
    drafter = Drafter(brief, client, args.model, args.drafted_by, args.per_file, cache)
    results, repeated = draft_questions(drafter, plan, args.workers, progress=sys.stderr)
    document = output_document(drafter, plan, results, manifest, args.seed)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    temporary = args.output.with_name(args.output.name + ".tmp")
    temporary.write_text(json.dumps(document, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n")
    os.replace(temporary, args.output)
    failed = sum(1 for result in results.values() if result is None)
    print(
        json.dumps(
            {
                "files": {kind: len(tasks) for kind, tasks in plan.items()},
                "questions": {kind: sum(q["kind"] == kind for q in document["questions"]) for kind in plan},
                "requests": drafter.requested,
                "cached_replies": drafter.cached,
                "asked_again_for_repeats": repeated,
                "failed_files": failed,
                "complete": not failed,
            },
            sort_keys=True,
        )
    )
    return 3 if failed else 0
