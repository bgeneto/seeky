# plan-status

Reports where Seeky development stands, read straight from
[`docs/plans/seeky-implementation-plan.md`](../../docs/archive/plans/seeky-implementation-plan.md).
Stdlib Python 3.12, offline, read-only. Internal tooling, never shipped.

```powershell
python tools/plan-status/plan_status.py          # human-readable
python tools/plan-status/plan_status.py --json   # for an orchestrator or script
```

It prints:
- the phases (§15.2) and the work packages in progress (§15.3);
- **Ready now**: work packages whose plan §7 dependencies are all Done;
- **Needs a person**: work packages tagged `[human: …]` other than
  judgments (ADR-0026 lets a model verify those);
- the §16 **Maintainer queue** (ADR-0029);
- **Settled**: work packages whose §15.1 status ends them without delivering
  them (Not triggered, Cancelled, Deferred (post-1.0), Dropped), so they never
  appear as ready or as blocked;
- any dependency it cannot read, which counts as unmet. Fix the plan rather
  than guess.

It reads only the plan. A spec named as a dependency is checked in
[`docs/specs/README.md`](../../docs/specs/README.md), not here. A decision-log
entry that starts a work package early (ADR-0029) is not visible to it until
the plan's dependency column says so; open PRs come from `gh pr list`.

```powershell
python -m unittest discover -s tools/plan-status/tests
```
