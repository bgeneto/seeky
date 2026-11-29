"""Write the frozen ``dev`` parity inputs for one Stage B slice.

The dataset is deterministic and independent of the candidate: the first
``--queries`` dev queries by ID, their judged passages, then the lowest-ID dev
documents as filler up to ``--passages``. Every row is ``dev``; the ``test``
split is never opened (methodology 8.2, SPEC-0003-R21).

Items carry text, not tensors, so each candidate tokenizes them with its own
tokenizer at parity time. The file stays in the external workspace: the texts are
download-only dataset content and are never committed.
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path


def _judged(data: Path, split: str) -> dict[str, dict[str, int]]:
    qrels: dict[str, dict[str, int]] = {}
    path = data / f"qrels.{split}.tsv"
    with path.open(encoding="utf-8") as handle:
        header = handle.readline()
        if not header.lower().startswith("query-id"):
            handle.seek(0)
        for line in handle:
            parts = line.rstrip("\n").split("\t")
            if len(parts) < 3:
                continue
            query_id, document_id, grade = parts[0], parts[1], parts[2]
            try:
                value = int(float(grade))
            except ValueError:
                continue
            if value > 0:
                qrels.setdefault(query_id, {})[document_id] = value
    return qrels


def _queries(data: Path) -> dict[str, str]:
    texts: dict[str, str] = {}
    with (data / "queries.dev.jsonl").open(encoding="utf-8") as handle:
        for line in handle:
            if line.strip():
                record = json.loads(line)
                texts[record["_id"]] = record["text"]
    return texts


def _documents(data: Path) -> dict[str, str]:
    texts: dict[str, str] = {}
    with (data / "corpus.jsonl").open(encoding="utf-8") as handle:
        for line in handle:
            if line.strip():
                record = json.loads(line)
                texts[record["_id"]] = record["text"]
    return texts


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--dataset", required=True, help="prepared BEIR data directory")
    parser.add_argument("--out", required=True)
    parser.add_argument("--queries", type=int, default=100)
    parser.add_argument("--passages", type=int, default=1000)
    args = parser.parse_args()

    data = Path(args.dataset)
    qrels_all = _judged(data, "dev")
    query_texts = _queries(data)
    document_texts = _documents(data)

    query_ids = sorted(query_texts)[: args.queries]
    qrels = {query_id: qrels_all[query_id] for query_id in query_ids if query_id in qrels_all}

    required: list[str] = []
    for query_id in query_ids:
        for document_id in sorted(qrels.get(query_id, {})):
            if document_id in document_texts and document_id not in required:
                required.append(document_id)
    if len(required) > args.passages:
        raise SystemExit("more judged passages than --passages; raise the limit")
    fillers = [doc for doc in sorted(document_texts) if doc not in required]
    passage_ids = required + fillers[: max(0, args.passages - len(required))]

    items = [{"id": query_id, "kind": "query", "text": query_texts[query_id]} for query_id in query_ids]
    items += [
        {"id": document_id, "kind": "passage", "text": document_texts[document_id]}
        for document_id in passage_ids
    ]
    document = {
        "schema_version": 1,
        "split": "dev",
        "items": items,
        "qrels": qrels,
    }
    target = Path(args.out)
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(json.dumps(document, separators=(",", ":")) + "\n", encoding="utf-8")
    print(
        f"wrote {len(query_ids)} queries, {len(passage_ids)} passages, "
        f"{len(qrels)} judged queries to {target.name}"
    )


if __name__ == "__main__":
    main()
