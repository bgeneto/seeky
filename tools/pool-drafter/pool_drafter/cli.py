"""Command line: ``plan`` (offline), ``draft`` (calls the model), ``emit``,
``check-others`` (a model checks the rule for the pooled files that are not
synthetic), ``draft-questions`` (a model writes questions from
synthetic files),
``review`` (calls a different model to verify with the review prompt),
``review-questions`` (a model checks the questions of a desk draft), and
``adjudicate``/``apply-adjudication`` (the third model decides the review's
disputes and writes a new qrels directory)."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import sys
from dataclasses import replace
from pathlib import Path

from . import others, question_review
from .adjudicate import (
    MAX_WORKERS as ADJUDICATION_MAX_WORKERS,
    CACHE as ADJUDICATION_CACHE,
    ADJUDICATION_VERDICTS,
    AdjudicationContext,
    AdjudicationError,
    apply_adjudication,
    build_evidence as build_adjudication_evidence,
    cache_key as adjudication_cache_key,
    check_adjudicator,
    check_reviewed_by,
    check_self_adjudication,
    load_adjudication_prompt,
    load_adjudication_rows,
    load_cache as load_adjudication_cache,
    load_draft_reasons,
    merge_log_rows,
    plan_adjudication,
    run_adjudications,
    write_log as write_adjudication_log,
)
from .client import FatalClientError, OpenAICompatibleClient
from .draft import (
    ALL_SOURCES_HELP,
    ALL_SOURCES_NOTE,
    DraftContext,
    DraftError,
    LostJudgments,
    check_drafted_by,
    corpus_hash,
    emit,
    load_documents,
    load_jsonl,
    require_synthetic,
    require_unreviewed,
    run_drafts,
)
from .judge import load_brief
from .lists import FILE_CHARS, corpus_paths, excerpt_documents, hits_by_pair, pool_rows, read_lists
from .pool import PoolError, build_pool, parse_kinds, parse_run_spec
from .question_drafts import add_arguments as add_question_arguments, run as run_question_drafts
from .review import (
    CACHE as REVIEW_CACHE,
    MAX_WORKERS as REVIEW_MAX_WORKERS,
    ReviewContext,
    ReviewError,
    ReviewLimits,
    build_evidence,
    canonical_row,
    check_reviewer,
    check_self_review,
    load_draft_rows,
    load_review_documents,
    load_review_prompt,
    plan_review,
    run_reviews,
    with_copies,
    write_log,
)
from .sets import first_copies, hits_of_copies, load_set, write_pool_draft

REPO_ROOT = Path(__file__).resolve().parents[3]
DEFAULT_BRIEF = REPO_ROOT / "docs" / "benchmarks" / "pool-judgment-brief.md"
DEFAULT_REVIEW_PROMPT = REPO_ROOT / "docs" / "benchmarks" / "judgment-review-prompt.md"
KEY_ENV = "SEEKY_DRAFT_API_KEY"
URL_ENV = "SEEKY_DRAFT_BASE_URL"
MAX_WORKERS = 16  # the drafting endpoint's vLLM MAX_SEQS; more requests only queue


def _positive(text: str) -> int:
    number = int(text)
    if number < 1:
        raise argparse.ArgumentTypeError("must be 1 or higher")
    return number


def _set_args(parser: argparse.ArgumentParser) -> None:
    parser.add_argument("--judgment-set", required=True, type=Path, help="published or draft set, e.g. bench/qrels/sdc/sdc-v1")
    parser.add_argument("--split", choices=("dev", "test", "all"), default="dev")
    parser.add_argument("--kinds", type=parse_kinds, help="only queries of these kinds: conceptual,two_languages,code")
    parser.add_argument(
        "--lists", action="append", default=[], metavar="SYSTEM_ID[:RUN_ID]=PATH",
        help="lists of `seeky-bench blind`; repeat per system",
    )
    parser.add_argument(
        "--file-chars", type=_positive, default=FILE_CHARS,
        help="with --lists, the most characters of one file in a request; a longer file is sent in part",
    )


def _common(parser: argparse.ArgumentParser) -> None:
    _set_args(parser)
    parser.add_argument("--corpus", required=True, type=Path, help="generated SDC tree with manifest.json, corpus.jsonl, passages.jsonl")
    parser.add_argument("--run", action="append", default=[], metavar="SYSTEM_ID[:RUN_ID]=PATH", help="TREC run; repeat per system")
    parser.add_argument("--depth", type=int, default=20)
    parser.add_argument("--output", required=True, type=Path)


def _draft_args(parser: argparse.ArgumentParser) -> None:
    parser.add_argument("--new-set-id", required=True, help="judgment_set_id of the drafts, e.g. sdc-v2")
    parser.add_argument("--drafted-by", required=True, help="llm:<model-id>@<immutable-revision>")
    parser.add_argument("--model", required=True, help="model name the endpoint expects (may be an alias)")
    parser.add_argument("--brief", type=Path, default=DEFAULT_BRIEF)


def _read_lists(specs: list[str], corpus: Path, queries: dict[str, dict]):
    """(spec, lists) for each ``--lists``."""

    parsed = [parse_run_spec(item, "--lists") for item in specs]
    # A file of lists has no tag of its own, so the system names the run.
    parsed = [replace(spec, run_id=spec.run_id or spec.system_id) for spec in parsed]
    paths = corpus_paths(corpus) if parsed else {}
    return [(spec, read_lists(spec.path, paths, queries)) for spec in parsed]


def _prepare(args):
    judgment_set = load_set(args.judgment_set, args.split, args.kinds)
    manifest = judgment_set.manifest
    observed = corpus_hash(args.corpus)
    if observed not in manifest["compatible_corpus_hashes"]:
        raise DraftError(f"corpus hash {observed[:12]}... is not compatible with {manifest['judgment_set_id']}")
    judged = judgment_set.judged()
    runs = [parse_run_spec(item) for item in args.run]
    lists = _read_lists(args.lists, args.corpus, judgment_set.queries)
    specs = runs + [spec for spec, _ in lists]
    if "test" in judgment_set.splits:
        panel = set(manifest["test_pool_system_ids"])
        outside = sorted({spec.system_id for spec in specs} - panel)
        if outside:
            raise DraftError(f"test pooling is limited to the predeclared panel {sorted(panel)}; got {outside}")
    listed = [(spec, pool_rows(spec, read, args.depth, observed)) for spec, read in lists]
    pool = build_pool(runs, args.depth, observed, judged, judgment_set.run_ids, set(judgment_set.scope), listed)
    run_files = [
        {
            "system_id": spec.system_id,
            "run_id": spec.run_id,
            "file": spec.path.name,
            "sha256": hashlib.sha256(spec.path.read_bytes()).hexdigest(),
        }
        for spec in specs
    ]
    hits = hits_by_pair([read for _, read in lists])
    return judgment_set, pool, run_files, hits


def _drafting_client(args) -> OpenAICompatibleClient:
    key = os.environ.get(KEY_ENV)
    url = args.base_url or os.environ.get(URL_ENV)
    if not key or not url:
        raise DraftError(f"set {KEY_ENV} and --base-url (or {URL_ENV}); the key is never read from the command line")
    return OpenAICompatibleClient(url, args.model, key, max_tokens=args.max_tokens, timeout=args.timeout)


def _context(args, judgment_set, pool, hits, drafted_by: str, client) -> DraftContext:
    """What a request shows: the brief, one copy of each family, and the parts of a long file."""

    brief = load_brief(args.brief)
    documents = load_documents(args.corpus, {doc for _, doc in pool.targets})
    context = DraftContext(brief, client, args.model, drafted_by, judgment_set.scope, documents)
    if judgment_set.one_copy_per_family:
        context.first = first_copies(pool.targets, {name: item.metadata for name, item in documents.items()})
        hits = hits_of_copies(hits, context.first)
    if args.lists:
        context.excerpts = excerpt_documents(
            pool.targets, documents, hits, args.file_chars, ReviewLimits().passage_chars
        )
    return context


def _check_others(args, judgment_set, pool, hits) -> int:
    """Ask a model about each pooled file that is not synthetic."""

    check_drafted_by(args.checked_by, args.model, "--checked-by")
    if args.all_sources:
        print(ALL_SOURCES_NOTE, file=sys.stderr)
        client = _drafting_client(args)
    else:
        url = others.require_this_computer(args.base_url or os.environ.get(URL_ENV))
        # A local server takes any key, and that of a hosted model must not reach it.
        client = OpenAICompatibleClient(
            url, args.model, "local", max_tokens=16, timeout=args.timeout, disable_reasoning=True, direct=True
        )
    others.require_invented_targets(judgment_set, args.corpus)
    context = _context(args, judgment_set, pool, hits, "", client)
    pairs = others.of_other_sources(context, pool.targets)
    if args.questions:
        chosen = others.first_questions(judgment_set.scope, args.questions)
        pairs = [pair for pair in pairs if pair[0] in chosen]
    grades = others.run_checks(context, args.checked_by, pairs, args.output, args.workers)
    missing = len(pairs) - len(grades)
    print(json.dumps({"pairs": len(pairs), "missing_pairs": missing, "complete": not missing}, sort_keys=True))
    if missing:
        return 3
    others.write_results(context, args.checked_by, grades, args.output)
    return 0


def _review_args(parser: argparse.ArgumentParser) -> None:
    _set_args(parser)
    parser.add_argument("--pool", required=True, type=Path, help="pool draft directory holding qrels.draft.*.jsonl")
    parser.add_argument("--corpus", required=True, type=Path, help="generated SDC tree with manifest.json, corpus.jsonl, passages.jsonl")
    parser.add_argument("--output", required=True, type=Path, help="review log, e.g. bench/qrels/sdc/reviews/<set>.<reviewer>.prompt-v2.jsonl")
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
    parser.add_argument("--prompt", type=Path, default=DEFAULT_REVIEW_PROMPT, help="committed review prompt")
    parser.add_argument("--all-sources", action="store_true", help=ALL_SOURCES_HELP)
    parser.add_argument("--cache", type=Path, help=f"resumable reply cache (default: <pool>/{REVIEW_CACHE})")
    parser.add_argument("--document-chars", type=int, default=6000, help="per-document text sent to the reviewer")
    parser.add_argument("--passage-chars", type=int, default=1200, help="per-passage text sent to the reviewer")
    parser.add_argument("--evidence-chars", type=int, default=160000, help="whole evidence block sent per query")
    parser.add_argument("--max-tokens", type=int, default=8192)
    parser.add_argument("--timeout", type=float, default=300.0)
    parser.add_argument(
        "--rubric-note",
        type=Path,
        help="text file whose non-empty lines are sent as set_rubric: a set-specific reading of the "
        "SPEC-0004 rubric that a plan decision fixed; by default nothing is sent",
    )
    parser.add_argument(
        "--disable-reasoning",
        action="store_true",
        help='send reasoning_effort "none"; by default no reasoning parameter is sent and the endpoint reasons as it would',
    )


def _rubric_note(path: Path | None) -> tuple[str, ...]:
    """The --rubric-note lines, or nothing; an empty or unreadable note is an error."""

    if path is None:
        return ()
    try:
        lines = tuple(line.strip() for line in path.read_text(encoding="utf-8").splitlines() if line.strip())
    except OSError as exc:
        raise ReviewError(f"cannot read --rubric-note {path}: {exc}") from exc
    if not lines:
        raise ReviewError(f"--rubric-note {path} is empty")
    return lines


def _review(args) -> int:
    """Review the pool's draft judgments with the review prompt; write the log, apply nothing."""

    check_reviewer(args.reviewed_by, args.model)
    judgment_set = load_set(args.judgment_set, args.split, args.kinds)
    manifest = judgment_set.manifest
    observed = corpus_hash(args.corpus)
    if observed not in manifest["compatible_corpus_hashes"]:
        raise ReviewError(f"corpus hash {observed[:12]}... is not compatible with {manifest['judgment_set_id']}")
    queries = judgment_set.scope
    # A pool can hold more of the set than this review asks for.
    left_out = set(judgment_set.queries) - set(queries)
    document_rows, passage_rows = (
        [row for row in rows if row.get("query_id") not in left_out] for rows in load_draft_rows(args.pool)
    )
    first, files = {}, {}
    if judgment_set.one_copy_per_family:
        # The reviewer sees one copy of each file; the log says the same of every copy.
        files, _ = load_review_documents(args.corpus, {row["document_id"] for row in document_rows})
        first = first_copies(
            [(row["query_id"], row["document_id"]) for row in document_rows],
            {name: item.metadata for name, item in files.items()},
        )
        copies = {pair for pair, asked in first.items() if pair[1] != asked}
        document_rows, passage_rows = (
            [row for row in rows if (row["query_id"], row["document_id"]) not in copies]
            for rows in (document_rows, passage_rows)
        )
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
    hits = hits_by_pair([read for _, read in _read_lists(args.lists, args.corpus, judgment_set.queries)])
    hits = hits_of_copies(hits, first)
    prompt = load_review_prompt(args.prompt)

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
            rubric_note=_rubric_note(args.rubric_note),
            hits={d.document_id: hits.get((query.query_id, d.document_id), []) for d in query.documents}
            if args.lists
            else None,
            file_chars=args.file_chars,
            prompt_version=prompt.version,
        )
        for query in plan.queries
    ]
    if args.limit is not None:
        if args.limit < 1:
            raise ReviewError("--limit must be 1 or higher")
        evidences = evidences[: args.limit]
    require_synthetic(
        [documents[name].metadata for name in sorted({d for e in evidences for d in e.draft_documents})],
        args.all_sources,
    )
    client = OpenAICompatibleClient(
        url, args.model, key, max_tokens=args.max_tokens, timeout=args.timeout, disable_reasoning=args.disable_reasoning
    )
    context = ReviewContext(prompt, client, args.model, args.reviewed_by, set_id, base_set_id, args.split)
    cache = args.cache or (args.pool / REVIEW_CACHE)
    stats = run_reviews(context, evidences, cache, workers=args.workers, progress=sys.stderr)
    print(json.dumps(stats, sort_keys=True), file=sys.stderr)
    summary = write_log(
        context, evidences, cache, args.output, canonical=lambda row: with_copies(canonical_row(row), first, files)
    )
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


def _adjudication_args(parser: argparse.ArgumentParser) -> None:
    parser.add_argument("--judgment-set", required=True, type=Path, help="published set whose queries and split are used, e.g. bench/qrels/sdc/sdc-v1")
    parser.add_argument("--split", choices=("dev", "test"), default="dev")
    parser.add_argument("--pool", required=True, type=Path, help="post-apply pool/draft directory holding qrels.draft.*.jsonl")
    parser.add_argument("--review-log", required=True, type=Path, help="the applied prompt-v1 log, e.g. bench/qrels/sdc/reviews/<set>.<reviewer>.prompt-v1.jsonl")
    parser.add_argument(
        "--rejects",
        type=Path,
        default=None,
        help="the reject rows kept out of apply-review (sdc_v2 filter-review --rejects); "
        "each pooled document then gets a third-family grade instead of a dropped query",
    )
    parser.add_argument("--corpus", required=True, type=Path, help="generated SDC tree with manifest.json, corpus.jsonl, passages.jsonl")
    parser.add_argument("--output", required=True, type=Path, help="adjudication log, e.g. bench/qrels/sdc/reviews/<set>.adjudication-v1.jsonl")
    parser.add_argument("--model", default="google_ai/gemini-4-neon", help="model name the endpoint expects (may be an alias)")
    parser.add_argument("--adjudicated-by", required=True, help="llm:<model-id>@<YYYY-MM-DD>; outside the Thinking Machines and DeepSeek families")
    parser.add_argument("--reviewed-by", help="the v1 reviewer identity, recorded as the second participant when it is given")
    parser.add_argument("--base-url", help=f"OpenAI-compatible base URL ending in /v1 (or {URL_ENV})")
    parser.add_argument(
        "--workers",
        type=int,
        default=1,
        choices=range(1, ADJUDICATION_MAX_WORKERS + 1),
        metavar=f"1..{ADJUDICATION_MAX_WORKERS}",
        help="concurrent requests; the default is one dispute at a time",
    )
    parser.add_argument("--limit", type=int, help="adjudicate only the first N disputed pairs (trial run)")
    parser.add_argument("--all-sources", action="store_true", help=ALL_SOURCES_HELP)
    parser.add_argument("--cache", type=Path, help=f"resumable reply cache (default: <pool>/{ADJUDICATION_CACHE})")
    parser.add_argument("--document-chars", type=int, default=6000, help="document text sent to the adjudicator")
    parser.add_argument("--passage-chars", type=int, default=1200, help="per-passage text sent to the adjudicator")
    parser.add_argument("--max-tokens", type=int, default=2048)
    parser.add_argument("--timeout", type=float, default=300.0)
    parser.add_argument(
        "--rubric-note",
        type=Path,
        help="text file whose non-empty lines are sent as set_rubric: a set-specific reading of the "
        "SPEC-0004 rubric that a plan decision fixed; by default nothing is sent",
    )
    parser.add_argument(
        "--no-json-mode",
        dest="json_mode",
        action="store_false",
        help="do not send response_format=json_object; for vLLM/xgrammar endpoints whose "
             "constrained decoding fails ('Failed to advance FSM'). Replies are still parsed "
             "and validated, and a malformed one is re-asked",
    )
    parser.add_argument(
        "--retry-unjudgeable",
        action="store_true",
        help="re-ask pairs the third family found unjudgeable, with the document's "
             "relative path in the evidence (a filename_partial query needs it)",
    )
    parser.add_argument(
        "--require-evidence",
        action="store_true",
        help="re-ask adjudicated grade 2/3 pairs that lack a positive pooled passage, "
             "asking for evidence_passage_ids (the prompt-v1 schema gap)",
    )


def _adjudicate(args) -> int:
    """Decide the prompt-v1 review's disputes with a third model; apply nothing."""

    check_adjudicator(args.adjudicated_by, args.model)
    manifest = json.loads((args.judgment_set / "judgment-set.json").read_text(encoding="utf-8"))
    observed = corpus_hash(args.corpus)
    if observed not in manifest["compatible_corpus_hashes"]:
        raise AdjudicationError(f"corpus hash {observed[:12]}... is not compatible with {manifest['judgment_set_id']}")
    queries = {row["_id"]: row for row in load_jsonl(args.judgment_set / f"queries.{args.split}.jsonl")}
    document_rows, passage_rows = load_draft_rows(args.pool)
    plan = plan_adjudication(
        document_rows,
        passage_rows,
        load_jsonl(args.review_log),
        queries,
        load_draft_reasons(args.pool),
        tuple(load_jsonl(args.rejects)) if args.rejects is not None else (),
    )
    base_set_id = manifest["judgment_set_id"]
    set_id = plan.set_id or base_set_id
    summary = {
        "judgment_set_id": set_id,
        "base_set_id": base_set_id,
        "split": args.split,
        "disputed_pairs": len(plan.disputes),
        "changed_grade_pairs": sum(1 for dispute in plan.disputes if dispute.kind == "changed_grade"),
        "needs_adjudication_pairs": sum(1 for dispute in plan.disputes if dispute.kind == "needs_adjudication"),
        "already_decided_documents": plan.decided_documents,
        "skipped_verdicts": plan.skipped_verdicts,
        "already_handled_by": list(plan.drafted_by),
        "adjudicated_pairs": 0,
        "missing_pairs": 0,
        "complete": not plan.disputes,
    }
    if not plan.disputes:
        print(json.dumps(summary, sort_keys=True))
        return 0
    # ADR-0026: the adjudicator never decides a record its own family already handled.
    check_self_adjudication(args.adjudicated_by, plan.drafted_by)
    key = os.environ.get(KEY_ENV)
    url = args.base_url or os.environ.get(URL_ENV)
    if not key or not url:
        raise AdjudicationError(f"set {KEY_ENV} and --base-url (or {URL_ENV}); the key is never read from the command line")
    documents, _ = load_review_documents(
        args.corpus, {dispute.document_id for dispute in plan.disputes}
    )
    limits = ReviewLimits(args.document_chars, args.passage_chars)
    evidences = [
        build_adjudication_evidence(
            dispute=dispute,
            query=queries[dispute.query_id],
            document=documents[dispute.document_id],
            passage_rows=[row for row in passage_rows if row.get("query_id") == dispute.query_id and row.get("document_id") == dispute.document_id],
            set_id=set_id,
            base_set_id=base_set_id,
            split=args.split,
            limits=limits,
            rubric_note=_rubric_note(args.rubric_note),
        )
        for dispute in plan.disputes
    ]
    if args.limit is not None:
        if args.limit < 1:
            raise AdjudicationError("--limit must be 1 or higher")
        evidences = evidences[: args.limit]
    # The later passes of this command ask about these documents again, and no others.
    require_synthetic(
        [documents[name].metadata for name in sorted({e.dispute.document_id for e in evidences})],
        args.all_sources,
    )
    client = OpenAICompatibleClient(url, args.model, key, max_tokens=args.max_tokens, timeout=args.timeout, json_mode=args.json_mode)
    context = AdjudicationContext(
        load_adjudication_prompt(), client, args.model, args.adjudicated_by, set_id, base_set_id, args.split
    )
    cache = args.cache or (args.pool / ADJUDICATION_CACHE)
    stats = run_adjudications(context, evidences, cache, workers=args.workers, progress=sys.stderr)
    print(json.dumps(stats, sort_keys=True), file=sys.stderr)
    written = write_adjudication_log(context, evidences, cache, args.output)
    retry = None
    if args.retry_unjudgeable and written["unjudgeable_pairs"]:
        # The third family said the evidence was insufficient. A
        # filename_partial query names the file, so re-ask only those pairs
        # with the document's relative path added; everything else is reused.
        wanted = {tuple(item.split("/", 1)) for item in written["unjudgeable_pairs"]}
        retry_evidences = [
            build_adjudication_evidence(
                dispute=dispute,
                query=queries[dispute.query_id],
                document=documents[dispute.document_id],
                passage_rows=[
                    row for row in passage_rows
                    if row.get("query_id") == dispute.query_id
                    and row.get("document_id") == dispute.document_id
                ],
                set_id=set_id,
                base_set_id=base_set_id,
                split=args.split,
                limits=limits,
                include_filename=True,
                rubric_note=_rubric_note(args.rubric_note),
            )
            for dispute in plan.disputes
            if (dispute.query_id, dispute.document_id) in wanted
        ]
        retry_cache = cache.with_name(cache.name.replace(".jsonl", ".retry.jsonl"))
        run_adjudications(
            context, retry_evidences, retry_cache, workers=args.workers, progress=sys.stderr
        )
        retry_map = load_adjudication_cache(retry_cache)
        decisions = {}
        for evidence in retry_evidences:
            entry = retry_map.get(adjudication_cache_key(context, evidence))
            if entry is not None and "adjudication" in entry:
                pair = (evidence.dispute.query_id, evidence.dispute.document_id)
                decisions[pair] = entry["adjudication"]
        retry = merge_log_rows(args.output, decisions)
        merged = load_adjudication_rows(args.output)
        counts = {verdict: 0 for verdict in ADJUDICATION_VERDICTS}
        for row in merged:
            counts[row["verdict"]] += 1
        written.update(
            {
                "adjudicated_pairs": len(merged),
                "verdict_counts": counts,
                "unjudgeable_pairs": [
                    row["query_id"] + "/" + row["document_id"]
                    for row in merged
                    if row["verdict"] == "unjudgeable"
                ],
            }
        )
        written["complete"] = not written["missing_pairs"] and not written["unjudgeable_pairs"]
    if args.require_evidence:
        # The v1 prompt demanded evidence for a grade 2/3 but its output shape
        # had no field for it. Re-ask only the pairs whose pooled passages are
        # all zero, so the adjudicator can name the passages it read (D-0133).
        rows = load_adjudication_rows(args.output)
        by_pair = {(row["query_id"], row["document_id"]): row for row in rows}
        positive_documents = {
            (row.get("query_id"), row.get("document_id"))
            for row in passage_rows
            if row["grade"] >= 1
        }
        wanted = [
            (evidence.dispute.query_id, evidence.dispute.document_id)
            for evidence in evidences
            if (
                (row := by_pair.get((evidence.dispute.query_id, evidence.dispute.document_id))) is not None
                and row["verdict"] == "adjudicated"
                and (row["adjudicated_grade"] or 0) >= 2
                and (evidence.dispute.query_id, evidence.dispute.document_id) not in positive_documents
                and not row.get("evidence_passage_ids")
            )
        ]
        if wanted:
            wanted_set = set(wanted)
            evidence_evidences = [
                build_adjudication_evidence(
                    dispute=dispute,
                    query=queries[dispute.query_id],
                    document=documents[dispute.document_id],
                    passage_rows=[
                        row for row in passage_rows
                        if row.get("query_id") == dispute.query_id
                        and row.get("document_id") == dispute.document_id
                    ],
                    set_id=set_id,
                    base_set_id=base_set_id,
                    split=args.split,
                    limits=limits,
                    require_evidence=True,
                    rubric_note=_rubric_note(args.rubric_note),
                )
                for dispute in plan.disputes
                if (dispute.query_id, dispute.document_id) in wanted_set
            ]
            evidence_cache = cache.with_name(cache.name.replace(".jsonl", ".evidence.jsonl"))
            run_adjudications(
                context, evidence_evidences, evidence_cache, workers=args.workers, progress=sys.stderr
            )
            evidence_map = load_adjudication_cache(evidence_cache)
            decisions = {}
            for evidence in evidence_evidences:
                entry = evidence_map.get(adjudication_cache_key(context, evidence))
                if entry is not None and "adjudication" in entry:
                    pair = (evidence.dispute.query_id, evidence.dispute.document_id)
                    decisions[pair] = entry["adjudication"]
            merge_log_rows(args.output, decisions)
            merged = load_adjudication_rows(args.output)
            counts = {verdict: 0 for verdict in ADJUDICATION_VERDICTS}
            for row in merged:
                counts[row["verdict"]] += 1
            written.update(
                {
                    "adjudicated_pairs": len(merged),
                    "verdict_counts": counts,
                    "unjudgeable_pairs": [
                        row["query_id"] + "/" + row["document_id"]
                        for row in merged
                        if row["verdict"] == "unjudgeable"
                    ],
                }
            )
    summary.update(
        {
            "adjudicated_pairs": written["adjudicated_pairs"],
            "missing_pairs": written["missing_pairs"],
            "unjudgeable_pairs": written["unjudgeable_pairs"],
            "verdict_counts": written["verdict_counts"],
            "complete": written["complete"],
            "prompt_version": written["prompt_version"],
            "prompt_sha256": written["prompt_sha256"],
            "system_fingerprints": written["system_fingerprints"],
        }
    )
    if retry is not None:
        summary["retry_unjudgeable"] = retry
    print(
        json.dumps(
            {k: summary[k] for k in (
                "adjudicated_pairs", "missing_pairs", "verdict_counts", "complete",
                "changed_grade_pairs", "needs_adjudication_pairs", "prompt_version",
                "prompt_sha256", "system_fingerprints",
            )},
            sort_keys=True,
        )
    )
    return 0 if summary["complete"] else 3


def _apply_adjudication_args(parser: argparse.ArgumentParser) -> None:
    parser.add_argument("--pool", required=True, type=Path, help="post-apply pool/draft directory the adjudication was made for (read-only)")
    parser.add_argument("--adjudication", required=True, type=Path, help="adjudication-v1 log to apply")
    parser.add_argument("--output", required=True, type=Path, help="new, empty directory for the adjudicated qrels")
    parser.add_argument("--adjudicated-by", required=True, help="the llm:<model-id>@<YYYY-MM-DD> that wrote the log")
    parser.add_argument("--reviewed-by", help="the v1 reviewer identity: with it the record is state=adjudicated, without it state=verified")
    parser.add_argument(
        "--exclude-queries",
        type=Path,
        default=None,
        metavar="JSONL",
        help="recorded dev-query exclusions ({query_id, reason}); their log rows are skipped because the filtered pool omits them",
    )


def _apply_adjudication(args) -> int:
    check_adjudicator(args.adjudicated_by)
    if args.reviewed_by:
        check_reviewed_by(args.reviewed_by)
    summary = apply_adjudication(
        args.pool,
        args.adjudication,
        args.output,
        args.adjudicated_by,
        args.reviewed_by,
        args.exclude_queries,
    )
    print(
        json.dumps(
            {k: summary[k] for k in ("applied_pairs", "complete", "state_counts")},
            sort_keys=True,
        )
    )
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
    draft.add_argument("--all-sources", action="store_true", help=ALL_SOURCES_HELP)
    emit_cmd = sub.add_parser("emit", help="rebuild the draft files from responses.jsonl (no network)")
    _common(emit_cmd)
    _draft_args(emit_cmd)
    check = sub.add_parser(
        "check-others", help="a model checks the rule for the pooled files that are not synthetic"
    )
    _common(check)
    check.add_argument("--model", required=True, help="model name the server expects")
    check.add_argument("--checked-by", required=True, help="llm:<model-id>@<revision>")
    check.add_argument("--brief", type=Path, default=DEFAULT_BRIEF)
    check.add_argument("--base-url", help=f"URL of the server, ending in /v1 (or {URL_ENV}); on this computer without --all-sources")
    check.add_argument("--all-sources", action="store_true", help="let a hosted model check, after a decision of the maintainer for this corpus")
    check.add_argument("--max-tokens", type=int, default=4096, help="with --all-sources, the longest reply")
    check.add_argument(
        "--workers",
        type=int,
        default=1,
        choices=range(1, MAX_WORKERS + 1),
        metavar=f"1..{MAX_WORKERS}",
        help="concurrent requests",
    )
    check.add_argument("--questions", type=_positive, help="only the first N questions of each kind and split, by ID")
    check.add_argument("--timeout", type=float, default=180.0)
    for writer in (draft, emit_cmd):
        writer.add_argument(
            "--others-checked",
            type=Path,
            metavar="FOLDER",
            help="output of check-others: the pooled files that are not synthetic get grade 0 and are not sent",
        )
        writer.add_argument(
            "--partial",
            action="store_true",
            help="write the judgments that there are when replies are missing, also when the output loses some; "
            "by default emit then writes nothing, and draft only writes when no judgment is lost",
        )
    questions = sub.add_parser("draft-questions", help="a model writes the questions that no rule can make")
    add_question_arguments(questions)
    review = sub.add_parser("review", help="verify the pool's draft judgments with the review prompt and write the review log")
    _review_args(review)
    question_review.add_arguments(
        sub.add_parser("review-questions", help="check the questions of a desk draft with a model and write the log")
    )
    adjudicate = sub.add_parser(
        "adjudicate",
        help="decide the review's changed grades and needs_adjudication queries with a third model",
    )
    _adjudication_args(adjudicate)
    apply_adjudication_cmd = sub.add_parser(
        "apply-adjudication",
        help="write a new qrels directory with the adjudicated grades (no network, never in place)",
    )
    _apply_adjudication_args(apply_adjudication_cmd)
    args = parser.parse_args(argv)

    try:
        if args.command == "review":
            return _review(args)
        if args.command == "review-questions":
            url = args.base_url or os.environ.get(URL_ENV)
            return question_review.command(args, os.environ.get(KEY_ENV), url, OpenAICompatibleClient)
        if args.command == "adjudicate":
            return _adjudicate(args)
        if args.command == "apply-adjudication":
            return _apply_adjudication(args)
        if args.command == "draft-questions":
            return run_question_drafts(args, os.environ.get(KEY_ENV), args.base_url or os.environ.get(URL_ENV))
        judgment_set, pool, run_files, hits = _prepare(args)
        if args.command == "plan":
            print(json.dumps(pool.summary(), indent=2, sort_keys=True))
            return 0
        if judgment_set.one_copy_per_family and args.output.resolve() == judgment_set.root.resolve():
            raise DraftError("--output must not be the judgment set itself")
        if args.command == "check-others":
            return _check_others(args, judgment_set, pool, hits)
        check_drafted_by(args.drafted_by, args.model)
        client = _drafting_client(args) if args.command == "draft" else None
        context = _context(args, judgment_set, pool, hits, args.drafted_by, client)
        require_unreviewed(args.output, judgment_set.queries if judgment_set.one_copy_per_family else None)
        ruled = None
        if args.others_checked is not None:
            ruled = others.checked_zeros(context, pool.targets, args.others_checked)
        if args.command == "draft":
            asked = [
                pair for pair in pool.targets if context.asked(*pair) == pair[1] and pair not in (ruled or {})
            ]
            targets = asked[: args.limit] if args.limit else asked
            require_synthetic(
                [context.documents[name].metadata for name in sorted({doc for _, doc in targets})],
                args.all_sources,
            )
            stats = run_drafts(context, targets, args.output, workers=args.workers)
            print(json.dumps(stats, sort_keys=True), file=sys.stderr)
        # A draft run has just asked for the replies: it keeps what came, if that loses nothing.
        summary = emit(
            context, pool, pool.targets, args.output, args.new_set_id, run_files, args.split, args.depth,
            partial=args.partial, add_only=args.command == "draft", ruled=ruled,
        )
        if judgment_set.one_copy_per_family:
            write_pool_draft(judgment_set, {row.query_id for row in pool.rows}, args.output)
        print(json.dumps({k: summary[k] for k in ("drafted_pairs", "missing_pairs", "grade_counts", "complete")}, sort_keys=True))
        return 0 if summary["complete"] else 3
    except FatalClientError as exc:
        # Auth or payment refused the run itself; one clean line, no traceback.
        print(f"pool-drafter: {exc}", file=sys.stderr)
        return 2
    except LostJudgments as exc:
        # An incomplete run, not a wrong one.
        print(f"pool-drafter: {exc}", file=sys.stderr)
        return 3
    except (PoolError, DraftError, OSError, ValueError) as exc:
        print(f"pool-drafter: {exc}", file=sys.stderr)
        return 2
