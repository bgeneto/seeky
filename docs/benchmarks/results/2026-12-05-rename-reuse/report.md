# 2026-12-05 — indexing: watched rename reuse (I5), reconcile (I4), and cache churn

| Field | Value |
|---|---|
| Work package / spec | Plan [`2026-12-05-deleted-file-cache-and-rename-reuse`](../../../plans/2026-12-05-deleted-file-cache-and-rename-reuse/plan.md) / [SPEC-0007](../../../specs/SPEC-0007-indexing-pipeline.md) R23, R51, R52; [ADR-0065](../../../adr/0065-embedding-cache-orphan-grace.md) |
| Hypothesis | Through the real watcher batch path, a rename, a move, and a folder rename keep every `FileId` and run no extraction, no cache lookup, and no embedding (I5 = 0). A delete followed by a paste of the same files inside the grace period embeds nothing. After the grace period, the sweep prunes the deleted files' unshared cache rows. A later re-create leaves the store within 1 % of its pre-churn size. Startup reconcile (I4) is unchanged. |
| Gate(s) | I5 (re-embedding on pure rename/move, 0 passages) and I4 (startup reconcile of `sdc-s` with no changes, ≤ 5 s), both from [`methodology`](../../methodology.md) §5.2. The store-size churn has no letter; the plan's Wave 4 sets its tolerance at 1 %. |
| Decision | Adopt: I5 = 0 on every workload, I4 = 39 ms, churn within tolerance (+0.72 %). No default, budget, or model change beyond ADR-0065. |
| Commit | This report's commit on `plan/2026-12-05-deleted-file-cache-and-rename-reuse` (harness and report); engine code at `52afef4` |
| Config hash | Ranking and scheduler defaults unchanged; cache orphan grace 24 h, sweep batch 1,000 (ADR-0065) |
| Hardware tier | Not a declared T1 run: a developer workstation (Intel Core Ultra 7 265KF, 20 logical CPUs, 64 GB RAM, Windows 11), dev (unoptimised) build |

## 1. Setup

- **Corpus.** `sdc-s` (`bench/corpora/sdc/profiles/sdc-s.json`, seed
  `sdc-s-v1`), generated locally with `tools/sdc-generator` (10,000 files).
  The R52 harness copies it into its scratch directory, so the source is never
  modified. The I4 harness reads it in place (indexing only).
- **Engine.** `seeky-engine` with a deterministic counting `TextEmbedder`
  (8 dimensions). I5 is a **count** of passages handed to inference, so a fake
  proves it exactly. Extraction, chunking, the lanes, the watcher batch path
  (`process_watch_batch`, rename pairing, the scheduler's rename arm), the
  store, and the cache are the production paths. The root is added with
  watching off. The harness feeds raw watcher events in the Windows shape
  (`Modify(Name(From))` then `Modify(Name(To))`, no tracker) through
  `Engine::submit_watch_events_for_test`, in batches of 64 events, so no OS
  event races a phase.
- **Workload** (text documents under `documents/`, sorted, identical on every
  run; 800 files per workload):
  - **watched_rename**: 800 files renamed in place;
  - **watched_move**: 800 other files moved into `documents/archive-r52/`;
  - **folder_rename**: that folder renamed, which is one event pair for all
    800 files;
  - **delete_then_paste_within_grace**: the folder deleted, then the same 800
    files pasted into a new folder (one folder-create event). This is unpaired
    delete-then-create, so the cache must serve it;
  - **churn**: with the engine closed between steps, the store size before
    the delete (baseline), after the delete, and after the sweep. The grace
    period is emulated: the sweep runs with a cutoff past every orphan. Then
    the files are pasted back once more and the size is measured again.
- **I4.** The existing `reconcile_i4` harness, unchanged, on the full
  `sdc-s` tree: index phase, then startup reconcile and ten overlap
  repetitions with eight concurrent searchers.
- **Commands** (from the workspace root):

  ```powershell
  pwsh docs/benchmarks/results/2026-12-05-rename-reuse/run.ps1 `
    -Corpus <sdc-s>/files -Sample 800
  $env:SEEKY_I4_CORPUS="<sdc-s>/files"; $env:SEEKY_I4_DATA_DIR="<temp>/i4-data"
  $env:SEEKY_I4_PHASE="index"
  cargo test -p seeky-engine --test reconcile_i4 -- --ignored --nocapture
  $env:SEEKY_I4_PHASE="reconcile"; $env:SEEKY_I4_REPETITIONS="10"; $env:SEEKY_I4_SEARCHERS="8"
  cargo test -p seeky-engine --test reconcile_i4 -- --ignored --nocapture
  ```

  Raw JSONL is in [`raw/r52.jsonl`](raw/r52.jsonl) and
  [`raw/i4.jsonl`](raw/i4.jsonl) (corpus path redacted). Every number below
  is copied from those files, none edited by hand. The R52 harness is
  `crates/seeky-engine/tests/rename_reuse_r52.rs` (`#[ignore]`d).

## 2. Results

### Initial index (diagnostic)

8,950 documents committed, 7,739 passages embedded, 98.1 s.

### I5 — watched rename, move, and folder rename

| Workload | Files | `FileId`s kept | Passages embedded | Inference calls | Cache lookups | Extractions | Rows Δ | Wall time |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| watched_rename | 800 | 800 | **0** | 0 | 0 | 0 | 0 | 8,074 ms |
| watched_move | 800 | 800 | **0** | 0 | 0 | 0 | 0 | 7,705 ms |
| folder_rename | 800 | 800 | **0** | 0 | 0 | 0 | 0 | 76 ms |

**I5 holds: 0 passages re-embedded, and now also 0 extractions and 0 cache
lookups.** The 2026-11-29 embedding-cache report met I5 through the cache:
removal plus create re-extracted every file and served 1,829 passages from
the cache. Here the row itself moves, so `FileId`, passages, vectors, and OCR
rows stay and no job runs. A folder rename of 800 files is one `RenamePrefix`
transaction (76 ms).

### Delete then paste inside the grace period

| Workload | Files | Passages embedded | Inference calls | Cache lookups | Extractions | Wall time |
|---|---:|---:|---:|---:|---:|---:|
| delete_then_paste_within_grace | 800 | **0** | 0 | 1,023 | 800 | 9,255 ms |
| paste_after_sweep | 800 | 926 | 217 | 1,023 | 800 | 9,180 ms |

Inside the grace period, the unpaired delete-then-create re-extracts each
file but embeds nothing: all 1,023 passages hit the cache rows that ADR-0065
keeps for 24 h. After the sweep, the same paste embeds 926 passages. The
other 97 are shared with files still indexed, so the sweep kept their rows
(SPEC-0007-R51).

### Store size across the churn

| Point | `seeky.db` bytes | WAL bytes | Cache vector bytes | Pages | Orphans pending |
|---|---:|---:|---:|---:|---|
| baseline (share indexed) | 40,374,272 | 8,272 | 247,648 | 9,857 | yes |
| after delete | 40,640,512 | 0 | 247,648 | 9,922 | yes |
| after sweep (1 batch, 15 ms) | 40,640,512 | 0 | 218,240 | 9,922 | no |
| after paste | 40,665,088 | 0 | 247,648 | 9,928 | no |

- The sweep removed the deleted share's unshared cache rows: −29,408 vector
  bytes (11.9 % of the cache), in one bounded batch of 15 ms.
- The database file does not shrink after a delete or a sweep. SQLite keeps
  freed pages on its freelist and reuses them (no `VACUUM`, out of this
  plan's scope). The baseline still lists orphans because the
  within-grace paste had referenced them again; the next sweep forgets those
  records without deleting the rows.
- **After paste the file is 0.72 % larger than the baseline (+290,816 bytes),
  inside the 1 % tolerance.** Re-indexing the same share reused the freed pages
  instead of growing the file by the share's full size. Cache vector bytes
  return exactly to the baseline.

### I4 — startup reconcile, no changes

| Corpus | Startup reconcile | Walk entries | Files | Unchanged | Created | Enqueued | Files/s |
|---|---:|---:|---:|---:|---:|---:|---:|
| `sdc-s` full tree (as built) | **39 ms** | 10,421 | 8,950 | 8,950 | 0 | 0 | 229,487 |

I4 holds with about 128× headroom (budget 5,000 ms). The only reconcile
change in this plan is a finished-run counter that the cache sweep reads.
With eight searchers overlapping, the reconcile takes 205–222 ms over ten
repetitions (median 211.5 ms). The overlap search p95 is 135–141 ms against
18.2 ms idle on this debug build. That is CPU contention, the same pattern as
the 2026-11-29 reconcile report.

## 3. Threats to validity

- Dev build, one machine, one run per workload. I5 and the row counts are
  exact counts, so they do not depend on the build or the hardware. The wall
  times and I4 durations are indicative only.
- The harness feeds the watcher's event shapes instead of letting the OS
  deliver them. Those shapes come from the `notify` 9 backends (plan
  decision D3). A manual Windows Explorer check (rename, move between
  folders and roots, cut and paste) is queued for the maintainer.
- The grace period is emulated by the sweep cutoff. The 24 h wall-clock
  cadence is covered by the unit test
  `cache_sweep_runs_first_after_reconcile_and_hourly`.
