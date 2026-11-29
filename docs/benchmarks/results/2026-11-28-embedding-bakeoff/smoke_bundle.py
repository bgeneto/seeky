"""Smoke-test one Stage A bundle: load, embed, rank, and check determinism.

Usage: python smoke_bundle.py e5-small [potion-128m ...]

Never part of the recorded screen; it fails fast on a broken bundle before a
multi-hour run.
"""

from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import importlib.util  # noqa: E402

MODULE = Path(__file__).resolve().parent / "reference_embedder.py"

FACTORY = {
    "e5-small": "build_e5_small",
    "e5-base": "build_e5_base",
    "granite-97m-r2": "build_granite_97m_r2",
    "granite-278m": "build_granite_278m",
    "granite-311m-r2": "build_granite_311m_r2",
    "bekko-a25m": "build_bekko_a25m",
    "bekko-a8m": "build_bekko_a8m",
    "arctic-m-v2": "build_arctic_m_v2",
    "gte-multilingual-base": "build_gte_multilingual_base",
    "potion-128m": "build_potion_128m",
    "bge-m3": "build_bge_m3",
    "qwen3-embedding-0.6b": "build_qwen3_embedding_0_6b",
}

DOCUMENTS = [
    {"id": "d0", "text": "O contrato de prestação de serviços renova automaticamente por doze meses."},
    {"id": "d1", "text": "A receita de bolo de chocolate leva ovos, farinha e açúcar."},
    {"id": "d2", "text": "Invoice 2026-114 for consulting services, due on 2026-12-15."},
    {"id": "d3", "text": "Electromagnetic induction produces an electric current in a changing magnetic field."},
]
QUERIES = [
    {"id": "q0", "text": "renovação automática do contrato"},
    {"id": "q1", "text": "when is the invoice due"},
]


def main() -> int:
    import importlib.util as loader

    spec = loader.spec_from_file_location("stage_a_bundle", MODULE)
    module = loader.module_from_spec(spec)
    spec.loader.exec_module(module)
    for key in sys.argv[1:]:
        bundle = getattr(module, FACTORY[key])()
        first = bundle.rank(QUERIES, DOCUMENTS)
        second = bundle.rank(QUERIES, DOCUMENTS)
        for query in QUERIES:
            best = first[query["id"]][0]
            expected = "d0" if query["id"] == "q0" else "d2"
            print(f"{key:24s} {query['id']} -> {best[0]} ({best[1]:.4f})", "OK" if best[0] == expected else "UNEXPECTED")
        assert first == second, f"{key}: ranking is not deterministic"
        print(f"{key:24s} deterministic repeat OK")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
