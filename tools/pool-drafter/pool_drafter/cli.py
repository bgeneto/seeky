"""Command line: ``plan`` (offline), ``draft`` (calls the model), ``emit``."""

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

REPO_ROOT = Path(__file__).resolve().parents[3]
DEFAULT_BRIEF = REPO_ROOT / "docs" / "benchmarks" / "pool-judgment-brief.md"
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
    args = parser.parse_args(argv)

    try:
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
