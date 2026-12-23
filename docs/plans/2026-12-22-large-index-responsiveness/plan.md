# Keep Seeky responsive on multi-million-passage indexes

- **Status:** done
- **Owner:** llm:claude-opus-5-6
- **Approved:** maintainer, 2026-12-22 (approved in session; Waves 1 and 2 to implement now)
- **Updated:** 2026-12-23
- **Branch:** plan/2026-12-22-large-index-wave-3
- **Records:** ADR-0096 (new: integrity checks off the open path; supersedes part of ADR-0095 decision 3), ADR-0097 (new: per-file coverage rows and large-index budgets), SPEC-0006 R19, R60 and R63 to R65, SPEC-0007 R14, SPEC-0008 R6 and R33, SPEC-0013 R19, SPEC-0014 R32, R35, R36 and R101, SPEC-0017 R10 (amendments)

## Current state

- **Next:** none. All steps are done; the branch lands by pull request.
- **Work in progress:** none
- **Verify before continuing:** `cargo test -p seeky-store --lib status_rows`
- **Notes for the next agent:** what waits for a person is the manual check in
  [`../maintainer-queue.md`](../maintainer-queue.md). The reports are the
  [baseline](../../benchmarks/results/2026-12-23-large-index-baseline/report.md),
  the one after
  [Waves 1 and 2](../../benchmarks/results/2026-12-23-large-index-waves-1-2/report.md),
  and the one after
  [Wave 3](../../benchmarks/results/2026-12-23-large-index-wave-3/report.md), whose
  section 6 gives the commands. The figures under **Measurements** came from
  throwaway scripts.

## Context and goal

A user with a very large index reports that 0.7.6 (1) shows the "starting"
spinner for several minutes, (2) then shows an empty **Local files** view for
several more minutes before the folders appear, and (3) ignores the **Index
text in images (OCR)** and **Index source code** switches while embeddings are
pending.

The reported index: 5 roots, 133,170 files, 4,588,446 passages, 4,171,294
embedded, about 65,700 pending jobs, 523,304 entries seen by the reconcile
walk. That is 18 times the store ADR-0095 was sized on (10,413 files, 251,754
passages).

**Goal:** the time to a usable window, a folder list, and an answered switch
does not depend on the number of passages.

### Root cause

One pattern explains all three symptoms: **work proportional to the whole
index runs inside an interactive path**. It is invisible at 250k passages and
dominates at 4.6M.

| # | Where | What runs | When |
|---|---|---|---|
| A | `Store::open_with` → `PRAGMA quick_check(1)` | Every database page **and the full FTS5 inverted index**: the bundled SQLite 3.54.1 calls `fts5IntegrityMethod`, which ignores its `isQuick` argument | Every start without a clean stamp |
| B | `Scheduler::stamp_tick` | The idle stamp needs both lanes drained, so a store with a permanent backlog never gets one. Any kill, crash, or OS shutdown leads to A | Permanent backlog |
| C | `generations::collect_garbage` | `DELETE FROM embedding_cache WHERE space_key NOT IN (…)` plans as `SCAN embedding_cache`: it reads the whole cache table, vectors included, to delete nothing | **Every** start |
| D | `generations::verify_instances` | BLAKE3 of every vector segment, single-threaded | **Every** start |
| E | `Engine::open` → `update_health` → `Scheduler::status` | The full coverage scan, before the startup gate is released; not named by any `seeky::startup` step | **Every** start |
| F | `db::coverage`, `db::root_coverage`, `db::counts` | Joins over every passage and vector entry. Cached by `commit_seq`, so each indexing commit invalidates them; callers queue on the cache mutexes | Every poll (2 s) while indexing |
| G | `indexing/controller.ts` `refresh` | `Promise.allSettled` over three calls: the cheap `list_roots` waits for the two scans in F. `folders.ts` then reports `empty` for "not loaded yet" | First load |
| H | `set_code_indexing` / `set_image_ocr` | After persisting the value, walks every root on disk and stats and looks up each file, then answers. Turning off adds one writer round trip per file | Every toggle |
| I | `run_settings_change` | One global mutex held during H, shared by most settings and Pause | While H runs |
| J | `settings/controller.ts`, `Switch.tsx` | Nothing is shown until the command answers | While H runs |

E and `ensure_engine` compute that coverage only to read the governor mode,
which `control.mode()` returns without touching the store.

### Measurements

Workstation: 24 logical cores, 64 GB RAM, NVMe. This is a fast machine: treat
the numbers as a lower bound. The synthetic store uses the v14 DDL with random
bytes and the reported per-root shape: 133,170 files, 4,588,446 passages,
4,171,256 vector entries, 10.8 GB, FTS5 replaced by filler blocks. "Cold"
means the file's OS cache was dropped first.

| Work | 296k passages (field store, 0.7 GB) | 4.59M passages (synthetic, 10.8 GB) |
|---|---:|---:|
| A: `quick_check`, FTS5 part | 2.58 s of 3.02 s (85 %) | ~40 s, *estimate* |
| A: `quick_check`, page part | ~0.4 s | 32.4 s cold, 6.7 s warm |
| C: cache sweep | 85–91 ms | 2.8–3.0 s cold, 1.0 s warm |
| C: the same answer by index seeks | — | **1.4 ms cold** |
| E: `coverage()` (its two large queries) | 163 ms | 3.4–3.6 s |
| F: one full UI refresh (all reads) | 258 ms | 5.2 s warm, 6.3 s cold |
| `list_roots` alone | 0.3 ms | 6 ms warm, 52 ms cold |
| Per-root coverage from per-file rows (Wave 3) | — | **8 ms** |

- The FTS5 cost is linear: 1.21, 2.32, and 4.48 s at 300k, 600k, and 1.2M
  synthetic passages. Checking only the pages of the same index took 14, 26,
  and 52 ms. The 40 s estimate scales the field store's 2.58 s by 15.5.
- D was not measured at scale. The field log shows 39–50 ms for a visible
  start; the vector payload grows about 14 times.
- In the field log, launches hidden in the tray take about four times longer
  for the same phases (C: 385–1,225 ms over 15 launches, against 93 and 261 ms
  for the two visible ones). Windows throttling a process without a visible
  window would explain it; that is a hypothesis, not a finding.
- H was not measured. It depends on the disk: 33,000 entries/s on a local
  NVMe, far fewer on a network, cloud, or spinning drive.

What this does and does not prove: A is the only step found that passes
one minute by itself on this machine, so it is the likely cause of symptom 1 and
needs one check on the affected machine (`store.quick_check` with `skipped=false` in the
log). C, D, and E add seconds here and more on a slower disk. The low indexing
rates in the report (2.8/s and 0.6/s) are **not** explained by this plan;
F competes with the lanes, but its share is unmeasured (S4.2).

## Scope and non-scope

- In scope: store open, status and coverage reads, the folder list's loading
  state, the settings commands that walk roots, and a committed large-index
  gate.
- Not in scope: embedding and extraction throughput (measured in S4.2, own
  plan if needed; the exception is the one query of D10); vector search latency
  at this scale (`2026-12-05-sota-vector-and-storage-engine`); a different
  storage engine.

## Approach and rejected alternatives

Three rules, each enforced by a test rather than by review:

1. **Nothing proportional to passages runs before the window is usable.**
2. **Status is read, never computed.** The writer already knows every change;
   it records the result in the transaction that makes it.
3. **A command answers when its intent is durable.** The consequences run in
   the background and report progress through the existing index status.

### Integrity checks (ADR-0096)

`quick_check` answers three questions at once; they get separate treatment:

- *Is the file a usable database?* Header, schema, WAL recovery, and stamp
  comparison stay synchronous. They are O(1).
- *Is every page sound?* After an unclean stop this runs in the background, on
  a read connection of its own (D5). **Until it passes, the indexing lanes
  stay paused** and searches are served.
- *Does the FTS5 index match itself?* Runs after the page check at low
  priority. A failure marks that lexical instance invalid; it is then dropped,
  created again, and filled from the stored passages, because a damaged FTS5
  table can refuse the deletes of the existing rebuild.

ADR-0095 rejected a background check because "a corrupt file could be read".
The new facts are the scale (over a minute, against 3 s) and the split above.
SQLite reports a damaged page as `SQLITE_CORRUPT`, which the store already maps
to `StoreError::Corrupt`, and pausing the lanes keeps damage from spreading.
The residual risk is a search over an undetected bad page during that window.
The check is still never skipped, and R18's quarantine flow is unchanged.

Vector segments are immutable, so D becomes a size and manifest check at open
plus one background hash per segment. No commit merges segments before that
hash, since a merge would give damaged rows a fresh checksum. C becomes index seeks over the distinct
`space_key` values and deletes only for a stale space.

| Alternative | Why not |
|---|---|
| Keep A synchronous and only drop the FTS5 part | Good first step (S2.3) and the fallback for Q1, but 32 s cold remains |
| Stamp the store as clean while a backlog exists | Each stamp needs a truncated WAL and is invalid after the next commit; the lanes would have to stop for it |
| Remove the check and trust the WAL | Loses detection of truncation and bit rot; ADR-0095's reason still holds |

### Status (ADR-0097)

New table, schema v15:

```sql
CREATE TABLE file_semantic (
  generation_id INTEGER NOT NULL, root_id TEXT NOT NULL, file_id INTEGER NOT NULL,
  passages INTEGER NOT NULL, embedded INTEGER NOT NULL, complete INTEGER NOT NULL,
  PRIMARY KEY (generation_id, root_id, file_id)
) WITHOUT ROWID;
```

The writer rewrites a file's row in the same transaction that changes its
passages, vectors, or semantic job. Counts stay exact and commit-consistent, as
SPEC-0013-R19 requires.

| Alternative | Why not |
|---|---|
| One counter row per root | Faster still, but an error in one delta drifts forever. A per-file row is corrected by the next change to that file, and 8 ms is enough |
| Serve the last snapshot and recompute in the background | No schema change, but shows stale counts, and still spends 5 s of CPU per refresh next to the lanes |
| Tune the current queries | They already run on covering indexes; the cost is the row count |

## Waves

Waves 1 and 2 fix the reported symptoms without a schema change and can ship
as one patch release. Wave 3 removes the remaining cost.

### Wave 1 — The interface answers at once

- [x] S1.1 Large-store harness: a `seeky-store` example that writes a synthetic store of a given shape and times open, status, coverage, and `list_roots`; commit the baseline report
- [x] S1.2 `Engine::open` and `ensure_engine` read the governor through `control.mode()`; the first health value computes no coverage (E)
- [x] S1.3 The indexing controller publishes each of the three results as it arrives; the folder list tells "loading" from "empty" and shows folders before their coverage, en and pt (G)
- [x] S1.4 The two class switches answer after persisting; one background worker applies the change, the last value wins, and removal uses the store's own rows in batches instead of a disk walk (H)
- [x] S1.5 One settings lock per group of settings that share state, instead of one for all; Pause never waits for another setting (I, D3)
- [x] S1.6 Switches show a pending state at once and restore the confirmed value on failure (J)
- [x] S1.7 Commands that probe hardware or wait on an engine lock leave the UI thread
- [x] S1.8 Update `serde`, `serde_core` and `serde_derive` from the yanked 1.0.229 to 1.0.230, lockfile only (D4)

**Acceptance:** on the S1.1 store with an active backlog, folders are visible
within 200 ms of the application mounting, and a class switch answers within
100 ms; an interrupted class change is finished by the next start.
**Tests:** `open_health_reads_no_coverage`;
`roots_are_published_before_slow_status`; `unloaded_folders_are_not_empty`;
`class_toggle_returns_before_the_sweep`; `last_class_toggle_wins`;
`interrupted_class_sweep_is_finished_by_the_next_reconcile`;
`class_removal_batches_writes`; `pause_does_not_wait_for_a_settings_change`;
`switch_shows_pending_and_rolls_back`.

### Wave 2 — Opening does not depend on index size

- [x] S2.1 ADR-0096 and the SPEC-0006 R19 and R60 amendments, accepted
- [x] S2.2 The cache sweep seeks distinct spaces and deletes only stale ones (C)
- [x] S2.3 The store can defer its checks: the page check runs without the FTS5 method, and the FTS5 check that follows rebuilds the instance on failure (A)
- [x] S2.4 The page check runs in the background after an unclean stop, with the lanes paused until it passes (A, B)
- [x] S2.5 Vector segments: size and manifest at open, one background hash per segment, no merge before it, and the rebuild of a damaged instance (D)
- [x] S2.6 Name every phase of `Engine::open` in `seeky::startup`, including the first health value

**Acceptance:** on the S1.1 store, `Engine::open` meets R5 (≤ 1.5 s) after both
a clean stop and a kill; every existing corruption test still passes.
**Tests:** `open_does_not_scan_the_embedding_cache`;
`stale_space_is_still_swept`; `page_check_skips_the_fts_integrity_method`;
`fts_damage_is_found_and_rebuilt_in_the_background`;
`lanes_wait_for_the_page_check_after_a_kill`;
`background_page_damage_reports_corrupt`;
`damaged_segment_is_invalidated_in_the_background`;
`segments_are_not_merged_before_their_checksums_pass`;
`outbox_replay_waits_for_the_page_check`; unchanged
`corrupt_db_is_reported_and_untouched` and
`quick_check_detects_a_truncated_database`.

### Wave 3 — Status is read, not computed

- [x] S3.0 The harness writes partial, skipped, and OCR files, and times the reads while a writer commits (D8)
- [x] S3.1 ADR-0097 with the new budget, and the SPEC-0006, SPEC-0007 R14, SPEC-0013 R19, SPEC-0014 R32, R36 and R101, and SPEC-0017 R10 amendments, accepted
- [x] S3.2 Schema v15: `file_semantic`, created empty, with the upgrade and idempotence tests
- [x] S3.3 The writer keeps the rows in every transaction that changes passages, vectors, semantic jobs, or generations
- [x] S3.4 A paced background backfill for existing stores; coverage reports "counting" until it ends
- [x] S3.5 `coverage`, `root_coverage`, `counts`, and `diagnostics_tick` read the rows and the writer's counters; the `commit_seq` caches and their mutexes go
- [x] S3.6 The UI shows "counting" in place of a missing percentage, en and pt

**Acceptance:** proposed budgets at 4.6M passages on the reference machine:
status and coverage read p95 ≤ 50 ms while indexing; indexing throughput not
below the S1.1 baseline outside its confidence interval.
**Tests:** property test `file_semantic_matches_a_full_recount` over random
write, embed, delete, rename, and promote sequences;
`status_steps_do_not_grow_with_passages` (SQLite VM-step counter at two store
sizes, hardware-free, runs in CI); `v14_store_upgrades_without_blocking_open`;
`interrupted_backfill_resumes`; a writer microbenchmark.

### Wave 4 — Prove it at scale

- [x] S4.1 Rerun the S1.1 harness and commit the before and after report
- [x] S4.2 Trace lane throughput with a large backlog and state what limits it; write a separate plan if it is not the status reads
- [x] S4.3 Queue the manual check on a large real index, both themes, en and pt

**Acceptance:** the report shows every budget as met or missed.
**Tests:** none new; S1.1 and the CI step counter are the gate.

## Affected files and modules

- `crates/seeky-store`: `lib.rs`, `checks.rs`, `page_check.rs`, `mmap.rs`
  (header only), `db.rs`, `schema.rs`, `writer.rs`, `generations.rs`,
  `flat_vector.rs`, `reader.rs`, `examples/`
- `crates/seeky-core`: `indexing.rs`, `lib.rs` (additive enum values)
- `crates/seeky-engine`: `engine.rs`, `store_checks.rs`, `class_change.rs`,
  `indexing/` (`mod`, `scheduler`, `reconcile`, `governor`, `lanes`), `examples/`
- `apps/desktop/src-tauri/src`: `lib.rs`, `projections.rs`, `diagnostics.rs`
- `apps/desktop/src`: `indexing/`, `settings/`, `components/Switch.tsx`, i18n
- `Cargo.lock` (S1.8 only)
- `docs/`: ADRs, the specs, `benchmarks/methodology.md`

Public contracts: schema v14 → v15 (forward migration in place; an older build
refuses v15 with the existing `SchemaTooNew`); additive "counting" and
"verifying" states in `get_index_status`; `set_code_indexing` and
`set_image_ocr` keep names, arguments, and results but answer before the files
are enqueued or removed.

## Risks and rollback

| Risk | Shows as | Mitigation and rollback |
|---|---|---|
| `file_semantic` drifts from the truth | Wrong percentage | Property test; a new row version counts everything again; derived data, safe to drop |
| A search reads a bad page before the check ends | Typed `Corrupt` error | Lanes paused; Q1's fallback keeps the page check synchronous |
| Extra write per file slows indexing | Wave 3 throughput gate | One row per file, not per passage; revert Wave 3 alone |
| Background checks compete with search | Search latency | Table by table, low priority, yields to queries |

Each wave reverts on its own. Only Wave 3 changes the database, and an older
build cannot open it afterwards.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| Q1 | May searches run while the page check verifies the database after an unclean stop? | (a) yes, with the lanes paused; (b) no, only the FTS5 part moves to the background | (a): (b) still leaves half a minute or more at this scale | S2.4 |
| Q2 | Is schema v15 acceptable for exact, cheap coverage? | (a) yes; (b) no, serve stale snapshots | (a) | Wave 3 |
| Q3 | Ship Waves 1 and 2 before Wave 3? | (a) patch release first; (b) all together | (a): it fixes the reported symptoms with no migration | release order |

## Decisions

### D1 — Q1 to Q3 (2026-12-22)

- By: maintainer, approving the plan with its recommendations
- Options: as listed under Open questions
- Chosen: Q1 (a), searches run during the background page check while the
  lanes stay paused; Q2 (a), schema v15; Q3 (a), Waves 1 and 2 land first.
  Only Waves 1 and 2 are to be implemented now
- Revert: Q1's fallback (b) keeps the page check synchronous; Wave 3 has not
  started

### D2 — No stored marker for an interrupted class sweep (2026-12-23)

The setting itself is the record. A sweep that a shutdown interrupts is finished
by the reconcile that every open runs: it compares the roots with the persisted
switches. A test proves it, so no persisted format changes. The same work
extended the lane gate to images, which 0.7.6 applied to source code only.

### D3 — One settings lock per group, not a shorter single lock (2026-12-23)

S1.5 planned one lock that covers only the persist and publish step. The replies
of the model settings report the state that was applied, so shortening the lock
would let two of them interleave while a model loads. Instead, each group of
settings that shares state keeps its own lock: mode, file classes, models, GPU
device, preferences. Two writes of one group still run in order, and Pause waits
for nothing but another Pause.

### D4 — Replace the yanked serde 1.0.229 (2026-12-23)

`cargo deny check` fails on `Cargo.lock` as it is on `main`: the publisher yanked
`serde`, `serde_core` and `serde_derive` 1.0.229 on 2026-12-08, minutes after
publishing 1.0.230. CI cannot pass without a new lockfile, so
the change is added here as its own step and commit (S1.8). Licenses (MIT or
Apache-2.0) and the dependency tree do not change; no manifest changes.
Acceptance: `cargo deny check` passes and only these three entries of the
workspace lockfile change. The lockfiles of the fuzz targets and of
`tools/sdc-generator/engine-roundtrip` also hold 1.0.229 and stay as they are:
`cargo deny` does not check them, a yanked version that is locked still
installs, and any update there rewrites hundreds of unrelated lines. The
alternative, an exception in `deny.toml`, would ship a withdrawn version and is
a hard stop.

### D5 — One page check without the FTS5 module, not one per table (2026-12-23)

`quick_check("<table>")` is a partial check: SQLite then skips the freelist,
unreferenced pages, and pages that two tables share. Removing the virtual-table
modules from the checking connection keeps all of that and skips only the FTS5
method. On the S1.1 store it takes 9.6 s, against 18.3 s table by table and
45.6 s for the full check. The cost is one audited `unsafe` call (SPEC-0001
§5.3), because `rusqlite` does not wrap `sqlite3_drop_modules`.

### D6 — Two rejections of the spec amendments (2026-12-23)

The delegated reviewer asked for changes twice. The first round (0241754d) was
about the design; the second (8f3223bc) accepted ADR-0096 and the amendments of
SPEC-0014, SPEC-0008 and SPEC-0001, and found three defects in the code that
SPEC-0006 and SPEC-0007 describe:

- F1: a disk that filled up during the recovery withheld the signal, so indexing
  stayed stopped for the run;
- F2: the high-DF memo and a changed analyzer recipe were written before the
  pages were checked;
- F3: a class switched off during the check stayed in the results while its
  folder was away.

All three are fixed with a test for F1, the memo of F2, and F3, together with the
smaller remarks. After two rejections ADR-0029 leaves the acceptance to the
maintainer, so SPEC-0006 v0.21 and SPEC-0007 v0.24 went to the maintainer queue.

Not done here: a way to rebuild an index with damaged pages from the startup
failure screen. Today the user removes the index by hand.

### D7 — Acceptance and merge (2026-12-23)

- By: maintainer, in session. Told that SPEC-0006 v0.21 and SPEC-0007 v0.24 needed
  the maintainer's acceptance before the merge, the maintainer directed that the
  fixes be merged and released as 0.7.7 once the tests pass. This is recorded as
  the acceptance of both amendments and as the leave for the author to merge.
- Evidence: the third delegated review found nothing blocking and recommended the
  acceptance. The reviewer is of the author's model family and ran no test.
- Known limits, accepted with it: a disk that is full when the check ends can stop
  the reconcile that follows, and the next one finds the changes; a class switched
  while its folder is away is swept only if Seeky stays open until the check ends.

### D8 — How Wave 3 differs from its outline (2026-12-23)

Reading the code for Wave 3 changed four points. The delegated review of
ADR-0097 covers them.

- **The row also holds why a file is partial or was skipped.** `coverage` reports
  both breakdowns, and building them at read time takes a lookup in several tables
  for each such file. Two nullable columns are added to the approved table.
- **A second small table, `root_semantic`, holds the sum per folder.** Summing the
  rows of 160,000 files at each read costs 32 ms on a fast machine, and the whole
  status read 48 ms with nothing else running, which leaves no room under R7.
- **S3.6 lands before S3.5.** The interface takes a total of zero for a folder
  with nothing to embed, so it must know "counting" before the engine sends it.
- **The clean-stop stamp of 0.7.7 must count.** The stamp was only accepted for the
  newest schema, so each schema step made the first start after an update look like
  a start after a kill, with its page check. Found by the delegated review.
- **The rows carry a version.** The risk table promises a rebuild on demand; a
  version in `store_meta` gives it without a new command. Found by the review.
- **Every OCR commit counts the whole store in the writer** (three `COUNT(*)`).
  It gets exact differences, as file commits have.
- **A store at v14 is not checked in front of the window.** ADR-0096 checks the
  pages before any migration, and an updater often ends Seeky without a clean
  stop, so the upgrade itself would show the wait that Wave 2 removed. The writer
  migrates such a store right after the background check instead.
- **The harness of S1.1 had no partial, skipped, or OCR file**, so it made the
  breakdowns look free. S3.0 adds them, in the shares of a real index of 24,000
  files, and measures 0.7.7 again.

### D9 — What the review of the finished Wave 3 changed (2026-12-23)

A separate session read the whole change and found one regression, one way to
store a wrong total, one silent failure, and three weak tests.

- **A store at v14 without a model failed every status read**, because the
  coverage per folder looked in a table that such a store does not have.
- **A batch whose transaction SQLite gives up now fails as a whole.** It used to
  go on with the next command. Before Wave 3 the totals were counted again at
  each start; now that they are stored, the error would have stayed.
- **Damage that the count meets leaves the marker of ADR-0096**, also in the step
  that the open runs, so the next open checks every page and reports it. ADR-0097
  decision 6 tries every failed step again after 30 s; for damage, ADR-0096
  decision 5 governs, because trying again cannot help. R64 and R65 say both.
- **A page that the disk cannot return is damage as well** (third round). The
  counting steps took only wrong content for damage, so a bad sector would have
  meant "counting" for the whole session and no check at the next open.
- **A status read counts the backlog only.** Counting the finished jobs too was
  11 of its 16 ms on the large store, and nothing but the summary of once a
  minute uses them.

### D10 — What limits the semantic lane at this size (S4.2, 2026-12-23)

- **One query did.** Once per batch, the lane asks which passages of its first
  file already have a vector. SQLite answered from the vectors of the whole
  index, not from the file: 1.4 s on the large store, 12 s with a cold cache. The
  other reads that prepare a batch take about 1 ms or less each. It has been so
  since 0.7.1. This fits the 0.6 and 2.8 files per second of the report,
  but nothing was measured on that computer.
- **With a model that answers at once**, the lane of the real engine embeds 161
  and 366 passages per second with the old query, and 3,766 and 4,308 with the
  new one (`large_open <dir> --embed`, runs in turn). Whether this query or the
  model takes longer on a user's computer was not measured.
- **Fixed here, without the separate plan that S4.2 names.** The cause is clear
  and the remedy is one query with the same result, which §4.1 of `AGENTS.md`
  calls a direct fix. It has its own commit and test, so it can be reverted
  alone.

### D11 — The writer's rate is compared with runs made in turn (S4.1, 2026-12-23)

The acceptance of Wave 3 compares the rate with the baseline, 47.0 ± 2.5 files
per second. Hours later neither version reached it: 0.7.7 committed 26 to 36 and
this branch 26 to 38. The computer had changed, not the code, so the gate is the
comparison of the two versions run in turn, which is a tie. The report gives both
readings.

## Log

- 2026-12-22 — llm:claude-opus-5-6 — diagnosis measured on a synthetic 4.59M-passage store; plan written as draft.
- 2026-12-22 — llm:claude-opus-5-6 — approved by the maintainer; Waves 1 and 2 claimed, next S1.1.
- 2026-12-23 — llm:claude-opus-5-6 — S1.2 done: the health value and `status()` read job counts only; the open and the embedder load read the governor directly.
- 2026-12-23 — llm:claude-opus-5-6 — S1.1 done: the large-store harness and its baseline report. On a 4.59M-passage store 0.7.6 opens in 6.0 s after a clean stop and in 53.6 s after a kill, on a fast machine with a warm cache.
- 2026-12-23 — llm:claude-opus-5-6 — S1.4 done: a class switch answers once persisted; one worker sweeps in batches from the store's rows. SPEC-0008 v0.24 drafted, review pending with ADR-0096.
- 2026-12-23 — llm:claude-opus-5-6 — S1.5 and S1.7 done in 1776b5ac, which missed their ticks: settings locks per group (D3); capability and provider reads moved off the UI thread. S1.3 and S1.6 done: folders are shown before the slow status, switches show a saving state (SPEC-0014 v0.36). cargo deny fails on the unchanged lockfile, also on main: serde 1.0.229 was yanked upstream.
- 2026-12-23 — llm:claude-opus-5-6 — S2.1 drafted: ADR-0096 (Proposed), SPEC-0006 v0.21, SPEC-0007 v0.24, SPEC-0014 R127. Added S1.8 and D4 for the yanked serde.
- 2026-12-23 — llm:claude-opus-5-6 — S2.2 done: the cache sweep seeks from space to space instead of reading every cache row.
- 2026-12-23 — llm:claude-opus-5-6 — found by the delegated review of 0241754d: a lane still embedded files of a switched-off class when it batched them with another file. The switches now also filter those batches (SPEC-0008-R6).
- 2026-12-23 — llm:claude-opus-5-6 — S2.3 and S2.5 done: the store can defer the page check, the FTS5 check and the segment checksums, holds the outbox replay and the recovery until the pages pass, and rebuilds damaged instances. Answers items B1, B2, B5 and B6 of the delegated review of 0241754d (changes requested).
- 2026-12-23 — llm:claude-opus-5-6 — S2.4 done: after an unclean stop the engine opens, answers searches and commands, and starts no write of its own until the page check passes; damage stops indexing and is reported. Closing during the check does not wait for it. The status bar names the check. Answers item B3 of the delegated review.
- 2026-12-23 — llm:claude-opus-5-6 — S1.8 done: serde, serde_core and serde_derive 1.0.230 in the workspace lockfile; `cargo deny check` passes again.
- 2026-12-23 — llm:claude-opus-5-6 — S2.6 done: the startup log names nine phases of `Engine::open` that add up to its total.
- 2026-12-23 — llm:claude-opus-5-6 — Second delegated review (8f3223bc): ADR-0096, SPEC-0014, SPEC-0008 and SPEC-0001 accepted; F1 to F3 against SPEC-0006 and SPEC-0007 fixed (D6).
- 2026-12-23 — llm:claude-opus-5-6 — Report after Waves 1 and 2: Engine::open 48 to 56 ms on the 4.59M-passage store, clean and after a kill; R5 holds there. The status read stays at about 4 s until Wave 3.
- 2026-12-23 — llm:claude-opus-5-6 — Third delegated review (28008c87): no blocking finding; its remarks on a stop with a queued reconcile, segment merges, and the generation lock are fixed. S2.1 accepted (D7). Handed off after Wave 2.
- 2026-12-23 — llm:claude-opus-5-6 — Wave 3 claimed on plan/2026-12-22-large-index-wave-3, at the maintainer's request; S3.0 added and the outline refined (D8).
- 2026-12-23 — llm:claude-opus-5-6 — S3.0 done. 0.7.7 while the writer indexes: a status read takes 9.2 s at the median and 10.2 s at p95; the writer alone commits 47.0 ± 2.5 files per second.
- 2026-12-23 — llm:claude-opus-5-6 — S3.1 done: ADR-0097 and the amendments accepted by a delegated reviewer. Its three blocking findings (the rule for a batch of embeddings, totals after an open that collects, a failed upgrade at open) and its remarks are applied.
- 2026-12-23 — llm:claude-opus-5-6 — S3.2 done: schema v15 with empty status rows. The step runs again safely, and a failed one leaves v14.
- 2026-12-23 — llm:claude-opus-5-6 — S3.3 done: the writer keeps the rows, the sums, and the totals. The property test runs random commands, reopens, and partial counts; it fails for each of a set of deliberate mistakes in the bookkeeping.
- 2026-12-23 — llm:claude-opus-5-6 — S3.4 done: the open upgrades to v15 and counts for one step of 20 ms; the writer counts the rest between commands, and only after the page check. A failed upgrade or step fails neither the open nor a command.
- 2026-12-23 — llm:claude-opus-5-6 — Writer microbenchmark (a 35-passage file and one vector, two commits, median of 5): 1.30 ms without the rows, 1.79 ms with them, 1.61 ms after the writer's statement cache grew from 16 to 128. The gate of Wave 3 is the large store, measured in S4.1.
- 2026-12-23 — llm:claude-opus-5-6 — S3.6 done: `counting` in both coverage payloads; a folder that is being counted says so and shows no number, and the interface reads the status every 2 s until the count ends.
- 2026-12-23 — llm:claude-opus-5-6 — S3.5 done: coverage, coverage per folder, and the counts come from the rows and totals; job counts come from the indexes alone; the two caches by commit sequence and their locks are gone. The old full count now lives in the tests as the reference. Two older store tests that seed rows by hand count again first, since they had become vacuous.
- 2026-12-23 — llm:claude-opus-5-6 — Independent review of Wave 3: six findings, all fixed with a test that fails without the fix (D9); the status read no longer counts finished jobs.
- 2026-12-23 — llm:claude-opus-5-6 — S4.2 done: the semantic lane was limited by one query that read every vector of the index for each file; it starts from the file now (D10).
- 2026-12-23 — llm:claude-opus-5-6 — S4.1 done: R7 met in three runs (p95 31.7, 49.3, and 29.4 ms while writing, against 7.4 to 11.2 s), R5 met (453 ms at the first start with a 0.7.7 index), the writer's rate a tie.
- 2026-12-23 — llm:claude-opus-5-6 — Third round of the review: the amended R64 and R65 and the query of D10 are accepted. A page that the disk cannot return counts as damage in the counting steps too, and D10, the report, and the changelog claim only what was measured.
- 2026-12-23 — llm:claude-opus-5-6 — S4.3 done: the manual check in the maintainer queue covers the counting state with an index from 0.7.7. All waves are done; the check in the native window waits for the maintainer.
