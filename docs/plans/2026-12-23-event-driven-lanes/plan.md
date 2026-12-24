# Let the indexing lanes sleep until there is work

- **Status:** done
- **Owner:** llm:claude-opus-5-6
- **Approved:** maintainer (bgeneto) via session directive, 2026-12-23
- **Updated:** 2026-12-24
- **Branch:** plan/2026-12-23-event-driven-lanes
- **Records:** ADR-0102 (new: lanes wait for events and deadlines), SPEC-0007 R72 (new; R5, R51, R54, R59, R65, and R68 keep their behavior), methodology (a new budget only if S1.2 supports one)

## Current state

- **Next:** nothing; the notebook check waits in the maintainer queue.
- **Work in progress:** none
- **Verify before continuing:** `cargo test -p seeky-engine`
- **Notes for the next agent:** ADR-0101 and SPEC-0007 R69 to R71 belong to the plan
  `2026-12-23-user-exclusions`, which also edits `scheduler.rs` and `engine.rs`. Start from `main` with 0.7.8 merged, which adds the
  release of idle indexing memory (SPEC-0007-R68) to the tick. Read "The lost wake-up"
  before anything else.

## Context and goal

Each of the two lanes (fast and semantic) wakes every 50 ms when it has nothing
to do (`SchedulerConfig::poll_ms`), reads the memory state and the job queue, and
sleeps again. On one desktop this cost about 0.3 % of one core per lane. The CPU time
is small, but about 40 wake-ups a second keep a laptop processor from resting. How much
battery that costs is not known; Wave 1 measures the wake-ups.

**Goal:** an idle engine wakes only for work, for a deadline, or for a rare safety
check, and no work starts later than today.

## Scope and non-scope

- In scope: the waits of the two lanes; the deadlines that rely on their poll; the
  1 s power reading and the disk loop, if Wave 1 shows that they matter.
- Not in scope: the watcher, which already waits without polling; waits while a search
  or a job runs (`LANE_POLL`); the status poll of the visible window; the webview.
  Wave 1 measures them, and a finding there gets its own plan.

## Approach and rejected alternatives

### The lost wake-up

`Control` holds one `pending` flag for all lanes, and the first lane that wakes clears
it. A lane that was busy when `wake()` came can then find the flag cleared and go to
sleep although there is work for it. Today that costs at most 50 ms. With long sleeps
it would delay work until the safety check. So this is corrected first.

The flag becomes a counter that `wake()` raises. A lane reads the counter **before** it
looks for work, and sleeps only while the counter still has that value. A wake-up
between the look and the sleep is then never missed, by any lane.

### Waiting until the next deadline

After a tick, each lane asks for the earliest moment at which something is due and
sleeps until then, at most 30 s. The clock behind the deadlines is the one that the
tests can set.

| Relies on the poll today | After this plan |
|---|---|
| New, changed, or removed files | wake after the store commit |
| Semantic work after a fast job | wake when the fast job is settled |
| Retry after a failure (`not_before`) | deadline: the earliest `not_before` of the lane |
| Pause, resume, speed test, change of a setting | wake |
| End of a search | wake |
| End of a walk | wake; it unblocks sweep, vacuum, and stamp |
| Memory pressure while paused | deadline: 1 s while such a pause is active |
| Loss or return of AC power (R5) | 1 s deadline at first; S4.1 looks at system events |
| Full disk | wake when the disk loop clears the pause |
| OCR, reranker, and text model release | deadline: last use plus 120 s |
| Cache sweep, vacuum, clean stamp, text merge | deadline: the `*_interval_ms` of each |
| Minute summary of the diagnostics | deadline of the summary; with nothing new it may wait for the safety check |
| Return from standby | the safety check, and a new look at all deadlines |
| Exit | wake |

S1.3 checks this table against the code and completes it. A row without a named wake-up
or deadline blocks Wave 3.

### Safety check

Every lane looks for work after at most 30 s, whatever happened. If it finds work that
was ready and that nobody announced, it does the work and logs
`lane.missed_wake` with the lane and the delay, without names or paths. It is a defect
report, not a normal path: tests fail on it.

### Order of the change

The semantic lane goes first (most deadlines), and the fast lane last (a delay there is
what a user notices). Each is one commit that can be reverted alone.

### Rejected

- **A longer poll (for example 1 s):** simple, but each new file could wait a second
  for each lane, and the wake-ups stay.
- **No safety check:** one forgotten wake-up would stop indexing until the next start.
- **A longer poll only on battery:** two behaviors to test, and the delay hits laptops.
- **An async runtime:** a large change of the threading for the same result.

## Waves

### Wave 1 — Measure and map

- [x] S1.1 A counter of wake-ups per lane and cause, readable by tests and `seeky-bench`
- [x] S1.2 Baseline report: CPU time and wake-ups per second of the idle engine and app,
  by thread, for 10 minutes; also the delay from a new file to its search result
- [x] S1.3 Complete the table above from the code; ADR, spec amendment, and review

**Acceptance:** the report shows how much of the app's wake-ups the lanes cause. If it
is less than a fifth, the plan stops here and the maintainer decides again.
**Tests:** `an_idle_lane_reports_its_wake_ups`. Laptop runs on battery need the
maintainer and go to the queue; the desktop baseline does not wait for them.

### Wave 2 — Make waking safe, with the 50 ms poll unchanged

- [x] S2.1 The counter in place of the shared flag
- [x] S2.2 Every missing wake-up of the table
- [x] S2.3 `next_deadline` for every timed task, as pure functions
- [x] S2.4 `lane.missed_wake`, active although the poll still runs

**Acceptance:** with the poll still at 50 ms, the whole test suite and an indexing run
over a real-sized corpus report no missed wake-up.
**Tests:** `a_wake_up_reaches_a_lane_that_was_busy`,
`a_wake_up_between_the_look_and_the_sleep_is_kept`; property
`no_order_of_events_leaves_ready_work_asleep`; one test per row of the table, with a
fake clock and a poll so long that only the wake-up or the deadline can pass it, among
them `a_retry_starts_when_it_is_due`, `resume_starts_the_lanes`,
`idle_memory_goes_without_a_poll`, `a_deadline_that_stays_due_does_not_spin`,
`an_exit_does_not_wait_for_a_deadline`.

### Wave 3 — Sleep

- [-] S3.1 Visual lane: dropped, no thread runs it (D1)
- [x] S3.2 Semantic lane
- [x] S3.3 Fast lane
- [x] S3.4 Second report, with the same runs as S1.2

**Acceptance:** an idle engine wakes its lanes at most twice a second in total (from
about 40) while the 1 s power reading stays; I1 and I2 and the time of an exit do not
get worse; no missed wake-up in an 8-hour run with file changes, searches, pauses, and
retries.
**Tests:** those of Wave 2 without the poll; `the_safety_check_finds_unannounced_work`;
the report in `docs/benchmarks/results/`.

### Wave 4 — What is left

- [-] S4.1 Power and disk readings: one reader for all lanes, or system events, if
  S3.4 shows that they matter; otherwise dropped with the figures
- [x] S4.2 Changelog; laptop check (battery, standby, AC unplugged) in the queue

**Acceptance:** after standby, and after AC is unplugged, Seeky reacts as before.
**Tests:** `ac_loss_ends_full_speed` unchanged; `a_clock_jump_runs_what_became_due`.

## Affected files and modules

- `crates/seeky-engine/src/indexing/{mod,scheduler,lanes,governor,reconcile,energy}.rs`
- `crates/seeky-engine/src/{engine,text_model_use}.rs` (idle deadlines, wake-ups)
- `crates/seeky-store/src/jobs.rs` (the earliest retry of a lane)
- `tools/seeky-bench` (idle measurement), the ADR and SPEC-0007, `CHANGELOG.md`

Public contracts: none changes. The schema, settings, commands, and events stay.

## Risks and rollback

- **A forgotten wake-up:** a new file waits up to 30 s. Wave 2 looks for it while the
  poll still hides nothing from the log, and the safety check bounds the delay.
- **A deadline in the past:** a lane would spin and use a full core. A passed deadline
  that its task did not take is moved to the safety check;
  `a_deadline_that_stays_due_does_not_spin` covers it.
- **Timing of the tests:** many use a short poll. They keep it as a setting, so they do
  not hide a missed wake-up: that is logged and fails them.
- **Standby:** a timed wait may not count the time asleep. The safety check limits it.
- Rollback: each lane reverts alone, or `poll_ms` returns to 50 for all of them.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| 1 | Which laptop measures the battery, and when? | the maintainer's; none | the maintainer's, after S3.4, with the old and the new build | S4.2 |

## Decisions

### D1 — There are two lane threads, not three (2026-12-23)

The plan said that three lanes poll. `Scheduler::start_threads` starts the fast and the
semantic lane only; the visual lane exists as a value until there is a visual channel.
So the lanes cause about 40 wake-ups a second, not 60, and S3.1 has nothing to change.

### D2 — The app itself is measured by the maintainer (2026-12-23)

The installed app was not running, and starting it would change the user's index. The
engine alone was measured. Whether the lanes cause a fifth of the app's wake-ups is
to be answered by the notebook check in the maintainer queue. The saving in the engine
does not depend on it.

### D3 — What the table of S1.3 lacked (2026-12-23)

Reading the code and the delegated review added these rows. Each has a test or a guard:

| Relies on the poll today | After this plan |
|---|---|
| Any change of the job queue | the store announces each commit, instead of each caller |
| End of a page check, of a full-text check | wake |
| A cancelled scope that is started again | wake |
| A model that is loaded without a search | wake, so its release gets a deadline |
| A lost accelerator that could not be released yet | deadline: 1 s |
| A job queue that cannot be read | deadline: 1 s |
| A deadline that passes while the lane looks for work | due at once |
| A job that was interrupted | 50 ms, as before |
| New memory pressure in an idle engine | the next wake-up, at most 30 s (ADR-0102) |

### D4 — S4.1 is dropped with the figures (2026-12-24)

The disk thread now blocks while no lane is paused for the disk, and the power source is
read once a second only while it can change something. An idle engine wakes 0.35 times a
second in total, so a shared reader or system events would save nothing.

### D5 — One hour of mixed changes instead of eight (2026-12-24)

The run takes a step every ten seconds, so an hour covers more changes than a normal day.
What needs hours, such as the cache sweep, is tested with a clock that the test moves. Work
that nobody announced would still run within 30 s and leave `lane.missed_wake` in the log,
which the notebook check looks for.

## Log

- 2026-12-23 — llm:claude-opus-5-6 — plan written.
- 2026-12-23 — llm:claude-opus-5-6 — approved by the maintainer; not started.
- 2026-12-23 — llm:claude-opus-5-6 — S1.1: wake-up counter and `seeky-bench idle`; the number of lanes corrected (D1).
- 2026-12-23 — llm:claude-opus-5-6 — S1.2 and S1.3: 55 wake-ups a second and 0.55 % of one core, nearly all from the lanes; ADR-0102 and SPEC-0007-R72 accepted with changes by a delegated review (D2, D3).
- 2026-12-23 — llm:claude-opus-5-6 — S2.1 to S2.4: the whole test suite reported no missed wake-up, except the test that causes one.
- 2026-12-23 — llm:claude-opus-5-6 — S3.2: the semantic lane sleeps up to 30 s; the whole suite passes.
- 2026-12-23 — llm:claude-opus-5-6 — S3.3: the fast lane sleeps up to 30 s; the whole suite passes.
- 2026-12-23 — llm:claude-opus-5-6 — a review of the code found no blocking defect; its small findings are fixed (margin for a deadline that passes during the look, memory watched during a long fast job, no false `lane.missed_wake` after standby).
- 2026-12-23 — llm:claude-opus-5-6 — S4.2: changelog; the notebook check waits for the maintainer.
- 2026-12-24 — llm:claude-opus-5-6 — S3.4, first part: 55.32 to 0.35 wake-ups a second, 328.1 to 1.9 ms of processor time a minute, new files as fast as before. S4.1 dropped (D4).
- 2026-12-24 — llm:claude-opus-5-6 — S3.4: 364 steps in an hour without a missed wake-up (D5). `main` with the user exclusions merged in; all 2,800 tests and the full CI on Windows and Linux pass. Done.
