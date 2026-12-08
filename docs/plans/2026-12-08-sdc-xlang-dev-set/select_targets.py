"""Seeded, city-anchored target selection for sdc-xlang-dev-v1 (plan D3).

Development tooling for one plan; standard library only; never shipped.

Every target is an `sdc-s` document in en-US or pt-BR that names exactly one
anchor city. Each anchor city occurs only in documents of its own language,
which the script asserts, so a query that names the city has no relevant
document in the query language (the SPEC-0004 cross_language definition).

For each target the script picks an evidence passage: a paragraph or list
item, not a heading, not boilerplate, without digits, of at least six words,
that does not itself name the city. It then lists every target-language
document (copies and versions included) that names the city and contains the
same passage text: the candidate relevant set the drafter judges. A passage
text is used at most twice per direction, each time with a different city,
so near-twin queries stay rare and never share a city.

The script reads `sdc-s` and the `sdc-v3` *dev* queries and document qrels,
to exclude the relevant documents of the existing cross_language queries. It never reads a `test` file.

Usage, from the repository root:
    python docs/plans/2026-12-08-sdc-xlang-dev-set/select_targets.py \
        --corpus bench/corpora/sdc/sdc-s \
        --exclude-qrels bench/qrels/sdc/sdc-v3/qrels.dev.documents.jsonl \
        --output docs/plans/2026-12-08-sdc-xlang-dev-set/targets.jsonl
"""

from __future__ import annotations

import argparse
import collections
import json
import random
import re
import sys
from pathlib import Path

SEED = "sdc-xlang-dev-v1-targets-v1"
PER_DIRECTION = 80
MIN_WORDS = 6
MAX_RELEVANT = 40
MAX_FACT_USES = 2  # per direction, each use in a different city

CITIES = {
    "en": ("Boston", "Seattle", "Austin", "Denver", "Portland"),
    "pt": ("Coimbra", "Lisboa", "Braga", "Porto", "Faro"),
}
LANGUAGE_TAG = {"en": "en-US", "pt": "pt-BR"}
# direction id -> (query language, target language)
DIRECTIONS = {"pt-BR->en-US": ("pt", "en"), "en-US->pt-BR": ("en", "pt")}
CANONICAL_ID = re.compile(r"^doc-([a-z]+(?:-[a-z]+)*)-(en|pt)-(\d+)$")
EVIDENCE_KINDS = {"paragraph", "list_item"}


def city_pattern(city: str) -> re.Pattern[str]:
    return re.compile(r"(?<!\w)" + re.escape(city) + r"(?!\w)")


def normalize(text: str) -> str:
    return " ".join(text.lower().split())


def read_jsonl(path: Path):
    with path.open(encoding="utf-8") as handle:
        for line in handle:
            if line.strip():
                yield json.loads(line)


def doc_language(row: dict) -> str | None:
    languages = row["metadata"].get("languages") or []
    for short, tag in LANGUAGE_TAG.items():
        if languages == [tag]:
            return short
    return None


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--corpus", type=Path, required=True)
    parser.add_argument("--exclude-qrels", type=Path, action="append", default=[])
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args(argv)

    for path in args.exclude_qrels:
        if "test" in path.name:
            parser.error(f"refusing to read a test file: {path.name}")

    docs = {row["_id"]: row for row in read_jsonl(args.corpus / "corpus.jsonl")}
    passages = collections.defaultdict(list)
    for row in read_jsonl(args.corpus / "passages.jsonl"):
        passages[row["document_id"]].append(row)

    # Exclude the relevant documents of existing cross_language queries only:
    # broad categories (exploratory, policy-wide) mark most documents of a
    # family relevant, and excluding those would empty whole cells.
    excluded = set()
    for path in args.exclude_qrels:
        split = path.name.split(".")[1]
        queries = path.parent / f"queries.{split}.jsonl"
        cross = {
            q["_id"] for q in read_jsonl(queries) if q["category"] == "cross_language"
        }
        for row in read_jsonl(path):
            if row["query_id"] in cross and row.get("grade", 0) >= 1:
                excluded.add(row["document_id"])

    patterns = {c: city_pattern(c) for cs in CITIES.values() for c in cs}

    # Cities named by each document, and the absence check over the corpus.
    cities_of: dict[str, list[str]] = {}
    for doc_id, row in docs.items():
        named = [c for c, p in patterns.items() if p.search(row["text"])]
        if not named:
            continue
        cities_of[doc_id] = named
        language = doc_language(row)
        for city in named:
            home = next(lg for lg, cs in CITIES.items() if city in cs)
            if language is not None and language != home:
                raise SystemExit(
                    f"absence check failed: {city} occurs in {doc_id} ({language})"
                )

    # Target-language documents by city, for the candidate relevant sets.
    by_city = collections.defaultdict(list)
    for doc_id, named in cities_of.items():
        language = doc_language(docs[doc_id])
        if language is None:
            continue
        for city in named:
            by_city[city].append(doc_id)

    def relevant_for(city: str, passage_text: str) -> list[str]:
        needle = normalize(passage_text)
        return sorted(
            d for d in by_city[city] if needle in normalize(docs[d]["text"])
        )

    rng = random.Random(SEED)
    targets = []
    used_docs: set[str] = set()
    for direction, (query_lang, target_lang) in DIRECTIONS.items():
        cells = collections.defaultdict(list)
        for doc_id in sorted(docs):
            match = CANONICAL_ID.match(doc_id)
            if not match or match.group(2) != target_lang:
                continue
            row = docs[doc_id]
            if doc_language(row) != target_lang or doc_id in excluded:
                continue
            if row["metadata"].get("is_latest") is False:
                continue
            named = cities_of.get(doc_id, [])
            if len(named) != 1:
                continue
            cells[(match.group(1), named[0])].append(doc_id)

        used_facts: collections.Counter[str] = collections.Counter()
        used_pairs: set[tuple[str, str]] = set()
        cell_keys = sorted(cells)
        for key in cell_keys:
            rng.shuffle(cells[key])
        chosen: list[dict] = []
        # Round-robin over the cells so every family x city cell is covered.
        while len(chosen) < PER_DIRECTION and any(cells[k] for k in cell_keys):
            for family, city in cell_keys:
                if len(chosen) >= PER_DIRECTION:
                    break
                while cells[(family, city)]:
                    doc_id = cells[(family, city)].pop()
                    if doc_id in used_docs:
                        continue
                    pick = pick_passage(
                        rng, doc_id, city, passages[doc_id], patterns,
                        relevant_for, used_facts, used_pairs,
                    )
                    if pick is None:
                        continue
                    passage, relevant = pick
                    used_docs.add(doc_id)
                    used_facts[normalize(passage["text"])] += 1
                    used_pairs.add((city, normalize(passage["text"])))
                    chosen.append(
                        {
                            "direction": direction,
                            "query_language": LANGUAGE_TAG[query_lang],
                            "target_language": LANGUAGE_TAG[target_lang],
                            "family": family,
                            "city": city,
                            "document_id": doc_id,
                            "passage_id": passage["_id"],
                            "passage_text": passage["text"],
                            "candidate_relevant": relevant,
                        }
                    )
                    break
        if len(chosen) < PER_DIRECTION:
            raise SystemExit(
                f"{direction}: only {len(chosen)} targets, need {PER_DIRECTION}"
            )
        prefix = "t-pt2en" if query_lang == "pt" else "t-en2pt"
        for index, target in enumerate(chosen, start=1):
            target = {"target_id": f"{prefix}-{index:03d}", **target}
            targets.append(target)

    args.output.parent.mkdir(parents=True, exist_ok=True)
    with args.output.open("w", encoding="utf-8", newline="\n") as handle:
        for target in targets:
            handle.write(json.dumps(target, ensure_ascii=False, sort_keys=False) + "\n")

    summary = collections.Counter((t["direction"], t["family"]) for t in targets)
    for key in sorted(summary):
        print(*key, summary[key])
    sizes = [len(t["candidate_relevant"]) for t in targets]
    print("targets", len(targets), "relevant-set size min/median/max",
          min(sizes), sorted(sizes)[len(sizes) // 2], max(sizes))
    return 0


def pick_passage(
    rng, doc_id, city, candidates, patterns, relevant_for, used_facts, used_pairs
):
    eligible = []
    for passage in candidates:
        text = passage["text"]
        if passage["kind"] not in EVIDENCE_KINDS:
            continue
        if passage.get("boilerplate_family_id") is not None:
            continue
        if any(ch.isdigit() for ch in text) or len(text.split()) < MIN_WORDS:
            continue
        if any(p.search(text) for p in patterns.values()):
            continue
        fact = normalize(text)
        if used_facts[fact] >= MAX_FACT_USES or (city, fact) in used_pairs:
            continue
        relevant = relevant_for(city, text)
        if doc_id not in relevant or len(relevant) > MAX_RELEVANT:
            continue
        eligible.append((passage, relevant))
    if not eligible:
        return None
    return eligible[rng.randrange(len(eligible))]


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
