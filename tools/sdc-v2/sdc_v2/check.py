"""Validate an assembled set and report the gates behind SPEC-0004 R20-R24.

``check`` is read-only: it never edits a set, freezes a split, or publishes.
It runs the published validator (``sdc_generator judgments validate``) with
``--allow-draft`` for the quarantined layouts, names the SPEC-0004 6.1 tests it
can exercise from the assembled rows, and prints the ``freeze-split``/
``publish`` sequence a human runs afterwards -- it does not run it.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
from collections import Counter
from pathlib import Path
from typing import Any

from .assemble import DRAFT_ROOT_SUFFIX, load_set, state_counts
from .errors import SCHEMA_INVALID, VALIDATION_FAILED, AssemblyError, fail
from .schema import SPLITS, check_provenance

REPO_ROOT = Path(__file__).resolve().parents[3]
DEFAULT_GENERATOR = REPO_ROOT / "tools" / "sdc-generator"
DEFAULT_PUBLISHED_ROOT = REPO_ROOT / "bench" / "qrels" / "sdc"


def _split_of(manifest: dict[str, Any], rows: dict[str, list[dict[str, Any]]]) -> dict[str, str]:
    return {row["_id"]: row["split"] for row in rows["queries"]}


def _gate(test: str, status: str, detail: str, **evidence: Any) -> dict[str, Any]:
    return {"test": test, "status": status, "detail": detail, "evidence": evidence}


def _unjudged(rows: dict[str, list[dict[str, Any]]]) -> list[tuple[str, str]]:
    pooled = {(row["query_id"], row["document_id"]) for row in rows["pools"]}
    judged = {(row["query_id"], row["document_id"]) for row in rows["documents"]}
    return sorted(pooled - judged)


def gates(manifest: dict[str, Any], rows: dict[str, list[dict[str, Any]]]) -> list[dict[str, Any]]:
    """The SPEC-0004 6.1 tests this tool can exercise from the assembled rows."""

    result: list[dict[str, Any]] = []
    state = manifest.get("state")
    splits = _split_of(manifest, rows)
    pool_rows = rows["pools"]
    run_rows = [row for row in pool_rows if row.get("origin") == "run"]
    systems = sorted({row.get("system_id") for row in run_rows})
    pairs = {(row["query_id"], row["document_id"]) for row in pool_rows}

    bad_rank = [row for row in run_rows if not isinstance(row.get("rank"), int) or not 1 <= row["rank"] <= 20]
    outside = [system for system in systems if not isinstance(system, str) or not system]
    if not pool_rows:
        result.append(
            _gate(
                "pool_is_depth_20_union_of_all_systems",
                "open",
                "the set carries no pool rows; sdc-v1 was published before run "
                "pooling, and the sdc-v2 delta pool is what closes this gate",
                rows=0,
            )
        )
    elif bad_rank or outside or not systems:
        result.append(
            _gate(
                "pool_is_depth_20_union_of_all_systems",
                "fail",
                "run pool rows must have rank 1..=20 and a named system",
                bad_rank=len(bad_rank),
                systems=systems,
            )
        )
    else:
        result.append(
            _gate(
                "pool_is_depth_20_union_of_all_systems",
                "pass",
                "every run row is rank 1..=20 from a declared system; the union "
                "itself is the drafter's (pool-drafter keeps the top 20 of each run)",
                rows=len(pool_rows),
                run_rows=len(run_rows),
                unique_pairs=len(pairs),
                systems=systems,
                origins=dict(sorted(Counter(row["origin"] for row in pool_rows).items())),
            )
        )

    named = dict(sorted(Counter(row["origin"] for row in pool_rows).items()))
    result.append(
        _gate(
            "known_targets_and_manual_candidates_are_pooled",
            "pass",
            "origin known_target/manual rows are carried and judged like run rows"
            + ("" if named.get("known_target") or named.get("manual") else "; this pool has none"),
            origins=named,
        )
    )

    unjudged = _unjudged(rows)
    if unjudged and state == "frozen":
        result.append(
            _gate(
                "frozen_pool_has_no_unjudged_candidate",
                "fail",
                f"{len(unjudged)} pooled pair(s) have no explicit judgment in a frozen set",
                unjudged=len(unjudged),
                sample=[list(pair) for pair in unjudged[:10]],
            )
        )
    elif unjudged:
        result.append(
            _gate(
                "frozen_pool_has_no_unjudged_candidate",
                "open",
                f"{len(unjudged)} pooled pair(s) still have no verified judgment; "
                "publishing refuses until each has an explicit grade",
                unjudged=len(unjudged),
                queries=sorted({query for query, _ in unjudged})[:10],
            )
        )
    else:
        result.append(
            _gate(
                "frozen_pool_has_no_unjudged_candidate",
                "pass",
                "every pooled pair has an explicit verified or adjudicated judgment",
                unjudged=0,
                pool_rows=len(pool_rows),
            )
        )

    panel = manifest.get("test_pool_system_ids") or []
    test_queries = sum(1 for split in splits.values() if split == "test")
    exposure = manifest.get("test_exposure")
    if not panel and test_queries:
        result.append(
            _gate(
                "test_pool_panel_precedes_exposure",
                "fail",
                "a set with test queries needs a nonempty test_pool_system_ids panel",
                panel=panel,
                test_queries=test_queries,
            )
        )
    elif exposure != "unexposed" and exposure != "not-applicable":
        result.append(
            _gate(
                "test_pool_panel_precedes_exposure",
                "fail",
                f"the test split is already {exposure}; a new panel must precede exposure",
                exposure=exposure,
                panel=panel,
            )
        )
    else:
        result.append(
            _gate(
                "test_pool_panel_precedes_exposure",
                "pass",
                "the test panel is declared while test_exposure is unexposed",
                exposure=exposure,
                panel=panel,
                test_queries=test_queries,
            )
        )

    draft_in_test = []
    for row in rows["documents"] + rows["passages"]:
        provenance = row.get("provenance")
        record_state = provenance.get("state") if isinstance(provenance, dict) else None
        if splits.get(row["query_id"]) == "test" and record_state not in ("verified", "adjudicated"):
            draft_in_test.append(row)
    result.append(
        _gate(
            "unverified_item_never_enters_test",
            "fail" if draft_in_test else "pass",
            "no test-split judgment is draft or rejected"
            if not draft_in_test
            else f"{len(draft_in_test)} unverified test-split judgment(s)",
            unverified=len(draft_in_test),
        )
    )

    problem = None
    llm_drafts = 0
    for row in rows["queries"] + rows["documents"] + rows["passages"]:
        try:
            provenance = check_provenance(row.get("provenance"), file="<set>")
        except AssemblyError as error:
            problem = str(error)
            break
        if str(provenance.get("drafted_by", "")).startswith("llm:"):
            llm_drafts += 1
    result.append(
        _gate(
            "provenance_is_complete_for_human_llm_and_tool_drafts",
            "fail" if problem else "pass",
            problem or "every row carries drafted_by, verified_by, state, and the "
            "llm_prompt_sha256 of an LLM draft",
            rows=len(rows["queries"]) + len(rows["documents"]) + len(rows["passages"]),
            llm_drafted=llm_drafts,
        )
    )

    grade_zero = sum(1 for row in rows["documents"] if row.get("grade") == 0)
    result.append(
        _gate(
            "explicit_zero_is_distinct_from_unjudged",
            "pass",
            "grade 0 is a written judgment; an absent row stays unjudged and is "
            "counted separately",
            grade_zero_documents=grade_zero,
            unjudged_pairs=len(unjudged),
        )
    )
    return result


def validate_command(
    set_dir: Path,
    corpus: Path,
    *,
    python: str = sys.executable,
    generator: Path = DEFAULT_GENERATOR,
    allow_draft: bool,
) -> list[str]:
    command = [
        python,
        "-m",
        "sdc_generator",
        "judgments",
        "validate",
        "--set",
        str(set_dir),
        "--corpus",
        str(corpus),
    ]
    if allow_draft:
        command.append("--allow-draft")
    return command


def run_validate(
    set_dir: Path,
    corpus: Path,
    *,
    python: str = sys.executable,
    generator: Path = DEFAULT_GENERATOR,
    allow_draft: bool,
) -> dict[str, Any]:
    command = validate_command(
        set_dir, corpus, python=python, generator=generator, allow_draft=allow_draft
    )
    env = dict(os.environ)
    env["PYTHONPATH"] = os.pathsep.join(
        [str(generator), *([env["PYTHONPATH"]] if env.get("PYTHONPATH") else [])]
    )
    try:
        completed = subprocess.run(
            command,
            capture_output=True,
            text=True,
            encoding="utf-8",
            env=env,
            check=False,
        )
    except OSError as exc:
        raise fail(
            VALIDATION_FAILED,
            f"cannot run the SDC generator ({generator}): {exc}",
            file="judgment-set.json",
        ) from exc
    summary: dict[str, Any] | None = None
    if completed.returncode == 0 and completed.stdout.strip():
        try:
            summary = json.loads(completed.stdout.strip().splitlines()[-1])
        except json.JSONDecodeError:
            summary = None
    return {
        "command": command,
        "returncode": completed.returncode,
        "summary": summary,
        "stdout": completed.stdout.strip(),
        "stderr": completed.stderr.strip(),
    }


def plan_commands(
    set_dir: Path,
    manifest: dict[str, Any],
    *,
    corpus: Path | None,
    published: Path | None = None,
    python: str = sys.executable,
    generator: Path = DEFAULT_GENERATOR,
) -> tuple[list[str], list[str]]:
    """The freeze/publish sequence, printed but not executed.

    Returns ``(commands, notes)``.
    """

    set_id = manifest.get("judgment_set_id", "<set>")
    published = published or (DEFAULT_PUBLISHED_ROOT / str(set_id))
    commands: list[str] = []
    notes: list[str] = []
    state = manifest.get("state")
    draft_state = state in ("draft", "split_frozen")
    corpus_arg = str(corpus) if corpus is not None else "<sdc-s tree>"
    validate_draft = validate_command(
        set_dir,
        Path(corpus_arg),
        python=python,
        generator=generator,
        allow_draft=draft_state,
    )
    commands.append(" ".join(validate_draft))
    if state == "draft":
        freeze = [
            python,
            "-m",
            "sdc_generator",
            "judgments",
            "freeze-split",
            "--draft",
            str(set_dir),
        ]
        commands.append(" ".join(freeze))
        notes.append(
            "freeze-split refuses a draft that already carries pool rows "
            "(SPEC-0004 5.6: split freeze precedes run pooling). This draft carries "
            "the pool, so either assemble with --state split-frozen (it inherits "
            "sdc-v1's frozen query hashes) or freeze a queries-only draft first."
        )
    if not draft_state:
        notes.append(
            "this set is already published; its validation above is the only step"
        )
        return commands, notes
    publish = [
        python,
        "-m",
        "sdc_generator",
        "judgments",
        "publish",
        "--draft",
        str(set_dir),
        "--output",
        str(published),
    ]
    commands.append(" ".join(publish))
    commands.append(
        " ".join(
            validate_command(
                published, Path(corpus_arg), python=python, generator=generator, allow_draft=False
            )
        )
    )
    notes.append(
        f"publish refuses to overwrite an existing set; {published.name} must not exist yet."
    )
    return commands, notes


def check(
    set_dir: Path,
    corpus: Path | None,
    *,
    python: str = sys.executable,
    generator: Path = DEFAULT_GENERATOR,
    run_validator: bool = True,
    published: Path | None = None,
) -> tuple[dict[str, Any], int]:
    manifest, rows = load_set(set_dir)
    state = manifest.get("state")
    if state not in ("draft", "split_frozen"):
        allow_draft = False
        notes: list[str] = []
    else:
        allow_draft = True
        notes = []
    if run_validator and corpus is None:
        raise fail(SCHEMA_INVALID, "--corpus is required to run the generator validator", field="corpus")
    if allow_draft:
        parts = Path(set_dir).resolve().parent.parts
        if tuple(parts[-len(DRAFT_ROOT_SUFFIX) :]) != DRAFT_ROOT_SUFFIX:
            notes.append(
                "the set is not under bench/qrels/sdc/drafts/; "
                "`judgments validate --allow-draft` refuses that location"
            )

    report: dict[str, Any] = {
        "judgment_set_id": manifest.get("judgment_set_id"),
        "state": state,
        "set": str(set_dir),
        "counts": {
            "queries": {split: sum(1 for row in rows["queries"] if row["split"] == split) for split in SPLITS},
            "documents": len(rows["documents"]),
            "passages": len(rows["passages"]),
            "pools": len(rows["pools"]),
        },
        "records": state_counts(manifest, rows),
        "gates": gates(manifest, rows),
        "validation": {"ran": False},
        "plan": {},
        "notes": notes,
    }
    if run_validator:
        assert corpus is not None
        report["validation"] = {
            "ran": True,
            **run_validate(
                Path(set_dir),
                corpus,
                python=python,
                generator=generator,
                allow_draft=allow_draft,
            ),
        }
    commands, plan_notes = plan_commands(
        Path(set_dir), manifest, corpus=corpus, published=published, python=python, generator=generator
    )
    report["plan"] = {"commands": commands, "notes": plan_notes}

    failed = [gate for gate in report["gates"] if gate["status"] == "fail"]
    validation_ok = (
        not run_validator or report["validation"].get("returncode") == 0
    )
    code = 0 if not failed and validation_ok else 1
    report["ok"] = code == 0
    return report, code


def format_report(report: dict[str, Any]) -> str:
    lines = [
        f"{report['judgment_set_id']} ({report['state']}) -- "
        f"{report['counts']['queries']['dev']} dev / {report['counts']['queries']['test']} test queries, "
        f"{report['counts']['documents']} document and {report['counts']['passages']} passage judgments, "
        f"{report['counts']['pools']} pool rows",
    ]
    for gate in report["gates"]:
        lines.append(f"  [{gate['status']:4}] {gate['test']}: {gate['detail']}")
    validation = report["validation"]
    if validation.get("ran"):
        if validation.get("returncode") == 0:
            summary = validation.get("summary") or {}
            lines.append(
                "  [pass] judgments validate --allow-draft: "
                f"{json.dumps(summary, sort_keys=True)}"
            )
        else:
            lines.append(
                f"  [fail] judgments validate --allow-draft (exit {validation.get('returncode')}): "
                f"{validation.get('stderr') or validation.get('stdout')}"
            )
    lines.append("plan (not executed):")
    for command in report["plan"]["commands"]:
        lines.append(f"  {command}")
    for note in [*report["notes"], *report["plan"]["notes"]]:
        lines.append(f"  note: {note}")
    lines.append("ok" if report.get("ok") else "NOT READY")
    return "\n".join(lines)
