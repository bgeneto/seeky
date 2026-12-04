# ADR-0029 — Autonomous agent operation: delegated maintainer gates (amends 0017)

- **Status:** Accepted (maintainer, 2026-11-28); decisions 3 and 6 superseded by [ADR-0059](0059-plan-driven-change-process.md)
- **Date:** 2026-11-28
- **Related:** [ADR-0017](0017-spec-and-benchmark-driven-development.md),
  [ADR-0022](0022-permissive-license-gate.md),
  [ADR-0026](0026-model-verified-evaluation-judgments.md),
  [`AGENTS.md`](../../AGENTS.md) §4 and §7,
  [`agent-briefs.md`](../archive/plans/agent-briefs.md),
  [decision log](../archive/plans/decision-log.md)

## Context

Seeky is built mostly by AI agents, but the process made one human the gate
for almost every step:
- accepting each spec and ADR;
- approving each bake-off decision;
- answering every ambiguity, document conflict, missed budget, and scope
  question;
- writing the briefs for each new wave of work.

In practice the agents finished their lanes and then waited, often for
days, on approvals that the maintainer gave without changes. Phase 1 took
seven human gates (H1–H7) before any Phase 2 code could start. The
maintainer cannot supervise every step and has decided that agents should
build the software unattended from now on, keeping the human only where a
mistake cannot be undone or carries legal or financial weight.

ADR-0026 already showed the pattern: a reviewer model that is not the
author can do work that used to need a human, with provenance that makes
every decision auditable and revertible.

## Decision

1. **Delegated acceptance.** A Draft spec or a Proposed ADR becomes
   Accepted without the maintainer when an *acceptance reviewer* approves it:
   - The reviewer is an agent in a separate session that did not write or
     edit the document. A different model family is preferred when one is
     available.
   - It checks the document against the acceptance checklist in
     `AGENTS.md` §4 step 2, and records the verdict and its findings in the
     PR.
   - The status line reads
     `Accepted (delegated: <reviewer-id>, YYYY-MM-DD, ADR-0029)`. The
     reviewer ID is `llm:<model>@<revision>`, as in ADR-0026.
   - A rejected document goes back to its author with the findings. After
     two rejections, the item goes to the maintainer queue (decision 6) and
     the work around it continues.
2. **Decide, record, continue.** For a situation that used to say "stop and
   ask the maintainer" (an ambiguous spec, conflicting documents, a missed
   budget, scope beyond the named crates, a bake-off outcome, or one of the
   open decisions in plan §13), the agent:
   - chooses the option most consistent with the higher-precedence documents
     and the vision, preferring the reversible and conservative one;
   - records the choice in the [decision log](../archive/plans/decision-log.md):
     the question, the options, the choice, why, and how to revert;
   - writes an ADR, delegated-accepted under decision 1, when the choice sets
     a rule or a default;
   - continues working.
   A missed budget is reported as missed: a locked budget changes only
   through an ADR, and that ADR states the regression in its title.
3. **Agents run the waves.** The orchestrator may:
   - write the briefs for the next wave from the plan and the Accepted
     specs, in the format of `AGENTS.md` §4 "Parallel agents" rule 4;
   - start any work package whose dependencies are done;
   - merge worker PRs once CI is green, its review found no open blocking
     finding, and the records are in (`agent-briefs.md` §1).
   A worker never merges its own PR.
4. **Hardware and manual work never blocks.** Work packages marked
   **[human: hardware]**, **[human: VMs]**, or **[human: T1 access]**, and
   manual app checks, go to the maintainer queue. Agents continue with
   everything that does not depend on them. Where an approved emulation
   exists (the H3 `T1-emulated` profile), agents use it and say so in the
   report.
5. **Hard stops stay human.** Agents still stop and put the item in the
   maintainer queue, without acting, for:
   - a dependency, model, dataset, or asset whose license is not clearly
     allowed by ADR-0022, or an exception to `deny.toml`;
   - any change to [`vision.md`](../product/vision.md), to the principles
     P1–P8, or to the "Never do this" list in `AGENTS.md` §7, and any change
     to this ADR;
   - spending money; creating accounts, API keys, or signing certificates;
     publishing a release, installer, or update manifest; anything public
     and irreversible beyond pushing branches and opening or merging PRs;
   - secrets or credentials;
   - an action that needs a physical device or a person.
   Editing an Accepted ADR's decision stays forbidden; it is superseded
   instead.
6. **The maintainer queue and oversight.** Plan §16 keeps a **Maintainer
   queue** (item, options, recommendation, what it unlocks). The decision
   log and the delegated status lines make every agent decision visible.
   The maintainer may revert any of them at any time:
   - a delegated acceptance by setting the document back to Draft or
     Proposed;
   - a decision-log entry by writing the reversal as a new entry.

## Consequences

- Work no longer waits on the maintainer except for the hard stops in
  decision 5 and physical-hardware work. Phase 2 can start as soon as the
  orchestrator writes its briefs.
- `AGENTS.md` (§4 step 2, the stop list, "Parallel agents"), the specs and
  ADR indexes (who moves a status), plan §3.2 and §16, and
  `agent-briefs.md` (gates and the orchestrator's NEVER list) change to
  match.
- Unchanged: CI must be green to merge; tests are never weakened; the test
  split is never used for tuning; benchmark claims need a committed report;
  judgments still follow ADR-0026.
- Risks:
  - *Rubber-stamp review.* A reviewer that shares the author's blind spots
    can accept a weak spec. Mitigations: a separate session and a written
    checklist; a different model family when available; every acceptance is
    revertible, and the decision log keeps the trail.
  - *Drift.* Many small agent decisions can move the product away from the
    maintainer's intent. Mitigation: the vision and the principles are a
    hard stop, and the decision log is the maintainer's review surface.
- The harness that runs the agents must let the orchestrator run `gh pr
  merge` without a prompt. That is the maintainer's permission setting, not
  something agents change.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep all human gates | The run blocks on approvals the maintainer gives without changes; it does not scale |
| Remove every gate, including licenses and releases | License and release mistakes are legal or public and cannot be undone by a revert |
| Batch approvals weekly | Still blocks for days; the decision log gives the same oversight without blocking |

## Evidence

Phase 1 gates H1–H7 in [`agent-briefs.md`](../archive/plans/agent-briefs.md) and the
plan §15.3 history: every spec was accepted as drafted or with minor fixes,
while the lanes behind each gate waited.
