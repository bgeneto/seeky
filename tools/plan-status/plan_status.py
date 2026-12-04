"""Report where Seeky development stands, from the plan folders (ADR-0059).

Reads docs/plans/<YYYY-MM-DD>-<slug>/plan.md (stdlib only, offline):
- each plan's header (status, owner, approved, updated, branch, records),
  its Current state block, and its numbered steps by wave;
- docs/plans/maintainer-queue.md;
- for one plan, the local git history: which commit completed each step
  (its `Plan:` and `Step:` trailers), `wip` commits on the plan branch,
  commits newer than the plan file, and whether an owned plan is stale.

    python tools/plan-status/plan_status.py              all plans, open first
    python tools/plan-status/plan_status.py --open       draft / approved / in progress
    python tools/plan-status/plan_status.py <slug>       resume view of one plan
    python tools/plan-status/plan_status.py --check      validate every plan (CI)
    add --json for machine-readable output
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
import time
from dataclasses import dataclass, field
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
PLANS_DIR = REPO_ROOT / "docs" / "plans"

STATUSES = ("draft", "approved", "in progress", "done", "abandoned", "superseded")
OPEN = ("in progress", "approved", "draft")
NEEDS_APPROVAL = ("approved", "in progress", "done")
HEADER_FIELDS = ("Status", "Owner", "Approved", "Updated", "Branch", "Records")
STALE_AFTER_S = 24 * 60 * 60

FOLDER_RE = re.compile(r"^\d{4}-\d{2}-\d{2}-[a-z0-9]+(?:-[a-z0-9]+)*$")
DATE_RE = re.compile(r"^\d{4}-\d{2}-\d{2}$")
HEADER_RE = re.compile(r"^- \*\*([A-Za-z ]+):\*\*\s*(.*)$")
STEP_RE = re.compile(r"^- \[([ x~-])\] (S\d+\.\d+)\b\s*(.*)$")
STEP_ID_RE = re.compile(r"S\d+\.\d+")
STATE = {" ": "pending", "~": "in_progress", "x": "done", "-": "dropped"}
CURRENT_KEYS = {
    "Next": "next",
    "Work in progress": "wip",
    "Verify before continuing": "verify",
    "Notes for the next agent": "notes",
}


@dataclass
class Step:
    id: str
    state: str
    text: str
    wave: str


@dataclass
class Wave:
    name: str
    steps: list[Step] = field(default_factory=list)


@dataclass
class Plan:
    slug: str
    title: str
    header: dict[str, str]
    current: dict[str, str]
    waves: list[Wave]
    last_log: str
    has_current_state: bool

    def _field(self, key: str) -> str:
        return self.header.get(key, "")

    @property
    def status(self) -> str:
        return self._field("Status").lower()

    @property
    def owner(self) -> str:
        return self._field("Owner")

    @property
    def approved(self) -> str:
        return self._field("Approved")

    @property
    def updated(self) -> str:
        return self._field("Updated")

    @property
    def branch(self) -> str:
        value = self._field("Branch")
        quoted = re.search(r"`([^`]+)`", value)
        return quoted.group(1) if quoted else (value.split() or [""])[0]

    @property
    def steps(self) -> list[Step]:
        return [step for wave in self.waves for step in wave.steps]

    def progress(self) -> tuple[int, int]:
        """(settled, total): done and dropped steps count as settled."""
        steps = self.steps
        return sum(s.state in ("done", "dropped") for s in steps), len(steps)

    @property
    def is_owned(self) -> bool:
        return self.owner.lower() not in ("", "unassigned")


def _clean(value: str) -> str:
    return re.sub(r"<!--.*?-->", "", value).strip()


def parse_plan(text: str, slug: str) -> Plan:
    title, header, current, waves, log = "", {}, {}, [], []
    section, has_current, last_key, step = "", False, None, None
    for raw in text.splitlines():
        line = raw.rstrip()
        if line.startswith("# ") and not title:
            title = line[2:].strip()
            continue
        if line.startswith("## "):
            section = line[3:].strip().lower()
            has_current = has_current or section == "current state"
            last_key, step = None, None
            continue
        if line.startswith("### ") and section == "waves":
            waves.append(Wave(line[4:].strip()))
            step = None
            continue
        if section == "":
            match = HEADER_RE.match(line)
            if match:
                header[match.group(1)] = _clean(match.group(2))
        elif section == "current state":
            match = HEADER_RE.match(line)
            if match and match.group(1) in CURRENT_KEYS:
                last_key = CURRENT_KEYS[match.group(1)]
                current[last_key] = _clean(match.group(2))
            elif last_key and line.startswith("  ") and line.strip():
                current[last_key] = (current[last_key] + " " + line.strip()).strip()
            elif not line.strip() or line.startswith("- "):
                last_key = None if line.startswith("- ") else last_key
        elif section == "waves" and waves:
            match = STEP_RE.match(line)
            if match:
                step = Step(match.group(2), STATE[match.group(1)], match.group(3).strip(), waves[-1].name)
                waves[-1].steps.append(step)
            elif step and line.startswith("      ") and line.strip():
                step.text = (step.text + " " + line.strip()).strip()
            else:
                step = None
        elif section == "log" and line.startswith("- "):
            log.append(line[2:].strip())
        elif section == "log" and log and line.startswith("  ") and line.strip():
            log[-1] += " " + line.strip()
    return Plan(slug, title, header, current, waves, log[-1] if log else "", has_current)


def check_plan(plan: Plan, folder: str, require_dated_folder: bool = True) -> list[str]:
    """Problems that make a plan unreadable for the next agent; [] when valid."""
    problems = []
    if require_dated_folder and not FOLDER_RE.match(folder):
        problems.append(f"folder '{folder}' is not <YYYY-MM-DD>-<kebab-slug>")
    if not plan.title:
        problems.append("missing '# <Title>' line")
    for key in HEADER_FIELDS:
        if key not in plan.header:
            problems.append(f"header line '- **{key}:**' is missing")
    if plan.status not in STATUSES:
        problems.append(f"unknown status '{plan.status}' (expected one of: {', '.join(STATUSES)})")
    if plan.status in NEEDS_APPROVAL and not plan.approved:
        problems.append(f"status '{plan.status}' needs an 'Approved:' value (who, date)")
    if plan.status == "in progress" and not plan.owner:
        problems.append("status 'in progress' needs an 'Owner:' (an id, or 'unassigned')")
    if "Updated" in plan.header and not DATE_RE.match(plan.updated):
        problems.append(f"'Updated:' is not YYYY-MM-DD: '{plan.updated}'")
    if plan.status in OPEN and not plan.has_current_state:
        problems.append("missing '## Current state' block")
    seen, dupes = set(), []
    for step in plan.steps:
        if step.id in seen:
            dupes.append(step.id)
        seen.add(step.id)
    if dupes:
        problems.append(f"duplicate step ids: {', '.join(dupes)}")
    if plan.status == "done":
        open_steps = [s.id for s in plan.steps if s.state in ("pending", "in_progress")]
        if open_steps:
            problems.append(f"status 'done' with open steps: {', '.join(open_steps)}")
    return problems


def load_plans(plans_dir: Path) -> list[Plan]:
    plans = []
    if not plans_dir.is_dir():
        return plans
    for folder in sorted(p for p in plans_dir.iterdir() if p.is_dir()):
        path = folder / "plan.md"
        if path.is_file():
            plans.append(parse_plan(path.read_text(encoding="utf-8"), folder.name))
    return plans


def ordered(plans: list[Plan], open_only: bool = False) -> list[Plan]:
    rank = {status: i for i, status in enumerate(OPEN)}
    chosen = [p for p in plans if not open_only or p.status in OPEN]
    return sorted(chosen, key=lambda p: (rank.get(p.status, len(OPEN)), p.slug))


def parse_queue(text: str) -> list[str]:
    items = []
    for line in text.splitlines():
        if not line.startswith("|") or line.startswith("|---"):
            continue
        cell = line.split("|")[1].strip()
        if cell.lower() == "item" or not cell:
            continue
        items.append(re.sub(r"\s+", " ", cell.replace("**", "")).strip())
    return items


# --- git history -------------------------------------------------------------


@dataclass(frozen=True)
class Commit:
    sha: str
    time: int
    subject: str
    plan: str | None
    steps: tuple[str, ...]

    @property
    def is_wip(self) -> bool:
        return self.subject.lower().startswith(("wip(", "wip:", "wip "))


def _git(repo: Path, *args: str) -> str | None:
    try:
        result = subprocess.run(
            ["git", *args], cwd=repo, capture_output=True, text=True, encoding="utf-8", check=False
        )
    except OSError:
        return None
    return result.stdout if result.returncode == 0 else None


def refs_for(repo: Path, slug: str) -> list[str]:
    """Existing refs that can hold a plan's commits: HEAD, main, and its branch."""
    candidates = ["HEAD", "main", "origin/main", f"plan/{slug}", f"origin/plan/{slug}"]
    return [ref for ref in candidates if _git(repo, "rev-parse", "--verify", "--quiet", ref + "^{commit}")]


SEP, END = "\x1f", "\x1e"
LOG_FORMAT = SEP.join(["%H", "%ct", "%s", "%B"]) + END
# Read from the whole message, not git's trailer block: git only treats the
# last paragraph as trailers, and a blank line before Co-Authored-By hides them.
# Only whole lines holding a dated slug or a list of step ids count, so prose
# such as "Plan:/Step: lines are read …" in a commit body never matches.
PLAN_LINE = re.compile(r"^Plan:[ \t]*(\d{4}-\d{2}-\d{2}-[a-z0-9]+(?:-[a-z0-9]+)*)[ \t]*$", re.M)
STEP_LINE = re.compile(r"^Step:[ \t]*(S\d+\.\d+(?:[ \t]*,[ \t]*S\d+\.\d+)*)[ \t]*$", re.M)


def read_commits(repo: Path, refs: list[str]) -> list[Commit]:
    if not refs:
        return []
    out = _git(repo, "log", f"--format={LOG_FORMAT}", *refs, "--")
    if out is None:
        return []
    commits = []
    for record in out.split(END):
        parts = record.strip("\n").split(SEP)
        if len(parts) != 4 or not parts[0]:
            continue
        sha, when, subject, body = parts
        plans = PLAN_LINE.findall(body)
        steps = tuple(
            step_id for line in STEP_LINE.findall(body) for step_id in STEP_ID_RE.findall(line)
        )
        commits.append(Commit(sha, int(when), subject, plans[-1] if plans else None, steps))
    return commits


def plan_file_time(repo: Path, path: Path, refs: list[str]) -> int | None:
    if not refs:
        return None
    out = _git(repo, "log", "-1", "--format=%ct", *refs, "--", path.as_posix())
    return int(out.strip()) if out and out.strip() else None


def last_activity(repo: Path, slug: str, path: Path, refs: list[str]) -> int | None:
    times = [plan_file_time(repo, path, refs)]
    branch_refs = [r for r in refs if r.endswith(f"plan/{slug}")]
    if branch_refs:
        out = _git(repo, "log", "-1", "--format=%ct", *branch_refs, "--")
        times.append(int(out.strip()) if out and out.strip() else None)
    known = [t for t in times if t is not None]
    return max(known) if known else None


def is_stale(plan: Plan, last: int | None, now: int) -> bool:
    """An owned, in-progress plan with no commit for 24 hours (AGENTS.md §4.7)."""
    if plan.status != "in progress" or not plan.is_owned or last is None:
        return False
    return now - last > STALE_AFTER_S


def resume(plan: Plan, commits: list[Commit], plan_file_time: int | None) -> dict:
    """Steps with the commits that completed them, wip work, and mismatches."""
    mine = [c for c in commits if c.plan == plan.slug]
    done_by: dict[str, list[str]] = {}
    for c in mine:
        if not c.is_wip:
            for step_id in c.steps:
                done_by.setdefault(step_id, []).append(c.sha)
    steps, mismatches = [], []
    for step in plan.steps:
        shas = done_by.get(step.id, [])
        steps.append({"id": step.id, "state": step.state, "text": step.text, "commits": shas})
        if step.state == "done" and not shas:
            mismatches.append(f"{step.id} is ticked but no commit names it in a 'Step:' trailer")
        if step.state in ("pending", "in_progress") and shas:
            mismatches.append(f"{step.id} is not ticked but commit {shas[0][:10]} completed it")

    def brief(c: Commit) -> dict:
        return {"sha": c.sha, "time": c.time, "subject": c.subject, "steps": list(c.steps)}

    newer = [] if plan_file_time is None else [c for c in mine if c.time > plan_file_time]
    return {
        "steps": steps,
        "wip": [brief(c) for c in mine if c.is_wip],
        "newer": [brief(c) for c in newer],
        "mismatches": mismatches,
    }


# --- command line ---------------------------------------------------------------

MARK = {"pending": "[ ]", "in_progress": "[~]", "done": "[x]", "dropped": "[-]"}


def _summary(plan: Plan, stale: bool) -> dict:
    settled, total = plan.progress()
    return {
        "slug": plan.slug,
        "title": plan.title,
        "status": plan.status,
        "owner": plan.owner,
        "approved": plan.approved,
        "updated": plan.updated,
        "branch": plan.branch,
        "steps_settled": settled,
        "steps_total": total,
        "next": plan.current.get("next", ""),
        "last_log": plan.last_log,
        "stale": stale,
    }


def _find(plans: list[Plan], key: str) -> Plan | None:
    key = Path(key).parent.name if key.endswith("plan.md") else Path(key).name
    exact = [p for p in plans if p.slug == key]
    if exact:
        return exact[0]
    partial = [p for p in plans if key in p.slug]
    return partial[0] if len(partial) == 1 else None


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("plan", nargs="?", help="a plan's folder name (or a unique part of it)")
    parser.add_argument("--open", action="store_true", help="only draft, approved, and in-progress plans")
    parser.add_argument("--check", action="store_true", help="validate every plan; exit 1 on problems")
    parser.add_argument("--json", action="store_true")
    parser.add_argument("--plans-dir", type=Path, default=PLANS_DIR)
    parser.add_argument("--repo", type=Path, default=REPO_ROOT)
    args = parser.parse_args(argv)
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")

    plans = load_plans(args.plans_dir)

    if args.check:
        failures = {p.slug: check_plan(p, p.slug) for p in plans}
        failures = {slug: probs for slug, probs in failures.items() if probs}
        if args.json:
            print(json.dumps({"plans": len(plans), "problems": failures}, indent=2))
        else:
            for slug, probs in failures.items():
                for problem in probs:
                    print(f"{slug}: {problem}")
            print(f"plans checked: {len(plans)}, with problems: {len(failures)}")
        return 1 if failures else 0

    now = int(time.time())

    def activity(plan: Plan) -> tuple[list[str], int | None]:
        refs = refs_for(args.repo, plan.slug)
        path = (args.plans_dir / plan.slug / "plan.md").resolve()
        try:
            rel = path.relative_to(args.repo.resolve())
        except ValueError:
            rel = path
        return refs, last_activity(args.repo, plan.slug, rel, refs)

    if args.plan:
        plan = _find(plans, args.plan)
        if plan is None:
            print(f"plan-status: no single plan matches '{args.plan}'", file=sys.stderr)
            return 2
        refs, last = activity(plan)
        rel = (args.plans_dir / plan.slug / "plan.md").resolve().relative_to(args.repo.resolve())
        view = resume(plan, read_commits(args.repo, refs), plan_file_time(args.repo, rel, refs))
        stale = is_stale(plan, last, now)
        if args.json:
            print(json.dumps({**_summary(plan, stale), "current": plan.current, "refs": refs, **view}, indent=2))
            return 0
        settled, total = plan.progress()
        print(f"{plan.title}  [{plan.slug}]")
        print(f"  status: {plan.status}{'  (STALE: no commit for 24 h)' if stale else ''}")
        print(f"  owner: {plan.owner or '-'}   branch: {plan.branch or '-'}   steps: {settled}/{total}")
        print(f"  refs searched: {', '.join(refs) or 'none (no git history)'}")
        print("\nCurrent state")
        for key, label in (("next", "Next"), ("wip", "Work in progress"), ("verify", "Verify"), ("notes", "Notes")):
            if plan.current.get(key):
                print(f"  {label}: {plan.current[key]}")
        wave = None
        for step, info in zip(plan.steps, view["steps"]):
            if step.wave != wave:
                wave = step.wave
                print(f"\n{wave}")
            shas = ", ".join(s[:10] for s in info["commits"])
            print(f"  {MARK[step.state]} {step.id} {step.text[:90]}{'  <- ' + shas if shas else ''}")
        for title, key in (("wip commits", "wip"), ("Commits newer than the plan file", "newer")):
            if view[key]:
                print(f"\n{title}:")
                for c in view[key]:
                    print(f"  {c['sha'][:10]} {c['subject']}")
        if view["mismatches"]:
            print("\nMismatches (trust commits over ticks, AGENTS.md §4.7):")
            for problem in view["mismatches"]:
                print(f"  - {problem}")
        return 0

    chosen = ordered(plans, open_only=args.open)
    summaries = [_summary(p, is_stale(p, activity(p)[1], now)) for p in chosen]
    queue_path = args.plans_dir / "maintainer-queue.md"
    queue = parse_queue(queue_path.read_text(encoding="utf-8")) if queue_path.is_file() else []
    if args.json:
        print(json.dumps({"plans": summaries, "maintainer_queue": queue}, indent=2))
        return 0
    if not summaries:
        print("No plans." if not args.open else "No open plans.")
    for s in summaries:
        flag = "  STALE" if s["stale"] else ""
        print(f"{s['status']:<12} {s['slug']}  ({s['steps_settled']}/{s['steps_total']} steps, owner {s['owner'] or '-'}){flag}")
        if s["status"] in OPEN and s["next"]:
            print(f"{'':<12}   next: {s['next'][:110]}")
    if queue:
        print(f"\nMaintainer queue ({len(queue)}): docs/plans/maintainer-queue.md")
        for item in queue:
            print(f"  - {item[:110]}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
