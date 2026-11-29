"""Stage A reproducibility checks (WP-2.6).

1. An identical repeat of each screen run reuses every cached run and reports
   the same quality and the same run digest.
2. A fresh cache recomputes one candidate's TREC run byte-for-byte, proving
   the ``(candidate, revision, variant, input_sha256)`` key and the run itself
   are deterministic.

Usage (after screen.ps1):
  python repro_check.py --workspace <external ws> --repo <worktree> \
      --python <venv python> --bench <seeky-bench.exe>
"""

from __future__ import annotations

import argparse
import json
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
CORPORA = ["mldr-pt", "beir-scifact"]
CORPORA_MAP = {"mldr-pt": "mldr-pt", "beir-scifact": "beir-scifact"}
FRESH_CANDIDATE = "e5-small"


def load(path: Path) -> dict:
    return json.loads(path.read_text(encoding="utf-8"))


def compare_runs(left: dict, right: dict) -> list[str]:
    problems = []
    left_candidates = {row["id"]: row for row in left["candidates"]}
    right_candidates = {row["id"]: row for row in right["candidates"]}
    if left_candidates.keys() != right_candidates.keys():
        return ["candidate sets differ"]
    for key, first in left_candidates.items():
        second = right_candidates[key]
        for field in ("quality", "run_trec_sha256"):
            if first[field] != second[field]:
                problems.append(f"{key}: {field} differs")
    if left["pareto"] != right["pareto"]:
        problems.append("Pareto frontier differs")
    return problems


def screen(workspace: Path, repo: Path, python: str, bench: str, candidates: Path,
           dataset: Path, cache: Path, out: Path) -> None:
    env = {
        "PYTHONPATH": str(repo / "tools" / "model-export" / "src"),
        "SEEKY_BENCH_ROOT": str(repo),
        "SEEKY_STAGE_A_MODELS": str(workspace),
        "HF_HUB_OFFLINE": "1",
        "SEEKY_STAGE_A_THREADS": "8",
    }
    import os

    merged = {**os.environ, **env}
    command = [
        python, "-m", "seeky_model_export.cli", "--workspace", str(workspace),
        "screen", "--candidates", str(candidates), "--dataset", str(dataset),
        "--cache", str(cache), "--seeky-bench", bench, "--out", str(out),
        "--timeout-seconds", "3600",
    ]
    completed = subprocess.run(command, env=merged, capture_output=True, text=True)
    if completed.returncode != 0:
        print(completed.stdout[-2000:])
        print(completed.stderr[-2000:], file=sys.stderr)
        raise SystemExit(f"screen failed with {completed.returncode}")


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--workspace", required=True)
    parser.add_argument("--repo", required=True)
    parser.add_argument("--python", required=True)
    parser.add_argument("--bench", required=True)
    args = parser.parse_args()
    workspace = Path(args.workspace)
    repo = Path(args.repo)
    problems: list[str] = []

    for slug in CORPORA:
        first = load(workspace / "out" / slug / "results.json")
        repeat = load(workspace / "out" / f"{slug}-repro" / "results.json")
        repeat_screen = load(workspace / "out" / f"{slug}-repro" / "screen.json")
        if repeat_screen["computed"] != 0:
            problems.append(f"{slug}: repeat computed {repeat_screen['computed']} runs instead of reusing")
        if repeat_screen["reused"] != len(first["candidates"]):
            problems.append(f"{slug}: repeat reused {repeat_screen['reused']} of {len(first['candidates'])}")
        problems.extend(f"{slug}: {item}" for item in compare_runs(first, repeat))

    single = workspace / "repro-candidates.json"
    fresh_cache = workspace / "cache-fresh"
    for slug, corpus in CORPORA_MAP.items():
        document = load(HERE / f"candidates-{slug}.json")
        one = dict(document)
        one["candidates"] = [
            {**row, "module": str(HERE / row["module"])}
            for row in document["candidates"]
            if row["id"] == FRESH_CANDIDATE
        ]
        single.write_text(json.dumps(one, indent=2) + "\n", encoding="utf-8")
        screen(workspace, repo, args.python, args.bench, single,
               repo / "bench" / "datasets" / corpus / "data", fresh_cache, workspace / "out" / f"fresh-{slug}")
        digest = load(workspace / "out" / f"fresh-{slug}" / "screen.json")["candidates"][0]["input_sha256"]
        fresh_runs = list((fresh_cache / "stage-a").glob(f"{FRESH_CANDIDATE}/*/*/{digest}/run.trec"))
        cached_runs = list((workspace / "cache" / "stage-a").glob(f"{FRESH_CANDIDATE}/*/*/{digest}/run.trec"))
        if len(fresh_runs) != 1 or len(cached_runs) != 1:
            problems.append(
                f"{slug}: fresh-cache check found {len(fresh_runs)} fresh and {len(cached_runs)} cached runs"
            )
        elif fresh_runs[0].read_bytes() != cached_runs[0].read_bytes():
            problems.append(f"{slug}: fresh recompute of {FRESH_CANDIDATE} produced a different TREC run")
        else:
            print(f"{slug}: fresh recompute matches ({digest[:12]})")

    if problems:
        print("FAIL")
        for problem in problems:
            print(" -", problem)
        return 1
    print("OK: repeats reuse every run and the fresh recompute is byte-identical")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
