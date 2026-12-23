# 2026-12-23 — status and semantic lane: a 4.59M-passage index, after Wave 3

| Field | Value |
|---|---|
| Work package / spec | Plan [`2026-12-22-large-index-responsiveness`](../../../plans/2026-12-22-large-index-responsiveness/plan.md), Wave 3, steps S4.1 and S4.2 / ADR-0097, SPEC-0006, SPEC-0007 |
| Hypothesis | With the status kept in rows, one status read stays within R7 while the store is being written, and the writer is not slower for it |
| Gate(s) | R7 (status read while writing, p95 ≤ 50 ms), R5 (cold start ≤ 1.5 s) |
| Decision | R7 is **met**, in one of three runs by less than 1 ms. R5 is **met**, also at the first start with a 0.7.7 index. The writer's rate is a tie |
| Commit | Status and writer: `05ca1925`. Starts and semantic lane: `5a87aae1`. The start after a kill with a 0.7.7 index: `916787de`. "Before" is the library of `v0.7.7` under the same measuring program |
| Config hash | n/a: no ranking or model configuration takes part |
| Hardware tier | The machine of the [baseline](../2026-12-23-large-index-baseline/report.md): Windows 11 desktop, 24 logical processors, NVMe volume; no GPU, model, or runtime is used |

## 1. Setup

- **Store:** the synthetic store of the baseline, built again with partial,
  skipped, and OCR files (plan decision D8): 5 roots, 133,170 files with
  passages, 26,631 skipped files, 4,588,446 passages, 4,169,174 embedded. The
  backlog is 6,657 fast jobs, all for skipped files that the first start queues
  again, and 19,341 semantic jobs. "Before" uses a copy at schema v14, "after"
  one at v15.
- **Status while writing:** `large_store write` commits small files with their
  vectors, first alone (ten samples), then while another thread reads the status
  over and over. The two versions ran in turn, three times each. The processor
  load was 6 to 8% before each run.
- **Starts:** `large_open`, one run per state.
- **Semantic lane:** `large_open --embed` runs the engine's own lanes for 30
  seconds, after 10 seconds of warm-up, with a model that answers at once. The
  two builds differ only in the query of section 3 and ran in turn on one store.

A value after ± is the 95% confidence interval of the ten samples of that run.

## 2. Status

### While the store is being written

| Run | Status p50, ms | p95, ms | Max, ms | Reads | Files/s, writer alone | Files/s, with status reads |
|---|---:|---:|---:|---:|---:|---:|
| Before, 1 | 10,252.6 | 11,166.0 | 12,773.0 | 6 | 27.0 ± 1.7 | 28.6 |
| Before, 2 | 7,646.6 | 7,888.5 | 7,968.0 | 8 | 31.3 ± 1.2 | 28.9 |
| Before, 3 | 7,306.8 | 7,416.5 | 7,475.7 | 9 | 26.0 ± 1.1 | 25.5 |
| After, 1 | 13.6 | 31.7 | 50.0 | 100 | 26.0 ± 3.7 | 41.0 |
| After, 2 | 18.6 | 49.3 | 54.4 | 100 | 35.9 ± 0.9 | 34.6 |
| After, 3 | 14.6 | 29.4 | 55.0 | 100 | 32.4 ± 2.4 | 39.5 |

With six to nine reads, the p95 of "before" is close to its maximum.

An earlier pair of runs, on `916787de` and with another program indexing on the
same computer, **missed** R7: p95 72.4 and 61.3 ms. Counting the finished jobs
was 11 of the 16 ms of a read; `900deb1d` stopped that.

### Each read, nothing else running

| Read | After, ms (last four of five samples) |
|---|---|
| `list_roots` | 3.6 to 3.9 |
| `counts` | under 0.1 |
| `job_backlog` | 1.4 to 1.5 |
| `queued_since` | 0.9 |
| `coverage` | 3.8 to 4.0 |
| `root_coverage` | under 0.1 |

In 0.7.7, earlier the same day, `coverage` took 3,631 to 3,682 ms,
`root_coverage` 1,640 to 1,686 ms, and `counts` 104 to 118 ms.

### Starting

| Start | `Engine::open`, ms | Lanes released after, ms | Counted after, ms | Status, p50 / p95 / max, ms |
|---|---:|---:|---:|---|
| 0.7.7 index, stopped cleanly | 453 | at once | 23,926 | counting: 2.6 / 3.3 / 54.1; then 5.8 / 6.5 / 6.7 |
| 0.7.7 index, killed | 211 | 42,977 | 67,137 | counting: 18.5 / 20.6 / 35.5; then 16.5 / 16.9 / 18.4 |
| v15 index, stopped cleanly | 52 | at once | already counted | 5.3 / 7.1 / 7.3 |
| v15 index, killed | 48 | 42,758 | already counted | 5.3 / 5.7 / 6.0 |

- The second row was measured before `900deb1d`, so its status reads still count
  the finished jobs. The store was then no longer at v14, so it was not repeated.
- The first status of the whole engine took 1,169 ms in the second row and 202 ms
  in the first; in the others 5 and 6 ms.
- A class switch answered within 16 ms in every state.

## 3. Semantic lane (S4.2)

Time of each read that a lane makes, with the backlog above:

| Read | Before the fix, ms | After the fix, ms |
|---|---|---|
| Choose the next fast job | 0.1 | 0.1 |
| Choose the next semantic job | 0.2 | 0.1 to 0.2 |
| Jobs that fill the batch | 0.6 to 0.8 | 0.6 to 1.0 |
| **Passages of the first file of a batch** | **1,389 to 1,412**, first 12,410 | 0.4 to 12.7, first 152 |
| Files without a job, once a minute when idle | 2,258 to 2,275 | 2,049 to 2,256 |

The first sample, with a cold cache, is left out unless it is named. The slow
part was `indexed_passage_ids_for_file`: SQLite read all vectors of the index to
answer for one file. The lane asks once per batch. `5a87aae1` starts from the
passages of the file.

| Run, in this order | Passages/s | Files/s | Files left at the end |
|---|---:|---:|---:|
| Old query, 1 | 161 | 6.5 | 19,124 |
| New query, 1 | 3,766 | 311.5 | 6,528 |
| Old query, 2 | 366 | 7.0 | 6,194 |
| New query, 2 | 4,308 | 98.6 | 2,341 |

The files differ in size and the queue gets shorter from run to run, so passages
per second is the number to compare. These are not the rates that a user sees: a
real model adds its own time, which this report does not measure.

## 4. Analysis

- **R7 holds with little margin.** The p95 of run 2 is 49.3 ms, and single reads
  pass 50 ms in two of the three runs. Alone, a read takes under 10 ms, so what
  is left is waiting beside the writer.
- **The writer's rate is a tie.** The three runs average 31.4 files/s after and
  28.1 before, but runs of one version differ by up to 10 files/s, more than the
  versions do. The plan compares with the rate measured in the morning, 47.0 ±
  2.5 files/s for 0.7.7. Taken literally, that is **not reached**, but 0.7.7
  itself did not reach it in the afternoon either; the computer was in another
  state, so only the runs made in turn count here.
- **The first start with a 0.7.7 index** adds the schema upgrade and one step of
  the count to the open, and stays within R5. The status says "counting" for 24
  seconds. No file with passages is queued again.
- **After a kill** the page check decides when indexing resumes, 43 seconds here
  against 9 to 10 in the report on Waves 1 and 2. The likely reason is the file
  cache, which was warm there and was not warmed here. Wave 3 does not change
  that check.
- **The semantic lane** was limited by one query, not by the status reads, when
  the model takes no time. With a real model, its share was not measured. This
  fits the 0.6 and 2.8 files per second that led to the plan, but it was not
  measured on the computer that showed them.
- The search for files without a job still takes 2 seconds. It runs once a minute
  and only with nothing else to do.

Threats to validity: those of the baseline (one fast machine, a synthetic
vocabulary, roots that do not exist on disk), one run per kind of start, three per
version for the writer, and a user's own programs running on the same computer.

## 5. Decision and follow-ups

R5 and R7 are met on this machine. Searches over this store take 2.2 to 2.8 s
with a warm cache and up to 6.1 s without; the plan leaves them to
`2026-12-05-sota-vector-and-storage-engine`.

## 6. Reproduction

```powershell
cargo run --release -p seeky-store --example large_store -- build <dir>
cargo run --release -p seeky-store --example large_store -- measure <dir>
cargo run --release -p seeky-store --example large_store -- write <dir>
cargo run --release -p seeky-store --example large_store -- lanes <dir>
cargo run --release -p seeky-engine --example large_open -- <dir>
cargo run --release -p seeky-engine --example large_open -- <dir> --unclean
cargo run --release -p seeky-engine --example large_open -- <dir> --embed
```

A 0.7.7 store comes from the same `build` with the library of 0.7.7. `--embed`
works through the backlog, so build the store again before you repeat `lanes`.
