# Plans

Every substantial change has a plan before it is implemented
([ADR-0059](../adr/0059-plan-driven-change-process.md);
[`AGENTS.md`](../../AGENTS.md) §4 says when a plan is required and how it
is worked). Obvious local fixes need none.

## Layout

```text
docs/plans/
  _template.md                    copy this to start a plan
  maintainer-queue.md             what waits for the maintainer (hard stops)
  <YYYY-MM-DD>-<slug>/
    plan.md                       the plan: header, Current state, waves, decisions, log
    …                             supporting material (traces, reviews, drafts)
```

The date is the day the plan was first written; the slug is short and
kebab-case. A plan folder is never renamed or deleted; a finished or dropped
plan keeps its folder with a terminal status.

## Status

Each plan's header carries its status:

| Status | Meaning |
|---|---|
| `draft` | Being written or reviewed; must not be implemented |
| `approved` | Approved by the maintainer or a delegated reviewer (ADR-0029); ready to start |
| `in progress` | Has an owner working it; **Current state** says what is next |
| `done` | Every step ticked and every wave's acceptance met |
| `abandoned` | Dropped; the log says why |
| `superseded` | Replaced by another plan, named in the log |

There is no hand-maintained index: list the plans and their status, or see
one plan's steps with the commits that completed them, with
[`tools/plan-status`](../../tools/plan-status/README.md):

```powershell
python tools/plan-status/plan_status.py          # all plans, open first
python tools/plan-status/plan_status.py <slug>   # resume view of one plan
```

## Steps and commits

Steps are numbered `S<wave>.<n>` and never renumbered. A step is one green
commit that ticks it in the plan, rewrites **Current state**, adds a log
line, and carries the trailers `Plan: <YYYY-MM-DD>-<slug>` and
`Step: <ids>`. To see a plan's history:

```powershell
git log --grep "Plan: 2026-12-04-plan-driven-process"
```

Interrupted or handed-off plans are resumed by the procedure in
[`AGENTS.md`](../../AGENTS.md) §4.7.

## History

The phased work-package plan (phases 0–10, WP-x.y), its agent briefs, the
2026-12-01 repository audit, the performance plan, and the global decision
log are closed and archived in [`../archive/plans/`](../archive/README.md).
