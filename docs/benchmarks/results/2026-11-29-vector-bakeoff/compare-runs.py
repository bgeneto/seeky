"""Set-overlap diagnostics for the WP-2.9 vector runs.

This script computes **no information-retrieval metric**. Every nDCG, MRR, and
Recall@100 figure comes from `seeky-eval` through `seeky-bench bakeoff`; what is
computed here is the overlap between two committed TREC runs of the same
queries — the definition gate Q5 uses ("Recall@100 versus exact f32"), which is
a candidate-set intersection and not a graded-relevance measure. The WP-2.8
report's `analyze-runs.ps1` draws the same line.

    python compare-runs.py --raw docs/benchmarks/results/2026-11-29-vector-bakeoff/raw \
        --slice beir-scifact --depth 100

Writes `raw/diagnostics-<slice>.json` and prints one table per model.
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path

VARIANTS = [
    "flat-f32",
    "int8",
    "int8-rescore",
    "binary",
    "binary-rescore",
    "usearch-f32",
    "usearch-i8",
]
MRL_MODELS = ["bekko-a8m", "bekko-a25m"]
MODELS = [
    "bekko-a8m",
    "bekko-a25m",
    "granite-97m-r2",
    "gte-multilingual-base",
    "arctic-m-v2",
    "granite-311m-r2",
]


def read_run(path: Path, depth: int) -> dict[str, list[str]]:
    """Query id -> the first `depth` document ids, in rank order."""
    run: dict[str, list[str]] = {}
    with path.open("r", encoding="utf-8") as handle:
        for line in handle:
            parts = line.split()
            if len(parts) != 6:
                continue
            query, _, document, rank = parts[0], parts[1], parts[2], int(parts[3])
            if rank > depth:
                continue
            run.setdefault(query, []).append(document)
    return run


def overlap(reference: dict[str, list[str]], candidate: dict[str, list[str]], depth: int) -> dict:
    queries = sorted(set(reference) & set(candidate))
    if not queries:
        return {"queries": 0}
    at_k = 0
    found = 0
    expected = 0
    identical = 0
    for query in queries:
        ref = set(reference[query][:depth])
        cand = candidate[query][:depth]
        if ref and cand[: len(ref)] == reference[query][:depth]:
            identical += 1
        at_k += sum(1 for document in cand if document in ref)
        found += len(cand)
        expected += len(ref)
    return {
        "queries": len(queries),
        "recall_at_k": round(at_k / expected, 6) if expected else None,
        "precision_at_k": round(at_k / found, 6) if found else None,
        "identical_rankings": identical,
        "identical_share": round(identical / len(queries), 6),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--raw",
        default=str(Path(__file__).resolve().parent / "raw"),
    )
    parser.add_argument("--slice", required=True)
    parser.add_argument("--depth", type=int, default=100)
    args = parser.parse_args()

    raw = Path(args.raw)
    report = {"slice": args.slice, "depth": args.depth, "models": {}}
    for model in MODELS:
        reference_path = raw / f"{model}-{args.slice}-exact-f32.trec"
        if not reference_path.exists():
            continue
        reference = read_run(reference_path, args.depth)
        entries = {}
        names = list(VARIANTS)
        if model in MRL_MODELS:
            names += ["int8-mrl256", "binary-mrl256", "usearch-i8-mrl256", "int8-mrl128", "binary-mrl128", "usearch-i8-mrl128"]
        for name in names:
            variant = name.split("-mrl")[0]
            path = raw / f"{model}-{args.slice}-{name}.trec"
            if not path.exists():
                continue
            # A truncated space is its own reference: truncation changes the
            # metric, so a Matryoshka row is compared with the exact scan *of
            # its own dimension*, never with the untruncated one.
            if "-mrl" in name:
                mrl_reference_path = raw / f"{model}-{args.slice}-flat-f32-mrl{name.split('-mrl')[1]}.trec"
                if not mrl_reference_path.exists():
                    continue
                reference_for_row = read_run(mrl_reference_path, args.depth)
            else:
                mrl_reference_path = None
                reference_for_row = reference
            entries[name] = {
                "variant": variant,
                "run": path.name,
                "reference": (mrl_reference_path or reference_path).name,
                **overlap(reference_for_row, read_run(path, args.depth), args.depth),
            }
        report["models"][model] = {"reference": reference_path.name, "variants": entries}

    out = raw / f"diagnostics-{args.slice}.json"
    out.write_text(json.dumps(report, indent=2, sort_keys=True), encoding="utf-8")
    for model, block in report["models"].items():
        print(f"\n{model} ({args.slice}, overlap at {args.depth} vs exact f32)")
        for name, row in block["variants"].items():
            print(
                f"  {name:28s} recall@{args.depth}={row.get('recall_at_k')} "
                f"identical={row.get('identical_share')} queries={row['queries']}"
            )
    print(f"\nwrote {out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
