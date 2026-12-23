# 2026-12-23 — exit and full-text merge: a real 1.23M-passage index, before and after

| Field | Value |
|---|---|
| Work package / spec | Plan [`2026-12-23-bounded-fts-merge`](../../../plans/2026-12-23-bounded-fts-merge/plan.md) / ADR-0098, ADR-0099, SPEC-0006-R66 to R69, SPEC-0007-R65 to R67 |
| Hypothesis | A commit that deletes many rows no longer merges the full-text index, and an exit during a long removal takes at most 3 s, without slowing down ordinary writes |
| Gate(s) | None of the locked budgets has a removal or an exit. S1, S2, I1, I2, R1, and R3 were **not** measured here |
| Decision | Adopt. The hypothesis holds in every run; the rate of ordinary writes is a tie |
| Commit | Before: `1243b119` (`main`). After: `cd0937f4`. The fixes from the review came later and are not in these figures |
| Config hash | n/a: no ranking or model configuration takes part |
| Hardware tier | The machine of the [large-index baseline](../2026-12-23-large-index-baseline/report.md): Windows 11 desktop, 24 logical processors, NVMe volume; no GPU, model, or runtime is used |

## 1. Setup

- **Index:** a copy of a user's index, which is private and not committed: 34,606
  files, 1,228,649 passages, a 2,329 MB database. The four largest files have 10 % of
  the passages. Every run starts from a new copy. For the exits, the
  folders of the copy were first renamed to paths that do not exist.
- **Programs:** two throwaway programs built in the release profile against each
  commit, one on `seeky-store`, one on `seeky-engine` (section 6).
- **Order:** the versions ran in turn. The computer did nothing else on purpose.

## 2. Removing the four largest files

Each removal is one transaction. Milliseconds from the command to its answer:

| Run | 32,880 passages | 32,880 | 27,114 | 27,114 | Database afterwards, MB |
|---|---:|---:|---:|---:|---:|
| Before, 1 | 1,440 | 1,529 | 1,349 | **16,622** | 2,646 |
| Before, 2 | 1,702 | 1,431 | 1,353 | **16,999** | 2,646 |
| Before, 3 | 1,608 | 1,396 | 1,332 | **16,813** | 2,647 |
| After, 1 | 1,762 | 1,398 | 1,294 | 1,495 | 2,335 |
| After, 2 | 1,749 | 1,555 | 1,580 | 1,430 | 2,339 |
| After, 3 | 1,729 | 1,388 | 1,375 | 1,391 | 2,339 |

Before, the fourth file made the whole index merge inside its commit.

### The merge that is left

| Run | Steps | Total, s | Step p50 / p95 / max, ms |
|---|---:|---:|---|
| After, 2 | 272 | 15.7 | 42.6 / 148.5 / 177.9 |
| After, 3 | 272 | 15.5 | 42.5 / 147.9 / 178.2 |

The steps ran one after the other here, with a thread searching all the time. The
app runs them for 250 ms and then pauses for 1 s, so there the merge takes over a
minute, and only while Seeky is idle.

### Full-text search

Six fixed queries of one to three words, 200 hits each, on the store alone. It is
one part of a search in the app, so these are not S1 figures.

| State | p50, ms | p95, ms |
|---|---:|---:|
| Before the removal, both versions | 8.0 to 8.2 | 53.6 to 54.1 |
| After it, version "before" (merged) | 5.0 | 23.2 to 23.6 |
| After it, version "after", merge not run | 9.5 to 9.6 | 63.6 to 65.1 |
| During the merge steps | 11.5 to 12.5 | 74.8 to 75.0 |
| After the merge steps | 5.1 | 23.5 to 23.7 |

## 3. Exit

`Engine::shutdown` one second after `remove_root` began, in milliseconds:

| Folder removed | Before | After |
|---|---:|---:|
| 908,226 passages, run 1 | 47,951 | 2,382 |
| 908,226 passages, run 2 | 50,407 | 2,380 |
| 157,937 passages, run 1 | 18,955 | 2,261 |
| 157,937 passages, run 2 | 18,863 | 2,265 |
| None, idle | 351 to 697 | 145 to 604 |

- After the stop all 1,228,649 passages were still there and the removal was
  recorded. The next start finished it: 908,226 passages in 147 to 154 s, 157,937
  in 25 to 30 s. In one transaction, the version "before" takes 49 to 51 s and 20 s.
- In run 2 the pages of the copy were already checked. There the exit that was
  cut short wrote the clean-shutdown stamp, so the next start checks nothing again.
- Run 1 started with a page check that the exit cancelled, in both versions. That
  explains its slower idle exits.

## 4. Ordinary writes

New files of 8 passages, 256 per sample, on the same index. The progress handler
and the count of deleted rows are the only new work here. Files per second, mean
of 15 samples with the 95 % confidence interval:

| Commands waiting at once | Before | After |
|---|---:|---:|
| 1 | 479 ± 34 | 490 ± 32 |
| 64 | 874 ± 46 | 897 ± 33 |

The intervals overlap: a tie.

## 5. Analysis

- **The merge moved; it did not get cheaper.** It costs about 15 s in both versions.
  What changed is that the longest time a user's command waits for it is one step,
  178 ms here, instead of the whole merge.
- **Search is slower until the merge has run**, by a fifth at p95 with 11 % deleted
  rows (1 % were there before), and by two fifths while the steps run back to back. The version "before"
  had the faster search at once, after the wait.
- **The exit takes its budget of 2 s and then up to 0.4 s** to roll back, record the
  removal, and write the last checkpoint. A writer that hangs in the operating
  system was not measured; a test covers that limit (8 s).
- **Finishing a recorded removal takes three times as long** as one transaction. It
  shares the writer with everything else and can be stopped at any step.

Threats to validity: one fast machine, one index, two or three runs per case, and
a removal that starts one second before the exit.

## 6. Reproduction

The programs were not kept, because they need a private index. The one for files
opens a `Store`, submits `RemovePath` for the four files with the most passages,
then `MergeLexical { pages: 256 }` until `lexical_merge_due` is false. The one for
exits opens a lexical-only `Engine`, waits 8 s, calls `remove_root` on a thread, and
times `shutdown` one second later. The one for writes submits `CommitFile`.
