# Prune deleted files' embedding cache and keep watched renames and moves in place

- **Status:** done
- **Owner:** llm:claude-opus-5-5
- **Approved:** maintainer, 2026-12-05 ("implement it as-is", after commit c8abdec)
- **Updated:** 2026-12-05
- **Branch:** plan/2026-12-05-deleted-file-cache-and-rename-reuse
- **Records:** new ADR-0065 (embedding-cache retention after deletion; number
  confirmed at merge, ADR-0064 is taken by the unmerged memory-pressure plan);
  SPEC-0006 amendment (cache garbage collection by reference, schema step);
  SPEC-0007 amendment (new R51 cache orphan sweep, new R52 watcher rename
  pairing, R23 test list strengthened, R28 unchanged). Requirement numbers
  confirmed at merge (R50 is taken by the unmerged memory-pressure plan).

## Current state

- **Next:** none; the plan is done. The PR (do not self-merge) carries
  the proposed shared-file edits (CHANGELOG, ADR index, specs index,
  maintainer-queue entry for the manual Windows Explorer check) and lands
  after the memory-pressure plan or rebases on it.
- **Work in progress:** none
- **Verify before continuing:** `cargo test -p seeky-engine --test embedding_cache` and `cargo test -p seeky-store --test cache_orphans`
- **Notes for the next agent:** ADR-0065, R51, and R52 are numbered after the
  memory-pressure plan (D2); renumber at merge only if that plan is
  abandoned.

## Context and goal

Two gaps in how deletions and moves reach the index (traced 2026-12-05):

1. **Cache rows of deleted files are never pruned.** A watched deletion runs
   `WriteCommand::RemovePath` (`crates/seeky-store/src/writer.rs`, the
   `RemovePath` arm) which calls `delete_file` per file. `delete_file_with`
   removes OCR rows, lexical entries, passage and visual vectors, the file row
   (passages and visual units by cascade), and queues outbox deletes for
   external instances, so **search is correct**: nothing of a deleted file is
   returned. But `delete_file` passes `removed_embed_keys = None`, so
   `prune_removed_embedding_cache` runs only for `RemoveRoot`. The other cache
   collection is by whole space (`generations.rs`, `DELETE FROM embedding_cache
   WHERE space_key NOT IN …`). Every deleted or edited-away passage leaves its
   `embedding_cache` row (vector BLOB of `dimension` floats) on disk forever,
   so the store grows with churn. `prune_removed_embedding_cache` itself loads
   every `vector_entries` row into memory, which is acceptable once per root
   removal and not per file; `vector_entries` has no index on `embed_key`.
2. **Watched renames and moves are a delete plus a create.**
   `collect_watch_changes` (`crates/seeky-engine/src/engine.rs`) maps every
   rename (`RenameMode::Both`, `From`, `Any`, `Other`, `To`) to `Remove(old)`
   plus `Upsert(new)`, so `ChangeKind::Renamed` is never produced by the live
   watcher. The old row is deleted (with its OCR provenance) and the new path
   gets a new `FileId` and is **extracted, chunked, and — for scanned
   documents — OCR'd again**; only the embeddings are free, through the cache.
   A folder rename deletes every file under it and rescans the folder. This
   contradicts SPEC-0007-R23 ("without changing its `FileId`, without
   re-extracting or re-chunking it"), which is marked Implemented because its
   named test drives the scheduler with a synthetic `Renamed` event and only
   counts embedded passages. Reconcile does keep the `FileId`
   (`apply_renames`, `RenameFile`) but only where `FileKey::of_metadata`
   returns an identity, which is Unix only; on Windows reconcile is also
   delete plus create (SPEC-0007-R28, as specified).
3. Moving between **two indexed roots** is a `Remove` from one root's watcher
   and an `Upsert` from the other's; the result is the same as item 2. No
   duplicate entries remain: the delete removes the old row; for at most one
   watcher batch both paths can be returned by search.

Fixing item 1 naively (prune immediately on delete) breaks the zero-embedding
guarantee of item 2's fallback, because the delete commits before the create
is embedded. The two fixes therefore land together, with a grace period.

**Goal:** a deleted file's cache rows are reclaimed after a bounded grace
period unless another unit references them again; a watched rename or move of
an unchanged file or folder — inside one root or between two indexed roots —
keeps its `FileId`, passages, vectors, and OCR results and costs no
extraction, no OCR, and no embedding; every unpaired case still falls back to
the existing delete plus create with zero embeddings.

## Scope and non-scope

- In scope:
  - A cache-orphan record written when a unit's vector entries are deleted
    (file delete, re-chunk of a modified file, OCR page replacement), and a
    bounded sweep that deletes orphaned `embedding_cache` rows no vector entry
    references after the grace period; a one-time backfill sweep for orphans
    that already exist in upgraded stores. `RemoveRoot` keeps its immediate
    prune using the same indexed reference check and clears matching orphan
    rows.
  - An index on `vector_entries (instance_id, embed_key)` so the reference
    check is a lookup, not a table scan.
  - Watcher-side rename pairing (`RenameMode::Both`, adjacent `From`/`To`,
    `notify` tracker ids where present) into a path-preserving rename for
    files and folders inside one root.
  - Cross-root file moves between two indexed roots, paired inside one watcher
    batch by file name plus signature, moving the file row to the new root.
  - Keeping pending jobs consistent across a rename or move (old keys settled,
    new keys re-armed, signature guard makes them no-ops).
- Not in scope:
  - A Windows `FileKey` (volume and file index). It needs an FFI call through
    an audited `unsafe` module or the `windows` crate and changes reconcile
    behaviour on Windows; it is Open question 3 and a follow-up plan.
  - Cross-root folder moves (moving an entire directory from one indexed root
    to another); these fall back to delete plus create with zero embeddings
    through the cache grace period.
  - Reusing OCR results by content for copies (only renames keep OCR here).
  - A size cap or LRU for the embedding cache; the orphan sweep removes only
    unreferenced rows. A cap is a separate ADR if store growth from
    referenced rows ever matters.
  - Any UI change. The index status may report renamed counts through the
    existing scope tracker summary only if it already has a field for it.

## Approach and rejected alternatives

### Cache orphans (Wave 1)

- New table `embedding_cache_orphans (space_key TEXT, embed_key BLOB,
  orphaned_at INTEGER, PRIMARY KEY (space_key, embed_key)) WITHOUT ROWID`
  (`orphaned_at` in Unix seconds, matching `embedding_cache.created_at` /
  `now_secs()`) and index `idx_vector_entries_embed_key ON vector_entries
  (instance_id, embed_key)`, added by one schema step (next free
  `user_version`; upgrade test and idempotence test).
- `delete_unit_vectors_tracked` already returns the removed `(instance_id,
  embed_key)` pairs; every non-`RemoveRoot` caller (including
  `delete_unit_vectors`, which `ocr.rs` calls when replacing OCR passages on a
  re-OCR'd page) records them into `embedding_cache_orphans` (`INSERT … ON
  CONFLICT DO UPDATE SET orphaned_at = excluded.orphaned_at`) in the same
  transaction. `RemoveRoot` keeps its immediate prune, switches to the indexed
  reference check, and deletes any matching rows from
  `embedding_cache_orphans` rather than inserting them.
- A sweep `WriteCommand::SweepCacheOrphans { older_than_secs, limit }` deletes,
  per orphan row older than the grace period, the cache row when no
  `vector_entries` row of an instance in that space has the `embed_key`, and
  drops the orphan row in both cases. Bounded at `limit` rows (provisional
  1,000) per transaction so the single writer is never held long; it reruns
  while rows remain. The scheduler issues it when the semantic lane is idle,
  after reconcile finishes, and at most once per grace interval otherwise.
- Grace period: provisional **24 hours** (ADR-0065). Long enough for the
  delete-first order of an unpaired move, a cut and paste done in two steps,
  and an app restart between them; short enough that churn cannot accumulate.
- Backfill: the schema step does not scan. The first sweep after upgrade runs
  a one-time anti-join pass in bounded batches over `embedding_cache` rows
  with no referencing vector entry and seeds them into
  `embedding_cache_orphans` with `orphaned_at = now` (or gates deletion on
  `embedding_cache.created_at < older_than_secs`) so rows orphaned just before
  an upgrade still get the grace period, then marks backfill done in
  `store_meta`.

Rejected:

- *Prune immediately on delete* (call `prune_removed_embedding_cache` from
  `RemovePath`): the delete of an unpaired move commits before the create is
  embedded, so the move would embed every passage again (breaks I5 and
  SPEC-0007-R28's zero-embedding clause). It also scans all vector entries
  per delete.
- *Reference count column on `embedding_cache`*: every commit, re-chunk, and
  generation change must keep it exact; a missed path leaks or, worse, drops
  a live row. The orphan record is advisory and the sweep re-checks the truth.
- *Periodic full anti-join only, no orphan table*: `created_at` is the
  creation time, not the time a row lost its last reference, so a long-lived
  row orphaned seconds ago would be swept at once; and a full scan of a large
  store on a timer costs I/O for nothing.

### Watched renames and moves (Waves 2 and 3)

- `collect_watch_changes` gains a watch-side `Rename { from }` kind. It is
  produced from `RenameMode::Both` (two paths), from `RenameMode::Any` or
  `Other` with two paths, and by pairing a `From` with the next `To` of the
  same root in the same batch (and the same `notify` tracker id when the
  backend sets one). Anything unpaired keeps today's mapping. Coalescing per
  path keeps its current last-event-wins rule; a later `Remove` or `Upsert`
  of either path cancels the pairing and both fall back.
- `process_watch_batch` emits `ChangeKind::Renamed { from }`; for a folder it
  emits one renamed-prefix event instead of a rescan. Ignored/excluded paths
  are handled per endpoint instead of dropping the whole event: if the
  destination is ignored/excluded, emit `Removed` for `from` so the old entry
  does not stay stale in the index; if `from` is ignored and the destination
  is accepted, fall back to `Upsert`.
- The scheduler's `Renamed` arm checks the stored row at `from`: when it
  exists, the new path's `(size, modified_ns)` equals the stored signature,
  the normalized `ext` is unchanged (so changing `a.txt -> a.md` or `a.rs`
  re-extracts with the right extractor and `file_class`), and the new path is
  accepted by the ingress gate (R40), it submits `RenameFile` (keeps `FileId`,
  passages, vectors, and OCR rows; deletes any colliding destination row first
  in the same transaction, recording its removed `embed_key`s as orphans;
  updates `rel_path`, `path`, `doc_id = hash_key(new_path)`, `title`, `ext`,
  and filename entry), settles the old path's pending jobs as
  `Skipped { Vanished }`, and re-arms the new path's jobs (the fast lane's
  signature guard makes them no-ops; the semantic lane hits the cache).
  Updating `doc_id` keeps `commit_file`'s path-hash invariant so creating a
  new file at the old path never fails on `files.doc_id UNIQUE`. Otherwise it
  does today's `remove_path` plus `accept_path`.
- Folders: a new `WriteCommand::RenamePrefix { root_id, from, to }` deletes
  any existing destination rows under `to` first (recording their removed
  `embed_key`s as orphans), then matches children strictly on segment
  boundaries (`rel_path` under `from + "/"` without unescaped SQLite `LIKE`
  wildcard or ASCII case-folding pitfalls, so renaming `foo` never touches
  `foo2`), rewrites `rel_path` (`/`-separated), `path` (OS-separated), and
  `doc_id` for every matching file row in one transaction, and inserts every
  renamed `file_id` into `touched` so the filename index refreshes. The
  scheduler settles any pending jobs under the old folder prefix as
  `Skipped { Vanished }`, then stats and re-arms each file (files whose
  signature changed get a modify job).
- Cross-root moves (Wave 3): a `Remove` in root A and an `Upsert` in root B
  in the same batch, with the same file name, the same normalized `ext`, and
  the new path's signature equal to A's stored signature, become
  `WriteCommand::MoveFile { id, root_id, rel_path, path }`. It deletes any
  colliding destination row in root B first (recording its orphans), updates
  `root_id`, `rel_path`, `path`, `doc_id`, `title`, and `ext`, and inserts
  `id` into `touched` in one transaction (`RootCoverage` is computed on read
  from `files.root_id`, so both roots' counts reflect the move immediately).
  The scheduler settles pending jobs under `(old_root_id, old_rel_path)` and
  re-arms under `(new_root_id, new_rel_path)`. Ambiguous matches (two
  candidates) are not paired. Cross-root folder moves stay out of scope and
  fall back to delete plus create with zero embeddings.

Rejected:

- *Keep delete plus create and rely on the cache*: already the behaviour;
  repeats extraction and OCR for every moved file and every file of a renamed
  folder, and changes the `FileId`, which R23 forbids.
- *Pair by content hash at extraction time*: it needs the extraction this
  plan exists to avoid.
- *Pair across batches*: needs a pending-delete buffer and delays deletions
  from search; the cache fallback already covers delete-then-create across
  batches at zero embeddings once Wave 1 keeps the rows for the grace period.

### Records this changes

- SPEC-0006 §4.2 (`embedding_cache` "garbage collection by space"): amended
  to add reference-based collection and the orphan table.
- SPEC-0007-R23: text unchanged; its named tests gain
  `watched_rename_keeps_file_id_and_skips_extraction` and
  `watched_folder_rename_keeps_every_file_id`, which drive the real watcher
  mapping. Its status is corrected by D1 below until Wave 2 lands.
- New SPEC-0007 requirements R51 (orphan record and sweep, grace from
  ADR-0065) and R52 (watcher rename pairing and cross-root move).
- ADR-0065 sets the grace period and the sweep bounds (a default).

## Waves

### Wave 1 — Records and cache-orphan sweep

Gate: I5 (0 passages re-embedded on rename/move), I4, R3 (sweep memory),
S5 (search latency while sweeping); `cargo test --workspace`.

- [x] S1.1 Write ADR-0065 and the SPEC-0006 / SPEC-0007 (R51, R52, R23
  tests) amendments with their §6.1 test names; get them accepted (ADR-0029)
- [x] S1.2 Schema step: `embedding_cache_orphans` and
  `idx_vector_entries_embed_key`; upgrade and idempotence tests
- [x] S1.3 Record orphans on every non-`RemoveRoot` vector-entry delete (file
  delete, re-chunk, OCR page replacement via `delete_unit_vectors`) in the
  same transaction
- [x] S1.4 `SweepCacheOrphans` writer command with the indexed reference
  check and the bounded batch; `RemoveRoot` uses the same indexed check and
  clears matching orphan rows
- [x] S1.5 Scheduler issues the sweep (idle semantic lane, after reconcile,
  once per grace interval) and the one-time backfill pass

**Acceptance:** after a deletion and the grace period, the deleted file's
unshared cache rows are gone and shared rows stay; a delete followed by a
create of the same content within the grace period embeds nothing; the sweep
holds the writer for at most one bounded batch; upgraded stores reclaim
pre-existing orphans.
**Tests:** store `deleted_file_cache_rows_are_pruned_after_grace`,
`shared_cache_row_survives_deletion_of_one_copy`,
`orphan_referenced_again_is_not_pruned`, `orphan_sweep_is_bounded_per_batch`,
`orphan_sweep_is_idempotent`, `backfill_sweep_reclaims_preexisting_orphans`;
migration `schema_upgrade_adds_cache_orphans_and_embed_key_index` (upgrade
from the previous `user_version`, run twice); property
`sweep_never_deletes_a_referenced_cache_row`; engine
`delete_then_create_within_grace_embeds_nothing` (SPEC-0007-R28, R51).

### Wave 2 — Watched renames inside one root

Gate: I5, I4; `cargo test --workspace`.

- [x] S2.1 Characterize `notify` 9 rename events per platform (file rename,
  move to a sibling folder, folder rename) into fixtures for
  `collect_watch_changes` unit tests; record findings in Decisions
- [x] S2.2 Pair renames in `collect_watch_changes` (Both, Any/Other with two
  paths, adjacent From/To, tracker ids) into a watch-side `Rename`
- [x] S2.3 Scheduler `Renamed` arm and `RenameFile` hardening: ignored-path
  handling in `process_watch_batch`, signature + `ext` check, destination
  overwrite deletion and `doc_id` update in `RenameFile`, job settlement and
  re-arm, fallback to remove plus accept
- [x] S2.4 `RenamePrefix` writer command (segment-boundary match, destination
  overwrite deletion, `doc_id` + OS `path` update, `touched` refresh) and
  folder rename handling (including settling old-prefix pending jobs)

**Acceptance:** renaming or moving an unchanged file inside a root keeps its
`FileId`, OCR rows, passages, and vectors, runs zero extractions, zero OCR
pages, and zero embeddings; creating a new file at the old path afterwards
succeeds without a `doc_id` collision; a folder rename does the same for every
file under it; a renamed file whose content or extension changed gets
re-extracted cleanly; a rename to an unaccepted extension or an ignored path
removes the file.
**Tests:** unit `watcher_rename_pair_maps_to_renamed`,
`unpaired_rename_from_falls_back_to_remove`,
`later_remove_cancels_rename_pairing`; integration (counting extractor and
embedder) `watched_rename_keeps_file_id_and_skips_extraction` (SPEC-0007-R23),
`watched_folder_rename_keeps_every_file_id` (R23, R52),
`rename_then_create_at_old_path_succeeds`,
`renamed_with_changed_signature_gets_one_modify_job`,
`rename_changing_extension_reextracts`,
`rename_to_unaccepted_extension_removes_the_file` (R40, R42),
`rename_into_ignored_path_removes_the_file`,
`rename_over_existing_indexed_path_replaces_it`,
`renamed_ocr_file_keeps_ocr_rows`; existing `rename_keeps_vectors` and
`move_keeps_vectors` pass unchanged.

### Wave 3 — Moves between indexed roots

Gate: I5; `cargo test --workspace`.

- [x] S3.1 `MoveFile` writer command (root change, destination overwrite,
  `doc_id` update, `touched` refresh; per-root coverage read reflects the
  move) with store tests
- [x] S3.2 Cross-root pairing in the watcher batch by name plus signature,
  refusing ambiguous matches; scheduler wiring

**Acceptance:** moving an unchanged file from one indexed root to another
keeps its `FileId` and runs no extraction or embedding; both roots' coverage
counts are right afterwards; ambiguous or changed files fall back to delete
plus create with zero embeddings.
**Tests:** store `move_file_updates_root_and_coverage`; integration
`cross_root_move_keeps_file_id`, `ambiguous_cross_root_move_falls_back`,
`cross_root_move_into_excluded_path_removes_the_file`.

### Wave 4 — Evidence and close

- [x] S4.1 `seeky-bench` I4/I5 run and a store-size churn measurement
  (delete and re-create a corpus share, before and after the sweep); report
  under `docs/benchmarks/results/`
- [x] S4.2 Spec requirement statuses to Implemented, CHANGELOG entry (in the
  PR description, §4.6), manual Windows Explorer check (rename, move between
  folders and roots, cut and paste) queued in the maintainer queue

**Acceptance:** I5 = 0 passages, I4 holds, report committed; store size
after churn plus grace returns to within the report's stated tolerance of the
pre-churn size.
**Tests:** the benchmark report; `python tools/spec-tests/spec_tests.py --check`.

## Affected files and modules

- `crates/seeky-store`: `schema.rs` (schema step), `writer.rs` (orphan
  record in `delete_unit_vectors_tracked` / `delete_unit_vectors`,
  `SweepCacheOrphans`, `RenameFile` collision + `doc_id` fix, `RenamePrefix`,
  `MoveFile`, `RemoveRoot` reference check + orphan cleanup), `ocr.rs`
  (covered via `delete_unit_vectors`), `generations.rs` (space GC also clears
  orphan rows), tests `embedding_cache.rs`, `migration.rs`, `writer.rs`,
  `reconcile.rs`.
- `crates/seeky-engine`: `engine.rs` (`collect_watch_changes`,
  `process_watch_batch`), `indexing/scheduler.rs` (`Renamed` arm, sweep
  trigger), `indexing/mod.rs` (event docs), tests `embedding_cache.rs`,
  `indexing_pipeline.rs`, new `watched_renames.rs`.
- `docs/adr/0065-*.md`, `docs/adr/README.md` (index edit proposed in the PR),
  `docs/specs/SPEC-0006-*.md`, `docs/specs/SPEC-0007-*.md`,
  `docs/benchmarks/results/`.
- **Public contracts (§4.2):** SQLite schema (new table, new index, new
  `user_version`; existing stores upgrade forward, an older app refuses the
  newer store as today). Behaviour: `FileId` now survives watched renames and
  cross-root moves (callers holding a `FileId` see the same id at the new
  path), while `doc_id` updates to the new path hash so a new file at the old
  path never collides on `files.doc_id UNIQUE`. No Tauri command, event
  payload, setting, or `Engine` API changes.
- Overlap: the memory-pressure plan touches `indexing/scheduler.rs` and the
  SPEC-0007 header; land after it merges or rebase on it.

## Risks and rollback

- **Wrong pairing** (two different files paired as a rename): guarded by the
  signature check, the same-batch rule, and refusing ambiguous cross-root
  matches; a wrong pairing would show stale content at the new path until the
  next modify. Test `ambiguous_cross_root_move_falls_back`.
- **Sweep deletes a live row**: impossible by construction (the sweep checks
  references at delete time in the writer); the property test guards it. The
  worst real case is a race with an in-flight lane lookup, which costs one
  embedding, never a wrong vector.
- **Writer stalls**: sweep batches are bounded; search never waits on the
  writer.
- **Rollback:** Waves 2 and 3 revert cleanly (behaviour returns to delete
  plus create). Wave 1's schema step bumps `PRAGMA user_version` and is
  forward-only: reverting the sweep logic while keeping the schema step is
  safe, whereas downgrading to an older binary on an already-migrated store
  triggers `SchemaTooNew` and requires rebuilding the store.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| 1 | Grace period for orphaned cache rows | 1 h; 24 h; 7 d | 24 h, provisional, in ADR-0065; revisit with the S4.1 churn report | S1.1 |
| 2 | Is Wave 3 (cross-root moves keep `FileId`) worth the root-change path, or is the zero-embedding fallback enough? | Keep Wave 3; drop it | Keep: it saves extraction and OCR for scanned documents moved between roots | S3.1 |
| 3 | Add a Windows `FileKey` so reconcile also recognizes renames on Windows | Follow-up plan; never | Follow-up plan, once this one lands | none |

## Decisions

### D1 — SPEC-0007-R23 is marked Implemented but the live watcher does not meet it (2026-12-05)

- By: llm:claude-opus-5-5
- Options: correct R23's status now in this plan's S1.1 amendment; leave it
  until Wave 2 lands
- Chosen: S1.1 sets R23 to "Partially implemented (scheduler path only;
  watcher pairing in this plan)", and S2.4 sets it back to Implemented with
  the new tests, because §3 says the higher document wins and the record
  must be true
- Revert: restore the status line

### D2 — Records numbering and shared indexes (2026-12-05)

- By: llm:claude-opus-5-5
- Options: wait for the memory-pressure plan to merge; number after it now
- Chosen: number after it now (ADR-0065, SPEC-0007 v0.15, R51, R52) so the
  two plans never collide; the ADR index line and the specs index are shared
  files (AGENTS.md §4.6) and are proposed in the PR description instead
- Revert: renumber at merge if the other plan is abandoned

### D3 — What `notify` 9 emits for renames (S2.1, 2026-12-05)

- By: llm:claude-opus-5-5
- Findings (from the `notify` 9 backends' source, recorded as the unit
  fixtures in `engine.rs` tests):
  - Windows (`ReadDirectoryChangesW`): `Modify(Name(From))` then
    `Modify(Name(To))`, adjacent, one path each, no tracker; a folder rename
    is the same pair for the folder only. A rename over an existing file
    reports `Remove` of the target first.
  - Linux (inotify): `From` and `To` with the same cookie as tracker, then a
    synthesized `Both` with both paths and that tracker.
  - macOS (FSEvents): single-path `Modify(Name(Any))` per endpoint, which
    stays unpaired (falls back to removal plus create; reconcile pairs it).
- Chosen: pair on `Both`/two-path `Any`, on tracker ids, and on adjacent
  untracked `From`→`To`; a later plain event on either endpoint cancels the
  pair; a rename chain collapses to its origin; a duplicate `Both` after a
  tracked pair is ignored.
- Revert: restore the old mapping (`Remove` + `Upsert`).

### D4 — Re-arm only paths that had pending work; R23 tests tightened (2026-12-05)

- By: llm:claude-opus-5-5
- Options: re-arm every renamed path (the plan's text); re-arm only paths
  whose old key had pending jobs
- Chosen: re-arm only those. A path with no pending job is fully indexed;
  its re-armed jobs would be signature-guard no-ops that still cost a
  `JobFinished` per file and a cache lookup per passage. Paths with pending
  work get it back at the new key, so nothing is lost.
- `rename_keeps_vectors` and `move_keeps_vectors` waited for a cache hit,
  which the old remove-plus-create path produced; with the row kept there is
  no lookup at all, so they now wait for the new path to be searchable and
  assert zero new hits. Their outcome assertions (no embedding, full
  coverage, findable) are unchanged.
- Revert: call `rearm_path` unconditionally.

### D5 — Cross-root moves travel on a crate-private intake message (S3.2, 2026-12-05)

- By: llm:claude-opus-5-5
- Options: a new public `indexing::ChangeKind` variant; a crate-private
  `Intake::Move(CrossRootMove)` beside `Intake::Change`
- Chosen: the crate-private message, so the public `ChangeKind` and
  `FileChangeEvent` stay as they are (the plan promises no `Engine` API
  change). `process_watch_batch` pairs after its per-event mapping, so a
  destination the new root ignores never pairs and the source is removed.
- Revert: drop `pair_cross_root_moves`; the batch is removal plus create.

## Log

- 2026-12-05 — llm:claude-opus-5-5 — plan written after tracing deletion and
  rename handling (writer `RemovePath`, `collect_watch_changes`, reconcile
  `apply_renames`).
- 2026-12-05 — llm:gemini-4-neon — review edits folded in: `doc_id` collision
  and destination-overwrite handling on `RenameFile`/`RenamePrefix`/`MoveFile`,
  ignored-destination handling in `process_watch_batch`, `RemoveRoot` vs.
  orphan-recording alignment, `orphaned_at` Unix-seconds unit, `ocr.rs`
  coverage, `ext`-change fallback, `RenamePrefix` segment-boundary and
  pending-job rules, backfill grace preservation, `user_version` rollback
  correction, and cross-root folder moves explicitly out of scope.
- 2026-12-05 — llm:claude-opus-5-5 — approved by the maintainer; took ownership on `plan/2026-12-05-deleted-file-cache-and-rename-reuse`; S1.1: ADR-0065, SPEC-0006 v0.10 (schema step 10), SPEC-0007 v0.15 (R51, R52, R23 Partially implemented per D1).
- 2026-12-05 — llm:claude-opus-5-5 — S1.2: schema step 10 (v9 → v10) with `schema_upgrade_adds_cache_orphans_and_embed_key_index`.
- 2026-12-05 — llm:claude-opus-5-5 — S1.3: `delete_unit_vectors_tracked` records orphans for every non-`RemoveRoot` delete (file delete, `RemovePath`, re-chunk, OCR page replacement); test `vector_deletes_record_cache_orphans`.
- 2026-12-05 — llm:claude-opus-5-5 — S1.4: `crates/seeky-store/src/cache_orphans.rs` (sweep, cursor-resumed backfill, indexed reference check), `WriteCommand::SweepCacheOrphans`, `ReadSnapshot::cache_sweep_pending`; `RemoveRoot` prunes through the same check (no full `vector_entries` scan) and clears orphan records; space GC drops orphan records of collected spaces. Tests: the six R51 store tests and the property test.
- 2026-12-05 — llm:claude-opus-5-5 — S1.5: the scheduler sweeps orphans when the semantic lane idles (first after each finished reconcile, then at most hourly; up to 8 batches of 1,000 per tick, yielding to queries; skipped while reconcile walks); test `delete_then_create_within_grace_embeds_nothing` and unit `cache_sweep_runs_first_after_reconcile_and_hourly`.
- 2026-12-05 — llm:claude-opus-5-5 — S2.1–S2.4: rename shapes recorded (D3); `collect_watch_changes` pairs renames (`WatchCoalescer`), `process_watch_batch` applies ignore rules per endpoint, the scheduler's `Renamed` arm keeps the row (`RenameFile` with destination-collision delete and `doc_id` update) or falls back, and `RenamePrefix` moves folders on segment boundaries; re-arm per D4. Tests: the three watcher unit tests, eight `embedding_cache` integration tests, store `renamed_ocr_file_keeps_ocr_rows`; SPEC-0007 v0.16 (R23 Implemented, R52 Partially implemented).
- 2026-12-05 — llm:claude-opus-5-5 — S3.1–S3.2: `WriteCommand::MoveFile` (the writer's `rename_file` with the new root), `pair_cross_root_moves` in `process_watch_batch` (one removal and one arrival with the same name in different roots, matching stored signature), scheduler `move_path` with fallback (D5). Tests: store `move_file_updates_root_and_coverage`; `cross_root_move_keeps_file_id`, `ambiguous_cross_root_move_falls_back`, `cross_root_move_into_excluded_path_removes_the_file`.
- 2026-12-05 — llm:claude-opus-5-5 — S4.1: report `docs/benchmarks/results/2026-12-05-rename-reuse/` (harness `rename_reuse_r52.rs`). I5 = 0 passages, 0 extractions, 0 cache lookups, 800/800 `FileId`s kept for watched rename, move, and folder rename; delete-then-paste within grace embeds 0; churn after sweep + re-create is +0.72 % (tolerance 1 %); I4 startup reconcile 39 ms.
- 2026-12-05 — llm:claude-opus-5-5 — S4.2: SPEC-0007 v0.17 (R51, R52 Implemented); CHANGELOG line, ADR/spec index lines, and the manual Windows Explorer check proposed in the PR description (§4.6). Plan done; evidence: `docs/benchmarks/results/2026-12-05-rename-reuse/report.md`.
