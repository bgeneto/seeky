"""Evidence sheet for Claude's adjudication of model A's disputed records (D9).

Development tooling for one plan; never shipped. For every document whose
grade the review changed, it prints what D4 turns on: whether the document
states the target fact (containment, as `draft_records.py` matches it) and
whether it names the anchor city, plus the D4 grade those two facts give.
Claude reads the sheet and the document text and writes each adjudication
row; the sheet decides nothing.

Usage, from the repository root:
    python docs/plans/2026-12-08-sdc-xlang-dev-set/adjudication_sheet.py \
        --set <post-apply model A set> --review <review log> \
        --corpus bench/corpora/sdc/sdc-s --output <sheet.jsonl>
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ALIASES = {"Lisboa": ("Lisboa", "Lisbon")}


def load_jsonl(path: Path) -> list[dict]:
    with path.open(encoding="utf-8") as handle:
        return [json.loads(line) for line in handle if line.strip()]


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--set", type=Path, required=True)
    parser.add_argument("--review", type=Path, required=True)
    parser.add_argument("--corpus", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args(argv)

    targets = load_jsonl(HERE / "targets.jsonl")
    queries = {row["_id"]: row for row in load_jsonl(args.set / "queries.draft.jsonl")}
    # Query numbers follow the target order; D5 skips leave their numbers unused.
    target_of = {f"q-sdc-xlang-dev-v1-{index:06d}": target for index, target in enumerate(targets, 1)}
    pool = {(row["query_id"], row["document_id"]): row for row in load_jsonl(args.set / "qrels.draft.documents.jsonl")}

    disputes = []
    for entry in load_jsonl(args.review):
        for grade in entry["document_grades"]:
            if grade["grade"] != grade["draft_grade"]:
                disputes.append((entry, grade))
    wanted = {grade["document_id"] for _, grade in disputes}
    texts: dict[str, str] = {}
    with (args.corpus / "corpus.jsonl").open(encoding="utf-8") as handle:
        for line in handle:
            row = json.loads(line)
            if row["_id"] in wanted:
                texts[row["_id"]] = row.get("title", "") + "\n" + row["text"]

    with args.output.open("w", encoding="utf-8", newline="\n") as out:
        for entry, grade in disputes:
            query_id, document_id = entry["query_id"], grade["document_id"]
            target = target_of[query_id]
            city = target["city"]
            names = ALIASES.get(city, (city,))
            if not any(name in queries[query_id]["text"] for name in (*names, "Lisbon")):
                raise SystemExit(f"{query_id}: query text does not name {city}; target order is off")
            text = texts[document_id]
            has_fact = target["passage_text"].rstrip(".") in text
            has_city = any(name in text for name in names)
            d4 = 3 if has_fact and has_city else 1 if has_fact or has_city else 0
            out.write(json.dumps({
                "query_id": query_id,
                "document_id": document_id,
                "query": queries[query_id]["text"],
                "city": city,
                "fact": target["passage_text"],
                "draft_grade": grade["draft_grade"],
                "review_grade": grade["grade"],
                "review_reason": grade["reason"],
                "has_fact": has_fact,
                "has_city": has_city,
                "d4_grade": d4,
                "pool_state": pool[(query_id, document_id)]["provenance"]["state"],
            }, ensure_ascii=False) + "\n")
    print(json.dumps({"disputes": len(disputes)}))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
