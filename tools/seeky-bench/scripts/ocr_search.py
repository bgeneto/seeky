#!/usr/bin/env python3
"""The effect of the OCR model on search: the questions about printed pages, and the scores.

`corpus` makes a bench root for `SEEKY_BENCH_ROOT` from the desk corpus and pictures
of printed pages with their true text: all files of `sdc-desk`, which make the search
hard, and the pages in `files/documents/Scans` under names that say nothing
(`p-<number>`, the number from a fixed shuffle).  It writes the judgment set
`ocr-print-v1` with two questions for each page.  `scores` reads pairs of results of
`seeky-bench eval` (old model, new model) and writes one table of nDCG@10 and Recall@10
with a paired bootstrap interval of the difference.  The two questions of a page depend
on each other, so the bootstrap draws pages, not questions.

The rule of the questions, fixed before any run.  It reads the true text of a page,
never a text that a model has read.

1. A word is a run of letters; it counts without case and accents.  A word that a
   hyphen at the end of a line cuts (the letters before the hyphen, and the first word
   of the next line) is never in a question, and no word with fewer than four letters
   is in the question `words`.  The number of texts that have a word is counted over
   the true texts of the pages and all passages of the desk corpus.
2. The question `words`: from the first half of the page (by characters: the word ends
   there) the three words that the fewest texts have; the first on the page wins a tie;
   written in the order of the page, in lower case, with their accents.
3. The question `piece`: six words in a row as they are on the page (all words, also
   short ones), without punctuation and in lower case, from the second half of the page:
   the first run of six whole words, on one or two lines, after the first sentence end
   of that half; when there is no sentence end, from the start of that half.  A sentence
   end is `.`, `!`, `?`, or an ellipsis, then closing marks, then white space or the end
   of the page.  When no run follows the sentence end, the start of the half counts.
4. The page is the only right answer (grade 3), and its language is the language of the
   question.  A question that has all its words in another page or passage of the corpus
   is made again: for `words` with the next rarest word (the next set of three in the
   order of the ranks), for `piece` with the run that starts at the next word.

Stdlib only, no path and no text in what it prints.  The questions stay outside every
Git checkout.  Offline evidence tooling for `tools/seeky-bench`; it never ships
(ADR-0008).
"""

from __future__ import annotations

import argparse
import dataclasses
import datetime
import hashlib
import itertools
import json
import math
import os
import random
import re
import shutil
import sys
import unicodedata
from collections.abc import Iterable, Iterator
from pathlib import Path

JUDGMENT_SET = "ocr-print-v1"
DRAFTED_BY = "tool:ocr_search@1"
SHUFFLE_SEED = JUDGMENT_SET
FOLDER = "files/documents/Scans"
DAMAGES = ("clean", "poor", "scan")
LANGUAGES = {"de": "de-DE", "en": "en-US", "es": "es-ES", "fr": "fr-FR", "pt": "pt-BR"}
KINDS = ("words", "piece")
DRAWS = 10_000
BOOTSTRAP_SEED = "ocr-search-v1"
# The result files have no Recall@10: the recall per family of exact copies is the nearest.
METRICS = (("ndcg_10", "nDCG@10"), ("family_recall_10", "Recall@10"))
QUESTION_ID = re.compile(r"q-ocr-(words|piece)-(clean|poor|scan)-([a-z]{2})-\d+")
SENTENCE_END = re.compile(r"[.!?…]+[\"'»«”“’‘)\]]*(?=\s|$)")
LINE_END_HYPHEN = re.compile(r"[-‐­](?=[ \t]*(?:\n|$))")


@dataclasses.dataclass(frozen=True)
class Word:
    text: str
    folded: str
    start: int
    end: int
    line: int
    cut: bool


def fold(word: str) -> str:
    """The word without case and accents."""
    decomposed = unicodedata.normalize("NFKD", word)
    return "".join(char for char in decomposed if not unicodedata.combining(char)).casefold()


def runs_of_letters(text: str) -> Iterator[tuple[int, int]]:
    start = None
    for index, char in enumerate(text):
        if char.isalpha():
            start = index if start is None else start
        elif start is not None:
            yield start, index
            start = None
    if start is not None:
        yield start, len(text)


def words_of(text: str) -> list[Word]:
    spans = list(runs_of_letters(text))
    ends = {end: index for index, (_, end) in enumerate(spans)}
    cut = set()
    for hyphen in LINE_END_HYPHEN.finditer(text):
        before = ends.get(hyphen.start())
        if before is None:
            continue  # A dash, not a hyphen of a word.
        cut.add(before)
        rest = before + 1
        if rest < len(spans) and not text[hyphen.end():spans[rest][0]].strip():
            cut.add(rest)
    words, line, seen = [], 0, 0
    for index, (start, end) in enumerate(spans):
        line += text.count("\n", seen, start)
        seen = start
        words.append(Word(text[start:end], fold(text[start:end]), start, end, line, index in cut))
    return words


def index_texts(texts: Iterable[tuple[str, str]]) -> dict[str, set[str]]:
    """For each word, the IDs of the texts that have it."""
    having: dict[str, set[str]] = {}
    for name, text in texts:
        for start, end in runs_of_letters(unicodedata.normalize("NFC", text)):
            having.setdefault(fold(unicodedata.normalize("NFC", text)[start:end]), set()).add(name)
    return having


def answered_elsewhere(words: Iterable[Word], having: dict[str, set[str]], own: str) -> bool:
    """Whether another text has all the words."""
    sets = sorted((having[word.folded] for word in words), key=len)
    others = set(sets[0]) - {own}
    for texts in sets[1:]:
        others &= texts
    return bool(others)


def question_words(text: str, own: str, having: dict[str, set[str]]) -> tuple[str, int]:
    """The question `words` of a page, and how many sets of three another text answered."""
    first: dict[str, Word] = {}
    for word in words_of(text):
        if word.end <= len(text) / 2 and not word.cut and len(word.text) >= 4:
            first.setdefault(word.folded, word)
    ranked = sorted(first.values(), key=lambda word: (len(having[word.folded]), word.start))
    for refused, three in enumerate(itertools.combinations(ranked, 3)):
        if not answered_elsewhere(three, having, own):
            ordered = sorted(three, key=lambda word: word.start)
            return " ".join(word.text.lower() for word in ordered), refused
    raise ValueError(f"{own}: no three words that only this page has")


def question_piece(text: str, own: str, having: dict[str, set[str]]) -> tuple[str, int, bool]:
    """The question `piece`, the runs that another text answered, and whether no sentence end counted."""
    words = words_of(text)
    middle = len(text) / 2

    def runs_from(start: float) -> Iterator[list[Word]]:
        for index, word in enumerate(words):
            run = words[index:index + 6]
            if word.start < start or len(run) < 6 or run[-1].line - run[0].line > 1:
                continue
            if not any(part.cut for part in run):
                yield run

    ends = (match for match in SENTENCE_END.finditer(text) if match.start() >= middle)
    end = next(ends, None)
    without_end = end is None or next(runs_from(end.end()), None) is None
    for refused, run in enumerate(runs_from(middle if without_end else end.end())):
        if not answered_elsewhere(run, having, own):
            return " ".join(word.text.lower() for word in run), refused, without_end
    raise ValueError(f"{own}: no six words that only this page has")


@dataclasses.dataclass
class Page:
    source: Path
    language: str
    damage: str
    truth: str
    number: int = 0

    @property
    def name(self) -> str:
        return f"p-{self.number:03d}{self.source.suffix}"

    @property
    def document_id(self) -> str:
        return f"doc-print-{self.number:03d}"

    @property
    def passage_id(self) -> str:
        return f"{self.document_id}:p:b-000001"


def load_pages(pages: Path) -> list[Page]:
    """The pages of `print-<damage>/`, numbered by the fixed shuffle and in this order."""
    found = []
    for damage in DAMAGES:
        folder = pages / f"print-{damage}"
        truth = json.loads((folder / "truth.json").read_text(encoding="utf-8"))
        for name in sorted(truth):
            language = name.split("-")[0]
            if language not in LANGUAGES:
                raise ValueError(f"a page of print-{damage} has an unknown language")
            text = unicodedata.normalize("NFC", truth[name].replace("\r\n", "\n"))
            found.append(Page(folder / name, language, damage, text))
    numbers = list(range(1, len(found) + 1))
    random.Random(SHUFFLE_SEED).shuffle(numbers)
    for page, number in zip(found, numbers):
        page.number = number
    return sorted(found, key=lambda page: page.number)


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def canonical(value: object) -> str:
    """The canonical JSON of the SDC corpora (keys sorted, no space, UTF-8)."""
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"), allow_nan=False)


def corpus_hash(manifest: dict) -> str:
    keys = ("files", "sidecars", "default_roots", "code_enabled_roots")
    return sha256(canonical({key: manifest[key] for key in keys}).encode())


def place(source: Path, target: Path) -> None:
    """A hard link, or a copy with the same dates where the volume differs."""
    target.parent.mkdir(parents=True, exist_ok=True)
    try:
        os.link(source, target)
    except OSError:
        shutil.copy2(source, target)


def write_rows(path: Path, rows: Iterable[dict]) -> str:
    """Write JSON lines, and return the hash of the file."""
    data = "".join(canonical(row) + "\n" for row in rows).encode()
    path.write_bytes(data)
    return sha256(data)


def read_rows(path: Path) -> list[dict]:
    with path.open(encoding="utf-8") as file:
        return [json.loads(line) for line in file if line.strip()]


def modified_at(number: int) -> datetime.datetime:
    """A date inside the clock of the desk corpus that follows the number, not the page."""
    start = datetime.datetime(2012, 1, 1, 9, tzinfo=datetime.timezone.utc)
    return start + datetime.timedelta(days=37 * number % 4_000, minutes=number)


def page_records(page: Page, data: bytes) -> tuple[dict, dict, dict]:
    """The rows of one page in `corpus.jsonl`, `passages.jsonl`, and `extraction-truth.jsonl`."""
    text_hash = sha256(page.truth.encode())
    media = {".png": "image/png", ".jpg": "image/jpeg"}[page.source.suffix]
    document = {
        "_id": page.document_id,
        "title": Path(page.name).stem,
        "text": page.truth,
        "metadata": {
            "relative_path": f"{FOLDER}/{page.name}",
            "media_type": media,
            "format": "scanned-image",
            "languages": [LANGUAGES[page.language]],
            "file_class": "document",
            "source_set_id": "ocr-print-pages",
            "source_item_id": page.document_id,
            "source_sha256": sha256(data),
            "content_sha256": sha256(data),
            "text_sha256": text_hash,
            "byte_count": len(data),
            "modified_at": modified_at(page.number).strftime("%Y-%m-%dT%H:%M:%SZ"),
            "render_recipe_id": "ocr-compare-print-v1",
            "duplicate_cluster_ids": [],
            "version_group_id": None,
            "version_number": None,
            "is_latest": None,
            "boilerplate_family_ids": [],
        },
    }
    passage = {
        "_id": page.passage_id,
        "document_id": page.document_id,
        "text": page.truth,
        "start_utf8": 0,
        "end_utf8": len(page.truth.encode()),
        "text_sha256": text_hash,
        "kind": "page",
        "locator": {"block_id": "b-000001", "page": 1},
        "boilerplate_family_id": None,
    }
    truth = {
        "document_id": page.document_id,
        "locator": {"page": 1},
        "text": page.truth,
        "text_sha256": text_hash,
        "truth_origin": "generator-known",
    }
    return document, passage, truth


def make_questions(pages: list[Page], desk_passages: list[dict]) -> tuple[list[dict], dict]:
    """Two questions for each page, and the counts of what the rule had to do."""
    texts = [(page.document_id, page.truth) for page in pages]
    texts += [(row["_id"], row["text"]) for row in desk_passages]
    having = index_texts(texts)
    counts = {
        "questions": 0,
        "words_made_again": 0,
        "words_refused": 0,
        "piece_made_again": 0,
        "piece_refused": 0,
        "piece_without_sentence_end": 0,
    }
    seen: dict[tuple[str, str, str], int] = {}
    questions = []
    for page in pages:
        words, words_refused = question_words(page.truth, page.document_id, having)
        piece, piece_refused, without_end = question_piece(page.truth, page.document_id, having)
        counts["piece_without_sentence_end"] += without_end
        for kind, text, refused in (("words", words, words_refused), ("piece", piece, piece_refused)):
            key = (kind, page.damage, page.language)
            seen[key] = seen.get(key, 0) + 1
            counts["questions"] += 1
            counts[f"{kind}_made_again"] += refused > 0
            counts[f"{kind}_refused"] += refused
            identifier = f"q-ocr-{kind}-{page.damage}-{page.language}-{seen[key]:02d}"
            questions.append({"id": identifier, "text": text, "page": page})
    return questions, counts


def write_judgments(folder: Path, questions: list[dict], corpus: str, verified_by: str) -> None:
    provenance = {
        "drafted_by": DRAFTED_BY,
        "tool_config_sha256": sha256(Path(__file__).read_bytes().replace(b"\r\n", b"\n")),
        "verified_by": [verified_by],
        "state": "verified",
        "adjudicated_by": None,
    }
    queries, documents, passages = [], [], []
    for question in sorted(questions, key=lambda question: question["id"]):
        page = question["page"]
        language = LANGUAGES[page.language]
        queries.append({
            "_id": question["id"],
            "text": question["text"],
            "language": language,
            "target_languages": [language],
            "language_slice": page.language if page.language in ("en", "pt") else "other",
            "category": "known_item",
            "configuration": "default",
            "split": "dev",
            "filters": None,
            "provenance": provenance,
        })
        shared = {"judgment_set_id": JUDGMENT_SET, "query_id": question["id"], "document_id": page.document_id}
        text_hash = sha256(page.truth.encode())
        documents.append(shared | {
            "document_text_sha256": text_hash,
            "grade": 3,
            "evidence_passage_ids": [page.passage_id],
            "subtopic_labels": [],
            "provenance": provenance,
        })
        passages.append(shared | {
            "passage_id": page.passage_id,
            "passage_text_sha256": text_hash,
            "grade": 3,
            "evidence_spans": [],
            "provenance": provenance,
        })
    folder.mkdir(parents=True)
    hashes = {
        "queries.dev.jsonl": write_rows(folder / "queries.dev.jsonl", queries),
        "qrels.dev.documents.jsonl": write_rows(folder / "qrels.dev.documents.jsonl", documents),
        "qrels.dev.passages.jsonl": write_rows(folder / "qrels.dev.passages.jsonl", passages),
    }
    manifest = {
        "schema_version": 1,
        "judgment_set_id": JUDGMENT_SET,
        "state": "frozen",
        "split_seed": JUDGMENT_SET,
        "compatible_corpus_hashes": [corpus],
        "query_counts": {"dev": len(queries), "test": 0},
        "query_file_sha256": {"dev": hashes["queries.dev.jsonl"]},
        "file_sha256": hashes,
        "test_pool_system_ids": [],
        "supersedes": None,
        "test_exposure": "not-applicable",
    }
    (folder / "judgment-set.json").write_bytes((json.dumps(manifest, indent=2) + "\n").encode())


def make_corpus(desk: Path, pages_folder: Path, root: Path, verified_by: str) -> dict:
    """Make the bench root `root`, and return the counts of the questions."""
    root = root.resolve()
    if any((parent / ".git").exists() for parent in root.parents):
        raise ValueError("the output is inside a Git checkout; the questions stay outside every repository")
    target = root / "bench" / "corpora" / "sdc" / "sdc-desk"
    judgments = root / "bench" / "qrels" / "sdc" / JUDGMENT_SET
    if target.exists() or judgments.exists():
        raise ValueError("the output already has this corpus or judgment set; delete it first")
    manifest = json.loads((desk / "manifest.json").read_text(encoding="utf-8"))
    if manifest["corpus_id"] != "sdc-desk" or corpus_hash(manifest) != manifest["corpus_hash"]:
        raise ValueError("the source corpus is not sdc-desk, or its hash does not match")
    if any(entry["path"].startswith(FOLDER + "/") for entry in manifest["files"]):
        raise ValueError("the folder of the pages is already in the source corpus")
    pages = load_pages(pages_folder)
    desk_passages = read_rows(desk / "passages.jsonl")
    questions, counts = make_questions(pages, desk_passages)

    for entry in manifest["files"]:
        place(desk / entry["path"], target / entry["path"])
    for name in ("duplicate-clusters.jsonl", "versions.jsonl"):
        place(desk / name, target / name)
    (target / FOLDER).mkdir(parents=True)
    records = []
    for page in pages:
        data = page.source.read_bytes()
        records.append(page_records(page, data))
        # A copy: the date is set, and the picture that was given stays as it is.
        path = target / FOLDER / page.name
        path.write_bytes(data)
        stamp = modified_at(page.number).timestamp()
        os.utime(path, (stamp, stamp))
        manifest["files"].append({"path": f"{FOLDER}/{page.name}", "byte_count": len(data), "sha256": sha256(data)})
    manifest["files"].sort(key=lambda entry: entry["path"])
    for position, name in enumerate(("corpus.jsonl", "passages.jsonl", "extraction-truth.jsonl")):
        rows = desk_passages if name == "passages.jsonl" else read_rows(desk / name)
        rows += [record[position] for record in records]
        manifest["sidecars"][name] = write_rows(target / name, rows)
    manifest["document_count"] += len(pages)
    manifest["passage_count"] += len(pages)
    manifest["corpus_hash"] = corpus_hash(manifest)
    (target / "manifest.json").write_bytes((canonical(manifest) + "\n").encode())
    write_judgments(judgments, questions, manifest["corpus_hash"], verified_by)
    return counts | {"pages": len(pages), "documents": manifest["document_count"]}


def bootstrap(clusters: list[list[float]], draws: int = DRAWS, seed: str = BOOTSTRAP_SEED) -> tuple[float, float]:
    """The 95 % percentile interval of the mean of paired differences; what depends on each other is one cluster."""
    generator = random.Random(seed)
    sums = [(sum(cluster), len(cluster)) for cluster in clusters]
    drawn = (generator.choices(sums, k=len(sums)) for _ in range(draws))
    means = sorted(sum(total for total, _ in draw) / sum(count for _, count in draw) for draw in drawn)
    return means[math.floor(0.025 * draws)], means[math.ceil(0.975 * draws) - 1]


def page_of(query: str) -> str:
    """What the questions of one printed page share: their ID without the kind. Others are on their own."""
    parts = QUESTION_ID.fullmatch(query)
    return query.replace(f"-{parts.group(1)}-", "-", 1) if parts else query


def groups_of(row: dict) -> list[tuple[str, str]]:
    """The groups of one question: from its ID for a printed page, else from what the result says."""
    parts = QUESTION_ID.fullmatch(row["query_id"])
    if parts:
        kind, damage, language = parts.groups()
        return [("all", "all"), ("kind", kind), ("damage", damage), ("language", language)]
    groups = [("all", "all")]
    if row.get("kind"):
        groups.append(("kind", row["kind"]))
    groups.append(("language", row["language_slice"]))
    return groups


def read_result(path: Path) -> tuple[dict, dict[str, dict]]:
    report = json.loads(path.read_text(encoding="utf-8"))
    rows = {row["query_id"]: row for row in report["quality"]["per_query"]}
    return report["dataset"], rows


def score_pair(old_path: Path, new_path: Path) -> list[dict]:
    """One row for each group and measure of a pair of results, in points of 100."""
    (old_set, old), (new_set, new) = read_result(old_path), read_result(new_path)
    if old_set["fingerprint"] != new_set["fingerprint"] or old.keys() != new.keys() or not old:
        raise ValueError("the two results of a pair do not have the same questions and judgments")
    groups: dict[tuple[str, str], list[str]] = {}
    for query in sorted(old):
        for group in groups_of(old[query]):
            groups.setdefault(group, []).append(query)
    order = ("all", "kind", "damage", "language")
    rows = []
    for group, value in sorted(groups, key=lambda group: (order.index(group[0]), group[1])):
        for metric, label in METRICS:
            both, clusters = [], {}
            for query in groups[group, value]:
                before, after = (side[query]["metrics"].get(metric) for side in (old, new))
                if before is None or after is None:
                    continue
                both.append((before, after))
                clusters.setdefault(page_of(query), []).append(100 * (after - before))
            if not both:
                continue
            low, high = bootstrap(list(clusters.values()))
            rows.append({
                "set": old_set["judgment_set_id"],
                "group": group,
                "value": value,
                "measure": label,
                "questions": len(both),
                "old": 100 * sum(before for before, _ in both) / len(both),
                "new": 100 * sum(after for _, after in both) / len(both),
                "difference": sum(map(sum, clusters.values())) / len(both),
                "low": low,
                "high": high,
            })
    return rows


def table(rows: list[dict]) -> str:
    lines = [
        "Points of 100. The interval is the 95 % paired bootstrap of the difference "
        f"({DRAWS:,} draws). Recall@10 counts a family of exact copies once.",
        "",
        "| Set | Group | Measure | Questions | Old | New | Difference | 95 % interval |",
        "|---|---|---|---:|---:|---:|---:|---|",
    ]
    for row in rows:
        group = "all" if row["group"] == "all" else f"{row['group']}: {row['value']}"
        lines.append(
            f"| {row['set']} | {group} | {row['measure']} | {row['questions']} | {row['old']:.2f} "
            f"| {row['new']:.2f} | {row['difference']:+.2f} | {row['low']:+.2f} to {row['high']:+.2f} |"
        )
    return "\n".join(lines) + "\n"


def write_scores(pairs: list[tuple[Path, Path]], output: Path) -> None:
    rows = [row for old, new in pairs for row in score_pair(old, new)]
    output.mkdir(parents=True, exist_ok=True)
    (output / "scores.json").write_bytes((json.dumps({"draws": DRAWS, "rows": rows}, indent=2) + "\n").encode())
    (output / "scores.md").write_bytes(table(rows).encode())


def pair_of(value: str) -> tuple[Path, Path]:
    parts = value.split(",")
    if len(parts) != 2 or not all(parts):
        raise argparse.ArgumentTypeError("a pair is <old results.json>,<new results.json>")
    return Path(parts[0]), Path(parts[1])


def main(arguments: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    commands = parser.add_subparsers(dest="command", required=True)
    corpus = commands.add_parser("corpus", help="make the bench root of the printed pages")
    corpus.add_argument("--corpus", required=True, type=Path, help="the folder of sdc-desk")
    corpus.add_argument("--pages", required=True, type=Path, help="the folder with print-clean, -poor, -scan")
    corpus.add_argument("--output", required=True, type=Path, help="the bench root to make")
    corpus.add_argument("--verified-by", required=True, help="who checked the questions: human:<id> or llm:<m>@<r>")
    scores = commands.add_parser("scores", help="compare pairs of results group by group")
    scores.add_argument("--pair", required=True, action="append", type=pair_of)
    scores.add_argument("--output", required=True, type=Path)
    options = parser.parse_args(arguments)
    try:
        if options.command == "corpus":
            counts = make_corpus(options.corpus, options.pages, options.output, options.verified_by)
            print(json.dumps(counts, sort_keys=True))
        else:
            write_scores(options.pair, options.output)
    except (OSError, ValueError, KeyError) as error:
        print(f"ocr_search: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
