# ADR-0108 — Release builds do not use link-time optimization

- **Status:** Accepted (maintainer directive, 2026-12-26)
- **Date:** 2026-12-26
- **Related:** [SPEC-0001](../specs/SPEC-0001-workspace-and-crate-boundaries.md)
  R8; amends [ADR-0032](0032-release-builds-unwind-for-extraction-isolation.md)
  decision 1 (its `lto = true` only)

## Context

The release profile came from the PoC with `lto = true`. Link-time
optimization across all crates makes release builds slow and needs much
memory: the [pre-release audit](../audits/2026-12-04-pre-release-bugs-and-bottlenecks.md)
records a release build that ran out of memory next to a test run. Several
agents build in parallel on one machine, so this cost repeats.

## Decision

1. The `release` profile sets `lto = "off"`. The `profiling` profile inherits
   it.
2. `codegen-units = 1`, `opt-level = 3`, `panic = "unwind"`, and
   `strip = true` stay.
3. No build turns LTO on through a variable, a flag, or another profile
   without a new ADR.

## Consequences

- Release builds need less time and memory to link.
- Code is no longer optimized across crates, except for generic and
  `#[inline]` functions. The program can become larger and slower. Neither
  effect was measured when this was decided; no claim is made about them.
- Benchmark reports up to this date describe builds with LTO. A comparison
  with a newer build must rebuild both sides with the same profile.
- Installer size and latency are measured against the locked budgets before
  the next release; a miss is reported.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep `lto = true` | The build cost is the reason for this decision |
| `lto = "thin"` | Cheaper than full LTO, but still LTO; the maintainer asked for none |
| LTO only in the release workflow | Developers would measure a different program from the one that ships |

## Evidence

No benchmark report. The decision is a maintainer directive about build cost.
