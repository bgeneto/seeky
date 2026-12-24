# ADR-0102 — Idle lanes sleep until an event or a deadline

- **Status:** Accepted (delegated: llm:claude-opus-5-6@revision-unavailable, 2026-12-23, ADR-0029; accepted with changes, which are in this text)
- **Date:** 2026-12-23
- **Related:** [ADR-0071](0071-memory-footprint-and-pressure-liveness.md), [ADR-0095](0095-startup-critical-path.md), [ADR-0098](0098-a-delete-does-not-merge-the-full-text-index.md), [ADR-0100](0100-indexing-memory-goes-when-idle.md), SPEC-0007 R72 (new), R5, R50, R51, R54, R59, R65 and R68, plan `2026-12-23-event-driven-lanes`

## Context

Each indexing lane without work wakes every `poll_ms` (50 ms), and the disk-pressure
thread twice a second. Each time they read the queue and go back to sleep. The
processor time is small, but the wake-ups keep a laptop processor from resting.
An idle engine woke about 55 times a second
and used 0.5 % of one core (report `2026-12-23-idle-wake-ups`).

The lanes share one `pending` flag, and the first lane that wakes clears it. A lane
that was busy at that moment does not see the wake-up. Today the next poll hides this
within 50 ms; with a long sleep it would delay work.

Many tasks have no wake-up of their own and rely on the poll: retries, the idle release
of memory, the cache sweep, the vacuum, the clean stamp, the full-text merge, and the
power reading.

## Decision

1. **A counter replaces the flag.** A lane reads the counter before it looks for work and
   sleeps only while the counter has not moved. No order of events loses a wake-up, for
   any lane.
2. **The store announces every commit.** All ways to put a job in the queue end in a commit,
   so one place wakes the lanes, instead of each caller. A lane looks again after a commit
   at most every 50 ms, as today, so indexing in bulk does not pay for it; a direct wake-up
   is still immediate.
3. **A lane without work sleeps until its next deadline**, at most 30 s. Each timed task
   says when it is due. A deadline that had passed before the lane looked, and that its
   task did not take, does not shorten the sleep: something else holds the task, and the
   end of that is a wake-up. One that passed during the look is due at once. The
   once-a-minute diagnostics (the summary and the check for stranded files) have no
   deadline; in an idle engine they may wait for the 30 s.
4. **The 30 s are a safety check, not a mechanism.** Work that it finds and that nobody
   announced is done and logged as `lane.missed_wake`, with the lane and the delay only.
   It is a defect.
5. **The power source is read every second only while it can change something**: while the
   semantic lane has work, in full speed, or while the battery policy pauses a lane.
   Otherwise a lane reads it when it wakes up, so before it starts a job.
   As before, one reading serves for a second.
6. **Memory pressure is looked at once a second while a lane is paused for it.** An idle
   lane sees new pressure at its next wake-up, after at most 30 s. A search, a job, and a
   commit are such wake-ups, so what Seeky itself uses is seen at once.

## Consequences

- An idle engine wakes a few times a minute instead of tens of times a second.
- When *other* programs use up the memory while Seeky is idle, Seeky gives its own back up
  to 30 s later than before. The operating system can page out an idle process meanwhile.
- The power source in the status can be 30 s old while nothing is indexed. A change to full
  speed reads it again.
- Forbidden: a new timed task in a lane without a deadline; a new condition that holds a
  lane back without a wake-up at its end. Tests with a long sleep find both.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| A longer poll | Each new file could wait that long in each lane, and the wake-ups stay. |
| No safety check | One forgotten wake-up would stop indexing until the next start. |
| A longer poll only on battery | Two behaviors to test, and the delay hits laptops. |
| Power events of the operating system | One more platform interface per system, for a reading that an idle engine does not need. |
| An async runtime | A large change of the threading for the same result. |
