"""Assemble the Stage A matrix and the quality x bytes Pareto frontier.

Reads only the machine-written artifacts (``results-<corpus>.json`` from
``seeky-bench bakeoff --stage screen``, the Stage 0 metadata CSV, and the model
lock), so no number in the report is transcribed by hand. Writes
``stage-a-matrix.csv`` and ``stage-a-matrix.md`` beside this script.

Usage: python assemble_matrix.py
"""

from __future__ import annotations

import argparse
import csv
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
CORPORA = [("pt", "mldr-pt"), ("en", "beir-scifact")]


def load(path: Path) -> dict:
    return json.loads(path.read_text(encoding="utf-8"))


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--workspace", default=None,
                        help="external Stage A workspace, to read the repeat-run counters")
    args = parser.parse_args()
    metadata = {}
    with (HERE / "stage-a-candidates.csv").open(encoding="utf-8") as handle:
        for row in csv.DictReader(handle):
            metadata[row["id"]] = row
    lock = load(Path(HERE / "model-lock.json")) if (HERE / "model-lock.json").is_file() else {}

    rows: dict[str, dict] = {}
    for language, corpus in CORPORA:
        report = load(HERE / f"results-{corpus}.json")
        assert report["stage"] == "screen" and report["split"] == "dev", report["stage"]
        for candidate in report["candidates"]:
            key = candidate["id"]
            entry = rows.setdefault(key, {
                "id": key,
                "revision": candidate["revision"],
                "tier": metadata.get(key, {}).get("tier", ""),
                "license": metadata.get(key, {}).get("license", ""),
                "dimension": metadata.get(key, {}).get("dimension", ""),
                "deployed_bytes": int(metadata.get(key, {}).get("deployed_bytes", 0)),
                "reference_bytes": int(metadata.get(key, {}).get("fp32_bytes", 0)),
                "onnx": metadata.get(key, {}).get("onnx", ""),
                "locked_bytes": lock.get(key, {}).get("total_bytes", 0),
            })
            quality = candidate["quality"]
            entry[f"ndcg10_{language}"] = quality["ndcg_10"]
            entry[f"mrr10_{language}"] = quality["mrr_10"]
            entry[f"recall100_{language}"] = quality["recall_100"]
            entry[f"queries_{language}"] = None

    ordered = sorted(rows.values(), key=lambda row: row["id"])
    for entry in ordered:
        ndcg = [entry[f"ndcg10_{language}"] for language, _ in CORPORA if entry.get(f"ndcg10_{language}") is not None]
        entry["macro_ndcg10"] = sum(ndcg) / len(ndcg) if ndcg else None
        entry["mean_mrr10"] = sum(
            entry[f"mrr10_{language}"] for language, _ in CORPORA if entry.get(f"mrr10_{language}") is not None
        ) / len(ndcg) if ndcg else None
        entry["mean_recall100"] = sum(
            entry[f"recall100_{language}"] for language, _ in CORPORA if entry.get(f"recall100_{language}") is not None
        ) / len(ndcg) if ndcg else None

    # Pareto: maximise macro nDCG@10, minimise deployed bytes.
    frontier = []
    for candidate in ordered:
        dominated_by = [
            other["id"]
            for other in ordered
            if other["id"] != candidate["id"]
            and other["macro_ndcg10"] is not None and candidate["macro_ndcg10"] is not None
            and other["macro_ndcg10"] >= candidate["macro_ndcg10"]
            and other["deployed_bytes"] <= candidate["deployed_bytes"]
            and (other["macro_ndcg10"] > candidate["macro_ndcg10"]
                 or other["deployed_bytes"] < candidate["deployed_bytes"])
        ]
        candidate["pareto"] = not dominated_by
        candidate["dominated_by"] = ",".join(dominated_by)
        if not dominated_by:
            frontier.append(candidate["id"])

    def pct(value):
        return "" if value is None else f"{value * 100:.2f}"

    def mb(value):
        return f"{value / 1e6:.1f}" if value else ""

    fields = ["id", "revision", "tier", "license", "dimension", "deployed_bytes", "reference_bytes",
              "locked_bytes", "ndcg10_pt", "ndcg10_en", "macro_ndcg10", "mean_mrr10", "mean_recall100",
              "pareto", "dominated_by", "onnx"]
    with (HERE / "stage-a-matrix.csv").open("w", encoding="utf-8", newline="") as handle:
        writer = csv.DictWriter(handle, fieldnames=fields)
        writer.writeheader()
        for entry in ordered:
            writer.writerow({field: entry.get(field, "") for field in fields})

    lines = [
        "| Candidate | Tier | License | Dims | Deployed MB | Ref MB | nDCG@10 pt | nDCG@10 en | Macro nDCG@10 | MRR@10 (mean) | Recall@100 (mean) | Pareto |",
        "|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|:--:|",
    ]
    for entry in ordered:
        lines.append(
            f"| `{entry['id']}` | {entry['tier']} | {entry['license']} | {entry['dimension']} | "
            f"{mb(entry['deployed_bytes'])} | {mb(entry['reference_bytes'])} | "
            f"{pct(entry.get('ndcg10_pt'))} | {pct(entry.get('ndcg10_en'))} | "
            f"{pct(entry['macro_ndcg10'])} | {pct(entry['mean_mrr10'])} | {pct(entry['mean_recall100'])} | "
            f"{'yes' if entry['pareto'] else 'no'} |"
        )
    (HERE / "stage-a-matrix.md").write_text("\n".join(lines) + "\n", encoding="utf-8")
    print("\n".join(lines))
    print(f"\nPareto frontier: {', '.join(frontier)}")

    # Sanitized cache-key evidence. The screen's own summary holds absolute
    # cache paths, which never enter the repository; the digests and the
    # repeat counters are the reproducible part.
    keys = []
    for _language, corpus in CORPORA:
        summary = load(HERE / f"screen-{corpus}.json")
        for row in summary["candidates"]:
            keys.append({
                "slice": corpus,
                "candidate": row["candidate"],
                "revision": row["revision"],
                "variant": row["variant"],
                "input_sha256": row["input_sha256"],
                "run_trec": "<cache>/stage-a/<candidate>/<revision>/<variant>/<input_sha256>/run.trec",
            })
    repeat = {}
    for _language, corpus in CORPORA:
        repro = Path(args.workspace) / "out" / f"{corpus}-repro" / "screen.json" if args.workspace else None
        if repro and repro.is_file():
            summary = load(repro)
            repeat[corpus] = {"computed": summary["computed"], "reused": summary["reused"]}
        else:
            repeat[corpus] = {"computed": None, "reused": None}
    (HERE / "stage-a-cache-keys.json").write_text(
        json.dumps({"schema_version": 1, "objective": "reproducible Stage A cache keys",
                    "keys": keys, "repeat": repeat}, indent=2) + "\n",
        encoding="utf-8",
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
