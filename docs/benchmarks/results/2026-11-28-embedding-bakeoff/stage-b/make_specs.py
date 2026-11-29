"""Emit the Stage B candidate specifications from the pinned model directories.

The tokenizer identities (pad/bos/eos, vocabulary file) are read from the pinned
weights rather than typed in, so a spec cannot drift from the tokenizer it
declares. Output files are committed; the model root is external.

    SEEKY_STAGE_B_MODELS=<root> python stage-b/make_specs.py
"""

from __future__ import annotations

import json
import os
from pathlib import Path

SPECS: dict[str, dict[str, object]] = {
    "bekko-a8m": {"revision": "c721113d", "dimension": 384, "space": "bekko-a8m/2026.11.r1"},
    "bekko-a25m": {"revision": "44f0b8af", "dimension": 384, "space": "bekko-a25m/2026.11.r1"},
    "granite-97m-r2": {
        "revision": "835ad140",
        "dimension": 384,
        "space": "granite-97m-r2/2026.11.r1",
    },
    "gte-multilingual-base": {
        "revision": "6dde5e2e",
        "dimension": 768,
        "space": "gte-multilingual-base/2026.11.r1",
    },
}


def _root() -> Path:
    value = os.environ.get("SEEKY_STAGE_B_MODELS")
    if not value:
        raise SystemExit("SEEKY_STAGE_B_MODELS must point at the external model root")
    return Path(value).expanduser().resolve()


def _component(key: str, revision: str, dimension: int) -> dict[str, object]:
    from transformers import AutoTokenizer

    tokenizer = AutoTokenizer.from_pretrained(
        str(_root() / "models" / key), local_files_only=True
    )
    return {
        "name": "text",
        "modality": "text",
        "graphs": ["text"],
        "inputs": [
            {"name": "input_ids", "dtype": "i64", "role": "input_ids"},
            {"name": "attention_mask", "dtype": "i64", "role": "attention_mask"},
        ],
        "outputs": [{"name": "sentence_embedding", "dtype": "f32", "role": "embeddings"}],
        "pooling": "in_graph",
        "normalize": True,
        "metric": "cosine",
        "dimension": dimension,
        "truncatable_to": [],
        "output_activation": "none",
        "tokenizer": {
            "revision": revision,
            "files": ["tokenizer.json"],
            "padding_side": "right",
            "pad_id": tokenizer.pad_token_id,
            "bos_id": tokenizer.bos_token_id,
            "eos_id": tokenizer.eos_token_id,
            "max_tokens": 512,
            "add_special_tokens": True,
            "pair_format": None,
        },
        "prompts": {
            "query": None,
            "passage": None,
            "instruction": None,
            "fixed_transcription_prompt": None,
        },
        "image_preprocessing": None,
        "decode": None,
        "parity": {
            "reference_precision": "fp32",
            "metric": "cosine",
            "load_check_tolerance": 0.99,
            "thresholds": {
                "min_mean_cosine": 0.99,
                "min_neighbor_recall_at_100": 0.98,
                "max_ndcg10_drop_points": 0.5,
                "min_kendall_tau_b": None,
                "max_cer_delta_points": None,
                "min_cross_modal_recall_at_10": None,
            },
        },
    }


def main() -> None:
    target = Path(__file__).parent / "specs"
    target.mkdir(parents=True, exist_ok=True)
    for key, meta in SPECS.items():
        document = {
            "schema_version": 1,
            "id": f"{key}/{meta['revision']}",
            "revision": str(meta["revision"]),
            "role": "embedding",
            "modalities": ["text"],
            "space_id": str(meta["space"]),
            "languages": ["pt", "en"],
            "module": "../candidate_models.py",
            "factory": "build_" + key.replace("-", "_"),
            "opset": 17,
            "attention": "eager",
            "static_buckets": [],
            "components": [
                _component(key, str(meta["revision"]), int(meta["dimension"]))  # type: ignore[arg-type]
            ],
        }
        path = target / f"{key}.json"
        path.write_text(json.dumps(document, indent=2) + "\n", encoding="utf-8")
        print(f"wrote {path.name}")


if __name__ == "__main__":
    main()
