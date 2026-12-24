# ADR-0103 — The CPU takes over from a busy graphics card

- **Status:** Proposed
- **Date:** 2026-12-24
- **Related:** [ADR-0016](0016-cpu-first-npu-ready-execution.md), [ADR-0053](0053-webgpu-replaces-cuda.md), [ADR-0061](0061-speed-test-methodology-and-auto-tie-rule.md), [ADR-0100](0100-indexing-memory-goes-when-idle.md), SPEC-0012 R7, R8, R52 and R67 to R69, SPEC-0007 R68, SPEC-0014 R130, plan `2026-12-24-busy-gpu`

## Context

Seeky changes from an accelerator to the CPU only after an error. A graphics card that
other programs fill does not fail: the system moves memory to RAM, and each run takes
many times longer. The records of the speed test do not help, because they were taken
when the card was free. After a change to the CPU, nothing on the screen says so.

An explicit accelerator also serves searches, whose single short text is faster on many
CPUs than on a card (one desktop: 0.6 ms and 2 to 4 ms; single runs of the speed test, not
a benchmark).

An idle Seeky must stay idle (maintainer direction, 2026-12-23): no background test may
look for the moment when the card is free again.

## Decision

1. **Indexing compares the accelerator with the CPU on real batches.** After 10 s of run
   time on the accelerator, some batches run on the CPU. If the CPU has at least 1.25
   times the speed, it takes over. The comparison happens once per process and model, and
   again only when the accelerator has become slower than that against the known speed of
   the CPU. The work of the comparison is kept.
2. **Taking over is handled like a failure** (ADR-0100, decisions 3 and 4): all sessions
   of the provider go, and the CPU serves until the next start or the speed test.
3. **Before a session is created on a dedicated card, its free memory is read.** With less
   than 1.5 GiB for Seeky, that load uses the CPU. The next load reads it again. Cards
   below 3 GiB and integrated graphics are not checked. Where the system does not give the
   numbers, decision 1 has to do.
4. **An explicit accelerator serves searches only while it is not slower.** When the
   records of the speed test show that the CPU embeds a query at least as fast, the query
   session is on the CPU. Indexing stays where the user put it. This narrows SPEC-0012-R8.
5. **The status bar says that the CPU replaces the accelerator**, why, and how to go back.
6. **Nothing of this runs while Seeky is idle.** There is no timer, no probe, and no
   watch on the card.

Seeky never pauses because of a busy card.

## Consequences

- Indexing on a full card continues at the speed of the CPU instead of standing almost still.
- Seeky stays on the CPU after the card is free again, until the next start. The notice
  makes that visible. A load that found too little memory is the exception: a rest of two
  minutes lets the next job read it again.
- A healthy card pays for one comparison per process, only after 10 s of indexing.
- The 10 s count only batches of at least 2,048 tokens. Single small files never cause a
  comparison, so on a full card they stay slow. They are small.
- The limits (10 s, 1.25, 2,048 tokens, 1.5 GiB, 3 GiB) are choices, not measured optima.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Pause until the card is free | Stops work without a visible reason |
| Try the card again at growing intervals | Work while idle; rejected by the maintainer |
| Watch the memory of the card all the time | Work while idle, and memory does not say how fast the card is |
| Ask the user | A question about hardware in the middle of other work; the CPU always works |
| Take over at any difference | The change lasts until the next start, so noise must not cause it |

## Evidence

Runs on real hardware are recorded in the plan. No quality changes: both providers pass
the same parity check, and their vectors were already used together after a failure.
