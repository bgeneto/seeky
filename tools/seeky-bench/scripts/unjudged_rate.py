#!/usr/bin/env python3
"""Unjudged top-k rate for a TREC run against graded document judgments.

Answers one question before a quality number is trusted: of the documents a
system actually returned in its first *k* results, how many carry no judgment
at all?  A high rate means the qrels are sparse relative to the collection, so
treating a missing judgment as grade 0 (the TREC convention the evaluator uses)
penalises every system for retrieving plausible documents nobody pooled.

Method (document level; passage judgments are not used):

* one denominator row per returned result in the first *k* ranks of the run;
* *unjudged* = no qrels row for that (query_id, document_id) pair;
* *explicit zero* = a qrels row with grade 0 (judged, and judged irrelevant);
* *relevant* = a qrels row with grade 1-3.

A query that returns nothing contributes no rows; ``queries_without_results``
reports that separately so the denominator is never silently inflated.

Stdlib only, deterministic output, no absolute paths in the artifact.  This is
offline evidence tooling for `tools/seeky-bench`; it never ships (ADR-0008).
"""

from __future__ import annotations

import argparse
import json
import os
import sys
from collections import defaultdict

SCHEMA_VERSION = 1


def load_judgments(path: str) -> dict[str, dict[str, int]]:
    """query_id -> {document_id: grade}."""
    judgments: dict[str, dict[str, int]] = defaultdict(dict)
    with open(path, "r", encoding="utf-8") as handle:
        for line in handle:
            if not line.strip():
                continue
            row = json.loads(line)
            judgments[row["query_id"]][row["document_id"]] = int(row["grade"])
    return judgments


def load_queries(path: str) -> dict[str, dict[str, str]]:
    """query_id -> {"language_slice": ..., "category": ...}."""
    queries: dict[str, dict[str, str]] = {}
    with open(path, "r", encoding="utf-8") as handle:
        for line in handle:
            if not line.strip():
                continue
            row = json.loads(line)
            queries[row["_id"]] = {
                "language_slice": row.get("language_slice", "unknown"),
                "category": row.get("category", "unknown"),
                "configuration": row.get("configuration", "default"),
            }
    return queries


def load_run(path: str, k: int) -> dict[str, list[str]]:
    """query_id -> the first *k* document ids in rank order."""
    ranked: dict[str, list[tuple[int, str]]] = defaultdict(list)
    with open(path, "r", encoding="utf-8") as handle:
        for line in handle:
            if not line.strip():
                continue
            fields = line.split()
            if len(fields) < 4:
                raise SystemExit(f"malformed TREC row: {line!r}")
            query_id, _, document_id, rank = fields[0], fields[1], fields[2], int(fields[3])
            ranked[query_id].append((rank, document_id))
    return {query_id: [doc for _, doc in sorted(rows)[:k]] for query_id, rows in ranked.items()}


class Bucket:
    """Counters for one slice of the run."""

    __slots__ = ("queries", "returned", "unjudged", "explicit_zero", "relevant")

    def __init__(self) -> None:
        self.queries = 0
        self.returned = 0
        self.unjudged = 0
        self.explicit_zero = 0
        self.relevant = 0

    def add(self, other: "Bucket") -> None:
        self.queries += other.queries
        self.returned += other.returned
        self.unjudged += other.unjudged
        self.explicit_zero += other.explicit_zero
        self.relevant += other.relevant

    def as_dict(self) -> dict[str, float | int]:
        return {
            "queries": self.queries,
            "topk_rows": self.returned,
            "unjudged": self.unjudged,
            "unjudged_rate": (self.unjudged / self.returned) if self.returned else None,
            "explicit_zero": self.explicit_zero,
            "relevant": self.relevant,
        }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--run", required=True, help="TREC run file")
    parser.add_argument("--qrels", required=True, help="qrels.<split>.documents.jsonl")
    parser.add_argument("--queries", required=True, help="queries.<split>.jsonl")
    parser.add_argument("--k", type=int, default=20, help="top-k depth (default: 20)")
    parser.add_argument(
        "--configuration",
        default="default",
        help="keep only queries in this evaluation configuration (default: default)",
    )
    parser.add_argument("--output", help="write the JSON report here instead of stdout")
    args = parser.parse_args(argv)

    if args.k < 1:
        parser.error("--k must be positive")

    judgments = load_judgments(args.qrels)
    queries = load_queries(args.queries)
    run = load_run(args.run, args.k)

    total = Bucket()
    by_language: dict[str, Bucket] = defaultdict(Bucket)
    by_category: dict[str, Bucket] = defaultdict(Bucket)
    per_query = []

    for query_id in sorted(queries):
        meta = queries[query_id]
        if meta["configuration"] != args.configuration:
            continue
        documents = run.get(query_id, [])
        bucket = Bucket()
        bucket.queries = 1
        if not documents:
            per_query.append(
                {"query_id": query_id, "returned": 0, "unjudged": 0, "relevant": 0}
            )
            by_language[meta["language_slice"]].queries += 1
            by_category[meta["category"]].queries += 1
            continue
        graded = judgments.get(query_id, {})
        for document_id in documents:
            bucket.returned += 1
            if document_id not in graded:
                bucket.unjudged += 1
            elif graded[document_id] == 0:
                bucket.explicit_zero += 1
            else:
                bucket.relevant += 1
        per_query.append(
            {
                "query_id": query_id,
                "returned": bucket.returned,
                "unjudged": bucket.unjudged,
                "relevant": bucket.relevant,
            }
        )
        total.add(bucket)
        by_language[meta["language_slice"]].add(bucket)
        by_category[meta["category"]].add(bucket)

    grade_counts: dict[str, int] = defaultdict(int)
    for graded in judgments.values():
        for grade in graded.values():
            grade_counts[str(grade)] += 1

    report = {
        "schema_version": SCHEMA_VERSION,
        "level": "document",
        "k": args.k,
        "configuration": args.configuration,
        "run": os.path.basename(args.run),
        "qrels": os.path.basename(args.qrels),
        "queries": os.path.basename(args.queries),
        "judgments": {
            "queries": len(judgments),
            "rows": sum(len(graded) for graded in judgments.values()),
            "grade_counts": dict(sorted(grade_counts.items())),
        },
        "queries_without_results": sum(
            1
            for query_id, meta in queries.items()
            if meta["configuration"] == args.configuration and query_id not in run
        ),
        "totals": total.as_dict(),
        "by_language": {key: by_language[key].as_dict() for key in sorted(by_language)},
        "by_category": {key: by_category[key].as_dict() for key in sorted(by_category)},
        "per_query": per_query,
    }
    text = json.dumps(report, indent=2, sort_keys=True) + "\n"
    if args.output:
        with open(args.output, "w", encoding="utf-8", newline="\n") as handle:
            handle.write(text)
    else:
        sys.stdout.write(text)
    rate = total.as_dict()["unjudged_rate"]
    print(
        f"unjudged@{args.k} = {total.unjudged}/{total.returned}"
        + (f" = {rate:.4f}" if rate is not None else " (no rows)")
        + f"; queries without results: {report['queries_without_results']}",
        file=sys.stderr,
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
