"""Write the ``dev`` quantization calibration rows for one Stage B candidate.

Calibration inputs are real ``dev``-split text, tokenized exactly as the deployed
graph will see it (512-token truncation, right padding). The file is JSONL and
lives in the external workspace; only this script is committed. The ``test``
split is never read.

    SEEKY_STAGE_B_MODELS=<root> python stage-b/make_calibration.py \
        --candidate bekko-a8m --dataset bench/datasets/mldr-pt/data \
        --out <workspace>/calibration/bekko-a8m-mldr-pt.dev.jsonl
"""

from __future__ import annotations

import argparse
import importlib.util
import json
from pathlib import Path

QUERIES = 64
PASSAGES = 64


def _bundle(candidate: str):
    module_path = Path(__file__).parent / "candidate_models.py"
    spec = importlib.util.spec_from_file_location("stage_b_candidates", module_path)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module.Bundle(candidate)


def _rows(path: Path, limit: int) -> list[str]:
    texts: list[str] = []
    with path.open(encoding="utf-8") as handle:
        for line in handle:
            if not line.strip():
                continue
            record = json.loads(line)
            text = record.get("text")
            if isinstance(text, str) and text.strip():
                texts.append(text)
            if len(texts) >= limit:
                break
    return texts


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--candidate", required=True)
    parser.add_argument("--dataset", required=True, help="prepared BEIR data directory")
    parser.add_argument("--out", required=True)
    parser.add_argument("--queries", type=int, default=QUERIES)
    parser.add_argument("--passages", type=int, default=PASSAGES)
    args = parser.parse_args()

    data = Path(args.dataset)
    bundle = _bundle(args.candidate)
    queries = _rows(data / "queries.dev.jsonl", args.queries)
    passages = _rows(data / "corpus.jsonl", args.passages)
    lines: list[str] = []
    for text in queries + passages:
        inputs = bundle.tokenize([text])
        lines.append(
            json.dumps(
                {
                    "split": "dev",
                    "graph": "text",
                    "inputs": {
                        "input_ids": inputs["input_ids"].tolist(),
                        "attention_mask": inputs["attention_mask"].tolist(),
                    },
                },
                separators=(",", ":"),
            )
        )
    target = Path(args.out)
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text("".join(line + "\n" for line in lines), encoding="utf-8", newline="\n")
    print(f"wrote {len(lines)} calibration rows to {target.name}")


if __name__ == "__main__":
    main()
