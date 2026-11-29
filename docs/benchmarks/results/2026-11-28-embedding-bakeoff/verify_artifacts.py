"""Verify the Stage A artifacts before they are reported (WP-2.6).

Checks, without recomputing any retrieval metric:

* every candidate document is complete (required fields, unique ids) and its
  pinned revision matches the model lock;
* every locked model directory exists with the recorded SHA-256 digests;
* every results file is a completed `dev` screen, names the same corpus as its
  candidate document, and carries a TREC-run digest per candidate;
* the cache input digest recorded by the screen equals the digest of the
  pinned dev files (recomputed with the tool's own ``dataset_digest``);
* no candidate or result names the `test` split.

Usage: python verify_artifacts.py --root <external workspace>
"""

from __future__ import annotations

import argparse
import hashlib
import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
SLICES = {"mldr-pt": "mldr-pt", "beir-scifact": "beir-scifact"}
REQUIRED = {"id", "revision", "variant", "module", "factory"}


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--root", required=True, help="external model/workspace root")
    parser.add_argument("--repo", default=str(HERE.parents[3]), help="repository root")
    args = parser.parse_args()
    root = Path(args.root)
    repo = Path(args.repo)
    problems: list[str] = []

    lock_path = HERE / "model-lock.json"
    if not lock_path.is_file():
        return _fail(["model-lock.json is missing"])
    lock = json.loads(lock_path.read_text(encoding="utf-8"))

    for slug in SLICES:
        document = json.loads((HERE / f"candidates-{slug}.json").read_text(encoding="utf-8"))
        if document.get("split") != "dev":
            problems.append(f"{slug}: candidate document is not a dev screen")
        keys = set()
        for candidate in document["candidates"]:
            missing = REQUIRED - candidate.keys()
            if missing:
                problems.append(f"{slug}/{candidate.get('id')}: missing {sorted(missing)}")
            if candidate["id"] in keys:
                problems.append(f"{slug}: duplicate candidate {candidate['id']}")
            keys.add(candidate["id"])
            entry = lock.get(candidate["id"])
            if entry is None:
                problems.append(f"{candidate['id']}: no model lock entry")
                continue
            if not entry.get("resolved_commit", "").startswith(candidate["revision"]):
                problems.append(f"{candidate['id']}: lock commit does not match the pinned revision")
            if not entry.get("files"):
                problems.append(f"{candidate['id']}: lock records no files")
            for relative, record in entry["files"].items():
                path = root / "models" / candidate["id"] / relative
                if not path.is_file():
                    problems.append(f"{candidate['id']}: missing weight {relative}")
                elif path.stat().st_size != record["bytes"] or sha256_file(path) != record["sha256"]:
                    problems.append(f"{candidate['id']}: weight {relative} does not match the lock")

    for slug, corpus in SLICES.items():
        results_path = HERE / f"results-{slug}.json"
        screen_path = root / "out" / slug / "screen.json"
        if not screen_path.is_file():
            screen_path = HERE / f"screen-{slug}.json"
        if not results_path.is_file() or not screen_path.is_file():
            problems.append(f"{slug}: results or screen summary is missing")
            continue
        results = json.loads(results_path.read_text(encoding="utf-8"))
        if results.get("kind") != "bakeoff" or results.get("stage") != "screen":
            problems.append(f"{slug}: results are not a Stage A screen")
        if results.get("split") != "dev":
            problems.append(f"{slug}: results name a non-dev split")
        if results.get("corpus") != corpus:
            problems.append(f"{slug}: results name corpus {results.get('corpus')}")
        for candidate in results["candidates"]:
            if not candidate.get("run_trec_sha256"):
                problems.append(f"{slug}/{candidate['id']}: no TREC-run digest")
        summary = json.loads(screen_path.read_text(encoding="utf-8"))
        digest = {row["input_sha256"] for row in summary["candidates"]}
        expected = _dataset_digest(repo / "bench" / "datasets" / corpus / "data")
        if digest != {expected}:
            problems.append(f"{slug}: cache input digest does not match the pinned dev files")
        if len(summary["candidates"]) != len(results["candidates"]):
            problems.append(f"{slug}: screen and results disagree on the candidate count")

    if problems:
        return _fail(problems)
    print("OK: candidate documents, model lock, results, and cache digests are consistent")
    return 0


def _dataset_digest(directory: Path) -> str:
    sys.path.insert(0, str(HERE.parents[3] / "tools" / "model-export" / "src"))
    from seeky_model_export.screen_run import dataset_digest, load_dev_dataset

    return dataset_digest(load_dev_dataset(directory))


def _fail(problems: list[str]) -> int:
    print("FAIL")
    for problem in problems:
        print(" -", problem)
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
