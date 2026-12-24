# 2026-12-23 — indexing lanes: what an idle engine costs

| Field | Value |
|---|---|
| Work package / spec | Plan [`2026-12-23-event-driven-lanes`](../../../plans/2026-12-23-event-driven-lanes/plan.md) / ADR-0102, SPEC-0007-R72 |
| Hypothesis | Most wake-ups of an idle engine come from the 50 ms poll of its lanes |
| Gate(s) | None of the locked budgets has the cost of an idle engine. I1 (new file to search) was watched |
| Decision | The hypothesis holds: go on with the plan |
| Commit | Before: `57b1ad4f`, which only adds the counters to `main` |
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
