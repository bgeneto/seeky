"""Assemble the Stage B ``bakeoff deploy`` candidate document for one dev slice.

Each entry carries the deployed variant the manifest actually selects (the
smallest parity-passing variant), its bytes, the measured R3/I3 values from the
H3 ``perf`` run, and the index directory ``run-index.ps1`` built. Paths point at
the external workspace and never enter the repository.

    python stage-b/make_deploy_candidates.py --workspace <ws> --repo <repo> \
        --slice mldr-pt --out <ws>/deploy/mldr-pt.json
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path

RUNTIME_FILES = ("onnxruntime.dll", "onnxruntime_providers_shared.dll")


def deployed_variant(manifest: dict) -> dict | None:
    passing = [
        variant
        for component in manifest["components"]
        for variant in component["variants"]
        if variant.get("parity_group")
    ]
    if not passing:
        return None
    passing.sort(key=lambda variant: sum(item["bytes"] for item in variant["files"]))
    return passing[0]


def tokenizer_bytes(manifest: dict) -> int:
    total = 0
    for component in manifest["components"]:
        tokenizer = component.get("tokenizer") or {}
        total += sum(item["bytes"] for item in tokenizer.get("files", []))
    return total


def perf_metrics(workspace: Path, candidate: str, slice_id: str) -> dict:
    path = workspace / "perf" / candidate / slice_id / "results.json"
    if not path.is_file():
        return {}
    report = json.loads(path.read_text(encoding="utf-8"))
    performance = report.get("performance") or {}
    resources = performance.get("resources") or {}
    indexing = performance.get("indexing") or {}
    return {
        "peak_rss_bytes": resources.get("peak_rss_bytes"),
        "passages_per_second": indexing.get("passages_per_s"),
        "qualifies": performance.get("qualifies_for_budget"),
    }


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--workspace", required=True)
    parser.add_argument("--repo", required=True)
    parser.add_argument("--slice", required=True, dest="slice_id")
    parser.add_argument("--out", required=True)
    parser.add_argument("--ort-dir", required=True, help="directory with the ONNX Runtime DLLs")
    parser.add_argument("--config", default="tools/seeky-bench/configs/b0-poc-cpu.json")
    args = parser.parse_args()

    workspace = Path(args.workspace)
    repo = Path(args.repo)
    runtime_bytes = sum(
        (Path(args.ort_dir) / name).stat().st_size
        for name in RUNTIME_FILES
        if (Path(args.ort_dir) / name).is_file()
    )

    candidates = []
    for manifest_dir in sorted((workspace / "manifests").iterdir()):
        candidate = manifest_dir.name
        model_json = manifest_dir / "model.json"
        if not model_json.is_file():
            continue
        manifest = json.loads(model_json.read_text(encoding="utf-8"))
        variant = deployed_variant(manifest)
        data_dir = workspace / "index" / candidate / args.slice_id
        if variant is None or not (data_dir / "index.metadata.json").is_file():
            print(f"skip {candidate}: no deployed variant or no index")
            continue
        metrics = perf_metrics(workspace, candidate, args.slice_id)
        graph_bytes = sum(item["bytes"] for item in variant["files"])
        candidates.append(
            {
                "id": candidate,
                "revision": manifest["revision"],
                "variant": variant["variant_id"],
                "engine": "seeky-ort-cpu",
                "new_engine": False,
                "integration_cost": "none: ONNX Runtime CPU via seeky-infer",
                "coverage": "Windows x64, Linux x64, macOS ARM64 (CPU); NPU unmeasured",
                "model_bytes": graph_bytes + tokenizer_bytes(manifest),
                "runtime_bytes": runtime_bytes,
                "config": str((repo / args.config).resolve()),
                "data_dir": str(data_dir.resolve()),
                "peak_rss_bytes": metrics.get("peak_rss_bytes"),
                "passages_per_second": metrics.get("passages_per_second"),
            }
        )

    document = {
        "schema_version": 1,
        "area": "embedder",
        "corpus": args.slice_id,
        "split": "dev",
        "limit": 100,
        "candidates": candidates,
    }
    target = Path(args.out)
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(json.dumps(document, indent=2) + "\n", encoding="utf-8")
    print(f"wrote {len(candidates)} candidates to {target.name}")


if __name__ == "__main__":
    main()
