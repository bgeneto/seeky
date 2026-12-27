# ADR-0103 — The CPU takes over from a busy graphics card

- **Status:** Accepted (delegated: llm:claude-opus-5-6@revision-unavailable, 2026-12-24, ADR-0029; the confirming comparison of decision 1 was added and accepted by the same reviewer before landing; decision 4 superseded in part by [ADR-0125](0125-the-default-is-economical-and-full-speed-is-fast.md): in the default mode, indexing leaves a dedicated card alone)
- **Date:** 2026-12-24
- **Related:** [ADR-0016](0016-cpu-first-npu-ready-execution.md), [ADR-0053](0053-webgpu-replaces-cuda.md), [ADR-0061](0061-speed-test-methodology-and-auto-tie-rule.md), [ADR-0064](0064-memory-pressure-relief.md), [ADR-0100](0100-indexing-memory-goes-when-idle.md), SPEC-0012 R7, R8, R52 and R67 to R70, SPEC-0007 R68, SPEC-0014 R130, plan `2026-12-24-busy-gpu`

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

1. **Indexing compares the accelerator with the CPU on real batches.** After at least 10
   s and 3 batches on the accelerator, some batches run on the CPU. If the median speed
   of the CPU is at least 1.25 times that of the accelerator, it takes over. When the
   accelerator wins, this is confirmed once, after 5 more minutes of work on it, because
   another program can make the CPU look slow for a moment. After that there is a new
   comparison only when the accelerator has become slower than that against the known
   speed of the CPU. The work of the comparison is kept. The time on the accelerator
   counts on when the session is built again, because memory pressure, pauses, and rests
   rebuild it often.
2. **Taking over is handled like a failure** (ADR-0100, decisions 3 and 4): all sessions
   of the provider go, and the CPU serves until the next start or the speed test.
3. **Before a session is created on a dedicated card, its free memory is read.** With
   less than 1.5 GiB for Seeky, that load uses the CPU. The next load reads it again.
   This narrows decision 2 of ADR-0064: a session that memory pressure released is built
   again on the CPU when the card is full by then. Cards below 3 GiB are not checked,
   and neither are AMD adapters: their integrated graphics can report several GiB that
   are system memory, and no signal tells them apart that we could test. Where the
   numbers are missing, decision 1 has to do.
4. **An explicit accelerator serves searches only while it is not slower.** When the
   records of the speed test show that the CPU embeds a query at least as fast, the query
   session is on the CPU. Indexing stays where the user put it. This narrows SPEC-0012-R8.
5. **The status bar says that the CPU replaces the accelerator**, why, and how to go back.
   It says so only when a restart can help: after a failure while serving, after decision
   1, and after decision 3 for the text model. An accelerator that never loaded or failed
   the parity check gives no notice.
6. **Nothing of this runs while Seeky is idle.** There is no timer, no probe, and no
   watch on the card.

Seeky never pauses because of a busy card.

## Consequences

- Indexing on a full card continues at the speed of the CPU instead of standing almost still.
- Seeky stays on the CPU after the card is free again, until the next start. The notice
  makes that visible. A load that found too little memory is the exception: a rest of two
  minutes lets the next job read it again.
- A healthy card pays for two comparisons per process and number of CPU threads (full
  speed uses another number): after 10 s and after 5 more minutes of indexing. Short work
  pays for one or none.
- All models leave the card, also OCR, which on one integrated card was about as fast
  there as on the CPU while the text model was three times slower. An explicit choice of
  such a card can cost OCR some speed until the next start. `Auto` chooses per model.
- The 10 s count only batches of at least 512 tokens. Single small files never cause a
  comparison, so on a full card they stay slow. They are small.
- While memory (RAM) is short, the indexing session goes after about one batch, so it
  never finishes its warm-up, and there is no comparison. The rests between the batches
  cost more time there than the card, and decision 3 still holds at each new session.
- The limits (10 s, 1.25, 512 tokens, 1.5 GiB, 3 GiB) are choices. The runs in the plan
  support the 512 tokens; the others are not measured optima.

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
