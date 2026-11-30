"""Render the B1 report tables from the committed harness artifacts.

No number in ``report.md`` is typed by hand: every table is this script's output
over ``results.json`` files that ``seeky-bench`` wrote. The retrieval metrics
come from ``seeky-eval`` through the harness, never from a second implementation.

    python docs/benchmarks/results/2026-11-30-b1/summarize.py
"""

from __future__ import annotations

import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
B0 = HERE.parent / "2026-11-30-baseline-b0"

LANGUAGES = (
    ("weighted nDCG@10", None),
    ("pt", "pt"),
    ("en", "en"),
    ("cross_lingual", "cross_lingual"),
    ("other", "other"),
)


def load(path: Path) -> dict:
    return json.loads(path.read_text(encoding="utf-8"))


def pct(value: float | None) -> str:
    return "n/a" if value is None else f"{value * 100:.2f}"


def overall(b0: dict, b1: dict) -> None:
    print("| System | Weighted nDCG@10 | pt | en | cross-lingual | other | Recall@100 | MRR@10 | Success@1 |")
    print("|---|---:|---:|---:|---:|---:|---:|---:|---:|")
    for name, run in (("B0 (PoC hybrid)", b0), ("B1-HEAD (this run)", b1)):
        groups = run["quality"]["slices"]["language"]["groups"]
        cells = [pct(run["quality"]["weighted_primary"])]
        for _, key in LANGUAGES[1:]:
            metric = groups.get(key, {}).get("metrics", {}).get("ndcg_10")
            cells.append(pct(metric))
        macro = run["quality"]["macro"]
        cells.append(pct(macro["recall_100"]))
        cells.append(pct(macro["mrr_10"]))
        cells.append(pct(macro["success_1"]))
        print(f"| {name} | " + " | ".join(cells) + " |")


def categories(b0: dict, b1: dict) -> None:
    print("| Category | n | B0 nDCG@10 | B1 nDCG@10 | Δ (points) | B0 R@100 | B1 R@100 |")
    print("|---|---:|---:|---:|---:|---:|---:|")
    for name, candidate in b1["quality"]["categories"].items():
        base = b0["quality"]["categories"].get(name)
        left = base["metrics"] if base else {"ndcg_10": 0.0, "recall_100": 0.0}
        delta = (candidate["metrics"]["ndcg_10"] - left["ndcg_10"]) * 100
        print(
            f"| {name} | {candidate['query_count']} | {pct(left['ndcg_10'])} | "
            f"{pct(candidate['metrics']['ndcg_10'])} | {delta:+.2f} | "
            f"{pct(left['recall_100'])} | {pct(candidate['metrics']['recall_100'])} |"
        )


def paired(compare: dict) -> None:
    comparison = compare["comparisons"][0]
    print(f"Paired queries: {comparison['paired_queries']}; seed `{comparison['seed']}`.")
    print()
    print("| Metric | Δ (points) | 95 % CI (points) | p | Holm p | Verdict |")
    print("|---|---:|---|---:|---:|---|")
    for metric, value in comparison["metrics"].items():
        print(
            f"| {metric} | {value['delta_points']:+.3f} | "
            f"[{value['ci95_low'] * 100:+.2f}, {value['ci95_high'] * 100:+.2f}] | "
            f"{value['p_value']:.4g} | {value['holm_p']:.4g} | {value['significance']} |"
        )


def performance(perf: dict) -> None:
    measured = perf["performance"]
    print(
        f"Tier `{measured['tier']}`; `qualifies_for_budget` = "
        f"`{str(measured['qualifies_for_budget']).lower()}`."
    )
    print()
    print("| Search (single stage) | p50 | p95 | p95 95 % CI | p99 |")
    print("|---|---:|---:|---|---:|")
    for search in measured["search"]:
        latency = search["latency_ms"]
        low, high = latency["ci95"]["p95"]
        print(
            f"| {search['condition']} ({search['queries']} samples) | "
            f"{latency['p50']:.2f} | {latency['p95']:.2f} | [{low:.2f}, {high:.2f}] | "
            f"{latency['p99']:.2f} |"
        )
    embedding = measured["query_embedding"]["latency_ms"]
    print(
        f"\nQuery embedding (batch 1): p50 {embedding['p50']:.2f} ms, "
        f"p95 {embedding['p95']:.2f} ms, p99 {embedding['p99']:.2f} ms."
    )
    indexing = measured["indexing"]
    print(
        f"\nIndexing: {indexing['files_per_s']:.1f} files/s, "
        f"{indexing['passages_per_s']:.1f} passages/s, "
        f"{indexing['extract_mb_per_s']:.2f} MB/s extracted text."
    )
    interference = measured["interference_ratio"]
    print(
        f"\nInterference ratio (S5): {interference['value']:.3f}, 95 % CI "
        f"[{interference['ci95'][0]:.3f}, {interference['ci95'][1]:.3f}] "
        f"(idle p95 {interference['idle_p95_ms']:.2f} ms, "
        f"under indexing {interference['indexing_p95_ms']:.2f} ms)."
    )
    resources = measured["resources"]
    print(
        f"\nRSS: idle {resources['idle_rss_bytes'] / 1e6:.1f} MB, peak "
        f"{resources['peak_rss_bytes'] / 1e6:.1f} MB. Index bytes as walked: "
        f"{resources['index_bytes'] / 1e6:.1f} MB "
        f"({resources['disk_bytes_per_1k_passages'] * 1000 / 1e9:.2f} GB/1M)."
    )


def quality_row(run: dict, key: str | None) -> float | None:
    if key is None:
        return run["quality"]["weighted_primary"]
    groups = run["quality"]["slices"]["language"]["groups"]
    return groups.get(key, {}).get("metrics", {}).get("ndcg_10")


def post_r58(previous: dict, current: dict) -> None:
    """B1-HEAD vs the post-R58 run on the same index and configuration."""
    print("| Metric | B1-HEAD | post-R58 | \u0394 (points) |")
    print("|---|---:|---:|---:|")
    for label, key in (
        ("Weighted nDCG@10", None),
        ("pt", "pt"),
        ("en", "en"),
        ("cross-lingual", "cross_lingual"),
        ("other", "other"),
    ):
        before = quality_row(previous, key)
        after = quality_row(current, key)
        delta = (after - before) * 100
        print(f"| {label} | {pct(before)} | {pct(after)} | {delta:+.2f} |")
    for label, key in (
        ("Recall@100", "recall_100"),
        ("MRR@10", "mrr_10"),
        ("Success@1", "success_1"),
        ("duplicate_rate_10", "duplicate_rate_10"),
        ("family_recall_10", "family_recall_10"),
    ):
        before = previous["quality"]["macro"][key]
        after = current["quality"]["macro"][key]
        delta = (after - before) * 100
        print(f"| {label} | {pct(before)} | {pct(after)} | {delta:+.2f} |")
    print()
    print("| Category | n | B1-HEAD nDCG@10 | post-R58 nDCG@10 | \u0394 (points) |")
    print("|---|---:|---:|---:|---:|")
    for name, candidate in current["quality"]["categories"].items():
        base = previous["quality"]["categories"].get(name)
        before = base["metrics"]["ndcg_10"] if base else 0.0
        after = candidate["metrics"]["ndcg_10"]
        print(
            f"| {name} | {candidate['query_count']} | {pct(before)} | "
            f"{pct(after)} | {(after - before) * 100:+.2f} |"
        )


def main() -> None:
    b0 = load(B0 / "quality-cpu-dev" / "results.json")
    b1 = load(HERE / "quality-dev" / "results.json")
    compare = load(HERE / "compare-b0-vs-b1" / "results.json")
    perf = load(HERE / "perf" / "results.json")
    overall(b0, b1)
    print()
    categories(b0, b1)
    print()
    paired(compare)
    print()
    performance(perf)
    post_path = HERE / "post-r58" / "results.json"
    if post_path.is_file():
        print()
        print("## post-R58")
        print()
        post_r58(b1, load(post_path))
        compare_path = HERE / "post-r58-compare" / "results.json"
        if compare_path.is_file():
            print()
            print("Paired post-R58 vs B1-HEAD, same corpus and configuration:")
            print()
            paired(load(compare_path))


if __name__ == "__main__":
    main()
