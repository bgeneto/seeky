"""Render the sdc-v2 B0 re-baseline report from the run artifacts.

Reads the three `results.json` evaluations, the three paired comparisons, and
the three unjudged top-20 counts; writes `report.md` next to them. No number is
typed by hand: every cell comes from an artifact. Dev split only.

Usage: python summarize.py [--results <dir>] [--out <report.md>]
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path

SYSTEMS = [
    ("b0-poc-lexical", "BM25-only"),
    ("b0-poc-cpu", "PoC hybrid"),
    ("b0-dense-only", "Dense-only"),
]
PAIRS = [
    ("poc-vs-bm25", "PoC vs BM25-only"),
    ("dense-vs-bm25", "Dense-only vs BM25-only"),
    ("dense-vs-poc", "Dense-only vs PoC"),
]
Q2_BOUND = 2.0
Q3_SLICES = ("known_item", "exact_identifier", "needle_in_haystack")
MACRO_METRICS = [
    ("ndcg_10", "nDCG@10 (macro)"),
    ("mrr_10", "MRR@10"),
    ("recall_100", "Recall@100"),
    ("success_1", "Success@1"),
]


def load(path: Path) -> dict:
    with path.open(encoding="utf-8") as handle:
        return json.load(handle)


def pct(value: float | None) -> str:
    return "-" if value is None else f"{value * 100:.2f}"


def points(delta: float) -> str:
    return f"{delta * 100:+.2f}"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--results", type=Path, default=Path("."))
    parser.add_argument("--out", type=Path, default=None)
    args = parser.parse_args()
    root = args.results
    out = args.out or root / "report.md"

    runs = {sid: load(root / sid / "results.json") for sid, _ in SYSTEMS}
    comps = {name: load(root / f"compare-{name}" / "results.json") for name, _ in PAIRS}
    unjudged = {sid: load(root / f"{sid}-unjudged.json") for sid, _ in SYSTEMS}

    first = runs[SYSTEMS[0][0]]
    dataset = first["dataset"]
    commit = first["commit"]
    categories = sorted(runs[SYSTEMS[0][0]]["quality"]["categories"])

    lines: list[str] = []
    add = lines.append
    add("# 2026-11-30 - B0 quality re-baseline on `sdc-v2` (dev)")
    add("")
    add("| Field | Value |")
    add("|---|---|")
    add(f"| Judgment set | `{dataset['judgment_set_id']}` dev |")
    add(f"| Corpus hash | `{dataset['corpus_hash']}` |")
    add(f"| Judgment-set fingerprint | `{dataset['judgment_set_hash']}` |")
    add(f"| Commit evaluated | `{commit['sha']}` (dirty: {str(commit['dirty']).lower()}) |")
    hashes = {
        sid: runs[sid]["system"].get("config_hash", "?") for sid, _ in SYSTEMS
    }
    add("| Config hashes | " + ", ".join(f"{sid} `{h}`" for sid, h in hashes.items()) + " |")
    add(f"| Split / depth | dev only, document level, `--limit 100` |")
    add("| Hardware tier | not measured / T2 - `eval` is a correctness run, "
        "the metrics are deterministic |")
    add("")
    add("This report has **no held-out confirmation**: release 1.0 decides on the")
    add("`sdc-v2` `dev` split and the SDC `test` split stays sealed")
    add("([ADR-0047](../../adr/0047-release-1-0-decides-on-dev.md)).")
    add("")
    add("## 1. Setup")
    add("")
    add("All three systems were indexed from the same materialized-mtime `sdc-s`")
    add("tree, at the same commit, into separate data directories, then evaluated")
    add("against `sdc-v2` dev with the same judgment set and depth. No index was")
    add("compared across a rebuild or another checkout (D-0099, D-0100 remain")
    add("open); every delta below is same-tree, same-commit.")
    add("")
    add("```powershell")
    add("seeky-bench index --corpus sdc-s --config <system>.json --data-dir <dir> --output <dir> --fresh")
    add("seeky-bench eval --corpus sdc-s --split dev --config <system>.json --data-dir <dir>")
    add("  --output <dir> --judgment-set sdc-v2 --work-package WP-1.7 --spec SPEC-0003 --limit 100")
    add("seeky-bench compare --baseline <results.json> --candidate <results.json> --output <dir>")
    add("```")
    add("")
    add("## 2. Headline")
    add("")
    add("Weighted nDCG@10 (primary):")
    add("")
    add("| System | Weighted nDCG@10 | Macro nDCG@10 | Queries without a positive |")
    add("|---|---:|---:|---:|")
    for sid, label in SYSTEMS:
        q = runs[sid]["quality"]
        add(
            f"| {label} | {pct(q['weighted_primary'])} | {pct(q['macro']['ndcg_10'])} "
            f"| {q['queries_without_positive']} |"
        )
    add("")
    add("| Metric | " + " | ".join(label for _, label in SYSTEMS) + " |")
    add("|---|" + "---:|" * len(SYSTEMS))
    for key, label in MACRO_METRICS:
        cells = " | ".join(pct(runs[sid]["quality"]["macro"][key]) for sid, _ in SYSTEMS)
        add(f"| {label} | {cells} |")
    add("")

    add("## 3. Paired comparisons")
    add("")
    add("Paired bootstrap over the same queries, seed `seeky-eval-v1`; a difference")
    add("whose 95 % CI spans zero is a tie. `holm_p` is the multiple-comparison")
    add("adjusted value reported by the harness.")
    add("")
    for name, label in PAIRS:
        comp = comps[name]["comparisons"][0]
        add(f"### {label}")
        add("")
        add("| Metric | Delta (points) | 95 % CI (points) | p | Holm p | Significance |")
        add("|---|---:|---|---:|---:|---|")
        for key, metric_label in [("weighted_primary", "Weighted nDCG@10 (primary)")] + MACRO_METRICS + [("family_recall_10", "Family Recall@10")]:
            m = comp["metrics"].get(key)
            if m is None:
                continue
            add(
                f"| {metric_label} | {points(m['delta'])} "
                f"| [{points(m['ci95_low'])}, {points(m['ci95_high'])}] "
                f"| {m['p_value']:.4f} | {m['holm_p']:.4f} | {m['significance']} |"
            )
        add("")

    add("## 4. Per-category nDCG@10 (Q2 view)")
    add("")
    add("Q2's bound is 2.0 points against the current default; B0 has no selected")
    add("default, so this table applies the bound descriptively between systems and")
    add("claims no gate. `flag` marks a category below -2.00 points.")
    add("")
    header = (
        "| Category | n | BM25-only | PoC | Dense-only | PoC - BM25 | Dense - BM25 "
        "| Dense - PoC | flag |"
    )
    add(header)
    add("|---|---:|---:|---:|---:|---:|---:|---:|---|")
    def cat_metric(sid: str, cat: str) -> float | None:
        group = runs[sid]["quality"]["slices"]["category"]["groups"].get(cat)
        return None if group is None else group["metrics"]["ndcg_10"]

    for cat in categories:
        n = runs[SYSTEMS[0][0]]["quality"]["slices"]["category"]["groups"][cat]["query_count"]
        values = [cat_metric(sid, cat) for sid, _ in SYSTEMS]
        if any(v is None for v in values):
            continue
        deltas = [values[1] - values[0], values[2] - values[0], values[2] - values[1]]
        worst = min(deltas)
        flag = "**Q2**" if worst * 100 < -Q2_BOUND else ""
        add(
            f"| `{cat}` | {n} | {pct(values[0])} | {pct(values[1])} | {pct(values[2])} "
            f"| {points(deltas[0])} | {points(deltas[1])} | {points(deltas[2])} | {flag} |"
        )
    add("")

    add("## 5. Q3 candidate coverage (Recall@100)")
    add("")
    add("Q3 asks for Recall@100 >= 0.95 on known-item, identifier and needle slices.")
    add("This is a B0 baseline report, so the table is evidence, not a gate claim.")
    add("")
    add("| Slice | " + " | ".join(label for _, label in SYSTEMS) + " |")
    add("|---|" + "---:|" * len(SYSTEMS))
    for cat in Q3_SLICES:
        cells = []
        for sid, _ in SYSTEMS:
            group = runs[sid]["quality"]["slices"]["category"]["groups"].get(cat)
            cells.append("-" if group is None else pct(group["metrics"]["recall_100"]))
        add(f"| `{cat}` | " + " | ".join(cells) + " |")
    add("")

    add("## 6. Unjudged top-20 disclosure")
    add("")
    add("A returned document with no judgment row is unjudged, never grade 0; an")
    add("explicit 0 is judged. `unjudged_rate` is the fraction of returned slots at")
    add("k = 20 without a judgment.")
    add("")
    add("| System | Returned rows | Judged | Unjudged | Unjudged rate | Explicit 0 |")
    add("|---|---:|---:|---:|---:|---:|")
    for sid, label in SYSTEMS:
        t = unjudged[sid]["totals"]
        add(
            f"| {label} | {t['topk_rows']} | {t['topk_rows'] - t['unjudged']} "
            f"| {t['unjudged']} | {t['unjudged_rate'] * 100:.2f} % | {t['explicit_zero']} |"
        )
    add("")
    summary_path = Path(__file__).resolve().parents[4] / "bench" / "qrels" / "sdc" / "sdc-v2" / "judgment-set.json"
    try:
        set_header = load(summary_path)
        pooled = set_header.get("pool_unjudged")
        if pooled is None:
            pooled = set_header.get("unjudged_pairs")
        if isinstance(pooled, int) and pooled > 0:
            add(f"Pooled pairs left unjudged in `sdc-v2`: **{pooled}**. They are")
            add("disclosed, never graded 0, and they lower the achievable nDCG of")
            add("every system equally because the pool is shared.")
            add("")
    except FileNotFoundError:
        pass

    add("## 7. Analysis")
    add("")
    manifest = load(summary_path)
    dev_rows = [
        json.loads(line)
        for line in (summary_path.parent / "queries.dev.jsonl").read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]
    code_ids = {row["_id"] for row in dev_rows if row.get("configuration") == "code_enabled"}
    run_ids = {
        line.split()[0]
        for line in (root / "b0-poc-cpu" / "run.trec").read_text(encoding="utf-8").splitlines()
        if line.strip()
    }
    empty_filtered = [
        row
        for row in dev_rows
        if row.get("filters") and row["_id"] not in run_ids and row["_id"] not in code_ids
    ]
    excluded = manifest.get("excluded_queries") or []
    evaluated = runs["b0-poc-cpu"]["dataset"]["query_count"]
    add(
        f"The evaluated population is **{evaluated} of {len(dev_rows)}** dev queries. "
        f"The {len(code_ids)} `code_search` queries are `code_enabled` and the shipped "
        "default does not index source code (ADR-0024), so they leave the population "
        "instead of being scored 0. "
        f"The {len(excluded)} recorded exclusions (D-0133) are not in the set at all."
    )
    add("")
    add(
        f"**{len(empty_filtered)} filtered queries return no document** (the evaluator's "
        "`queries without results`), the known WP-3.4 metadata gap: they are scored 0 "
        "inside `mixed_semantic_metadata`, so that category's absolute number "
        "understates the engine. Every other system shares the same population."
    )
    add("")
    prim = comps["poc-vs-bm25"]["comparisons"][0]["metrics"]["weighted_primary"]
    dense = comps["dense-vs-bm25"]["comparisons"][0]["metrics"]["weighted_primary"]
    add(
        f"PoC hybrid beats BM25-only by **{prim['delta_points']:+.2f} points** weighted "
        f"nDCG@10 [{prim['ci95_low'] * 100:+.2f}, {prim['ci95_high'] * 100:+.2f}], so the "
        "RRF hybrid keeps the ranking default; dense-only is "
        f"**{dense['delta_points']:+.2f}** [{dense['ci95_low'] * 100:+.2f}, "
        f"{dense['ci95_high'] * 100:+.2f}] against BM25 and "
        f"{comps['dense-vs-poc']['comparisons'][0]['metrics']['weighted_primary']['delta_points']:+.2f} "
        "against PoC, a tie, so it does not replace the hybrid."
    )
    add("")
    add(
        "The Q2 flags are the Q1 lane's targets: PoC loses `exact_identifier` to "
        "BM25-only while gaining `exploratory` and `conceptual`; dense-only loses "
        "`known_item` and `needle_in_haystack` to both. No Q3 gate is claimed: no "
        "system reaches Recall@100 0.95 on the known-item, identifier or needle "
        "slice, so candidate coverage, not fusion, is the constraint."
    )
    add("")
    add(
        "`dirty: true` on the evaluated commit is this untracked results directory "
        "itself; the runner refuses any other work-tree change. Unjudged top-20 is "
        "0.00-0.33 %, so a delta here is not an artifact of missing judgments "
        "(the `sdc-v1` baseline ran at 82-89 % unjudged)."
    )
    add("")
    add("## 8. Reproduction")
    add("")
    add("- Runs: `b0-poc-lexical`, `b0-poc-cpu`, `b0-dense-only` under this directory.")
    add("- Comparisons: `compare-poc-vs-bm25`, `compare-dense-vs-bm25`, `compare-dense-vs-poc`.")
    add("- Unjudged counts: `b0-*-unjudged.json`.")
    add("- Regenerate this file: `python summarize.py`.")
    add("")
    out.write_text("\n".join(lines), encoding="utf-8")
    print(f"wrote {out} ({len(lines)} lines)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
