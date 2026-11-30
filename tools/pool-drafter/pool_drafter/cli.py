"""Command line: ``plan`` (offline), ``draft`` (calls the model), ``emit``,
``review`` (calls a different model for prompt-v1 verification)."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import sys
from pathlib import Path

from .client import OpenAICompatibleClient
from .draft import (
    DraftContext,
    DraftError,
    check_drafted_by,
    corpus_hash,
    emit,
    load_documents,
    load_jsonl,
    run_drafts,
)
from .judge import load_brief
from .pool import PoolError, build_pool, load_judged, parse_run_spec
from .review import (
    CACHE as REVIEW_CACHE,
    MAX_WORKERS as REVIEW_MAX_WORKERS,
    ReviewContext,
    ReviewError,
    ReviewLimits,
    build_evidence,
    check_reviewer,
    check_self_review,
    load_draft_rows,
    load_review_documents,
    load_review_prompt,
    plan_review,
    run_reviews,
    write_log,
)

REPO_ROOT = Path(__file__).resolve().parents[3]
DEFAULT_BRIEF = REPO_ROOT / "docs" / "benchmarks" / "pool-judgment-brief.md"
DEFAULT_REVIEW_PROMPT = REPO_ROOT / "docs" / "benchmarks" / "judgment-review-prompt.md"
KEY_ENV = "SEEKY_DRAFT_API_KEY"
URL_ENV = "SEEKY_DRAFT_BASE_URL"
MAX_WORKERS = 16  # the drafting endpoint's vLLM MAX_SEQS; more requests only queue


def _common(parser: argparse.ArgumentParser) -> None:
    parser.add_argument("--judgment-set", required=True, type=Path, help="published set to pool against, e.g. bench/qrels/sdc/sdc-v1")
    parser.add_argument("--split", choices=("dev", "test"), default="dev")
    parser.add_argument("--corpus", required=True, type=Path, help="generated SDC tree with manifest.json, corpus.jsonl, passages.jsonl")
    parser.add_argument("--run", action="append", default=[], metavar="SYSTEM_ID[:RUN_ID]=PATH", help="TREC run; repeat per system")
    parser.add_argument("--depth", type=int, default=20)
    parser.add_argument("--output", required=True, type=Path)


def _draft_args(parser: argparse.ArgumentParser) -> None:
    parser.add_argument("--new-set-id", required=True, help="judgment_set_id of the drafts, e.g. sdc-v2")
    parser.add_argument("--drafted-by", required=True, help="llm:<model-id>@<immutable-revision>")
    parser.add_argument("--model", required=True, help="model name the endpoint expects (may be an alias)")
    parser.add_argument("--brief", type=Path, default=DEFAULT_BRIEF)


def _prepare(args):
    manifest = json.loads((args.judgment_set / "judgment-set.json").read_text(encoding="utf-8"))
    observed = corpus_hash(args.corpus)
    if observed not in manifest["compatible_corpus_hashes"]:
        raise DraftError(f"corpus hash {observed[:12]}... is not compatible with {manifest['judgment_set_id']}")
    queries = {row["_id"]: row for row in load_jsonl(args.judgment_set / f"queries.{args.split}.jsonl")}
    judged = load_judged(args.judgment_set / f"qrels.{args.split}.documents.jsonl")
    runs = [parse_run_spec(item) for item in args.run]
    if args.split == "test":
        panel = set(manifest["test_pool_system_ids"])
        outside = sorted({run.system_id for run in runs} - panel)
        if outside:
            raise DraftError(f"test pooling is limited to the predeclared panel {sorted(panel)}; got {outside}")
    pool = build_pool(runs, args.depth, observed, judged, set(queries))
    run_files = [
        {
            "system_id": run.system_id,
            "run_id": run.run_id,
            "file": run.path.name,
            "sha256": hashlib.sha256(run.path.read_bytes()).hexdigest(),
        }
        for run in runs
    ]
    return manifest, queries, pool, run_files


def _context(args, queries, pool) -> DraftContext:
    check_drafted_by(args.drafted_by, args.model)
    brief = load_brief(args.brief)
    documents = load_documents(args.corpus, {doc for _, doc in pool.targets})
    client = None
    if getattr(args, "needs_client", False):
        key = os.environ.get(KEY_ENV)
        url = args.base_url or os.environ.get(URL_ENV)
        if not key or not url:
            raise DraftError(f"set {KEY_ENV} and --base-url (or {URL_ENV}); the key is never read from the command line")
        client = OpenAICompatibleClient(url, args.model, key, max_tokens=args.max_tokens, timeout=args.timeout)
    return DraftContext(brief, client, args.model, args.drafted_by, queries, documents)


def _review_args(parser: argparse.ArgumentParser) -> None:
    parser.add_argument("--judgment-set", required=True, type=Path, help="published set whose queries and split are used, e.g. bench/qrels/sdc/sdc-v1")
    parser.add_argument("--split", choices=("dev", "test"), default="dev")
    parser.add_argument("--pool", required=True, type=Path, help="pool draft directory holding qrels.draft.*.jsonl")
    parser.add_argument("--corpus", required=True, type=Path, help="generated SDC tree with manifest.json, corpus.jsonl, passages.jsonl")
    parser.add_argument("--output", required=True, type=Path, help="prompt-v1 log, e.g. bench/qrels/sdc/reviews/<set>.<reviewer>.prompt-v1.jsonl")
    parser.add_argument("--model", required=True, help="model name the endpoint expects (may be an alias)")
    parser.add_argument("--reviewed-by", required=True, help="llm:<model-id>@<YYYY-MM-DD>; must differ from the drafter's family")
    parser.add_argument("--base-url", help=f"OpenAI-compatible base URL ending in /v1 (or {URL_ENV})")
    parser.add_argument(
        "--workers",
        type=int,
        default=1,
        choices=range(1, REVIEW_MAX_WORKERS + 1),
        metavar=f"1..{REVIEW_MAX_WORKERS}",
        help="concurrent requests; the default is one review at a time",
    )
    parser.add_argument("--limit", type=int, help="review only the first N queries (trial run)")
    parser.add_argument("--prompt", type=Path, default=DEFAULT_REVIEW_PROMPT, help="committed review prompt (v1 only)")
    parser.add_argument("--cache", type=Path, help=f"resumable reply cache (default: <pool>/{REVIEW_CACHE})")
    parser.add_argument("--document-chars", type=int, default=6000, help="per-document text sent to the reviewer")
    parser.add_argument("--passage-chars", type=int, default=1200, help="per-passage text sent to the reviewer")
    parser.add_argument("--evidence-chars", type=int, default=160000, help="whole evidence block sent per query")
    parser.add_argument("--max-tokens", type=int, default=8192)
    parser.add_argument("--timeout", type=float, default=300.0)


def _review(args) -> int:
    """Review the pool's draft judgments with prompt v1; write the log, apply nothing."""

    check_reviewer(args.reviewed_by, args.model)
    manifest = json.loads((args.judgment_set / "judgment-set.json").read_text(encoding="utf-8"))
    observed = corpus_hash(args.corpus)
    if observed not in manifest["compatible_corpus_hashes"]:
        raise ReviewError(f"corpus hash {observed[:12]}... is not compatible with {manifest['judgment_set_id']}")
    queries = {row["_id"]: row for row in load_jsonl(args.judgment_set / f"queries.{args.split}.jsonl")}
    document_rows, passage_rows = load_draft_rows(args.pool)
    plan = plan_review(document_rows, passage_rows, queries)
    base_set_id = manifest["judgment_set_id"]
    set_id = plan.judgment_set_id or base_set_id
    decided = {
        "judgment_set_id": set_id,
        "base_set_id": base_set_id,
        "split": args.split,
        "reviewed_queries": 0,
        "missing_queries": 0,
        "already_decided_documents": plan.decided_documents,
        "already_decided_passages": plan.decided_passages,
        "complete": not plan.queries,
    }
    if not plan.queries:
        print(json.dumps(decided, sort_keys=True))
        return 0
    # ADR-0026: a model never verifies a record its own family drafted.
    check_self_review(args.reviewed_by, plan.drafted_by)
    key = os.environ.get(KEY_ENV)
    url = args.base_url or os.environ.get(URL_ENV)
    if not key or not url:
        raise ReviewError(f"set {KEY_ENV} and --base-url (or {URL_ENV}); the key is never read from the command line")
    documents, corpus_ids = load_review_documents(
        args.corpus, {document.document_id for query in plan.queries for document in query.documents}
    )
    limits = ReviewLimits(args.document_chars, args.passage_chars, args.evidence_chars)
    evidences = [
        build_evidence(
            query=queries[query.query_id],
            draft=query,
            documents=documents,
            corpus_ids=corpus_ids,
            set_id=set_id,
            base_set_id=base_set_id,
            split=args.split,
            limits=limits,
        )
        for query in plan.queries
    ]
    if args.limit is not None:
        if args.limit < 1:
            raise ReviewError("--limit must be 1 or higher")
        evidences = evidences[: args.limit]
    prompt = load_review_prompt(args.prompt)
    client = OpenAICompatibleClient(url, args.model, key, max_tokens=args.max_tokens, timeout=args.timeout)
    context = ReviewContext(prompt, client, args.model, args.reviewed_by, set_id, base_set_id, args.split)
    cache = args.cache or (args.pool / REVIEW_CACHE)
    stats = run_reviews(context, evidences, cache, workers=args.workers, progress=sys.stderr)
    print(json.dumps(stats, sort_keys=True), file=sys.stderr)
    summary = write_log(context, evidences, cache, args.output)
    summary.update(
        {
            "judgment_set_id": set_id,
            "base_set_id": base_set_id,
            "split": args.split,
            "already_decided_documents": plan.decided_documents,
            "already_decided_passages": plan.decided_passages,
            "queries_truncated_by_size": sum(1 for evidence in evidences if evidence.truncated),
        }
    )
    print(json.dumps({k: summary[k] for k in ("reviewed_queries", "missing_queries", "verdict_counts", "complete")}, sort_keys=True))
    return 0 if summary["complete"] else 3


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="pool-drafter", description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    plan = sub.add_parser("plan", help="count the pool and the pairs to draft (no network)")
    _common(plan)
    draft = sub.add_parser("draft", help="draft judgments for unjudged pooled pairs, then emit")
    _common(draft)
    _draft_args(draft)
    draft.add_argument("--base-url", help=f"OpenAI-compatible base URL ending in /v1 (or {URL_ENV})")
    draft.add_argument(
        "--workers",
        type=int,
        default=MAX_WORKERS,
        choices=range(1, MAX_WORKERS + 1),
        metavar=f"1..{MAX_WORKERS}",
        help="concurrent requests; the drafting vLLM serves at most 16 sequences (MAX_SEQS=16)",
    )
    draft.add_argument("--limit", type=int, help="draft only the first N pairs (trial run)")
    draft.add_argument("--max-tokens", type=int, default=4096)
    draft.add_argument("--timeout", type=float, default=180.0)
    emit_cmd = sub.add_parser("emit", help="rebuild the draft files from responses.jsonl (no network)")
    _common(emit_cmd)
    _draft_args(emit_cmd)
    review = sub.add_parser("review", help="verify the pool's draft judgments with prompt v1 and write the review log")
    _review_args(review)
    args = parser.parse_args(argv)

    try:
        if args.command == "review":
            return _review(args)
        _manifest, queries, pool, run_files = _prepare(args)
        if args.command == "plan":
            print(json.dumps(pool.summary(), indent=2, sort_keys=True))
            return 0
        args.needs_client = args.command == "draft"
        context = _context(args, queries, pool)
        if args.command == "draft":
            targets = pool.targets[: args.limit] if args.limit else pool.targets
            stats = run_drafts(context, targets, args.output, workers=args.workers)
            print(json.dumps(stats, sort_keys=True), file=sys.stderr)
        summary = emit(context, pool, pool.targets, args.output, args.new_set_id, run_files, args.split, args.depth)
        print(json.dumps({k: summary[k] for k in ("drafted_pairs", "missing_pairs", "grade_counts", "complete")}, sort_keys=True))
        return 0 if summary["complete"] else 3
    except (PoolError, DraftError, OSError, ValueError) as exc:
        print(f"pool-drafter: {exc}", file=sys.stderr)
        return 2
