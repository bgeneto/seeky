"""Record the Stage B artifact lock and checksums (committed, sanitised).

Every deployed graph, tokenizer, parity vector file, and emitted manifest is
hashed here so the report can be audited without the external workspace. Paths
never appear: only candidate IDs, variant IDs, byte counts, and SHA-256 digests.

    python stage-b/make_artifact_lock.py --workspace <ws> --out stage-b/artifact-lock.json
"""

from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path

PRECISION_ORDER = (
    "fp32",
    "fp16",
    "int8_dynamic",
    "int8_static_qdq",
    "int8_weight_only",
    "int4_matmul_nbits",
    "published_mixed",
)


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def recorded(path: Path) -> dict[str, object]:
    return {"bytes": path.stat().st_size, "sha256": sha256_file(path)}


def variant_files(model_dir: Path, precision: str) -> list[Path]:
    stem = "text" if precision == "fp32" else f"text.{precision}"
    files = []
    graph = model_dir / f"{stem}.onnx"
    if graph.is_file():
        files.append(graph)
        data = model_dir / f"{stem}.onnx.data"
        if data.is_file():
            files.append(data)
    return files


def parity_by_variant(parity: dict) -> dict[str, dict]:
    rows: dict[str, dict] = {}
    for component in parity.get("components", []):
        for variant in component.get("variants", []):
            rows[variant["variant_id"]] = variant
    return rows


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--workspace", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--specs", required=True, help="committed spec directory")
    args = parser.parse_args()

    workspace = Path(args.workspace)
    specs = Path(args.specs)
    lock: dict[str, object] = {
        "schema_version": 1,
        "work_package": "WP-2.6",
        "spec": "SPEC-0005",
        "stage": "B",
        "methodology": "8.3-8.5",
        "candidates": {},
    }

    for candidate_dir in sorted((workspace / "models").iterdir()):
        if not candidate_dir.is_dir():
            continue
        key = candidate_dir.name
        parity_path = candidate_dir / "parity.json"
        parity = json.loads(parity_path.read_text(encoding="utf-8")) if parity_path.is_file() else {}
        by_variant = parity_by_variant(parity)
        spec_path = specs / f"{key}.json"
        manifest_dir = workspace / "manifests" / key
        manifest_path = manifest_dir / "model.json"
        manifest = json.loads(manifest_path.read_text(encoding="utf-8")) if manifest_path.is_file() else None

        variants = {}
        for precision in PRECISION_ORDER:
            files = variant_files(candidate_dir, precision)
            if not files:
                continue
            variant_id = f"text-{precision}"
            metrics = by_variant.get(variant_id, {})
            variants[variant_id] = {
                "precision": precision,
                "files": [
                    {"name": path.name, **recorded(path)} for path in files
                ],
                "bytes": sum(path.stat().st_size for path in files),
                "parity": {
                    "passed": metrics.get("passed", False),
                    "parity_group": metrics.get("parity_group"),
                    "mean_cosine": (metrics.get("metrics") or {}).get("mean_cosine"),
                    "neighbor_recall_at_100": (metrics.get("metrics") or {}).get(
                        "neighbor_recall_at_100"
                    ),
                    "nDCG@10_drop_points": (metrics.get("metrics") or {}).get(
                        "nDCG@10_drop_points"
                    ),
                    "reasons": metrics.get("reasons", []),
                },
            }

        entry: dict[str, object] = {
            "spec": spec_path.name,
            "spec_sha256": sha256_file(spec_path) if spec_path.is_file() else None,
            "variants": variants,
        }
        if manifest is not None:
            selected = None
            for component in manifest.get("components", []):
                passing = [v for v in component["variants"] if v.get("parity_group")]
                if passing:
                    passing.sort(key=lambda item: sum(f["bytes"] for f in item["files"]))
                    selected = passing[0]
            entry["manifest"] = {
                "id": manifest["id"],
                "revision": manifest["revision"],
                "model_json": recorded(manifest_path),
                "components": [
                    {
                        "name": component["name"],
                        "dimension": component["io"].get("dimension"),
                        "tokenizer_bytes": sum(f["bytes"] for f in (component.get("tokenizer") or {}).get("files", [])),
                        "parity_vectors": (component.get("parity") or {}).get("vectors_file"),
                        "variants": [
                            {
                                "variant_id": variant["variant_id"],
                                "bytes": sum(f["bytes"] for f in variant["files"]),
                                "parity_group": variant.get("parity_group"),
                            }
                            for variant in component["variants"]
                        ],
                    }
                    for component in manifest["components"]
                ],
            }
            entry["deployed"] = {
                "variant_id": selected["variant_id"] if selected else None,
                "graph_bytes": sum(f["bytes"] for f in selected["files"]) if selected else None,
            }
        lock["candidates"][key] = entry
        print(f"{key}: {len(variants)} variants")

    Path(args.out).write_text(json.dumps(lock, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print(f"wrote {args.out}")


if __name__ == "__main__":
    main()
