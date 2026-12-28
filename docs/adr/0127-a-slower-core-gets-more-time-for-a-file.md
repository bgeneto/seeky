# ADR-0127 — A file that is read on a slower core gets twice the time

- **Status:** Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation); decision 3 superseded in part, for the drawing of a page for OCR, by [ADR-0128](0128-a-scanned-page-has-its-own-time-limit.md)
- **Date:** 2026-12-27
- **Supersedes in part:** [ADR-0058](0058-large-document-work-budgets.md) (decision 2, the deadline of a pass in the default mode)
- **Related:** [ADR-0125](0125-the-default-is-economical-and-full-speed-is-fast.md), SPEC-0008-R10, SPEC-0007-R77, plan `2026-12-27-economical-and-full-speed-modes` (decision D8)

## Context

One pass of the text extraction has 20 s by the clock on the wall (ADR-0058). A PDF file stops in time and goes on in a
later pass. A file whose extractor cannot return a part of its text is skipped **for good** when the time is over
(SPEC-0008-R10).

ADR-0125 moves the default mode to efficient cores with EcoQoS. The same work takes longer there. So a file that was
indexed before could be missing from the index, only because the computer saves energy.

## Decision

1. **A pass that starts while the thread plan of the mode asks for EcoQoS has 40 s, twice the usual time.** The plan is the one
   for the processor, because the extraction always runs there.
2. A pass keeps its cores, its quality of service, and its deadline when the mode changes before it ends.
3. All other limits of ADR-0058 stay. At full speed the deadline stays at 20 s. The limits of OCR (ADR-0060, SPEC-0009-R18)
   do not change.

## Consequences

- A damaged file that never ends keeps the fast lane busy for 40 s instead of 20 s in the default mode.
- A PDF file gets more pages in one pass, so it needs fewer passes.
- Forbidden: a time limit on indexing work that is chosen without a look at the slower place.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Read files outside the thread plan | A large part of the first index would stay on the performance cores |
| Read a file again on a fast core after it missed the time | The slowest files would cost 40 s and be read twice |
| Leave 20 s | Files would be lost to save energy |

## Evidence

With the text model, 4 efficient cores with EcoQoS do 90 passages/s with 3.6 cores busy (25 for each), and 8 performance
cores without it do 222 with 6.1 busy (36 for each). So the same work takes about 1.5 times as long
([report](../benchmarks/results/2026-12-27-indexing-modes/report.md), section 2). Nobody measured the extraction itself on both
kinds of core, or a laptop on battery. The factor of 2 leaves room for both.
