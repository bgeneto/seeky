# ADR-0132 — Indexing waits a moment after a search

- **Status:** Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-28, ADR-0029; same-model-family limitation)
- **Date:** 2026-12-28
- **Related:** [ADR-0025](0025-automatic-provider-opt-in-gpu-tier-full-speed.md) (item 4: a search goes first),
  [ADR-0102](0102-idle-lanes-sleep-until-an-event-or-a-deadline.md),
  [ADR-0125](0125-the-default-is-economical-and-full-speed-is-fast.md), SPEC-0007-R6, budget S5, plan
  `2026-12-27-economical-and-full-speed-modes` (step S4.9, D10)

## Context

A lane does not start a unit of work while a search runs: a file of the fast lane, an embedding window, an OCR page. But it
starts one in the microseconds between two searches, so somebody who types has indexing beside each search. S5 allows a
search to take 1.5 times as long while Seeky indexes as without it. It was 2.0 to 2.9 in the last reports, and 3.2 to 3.9 at full
speed after a waste of time in the lanes was removed that had helped the search by accident.

Trial on one desktop, 1,200 searches without a break, p95 in ms and its ratio to the same searches without indexing (two runs for each
row and mode). The last column counts the passages without a vector in the cache, of the files that the lanes took up in that time; not all of them had their vector at the end:

| Pause after a search, longest wait | Default | Full speed | Passages taken up meanwhile |
|---|---:|---:|---:|
| none (as before) | 15.3 (2.8 to 2.9) | 18.8 (3.2 to 3.4) | about 800 and 1,240 in 14 s |
| 150 ms, 1 s | 8.3 (1.4 to 1.6) | 6.9 to 9.5 (1.2 to 1.4) | 91 to 126 in 7 to 10 s |
| 150 ms, 3 s | 7.4 to 7.8 (1.0 to 1.4) | 7.2 to 7.3 (1.3 to 1.4) | 77 to 95 in 7 s |
| 300 ms, 3 s | 7.0 (1.2) | 6.0 to 6.4 (1.0 to 1.2) | 37 to 50 in 6 to 7 s |

## Decision

1. **After a search a lane waits until no search has run for 300 ms**, and then starts its next unit. That covers the time between
   two keys of somebody who types.
2. **One unit waits at most 3 s.** They count from the moment the lane is ready to start it, searches included. Then it starts at the first
   moment without an active search, so searches without an end slow the indexing down but do not stop it.
3. **A stop, a cancel of the job, and a speed test end the wait at once**, and the unit does not start then (the speed test waits 2 s for the jobs in
   flight, SPEC-0012-R60).
4. The same holds for each speed mode and each lane, and for the first page of an OCR pass. A page that full speed draws ahead belongs to
   the unit that runs.
5. A search never waits for a lane. A unit that has begun is finished.

## Consequences

- While somebody searches without a break, indexing nearly stops. 0.3 s after the last search it goes on. The window searches only
  when somebody types or presses a key, never because something was indexed, so an open window costs nothing.
- The 10 s of an OCR pass (ADR-0060) go on during the wait, also before its first page, so a pass may end after fewer pages while somebody
  searches. It still reads one page, and no page is lost.
- S5 without a break between the searches measures an engine that indexes little. A report on S5 names the passages that were embedded meanwhile, and
  measures searches with a gap too.
- Forbidden: a search of the engine itself, for a measurement or a cache, that counts as a search of a person and holds the lanes.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Report the miss and change nothing | The budget was missed in each report, and Wave 4 of the plan made it worse at full speed |
| Take back the change that uncovered it | Each job would wait 8 ms for nothing again, also when nobody searches |
| Fewer threads while somebody searches | A session has its threads for its life; to build another one costs more than the wait |
| A shorter pause or a shorter limit | 150 ms and 1 s missed the budget in one of four runs, and 150 ms is less than a slow typist needs |

## Evidence

- Plan `2026-12-27-economical-and-full-speed-modes`, D10; the report of step S5.1 measures it again.
