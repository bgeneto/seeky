# plan-status

Reports where Seeky development stands, read from the plan folders in
[`docs/plans/`](../../docs/plans/README.md)
([ADR-0059](../../docs/adr/0059-plan-driven-change-process.md)). Stdlib
Python 3.12, offline, read-only. Internal tooling, never shipped.

```powershell
python tools/plan-status/plan_status.py              # every plan, open first, and the maintainer queue
python tools/plan-status/plan_status.py --open       # only draft / approved / in progress
python tools/plan-status/plan_status.py <slug>       # resume view of one plan (a unique part of the name works)
python tools/plan-status/plan_status.py --check      # validate every plan; exit 1 on problems (CI)
python tools/plan-status/plan_status.py --json ...   # the same, machine-readable
```

**Listing** shows each plan's status, settled/total steps, owner, next step,
and `STALE` when an owned `in progress` plan has had no commit to its plan
file or `plan/<slug>` branch for 24 hours
([`AGENTS.md`](../../AGENTS.md) §4.7).

**Resume view** (`<slug>`) prints the plan's **Current state** and every step
with the commit that completed it. It also lists `wip` commits, commits newer
than the plan file, and mismatches, such as a ticked step that no commit
completed, or a commit that completed a step left unticked. When ticks and
commits disagree, trust the commits. Commits are matched by the `Plan:` and
`Step:` lines of their messages, searched on `HEAD`, `main`, `origin/main`,
and the plan's branch (local and `origin`). Without git history (a shallow
CI checkout) the view still prints, with no commits.

**`--check`** fails on any of these:
- a folder not named `<YYYY-MM-DD>-<slug>`;
- a missing title or header line;
- an unknown status;
- `approved`, `in progress`, or `done` without an `Approved:` value;
- `in progress` without an `Owner:`;
- an `Updated:` date that is not YYYY-MM-DD;
- an open plan without **Current state**;
- duplicate step ids;
- `done` with open steps.

```powershell
python -m unittest discover -s tools/plan-status/tests
```

The tests use fixture plans in `tests/fixtures/` and a throwaway git
repository; they also run `--check` over the repository's own plans.
