"""Measure reference-runtime doc/s on the real dev set for one or two models."""

from __future__ import annotations

import json
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import importlib.util  # noqa: E402

spec = importlib.util.spec_from_file_location("bundle", Path(__file__).resolve().parent / "reference_embedder.py")
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)

FACTORY = {
    "e5-small": "build_e5_small",
    "granite-97m-r2": "build_granite_97m_r2",
    "bekko-a25m": "build_bekko_a25m",
    "bge-m3": "build_bge_m3",
    "qwen3-embedding-0.6b": "build_qwen3_embedding_0_6b",
}

rows = []
with (Path("bench/datasets/mldr-pt/data/corpus.jsonl")).open(encoding="utf-8") as handle:
    for line in handle:
        if line.strip():
            rows.append(json.loads(line))
        if len(rows) >= 24:
            break

for key in sys.argv[1:]:
    bundle = getattr(module, FACTORY[key])()
    start = time.perf_counter()
    bundle._encode([row["text"] for row in rows[:8]], "")
    load_and_batch = time.perf_counter() - start
    start = time.perf_counter()
    bundle._encode([row["text"] for row in rows[8:24]], "")
    batch = time.perf_counter() - start
    print(f"{key:24s} first8+load={load_and_batch:6.1f}s  16 docs={batch:6.2f}s  -> {16 / batch:5.2f} docs/s")
