"""Build the sdc-xlang-dev-v1 draft records from the drafted query texts.

Development tooling for one plan; standard library only; never shipped.

The query texts are written by the drafter (`llm:claude-opus-5-5`) in
`queries-*.jsonl` next to this script, one object per line:
`{"target_id": "t-pt2en-001", "text": "..."}`. This script turns them, with
`targets.jsonl`, into the SPEC-0004 draft files under
`bench/qrels/sdc/drafts/sdc-xlang-dev-v1/`, and writes `drafting-notes.jsonl`
(the absence check and every case left for the drafter to grade by hand).

Grades (plan D3 and query-drafting-brief v1 rules 5-9), target languages only:
- 3: the document names the anchor city and states the target fact; its
  passage that states the fact is the evidence (passage grade 3).
- 1: the document states the fact but names another city (a related
  statement, wrong place); passage grade 1 on that passage. Two per query.
- 1 as well (D4 amendment): same family and same city, without the fact,
  the related document a person might open first; passage grade 1 on the
  passage that names the city. Two per query. Grade 0 documents come from the
  pool (query-language documents and other families).
Duplicate-cluster members and versions of a grade-3 document are judged on
their own text: they are grade 3 only when they hold the fact themselves.
A target-language document that names the city and holds a passage close to
the fact but not equal to it is not graded here; it is listed in the notes
for the drafter, who grades it in the query file: `near_grade` (one grade,
passage grade equal, for every near paraphrase of that query, after reading
them) or `manual_grades` (per document).

Pool rule 3 (plan D7): with `--pool-run` files, every document in the top
`--pool-depth` of any run whose languages are not the query's
target_languages is graded 0 (brief v1 rule 6, pool-judgment brief rule 3),
with a passage grade 0 on its first paragraph. With a city anchor these
documents never name the city, so the grade is also right on the merits.
Only target-language pooled documents are left for the pool drafter.

Rebuilds the whole draft from every query file each time (idempotent).
"""

from __future__ import annotations

import argparse
import collections
import hashlib
import json
import random
import re
import sys
from pathlib import Path

SET_ID = "sdc-xlang-dev-v1"
DRAFTED_BY = "llm:claude-opus-5-5@claude-opus-5-5"
BRIEF_SHA256 = "b293859e6d2aa81e83b8de5a597fe15fc7072a22f9ef28d6c3052fa28db718ce"
SEED = "sdc-xlang-dev-v1-negatives-v1"
NEGATIVES_PER_KIND = 2
NEAR_OVERLAP = 0.5

LANGUAGE_TAG = {"en": "en-US", "pt": "pt-BR"}
CITIES = {
    "en": ("Boston", "Seattle", "Austin", "Denver", "Portland"),
    "pt": ("Coimbra", "Lisboa", "Braga", "Porto", "Faro"),
}
STOP = set(
    "a an the and or of to for in on at by with is are be any each all its "
    "o a os as e ou de do da dos das em no na nos nas por para com que se um uma".split()
)


def read_jsonl(path: Path):
    with path.open(encoding="utf-8") as handle:
        for line in handle:
            if line.strip():
                yield json.loads(line)


def write_jsonl(path: Path, rows) -> None:
    with path.open("w", encoding="utf-8", newline="\n") as handle:
        for row in rows:
            handle.write(json.dumps(row, ensure_ascii=False, sort_keys=True) + "\n")


def normalize(text: str) -> str:
    return " ".join(text.lower().split())


def words(text: str) -> set[str]:
    return {w for w in re.findall(r"\w+", text.lower()) if w not in STOP and len(w) > 2}


def city_pattern(city: str) -> re.Pattern[str]:
    return re.compile(r"(?<!\w)" + re.escape(city) + r"(?!\w)")


def provenance() -> dict:
    return {
        "adjudicated_by": None,
        "drafted_by": DRAFTED_BY,
        "llm_prompt_sha256": BRIEF_SHA256,
        "state": "draft",
        "verified_by": [],
    }


def main(argv: list[str]) -> int:
    here = Path(__file__).resolve().parent
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--corpus", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--plan-dir", type=Path, default=here)
    parser.add_argument("--pool-run", type=Path, action="append", default=[])
    parser.add_argument("--pool-depth", type=int, default=20)
    args = parser.parse_args(argv)

    targets = {t["target_id"]: t for t in read_jsonl(args.plan_dir / "targets.jsonl")}
    order = list(targets)
    drafted: dict[str, dict] = {}
    for path in sorted(args.plan_dir.glob("queries-*.jsonl")):
        for row in read_jsonl(path):
            if row["target_id"] in drafted:
                raise SystemExit(f"{row['target_id']} drafted twice")
            if row["target_id"] not in targets:
                raise SystemExit(f"unknown target {row['target_id']}")
            drafted[row["target_id"]] = row

    manifest = json.loads((args.corpus / "manifest.json").read_text(encoding="utf-8"))
    docs = {row["_id"]: row for row in read_jsonl(args.corpus / "corpus.jsonl")}
    passages = collections.defaultdict(list)
    passage_by_id = {}
    for row in read_jsonl(args.corpus / "passages.jsonl"):
        passages[row["document_id"]].append(row)
        passage_by_id[row["_id"]] = row
    clusters = collections.defaultdict(set)
    for row in read_jsonl(args.corpus / "duplicate-clusters.jsonl"):
        members = set(row["member_document_ids"])
        for member in members:
            clusters[member] |= members

    def language(doc_id: str) -> str | None:
        langs = docs[doc_id]["metadata"].get("languages") or []
        for short, tag in LANGUAGE_TAG.items():
            if langs == [tag]:
                return short
        return None

    def family(doc_id: str) -> str | None:
        match = re.match(r"^doc-([a-z]+(?:-[a-z]+)*)-(en|pt)-", doc_id)
        return match.group(1) if match else None

    def fact_passage(doc_id: str, fact: str):
        needle = normalize(fact)
        # A version or near duplicate may append a revision note to the
        # fact; the passage still states it.
        for passage in passages[doc_id]:
            if needle in normalize(passage["text"]):
                return passage
        return None

    patterns = {c: city_pattern(c) for cs in CITIES.values() for c in cs}

    pooled: dict[str, set[str]] = collections.defaultdict(set)
    for run in args.pool_run:
        with run.open(encoding="utf-8") as handle:
            for line in handle:
                fields = line.split()
                if len(fields) >= 4 and int(fields[3]) <= args.pool_depth:
                    # seeky-bench writes TREC query ids with an upper-case Q.
                    pooled[fields[0].lower()].add(fields[2])

    queries, doc_rows, passage_rows, notes = [], [], [], []
    for number, target_id in enumerate(order, start=1):
        if target_id not in drafted:
            continue
        target = targets[target_id]
        entry = drafted[target_id]
        query_id = f"q-{SET_ID}-{number:06d}"
        query_lang = "pt" if target["query_language"] == "pt-BR" else "en"
        target_lang = "en" if query_lang == "pt" else "pt"
        city, fact = target["city"], target["passage_text"]
        pattern = patterns[city]
        rng = random.Random(f"{SEED}:{target_id}")

        # Absence check: no query-language document names the city.
        same_language = [
            d for d, row in docs.items()
            if language(d) == query_lang and pattern.search(row["text"])
        ]
        if same_language:
            raise SystemExit(f"{target_id}: {city} occurs in {same_language[:3]}")

        target_docs = [d for d in docs if language(d) == target_lang]
        grades: dict[str, tuple[int, list[tuple[str, int]]]] = {}
        review = []

        relevant = set(target["candidate_relevant"])
        for doc_id in sorted(relevant):
            passage = fact_passage(doc_id, fact)
            if passage is None or not pattern.search(docs[doc_id]["text"]):
                review.append({"document_id": doc_id, "why": "candidate without an exact fact passage"})
                continue
            grades[doc_id] = (3, [(passage["_id"], 3)])

        # Duplicate members and versions of grade-3 documents, on their own text.
        for doc_id in sorted({m for d in list(grades) for m in clusters.get(d, ())}):
            if doc_id in grades or language(doc_id) != target_lang:
                continue
            passage = fact_passage(doc_id, fact)
            if passage is not None and pattern.search(docs[doc_id]["text"]):
                grades[doc_id] = (3, [(passage["_id"], 3)])
            else:
                review.append({"document_id": doc_id, "why": "duplicate member without the exact fact"})

        # Near paraphrases in the anchor city: left to the drafter.
        fact_words = words(fact)
        for doc_id in target_docs:
            if doc_id in grades or not pattern.search(docs[doc_id]["text"]):
                continue
            for passage in passages[doc_id]:
                overlap = words(passage["text"]) & fact_words
                if fact_words and len(overlap) / len(fact_words) >= NEAR_OVERLAP:
                    review.append({
                        "document_id": doc_id,
                        "passage_id": passage["_id"],
                        "why": "near paraphrase in the anchor city",
                        "text": passage["text"],
                    })
                    break

        manual = {m["document_id"]: m for m in entry.get("manual_grades", [])}
        if "near_grade" in entry:
            for item in review:
                if item["why"] == "near paraphrase in the anchor city":
                    manual.setdefault(item["document_id"], {
                        "document_id": item["document_id"],
                        "grade": entry["near_grade"],
                        "passage_id": item["passage_id"],
                        "passage_grade": entry["near_grade"],
                    })
        flagged = {r["document_id"] for r in review}
        for doc_id, item in manual.items():
            grades[doc_id] = (item["grade"], [(item["passage_id"], item["passage_grade"])])

        # Hard negatives.
        other_city = sorted(
            d for d in target_docs
            if d not in grades and d not in flagged
            and fact_passage(d, fact) is not None
            and not pattern.search(docs[d]["text"])
        )
        rng.shuffle(other_city)
        for doc_id in other_city[:NEGATIVES_PER_KIND]:
            grades[doc_id] = (1, [(fact_passage(doc_id, fact)["_id"], 1)])
        same_city = sorted(
            d for d in target_docs
            if d not in grades and d not in flagged
            and family(d) == target["family"]
            and pattern.search(docs[d]["text"])
            and fact_passage(d, fact) is None
        )
        rng.shuffle(same_city)
        for doc_id in same_city[:NEGATIVES_PER_KIND]:
            city_passage = next(
                (p for p in passages[doc_id] if pattern.search(p["text"])), None
            )
            if city_passage is None:
                continue
            grades[doc_id] = (1, [(city_passage["_id"], 1)])

        rule3 = 0
        for doc_id in sorted(pooled.get(query_id, ())):
            if doc_id in grades or language(doc_id) == target_lang:
                continue
            first = next(
                (p for p in passages[doc_id] if p["kind"] in ("paragraph", "list_item")),
                passages[doc_id][0] if passages[doc_id] else None,
            )
            if first is None:
                raise SystemExit(f"{query_id}: {doc_id} has no passage")
            grades[doc_id] = (0, [(first["_id"], 0)])
            rule3 += 1

        queries.append({
            "_id": query_id,
            "category": "cross_language",
            "configuration": "default",
            "filters": None,
            "language": LANGUAGE_TAG[query_lang],
            "language_slice": "cross_lingual",
            "provenance": provenance(),
            "split": "dev",
            "target_languages": [LANGUAGE_TAG[target_lang]],
            "text": entry["text"],
        })
        for doc_id in sorted(grades):
            grade, evidence = grades[doc_id]
            doc_rows.append({
                "document_id": doc_id,
                "document_text_sha256": docs[doc_id]["metadata"]["text_sha256"],
                "evidence_passage_ids": [p for p, g in evidence if g >= 2] if grade >= 2 else [],
                "grade": grade,
                "judgment_set_id": SET_ID,
                "provenance": provenance(),
                "query_id": query_id,
                "subtopic_labels": [],
            })
            for passage_id, passage_grade in evidence:
                passage_rows.append({
                    "document_id": doc_id,
                    "evidence_spans": [],
                    "grade": passage_grade,
                    "judgment_set_id": SET_ID,
                    "passage_id": passage_id,
                    "passage_text_sha256": passage_by_id[passage_id]["text_sha256"],
                    "provenance": provenance(),
                    "query_id": query_id,
                })
        counts = collections.Counter(g for g, _ in grades.values())
        notes.append({
            "query_id": query_id,
            "target_id": target_id,
            "city": city,
            "absence_check": {"query_language_documents_naming_city": 0},
            "grades": {str(k): counts[k] for k in sorted(counts)},
            "pool_rule3_zeros": rule3,
            "review": [r for r in review if r["document_id"] not in manual],
        })

    args.output.mkdir(parents=True, exist_ok=True)
    write_jsonl(args.output / "queries.draft.jsonl", queries)
    write_jsonl(args.output / "qrels.draft.documents.jsonl", doc_rows)
    write_jsonl(args.output / "qrels.draft.passages.jsonl", passage_rows)
    write_jsonl(args.output / "pools.draft.jsonl", [])
    set_manifest = {
        "compatible_corpus_hashes": [manifest["corpus_hash"]],
        "file_sha256": {},
        "judgment_set_id": SET_ID,
        "query_counts": {"dev": len(queries), "test": 0},
        "query_file_sha256": {},
        "schema_version": 1,
        "split_seed": f"{SET_ID}-split-v1",
        "state": "draft",
        "supersedes": None,
        "test_exposure": "not-applicable",
        "test_pool_system_ids": [],
    }
    (args.output / "judgment-set.json").write_text(
        json.dumps(set_manifest, indent=2, sort_keys=True) + "\n", encoding="utf-8", newline="\n"
    )
    write_jsonl(args.plan_dir / "drafting-notes.jsonl", notes)

    open_review = sum(len(n["review"]) for n in notes)
    print(f"queries {len(queries)} documents {len(doc_rows)} passages {len(passage_rows)} "
          f"open review items {open_review}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
