"""Assemble the WP-2.9 report tables from the machine output.

Every number comes from a file another program wrote — `seeky-bench bakeoff`'s
`results.json` (quality, from `seeky-eval`), the driver's per-run statistics
(bytes, latency, build, update cost), or `compare-runs.py`'s set overlaps (the
Q5 diagnostic). This script computes no metric and edits no value: it joins and
formats.

    python assemble-tables.py --root docs/benchmarks/results/2026-11-29-vector-bakeoff \
        > docs/benchmarks/results/2026-11-29-vector-bakeoff/matrix.md
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path

MODELS = [
    "bekko-a8m",
    "bekko-a25m",
    "granite-97m-r2",
    "gte-multilingual-base",
    "arctic-m-v2",
    "granite-311m-r2",
]
SHORT = {
    "bekko-a8m": "bekko-a8m",
    "bekko-a25m": "bekko-a25m",
    "granite-97m-r2": "granite-97m",
    "gte-multilingual-base": "gte-base",
    "arctic-m-v2": "arctic-v2",
    "granite-311m-r2": "granite-311m",
}
VARIANTS = [
    "exact-f32",
    "flat-f32",
    "int8",
    "int8-rescore",
    "binary",
    "binary-rescore",
    "usearch-f32",
    "usearch-i8",
]
SLICES = [("mldr-pt", "pt"), ("beir-scifact", "en")]
REPRESENTATIVE = [("bekko-a25m", "384 dims"), ("granite-311m-r2", "768 dims")]


def load(path: Path) -> dict:
    return json.loads(path.read_text(encoding="utf-8"))


def quality(root: Path, slice_name: str) -> dict[tuple[str, str], dict]:
    data = load(root / f"stage-a-{slice_name}" / "results.json")
    out = {}
    for candidate in data["candidates"]:
        name = candidate["id"]
        if "-mrl" in name:
            continue
        model, _, variant = name.partition(f"-{slice_name}-")
        out[(model, variant)] = candidate["quality"]
    return out


def stats(root: Path, model: str, slice_name: str, variant: str) -> dict | None:
    path = root / "raw" / f"{model}-{slice_name}-{variant}.json"
    return load(path) if path.exists() else None


def q5(root: Path, slice_name: str) -> dict[tuple[str, str], dict]:
    data = load(root / "raw" / f"diagnostics-{slice_name}.json")
    out = {}
    for model, block in data["models"].items():
        for name, row in block["variants"].items():
            if "-mrl" in name:
                continue
            out[(model, name)] = row
    return out


def table_quality(root: Path) -> list[str]:
    lines = []
    for slice_name, label in SLICES:
        block = quality(root, slice_name)
        lines.append(f"#### nDCG@10, `{slice_name}` ({label})\n")
        lines.append("| Variant | " + " | ".join(SHORT[model] for model in MODELS) + " | Macro |")
        lines.append("|---|" + "---:|" * (len(MODELS) + 1))
        for variant in VARIANTS:
            cells = []
            values = []
            for model in MODELS:
                value = block.get((model, variant), {}).get("ndcg_10")
                if value is None:
                    cells.append("-")
                else:
                    values.append(value)
                    cells.append(f"{value * 100:.2f}")
            macro = sum(values) / len(values) * 100 if values else 0.0
            lines.append(f"| `{variant}` | " + " | ".join(cells) + f" | {macro:.2f} |")
        lines.append("")
    return lines


def table_q5(root: Path) -> list[str]:
    lines = []
    for slice_name, label in SLICES:
        block = q5(root, slice_name)
        lines.append(f"#### Recall@100 versus the exact f32 run, `{slice_name}` ({label})\n")
        lines.append("| Variant | " + " | ".join(SHORT[model] for model in MODELS) + " | Worst |")
        lines.append("|---|" + "---:|" * (len(MODELS) + 1))
        for variant in VARIANTS[1:]:
            cells = []
            values = []
            for model in MODELS:
                value = block.get((model, variant), {}).get("recall_at_k")
                if value is None:
                    cells.append("-")
                else:
                    values.append(value)
                    cells.append(f"{value:.4f}")
            worst = min(values) if values else 0.0
            lines.append(f"| `{variant}` | " + " | ".join(cells) + f" | {worst:.4f} |")
        lines.append("")
    return lines


def table_bytes(root: Path) -> list[str]:
    """Measured component bytes projected to 1M passages, in GB."""
    lines = []
    for slice_name, label in SLICES:
        lines.append(f"#### Measured index bytes per 1M passages (GB), `{slice_name}` ({label})\n")
        lines.append("| Variant | " + " | ".join(SHORT[model] for model in MODELS) + " |")
        lines.append("|---|" + "---:|" * len(MODELS))
        for variant in VARIANTS:
            cells = []
            for model in MODELS:
                row = stats(root, model, slice_name, variant)
                if row is None:
                    cells.append("-")
                    continue
                per_million = (row.get("measured_bytes_per_million_passages") or 0) / 1e9
                cells.append(f"{per_million:.2f}")
            lines.append(f"| `{variant}` | " + " | ".join(cells) + " |")
        lines.append("")
    return lines


def table_latency(root: Path) -> list[str]:
    lines = []
    for slice_name, _ in SLICES:
        for model, label in REPRESENTATIVE:
            lines.append(f"#### Query p95, build, and update cost, `{model}` ({label}), `{slice_name}`\n")
            lines.append("| Variant | p95 ms | Build ms | Update µs/change | Samples |")
            lines.append("|---|---:|---:|---:|---:|")
            for variant in VARIANTS:
                row = stats(root, model, slice_name, variant)
                if row is None:
                    continue
                update = row.get("updates") or {}
                per_change = update.get("per_change_us")
                lines.append(
                    f"| `{variant}` | {row['query_p95_ms']:.3f} | {row['component_ms']:.1f} "
                    f"| {'-' if per_change is None else f'{per_change:.1f}'} | {row['samples']} |"
                )
            lines.append("")
    return lines


def table_mrl(root: Path) -> list[str]:
    lines = ["| Variant | Model/slice | nDCG@10 | vs full-dim | Recall@100 vs own space |",
             "|---|---|---:|---:|---:|"]
    for slice_name, _ in SLICES:
        data = load(root / f"stage-a-{slice_name}" / "results.json")
        block = quality(root, slice_name)
        overlaps = load(root / "raw" / f"diagnostics-{slice_name}.json")["models"]
        for model in ("bekko-a8m", "bekko-a25m"):
            exact = block.get((model, "flat-f32"), {}).get("ndcg_10")
            for name in (
                "int8-mrl256",
                "int8-mrl128",
                "binary-mrl256",
                "binary-mrl128",
                "usearch-i8-mrl256",
                "usearch-i8-mrl128",
            ):
                candidate = next(
                    (row for row in data["candidates"] if row["id"] == f"{model}-{slice_name}-{name}"),
                    None,
                )
                if candidate is None:
                    continue
                value = candidate["quality"]["ndcg_10"]
                delta = (value - exact) * 100 if exact is not None else 0.0
                overlap = overlaps.get(model, {}).get("variants", {}).get(name, {})
                lines.append(
                    f"| `{name}` | {model}/{slice_name} | {value * 100:.2f} | {delta:+.2f} "
                    f"| {overlap.get('recall_at_k', 0):.4f} |"
                )
    lines.append("")
    return lines


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", default=str(Path(__file__).resolve().parent))
    args = parser.parse_args()
    root = Path(args.root)
    print("<!-- generated by assemble-tables.py from the committed machine output; do not edit by hand -->\n")
    print("### A.1 Quality (Stage A, full dev set, depth 100)\n")
    print("nDCG@10 in percent, `seeky-eval` macro over each slice's queries.\n")
    print("\n".join(table_quality(root)))
    print("### A.2 Q5 diagnostic: Recall@100 versus the exact f32 run\n")
    print(
        "Set overlap of the top 100 ids with the exact f32 scan's top 100, macro-averaged per query. "
        "Gate Q5 wants \u2265 0.99.\n"
    )
    print("\n".join(table_q5(root)))
    print("### A.3 Bytes\n")
    print(
        "Measured component bytes (the driver's `derived_index_bytes`) projected to one million "
        "passages. For `exact-f32` the measured figure is the whole store directory — vectors plus "
        "the lexical companion and SQLite page overhead — not the vector component alone.\n"
    )
    print("\n".join(table_bytes(root)))
    print("### A.4 Latency, build, and update cost\n")
    print("\n".join(table_latency(root)))
    print("### A.5 Matryoshka rows\n")
    print(
        "nDCG@10 of a truncated variant against the full-dimension exact scan, and its Recall@100 "
        "against the exact scan *of its own truncated space*.\n"
    )
    print("\n".join(table_mrl(root)))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
