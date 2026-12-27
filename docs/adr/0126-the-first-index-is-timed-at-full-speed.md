# ADR-0126 — The time of the first index (I3) is measured at full speed

- **Status:** Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation; decision D1 of the plan is the maintainer's)
- **Date:** 2026-12-27
- **Supersedes in part:** [ADR-0025](0025-automatic-provider-opt-in-gpu-tier-full-speed.md) (item 7, for I3 only), [ADR-0040](0040-locked-budgets-v1.md) (the mode in which I3 is measured; its limit stays)
- **Related:** [ADR-0125](0125-the-default-is-economical-and-full-speed-is-fast.md), SPEC-0005 and SPEC-0007 (their gate tables), [methodology](../benchmarks/methodology.md) §5.2 and §8.6 (K1), plan `2026-12-27-economical-and-full-speed-modes` (decision D1 of the maintainer)

## Context

I3 says that about 100,000 passages get their first semantic index in at most 30 minutes, on the
processor alone. ADR-0025 verifies every budget in the default mode. ADR-0125 makes that mode
economical: on the measured desktop, 4 efficient cores embed 29 to 30 passages of the usual length per
second, so the same work takes about 56 minutes for the model alone.

Both cannot hold. A default that meets I3 would need about 12 efficient threads, and would save about
30 % of the power instead of about 70 %.

## Decision

1. **I3 is measured at full speed, on the processor only.** The limit stays: at most 30 minutes, 10
   as a stretch. K1 stays too: a text model must embed at least 56 passages/s on T1.
2. **Each report on I3 also gives the time of the default mode**, without a limit.
3. **All other budgets are verified in the default mode, as before.** S5 applies in
   both modes, and is missed in both today.
4. **The first index of a folder does not start full speed by itself.** The page of the folders
   offers it.

## Consequences

- A person who adds a large folder and does nothing waits longer than I3 says, with a quiet computer.
  Instant search does not wait for it: names and text are searchable first.
- The limit of 30 minutes no longer protects the default mode from becoming slower. The number of
  decision 2 is there so that a change is seen.
- Forbidden: a report that gives I3 of a run with a graphics card, or without its mode.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep I3 for the default mode | It fixes the default at a power that the maintainer finds too high |
| Start the first index of a folder at full speed | The fans would start without a question. The maintainer refused it (D1) |
| A second limit for the default mode | One desktop was measured, and a limit needs T1. It can follow when T1 numbers exist |

## Evidence

Text model alone, passages of the corpus, on one desktop: 29 to 30 passages/s with 4 efficient threads,
and 75 (74 to 75) with 24 threads, which is about 22 minutes for 100,000. Sections 3 and 5 of
[measurements.md](../plans/2026-12-27-economical-and-full-speed-modes/measurements.md). This is not a
measurement of I3: the whole engine at full speed was not timed on 100,000 passages, and T1 was not
measured. The final report of the plan does the first. An earlier projection, with an older version, missed
I3 (38 minutes, [B1](../benchmarks/results/2026-11-30-b1/report.md)).
