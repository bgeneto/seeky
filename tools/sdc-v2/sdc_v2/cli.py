"""Command line: ``assemble`` (build a draft set) and ``check`` (validate it).

Both commands are offline. ``assemble`` writes only the files it owns;
``check`` is read-only and prints the freeze/publish plan without running it.
"""

from __future__ import annotations

import argparse
import json
import os
import sys
from pathlib import Path

from . import TOOL_ID
from .assemble import DENSE_ONLY_SYSTEM_ID, Options, assemble
from .check import DEFAULT_GENERATOR, check, format_report as format_check
from .filter_review import FilterOptions, filter_review, format_report as format_filter
from .errors import INTERNAL_ERROR, AssemblyError
from .prepare import PrepareOptions, format_report as format_prepare, prepare_review


def _assemble_parser(sub: argparse._SubParsersAction) -> None:
    parser = sub.add_parser(
        "assemble", help="carry sdc-v1 over and add the reviewed pool as a draft set"
    )
    parser.add_argument("--v1", required=True, type=Path, help="published set, e.g. bench/qrels/sdc/sdc-v1")
    parser.add_argument(
        "--pool",
        required=True,
        type=Path,
        help="review-applied pool directory (pools.draft.jsonl plus the reviewed qrels)",
    )
    parser.add_argument(
        "--output",
        required=True,
        type=Path,
        help="draft set directory under bench/qrels/sdc/drafts/, e.g. bench/qrels/sdc/drafts/sdc-v2",
    )
    parser.add_argument("--set-id", default="sdc-v2", help="judgment_set_id of the new set")
    parser.add_argument(
        "--state",
        choices=("draft", "split_frozen"),
        default="draft",
        help="draft (default) or split_frozen, which inherits sdc-v1's frozen query hashes",
    )
    parser.add_argument("--split", choices=("dev", "test"), default="dev", help="split of the pool")
    parser.add_argument("--depth", type=int, default=20, help="pool depth bound (1..=20)")
    parser.add_argument(
        "--dense-only-system",
        default=DENSE_ONLY_SYSTEM_ID,
        help="system id added to test_pool_system_ids when the pool uses it (D-0104)",
    )
    parser.add_argument(
        "--published-preview",
        type=Path,
        default=None,
        metavar="DIR",
        help="also write the split-named files (pools.dev.jsonl, pools.test.jsonl, ...) for inspection",
    )
    parser.add_argument(
        "--exclude-queries",
        type=Path,
        default=None,
        metavar="JSONL",
        help="recorded dev-query exclusions ({query_id, reason}); they leave the set and are listed in the manifest",
    )
    parser.add_argument("--report", type=Path, default=None, help="write the JSON assembly report here")
    parser.add_argument(
        "--corpus",
        type=Path,
        default=None,
        help="optional generated SDC tree; cross-checks every carried target hash",
    )
    parser.add_argument("--dry-run", action="store_true", help="check everything, write nothing")
    parser.add_argument("--force", action="store_true", help="replace an output this tool owns")
    parser.set_defaults(command="assemble")


def _prepare_parser(sub: argparse._SubParsersAction) -> None:
    parser = sub.add_parser(
        "prepare-review",
        help="write the state-draft working set that qrels_drafter apply-review needs",
    )
    parser.add_argument("--v1", required=True, type=Path, help="published set, e.g. bench/qrels/sdc/sdc-v1")
    parser.add_argument(
        "--pool",
        required=True,
        type=Path,
        help="a fresh pool-drafter output directory (drafts only, no review applied)",
    )
    parser.add_argument(
        "--output",
        required=True,
        type=Path,
        help="working-set directory under bench/qrels/sdc/drafts/, e.g. .../drafts/sdc-v2-review",
    )
    parser.add_argument("--set-id", default="sdc-v2", help="judgment_set_id of the new set")
    parser.add_argument("--split", choices=("dev", "test"), default="dev", help="split of the pool")
    parser.add_argument("--depth", type=int, default=20, help="pool depth bound (1..=20)")
    parser.add_argument(
        "--dense-only-system",
        default=DENSE_ONLY_SYSTEM_ID,
        help="system id allowed in addition to sdc-v1's panel (D-0104)",
    )
    parser.add_argument("--corpus", type=Path, default=None, help="corpus tree named in the printed command")
    parser.add_argument("--review", type=Path, default=None, help="review log named in the printed command")
    parser.add_argument("--reviewer", default=None, help="reviewer named in the printed command")
    parser.add_argument("--report", type=Path, default=None, help="write the JSON report here")
    parser.add_argument("--dry-run", action="store_true", help="check everything, write nothing")
    parser.add_argument("--force", action="store_true", help="replace an output this tool owns")
    parser.add_argument("--json", action="store_true", help="print the report as JSON")
    parser.set_defaults(command="prepare-review")


def _filter_parser(sub: argparse._SubParsersAction) -> None:
    parser = sub.add_parser(
        "filter-review",
        help="drop unjustified review verdicts before apply-review (D-0116)",
    )
    parser.add_argument("--review", required=True, type=Path, help="prompt-v1 review log")
    parser.add_argument("--output", required=True, type=Path, help="filtered log to write")
    parser.add_argument(
        "--drop",
        action="append",
        choices=("accept", "fix_grades", "fix_query", "needs_adjudication", "reject"),
        default=None,
        help="verdict to drop (repeatable; default: reject)",
    )
    parser.add_argument("--report", type=Path, default=None, help="write the JSON filter report here")
    parser.add_argument(
        "--rejects",
        type=Path,
        default=None,
        help="write the dropped rows here for adjudication (never applied by apply-review)",
    )
    parser.add_argument("--force", action="store_true", help="replace an existing output")
    parser.set_defaults(command="filter-review")


def _check_parser(sub: argparse._SubParsersAction) -> None:
    parser = sub.add_parser(
        "check", help="run judgments validate and report the SPEC-0004 gates (read-only)"
    )
    parser.add_argument("--set", required=True, dest="set", type=Path, help="draft or frozen set")
    parser.add_argument("--corpus", type=Path, default=None, help="generated SDC tree (sdc-s)")
    parser.add_argument("--published", type=Path, default=None, help="output path named in the plan")
    parser.add_argument(
        "--no-validate",
        action="store_true",
        help="skip the generator subprocess and report the gates only",
    )
    parser.add_argument(
        "--sdc-generator",
        type=Path,
        default=DEFAULT_GENERATOR,
        help="directory that holds the sdc_generator package (PYTHONPATH)",
    )
    parser.add_argument("--python", default=sys.executable, help="interpreter for the generator")
    parser.add_argument("--json", action="store_true", help="print the report as JSON")
    parser.set_defaults(command="check")


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="sdc-v2", description=__doc__)
    parser.add_argument("--version", action="version", version=TOOL_ID)
    sub = parser.add_subparsers(dest="command", required=True)
    _assemble_parser(sub)
    _prepare_parser(sub)
    _check_parser(sub)
    _filter_parser(sub)
    return parser


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    try:
        if args.command == "prepare-review":
            report = prepare_review(
                PrepareOptions(
                    v1=Path(args.v1),
                    pool=Path(args.pool),
                    output=Path(args.output),
                    set_id=args.set_id,
                    split=args.split,
                    depth=args.depth,
                    dense_only=args.dense_only_system,
                    corpus=Path(args.corpus) if args.corpus is not None else None,
                    review=Path(args.review) if args.review is not None else None,
                    reviewer=args.reviewer,
                    force=args.force,
                    dry_run=args.dry_run,
                    report=args.report,
                )
            )
            if args.json:
                print(json.dumps(report, sort_keys=True, indent=2))
            else:
                print(format_prepare(report))
            return 0
        if args.command == "filter-review":
            options = FilterOptions(
                review=Path(args.review),
                output=Path(args.output),
                drop=tuple(args.drop) if args.drop else ("reject",),
                rejects=Path(args.rejects) if args.rejects is not None else None,
                report=args.report,
                force=args.force,
            )
            report = filter_review(options)
            print(format_filter(report))
            return 0
        if args.command == "assemble":
            options = Options(
                v1=Path(args.v1),
                pool=Path(args.pool),
                output=Path(args.output),
                set_id=args.set_id,
                state=args.state,
                split=args.split,
                depth=args.depth,
                dense_only=args.dense_only_system,
                force=args.force,
                dry_run=args.dry_run,
                published_preview=args.published_preview,
                report=args.report,
                exclude_queries=args.exclude_queries,
                corpus=args.corpus,
            )
            report = assemble(options)
            print(json.dumps(_summary(report), sort_keys=True))
            return 0
        report, code = check(
            Path(args.set),
            Path(args.corpus) if args.corpus is not None else None,
            python=args.python,
            generator=Path(args.sdc_generator),
            run_validator=not args.no_validate,
            published=Path(args.published) if args.published is not None else None,
        )
        if args.json:
            print(json.dumps(report, sort_keys=True, indent=2))
        else:
            print(format_check(report))
        return code
    except AssemblyError as error:
        print(error.as_json(), file=sys.stderr)
        return 2
    except Exception as exc:  # noqa: BLE001 - CLI boundary
        if os.environ.get("SDC_V2_DEBUG"):
            raise
        print(
            AssemblyError(INTERNAL_ERROR, f"{type(exc).__name__}: {exc}").as_json(),
            file=sys.stderr,
        )
        return 2


def _summary(report: dict) -> dict:
    return {
        "judgment_set_id": report["judgment_set_id"],
        "supersedes": report["supersedes"],
        "state": report["state"],
        "test_exposure": report["test_exposure"],
        "test_pool_system_ids": report["test_pool_system_ids"],
        "queries": report["queries"],
        "documents": report["totals"]["documents"],
        "passages": report["totals"]["passages"],
        "pool_rows": report["totals"]["pools"],
        "added": report["added"],
        "excluded_pool_rows": report["excluded_pool_rows"],
        "unjudged_pairs": report["pool"]["unjudged_pairs"],
        "unjudged_sample": report["pool"]["unjudged_sample"],
        "dry_run": report["dry_run"],
        "written": report["written"],
        "published_preview": report["published_preview"],
    }
