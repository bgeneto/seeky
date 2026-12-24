# 2026-12-23 — indexing lanes: what an idle engine costs

| Field | Value |
|---|---|
| Work package / spec | Plan [`2026-12-23-event-driven-lanes`](../../../plans/2026-12-23-event-driven-lanes/plan.md) / ADR-0102, SPEC-0007-R72 |
| Hypothesis | Most wake-ups of an idle engine come from the 50 ms poll of its lanes, and lanes that sleep until an announcement or a deadline remove them without delaying new files |
| Gate(s) | None of the locked budgets has the cost of an idle engine. I1 (new file to search) was watched |
| Decision | Adopt. The hypothesis holds |
| Commit | Before: `57b1ad4f`, which only adds the counters to `main`. After: `38e929f3` |
| Config hash | n/a: no ranking or model configuration takes part |
| Hardware tier | Desktop, Intel Core Ultra 7 270K Plus, 64 GB, Windows 11 Pro, on mains power. Not T1, and not a laptop |

## 1. Setup

- **Program:** `seeky-bench idle --config <config> --data-dir <empty dir> --output <dir>
  --seconds 600 --samples 40`, release build. The configuration has
  `"backend": "cpu", "semantic": true`, with the text model of the application.
- **What it does:** it indexes 200 small text files in a watched folder, waits 10 s, and
  then does nothing for 600 s. After that it writes 40 files, one at a time, at different
  moments, and measures the time until each is indexed and until it has its vector.
- **Threads:** `thread_wakes.py` in the folder of the plan read the context switches of
  every thread during 500 s of the idle time. A switch is one wake-up of a waiting thread,
  or one time slice of a busy one.
- The computer was in use for other work, among it a compiler. That does not change how
  often a thread wakes up. It can change the processor time and the delays.

## 2. Before

| Thread | Wake-ups per second | Processor time, ms per minute |
|---|---:|---:|
| Semantic lane | 27.47 | 172.5 |
| Fast lane | 25.73 | 153.7 |
| Disk watch | 2.07 | 0.0 |
| Store writer | 0.05 | 1.9 |
| **All** | **55.32** | **328.1** (0.55 % of one core) |

The lanes ended 31.9 waits a second. That is less than two times 20, because the timer of
Windows rounds 50 ms up. The rest of their switches are inside a tick.

| New file | Median, ms | 95 %, ms |
|---|---:|---:|
| Indexed | 611 | 619 |
| With its vector | 682 | 724 |

600 ms of both are the wait of the watcher, which this plan does not change.

## 3. After

Same program and settings, 600 s idle and 500 s of thread counts:

| Thread | Wake-ups per second | Processor time, ms per minute |
|---|---:|---:|
| Semantic lane | 0.21 | 1.9 |
| Fast lane | 0.08 | 0.0 |
| Store writer | 0.06 | 0.0 |
| Disk watch | 0 | 0.0 |
| **All** | **0.35** (before: 55.32) | **1.9** (before: 328.1) |

The whole process used 16 ms of processor time in 600 s; before, 3,156 ms. The clock
behind these times has steps of about 16 ms, so the small values are rough.

The lanes ended 40 waits in 600 s: 37 at the 30 s safety check and 3 at a deadline. No
work was found that nobody had announced.

| New file | Before, median | After, median | Before, 95 % | After, 95 % |
|---|---:|---:|---:|---:|
| Indexed, ms | 611 | 611 | 619 | 618 |
| With its vector, ms | 682 | 629 | 724 | 639 |

New files are not slower. One run each, with other programs at work, does not support a
claim that vectors are faster. An exit took 68 ms after and 292 ms before, also one run
each.

## 4. An hour of changes

`--soak-seconds 3600`: files written, removed, and renamed, searches, pauses, and files that
another program holds, with quiet times of up to 16 s between the steps. Each step ends only
when the queue is empty.

| Lane | Announced | Deadline | 30 s check | Work nobody had announced |
|---|---:|---:|---:|---:|
| Fast | 1,247 | 114 | 6 | 0 |
| Semantic | 1,329 | 88 | 6 | 0 |

364 steps in one hour, not the 8 hours that the plan asked for. An earlier run was lost when
the session that measured it ended.

During the run, other programs used up the memory of the computer for a moment. The text
model could not be loaded, and the step went on by itself about a minute later.

## 5. What this does not show

- **The whole app.** Only the engine was measured. The window and the web view have their
  own wake-ups, which this plan does not touch.
- **Battery.** The computer is a desktop. How much longer a notebook runs is unknown. The
  check is in the maintainer queue.
- **I1 and I2** of the locked budgets, which need the corpora and a T1 host.
