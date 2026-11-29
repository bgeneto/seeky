"""Dump the WP-2.6 Stage A reference vectors for the WP-2.9 vector bake-off.

The vector bake-off compares *indexes*, not models, so it needs the same
document and query vectors the model bake-off scored: this script runs each
WP-2.6 finalist exactly as Stage A ran it (same PyTorch/Transformers bundle,
same pooling, same prompts, same 512-token truncation, same normalisation) and
writes the matrices the Rust driver loads.

Nothing here computes a metric, and nothing here is committed: the matrices are
large, live outside every Git worktree, and are pinned by SHA-256 in the report
directory's `vectors.json` (written by this script).

    python dump_vectors.py --models-root <stage-a root> --out <work dir> \
        --slice mldr-pt --slice beir-scifact --model bekko-a8m ...

Offline by contract: `HF_HUB_OFFLINE=1` and `local_files_only=True`.
"""

from __future__ import annotations

import argparse
import hashlib
import importlib.util
import json
import os
import sys
import time
from pathlib import Path

import numpy as np

# The WP-2.6 report directory holds the reference bundle; import it by path so
# this script reuses the exact code the model bake-off ran (never a copy).
REFERENCE = (
    Path(__file__).resolve().parent.parent
    / "2026-11-28-embedding-bakeoff"
    / "reference_embedder.py"
)

SLICES = {
    "mldr-pt": ("mldr-pt", "pt"),
    "beir-scifact": ("beir-scifact", "en"),
}

# WP-2.6 Stage A finalists (report section 4).
FINALISTS = [
    "bekko-a8m",
    "bekko-a25m",
    "granite-97m-r2",
    "gte-multilingual-base",
    "arctic-m-v2",
    "granite-311m-r2",
]


def load_reference():
    spec = importlib.util.spec_from_file_location("reference_embedder", REFERENCE)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


def read_jsonl(path: Path) -> list[dict]:
    rows = []
    with path.open("r", encoding="utf-8") as handle:
        for line in handle:
            line = line.strip()
            if line:
                rows.append(json.loads(line))
    return rows


def sha256_of(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def dump_matrix(directory: Path, name: str, matrix: np.ndarray, ids: list[str]) -> dict:
    directory.mkdir(parents=True, exist_ok=True)
    raw = directory / f"{name}.f32"
    matrix.astype(np.float32, copy=False).tofile(raw)
    (directory / f"{name}.ids.json").write_text(
        json.dumps(ids, ensure_ascii=False), encoding="utf-8"
    )
    return {
        "file": str(raw.name),
        "ids": str(f"{name}.ids.json"),
        "rows": int(matrix.shape[0]),
        "dimension": int(matrix.shape[1]),
        "sha256": sha256_of(raw),
        "ids_sha256": sha256_of(directory / f"{name}.ids.json"),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--models-root", required=True, help="WP-2.6 stage-a root")
    parser.add_argument("--out", required=True, help="vector workspace (not the repo)")
    parser.add_argument("--datasets", default="bench/datasets")
    parser.add_argument("--slice", action="append", choices=sorted(SLICES))
    parser.add_argument("--model", action="append", choices=FINALISTS)
    parser.add_argument("--manifest", default=None, help="manifest to merge into")
    args = parser.parse_args()

    os.environ.setdefault("HF_HUB_OFFLINE", "1")
    os.environ["SEEKY_STAGE_A_MODELS"] = args.models_root
    reference = load_reference()
    out = Path(args.out).resolve()
    if (out / ".git").exists():
        raise SystemExit("the vector workspace must be outside every Git worktree")
    slices = args.slice or list(SLICES)
    models = args.model or FINALISTS

    builders = {
        "bekko-a8m": reference.build_bekko_a8m,
        "bekko-a25m": reference.build_bekko_a25m,
        "granite-97m-r2": reference.build_granite_97m_r2,
        "gte-multilingual-base": reference.build_gte_multilingual_base,
        "arctic-m-v2": reference.build_arctic_m_v2,
        "granite-311m-r2": reference.build_granite_311m_r2,
    }

    manifest_path = Path(args.manifest) if args.manifest else out / "vectors.json"
    manifest = json.loads(manifest_path.read_text()) if manifest_path.exists() else {
        "format": 1,
        "reference": "docs/benchmarks/results/2026-11-28-embedding-bakeoff/reference_embedder.py",
        "max_tokens": reference.MAX_TOKENS,
        "vectors": {},
    }

    for model in models:
        for slice_name in slices:
            dataset, language = SLICES[slice_name]
            data = Path(args.datasets) / dataset / "data"
            started = time.time()
            documents = read_jsonl(data / "corpus.jsonl")
            queries = [
                row
                for row in read_jsonl(data / "queries.dev.jsonl")
                if row["metadata"].get("configuration") == "default"
            ]
            bundle = builders[model]()
            print(
                f"{model}/{slice_name}: {len(documents)} documents, "
                f"{len(queries)} queries (dev)",
                flush=True,
            )
            document_matrix = bundle._encode(
                [row["text"] for row in documents], bundle.passage_prefix
            )
            query_matrix = bundle._encode(
                [row["text"] for row in queries], bundle.query_prefix
            )
            if int(document_matrix.shape[1]) != bundle.dimension:
                raise SystemExit(f"{model}: dimension {document_matrix.shape[1]} unexpected")
            directory = out / "vectors" / model / slice_name
            record = {
                "model": model,
                "slice": slice_name,
                "dataset": dataset,
                "language": language,
                "split": "dev",
                "pooling": bundle.pooling,
                "query_prefix": bundle.query_prefix,
                "passage_prefix": bundle.passage_prefix,
                "dimension": int(bundle.dimension),
                "documents": dump_matrix(
                    directory, "docs", document_matrix, [row["_id"] for row in documents]
                ),
                "queries": dump_matrix(
                    directory, "queries", query_matrix, [row["_id"] for row in queries]
                ),
                "seconds": round(time.time() - started, 1),
            }
            manifest["vectors"][f"{model}/{slice_name}"] = record
            manifest_path.write_text(
                json.dumps(manifest, indent=2, sort_keys=True), encoding="utf-8"
            )
            print(
                f"{model}/{slice_name}: done in {record['seconds']} s, "
                f"docs {document_matrix.shape}, queries {query_matrix.shape}",
                flush=True,
            )
    return 0


if __name__ == "__main__":
    sys.exit(main())
