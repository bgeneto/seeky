"""Filter a prompt-v1 review log before `qrels_drafter apply-review` (D-0116).

A reviewer sees only the pooled documents and is told it cannot discover
missing ones, so a `reject` verdict ("the query is unanswerable") cannot be
justified from that evidence. The sdc-v2 case made the risk concrete: 50
rejected identifier queries name an identifier that exists in exactly one
corpus document; the target was simply not pooled, and applying the reject
would drop the query and hide a recall failure.

`filter-review` writes the log minus the dropped verdicts (byte for byte) and,
when asked, the dropped rows to a separate log. The kept query keeps its
carried judgments; the dropped rows must still reach the third family, because
every pooled pair needs an explicit grade before the set can be published
(D-0118). `apply-review` must never see the dropped log.
"""

from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path

from .errors import DUPLICATE, IO_ERROR, OUTPUT_EXISTS, SCHEMA_INVALID, fail
from .jsonio import loads_strict, pretty_json_bytes, write_bytes

VERDICTS = ("accept", "fix_grades", "fix_query", "needs_adjudication", "reject")


@dataclass(frozen=True)
class FilterOptions:
    review: Path
    output: Path
    drop: tuple[str, ...] = ("reject",)
    rejects: Path | None = None
    report: Path | None = None
    force: bool = False


def _refuse_existing(path: Path, force: bool, input_path: Path) -> None:
    if path.exists() and not force:
        raise fail(OUTPUT_EXISTS, "refusing to replace an existing output", file=path.name)
    if path.resolve() == input_path.resolve():
        raise fail(OUTPUT_EXISTS, "an output must not be the input log", file=path.name)


def filter_review(options: FilterOptions) -> dict:
    display = options.review.name
    if not options.review.is_file():
        raise fail(IO_ERROR, "review log is missing", file=display)
    unknown = sorted(set(options.drop) - set(VERDICTS))
    if unknown:
        raise fail(SCHEMA_INVALID, f"cannot drop unknown verdict(s) {unknown}", file=display)
    _refuse_existing(options.output, options.force, options.review)
    if options.rejects is not None:
        _refuse_existing(options.rejects, options.force, options.review)
        if options.rejects.resolve() == options.output.resolve():
            raise fail(OUTPUT_EXISTS, "the kept and dropped logs must differ", file=display)

    try:
        text = options.review.read_text(encoding="utf-8")
    except OSError as exc:
        raise fail(IO_ERROR, f"cannot read: {exc}", file=display) from exc
    if text and not text.endswith("\n"):
        raise fail(SCHEMA_INVALID, "JSONL must end with exactly one LF newline", file=display)

    kept_lines: list[str] = []
    dropped_lines: list[str] = []
    per_verdict = {verdict: 0 for verdict in VERDICTS}
    dropped: list[str] = []
    seen: set[str] = set()
    for number, line in enumerate(text.split("\n")[:-1], start=1):
        if not line:
            raise fail(SCHEMA_INVALID, "blank JSONL line", file=display, line=number)
        row = loads_strict(line, file=display, line=number)
        if not isinstance(row, dict):
            raise fail(SCHEMA_INVALID, "a review row must be an object", file=display, line=number)
        query_id = row.get("query_id")
        if not isinstance(query_id, str) or not query_id:
            raise fail(SCHEMA_INVALID, "missing query_id", file=display, line=number)
        if query_id in seen:
            raise fail(DUPLICATE, f"{query_id} is reviewed twice", file=display, line=number)
        seen.add(query_id)
        verdict = row.get("verdict")
        if verdict not in VERDICTS:
            raise fail(SCHEMA_INVALID, f"unknown verdict {verdict!r}", file=display, line=number)
        per_verdict[verdict] += 1
        if verdict in options.drop:
            dropped.append(query_id)
            dropped_lines.append(line)
            continue
        kept_lines.append(line)

    write_bytes(options.output, "".join(line + "\n" for line in kept_lines).encode("utf-8"))
    if options.rejects is not None:
        write_bytes(options.rejects, "".join(line + "\n" for line in dropped_lines).encode("utf-8"))
    report = {
        "schema_version": 1,
        "input": display,
        "output": options.output.name,
        "rejects": options.rejects.name if options.rejects is not None else None,
        "dropped_verdicts": list(options.drop),
        "reviewed_queries": len(seen),
        "kept_queries": len(kept_lines),
        "dropped_queries": len(dropped),
        "verdict_counts": per_verdict,
        "dropped_sample": dropped[:20],
    }
    if options.report is not None:
        write_bytes(options.report, pretty_json_bytes(report))
    return report


def format_report(report: dict) -> str:
    counts = ", ".join(
        f"{name} {count}" for name, count in report["verdict_counts"].items() if count
    )
    detail = "" if report.get("rejects") is None else f"; dropped rows -> {report['rejects']}"
    return (
        f"kept {report['kept_queries']} of {report['reviewed_queries']} reviewed queries "
        f"({counts}); dropped {report['dropped_queries']} "
        f"{'/'.join(report['dropped_verdicts'])} row(s) -> {report['output']}{detail}"
    )
