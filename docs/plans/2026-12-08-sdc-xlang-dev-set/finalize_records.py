"""Merge the two decided halves of sdc-xlang-dev-v1 into one draft set (S3.3, D10).

Development tooling for one plan; never shipped. Inputs:

- Claude's records after model B's review and model A's adjudication
  (`pool_drafter apply-adjudication` output);
- model A's records after model B's second review with the D4 note
  (`qrels-drafter apply-review` output), whose changed grades Claude
  adjudicates here (D10): the review grade, except the overrides below,
  which Claude decided from the document text under D4.

Model B's query verdicts on model A's half (17 reject, 4 fix_query) are not
applied: that pass saw only model A's documents, and the full review verified
every query. The records of those queries keep model A's grade, capped at 1
when the document lacks the anchor city (D4), verified by Claude.

Records model B redrafted without changing the grade (only the evidence
passages) are verified by Claude: the grade is agreed, and Claude did not
draft them.

Usage, from the repository root:
    python docs/plans/2026-12-08-sdc-xlang-dev-set/finalize_records.py \
        --claude <applied Claude dir> --model-a <applied model A dir> \
        --corpus bench/corpora/sdc/sdc-s --output <new dir>
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
CLAUDE = "llm:claude-opus-5-5@2026-12-08"
MODEL_A = "llm:qwen4-35b-a3b-ud-iq4_xs@252c8a4e6592fd0e6e9a603f0230eb55eddcbe5c"
MODEL_B = "llm:deepseek-v4.1-flash@2026-12-08"
ALIASES = {"Lisboa": ("Lisboa", "Lisbon")}

# Claude's adjudication where it departs from model B's grade (D10; reasons in the plan).
OVERRIDES = {
    ("q-sdc-xlang-dev-v1-000009", "doc-invoices-en-01834"): 1,  # Austin site, query is Portland
    ("q-sdc-xlang-dev-v1-000030", "doc-contracts-en-03197"): 1,  # same-city contract, no confirmation
    ("q-sdc-xlang-dev-v1-000030", "doc-contracts-en-05267"): 1,
    ("q-sdc-xlang-dev-v1-000030", "doc-contracts-en-06647"): 1,
    ("q-sdc-xlang-dev-v1-000068", "doc-contracts-en-02882"): 1,
    ("q-sdc-xlang-dev-v1-000068", "doc-contracts-en-04157"): 1,
    ("q-sdc-xlang-dev-v1-000068", "doc-contracts-en-05252"): 1,
    ("q-sdc-xlang-dev-v1-000068", "doc-contracts-en-07307"): 1,
    ("q-sdc-xlang-dev-v1-000068", "doc-version-122-v1"): 1,
    ("q-sdc-xlang-dev-v1-000094", "doc-manuals-pt-07179"): 1,  # Porto manual without the test step
    ("q-sdc-xlang-dev-v1-000098", "doc-research-pt-04897"): 1,  # fact, no Braga
    ("q-sdc-xlang-dev-v1-000129", "doc-contracts-pt-01246"): 1,  # Lisbon contract, no confirmation
    ("q-sdc-xlang-dev-v1-000129", "doc-contracts-pt-02581"): 1,
    ("q-sdc-xlang-dev-v1-000129", "doc-contracts-pt-07021"): 1,
    ("q-sdc-xlang-dev-v1-000140", "doc-research-pt-02722"): 1,  # fact, no Lisbon
    ("q-sdc-xlang-dev-v1-000147", "doc-contracts-pt-02671"): 1,  # same-city contract, no statement
    ("q-sdc-xlang-dev-v1-000147", "doc-contracts-pt-06646"): 1,
}


def load_jsonl(path: Path) -> list[dict]:
    with path.open(encoding="utf-8") as handle:
        return [json.loads(line) for line in handle if line.strip()]


def write_jsonl(path: Path, rows: list[dict]) -> None:
    with path.open("w", encoding="utf-8", newline="\n") as handle:
        for row in rows:
            handle.write(json.dumps(row, ensure_ascii=False, sort_keys=True) + "\n")


def verify(provenance: dict, by: str) -> None:
    if provenance["drafted_by"] == by:
        raise SystemExit(f"{by} cannot verify its own draft")
    provenance["verified_by"] = [*provenance.get("verified_by", []), by]
    provenance["state"] = "verified"
    provenance["adjudicated_by"] = None


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--claude", type=Path, required=True)
    parser.add_argument("--model-a", type=Path, required=True)
    parser.add_argument("--corpus", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args(argv)

    targets = load_jsonl(HERE / "targets.jsonl")
    city_of = {f"q-sdc-xlang-dev-v1-{i:06d}": t["city"] for i, t in enumerate(targets, 1)}
    queries = load_jsonl(args.claude / "queries.draft.jsonl")
    documents = load_jsonl(args.claude / "qrels.draft.documents.jsonl")
    passages = load_jsonl(args.claude / "qrels.draft.passages.jsonl")
    a_documents = load_jsonl(args.model_a / "qrels.draft.documents.jsonl")
    a_passages = load_jsonl(args.model_a / "qrels.draft.passages.jsonl")

    wanted = {row["document_id"] for row in a_documents}
    texts: dict[str, str] = {}
    with (args.corpus / "corpus.jsonl").open(encoding="utf-8") as handle:
        for line in handle:
            row = json.loads(line)
            if row["_id"] in wanted:
                texts[row["_id"]] = row.get("title", "") + "\n" + row["text"]

    counts: dict[str, int] = {}

    def count(key: str) -> None:
        counts[key] = counts.get(key, 0) + 1

    for row in [*documents, *passages]:
        if row["provenance"]["state"] == "draft":  # model B redrafted the evidence only
            verify(row["provenance"], CLAUDE)
            count("claude_half_verified_by_claude")

    a_passages_by_doc: dict[tuple[str, str], list[dict]] = {}
    for row in a_passages:
        a_passages_by_doc.setdefault((row["query_id"], row["document_id"]), []).append(row)
    for row in a_documents:
        key = (row["query_id"], row["document_id"])
        provenance = row["provenance"]
        state = provenance["state"]
        if state == "verified":
            count("model_a_verified_by_review")
        elif state == "draft" and provenance["drafted_by"] == MODEL_B:
            # A changed grade: Claude adjudicates between model A and model B.
            row["grade"] = OVERRIDES.get(key, row["grade"])
            provenance.update({
                "drafted_by": MODEL_A,
                "verified_by": [MODEL_B, CLAUDE],
                "adjudicated_by": CLAUDE,
                "state": "adjudicated",
            })
            count("model_a_adjudicated_by_claude")
        else:
            # Model A's draft in a query model B's partial pass rejected or rewrote.
            names = ALIASES.get(city_of[key[0]], (city_of[key[0]],))
            if row["grade"] > 1 and not any(name in texts[key[1]] for name in names):
                row["grade"] = 1
                count("model_a_capped_by_d4")
            provenance["drafted_by"] = MODEL_A
            provenance["verified_by"] = []
            verify(provenance, CLAUDE)
            count("model_a_verified_by_claude")
        own = a_passages_by_doc.get(key, [])
        if row["grade"] == 0:
            row["evidence_passage_ids"] = []
        elif row["grade"] >= 2:
            positive = {p["passage_id"] for p in own if p["grade"] >= 1}
            kept = [pid for pid in row.get("evidence_passage_ids") or [] if pid in positive]
            if not kept:
                for passage in own:
                    if passage["passage_id"] in (row.get("evidence_passage_ids") or []):
                        passage["grade"] = max(passage["grade"], 1)
                kept = [pid for pid in row.get("evidence_passage_ids") or [] if any(p["passage_id"] == pid for p in own)]
            if not kept:
                raise SystemExit(f"{key}: grade {row['grade']} without an evidence passage")
            row["evidence_passage_ids"] = kept
        else:  # grade 1: cite only passages judged positive
            positive = {p["passage_id"] for p in own if p["grade"] >= 1}
            row["evidence_passage_ids"] = [
                pid for pid in row.get("evidence_passage_ids") or [] if pid in positive
            ]
        for passage in own:
            if passage["provenance"]["state"] in ("draft", "rejected"):
                if passage["provenance"]["drafted_by"] == CLAUDE:
                    raise SystemExit(f"{passage['passage_id']}: Claude drafted it")
                passage["provenance"]["verified_by"] = [
                    item for item in passage["provenance"].get("verified_by", []) if item != CLAUDE
                ]
                verify(passage["provenance"], CLAUDE)

    args.output.mkdir(parents=True, exist_ok=False)
    (args.output / "judgment-set.json").write_bytes((args.claude / "judgment-set.json").read_bytes())
    (args.output / "pools.draft.jsonl").write_bytes(b"")
    write_jsonl(args.output / "queries.draft.jsonl", queries)
    write_jsonl(args.output / "qrels.draft.documents.jsonl",
                sorted(documents + a_documents, key=lambda r: (r["query_id"], r["document_id"])))
    write_jsonl(args.output / "qrels.draft.passages.jsonl",
                sorted(passages + a_passages, key=lambda r: (r["query_id"], r["document_id"], r["passage_id"])))
    print(json.dumps(counts, sort_keys=True))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
