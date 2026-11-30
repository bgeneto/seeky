"""Per-category reviewer agreement on a prompt-v1 review log (D-0116/D-0118).

The goal requires: when a reviewer changes more than 30 % of the drafts, keep
the drafts, record the rate per category, adjudicate every dispute, and flag a
category below 70 % agreement as low confidence.

Agreement is per pooled document pair:

- ``accept`` agrees with every draft of the query;
- ``fix_grades`` disagrees on each entry whose grade differs from the draft;
- ``reject`` implicitly grades every positive draft 0 and is counted as a
  disagreement on those pairs (the query itself is never removed, D-0118);
- ``fix_query`` / ``needs_adjudication`` are undecided, not disagreements, and
  are reported separately.

Dev split only. Reads the pool drafts, the review log, and the published base
set (for categories); writes JSON and a markdown table.

Usage:
  python review-agreement.py --review <log> --pool <pool dir> --queries <set>
                             [--output agreement.json] [--markdown table.md]
"""

from __future__ import annotations

import argparse
import json
from collections import defaultdict
from pathlib import Path

THRESHOLD = 0.70


def read_jsonl(path: Path) -> list[dict]:
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]


def pct(value: float) -> str:
    return f"{value * 100:.2f}"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--review", type=Path, required=True)
    parser.add_argument("--pool", type=Path, required=True, help="pool directory with qrels.draft.documents.jsonl")
    parser.add_argument("--queries", type=Path, required=True, help="published set, e.g. bench/qrels/sdc/sdc-v1")
    parser.add_argument("--split", default="dev")
    parser.add_argument("--output", type=Path, default=None)
    parser.add_argument("--markdown", type=Path, default=None)
    args = parser.parse_args()

    queries = {row["_id"]: row for row in read_jsonl(args.queries / f"queries.{args.split}.jsonl")}
    drafts: dict[str, list[dict]] = defaultdict(list)
    for row in read_jsonl(args.pool / "qrels.draft.documents.jsonl"):
        drafts[row["query_id"]].append(row)

    per_category: dict[str, dict] = defaultdict(
        lambda: {"queries": 0, "agree": 0, "disagree": 0, "undecided": 0,
                 "accept": 0, "fix_grades": 0, "reject": 0,
                 "fix_query": 0, "needs_adjudication": 0}
    )
    reviewed = 0
    for row in read_jsonl(args.review):
        query_id, verdict = row["query_id"], row["verdict"]
        category = queries.get(query_id, {}).get("category", "unknown")
        bucket = per_category[category]
        rows = drafts.get(query_id, [])
        reviewed += 1
        bucket["queries"] += 1
        bucket[verdict] = bucket.get(verdict, 0) + 1
        if verdict == "accept":
            bucket["agree"] += len(rows)
        elif verdict == "fix_grades":
            bucket["agree"] += len(rows)
            for item in row.get("document_grades", []):
                if item["grade"] != item["draft_grade"]:
                    bucket["agree"] -= 1
                    bucket["disagree"] += 1
        elif verdict == "reject":
            positive = sum(1 for draft in rows if draft["grade"] > 0)
            bucket["agree"] += len(rows) - positive
            bucket["disagree"] += positive
        else:  # fix_query / needs_adjudication: undecided pairs
            bucket["undecided"] += len(rows)

    categories = []
    for name in sorted(per_category):
        b = per_category[name]
        compared = b["agree"] + b["disagree"]
        agreement = b["agree"] / compared if compared else None
        categories.append(
            {
                "category": name,
                "queries": b["queries"],
                "compared_pairs": compared,
                "changed_pairs": b["disagree"],
                "agreement": agreement,
                "low_confidence": agreement is not None and agreement < THRESHOLD,
                "undecided_pairs": b["undecided"],
                "verdicts": {v: b[v] for v in ("accept", "fix_grades", "reject",
                                                "fix_query", "needs_adjudication") if b[v]},
            }
        )
    disagreed = sum(item["changed_pairs"] for item in categories)
    compared = sum(item["compared_pairs"] for item in categories)
    report = {
        "schema_version": 1,
        "review": args.review.name,
        "reviewed_queries": reviewed,
        "pool_queries": len(drafts),
        "compared_pairs": compared,
        "changed_pairs": disagreed,
        "change_rate": (disagreed / compared) if compared else None,
        "threshold": THRESHOLD,
        "categories": categories,
    }
    if args.output is not None:
        args.output.write_text(json.dumps(report, indent=2, sort_keys=True) + "\n", encoding="utf-8")

    lines = [
        "# Reviewer agreement by category",
        "",
        f"Log: `{args.review.name}` - {reviewed} of {len(drafts)} pooled queries reviewed; "
        f"{disagreed} of {compared} compared pairs changed "
        f"({pct(disagreed / compared) if compared else '-'} %); "
        f"a category below {pct(THRESHOLD)} % agreement is flagged low confidence.",
        "",
        "| Category | Queries | Compared pairs | Changed pairs | Agreement | Low confidence | Verdicts |",
        "|---|---:|---:|---:|---:|---|---|",
    ]
    for item in categories:
        agreement = "-" if item["agreement"] is None else f"{pct(item['agreement'])} %"
        verdicts = ", ".join(f"{name} {count}" for name, count in item["verdicts"].items())
        lines.append(
            f"| `{item['category']}` | {item['queries']} | {item['compared_pairs']} "
            f"| {item['changed_pairs']} | {agreement} "
            f"| {'**low**' if item['low_confidence'] else ''} | {verdicts} |"
        )
    text = "\n".join(lines) + "\n"
    if args.markdown is not None:
        args.markdown.write_text(text, encoding="utf-8")
    print(text, end="")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
