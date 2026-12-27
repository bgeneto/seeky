"""Command-line interface (SPEC-0004 section 4.1).

Only ``fetch`` may use the network; ``build``, ``verify``, ``stamp-mtimes``,
and every ``judgments`` command work offline.
"""

from __future__ import annotations

import argparse
import json
import os
import sys
from pathlib import Path

from .errors import INTERNAL_ERROR, SdcError
from .sources import fetch_sources

_REPO_ROOT = Path(__file__).resolve().parents[3]


def _repo_root(value: str | None) -> Path:
    if value is not None:
        return Path(value).resolve()
    return _REPO_ROOT


def _cmd_fetch(args: argparse.Namespace) -> int:
    fetched = fetch_sources(
        sources_dir=Path(args.sources),
        cache=Path(args.cache),
        repo_root=_repo_root(args.repo_root),
        source_set_ids=args.source_set or None,
        timeout=args.timeout,
    )
    print(f"fetched {len(fetched)} source item(s)")
    return 0


def _cmd_build(args: argparse.Namespace) -> int:
    from .build import build_corpus
    from .profiles import load_profile

    profile = load_profile(Path(args.profile))
    seed = args.seed or profile.default_seed
    manifest = build_corpus(
        profile_path=Path(args.profile),
        seed=seed,
        sources_dir=Path(args.sources),
        cache=Path(args.cache),
        output=Path(args.output),
        repo_root=_repo_root(args.repo_root),
        datasets_dir=None if args.datasets is None else Path(args.datasets),
    )
    print(manifest["corpus_hash"])
    return 0


def _cmd_verify(args: argparse.Namespace) -> int:
    from .verify import verify_corpus

    summary = verify_corpus(Path(args.output))
    print(summary["corpus_hash"])
    return 0


def _cmd_stamp_mtimes(args: argparse.Namespace) -> int:
    from .build import stamp_mtimes
    from .errors import IO_ERROR

    summary = stamp_mtimes(Path(args.output))
    print(json.dumps(summary, sort_keys=True, separators=(",", ":")))
    if summary["missing"]:
        count = len(summary["missing"])
        raise SdcError(
            IO_ERROR,
            f"{count} declared file(s) are missing; the others were stamped",
            file="corpus.jsonl",
        )
    return 0


def _cmd_judgments_validate(args: argparse.Namespace) -> int:
    from .judgments import validate_judgment_set

    summary = validate_judgment_set(
        Path(args.set),
        Path(args.corpus),
        allow_draft=args.allow_draft,
    )
    print(json.dumps(summary, sort_keys=True, separators=(",", ":")))
    return 0


def _cmd_judgments_freeze(args: argparse.Namespace) -> int:
    from .judgments import freeze_split

    summary = freeze_split(Path(args.draft), args.corpus)
    print(json.dumps(summary, sort_keys=True, separators=(",", ":")))
    return 0


def _cmd_judgments_trim(args: argparse.Namespace) -> int:
    from .judgments import trim

    summary = trim(Path(args.draft), per_kind=args.per_kind)
    print(json.dumps(summary, sort_keys=True, separators=(",", ":")))
    return 0


def _cmd_judgments_publish(args: argparse.Namespace) -> int:
    from .judgments import publish

    print(publish(Path(args.draft), Path(args.output), args.corpus))
    return 0


def _cmd_judgments_draft(args: argparse.Namespace) -> int:
    from .desk_draft import draft

    summary = draft(
        [Path(path) for path in args.questions],
        Path(args.corpus),
        args.set_id,
        Path(args.output),
        missing_drafted_by=args.missing_drafted_by,
        missing_prompt_sha256=args.missing_prompt_sha256,
    )
    print(json.dumps(summary, sort_keys=True, separators=(",", ":")))
    return 0


def _cmd_judgments_add_pool(args: argparse.Namespace) -> int:
    from .add_pool import add_pool

    summary = add_pool(Path(args.draft), Path(args.pool), Path(args.corpus))
    print(json.dumps(summary, sort_keys=True, separators=(",", ":")))
    return 0


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="sdc-generator")
    subparsers = parser.add_subparsers(dest="command", required=True)

    fetch = subparsers.add_parser("fetch", help="download pinned sources and licenses")
    fetch.add_argument("--sources", required=True)
    fetch.add_argument("--cache", required=True)
    fetch.add_argument("--repo-root", default=None)
    fetch.add_argument("--source-set", action="append", default=None)
    fetch.add_argument("--timeout", type=float, default=60.0)
    fetch.set_defaults(handler=_cmd_fetch)

    build = subparsers.add_parser("build", help="build a corpus profile")
    build.add_argument("--profile", required=True)
    build.add_argument("--seed", default=None)
    build.add_argument("--sources", required=True)
    build.add_argument("--cache", required=True)
    build.add_argument("--output", required=True)
    build.add_argument("--repo-root", default=None)
    build.add_argument(
        "--datasets",
        default=None,
        help="prepared datasets of a desk profile (default: <repo>/bench/datasets)",
    )
    build.set_defaults(handler=_cmd_build)

    verify = subparsers.add_parser("verify", help="verify a generated corpus")
    verify.add_argument("--output", required=True)
    verify.set_defaults(handler=_cmd_verify)

    stamp = subparsers.add_parser(
        "stamp-mtimes",
        help="restore each file's declared modified_at on an existing corpus tree",
    )
    stamp.add_argument("--output", required=True)
    stamp.set_defaults(handler=_cmd_stamp_mtimes)

    judgments = subparsers.add_parser(
        "judgments", help="validate, freeze, and publish relevance judgments"
    )
    judgment_subparsers = judgments.add_subparsers(
        dest="judgment_command", required=True
    )

    validate = judgment_subparsers.add_parser(
        "validate", help="validate a draft or frozen judgment set"
    )
    validate.add_argument("--set", required=True, dest="set")
    validate.add_argument("--corpus", required=True)
    validate.add_argument("--allow-draft", action="store_true")
    validate.set_defaults(handler=_cmd_judgments_validate)

    freeze = judgment_subparsers.add_parser(
        "freeze-split", help="freeze query membership, splits, and query hashes"
    )
    freeze.add_argument("--draft", required=True)
    freeze.add_argument("--corpus", default=None, help="needed by a set split by family")
    freeze.set_defaults(handler=_cmd_judgments_freeze)

    draft = judgment_subparsers.add_parser(
        "draft", help="make a draft set from files of desk questions"
    )
    draft.add_argument(
        "--questions",
        required=True,
        action="append",
        help="a file of seeky-bench desk-questions or of a model; may be repeated",
    )
    draft.add_argument("--corpus", required=True)
    draft.add_argument("--set-id", required=True)
    draft.add_argument("--output", required=True)
    draft.add_argument("--missing-drafted-by", default=None, help="llm:<id>@<revision>")
    draft.add_argument("--missing-prompt-sha256", default=None)
    draft.set_defaults(handler=_cmd_judgments_draft)

    trim = judgment_subparsers.add_parser(
        "trim", help="keep one number of questions of each kind in each split"
    )
    trim.add_argument("--draft", required=True)
    trim.add_argument("--per-kind", type=int, default=None)
    trim.set_defaults(handler=_cmd_judgments_trim)

    pool = judgment_subparsers.add_parser(
        "add-pool", help="add a judged pool to a split-frozen draft that is split by family"
    )
    pool.add_argument("--draft", required=True)
    pool.add_argument("--pool", required=True, help="directory of the reviewed pool")
    pool.add_argument("--corpus", required=True)
    pool.set_defaults(handler=_cmd_judgments_add_pool)

    publish = judgment_subparsers.add_parser(
        "publish", help="publish a split-frozen draft as a frozen judgment set"
    )
    publish.add_argument("--draft", required=True)
    publish.add_argument("--output", required=True)
    publish.add_argument("--corpus", default=None, help="needed by a set split by family")
    publish.set_defaults(handler=_cmd_judgments_publish)
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        return args.handler(args)
    except SdcError as error:
        print(error.as_json(), file=sys.stderr)
        return 1
    except Exception as exc:  # noqa: BLE001 - CLI boundary
        if os.environ.get("SDC_DEBUG"):
            raise
        print(
            SdcError(INTERNAL_ERROR, f"{type(exc).__name__}: {exc}").as_json(),
            file=sys.stderr,
        )
        return 1
