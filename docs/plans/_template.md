# <Title>

<!--
Copy to docs/plans/<YYYY-MM-DD>-<slug>/plan.md (the date the plan was first
written, a short kebab-case slug). Keep the header lines exactly as below:
tools/plan-status reads them. Delete these comments.
-->

- **Status:** draft <!-- draft | approved | in progress | done | abandoned | superseded -->
- **Owner:** <agent id or person working it now; "unassigned" when free>
- **Approved:** <who, YYYY-MM-DD — maintainer or delegated reviewer `llm:<model>@<rev>`; blank while draft>
- **Updated:** YYYY-MM-DD
- **Branch:** <`main` or `plan/<slug>`>
- **Records:** <ADRs and spec requirements this plan adds or changes; "none">

## Current state

<!--
Overwritten (not appended) at every checkpoint, so a new agent reads only
this block to continue. Keep it true at every pushed commit.
-->

- **Next:** <step id and exactly what to do next, e.g. "S2.3: wire OcrBackfill into reenqueue_ocr_candidates; tests already written in jobs.rs">
- **Work in progress:** <none | `wip:` commit <sha> on `plan/<slug>`: what it contains, what is broken or missing>
- **Verify before continuing:** <the cheapest command that shows the last finished step still holds, e.g. `cargo test -p seeky-store jobs::`>
- **Notes for the next agent:** <traps found, half-made decisions, anything not obvious from the code>

## Context and goal

What is wrong or missing, with evidence (logs, measurements, file:line), and
the single outcome that makes this plan done. Paths in the repo are relative;
user data stays out (no personal paths, folder names, or document content).

## Scope and non-scope

- In scope: …
- Not in scope: … (and where it goes instead, if anywhere)

## Approach and rejected alternatives

The design, at the level a reviewer needs to judge it. For each serious
alternative: what it was and why it lost. Name every Accepted ADR or spec
requirement this changes, and the ADR or spec amendment that changes it.

## Waves

Ordered. A wave is a group of steps with one acceptance gate. A **step** is
the smallest unit that lands green in **one commit**; split anything larger.
Step states:

- `- [ ] S1.2 <step>` — pending
- `- [~] S1.2 <step> — <owner>, YYYY-MM-DD` — in progress (claimed)
- `- [x] S1.2 <step>` — done, ticked in the same commit that does the work;
  that commit carries the trailers `Plan: <YYYY-MM-DD>-<slug>` and
  `Step: S1.2`, so `git log --grep "Step: S1.2"` finds it (a commit cannot
  name its own sha)
- `- [-] S1.2 <step> — <reason>` — dropped (with a Decisions entry)

Step ids never change once written; new steps get new ids (S1.4, S1.5 …)
even when inserted out of order.

### Wave 1 — <name>

- [ ] S1.1 <step>
- [ ] S1.2 <step>

**Acceptance:** observable criteria that prove the wave works.
**Tests:** named tests written first (requirement IDs where a spec applies);
benchmark gate and report path when quality or performance can change.

### Wave 2 — <name>

- [ ] S2.1 …

## Affected files and modules

Crates, apps, tools, and docs this plan touches, and the public contracts it
changes (AGENTS.md §4.2). Parallel work must not own the same paths.

## Risks and rollback

What can go wrong, how it would show, and how to undo each wave (revert,
migration down-path, setting default, feature flag).

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|

Questions only a maintainer can answer also go to
[`maintainer-queue.md`](maintainer-queue.md).

## Decisions

Choices made while working the plan (the old decision-log format, kept here
so the decision lives next to the work). Newest first; never edit one —
reverse it with a new entry.

### D1 — <question> (YYYY-MM-DD)

- By: <agent id or person>
- Options: <A>; <B>
- Chosen: <option>, because <reason citing binding documents>
- Revert: <how>

## Log

Append-only, dated, one line per checkpoint, handoff, or interruption:
who, what landed (step ids, shas), what is next. History; the **Current
state** block is what the next agent acts on.

- YYYY-MM-DD — <owner> — plan written.
