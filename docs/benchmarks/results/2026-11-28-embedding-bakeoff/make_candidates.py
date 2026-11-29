"""Emit the Stage A candidate documents for both dev screening corpora.

Single source of truth for the candidates that survived the Stage 0 paper
screen, their pinned revisions, pooling/prompt behaviour, and the deployment
size estimate used on the quality x bytes Pareto frontier. Byte counts are the
published ONNX variant sizes read from the Hugging Face API on 2026-11-28
(``stage0-hf-metadata.json``); a missing quantized variant falls back to fp32.

Usage: ``python make_candidates.py`` writes the three files beside this script.
"""

from __future__ import annotations

import csv
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
VARIANT = "fp32-reference"
MODULE = "reference_embedder.py"

# id, revision (8 hex), factory, tier, license, pooling, prefixes, dimension,
# deployed bytes (smallest published ONNX, else fp32), fp32 bytes, note
CANDIDATES = [
    ("e5-small", "614241f6", "build_e5_small", "T1", "MIT", "mean", "query: / passage:", 384,
     118346824, 470268510, "official ONNX int8/O4/fp32"),
    ("granite-97m-r2", "835ad140", "build_granite_97m_r2", "T1", "Apache-2.0", "cls", "none", 384,
     98247878, 390004608, "official ONNX fp32/quint8; 32k context"),
    ("bekko-a25m", "44f0b8af", "build_bekko_a25m", "T0/T1", "MIT", "mean", "none", 384,
     123979898, 493187635, "official ONNX int8/arm64/avx512; 8k context"),
    ("bekko-a8m", "c721113d", "build_bekko_a8m", "T0", "MIT", "mean", "none", 384,
     106218852, 423986463, "official ONNX int8/arm64/avx512; 8k context"),
    ("e5-base", "d1287505", "build_e5_base", "T1", "MIT", "mean", "query: / passage:", 768,
     278686411, 1110059084, "official ONNX int8/O4/fp32"),
    ("granite-278m", "a9cb5338", "build_granite_278m", "T1", "Apache-2.0", "cls", "none", 768,
     1112413925, 1112413925, "official ONNX fp32 only (no quantized variant)"),
    ("granite-311m-r2", "44399559", "build_granite_311m_r2", "T1", "Apache-2.0", "cls", "none", 768,
     313421909, 1247170481, "official ONNX fp32/quint8; 32k context"),
    ("arctic-m-v2", "95c27414", "build_arctic_m_v2", "T1", "Apache-2.0", "cls", "query: ", 768,
     310916060, 1226099913, "official ONNX int8/fp16/q4; 8k context"),
    ("gte-multilingual-base", "6dde5e2e", "build_gte_multilingual_base", "T1", "Apache-2.0", "cls", "none", 768,
     610753338, 610753338, "no published ONNX; exportable via transformers GteModel"),
    ("potion-128m", "73908c34", "build_potion_128m", "T0", "MIT", "static-mean", "none", 256,
     512365657, 512365657, "static model2vec; official ONNX fp32"),
]

CORPORA = {"mldr-pt": "mldr-pt", "beir-scifact": "beir-scifact"}


def document(corpus: str) -> dict:
    candidates = []
    for (key, revision, factory, tier, license_id, pooling, prefix, dimension,
         deployed, fp32, note) in CANDIDATES:
        candidates.append({
            "id": key,
            "revision": revision,
            "variant": VARIANT,
            "engine": "pytorch-reference",
            "module": MODULE,
            "factory": factory,
            "tier": tier,
            "license": license_id,
            "pooling": pooling,
            "prompts": prefix,
            "dimension": dimension,
            "max_tokens": 512,
            "model_bytes": deployed,
            "reference_bytes": fp32,
            "onnx": note,
        })
    return {
        "schema_version": 1,
        "area": "embedder",
        "corpus": corpus,
        "split": "dev",
        "limit": 100,
        "candidates": candidates,
    }


def main() -> int:
    for slug in CORPORA:
        path = HERE / f"candidates-{slug}.json"
        path.write_text(json.dumps(document(slug), indent=2) + "\n", encoding="utf-8")
    with (HERE / "stage-a-candidates.csv").open("w", encoding="utf-8", newline="") as handle:
        writer = csv.writer(handle)
        writer.writerow(["id", "revision", "tier", "license", "dimension", "pooling",
                         "prompts", "max_tokens", "deployed_bytes", "fp32_bytes", "onnx"])
        for row in CANDIDATES:
            key, revision, _factory, tier, license_id, pooling, prefix, dimension, deployed, fp32, note = row
            writer.writerow([key, revision, tier, license_id, dimension, pooling, prefix, 512, deployed, fp32, note])
    print("wrote", ", ".join(f"candidates-{slug}.json" for slug in CORPORA), "and stage-a-candidates.csv")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
