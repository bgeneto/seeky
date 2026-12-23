# 2026-12-23 — startup and status: a 4.59M-passage index, after Waves 1 and 2

| Field | Value |
|---|---|
| Work package / spec | Plan [`2026-12-22-large-index-responsiveness`](../../../plans/2026-12-22-large-index-responsiveness/plan.md), Waves 1 and 2 / ADR-0096, SPEC-0006, SPEC-0007 |
| Hypothesis | With nothing proportional to the passages on the open path, `Engine::open` stays within R5 at this size, after a clean stop and after a kill |
| Gate(s) | R5 (cold start ≤ 1.5 s) |
| Decision | `Engine::open` is within 1.5 s in both cases on this machine. The status read is still about 4 s and is left to Wave 3 |
| Commit | Product code of `28008c87`, measuring program of `cbdc5126` |
| Config hash | n/a: no ranking or model configuration takes part |
| Hardware tier | The machine of the [baseline](../2026-12-23-large-index-baseline/report.md): Windows 11 desktop, 24 logical processors, NVMe volume; no GPU, model, or runtime is used |

## 1. Setup

The store, the two programs, and the meaning of clean and unclean are those of
the baseline, on the same files. The engine was opened twice in each state, one
process per run, with the file system cache warm. `large_open` now also times
three searches (20 hits each) after the open, waits after an unclean stop until
the lanes are released, and searches again.

## 2. Results

### Opening

| Step | Clean before, ms | Clean after, ms | Unclean before, ms | Unclean after, ms |
|---|---:|---:|---:|---:|
| Store open | 2,227 | 6, 5 | 49,014 | 11, 11 |
| First health value | n/a | 31, 28 | n/a | 26, 25 |
| **`Engine::open`, total** | **5,954** | **50, 48** | **53,606** | **56, 51** |

The baseline did not time the first health value by itself; with the rest of
`Engine::open` it took 3,727 ms (clean) and 4,592 ms (unclean).

### Work that now runs after the open

| Work | Clean, ms | Unclean, ms |
|---|---|---|
| Vector segment checksums | 1,035, 552 | after the page check, not timed |
| Page check without FTS5 | not owed | 8,926, 10,128 |
| Lanes seen released, from the start of the open | at once | 10,514, 11,451 |
| Shutdown | 459, 394 | 489, 318 |

The program looks for the release only after its `index_control.status` call, so
those two values are upper bounds; the page check itself is timed exactly. The
unclean runs closed the engine while the FTS5 check was still running, so
its duration is not known from this report.

### While the checks run

| Call | Clean, ms | Unclean, from the open on, ms | Unclean, after the release, ms |
|---|---|---|---|
| Search, run 1 | 2,017, 2,052, 1,973 | 2,106, 2,025, 2,008 | 2,658, 1,878, 1,868 |
| Search, run 2 | 1,958, 1,913, 1,878 | 2,062, 2,139, 2,236 | 3,232, 2,162, 2,073 |
| `list_roots` | 9, 8 | 9, 12 | not timed |
| `status` | 149, 149 | 182, 203 | not timed |
| Class switch | 1, 0, 2, 0 | 2, 0, 1, 0 | not timed |
| `index_control.status` | 3,997, 3,873 | 4,126, 4,747 | not timed |

The FTS5 check was still running in the last column. The page check ended during
the `index_control.status` call of the unclean runs.

Before, a class switch took 19 and 250 ms (clean) and 20 and 263 ms (unclean),
and `index_control.status` 3,834 and 4,782 ms.

## 3. Analysis

- The open no longer grows with the passages: what is left is reading settings
  and the first health value.
- After a kill, search answers during the whole check. Its first query after the
  lanes are released is slower than the others, 2.7 and 3.2 s.
- `index_control.status` still scans for the coverage. It no longer holds back
  the window, the folder list, or a switch, and Wave 3 replaces the scan.
- A search over this store takes about 2 s. Search was not timed on 0.7.6, so
  this report makes no claim about a change. The two query words come from a
  synthetic vocabulary and match far more passages than usual words would.

Threats to validity: those of the baseline (one fast machine, a warm cache, no
indexing at the same time, a synthetic vocabulary, roots that do not exist on
disk), and two runs per state. The time to a usable window also includes the
WebView and the shell, which these programs do not start; the plan's manual check
covers it. On a slow disk with a cold cache the page check takes longer, and
indexing waits for it, but the open does not.

## 4. Decision and follow-ups

Waves 1 and 2 meet their acceptance: `Engine::open` is under 1.5 s after a clean
stop and after a kill. Wave 3 of the plan addresses the status read.

## 5. Reproduction

```powershell
cargo run --release -p seeky-store --example large_store -- build <dir>
cargo run --release -p seeky-engine --example large_open -- <dir>
cargo run --release -p seeky-engine --example large_open -- <dir> --unclean
```
