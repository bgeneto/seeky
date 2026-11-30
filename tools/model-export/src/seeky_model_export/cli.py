"""Command line entry point for the offline WP-0.6 gate and the v2 toolchain."""

from __future__ import annotations

import argparse
import contextlib
import json
import re
import sys
from pathlib import Path

from .artifacts import ArtifactError, ensure_external_workspace, failure_reason, write_json
from .candidates import CandidateError, CandidateSpec
from .data import acquire_gutenberg_texts, acquire_text_data
from .deadline import (
    DEFAULT_GATE_TIMEOUT_SECONDS,
    Deadline,
    GateTimeout,
    write_timeout_artifact,
)
from .encoder_run import run_encoder_gate
from .export_run import ExportError, export_candidate
from .florence_run import run_florence_gate
from .manifest_run import DEFAULT_LOAD_CHECK_RECORDS, ManifestError, emit_manifest
from .models import EMBEDDERS, PROXY_RERANKER, RERANKERS
from .npu_run import run_npu_gate
from .ocr_data import render_ocr_pages
from .ocr_memory import run_ocr_memory_gate
from .ocr_run import run_ocr_gate
from .ocr_screen import OcrScreenError, screen as run_ocr_screen
from .offline import OFFLINE_STAGES, OfflineViolation, offline
from .parity_run import ParityRunError, run_parity
from .quantize import QuantizationError
from .quantize_run import MATRIX, parse_matrix, run_quantize
from .report_export import export_results
from .reranker_run import run_reranker_gate
from .screen_run import ScreenError, run_screen
from .system import RunningProfile
from .t0_run import run_t0_functional

TIMEOUT_EXIT_CODE = 124
GATE_COMMANDS = ("encoders", "reranker", "ocr", "ocr-memory", "florence", "npu")
V2_COMMANDS = ("export", "quantize", "parity", "emit-manifest", "screen", "ocr-screen")
DEFAULT_TIMEOUT_SECONDS = 1800.0
SLUG = re.compile(r"[^a-z0-9._-]+")


def _workspace(value: str) -> Path:
    return ensure_external_workspace(value)


def _profile(name: str) -> RunningProfile:
    return RunningProfile.t1_emulated() if name == "t1" else RunningProfile.t0_functional()


def _timeout_artifact(args: argparse.Namespace) -> str:
    if args.command == "encoders":
        return f"results/encoders-{args.model}-timeout.json"
    if args.command == "t0":
        return "results/t0-functional-timeout.json"
    return f"results/{args.command}-timeout.json"


def _parse_buckets(value: str | None) -> tuple[int, ...] | None:
    if value is None:
        return None
    buckets = []
    for item in value.split(","):
        item = item.strip()
        if not item:
            continue
        if not item.isdigit() or int(item) <= 0:
            raise SystemExit("--static-buckets must be positive integers")
        buckets.append(int(item))
    return tuple(buckets)


def _parse_ops(value: str) -> tuple[str, ...]:
    return tuple(item.strip() for item in value.split(",") if item.strip())


def _split_list(value: str | None) -> tuple[str, ...] | None:
    if value is None:
        return None
    items = tuple(item.strip() for item in value.split(",") if item.strip())
    return items or None


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="seeky-model-export")
    parser.add_argument("--workspace", required=True, help="artifact directory outside every Git worktree")
    subcommands = parser.add_subparsers(dest="command", required=True)

    subcommands.add_parser("prepare-text", help="acquire frozen MIRACL/mMARCO samples")
    subcommands.add_parser("prepare-ocr", help="render public-domain OCR pages")
    t0 = subcommands.add_parser("t0", help="run the T0 functional check")
    t0.add_argument(
        "--timeout-seconds",
        type=float,
        default=DEFAULT_GATE_TIMEOUT_SECONDS,
        help="whole-gate wall-clock ceiling in seconds",
    )
    exporter = subcommands.add_parser("export-results", help="sanitize results and compute verdicts")
    exporter.add_argument("--destination", required=True)

    for name in GATE_COMMANDS:
        command = subcommands.add_parser(name)
        command.add_argument("--profile", choices=["t1", "t0"], default="t1")
        command.add_argument("--wait-seconds", type=float, default=900.0)
        command.add_argument(
            "--timeout-seconds",
            type=float,
            default=DEFAULT_GATE_TIMEOUT_SECONDS,
            help=(
                "whole-gate wall-clock ceiling in seconds; expiry writes "
                "results/<gate>-timeout.json and exits 124"
            ),
        )
        if name == "encoders":
            command.add_argument("--model", choices=list(EMBEDDERS), required=True)
        if name == "reranker":
            command.add_argument("--model", choices=list(RERANKERS), default=PROXY_RERANKER)

    export = subcommands.add_parser("export", help="export a candidate's ONNX graphs")
    export.add_argument("--spec", required=True, help="candidate specification JSON")
    export.add_argument("--out", help="model directory (default: <workspace>/models/<candidate-id>)")
    export.add_argument("--static-buckets", help="comma-separated sequence lengths")
    export.add_argument("--attention", choices=["eager", "sdpa"])
    export.add_argument(
        "--timeout-seconds", type=float, default=DEFAULT_TIMEOUT_SECONDS
    )

    quantize = subcommands.add_parser("quantize", help="derive deployment variants")
    quantize.add_argument("--model-dir", required=True)
    quantize.add_argument("--matrix", default=",".join(MATRIX))
    quantize.add_argument("--calibration-data")
    quantize.add_argument("--calibration-method", choices=["entropy", "percentile", "minmax"], default="entropy")
    quantize.add_argument("--exclude-ops", default="LayerNorm,Softmax")
    quantize.add_argument("--ingest-published")
    quantize.add_argument("--timeout-seconds", type=float, default=DEFAULT_TIMEOUT_SECONDS)

    parity = subcommands.add_parser("parity", help="verify variants against the fp32 reference")
    parity.add_argument("--model-dir", required=True)
    parity.add_argument("--dataset", required=True, help="frozen dev parity inputs")
    parity.add_argument("--provider", choices=["cpu", "openvino"], default="cpu")
    parity.add_argument("--isolate-child", action="store_true")
    parity.add_argument("--timeout-seconds", type=float, default=DEFAULT_TIMEOUT_SECONDS)

    manifest = subcommands.add_parser("emit-manifest", help="emit the Model Manifest v1 directory")
    manifest.add_argument("--model-dir", required=True)
    manifest.add_argument("--parity-report", required=True)
    manifest.add_argument("--license-dir", required=True)
    manifest.add_argument("--out", required=True)
    manifest.add_argument(
        "--load-check-records",
        type=int,
        default=DEFAULT_LOAD_CHECK_RECORDS,
        help=(
            "parity records copied into the manifest's load check, taken from the "
            "start of parity-<component>.jsonl in file order; the full report stays "
            f"untouched (default: {DEFAULT_LOAD_CHECK_RECORDS})"
        ),
    )
    manifest.add_argument("--timeout-seconds", type=float, default=DEFAULT_TIMEOUT_SECONDS)

    screen = subcommands.add_parser("screen", help="Stage A screening over the dev split")
    screen.add_argument("--candidates", required=True)
    screen.add_argument("--dataset", required=True)
    screen.add_argument("--cache", required=True)
    screen.add_argument("--seeky-bench", required=True)
    screen.add_argument("--out", required=True)
    screen.add_argument(
        "--judgment-set",
        help="judgment set bakeoff scores the cached runs with (e.g. sdc-v2); omitted means the corpus default",
    )
    screen.add_argument("--timeout-seconds", type=float, default=DEFAULT_TIMEOUT_SECONDS)

    ocr_screen = subcommands.add_parser(
        "ocr-screen", help="Stage A OCR screening over the frozen public-domain pages"
    )
    ocr_screen.add_argument(
        "--candidates",
        help="comma-separated candidate IDs (default: every Stage 0 survivor)",
    )
    ocr_screen.add_argument("--variant", default="fp32")
    ocr_screen.add_argument(
        "--pages",
        help="comma-separated page IDs overriding the candidate's probe subset",
    )
    ocr_screen.add_argument("--threads", type=int, default=4)
    ocr_screen.add_argument("--repeat-pages", type=int, default=1)
    ocr_screen.add_argument("--force", action="store_true")
    ocr_screen.add_argument(
        "--allow-download",
        action="store_true",
        help="fetch pinned weights; without it the run refuses the network",
    )
    ocr_screen.add_argument("--tables", help="write the sanitized markdown tables here")
    ocr_screen.add_argument("--timeout-seconds", type=float, default=DEFAULT_TIMEOUT_SECONDS)
    return parser


def _dispatch(args: argparse.Namespace, workspace: Path, deadline: Deadline | None) -> int:
    if args.command == "prepare-text":
        frozen = acquire_text_data(workspace)
        print(
            json.dumps(
                {
                    "miracl_passages": len(frozen["miracl"]["passages"]),
                    "mmarco_passages": len(frozen["mmarco"]["passages"]),
                    "frozen_sha256": frozen["frozen_sha256"],
                },
                sort_keys=True,
            )
        )
        return 0
    if args.command == "prepare-ocr":
        acquire_gutenberg_texts(workspace)
        manifest = render_ocr_pages(workspace)
        print(json.dumps({"pages": len(manifest["pages"])}, sort_keys=True))
        return 0
    if args.command == "export-results":
        summary = export_results(workspace, Path(args.destination))
        print(json.dumps(summary["verdicts"], sort_keys=True))
        return 0
    if args.command == "t0":
        result = run_t0_functional(workspace, deadline=deadline)
        print(json.dumps({"passed": result["passed"], "checks": result["checks"]}, sort_keys=True))
        return 0
    if args.command == "export":
        spec = CandidateSpec.load(args.spec)
        model_dir = (
            Path(args.out)
            if args.out
            else workspace / "models" / (SLUG.sub("-", spec.id).strip("-") or "candidate")
        )
        provenance = export_candidate(
            workspace=workspace,
            spec_path=Path(args.spec),
            model_dir=model_dir,
            deadline=deadline,
            static_buckets=_parse_buckets(args.static_buckets),
            attention=args.attention,
        )
        print(
            json.dumps(
                {
                    "candidate": provenance["candidate_id"],
                    "graphs": [entry["name"] for entry in provenance["graphs"]],
                    "attention": provenance["attention"],
                    "opset": provenance["opset"],
                },
                sort_keys=True,
            )
        )
        return 0
    if args.command == "quantize":
        report = run_quantize(
            model_dir=Path(args.model_dir),
            matrix=parse_matrix(args.matrix),
            deadline=deadline,
            calibration_path=args.calibration_data,
            method=args.calibration_method,
            exclude_ops=_parse_ops(args.exclude_ops),
            published=args.ingest_published,
        )
        print(
            json.dumps(
                {"variants": [row["precision"] for row in report["variants"]]}, sort_keys=True
            )
        )
        return 0
    if args.command == "parity":
        report = run_parity(
            model_dir=Path(args.model_dir),
            dataset_path=args.dataset,
            deadline=deadline,
            provider=args.provider,
            isolate_child=args.isolate_child,
        )
        print(
            json.dumps(
                {
                    "variants": [
                        {
                            "variant": row["variant_id"],
                            "passed": row["passed"],
                            "parity_group": row["parity_group"],
                        }
                        for component in report["components"]
                        for row in component["variants"]
                    ],
                    "npu_probe": report["npu_probe"],
                },
                sort_keys=True,
            )
        )
        return 0
    if args.command == "emit-manifest":
        manifest = emit_manifest(
            model_dir=Path(args.model_dir),
            parity_path=args.parity_report,
            license_dir=args.license_dir,
            out_dir=Path(args.out),
            deadline=deadline,
            load_check_records=args.load_check_records,
        )
        print(
            json.dumps(
                {
                    "id": manifest["id"],
                    "revision": manifest["revision"],
                    "components": [component["name"] for component in manifest["components"]],
                },
                sort_keys=True,
            )
        )
        return 0
    if args.command == "screen":
        summary = run_screen(
            candidates_path=args.candidates,
            dataset_path=args.dataset,
            cache_dir=args.cache,
            seeky_bench=args.seeky_bench,
            out_dir=args.out,
            deadline=deadline,
            judgment_set=args.judgment_set,
        )
        print(
            json.dumps(
                {
                    "computed": summary["computed"],
                    "reused": summary["reused"],
                    "results": summary["results"],
                },
                sort_keys=True,
            )
        )
        return 0
    if args.command == "ocr-screen":
        report = run_ocr_screen(
            workspace,
            candidate_ids=_split_list(args.candidates),
            variant=args.variant,
            force=args.force,
            allow_download=args.allow_download,
            repeat_pages=args.repeat_pages,
            threads=args.threads,
            tables_path=Path(args.tables) if args.tables else None,
            deadline=deadline,
        )
        print(
            json.dumps(
                {
                    "candidates": {
                        row["id"]: {
                            "CER": row["quality"]["CER"],
                            "WER": row["quality"]["WER"],
                            "ndcg_at_10": row["retrieval"]["ndcg_at_10"],
                        }
                        for row in report["candidates"]
                    },
                    "failures": [row["id"] for row in report["failures"]],
                },
                sort_keys=True,
            )
        )
        return 0
    if args.command == "encoders":
        result = run_encoder_gate(
            workspace,
            args.model,
            profile=_profile(args.profile),
            wait_seconds=args.wait_seconds,
            deadline=deadline,
        )
        summary = {
            name: {
                "parity_passed": value["parity_passed"],
                "query_p95_ms": None if not value["timing"] else value["timing"]["query"]["p95_ms"],
                "passages_per_second": (
                    None if not value["timing"] else value["timing"]["passage"]["passages_per_second"]
                ),
            }
            for name, value in result["variants"].items()
        }
        print(json.dumps(summary, sort_keys=True))
        return 0
    if args.command == "reranker":
        result = run_reranker_gate(
            workspace,
            profile=_profile(args.profile),
            wait_seconds=args.wait_seconds,
            deadline=deadline,
            model=args.model,
        )
        summary = {
            name: {
                "parity_passed": value["parity_passed"],
                "depth_50_p95_ms": None if not value["timing"] else value["timing"]["depth_50"]["p95_ms"],
            }
            for name, value in result["variants"].items()
        }
        print(json.dumps(summary, sort_keys=True))
        return 0
    if args.command == "ocr":
        result = run_ocr_gate(
            workspace,
            profile=_profile(args.profile),
            wait_seconds=args.wait_seconds,
            deadline=deadline,
        )
        summary = {
            name: {
                "parity_passed": value["parity_passed"],
                "page_p95_ms": None if not value["timing"] else value["timing"]["page"]["p95_ms"],
                "peak_added_bytes": (
                    None if not value["timing"] else value["timing"]["added_peak_rss_bytes_upper_bound"]
                ),
                "CER": value["quality"]["CER"],
            }
            for name, value in result["variants"].items()
        }
        print(json.dumps(summary, sort_keys=True))
        return 0
    if args.command == "florence":
        result = run_florence_gate(
            workspace,
            profile=_profile(args.profile),
            wait_seconds=args.wait_seconds,
            deadline=deadline,
        )
        summary = {
            name: {
                "parity_passed": value.get("parity_passed", False),
                "early_stop": value.get("early_stop_all_above_4s"),
                "page_p95_ms": (
                    None if not value.get("timing") else value["timing"]["page"]["p95_ms"]
                ),
            }
            for name, value in result["variants"].items()
        }
        print(json.dumps(summary, sort_keys=True))
        return 0
    if args.command == "ocr-memory":
        result = run_ocr_memory_gate(workspace, profile=_profile(args.profile), deadline=deadline)
        print(json.dumps(result["variants"], sort_keys=True))
        return 0
    if args.command == "npu":
        result = run_npu_gate(workspace, profile=_profile(args.profile), deadline=deadline)
        print(json.dumps({"k3_passed": result["k3_passed"]}, sort_keys=True))
        return 0
    write_json(workspace / "results" / "unexpected.json", {"error": "unhandled command"})
    return 2


V2_FAILURES = (
    ArtifactError,
    CandidateError,
    ExportError,
    ManifestError,
    OcrScreenError,
    OfflineViolation,
    ParityRunError,
    QuantizationError,
    ScreenError,
)


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        workspace = _workspace(args.workspace)
    except ArtifactError as error:
        print(f"seeky-model-export: {failure_reason(error)}", file=sys.stderr)
        return 2

    deadline = None
    if args.command in (*GATE_COMMANDS, "t0", *V2_COMMANDS):
        try:
            deadline = Deadline(args.timeout_seconds)
        except ValueError as error:
            parser.error(str(error))

    guard = offline(args.command) if args.command in OFFLINE_STAGES else contextlib.nullcontext()
    try:
        with guard:
            return _dispatch(args, workspace, deadline)
    except GateTimeout as timeout:
        if args.command in V2_COMMANDS:
            write_timeout_artifact(
                gate=args.command,
                workspace=workspace,
                results={},
                completed_variants=[],
                timeout=timeout,
            )
            print(
                f"seeky-model-export: {args.command} timed out at {timeout.stage} after "
                f"{timeout.elapsed_seconds:.1f}s (limit {timeout.limit_seconds:.1f}s); "
                f"completed work is in {_timeout_artifact(args)}",
                file=sys.stderr,
            )
            return TIMEOUT_EXIT_CODE
        print(
            f"seeky-model-export: {args.command} timed out at {timeout.stage} after "
            f"{timeout.elapsed_seconds:.1f}s (limit {timeout.limit_seconds:.1f}s); "
            f"completed variants are in {_timeout_artifact(args)} and no K1-K4 "
            "verdict was emitted",
            file=sys.stderr,
        )
        return TIMEOUT_EXIT_CODE
    except V2_FAILURES as error:
        print(
            f"seeky-model-export: {args.command} failed: {failure_reason(error)}",
            file=sys.stderr,
        )
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
