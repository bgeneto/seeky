# Proposed ADR-0043 record after Stage C on dev — text only, not an ADR edit

> **Proposal.** This file is written for the orchestrator to turn into an ADR
> (a new number) after the measurement. It is deliberately **not** in
> `docs/adr/` and it changes no Accepted decision. Pick exactly one outcome
> from §2 and fill every `TBD` from `report.md`; never publish a `TBD`.
>
> [ADR-0047](../../../adr/0047-release-1-0-decides-on-dev.md) makes the full
> `sdc-v2` **dev** split the deciding dataset for release 1.0. The `test` split
> stays sealed; no confirmation manifest is part of this decision. Every text
> below states "decided on `dev` only; no held-out confirmation (ADR-0047)".

## 1. What the measurement decides

[ADR-0043](../../../adr/0043-default-text-embedding-model.md) decision 4 makes
the default provisional until WP-2.6 Stage C runs; decision 5 gives the revert
rule. ADR-0047 decision 4 confirms a provisional default on `dev`. The Stage C
run compares `bekko-a8m` (baseline), `bekko-a25m`, and `granite-97m-r2` with
the same ranking config, on the same indexes apart from the model, at depth
100, on the full `sdc-v2` dev split.

The outcome is read in this order (methodology §7, ADR-0047 decision 1):

1. **Eligibility** — licence (all three pass), ONNX Runtime parity, size (D2).
2. **Constraints** — S2/I3/R3/R4 on the post-fix vector path. A candidate that
   misses a constraint is not a default, whatever its quality.
3. **Objective** — weighted nDCG@10 on `sdc-v2` dev, subject to Q2.
4. **Tie-breakers** — no new engine; image capability (none of these serves
   images); then download, RAM, throughput, integration.

A difference inside the paired 95 % CI is a **tie**. A tie confirms the
provisional default: the ADR's revert rule fires only on a *significant* loss
or a Q2 failure, never on a point estimate.

## 2. Outcome A — Stage C confirms `bekko-a8m` (proposed ADR text)

Use when `bekko-a8m` is not significantly behind any finalist on the primary
score, Q2 holds, and its cost checks are no worse than required. Fill the
numbers, assign the next ADR number, and supersede ADR-0043 (do not edit its
decision).

```markdown
# ADR-XXXX — Default text embedding model, confirmed on `dev`

- **Status:** Accepted (delegated: <reviewer-id>, YYYY-MM-DD, ADR-0029)
- **Date:** YYYY-MM-DD
- **Supersedes:** ADR-0043 (provisional default)
- **Related:** WP-2.6 Stage C; ADR-0019, ADR-0022, ADR-0037, ADR-0042,
  ADR-0047 (the deciding split); SPEC-0005 R30; SPEC-0013 R6/R22/R25;
  [Stage C report](../benchmarks/results/2026-11-30-embedding-stage-c/report.md)

## Context

ADR-0043 named `hotchpotch/bekko-embedding-v1-a8m@c721113d`, deployed as
`text-published_mixed` (130,099,924 B, SHA-256 `5f9c543…`), the provisional
default and deferred the decision to WP-2.6 Stage C. ADR-0047 makes the full
`sdc-v2` dev split the 1.0 deciding dataset; the `test` split stays sealed. That
run has now executed on dev (`<N>` evaluated queries).

## Decision

1. **The default text embedder is confirmed:** `bekko-embedding-v1-a8m` at
   `c721113d`, MIT, dimension 384, `space_id = bekko-a8m/2026.11.r1`,
   `text-published_mixed`, CPU provider, no prompts, `max_tokens = 512`. The
   record in ADR-0043 decision 1 stands; this ADR removes the "provisional"
   qualifier.
2. **Stage C evidence:** weighted nDCG@10 TBD versus `bekko-a25m` TBD
   (delta TBD, 95 % CI TBD) and `granite-97m-r2` TBD (delta TBD, CI TBD) on
   `<N>` dev queries; Q2 TBD (no slice or category beyond −2.0 points); the
   paired bootstrap seed `seeky-eval-v1`. **Decided on `dev` only; no held-out
   confirmation (ADR-0047).**
3. **No deployment change:** the pack, asset name `embed/bekko-a8m/c721113d`,
   digests, and D2 total are unchanged. Publishing stays the maintainer's
   three actions under ADR-0042.
4. **Revert rule retained:** a later significant loss on a refreshed judgment
   set, or a B1 loss under a defined B1, reopens this decision through a
   superseding ADR; it never changes the model silently.
5. **Mid tier:** still unresolved and out of scope; resolving it is a new
   predeclared run, not an amendment.

## Consequences

- WP-2.6 Stage C is Done for the compact tier; WP-2.12 can claim the default
  as confirmed on dev rather than provisional. The 1.0 default has no held-out
  confirmation (ADR-0047); a post-1.0 `test` audit is optional.
- No index is rebuilt: the artifact and space did not change.
- The `exact_identifier`, `known_item`, and non-Latin findings remain
  ranking-stage work (WP-4.2/WP-4.7), not embedder findings.

## Evidence

- Stage C report and raw runs: `docs/benchmarks/results/2026-11-30-embedding-stage-c/`.
- Stage A/B: `docs/benchmarks/results/2026-11-28-embedding-bakeoff/`.
- Split rule: ADR-0047.
```

## 3. Outcome B — a finalist beats `bekko-a8m` significantly (proposed ADR text)

Use only when a candidate is ahead of `bekko-a8m` by more than the CI of the
paired difference on dev **and** passes every constraint. If the winner is
`granite-97m-r2`, the ADR must also resolve the fp16 CPU cost (S2/I3): a
quality win on a graph that misses I3/S2 is not a default under methodology §7.

```markdown
# ADR-XXXX — Default text embedding model after Stage C on `dev`

- **Status:** Accepted (delegated: <reviewer-id>, YYYY-MM-DD, ADR-0029)
- **Date:** YYYY-MM-DD
- **Supersedes:** ADR-0043
- **Related:** WP-2.6 Stage C; ADR-0019, ADR-0022, ADR-0037, ADR-0042,
  ADR-0047; SPEC-0005 R30;
  [Stage C report](../benchmarks/results/2026-11-30-embedding-stage-c/report.md)

## Context

The Stage C run on the full `sdc-v2` dev split puts <winner> ahead of the
provisional default `bekko-a8m` by <delta> weighted nDCG@10 points, 95 % CI
[<low>, <high>], with Q2 <result>. The difference is outside the CI, so it is
a loss for the provisional default under ADR-0043 decision 5. The decision is
made on dev (ADR-0047); there is no held-out confirmation.

## Decision

1. **The default text embedder is <winner>** at revision <rev>, licence
   <licence>, dimension <dim>, `space_id = <space_id>`, deployed variant
   `<variant>` (bytes <bytes>, SHA-256 <sha256>), CPU provider, pooling
   <pooling>, prompts <prompts>, `max_tokens = <n>`.
2. **New space and generation:** the vectors are not comparable with
   `bekko-a8m/2026.11.r1`; the switch is a background generation and one
   re-embed (ADR-0019 decision 7, SPEC-0006/0007), never a mixed index.
3. **Pack and release:** a new `embed/<winner>/<rev>` asset and a compiled-in
   manifest entry (ADR-0042); the release carries the switch. Publishing is
   the maintainer's three actions and is not part of this ADR.
4. **`bekko-a8m` is retained as the compact fallback** for devices where the
   winner's cost checks fail, unless that would violate D2; the mid tier stays
   unresolved.
5. **Revert rule:** this decision carries ADR-0043 decision 5 forward for the
   new default (a significant loss or Q2 failure reopens it).

## Consequences

- Size/RAM/throughput: <winner> D2 <MB>, peak RSS <MB>, I3 <passages/s>; the
  D2 budget is ADR-0037.
- One re-embed is user-visible (generation build) and is the cost of a new
  space; no document content leaves the machine.
- The licence gate (ADR-0022) must be satisfied for the shipped pack; the
  `bekko` family still needs the MIT text confirmation ADR-0043 records.

## Evidence

- Stage C report and raw runs: `docs/benchmarks/results/2026-11-30-embedding-stage-c/`.
- Stage B parity/cost: `docs/benchmarks/results/2026-11-28-embedding-bakeoff/stage-b/`.
- Split rule: ADR-0047.
```

## 4. Q2 tension to resolve in the ADR text (must not be skipped)

ADR-0043 decision 5 fires the revert on "fails gate Q2 on any language slice or
query category", while its follow-up says the B1 Q2 regressions are
ranking-stage findings (WP-4.2/WP-4.7), "explicitly not embedder findings".
Stage C can see both:

- **Relative** Q2 (this candidate versus the baseline, same ranking config):
  an embedder finding, and the revert rule should fire if the loss exceeds 2.0
  points with a CI excluding zero.
- **Absolute** Q2 (the default against the gate's bound): a ranking finding
  when every system misses it; it does not become an embedder loss because the
  embedder changed.

Proposed sentence for the new ADR, so the rule is unambiguous:

> The Stage C revert trigger is a **relative** Q2 loss: the candidate is more
> than 2.0 nDCG@10 points behind the baseline on a language slice or query
> category, with a paired 95 % CI excluding zero, using the same index,
> ranking config, and population. An absolute Q2 miss shared by every system is
> a ranking-stage finding (WP-4.2/WP-4.7) and does not fire this rule. The
> decision is on dev; there is no held-out confirmation (ADR-0047).

## 5. Proposed records (orchestrator applies; this worker does not)

### 5.1 Plan §15.3 — WP-2.6

```markdown
| 2.6 | Done | Stage 0/A/B as recorded plus Stage C on the full `sdc-v2` dev
split (ADR-0047): <N> evaluated queries, the three compact finalists, report
and raw runs in
[`benchmarks/results/2026-11-30-embedding-stage-c/`](../benchmarks/results/2026-11-30-embedding-stage-c/report.md);
ADR-XXXX (supersedes ADR-0043). | Q1/Q2 on dev <result>; `bekko-a8m`
<confirmed / superseded by X>; the decision is on dev only, no held-out
confirmation (ADR-0047); the mid tier is a new predeclared run; the execution
uses `bakeoff --judgment-set sdc-v2` (the selector landed in `b0ac63b`). No
requirement is Verified beyond what the report states. |
```

### 5.2 Plan §15.3 — WP-2.10

Use the verdict from [`adr-0033-evidence.md`](adr-0033-evidence.md); the row
must say which recipe the dense evidence selected and whether the default
changed. If nothing changed, the row stays **In progress** with the measured
tie and the remaining config-snapshot work.

### 5.3 CHANGELOG (Unreleased → Changed / Docs)

```markdown
- docs(bench): Stage C artifacts for the text embedder on `sdc-v2` **dev**
  (three compact finalists, dev deploy commands, report skeleton, the
  384/48-vs-256/32 chunking pair) under ADR-0047; no measurement is claimed.
  (`WP-2.6`, `WP-2.10`)
```

### 5.4 Decision log (one entry, after the run)

```markdown
### D-XXXX — Stage C <confirms / supersedes> the provisional embedder on dev (YYYY-MM-DD)
- By: orchestrator, WP-2.6
- Question: does `bekko-a8m` hold on the full `sdc-v2` dev split against
  `bekko-a25m` and `granite-97m-r2`?
- Options: confirm the provisional default; supersede it with the significant
  winner; revert to Stage B if no candidate is eligible.
- Chosen: <outcome>, because <primary delta and CI, Q2, cost checks>, under
  ADR-0043 decision 5, ADR-0047, and methodology §7.
- Revert: a later dev confirmation on a refreshed judgment set supersedes it.
- Links: report, ADR-XXXX, ADR-0047.
```
