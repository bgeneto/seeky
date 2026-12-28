"""Questions with a short list of candidates, from a judged set (plan 2026-12-28-usual-meaning-range).

Each question of a split gets the folder of its best answer as its filter, so
that only the passages of this folder are searched. The folder grows until it
has `FEWEST` passages, and a question whose folder has `LIST` or more is left
out, because its list is then as long as one without a filter. The judgments of
the files outside the folder go, and nothing else changes.

    python tools/seeky-bench/scripts/short_lists.py --corpus <dir> --set <dir> --output <dir>
"""

import argparse
import collections
import hashlib
import json
from pathlib import Path

# The length of a full list of the search by meaning (ADR-0110).
LIST = 200
FEWEST = 10
SPLIT = "dev"


def rows(path: Path) -> list[dict]:
    with path.open(encoding="utf-8") as lines:
        return [json.loads(line) for line in lines]


def write(path: Path, records: list[dict]) -> str:
    data = "".join(json.dumps(record, ensure_ascii=False) + "\n" for record in records).encode()
    path.write_bytes(data)
    return hashlib.sha256(data).hexdigest()


def folder_sizes(paths: dict[str, str], passages: collections.Counter) -> collections.Counter:
    """How many passages each folder has, with those of its subfolders."""
    sizes: collections.Counter = collections.Counter()
    for document, path in paths.items():
        parts = path.split("/")[:-1]
        for depth in range(1, len(parts) + 1):
            sizes["/".join(parts[:depth])] += passages[document]
    return sizes


def folder_of(path: str, sizes: collections.Counter) -> str | None:
    """The folder that is searched for an answer at `path`, when it is small."""
    folder = path.rpartition("/")[0]
    while sizes[folder] < FEWEST and "/" in folder:
        folder = folder.rpartition("/")[0]
    return folder if FEWEST <= sizes[folder] < LIST else None


def best_answers(judgments: list[dict]) -> dict[str, str]:
    best: dict[str, tuple[int, str]] = {}
    for row in judgments:
        candidate = (-int(row["grade"]), row["document_id"])
        if candidate[0] < 0 and candidate < best.get(row["query_id"], (0, "")):
            best[row["query_id"]] = candidate
    return {question: document for question, (_, document) in best.items()}


def make(corpus: Path, source: Path, output: Path) -> dict:
    paths = {row["_id"]: row["metadata"]["relative_path"] for row in rows(corpus / "corpus.jsonl")}
    passages = collections.Counter(row["document_id"] for row in rows(corpus / "passages.jsonl"))
    sizes = folder_sizes(paths, passages)
    judged = {name: rows(source / f"qrels.{SPLIT}.{name}.jsonl") for name in ("documents", "passages")}
    answers = best_answers(judged["documents"])

    questions, folders = [], {}
    for question in rows(source / f"queries.{SPLIT}.jsonl"):
        answer = answers.get(question["_id"])
        folder = folder_of(paths[answer], sizes) if answer and not question["filters"] else None
        if folder is None:
            continue
        folders[question["_id"]] = folder
        # Only this category may have a filter, and it has no other kind.
        questions.append(question | {
            "category": "mixed_semantic_metadata",
            "kind": None,
            "filters": {"folder_prefix": folder},
        })

    output.mkdir(parents=True)
    name = output.name
    files = {f"queries.{SPLIT}.jsonl": write(output / f"queries.{SPLIT}.jsonl", questions)}
    for unit, records in judged.items():
        kept = [
            row | {"judgment_set_id": name}
            for row in records
            if row["query_id"] in folders
            and paths[row["document_id"]].startswith(folders[row["query_id"]] + "/")
        ]
        files[f"qrels.{SPLIT}.{unit}.jsonl"] = write(output / f"qrels.{SPLIT}.{unit}.jsonl", kept)
    old = json.loads((source / "judgment-set.json").read_text(encoding="utf-8"))
    manifest = {
        "schema_version": 1,
        "judgment_set_id": name,
        "state": "frozen",
        "split_seed": old["split_seed"],
        "compatible_corpus_hashes": old["compatible_corpus_hashes"],
        "query_counts": {"dev": len(questions), "test": 0},
        "query_file_sha256": {"dev": files[f"queries.{SPLIT}.jsonl"]},
        "file_sha256": files,
        "test_pool_system_ids": [],
        "supersedes": None,
        "test_exposure": "not-applicable",
    }
    (output / "judgment-set.json").write_bytes((json.dumps(manifest, indent=2) + "\n").encode())
    counts = sorted(sizes[folder] for folder in folders.values())
    return {"questions": len(questions), "passages": [counts[len(counts) * part // 4] for part in (1, 2, 3)]}


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--corpus", type=Path, required=True)
    parser.add_argument("--set", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    options = parser.parse_args()
    print(json.dumps(make(options.corpus, options.set, options.output)))


if __name__ == "__main__":
    main()
