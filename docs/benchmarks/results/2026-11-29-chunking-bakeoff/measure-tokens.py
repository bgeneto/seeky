"""Real-token overflow for the WP-2.10 chunking bake-off.

The chunker is model-independent (SPEC-0008-R20), so the tokenizer is a
measurement instrument only: this script counts tokens for the chunk texts that
`chunk_sizes` dumped, against each WP-2.6 finalist tokenizer, and reports how
many chunks a model with a 512-token input would truncate.

`tokenizers` is banned as a wrapper outside `seeky-infer`, which is why this runs
in Python here instead of inside the Rust example.

Usage (from the repository root, with the pinned development environment):

    python measures-results/measure-tokens.py \
      --dump <scratch>/mldr-pt-dump --label mldr-pt \
      --tokenizer e5-small=%LOCALAPPDATA%/seeky-dev/wp26/stage-a/models/e5-small/tokenizer.json \
      --tokenizer granite-97m-r2=... --tokenizer bekko-a8m=... \
      --max 512 --out sizes/mldr-pt-tokens.json
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser()
    parser.add_argument("--dump", required=True, type=Path)
    parser.add_argument("--label", required=True)
    parser.add_argument("--tokenizer", action="append", default=[], required=True)
    parser.add_argument("--max", type=int, default=512)
    parser.add_argument("--out", required=True, type=Path)
    return parser.parse_args()


def table(counts: list[int], maximum: int) -> dict:
    if not counts:
        return {"chunks": 0}
    ordered = sorted(counts)
    over = sum(1 for count in counts if count > maximum)

    def percentile(percent: int) -> int:
        return ordered[(len(ordered) - 1) * percent // 100]

    return {
        "chunks": len(counts),
        "mean": round(sum(counts) / len(counts), 2),
        "p50": percentile(50),
        "p95": percentile(95),
        "p99": percentile(99),
        "max": ordered[-1],
        "over_max": over,
        "share_over_max": round(over / len(counts), 6),
    }


def main() -> None:
    args = parse_args()
    from tokenizers import Tokenizer  # noqa: PLC0415 - only when measuring

    tokenizers = []
    for spec in args.tokenizer:
        name, _, path = spec.partition("=")
        if not path:
            raise SystemExit(f"--tokenizer expects name=path, got {spec!r}")
        tokenizers.append((name, Tokenizer.from_file(path)))

    plans = []
    for dump in sorted(args.dump.glob("*.jsonl")):
        text_counts: dict[str, list[int]] = {name: [] for name, _ in tokenizers}
        input_counts: dict[str, list[int]] = {name: [] for name, _ in tokenizers}
        heading = 0
        with dump.open(encoding="utf-8") as handle:
            for line in handle:
                record = json.loads(line)
                for name, tokenizer in tokenizers:
                    text_counts[name].append(len(tokenizer.encode(record["text"], add_special_tokens=False).ids))
                    if record["input"]:
                        heading += 1
                        input_counts[name].append(
                            len(tokenizer.encode(record["input"], add_special_tokens=False).ids)
                        )
        plans.append(
            {
                "dump": dump.name,
                "real_tokens": {name: table(counts, args.max) for name, counts in text_counts.items()},
                "real_tokens_input": {
                    name: table(counts, args.max)
                    for name, counts in input_counts.items()
                    if counts
                },
                "chunks_with_header": heading,
            }
        )

    report = {
        "schema_version": 1,
        "corpus": args.label,
        "tokenizer_max": args.max,
        "tokenizers": [name for name, _ in tokenizers],
        "plans": plans,
    }
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(f"wrote {args.out}")


if __name__ == "__main__":
    main()
