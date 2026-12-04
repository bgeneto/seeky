# ADR-0059 — Plan-driven change process (supersedes 0017 decision 1 and 0029 decisions 3 and 6)

- **Status:** Accepted (maintainer decision, 2026-12-04)
- **Date:** 2026-12-04
- **Supersedes in part:** [ADR-0017](0017-spec-and-benchmark-driven-development.md)
  decision 1 (an Accepted spec before every non-trivial work package);
  [ADR-0029](0029-autonomous-agent-operation.md) decisions 3 (agents run the
  waves of work packages) and 6 (the maintainer queue in plan §16).
- **Keeps:** ADR-0017 decisions 2–4 (benchmark-driven development, bake-offs,
  evidence over assertion); ADR-0029 decisions 1 (delegated acceptance),
  2 (decide, record, continue), 4 (hardware and manual work never blocks), and
  5 (hard stops stay human).
- **Related:** [`AGENTS.md`](../../AGENTS.md) §2–§4 and §9; the plan
  [`2026-12-04-plan-driven-process`](../plans/2026-12-04-plan-driven-process/plan.md);
  the plan [template](../plans/_template.md).

## Context

ADR-0017 and ADR-0029 organised development around one phased
implementation plan: every non-trivial change was a work package (WP-x.y)
that started from an Accepted spec, and progress was one row per work
package in the plan's §15.3, with a maintainer queue in its §16. That fit
building Seeky from the proof of concept. With the engine, the desktop app,
provisioning, and the release pipeline built, it no longer fits:

- the plan listed 36 work packages "In progress", almost all waiting on
  manual checks, hardware runs, or deferred measurements, and none describing
  the work agents were doing;
- current work (performance, release fixes, OCR scheduling) was written in
  ad-hoc documents beside the plan, each with its own status format, so no
  agent could tell from the repository what was in progress;
- the per-change record checklist (plan row, phase row, next actions, spec
  index, audit, decision log) cost more than most changes, and the shared
  plan, decision log, and agent briefs conflicted under parallel edits;
- an agent cut off mid-task (a usage limit, a crash) left no record another
  agent could resume from.

## Decision

1. **The work-package plan is closed.** `seeky-implementation-plan.md` is
   archived. Every work package it lists as In progress or Not started is
   closed as **Done** (maintainer decision, 2026-12-04); nothing migrates as a
   work package. Its companion files — the agent briefs, the 2026-12-01
   repository audit, the performance optimization plan, and the decision
   log — are archived with it as history.
2. **Plans are the unit of substantial work.** Each lives in
   `docs/plans/<YYYY-MM-DD>-<slug>/plan.md`, written from
   `docs/plans/_template.md`, with a fixed, machine-readable header
   (status, owner, approved, updated, branch, records) and these sections:
   current state, context and goal, scope and non-scope, approach and
   rejected alternatives, waves of numbered steps with acceptance criteria and
   tests, affected files and public contracts, risks and rollback, open
   questions, decisions, and log. Status is one of
   `draft | approved | in progress | done | abandoned | superseded`.
3. **When a plan is required.** Before any refactor or architectural
   change; any change spanning more than three files (tests, fixtures,
   `CHANGELOG.md`, and i18n catalogs not counted); any new or upgraded
   dependency, model, dataset, or asset; any change to a public contract as
   `AGENTS.md` §4.2 lists them; any new or changed default, budget, or rule;
   and any work that is hard to undo (schema migrations, persisted formats,
   release and provisioning changes, deleting data). An obvious local fix
   needs no plan: it goes directly to `main` with its regression test.
4. **Approval.** A plan is implemented only once approved, by the
   maintainer or by a delegated acceptance reviewer under ADR-0029
   decision 1. A plan that touches a hard stop (ADR-0029 decision 5) is
   approved by the maintainer only.
5. **Specs and ADRs stay binding and change through plans.** ADR-0017
   decision 1 is replaced: a change needs an approved plan, not a new spec.
   When the change alters behavior an Accepted spec specifies, the plan
   amends that spec (requirement, named tests, version, changelog), reviewed
   like an ADR. A new spec is written only for a new subsystem or a new
   public contract that has none. When a plan hits a limit set by an
   Accepted ADR, it writes a superseding ADR in its first wave.
6. **Progress is recorded per step, in the commit that does it.** A step is
   one green commit. The commit ticks the step in the plan, rewrites the
   plan's **Current state** block (next step, work in progress, the command
   that verifies it, notes), and appends a log line. It carries the trailers
   `Plan: <YYYY-MM-DD>-<slug>` and `Step: <ids>`.
7. **Interruption and handoff.** Unfinished, non-green work is never left
   only in a working tree: it is committed as `wip` on the plan's
   `plan/<slug>` branch and pushed, with **Current state** saying what it
   holds. `main` never receives a red commit. A resuming agent trusts commits
   over ticks, verifies the last step, and takes ownership in a commit. An
   `in progress` plan with no commit for 24 hours may be taken over, with a
   log line saying so.
8. **Branches.** Direct fixes go to `main`. Plan work goes to
   `plan/<slug>` and lands by pull request, unless the approved plan's
   `Branch:` line says `main`.
9. **Decisions and the maintainer queue.** Agent decisions made under
   ADR-0029 decision 2 are recorded in the plan's **Decisions** section
   instead of a global decision log; a decision that sets a rule or default
   still gets an ADR. The maintainer queue moves from plan §16 to
   `docs/plans/maintainer-queue.md`, each item naming the plan it blocks.
10. **Status is generated, never hand-indexed.** `tools/plan-status` reads
    the plan headers and steps, maps steps to commits through the trailers,
    flags stale and inconsistent plans, and has a `--check` mode that CI
    runs.

## Consequences

- Any agent can see what is open with one command and resume an
  interrupted plan from the repository alone.
- Parallel agents conflict only on genuinely shared files (`CHANGELOG.md`,
  the ADR and spec indexes, the maintainer queue), not on a single plan.
- Specs keep their requirement statuses and enforced test names
  (`tools/spec-tests`); their "Work packages" columns become historical.
- Forbidden from now on: implementing a `draft` plan; leaving non-green work
  only in a working tree when stopping; red commits on `main`; maintaining
  a hand-written status index of plans.
- Follow-up (the plan's later waves): replace `AGENTS.md`, rewrite
  `CONTRIBUTING.md`, `README.md`, and the plan and spec indexes, create the
  maintainer queue, rewrite `tools/plan-status`, and convert the open
  indexing/OCR plan to the new format.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep the implementation plan and add new phases and work packages | Keeps one file as the conflict point for every agent and the 36 stale rows; the record checklist stays out of proportion to most changes |
| A hand-maintained status table in `docs/plans/README.md` | Every plan start and finish edits one table, so parallel agents conflict and it drifts; status generated from plan headers gives the same view without either problem |
| Drop specs and keep only plans and ADRs | Specs are the only precise statement of the built behavior and carry the enforced test names; they become contracts to amend instead of gates before every change |
| Flat `docs/plans/<slug>.md` files | Plans accumulate traces, review notes, and reports; a folder keeps them together |
| Keep the global decision log | Append-only across all work and too large to read; decisions are easier to find next to the work they belong to |
| Record progress per wave only | Progress inside a wave is lost when an agent is interrupted; per-step commits with trailers survive any interruption after the last push |

## Evidence

The plan
[`2026-12-04-plan-driven-process`](../plans/2026-12-04-plan-driven-process/plan.md)
records the maintainer's decisions D1–D5 and the handoff design D6.
