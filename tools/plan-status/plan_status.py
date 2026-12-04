"""Report where Seeky development stands, from the implementation plan.

Reads docs/archive/plans/seeky-implementation-plan.md (stdlib only, offline):
- §7 work-package tables: each WP's dependencies and its [human: ...] tag;
- §15.2: phase status;
- §15.3: each WP's status;
- §16 Maintainer queue (ADR-0029).

A WP is *ready* when it is Not started or In progress and every dependency is
Done (a spec named as a dependency is checked in docs/specs/README.md, not
here). A WP tagged [human: ...] is listed under "needs a person" instead.
Dependencies the parser cannot read are reported and count as unmet.

Settled statuses (plan §15.1) are never work to start: Not triggered, Dropped,
Cancelled and Deferred (post-1.0) are listed apart, not under "Ready now" and
not as blocked.

Usage: python tools/plan-status/plan_status.py [--plan PATH] [--json]
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from dataclasses import dataclass, field
from pathlib import Path

# Archived by ADR-0059; Wave 4 of plan 2026-12-04-plan-driven-process rewrites
# this tool for the per-plan folders.
DEFAULT_PLAN = (
    Path(__file__).resolve().parents[2] / "docs" / "archive" / "plans" / "seeky-implementation-plan.md"
)
_WP = re.compile(r"^\d+\.\d+$")
_RANGE = re.compile(r"^(\d+)\.(\d+)\s*[–-]\s*(\d+)\.(\d+)$")
_PHASE = re.compile(r"^Phase (\d+)$")
_HUMAN = re.compile(r"\*\*\[human(?::\s*([^\]]*))?\]\*\*")
# Plan §15.1 statuses that end a work package without finishing it.
_SETTLED = ("Not triggered", "Dropped", "Cancelled", "Deferred (post-1.0)")


class PlanError(ValueError):
    """The plan is missing a section or a table this report needs."""


@dataclass
class WorkPackage:
    id: str
    title: str
    depends: list[str] = field(default_factory=list)
    unparsed: list[str] = field(default_factory=list)
    specs: list[str] = field(default_factory=list)  # spec readiness: docs/specs/README.md
    human: str | None = None
    status: str = "Unknown"

    @property
    def phase(self) -> int:
        return int(self.id.split(".")[0])


def _cells(line: str) -> list[str]:
    return [cell.strip() for cell in line.strip().strip("|").split("|")]


def _section(text: str, start: str, end: str | None) -> str:
    begin = text.find(start)
    if begin < 0:
        raise PlanError(f"section {start!r} not found")
    stop = text.find(end, begin + len(start)) if end else -1
    return text[begin : stop if stop >= 0 else len(text)]


def _expand(token: str, phases: dict[int, list[str]]) -> tuple[list[str], bool]:
    token = re.sub(r"\(.*?\)", "", token).strip()
    if not token or token == "—":
        return [], True
    if _WP.match(token):
        return [token], True
    match = _RANGE.match(token)
    if match and match.group(1) == match.group(3):
        major, low, high = match.group(1), int(match.group(2)), int(match.group(4))
        return [f"{major}.{minor}" for minor in range(low, high + 1)], True
    match = _PHASE.match(token) or re.match(r"^(\d+)$", token)  # "Phase 4" or a bare "4"
    if match and int(match.group(1)) in phases:
        return list(phases[int(match.group(1))]), True
    return [], False


def parse(text: str) -> tuple[dict[str, WorkPackage], list[tuple[str, str]], list[list[str]]]:
    phases_text = _section(text, "## 7. Phases and work packages", "\n## 8.")
    # Each table names its own columns; a table without a Depends column
    # depends on the whole previous phase.
    rows: list[tuple[str, str, str]] = []
    depends_at: int | None = None
    for line in phases_text.splitlines():
        cells = _cells(line) if line.startswith("|") else []
        if cells and cells[0] == "WP":
            depends_at = cells.index("Depends") if "Depends" in cells else None
        elif len(cells) >= 3 and _WP.match(cells[0]):
            if depends_at is not None and depends_at < len(cells):
                depends = cells[depends_at]
            else:
                depends = f"Phase {int(cells[0].split('.')[0]) - 1}"
            rows.append((cells[0], cells[1], depends))
    if not rows:
        raise PlanError("no work packages in §7")
    phases: dict[int, list[str]] = {}
    for wp_id, _, _ in rows:
        phases.setdefault(int(wp_id.split(".")[0]), []).append(wp_id)

    packages: dict[str, WorkPackage] = {}
    for wp_id, title, depends in rows:
        human = _HUMAN.search(title)
        package = WorkPackage(
            id=wp_id,
            title=_HUMAN.sub("", title).replace("**", "").strip()[:90],
            human=(human.group(1) or "input").strip() if human else None,
        )
        for token in depends.split(","):
            if token.strip().startswith("SPEC-"):
                package.specs.append(token.strip())
                continue
            expanded, ok = _expand(token, phases)
            if ok:
                package.depends.extend(dep for dep in expanded if dep != wp_id)
            else:
                package.unparsed.append(token.strip())
        packages[wp_id] = package

    status_text = _section(text, "### 15.3 Work packages", "\n## ")
    for line in status_text.splitlines():
        cells = _cells(line) if line.startswith("|") else []
        if len(cells) >= 2 and cells[0] in packages:
            packages[cells[0]].status = cells[1]

    phase_rows: list[tuple[str, str]] = []
    for line in _section(text, "### 15.2 Milestones and phases", "\n### ").splitlines():
        cells = _cells(line) if line.startswith("|") else []
        if len(cells) >= 2 and cells[0].startswith("Phase "):
            phase_rows.append((cells[0], cells[1]))

    queue: list[list[str]] = []
    if "### Maintainer queue" in text:
        for line in _section(text, "### Maintainer queue", "\n1. ").splitlines():
            cells = _cells(line) if line.startswith("|") else []
            if len(cells) >= 4 and cells[0] not in ("Item",) and not set(cells[0]) <= {"-"}:
                queue.append(cells)
    return packages, phase_rows, queue


def report(packages: dict[str, WorkPackage], phase_rows, queue) -> dict:
    done = {wp for wp, p in packages.items() if p.status == "Done"}
    ready, waiting, people, in_progress, settled = [], [], [], [], []
    for wp in packages.values():
        if wp.status == "Done":
            continue
        if wp.status in _SETTLED:
            settled.append({"wp": wp.id, "status": wp.status, "title": wp.title})
            continue
        if wp.status == "In progress":
            in_progress.append(wp.id)
        missing = [dep for dep in wp.depends if dep not in done]
        entry = {"wp": wp.id, "status": wp.status, "title": wp.title}
        if wp.human and wp.human != "judgments":
            people.append({**entry, "needs": wp.human, "missing": missing})
        elif missing or wp.unparsed:
            waiting.append({**entry, "missing": missing, "unparsed": wp.unparsed})
        else:
            ready.append(entry)
    open_phases = [name for name, status in phase_rows if status != "Done"]
    return {
        "current_phases": open_phases,
        "phases": [{"phase": name, "status": status} for name, status in phase_rows],
        "in_progress": in_progress,
        "ready": ready,
        "waiting": waiting,
        "settled": settled,
        "needs_a_person": people,
        "maintainer_queue": [row[0] for row in queue],
    }


def _print(result: dict) -> None:
    print("Phases:", ", ".join(f"{p['phase']} {p['status']}" for p in result["phases"]))
    print("In progress:", ", ".join(result["in_progress"]) or "none")
    print("\nReady now (dependencies Done):")
    for entry in result["ready"]:
        print(f"  WP-{entry['wp']} [{entry['status']}] {entry['title']}")
    print("\nNeeds a person (ADR-0029 Maintainer queue, never blocks other work):")
    for entry in result["needs_a_person"]:
        print(f"  WP-{entry['wp']} [{entry['needs']}] {entry['title']}")
    if result["settled"]:
        print("\nSettled (plan §15.1; not work to start):")
        for entry in result["settled"]:
            print(f"  WP-{entry['wp']} [{entry['status']}] {entry['title']}")
    print("\nMaintainer queue (plan §16):")
    for item in result["maintainer_queue"]:
        print(f"  - {item}")
    unparsed = [e for e in result["waiting"] if e["unparsed"]]
    if unparsed:
        print("\nUnreadable dependencies (fix the plan):")
        for entry in unparsed:
            print(f"  WP-{entry['wp']}: {entry['unparsed']}")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--plan", type=Path, default=DEFAULT_PLAN)
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)
    try:
        result = report(*parse(args.plan.read_text(encoding="utf-8")))
    except (OSError, PlanError) as error:
        print(f"plan-status: {error}", file=sys.stderr)
        return 2
    if args.json:
        print(json.dumps(result, ensure_ascii=False, indent=2))
    else:
        _print(result)
    return 0


if __name__ == "__main__":
    sys.exit(main())
