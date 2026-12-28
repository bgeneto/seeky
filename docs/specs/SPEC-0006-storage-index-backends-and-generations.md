# SPEC-0006 — Storage, index backends, index generations, and embedding channels

| Field | Value |
|---|---|
| Status | v0.23 adds R66-R69 (a delete does not merge the full-text index, ADR-0098; an exit has a limit, ADR-0099), accepted (delegated: llm:claude-opus-5-6@revision-unavailable, 2026-12-23, ADR-0029). v0.22 adds R63-R65 and amends R60-R61 (status rows kept by the writer, ADR-0097, accepted (delegated: llm:claude-opus-5-6@revision-unavailable, 2026-12-23, ADR-0029)). v0.21 amends R18, R19 and R60 and adds R61-R62 (deferred store checks, ADR-0096, accepted by maintainer direction, 2026-12-23). v0.20 adds R60 (the idle clean-shutdown stamp and the quick_check skip, ADR-0095). v0.19 amends R44 (the high-DF set is published from a validated persisted memo at open and warmed asynchronously on the writer, ADR-0095). v0.18 adds R59 (schema v14 extraction recipe stamps, Implemented, ADR-0091). Implemented (Accepted 2026-11-27, gate H7; v0.17 adds R58 (schema v13 `files.lossy_replacements` + one-time async `encoding_backfill_v1`, `Implemented`, ADR-0087); v0.16 amends R57 (one-character numeric query terms kept, ADR-0086); v0.15 adds R57 (scored filename mode, `Implemented`, ADR-0083) and amends R23; v0.14 amends R45 so filename matching folds Unicode case and diacritics; v0.13 adds R46–R55 (snapshot-cache invalidation, tiered compaction, pooled applier reader, probe configuration, one-statement vacuum, re-armed idle vacuum, single-count storage totals, clean pre-v11 recreation, closed orphan paths, bounded passage-context hydration) with plan `2026-12-06-performance-auto-storage-and-bench-hardening`, all `Implemented`; v0.12 adds R44/R45 with plan `2026-12-05-lexical-query-pruning-and-nfc`, ADR-0070; v0.11 adds schema v11 and R41-R43 with plan `2026-12-05-sota-vector-and-storage-engine`, ADR-0066/0067; schema step 10 added in v0.10; schema step 9 added in v0.9; schema steps 7 and 8 recorded in v0.8; `file_coverage` schema step added in v0.7; §4.5 amended in v0.3; schema step 4 added in v0.4; §4.6 amended in v0.5; R4/R5 retired; all active requirements Implemented) |
| Version | 0.38 (plan `2026-12-27-economical-and-full-speed-modes`, step S4.8: adds R83, open (a commit is published before the vector files are written); amends §5.1), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation); 0.37 (plan `2026-12-26-rebuild-damaged-index`, step S1.1, 2026-12-27, [ADR-0123](../adr/0123-a-damaged-index-is-rebuilt-on-request.md): adds R82, open (a damaged index is rebuilt on request); amends R18, Q10, §4.1, §4.5, and §5.5), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation); 0.36 (`main` and the plan `2026-12-25-search-ranking` joined, 2026-12-27; both used some version numbers for different changes, see the changelog); 0.35 (plan `2026-12-25-search-ranking`, step S10.1: R45, a word of a strict query too is searched as it was typed), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.34 (plan `2026-12-25-search-ranking`, step S8.4: R81, data files have no vectors), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.33 (plan `2026-12-25-search-ranking`, step S6.1: R77 to R79, speed; amends R10, R46, R57, R73, and §4.5), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.32 (plan `2026-12-25-search-ranking`, step S4.11: a hit by name no longer says whether it holds every word, R72, and the lists are candidates for one score, R30), under ADR-0110; 0.31 (plan `2026-12-25-search-ranking`, step S4.8: what a search keeps holds no read of the store, R76); 0.30 (plan `2026-12-25-search-ranking`, step S4.1, [ADR-0110](../adr/0110-one-relevance-score.md)), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.29 (plan `2026-12-25-search-ranking`, step S3.1, [ADR-0109](../adr/0109-the-words-of-a-query-are-read-once.md)), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.28 (plan `2026-12-25-search-ranking`, step S2.1, [ADR-0106](../adr/0106-every-file-can-be-found.md): R57, the names of all files, and R71 and R72, the identity of a file and the table of names), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.27 (plan `2026-12-25-search-ranking`, [ADR-0105](../adr/0105-a-measurement-names-what-it-measured-and-expires.md): R23, R30, R44, a derived set stores the version of its rules, accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-25, ADR-0029)); 0.26 (plan `2026-12-25-common-words-in-search`, ADR-0104: R44, the memo `high_df_v2`, accepted by maintainer directive, 2026-12-25); 0.25 (plan `2026-12-23-user-exclusions`, ADR-0101: R70, use of `roots.exclusions`, accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-23, ADR-0029)); 0.24 (plan `2026-12-23-idle-gpu-memory-and-code-coverage`: R64, sums leave out what a finished source file does not embed, accepted (delegated: llm:claude-opus-5-6@revision-unavailable, 2026-12-23, ADR-0029)); 0.23 (plan `2026-12-23-bounded-fts-merge`, ADR-0098 and ADR-0099: bounded full-text merge and bounded exit); 0.22 (plan `2026-12-22-large-index-responsiveness`, ADR-0097: per-file status rows, schema v15); 0.21 (plan `2026-12-22-large-index-responsiveness`, ADR-0096: deferred store checks); 0.18 (plan `2026-12-08-extractor-recipe-versions`, ADR-0091: schema v14 `files.extract_format`/`extract_version`, `roots.extract_recipes`) |
| Owner | Maintainer |
| Phase / work packages | Phase 2 — WP-2.4, WP-2.5, WP-2.13 (storage side; SPEC-0005 owns the manifest and `Embedder` side); Phase 3 — WP-3.7 |
| Crates touched | `seeky-core` (IDs, index traits, generation and channel types, `IndexError`), `seeky-store` (schema, migrations, writer actor, reader pool, as-built backends, generations, embedding-cache table), `seeky-search` (retrieval through the traits; the score over N candidate lists), `seeky-engine` (generation manager, wiring) |
| Governing docs | [vision](../product/vision.md) P3, P4, P7, P8 and §5.3, §6; [ADR-0015](../adr/0015-engine-first-architecture.md); [ADR-0018](../adr/0018-lexical-first-availability.md); [ADR-0019](../adr/0019-single-inference-engine.md) decisions 6–7; [ADR-0020](../adr/0020-pluggable-index-backends.md); [ADR-0023](../adr/0023-multimodal-ready-engine.md) decision 1; [ADR-0024](../adr/0024-source-code-indexing-opt-in.md); [ADR-0025](../adr/0025-automatic-provider-opt-in-gpu-tier-full-speed.md) items 6–7; [architecture/overview](../architecture/overview.md) §4–§5; [architecture/indexing](../architecture/indexing.md) §2.5–§4; [architecture/inference-and-models](../architecture/inference-and-models.md) §6–§8; [ADR-0058](../adr/0058-large-document-work-budgets.md) (`file_coverage`); [SPEC-0001](SPEC-0001-workspace-and-crate-boundaries.md) §4.2, §4.4; [SPEC-0002](SPEC-0002-engine-api.md) §5.2, §5.5, §9 |
| Benchmark gates | S1, S2, S5, I1, R3, R4, R5 (from `docs/benchmarks/methodology.md` §5); V4 when a visual channel exists (§5.6) |

## 1. Problem and goal

The PoC store is one SQLite file opened through one mutex-guarded connection
(`crates/seeky-store/src/db.rs`). Its schema is created by `CREATE TABLE IF NOT
EXISTS` plus ad hoc `ensure_column` calls, with no schema version. Lexical
(FTS5), filename (`instr` over title and path), and vector (f32 BLOBs, exact
scan of every vector on every query) retrieval are free functions behind a
`SearchStore` trait that lives in `seeky-store` and returns SQLite-shaped data.
Vectors carry only their length: vectors from different backends and precisions
mix in one table (audit A5), the dense path skips query vectors whose length is
not the hardcoded `DIM` (audit, ADR-0019), and search waits for indexing writes
on the shared mutex (audit A7). Nothing records which model produced a vector,
so a model change cannot be made without mixing spaces or taking search down.

This spec defines the storage contract the rest of the engine builds on: a
versioned schema with transactional migrations from the PoC database; one
store-writer actor and a pool of WAL readers so that search never waits for
indexing; swappable lexical, filename, and vector index backends behind traits
in `seeky-core`, with the as-built implementations behind them first and the
winners chosen later by bake-off (P7); and **index generations** grouped by
**embedding channel**, so a model, revision, dimension, recipe, or backend
change builds a new generation in the background and is promoted atomically,
vectors from different spaces are never mixed, and raw scores from different
modalities are never compared (ADR-0019 decision 7, ADR-0023 decision 1).

Done means: the PoC database opens and migrates without data loss and with
identical lexical and filename results; a search runs to completion while the
writer is mid-transaction and while a new generation is being built; a model
swap happens with no search downtime; a crash at any point leaves a store that
reopens consistent; storage failures surface as typed errors that never carry
document text, file names, or paths; and every derived index can be rebuilt
from SQLite plus the embedding cache (ADR-0020).

## 2. Scope

- **In:**
  - Storage layout under the data directory; schema v2 DDL; schema versioning;
    forward-only transactional migrations, including PoC → v2 (WP-2.4).
  - The store-writer actor, the WAL reader pool, read snapshots, and the lock
    rules that keep search independent of indexing (WP-2.4).
  - Typed storage errors, crash consistency between SQLite and external index
    files, corruption detection, disk-full behavior, disk accounting and
    pre-flight hooks, and log/error privacy (WP-2.4, WP-3.7).
  - `LexicalIndex`, `FilenameIndex`, `VectorIndex` traits and their writer
    counterparts in `seeky-core`; the guarantees every backend must meet; the
    as-built FTS5, SQL filename, and exact-f32 adapters; retrieval in
    `seeky-search` only through the traits (WP-2.5).
  - Embedding channels, retrieval-unit modality and locators, the
    `visual_units` table, per-modality vector instances, and N tagged candidate
    lists, with text-only behavior unchanged (WP-2.13, storage and
    retrieval side).
  - Index generations: recipe, space key, build keys, lifecycle (building,
    active, retired, abandoned), background rebuild, catch-up, atomic
    promotion, garbage collection, and query-time space checks (WP-3.7).
  - The `embedding_cache` table, its key, its garbage collection by space, and
    its reference-checked orphan sweep (schema step 10, ADR-0065).
  - Schema skeletons for `jobs` and `models` (WP-2.4 deliverable).
- **Out:**
  - Model manifest, `space` ID declaration, ONNX variants, parity vectors and
    parity groups, the image capability on `Embedder`, and vision-session
    residency → SPEC-0005 (WP-2.1, WP-2.13) and SPEC-0012 (parity-on-load).
  - Job-queue semantics, two-speed lane scheduling, embedding-cache hit/miss
    and rename/copy behavior (gate I5), reconcile, the governor → SPEC-0007.
  - Extraction, chunking rules and chunker versions, language ID, the
    source-code extension list → SPEC-0008.
  - Choice of the lexical engine and analyzers (WP-2.7), filename index
    structure (WP-2.8), vector store, ANN, and vector quantization including
    whether the cache keeps full-precision vectors (WP-2.9), chunking (WP-2.10):
    bake-offs with their own reports and ADRs. This spec fixes only the
    contracts those winners must satisfy.
  - Ranking, the score, calibration, document layer → SPEC-0010. Visual-unit
    selection, visual ranking, image queries → SPEC-0016.
  - Public `Engine` API for model selection, generation status, and rebuild
    progress → SPEC-0002 v2 (§7 Q9); UI → SPEC-0014.
  - Idle maintenance (vacuum, compaction, full integrity checks) and soak
    testing → WP-8.2. The opt-in GPU quality tier → post-1.0 (ADR-0025 item 8);
    this spec only leaves room for a retained generation.

## 3. Requirements (EARS)

Requirements are grouped by work package; the WP is named in the ID's group
heading row so an implementer can pick the rows of one WP.

| ID | Requirement | Verification | Status |
|---|---|---|---|
| | **Storage layout, schema, migrations (WP-2.4)** | | |
| SPEC-0006-R1 | The store shall keep all of its files under the data directory given in `StoreConfig` (`seeky.db` and its WAL/SHM files, `index/`, `cache/`, §4.1), shall record locations inside the database only as paths relative to that directory, and shall never create, modify, or delete a file outside it. | unit `store_writes_only_under_data_dir`; unit `db_records_relative_locations_only`; fault test `gc_refuses_paths_outside_index_dir` | Implemented (WP-2.4) |
| SPEC-0006-R2 | The store shall record its schema version in `PRAGMA user_version`; when it opens an empty database it shall create the latest schema, and when it opens a database already at the latest version it shall execute no DDL. | unit `empty_db_gets_latest_schema`; unit `current_db_open_runs_no_ddl` | Implemented (WP-2.4) |
| SPEC-0006-R3 | When the store opens a database at an older supported version, it shall apply each forward migration step in its own `IMMEDIATE` transaction that also sets `user_version`; if a step fails, then the database shall remain at the previous version with its previous contents and the store shall return `StoreError::MigrationFailed { from, to }`. **At v0.11 no forward step exists:** v11 is the newest schema and every pre-release `< v11` store is recreated in place without keeping a copy (ADR-0066; plan `2026-12-06-performance-auto-storage-and-bench-hardening` decision D4, R53), so the harness is exercised only by the first released v11 → v12 step. | unit `current_db_open_runs_no_ddl`; unit `older_known_schema_is_recreated_cleanly_at_open` (no step runs) | Implemented (WP-2.4; v0.11 reset) |
| SPEC-0006-R4 | **Retired in v0.11.** When the store opens a pre-release PoC database (`user_version` 0 with the PoC table fingerprint), it shall quarantine the database and create a fresh v11 store instead of migrating it (v0.11 D1, pre-release reset). | unit `pre_release_schema_quarantines_and_recreates_at_v11` (R2/R6 row) | Retired (v0.11, ADR-0066) |
| SPEC-0006-R5 | **Retired in v0.11.** No PoC embedding vectors are imported because no PoC database is migrated; the quarantined file is never read. | unit `pre_release_schema_quarantines_and_recreates_at_v11` (R2/R6 row) | Retired (v0.11, ADR-0066) |
| SPEC-0006-R6 | If the database's `user_version` is newer than the binary supports, then the store shall return `StoreError::SchemaTooNew { found, supported }`; if the database is non-empty but matches no known schema fingerprint, then it shall return `StoreError::UnrecognizedSchema`; in both cases it shall not write to the database. | unit `newer_schema_is_refused_without_writes`; unit `unknown_schema_is_refused_without_writes` (file hash unchanged) | Implemented (WP-2.4) |
| | **Writer, readers, and concurrency (WP-2.4)** | | |
| SPEC-0006-R7 | The store shall perform every write to SQLite and to every index instance through one store-writer actor; all other connections shall be opened read-only (`query_only`), so that a write attempted on a reader connection fails. | unit `reader_connections_reject_writes`; inspection: one constructor of the write connection, owned by the writer thread | Implemented (WP-2.4) |
| SPEC-0006-R8 | The writer shall group submitted write commands into transactions bounded by `store.writer.max_batch_units` and `store.writer.max_batch_ms`, and shall resolve each submission with the `ChangeSeq` at which it became durable (or a typed error); after that resolution, every new read snapshot shall observe the write. | unit `writer_batches_respect_unit_and_time_bounds` (fake clock); unit `committed_write_visible_to_next_snapshot` | Implemented (WP-2.4) |
| SPEC-0006-R9 | While the writer holds an open write transaction, a read snapshot shall open and a lexical, filename, and vector query shall complete against the last committed state without waiting for the writer. | integration `search_completes_while_writer_txn_is_open` (writer parked on a barrier inside the transaction; no sleeps) | Implemented (WP-2.4) |
| SPEC-0006-R10 | The store shall not hold any store lock, SQLite transaction, or read snapshot across inference or user-file I/O: the writer shall accept only prepared data, and its thread shall never call an `Embedder`, an extractor, or a filesystem API on a user file. From step S6.2 of plan `2026-12-25-search-ranking` on (SPEC-0002-R82), the query is embedded on a thread of its own while other threads of the search read: no thread holds a store lock, SQLite transaction, or read snapshot while it runs a model or waits for one. | inspection (SPEC-0001 §4.4 matrix: `seeky-store` depends on neither `seeky-infer` nor `seeky-extract`); unit `writer_api_takes_prepared_data_only` (compile-level: no callback parameters); from S6.2: `the_quick_list_does_not_wait_for_the_model` (SPEC-0002-R82) | Implemented (WP-2.4) |
| SPEC-0006-R11 | Each search shall read through one `ReadSnapshot` that pins one committed SQLite read transaction and one `GenerationSnapshot` per channel, and shall release it when the search ends; units returned by an index but absent from SQLite in that snapshot shall be dropped during hydration and counted, never returned and never an error. | unit `snapshot_pins_one_committed_state`; unit `hydration_drops_units_deleted_after_index_read` | Implemented (WP-2.4) |
| | **Errors, privacy, disk, crash safety, corruption (WP-2.4; generation parts WP-3.7)** | | |
| SPEC-0006-R12 | The store shall report failures only through the typed variants of `StoreError` and `IndexError` (§4.6), shall not panic on malformed database content or index files, and shall have no free-text catch-all variant. | unit `malformed_rows_yield_typed_errors`; fuzz-style property `corrupt_index_bytes_never_panic`; inspection of the enums | Implemented (WP-2.4) |
| SPEC-0006-R13 | No `StoreError` or `IndexError` `Display` text, `Debug` text, or `tracing` span field or event emitted by `seeky-store` shall contain passage or document text, query text, a file name, a root or file path, or the data-directory path; fields are limited to IDs, kinds, counts, sizes, sequence numbers, and durations. | unit `store_errors_contain_no_sentinels` (fixtures seeded with sentinel text, names, and paths; every variant constructed); unit `store_spans_contain_no_sentinels` (capturing `tracing-subscriber` layer) | Implemented (WP-2.4) |
| SPEC-0006-R14 | The store shall expose `storage_report()` returning bytes per component (SQLite main file, WAL, each index instance, embedding cache) and unit counts per generation, computed without reading user files. | unit `storage_report_sums_components`; consumed by `seeky-bench perf` (SPEC-0003-R27) | Implemented (WP-2.4) |
| SPEC-0006-R15 | If a write fails because the disk is full, then the writer shall roll back that transaction, resolve the affected submissions with `StoreError::DiskFull`, emit a typed `StorageEvent::DiskFull`, and reject further writes with `WritesPaused` until `resume_writes()` is called, while read snapshots and searches continue to work. A transaction that began before the last `resume_writes()` and is refused after it shall resolve with `DiskFull` too, but shall neither pause the writes nor emit the event: it says nothing about the disk as it is now. | fault test `disk_full_rolls_back_and_pauses_writer` (fail point returning `SQLITE_FULL`); integration `search_works_while_writer_paused`; integration `a_refusal_from_before_the_resume_pauses_nothing` | Implemented (WP-2.4) |
| SPEC-0006-R16 | If the process is killed at any point of a writer commit or an index-instance commit, then on reopen the store shall be consistent: every submission resolved as durable is present, every unresolved submission is either fully present or fully absent, and no index instance contains a unit that SQLite does not. | crash test `kill_during_commit_is_atomic` (child process killed at each fail point, then reopened) | Implemented (WP-2.4) |
| SPEC-0006-R17 | The writer shall commit a change to SQLite, together with its outbox rows, before applying it to any index instance stored outside SQLite; on open, the store shall replay outbox entries above each external instance's `applied_through` idempotently, and shall prune outbox rows that every live external instance has applied. `applied_through` shall reach the sequence of a commit only when all outbox rows of that commit are applied, however many steps they take; with the last of its rows, an instance shall reach the sequence of the last commit, because the later ones had nothing for it (v0.23). (v0.21, ADR-0096) While a deferred page check is pending, the store shall apply nothing; the outbox keeps the entries and R61 replays them. | unit `external_apply_follows_sqlite_commit`; crash test `outbox_replay_after_kill_converges`; property `replay_is_idempotent`; unit `commit_with_a_long_outbox_is_never_half_applied` | Implemented (WP-2.4) |
| SPEC-0006-R18 | If SQLite reports the database as corrupt or not a database when opening, then the store shall return `StoreError::Corrupt { component: Database }` without modifying or deleting any file; it shall replace the database with a new one only when the caller asks for a rebuild (R82). (v0.21, ADR-0096) Damage found by a deferred page check is reported the same way by the checks (R61) and by the next open. (v0.37, [ADR-0123](../adr/0123-a-damaged-index-is-rebuilt-on-request.md)) R82 says what else counts as damage, makes such an open leave the marker of R61, which is the one file that it writes except for the finish of R82, and replaces a damaged database only on request. The rebuild of R82 is the only way in which a damaged database is replaced, and no copy of the damaged file stays. | fault test `corrupt_db_is_reported_and_untouched`; store `an_index_without_the_marker_is_not_rebuilt`; store `a_file_that_is_not_a_database_is_rebuilt_empty`; store `a_rebuild_changes_nothing_outside_the_data_folder` | Implemented (WP-2.4; v0.37: R82) |
| SPEC-0006-R19 | If an index instance is missing, fails a checksum recorded in its manifest, or records an `applied_through` greater than the database's `commit_seq`, then the store shall mark it `invalid`, report its retriever unavailable in the generation snapshot, and let the engine rebuild it from SQLite and the embedding cache, while the other retrievers keep serving. (v0.21, ADR-0096) When the caller defers the checks, the checksums are verified after the open (R61); presence, size, sequence, and the manifest are always checked at open. The files of a `flat-int8-mmap` instance are those of the component's own manifest; `GENERATION.json` is written after it and may name files that a merge replaced. | fault tests `missing_instance_is_marked_invalid`, `instance_ahead_of_db_is_invalid`, `checksum_mismatch_is_invalid`; integration `lexical_serves_while_vector_instance_rebuilds` | Implemented (WP-2.4; the search: SPEC-0010-R77, plan `2026-12-25-search-ranking`) |
| | **Index backend traits (WP-2.5)** | | |
| SPEC-0006-R20 | `seeky-core` shall define the `LexicalIndex`, `FilenameIndex`, and `VectorIndex` read traits and their writer traits (§4.4) using only `seeky-core` types; `seeky-search` shall perform first-stage retrieval only through these traits and shall contain no SQL and no `rusqlite` type; the PoC `SearchStore` trait shall be removed. | inspection; `cargo tree -p seeky-search -e normal` shows no `rusqlite`; build fails if `SearchStore` is referenced | Implemented (WP-2.5) |
| SPEC-0006-R21 | Every backend shall return at most `limit` hits, each with a finite score where higher is better, ordered by score descending and then by unit ID ascending, containing only units committed at or before its snapshot and not deleted in it, and identical output for identical snapshot and input. | generic conformance suite `backend_conformance::*` instantiated for every backend (§6.1); property `results_sorted_bounded_finite_deterministic` | Implemented (WP-2.5) |
| SPEC-0006-R22 | Where a backend declares `supports_pushdown`, it shall apply a `UnitFilter` during retrieval so its hits are the top `limit` among allowed units only; where it does not, the caller shall post-filter and report the filter application as `Post` (SPEC-0002 §9.4.4), never as `Pushdown`. | conformance `pushdown_returns_top_k_of_allowed_units`; unit in `seeky-search` `non_pushdown_backend_reports_post` | Implemented (WP-2.5) |
| SPEC-0006-R23 | The default backends — FTS5 lexical with `unicode61 remove_diacritics 2` over contentless-delete tables, SQL filename matching in the mode of the ranking configuration (`scored` by default, whose order R57 governs, ADR-0083; `substring` is the first matcher, R45-folded, newest first), and `flat-int8-mmap` with `f16le` rescoring — shall sit behind the traits with no ranking change inside their documented tolerances: the SPEC-0002 golden lexical and hybrid tests shall pass with the committed snapshot of their baseline (SPEC-0002 §5.5), and the exact f32 scan remains the diagnostic control behind `vector-challenger`. | `golden_lexical`; `golden_hybrid_cpu` (`hw-tests`); conformance suite | Implemented (v0.11, ADR-0066/0067) |
| SPEC-0006-R24 | A vector instance shall take its dimension, element encoding, metric, modality, and space key from its `VectorSpace` (recorded with the generation), never from a constant; if a vector to insert or a query vector has another length or contains a non-finite value, then the instance shall return `IndexError::DimensionMismatch` or `IndexError::NonFiniteVector` and change nothing. | property `vector_index_accepts_any_recorded_dimension` (1..=4096); unit `wrong_length_vector_is_rejected`; unit `non_finite_vector_is_rejected`; inspection: no dimension constant in `seeky-store`, `seeky-search`, `seeky-core` | Implemented (WP-2.5) |
| | **Embedding channels and modality (WP-2.13)** | | |
| SPEC-0006-R25 | The store shall always contain the `text` channel; every retrieval unit shall carry a modality (`text` for passages, `image` for visual units) and a locator; the `visual_units` table shall exist in schema v2 and stay empty unless a channel declaring the `image` modality exists. | unit `text_channel_always_exists`; unit `visual_units_empty_without_image_channel` | Implemented (WP-2.13) |
| SPEC-0006-R26 | Each generation shall belong to exactly one channel; a channel shall have at most one `active` and at most one `building` generation; the text channel's generations shall own the lexical, filename, and text-vector components, and any other channel's generations shall own only vector components. | unit `one_active_and_one_building_per_channel` (partial unique indexes); unit `non_text_generation_rejects_lexical_component` | Implemented (WP-2.13) |
| SPEC-0006-R27 | Vector instances shall be partitioned by generation and modality; a vector query shall target exactly one instance and return units of one modality; no store or trait API shall merge, compare, or sum scores from two instances, and `seeky-search` shall receive one tagged ranking per instance. | unit `vector_hits_never_mix_modalities`; inspection of trait signatures (§4.4) | Implemented (WP-2.13) |
| SPEC-0006-R28 | While serving a text query, the store shall not open, map, or load any instance whose modality is not `text`, whether or not a visual channel exists. | unit with counting backend factory `text_query_opens_no_image_instance` | Implemented (WP-2.13) |
| SPEC-0006-R29 | When a generation of one channel is created, built, promoted, abandoned, or garbage-collected, the store shall not write to, invalidate, or rebuild any generation of another channel. | integration `rebuilding_text_channel_leaves_visual_channel_untouched` and the converse | Implemented (WP-2.13) |
| SPEC-0006-R30 | `seeky-search` shall take a variable-length list of first-stage rankings, each tagged with its retriever kind, channel, and modality, as the sources of the candidates. The order of the results is the score of SPEC-0010-R85, which reads no raw score of the full text or of the names, and a cosine only scaled inside its own list (SPEC-0010-R41). | `golden_lexical`, `golden_hybrid_cpu`; property `the_score_stays_between_zero_and_one` (SPEC-0010-R85) | Implemented (WP-2.13) |
| | **Index generations (WP-3.7)** | | |
| SPEC-0006-R31 | Every generation shall record a canonical recipe (§4.3) from which the store derives its `space_key` (embedding-space elements) and one `build_key` per component; any change to a recipe element shall create a new generation, and an existing generation's recipe shall never change. | unit `recipe_change_creates_new_generation`; unit `generation_recipe_is_immutable`; property `space_key_ignores_build_only_elements` | Implemented (WP-3.7) |
| SPEC-0006-R32 | The writer shall reject a vector whose `space_key` or `parity_group` differs from the target instance's with `IndexError::SpaceMismatch`, and the embedding cache shall be keyed by `(space_key, embed_key)`, so vectors from different spaces are never stored in, read from, or compared within one instance. | unit `foreign_space_vector_is_rejected`; unit `cache_lookup_is_scoped_by_space` | Implemented (WP-3.7) |
| SPEC-0006-R33 | If a query vector's `space_key` differs from the active vector instance's, then the dense retriever shall return `IndexError::SpaceMismatch` and the search shall continue with the other retrievers, never silently skipping by length. | unit `query_in_foreign_space_is_typed_error`; integration `lexical_results_survive_space_mismatch` | Implemented (WP-3.7) |
| SPEC-0006-R34 | While a channel has a `building` generation, the active generation shall serve every search of that channel, and the writer shall apply each committed file, passage, and deletion change to every live chunking and to every live instance of both generations. | integration `active_serves_during_build`; integration `changes_during_build_reach_both_generations` | Implemented (WP-3.7) |
| SPEC-0006-R35 | When the engine requests promotion, the store shall promote the building generation only if its instances have applied every change up to the current `commit_seq`, its integrity checks pass, and its unit count per component is at least the active generation's, counted over the same `commit_seq` (so deletions never count as coverage), without the passages of data files (SPEC-0008-R39) in either count; a vector instance shall also have a parity group (R32); it shall make the switch in one SQLite transaction and publish the new `GenerationSnapshot` atomically, so every snapshot sees either the old or the new generation for all components, never a mix. A request for a recipe whose complete build another thread took into use first shall succeed. | unit `promotion_refused_until_caught_up`; integration `a_build_that_another_thread_ended_serves_the_recipe`; unit `promotion_refused_below_active_coverage`; integration `a_new_model_is_promoted_while_the_old_one_still_has_vectors_of_data_files`; concurrency test `readers_never_observe_mixed_generations` (many reader threads, barrier-driven promotion) | Implemented (WP-3.7) |
| SPEC-0006-R36 | While a generation is being built or promoted, no search shall fail, block on generation work, or return results from a retired generation after its snapshot was released; interference shall stay within S5. | integration `search_continues_through_model_swap` (fake `Embedder` gated by barriers); benchmark gate S5 during rebuild | Implemented (WP-3.7) |
| SPEC-0006-R37 | After promotion, the store shall mark the previous generation `retired` and garbage-collect it once no live snapshot references it: delete its exclusive instances and directories, its outbox rows, and the embedding-cache entries of any space no longer referenced by a non-collected or retained generation; garbage collection shall be resumable after a crash, shall delete only inside `index/` and `cache/`, and shall never touch a `retained` generation. | unit `gc_waits_for_snapshot_release`; crash test `gc_resumes_after_kill`; unit `gc_keeps_shared_and_retained_components` | Implemented (WP-3.7) |
| SPEC-0006-R38 | When the engine restarts with a `building` generation, it shall resume the build without re-embedding units whose vectors are committed or cached; when the engine requests a different recipe for the same channel, the store shall mark the current building generation `abandoned` and collect it. | integration `build_resumes_after_restart_without_reembedding` (counting fake `Embedder`); unit `new_request_abandons_building_generation` | Implemented (WP-3.7) |
| SPEC-0006-R39 | Before a build starts, the store shall estimate the bytes it needs from the recipe and current unit counts; if free space minus the estimate is below `store.disk.min_free_bytes`, then it shall refuse with `StoreError::InsufficientDisk { needed, available }` and leave the active generation serving; if free space falls below the threshold during a build, then it shall pause the build (not search) and emit `StorageEvent::LowDisk`. | unit with fake `DiskSpace` `build_refused_when_disk_insufficient`; unit `build_pauses_on_low_disk` | Implemented (WP-3.7) |
| SPEC-0006-R40 | The store shall expose per-channel `GenerationStatus` (active and building generation IDs, recipe summary without paths, per-component unit counts, coverage, state) for the engine; the engine shall start a generation only on an explicit recipe change and never because of detected hardware or a provider change inside one parity group (ADR-0025). | unit `generation_status_has_no_paths`; unit in `seeky-engine` `provider_change_in_parity_group_keeps_generation`; inspection | Implemented (WP-3.7) |
| SPEC-0006-R41 | The embedding cache shall store `f16le` vectors in a `rowid` table with `UNIQUE(space_key, embed_key)`, shall decode IEEE-754 binary16 losslessly enough that a vector round-trips within one half-precision step, and shall reject a non-finite vector before writing. | unit `f16_codec_round_trips_unit_vectors_and_rejects_non_finite`; unit `embedding_cache_is_rowid_table_without_overflow_for_384d_f16` | Implemented (v0.11, ADR-0066) |
| SPEC-0006-R42 | Passage text shall be stored only as bounded zstd-compressed `passages.text_zstd`; a corrupt, truncated, or decompression-bomb BLOB shall yield `StoreError::Corrupt` without panicking; document preview text shall be reconstructed from the ordered decompressed passages of the active chunking, stripping recorded overlaps, with no `file_contents` table. | unit `zstd_passage_codec_round_trips_and_rejects_corrupt_or_bomb_blobs`; unit `document_preview_reconstructs_overlapping_passages_without_file_contents` | Implemented (v0.11, ADR-0066) |
| SPEC-0006-R43 | The default vector backend shall be `flat-int8-mmap`: immutable, checksummed, memory-mapped snapshots outside SQLite; per-vector symmetric int8 codes; file-filter push-down; an exact `f16le` second pass over the probe set; atomic snapshot publication; and readers that never observe a torn or mixed snapshot. | `flat_int8_mmap_conformance::*`; unit `flat_int8_mmap_rescore_matches_exact_f32_top_k`; unit `flat_int8_mmap_per_vector_scale_survives_outlier_appends`; concurrency `flat_int8_mmap_compaction_reclaims_tombstones_while_readers_pinned` | Implemented (v0.11, ADR-0067) |
| SPEC-0006-R44 | The store shall maintain, per in-SQLite lexical instance, a read-only in-memory set of the terms that SPEC-0010-R63 drops or searches as whole words, built in one pass with `fts5vocab(..., 'row')`; the set shall be published at open from a validated derived memo in `store_meta` (`high_df_v2:<instance_id>`, holding the folded terms of both kinds, the unit count they were built from, and the version of the rules that made them: the SHA-256 of the word list, the ratios, the limits, and a number that a change of the code raises; accepted only while the instance still serves active text, the version is that of this build, and the current unit count is inside the 20% band), shall never be rebuilt synchronously on the open path, and shall be refreshed on the writer connection asynchronously after open through `WriteCommand::WarmHighDf` when the memo is missing, unparseable, made by other rules, or outside the band, on generation promotion, when the instance's unit count changes by at least 20%, and, when a caller asks for it (SPEC-0002-R70), when that count is any other than the one of the memo; a memo of a collected instance, and every `high_df_v1` memo, shall be deleted. A missing or stale memo shall never fail an open, and the search path shall perform no SQL query to decide what to prune. A corpus below 1,000 passages, or a configured ratio of `1.0`, shall disable pruning. The word list is the one of `seeky-core` that the analyzer reads too (SPEC-0010-R81). | unit `fts5vocab_reports_exact_term_document_frequencies`; integration `high_df_cache_refreshes_on_corpus_growth_and_generation_switch`; integration `store_open_loads_a_valid_high_df_memo_without_a_vocabulary_scan`; integration `cold_high_df_warm_runs_on_the_writer_and_publishes`; integration `stale_or_corrupt_memo_starts_empty_and_warms`; integration `high_df_memo_of_a_retired_instance_is_deleted`; unit `an_old_memo_is_replaced`; unit `a_memo_of_other_rules_is_rebuilt`; inspection: reader connections stay `query_only` | Implemented (ADR-0104, ADR-0070; amended v0.19, ADR-0095, and v0.27, ADR-0105) |
| SPEC-0006-R45 | On ingest the store shall record `files.title` in Unicode NFC while leaving `files.path` as the exact OS bytes; it shall match filename query terms against `files.title` and `files.path` after folding both sides with the same NFC, Unicode-lowercase, diacritic-removing fold as the words of the full text (never SQLite's ASCII-only `lower()`), so `prestação`, `PRESTAÇÃO`, and `prestacao` match the same names. A passage shall be cut into words by FTS5 `unicode61 remove_diacritics 2` alone (R73), and the forms of a query shall be folded alike before they reach it. That tokenizer keeps some letters that the fold writes out (`ß`, `ø`, `đ`, `ł`), so a word that has one of them shall also be searched as it was typed, in a plain query and in a strict one (quotes, `+`, `-`, `AND`, `OR`). In a quote with at most 6 such words each of them may stand in either spelling; in a longer one all of them stand as typed, or all written out. The fold of the names writes them out on both sides. OCR passage text shall be NFC before it reaches the store commit. | integration `nfd_filename_matches_nfc_query_and_preserves_os_path`, `filename_match_folds_unicode_case_and_diacritics`; unit + property `custom_bm25_matches_uppercase_diacritics_and_nfd_text`; integration `a_letter_that_the_analyzer_writes_out_is_found_in_the_text`, `a_strict_query_reads_a_letter_that_the_analyzer_writes_out_in_either_spelling`, `a_long_quote_is_found_as_typed_and_written_out`, `a_strict_word_finds_a_name_in_either_spelling`; integration in `seeky-engine` `nfd_ocr_passage_normalizes_to_nfc_before_commit` | Implemented (ADR-0070) |
| | **Compaction, reclamation, and reporting (v0.13; plan `2026-12-06-performance-auto-storage-and-bench-hardening`)** | | |
| SPEC-0006-R46 | When a `flat-int8-mmap` component publishes an updated snapshot, and when a generation is garbage-collected, the store shall drop every memory-mapped snapshot handle it caches for that component directory before it sweeps unreferenced segments or removes the generation directory, so those files are deletable on every platform; a reader that still holds a snapshot shall keep the consistent view R43 requires and shall never observe a removed file as a live segment. From step S6.6 on (R79), a publication drops only the handles of the segments that the new manifest does not take over; a generation that is collected still loses all of them. | integration `collect_garbage_deletes_cached_mmap_generation_on_windows`; `flat_int8_mmap_compaction_reclaims_tombstones_while_readers_pinned` stays green; from S6.6: `a_retired_segment_is_let_go_before_the_sweep` (R79) | Implemented |
| SPEC-0006-R47 | The `flat-int8-mmap` writer shall compact by size tier: a merge shall combine only segments whose sizes are within one 2x tier, a merge into a single segment shall be deferred to an idle window or to generation promotion, and a tier merge shall reclaim tombstones when they exceed 20% of the tier; a component shall keep at most 32 live segments, and 100 sequential append batches shall write less than 3x the raw vector bytes they add. The previous rule, which rewrote the whole component every 16 segments, is superseded by this rule, and promotion still publishes one atomic snapshot (R35). | unit `flat_int8_mmap_tiered_compaction_bounds_write_amplification`; `flat_int8_mmap_conformance::*` stays green | Implemented |
| SPEC-0006-R48 | The `flat-int8-mmap` applier shall hold one pooled store reader for its lifetime and reuse it across apply batches instead of opening and closing a connection per batch, shall close it when the instance is retired or its generation is collected, and shall change nothing an apply batch writes or a concurrent reader sees (R22, R43). | inspection of the applier connection lifetime; `flat_int8_mmap_outbox_replay_converges_after_kill` stays green | Implemented |
| SPEC-0006-R49 | Probe search shall read `probe_multiplier` and `probe_floor` from the component manifest and apply them, with their documented defaults when the manifest omits them, instead of hardcoded constants, so that a larger multiplier widens the int8 probe set while the exact `f16le` second pass still decides the returned top-k. | unit `flat_int8_mmap_honors_manifest_probe_config`; `flat_int8_mmap_rescore_matches_exact_f32_top_k` stays green | Implemented |
| SPEC-0006-R50 | One vacuum pass shall issue a single bounded `PRAGMA incremental_vacuum(n)` statement, read `PRAGMA freelist_count` afterwards, and repeat only when the pass actually advanced the freelist, reporting the pages reclaimed; a pass on a store with no freelist page shall issue no vacuum statement. | integration `incremental_vacuum_reclaims_freelist_without_redundant_statements` | Implemented |
| SPEC-0006-R51 | After a root removal or a generation garbage collection frees pages, the engine shall re-arm the idle bounded vacuum until `freelist_count` reaches 0, running it only while no lane has work and no reconcile walk is running, so the reclaimed bytes return within minutes of idle time instead of at a fixed multi-hour interval; a vacuum stopped by a busy lane shall resume at the next idle window without losing its place. | unit `remove_root_rearms_idle_vacuum_until_freelist_empty` (`seeky-engine` scheduler, fake store); SPEC-0007-R54 stays in force | Implemented |
| SPEC-0006-R52 | `StorageReport::total_bytes()` shall count each component exactly once - the database with its WAL/SHM siblings, `index/`, `cache/`, the embedding cache, and each generation directory - shall not count the embedding cache twice, and the build-size estimate shall include the embedding cache; every per-category value shall be a measured on-disk byte count, and no total shall be a projection or a sum that double counts a category. | unit `storage_report_total_bytes_does_not_double_count_embedding_cache`; unit `storage_report_categories_sum_to_the_total` | Implemented |
| SPEC-0006-R53 | When the store opens a database older than v11, it shall delete the old database files with their `-wal`/`-shm` siblings, the `index/` directory, and the `.clean-shutdown` marker, shall remove any existing `quarantine/` directory and keep no copy of the old database, and shall create an empty latest-schema store, so search starts on an empty index instead of the open failing; a v11 store is left untouched and no stale index file survives the recreation. | integration `pre_v11_store_recreates_cleanly_without_quarantine_or_stale_index_dir`; integration `older_known_schema_is_recreated_cleanly_at_open` | Implemented |
| SPEC-0006-R54 | Every path that releases a vector entry outside `RemoveRoot` - including an in-place overwrite of an existing entry - shall record the `(space_key, embed_key)` it released for the orphan sweep, and a cache record written by a commit that then aborts shall leave no orphan row behind; the orphan table shall hold one row per released key and no row while a live vector entry still carries that key (ADR-0065). | integration `overwrite_vector_entry_and_aborted_cache_record_orphans`; `schema_upgrade_adds_cache_orphans_and_embed_key_index` stays green | Implemented |
| SPEC-0006-R55 | When the store hydrates passage context for a set of passage ids, it shall report each passage's document, locator, and OCR partial status using a bounded number of prepared statements whose count does not grow with the row count, shall execute no per-row correlated subquery against the OCR tables, and shall return for every passage the status a single full join returns. | unit `chunk_contexts_matches_ocr_partial_status_without_correlated_subqueries`; microbenchmark `chunk_contexts_batch_statement_count` | Implemented |
| SPEC-0006-R56 | Schema v12 shall add a nullable `doc_context TEXT` column to `files` via an idempotent in-place forward migration from v11 (without quarantining or recreating v11 databases), and when indexing passage `ordinal = 0` of a document with non-empty `doc_context` into a contentless FTS5 table (on `CommitFile`, `CommitOcr`, `RepairOcrDocContext`, and lexical rebuild), the store shall append `doc_context` to the FTS5 text while leaving `passages.text_zstd` verbatim extracted/OCR text (ADR-0077, ADR-0081). The `doc_context` of a `CommitOcr` shall replace the stored one, also with none, when the file has no passage of its own (only recognized ones), so that no date of text which is gone stays; for a file with text of its own it shall be added to the stored one. A commit shall carry the dates of all pages that the file has after it. After a start, the dates of an existing database shall be made once more from stored text alone, with no OCR, no rendering, and no user file (`store_meta` key `ocr_doc_context_backfilled_v2`; the key `_v1` of ADR-0081 is no longer asked for): for every file with a recognition record and recognized passages, the dates of those passages in page order shall replace the stored ones as a commit does, and a file without a passage with the ordinal 0 shall get its passages numbered by page (R72), with its place in the table of names (R72) and the identity of its text (R71). A file shall be written only when one of the two differs, in a transaction of its own, and only while its dates and passage ids are the ones that were read. A first passage that is made again (R72) shall get a semantic job with the `OcrBackfill` trigger in the active text generation, in the same transaction; a waiting job is not touched. The key shall be written when every file had its turn, so that after an exit or an error of the store the next start goes on; a file with a passage that cannot be read has had its turn. The repair shall run beside search and stop at shutdown. | integration `schema_v11_upgrades_to_v12_idempotently_with_doc_context`; integration `ocr_commit_populates_doc_context_and_fts_without_mutating_passage_text`; integration `ocr_commit_merges_doc_context_on_mixed_text_and_ocr_file`; integration `existing_ocr_files_backfill_doc_context_once_without_reocr`; integration `ocr_doc_context_backfill_is_idempotent_across_reopens`; integration `the_dates_of_a_replaced_text_leave_with_it`; integration `the_dates_of_a_scan_are_those_of_every_page` (`seeky-engine`); unit `noting_more_pages_keeps_the_dates_of_the_stored_pages` (`seeky-engine`); unit `a_terminal_outcome_keeps_the_dates_of_the_stored_pages` (`seeky-engine`); integration `old_dates_of_scans_are_repaired_once`; integration `the_repair_of_dates_leaves_a_file_committed_meanwhile`; integration `a_start_repairs_the_dates_of_a_scan` (`seeky-engine`); integration `an_unreadable_passage_does_not_repeat_the_repair`; integration `a_scan_that_the_repair_numbers_gets_its_first_passage_and_identity` | Implemented (ADR-0077, ADR-0081) |
| SPEC-0006-R57 | When a filename query carries `FilenameScoring::Scored`, the `sql-filename` backend shall: read candidates in one pass over `files`, with or without passages (R72) (or from a snapshot-pinned in-memory folded table built in one pass over `files` with bit-for-bit parity to the direct scan) with the `FileSet` filter applied and no SQL prefilter; fold title, root-relative path (`rel_path`), and query terms with the R45 fold (NFC, Unicode lowercase, Latin diacritics stripped, non-Latin scripts unchanged); match the concepts of SPEC-0010-R78, which the query carries in place of its text: a title or a folder name has a concept when one of its words, one of their pieces (SPEC-0010-R80), or pieces in a row equal one of its forms, or begin with its word where SPEC-0010-R82 allows it; the extension of a file is a word of its name; function words count for nothing; a path that matches (SPEC-0010-R83) counts as a match in the title; never let the root or any component outside `rel_path` match; score by the IDF-weighted share of the matched concepts in the title plus half that share in the `rel_path` directory segments, with bonuses for an equal folded stem and an equal extension; order by score, then `modified DESC, title, id`; keep the depth and clamp of the `substring` mode; emit a score in `(0, 1]`; and never panic on empty, hostile, or non-Latin input. `FilenameScoring::Substring` shall run the as-built matcher unchanged, and `baseline_config` shall keep `Substring` (ADR-0083). From step S4.6 of plan `2026-12-25-search-ranking` on (ADR-0110), when the query has a code, the names that have more codes of the query come first within the depth, then in the order of this requirement (SPEC-0010-R88). The score of this requirement only chooses and orders the candidates by name; what the order of the results reads is R75. From step S6.3 of plan `2026-12-25-search-ranking` on, the table is not built again after each commit: it follows a commit by its difference (R77). | integration `filename_substring_mode_keeps_the_as_built_order`; unit `filename_scorer_ranks_higher_term_coverage_above_newer_partial_match`; unit `filename_scorer_numeric_terms_match_whole_tokens_only`; unit `filename_scorer_ignores_root_and_user_path_components`; unit `filename_scorer_folds_latin_diacritics_and_handles_punctuation`; unit `filename_scorer_preserves_as_built_tiebreak_for_equal_scores`; unit `filename_scorer_keeps_non_latin_names_unfolded`; property `filename_scorer_monotonic_in_matched_idf_mass`; unit `filename_scorer_handles_hostile_and_empty_queries_without_panic`; unit `filename_scorer_keeps_single_digit_terms_as_whole_tokens`; unit `filename_scorer_keeps_single_letter_terms`; from S4.6: `the_cut_keeps_the_passages_that_have_the_code` (SPEC-0010-R88); from S6.3: `names_after_a_commit_equal_a_full_reload` (R77) | Implemented (v0.15, ADR-0083; v0.16, ADR-0086; v0.29, ADR-0109) |
| SPEC-0006-R58 | Schema v13 shall add `lossy_replacements INTEGER NOT NULL DEFAULT 0` to `files` via an idempotent in-place forward migration from v12 (without quarantining or recreating v12 databases), shall persist the extractor's `lossy_replacements` count on file commit, and shall support a one-time asynchronous startup backfill gated by `store_meta['encoding_backfill_v1']` that scans only indexed text-class files whose stored passages contain `\u{FFFD}` (short-circuiting on the first `\u{FFFD}` per file) or have `lossy_replacements > 0`, re-enqueues only those files in the fast lane, and marks `encoding_backfill_v1 = '1'` so subsequent startups perform zero backfill work (ADR-0087). | integration `schema_v12_migrates_cleanly_to_v13_and_is_idempotent`; integration `file_commit_persists_lossy_replacements_count`; integration `encoding_backfill_reenqueues_only_text_files_with_replacement_chars_once`; integration `upgraded_engine_repairs_previously_corrupted_latin1_tex_file_for_search` | Implemented (v0.17, ADR-0087) |
| SPEC-0006-R59 | Schema v14 shall add `files.extract_format TEXT`, `files.extract_version INTEGER` (both NULL for rows written before v14, read as recipe version 1), `roots.extract_recipes TEXT` (the canonical JSON recipe table the root was last swept against, `{name: [with_text, without_text]}` with both versions of SPEC-0008-R38 and TIFF by itself; NULL means never swept, and the table of an older build differs, so the root is swept once), and `idx_files_extract_recipe ON files(root_id, extract_format, extract_version)` through an idempotent in-place forward migration from v13 (a v11 store from 0.7.3 runs v12, v13 and v14 in turn); every file commit, skip rows included, shall persist its recipe stamp in the insert and in the OCR-preserving update; a rename keeps it; `stale_extractions(root, selectors, limit)` shall return only that root's rows whose stamp is lower than the version that holds for them (SPEC-0008-R38: one for rows with a passage, one for rows without; legacy NULL rows by extension, when that version exceeds 1), never a newer-stamped row (ADR-0091). | unit `schema_v13_migrates_to_v14_and_is_idempotent`; unit `schema_v11_store_migrates_through_v12_and_v13_to_v14`; unit `failed_v14_step_leaves_the_v13_store_unchanged`; unit `fresh_store_has_the_extract_recipe_columns`; unit `file_commit_persists_extract_recipe`; unit `ocr_preserving_update_restamps_extract_recipe`; unit `renamed_file_keeps_its_extract_recipe`; unit `stale_extractions_match_old_and_legacy_rows_of_bumped_formats_only`; unit `stale_extractions_ignore_newer_versions`; unit `stale_extractions_are_scoped_to_one_root`; unit `root_extract_recipes_round_trip_and_go_with_the_root` | Implemented (ADR-0091, plan `2026-12-08-extractor-recipe-versions`) |
| SPEC-0006-R60 | When the writer connection completes one `PRAGMA wal_checkpoint(TRUNCATE)` on an idle tick with both indexer lanes drained and no query or reconcile walk active, the store shall write the clean-shutdown stamp only if the checkpoint reported no busy reader or writer and the WAL is empty; `Store::open` shall skip `PRAGMA quick_check(1)` only for a stamp whose file length, mtime, change counter, and schema version match the current file, and shall run it for a missing stamp or a non-empty WAL; the schema version of a stamp may be v14 or later (v0.22), so that a clean stop before the upgrade of R63 counts. The stamp shall be refreshed at most once per 300,000 ms and on an explicit `Store::shutdown`. (v0.21, ADR-0096) A caller may defer the check to R61. The store shall write no stamp, on an idle tick or at shutdown, while a page or FTS5 check is pending, after one has failed without a completed repair, or after a recovery step of R61 (b) has failed. | integration `idle_stamp_survives_a_kill_and_skips_quick_check`; integration `dirty_write_after_idle_stamp_runs_quick_check`; unit `stamp_tick_waits_for_drained_lanes_and_no_query`; unit `stamp_due_is_first_tick_then_one_per_interval`; `clean_shutdown_stamp_is_written_consumed_and_detects_corruption` stays green | Implemented (v0.20, ADR-0095) |
| SPEC-0006-R61 | Where the caller sets `StoreConfig::defer_checks`, `Store::open` shall not run the page check, the FTS5 integrity method, or the vector segment checksums, and `Store::run_deferred_checks` shall run them in this order, stopping when it is cancelled: (a) after an unclean stop, `PRAGMA quick_check(1)` on a read-only connection without virtual-table modules, which covers every B-tree, the freelist and unreferenced pages, and not the integrity method of FTS5; (b) after (a) passes, the outbox replay, garbage collection, and dead-row pruning that the open skipped, in this order, the schema steps that waited for the check (R63, R80), a request to refresh the high-DF memo (R44), which waits for the check as well, and then the caller's signal that the pages are sound; a recovery or schema step that fails, also because the disk is full, shall not withhold the signal; (c) after an unclean stop, the FTS5 integrity method of each in-SQLite lexical instance; (d) on every open, one checksum pass over each external vector segment that the component's own manifest names, before which no commit merges segments, and after which merges resume whatever the outcome of (c); (e) the rebuild of every instance that (c) or (d) marked `invalid` or that an earlier run left so. If (a) finds damage (a report other than `ok`, a corrupt or not-a-database code, or an I/O error while a page is read), the checks shall report `Corrupt { Database }`, write nothing to the database, and leave a marker file; any other error of (a) shall be returned with the check still pending, so the caller can run it again; an open that finds the marker shall check every page before it returns, whatever the caller asked for, and shall remove the marker only when that check passes. An open that must migrate a store below v14 after an unclean stop shall run (a) before the migration. Without `defer_checks`, `Store::open` shall run the full `quick_check(1)` and the checksums before it returns, as before v0.21, and shall rebuild no instance that is damaged or marked `invalid`; as before, it rebuilds a lexical table with the wrong number of rows. | unit `page_check_skips_the_fts_integrity_method`; integration `background_page_damage_reports_corrupt`; integration `fts_damage_is_found_and_rebuilt_in_the_background`; integration `damaged_segment_is_invalidated_in_the_background`; integration `cancelled_checks_leave_no_stamp`; integration `migration_after_a_kill_checks_pages_first`; integration `outbox_replay_waits_for_the_page_check`; integration `segments_are_not_merged_before_their_checksums_pass`; integration `full_disk_during_recovery_still_gives_the_signal`; integration `high_df_memo_waits_for_the_page_check`; integration `a_shortened_file_is_checked_at_once`; unit `a_running_check_is_interrupted` | Implemented (v0.21, ADR-0096, plan `2026-12-22-large-index-responsiveness` S2.3, S2.5) |
| SPEC-0006-R62 | The garbage collection shall find the spaces present in `embedding_cache` and `embedding_cache_orphans` with one index seek per distinct space, and shall delete only the rows of a space that no surviving generation references. | unit `open_does_not_scan_the_embedding_cache`; unit `stale_space_is_still_swept` | Implemented (plan `2026-12-22-large-index-responsiveness` S2.2) |
| SPEC-0006-R63 | Schema v15 shall add the tables `file_semantic`, with its index of reasons, and `root_semantic`, the column `generations.counted_through`, and the partial index `idx_jobs_backoff` (§4.2, schema step 15) through an idempotent forward migration from v14 that reads no row of `passages` or `vector_entries`. `Store::open` shall run it before it returns, except where it defers the page check (R61) of a store at v14 or v15 (R80): a store at v14 shall then open at v14, serve searches and commands, report `counting` (R65), and be migrated by the writer once the page check has passed, before the caller's signal of R61 (b). A store below v14 is migrated in the open, after the check of its pages. If the step fails, the store shall stay at v14 with its previous contents; unlike the earlier steps (R3) it shall not make the open fail, unless the database is corrupt: the store opens at v14, and the writer shall try the step again 30 s later, but not while writes are paused. | integration `v14_store_upgrades_without_blocking_open`; integration `v14_store_is_upgraded_after_the_deferred_page_check`; unit `schema_v14_migrates_to_v15_and_is_idempotent`; unit `failed_v15_step_leaves_the_v14_store_unchanged`; integration `failed_upgrade_opens_at_v14_and_is_tried_again`; integration `v14_store_without_a_model_has_a_coverage` | Implemented (ADR-0097) |
| SPEC-0006-R64 | For each `active` or `building` generation with a chunking, the store shall keep one `file_semantic` row per file that has a passage in that chunking, or a reason to be partial or skipped, and shall change it in the transaction of every command that changes the file's passages, vectors, jobs, extraction coverage, OCR result, name, or root; a command that changes only jobs or names shall not count passages again. A row shall hold what a full count over the stored data gives, and `root_semantic` the sum of the rows of each root. `store_meta` shall record the version of the rules for the rows, and rows and totals of another version shall be treated as missing. `coverage`, `root_coverage`, and `counts` shall read these rows and the totals of files, passages, and vector entries that the writer keeps in `store_meta` and shall scan neither `passages` nor `vector_entries`; while no totals exist, `counts` counts as before v0.22, and the writer counts them in its next step. The collection and the pruning that the open runs itself shall leave no total that is out of date, and a batch whose transaction SQLite gave up shall fail as a whole. The rows shall serve status only: `rebuild_targets`, `backfill_targets`, and promotion (R35) shall keep reading the passages and vectors. Garbage collection shall delete the rows and sums of a collected generation. (v0.24) In the sums, a complete file shall count as passages only those that have a vector, so that what a source file leaves out on purpose (ADR-0075) is not missing. | property `file_semantic_matches_a_full_recount` (rows, sums, and totals; moves between roots, root removal, OCR, job changes, generations, collection, pruning, a shared vector instance, and a generation with two text vector instances); unit `status_steps_do_not_grow_with_passages`; unit `counts_come_from_the_stored_totals`; unit `job_counts_read_no_job_row`; unit `rows_of_other_rules_are_counted_again`; integration `a_lost_transaction_fails_its_whole_batch`; integration `totals_are_exact_after_the_open_collects`; integration `totals_are_exact_after_dead_rows_are_pruned`; unit `a_folder_of_finished_code_is_fully_covered` | Implemented (ADR-0097) |
| SPEC-0006-R65 | While a live generation has files that were not counted yet, its coverage shall carry `counting = true` and zero in every count, and never an estimate or the part counted so far. The writer shall count in steps that end after about 20 ms and commit on their own, shall take waiting commands before a step, shall still run a step at least every 250 ms under constant load, and shall start none while the page check of R61 is pending or writes are paused. A step shall not advance `commit_seq`. The step that counts the totals may take longer. `generations.counted_through` shall record the progress, so that a kill repeats at most one step. A step shall run in the transaction that starts a generation; an open that defers no checks shall finish the counting before it returns. A step that fails shall leave the stored rows as they were, shall fail no command, and shall be tried again 30 s later; one that finds damage shall instead leave the marker file of R61, so that the next open checks every page before it returns. | integration `interrupted_backfill_resumes`; integration `counting_does_not_hold_back_commands`; integration `a_new_generation_is_counted`; integration `rows_written_while_counting_are_exact`; integration `a_failed_counting_step_fails_no_command`; integration `damage_found_by_the_count_is_checked_by_the_next_open` | Implemented (ADR-0097) |
| SPEC-0006-R66 | In a transaction that deletes more than 64 rows of an in-SQLite lexical table, the writer shall keep the rows after the 64th out of the merge allowance of FTS5, by setting `automerge` of that table to 0 and back to 4 before the next insert into it and before the commit, so that the commit merges at most one unit of 64 pages per level for deleted rows (two while a merge is unfinished, because FTS5 then counts a row in the input and in the output), whatever the size of the index. After every transaction, committed or rolled back, the stored FTS5 settings shall be the defaults. Inserts shall keep the merge behaviour of FTS5. | unit `large_delete_commits_without_merging`; unit `many_small_deletes_in_one_transaction_do_not_merge`; unit `merge_setting_is_restored_after_each_transaction`; unit `failed_command_restores_the_merge_setting`; unit `insert_after_a_large_delete_still_merges` | Implemented (S1.1) |
| SPEC-0006-R67 | `WriteCommand::MergeLexical { pages }` shall run one FTS5 `merge` step of about `pages` pages for each live in-SQLite lexical table in a transaction of its own, shall change no search result, and shall not advance `commit_seq`. `Store::lexical_merge_due` shall be true after an open and after a transaction that deleted lexical rows, until a step finds nothing to merge. While a check of R61 is pending or has failed, or while writes are paused, it shall be false, a step shall do nothing, and the merge shall stay due for later. After an error the merge shall wait for the next delete or the next open. | unit `merge_steps_are_bounded_and_finish`; integration `merge_step_changes_no_result_and_no_commit_seq`; integration `merge_waits_for_the_store_checks` | Implemented (S1.2) |
| SPEC-0006-R68 | `Store::shutdown_within(grace)` shall wait up to `grace` for the writer to do what it was given, and shall then stop it: the statement in flight ends, its transaction is rolled back, and no abandoned command begins. Each write command shall belong to exactly one class. *Finish* (`Settings`, `AddRoot`, `SetRootWatching`, `SetRootExclusions`, `InvalidateInstance`, `EnqueueJobs` of at most 512 jobs, search history): applied, and not stopped. *Record* (`RemoveRoot`): R69. *Abandon* (all others): answered with `WriterClosed`, never as done. Finish and record commands of the stopped batch and of the queue shall be applied in the order in which they were submitted. Data committed before the stop shall stay. After the stop the writer shall skip the high-DF refresh, the external applier, the vacuum, and the count of R65, and shall try its last checkpoint once without waiting for a reader. A checkpoint that is already waiting for a reader shall stop waiting at the stop. The call shall never block on a full queue. It shall return no later than 5 s after the stop, including what it does after the writer has ended; if the writer is still running then, it shall return `StillRunning` and the store shall write no clean-shutdown stamp. `Store::shutdown` shall apply every queued command without a limit. | integration `shutdown_stops_a_statement_that_never_ends`; integration `stopped_batch_loses_no_committed_data`; integration `user_writes_survive_a_stopped_batch`; integration `exit_commands_are_applied_in_order`; integration `short_batch_is_finished_not_stopped`; unit `stop_during_a_savepoint_flush_commits_nothing`; unit `queued_search_history_is_kept_at_an_exit`; integration `shutdown_does_not_block_on_a_full_queue`; integration `shutdown_with_a_held_reader_is_bounded`; integration `shutdown_returns_when_the_writer_does_not_end` | Implemented (S2.2) |
| SPEC-0006-R69 | A `RemoveRoot` that is stopped by R68, or still queued then, shall be recorded in `store_meta` as `root_removal:<root id>`, and the same transaction shall delete the job rows of the root. A recorded root shall not be returned by any list or lookup of roots, nor by the coverage or the count of roots, and no file and no job shall be written for it; other jobs of the same command are kept. `WriteCommand::FinishRootRemovals { max_passages }` shall delete files of recorded roots, at least one file and about `max_passages` passages per transaction, with the same cache and vacuum rules as `RemoveRoot` (R51), and with the last file the root and the record. `AddRoot` of the same path shall delete the record, turn watching on, and keep the files that are left. In the same transaction it shall clear the root's `extract_recipes` and queue a fast job for each of these files whose coverage is incomplete or whose `lossy_replacements` is not 0. A removal that fails for another reason shall not be recorded. | integration `stopped_folder_removal_is_recorded`; integration `recorded_removal_hides_the_folder`; integration `recorded_removal_leaves_no_job`; integration `recorded_removal_is_finished_in_steps`; integration `adding_the_folder_again_cancels_its_removal`; integration `folder_added_again_finishes_its_partial_files` | Implemented (S2.1, S2.2) |
| SPEC-0006-R70 | (ADR-0101) `roots.exclusions` shall hold the excluded subfolders of a root as a JSON array of root-relative paths with `/`; NULL means none, so a store from before this rule opens unchanged and has none. `WriteCommand::SetRootExclusions` shall replace the list and is kept at a bounded exit like other settings of the user (R68). A value that is not such an array shall be returned as unreadable, never as an empty list. `AddRoot` of a path whose removal is recorded (R69) shall clear the list. | unit `exclusions_survive_a_restart`; unit `unreadable_exclusions_are_an_error_not_an_empty_list`; unit `an_index_without_exclusions_opens_unchanged`; integration `a_folder_added_again_has_no_exclusions` | Implemented (user-exclusions S1.3) |
| SPEC-0006-R71 | (ADR-0106) `files.content_hash` shall be the identity of the text that the index holds. (a) A file without a passage has none: NULL. (b) A text that was read whole, in one pass, has the hash of that text. (c) Recognized text, and a document that is indexed in parts or not to its end, has a BLAKE3 hash of a domain name, the `text_hash` of its passages in the order of their ordinals, and the size of the file in bytes. The transaction that writes, replaces, or removes the passages of a file shall write its identity, and a change of its date alone shall keep it. `files.simhash` shall be NULL in the cases (a) and (c). A reader shall take the hash of the empty text, which older versions wrote, as no identity. An index of an older version shall get the identities of (a) and (c) once, in the background, on the writer connection, in batches, from the stored passages, with a mark in `store_meta` when it is done; nothing is extracted, recognized, or embedded again. This holds for the rows with the hash of the empty text, with recognized passages, with a coverage that is not complete, and with more characters or pages than one pass reads. A document that was read in parts because its time was over cannot be told from the stored data: it keeps its older hash until it is read again, and so do rows that an older build writes after the mark. | integration `two_scans_with_different_text_are_two_results`; integration `the_empty_text_is_no_identity`; integration `an_older_index_gets_the_identity_of_its_scans_once`; integration `a_new_date_keeps_the_identity_of_a_scan`; unit `equal_recognized_text_of_files_of_different_size_is_not_one_identity`; unit `a_document_in_parts_has_the_identity_of_all_its_passages` | Implemented (ADR-0106, plan `2026-12-25-search-ranking`) |
| SPEC-0006-R72 | (ADR-0106) In the `scored` mode, the table of names shall hold every row of `files`, also one without a passage, and the filename index shall return files: each file once, as its first passage when it has one, else as `UnitRef::File`. No change of the passages of a file shall take its name away. When recognized text is stored, the passages of the file shall be numbered again from 0, in the order of the pages, so that a page which is recognized again keeps its place and every file with passages has one with the ordinal 0. When this gives the ordinal 0 to another passage, the row in the full text and the vector of the passage that had it and of the one that gets it shall be made again, because only the first passage carries the context of its document (R56); all others keep theirs. The same holds when the context itself changes and the first passage stays. The table shall also answer, without another pass over `files` in SQLite: which files have a word or a phrase in a name (SPEC-0010-R75), which files lie below a folder with a name (SPEC-0010-R74), and which files have one identity (R71). | integration `a_file_without_text_is_in_the_table_of_names`; integration `recognizing_page_one_again_keeps_the_name`; integration `a_page_recognized_again_keeps_its_place`; integration `a_new_first_page_makes_only_the_first_passages_again`; integration `a_new_document_context_makes_the_first_passage_again`; unit `the_table_of_names_answers_for_words_folders_and_copies` | Implemented (ADR-0106, plan `2026-12-25-search-ranking`) |
| SPEC-0006-R80 | (ADR-0117) Schema v16 shall add the nullable columns `ocr_pages.source_size` and `ocr_pages.source_modified_ns`, the size and the time of the file from which a page was read (NULL: not known), through an idempotent forward step from v15 that reads and changes no row. `Store::open` shall run it, after the step of R63, before it returns, except where it defers the page check (R61) of a store at v14 or v15: the writer shall then run the steps once the page check has passed, before the caller's signal of R61 (b). If the step fails, the store shall stay at v15, serve searches and commands, and stop with a valid clean-shutdown stamp; unlike the earlier steps (R3) it shall not make the open fail, unless the database is corrupt, and the writer shall try it again 30 s later, but not while writes are paused. `Store::page_versions_known` shall say whether the store is at v16, and a step that succeeds after the open shall emit `StorageEvent::PageVersionsReady`. While the store is below v16 no OCR work shall run: an OCR job is put off for 30 s without counting an attempt, the jobs of other files go on, and the search for files that need OCR runs when the upgrade is done. | unit `schema_16_adds_the_version_of_a_page_and_is_idempotent`; unit `failed_v16_step_leaves_the_v15_store_unchanged`; integration `a_v15_store_is_upgraded_by_the_open_after_a_clean_stop`; integration `a_v15_store_is_upgraded_after_the_deferred_page_check`; integration `a_failed_upgrade_to_16_is_tried_again`; integration `no_ocr_runs_before_schema_16` | Implemented (ADR-0117) |
| SPEC-0006-R73 | (ADR-0109) The SQLite lexical backend shall score the passages of a query in one pass, with a function that it registers inside FTS5 on each reader connection. The function shall read the places of every form and count one place once for one concept (SPEC-0010-R78). The score shall be the BM25 of FTS5 with the `k1` and `b` of the query (SPEC-0010-R34), where the frequency of a concept is the number of its places in the passage, and its weight is `ln((N − n + 0.5) / (n + 0.5))`, at least `1e-6`, with `n` the number of passages of the instance that have any of its forms, whatever filter the search carries. Passages of equal score shall be ordered by ID. The function shall never unwind into SQLite, a failure in it shall be a typed error of the search, and this backend shall have no other scorer of passages. From step S6.7 of plan `2026-12-25-search-ranking` on, for a query of SPEC-0010-R95 the pass reads only the passages that R95 names, and `n` of a word is the number of them that have it. | unit `fts_evidence_equals_the_reference` (SQLite's `bm25()` for concepts of one form, a count over the tokens for the others); unit `one_offset_counts_once_per_concept`; property `the_evidence_function_survives_any_match_expression`; integration `a_filter_does_not_change_the_score_of_a_passage`; microbenchmark `evidence_microbenchmark`; from S6.7: `a_search_for_common_words_only_reads_the_newest_passages` (SPEC-0010-R95) | Implemented (ADR-0109, plan `2026-12-25-search-ranking`) |
| SPEC-0006-R74 | (ADR-0109) To decide SPEC-0010-R82, the lexical backend shall ask the instance, in the snapshot of the search and for each form of a concept, whether a passage has it, with a query that reads at most one row; it shall not ask for concepts whose start is never or always searched. The answer of a lexical search shall say for each concept whether its start was searched. | integration `the_answer_says_which_words_were_searched_by_their_start` | Implemented (ADR-0109, plan `2026-12-25-search-ranking`) |
| SPEC-0006-R75 | (ADR-0110) For the concepts of a query (SPEC-0010-R78) and a set of files that the caller names, the filename index shall give from the table of names: for each file and concept, the number of words of the file name without its extension that have it, and the number of folders below the registered folder that have it; for each file, the number of words of its name; the average number of words of all names; the number of files of the table; and for each concept, the number of files whose name or folders have it. One word counts once for a concept, also when several of its pieces match; a form of several tokens in a row counts once for the row; a folder counts once; a matching path of SPEC-0010-R83 counts once in the name; a concept of which a form equals the extension (never by its start) counts the extension as one more word of the name that has it, also for the number of files that have the concept; the extension is never counted in the number of words of a name nor in their average. A file without a passage shall get the same counts. The call shall read nothing from SQLite when the table of the committed state is there. | unit `a_name_gives_its_counts_per_word`; unit `a_folder_counts_once_for_each_word`; integration `a_file_without_text_gives_the_counts_of_its_name` | Implemented (ADR-0110, plan `2026-12-25-search-ranking`) |
| SPEC-0006-R76 | (ADR-0110) The one pass of R73 shall also give: for every matched passage its count of each concept and its length in tokens, for each concept the number of passages that have one of its forms, the number of passages of the instance, and their average length (both as FTS5 keeps them and `bm25()` uses them, so a passage that was deleted counts until the index is made again). For a set of files that the caller names, the lexical backend shall read, in one statement for all of them, the IDs of their passages of the chunking that the instance indexes, so that the counts of each file are summed over all its matched passages and the number of its passages is known. What it keeps after the search shall be memory only and hold no read of the store (SPEC-0002-R31): the counts are those of the search, and the passages of a file those of the reader that the caller gives, which can be a later read. It shall not search or read the index once per candidate or once per file. The weight of R73 chooses the candidates by text and is not the weight of the score (SPEC-0010-R85). | unit `evidence_of_the_whole_file_counts_every_passage`; unit `the_evidence_of_the_candidates_needs_no_second_search`; integration `the_evidence_stays_with_the_snapshot_of_its_search`; integration `a_later_read_of_the_evidence_takes_the_files_as_they_are`; property `the_counts_equal_a_count_over_the_tokens` | Implemented (ADR-0110, plan `2026-12-25-search-ranking`) |
| SPEC-0006-R77 | (Plan `2026-12-25-search-ranking`, step S6.3) The table of names (R57, R72, R75) and the list of the extensions of the index (the distinct non-empty `files.ext`, in byte order) shall follow a commit by its difference. They are a large part that does not change, a small part with the rows of the files that changed since the large part was made, and the IDs of its files that were removed; every answer reads them together and shall equal the answer of a table that is loaded in full in the same read transaction (R21). A commit changes a file of the table when it adds or removes its row, changes its title, relative path, extension, modification time, root, or `content_hash`, or changes the lowest ID of its passages with the ordinal 0. A commit that changes no file (one of vectors, jobs, settings, or history) shall reload nothing and read no row. For every other commit the writer shall keep the IDs of the changed files in memory under its `commit_seq`, before a reader can see the commit; the next search reads only those rows, in its own transaction. When the table differs from its large part in more files than the larger of 1,000 and 2% of the files of the large part, the small part is joined into the large one, in memory. The writer keeps no more IDs than that number. The table is loaded in full at the first search; after it was cleared (memory pressure, shutdown); when the kept IDs do not reach back to it; when a commit adds or removes a root or records its removal; and for a search whose snapshot is older than the table with a changed file between them, whose table is not kept, as today. | property `names_after_a_commit_equal_a_full_reload` (every write command that changes a file); integration `a_vector_commit_does_not_reload_names`; integration `an_older_snapshot_does_not_see_newer_names`; unit `the_small_part_is_joined_at_its_limit`; integration `the_extension_list_after_a_commit_equals_the_query` | Implemented (plan `2026-12-25-search-ranking`) |
| SPEC-0006-R78 | (Plan `2026-12-25-search-ranking`, step S6.4) The read snapshots of a session shall take the `CancelToken` of the session. While a statement of such a snapshot runs, its connection shall ask the token (the progress handler of SQLite, at least every 100 steps of its virtual machine); the loops over rows in Rust shall ask it too; the flat vector scan shall ask it on each of its threads before each block of at most 4,096 vectors, and before it rescores the probe set. After a cancel, the threads of the search shall leave SQLite and the scan within 5 ms (S4, p95). A step that SQLite takes without returning to its virtual machine (the merge of the terms of a start of a word) ends by itself, and S4 reports it. The pipeline and the runner of the session shall report a read that was stopped as `RankingError::Cancelled`: never as `Degraded` (SPEC-0010-R77) and never as a failed session. Nothing that a stopped read made shall be kept (a table of names, a list of extensions, a cache entry), and its connection shall go back to its pool without the token and serve the next search. The writer connection never gets a token, and a snapshot without a token reads as today. | integration `a_cancelled_search_leaves_sqlite_within_the_budget` (a statement that never ends, and a start of a word that many terms have); unit `a_cancelled_scan_stops_at_the_next_block`; integration `an_interrupted_search_is_cancelled_not_degraded`; integration `a_connection_that_was_stopped_serves_the_next_search`; gate S4 | Implemented (plan `2026-12-25-search-ranking`) |
| SPEC-0006-R79 | (Plan `2026-12-25-search-ranking`, step S6.6) The files of a segment of `flat-int8-mmap` never change. A new snapshot of a component shall take over every segment that the cached snapshot has mapped, when the new manifest names the same three files with the same recorded lengths and BLAKE3 checksums and the same row count, and shall map only the others. The first row of a segment and the tombstones are those of the new manifest. A segment without recorded checksums is mapped again. A rebuild (which can use the same file names again), a removal of the component, the collection of its generation, and the shutdown of the store drop every handle. The cache shall let go of a segment that is not taken over before the writer deletes its files (Windows cannot delete a mapped file); a search that still reads an older snapshot keeps its own handles, and a later sweep deletes the files. | unit `a_new_snapshot_takes_over_the_segments_it_has`; unit `a_rebuilt_component_takes_over_no_segment`; integration `a_retired_segment_is_let_go_before_the_sweep` | Implemented (plan `2026-12-25-search-ranking`) |
| SPEC-0006-R81 | (ADR-0116) A data file (SPEC-0008-R39) shall be complete without vectors: its status row shall say complete for the search by meaning when its passages are committed, no build of a generation shall have it as a target, and no promotion shall wait for it (R35). The version of the rules of the rows (R64) shall rise with this requirement, so that a row that an older version left partial is made again. The vectors that an older version committed for such files, in every text generation that is active or building, shall leave in the background, at most 2,000 entries in one transaction, through the path that every removed vector takes (outbox, counts of the instance, cache keys, status rows). The vectors of other files shall not change. Waiting writes go first, a close ends the work after the running transaction, and the next open goes on. When nothing is left, the store shall find that out from the status rows, without reading the vectors. | unit `a_data_file_is_complete_without_vectors`; `data_files_are_never_a_target_of_a_build`; `the_vectors_of_data_files_leave_in_batches`; integration `an_old_index_loses_the_vectors_of_data_files_and_embeds_nothing`; `a_stop_in_the_middle_goes_on_at_the_next_start`; `a_search_answers_while_these_vectors_leave`; `a_new_model_is_promoted_without_data_files`; `a_partial_row_of_a_data_file_becomes_complete_at_the_next_open`; `the_vectors_leave_also_while_the_rows_are_made_again` | Implemented (ADR-0116, plan `2026-12-25-search-ranking`) |
| SPEC-0006-R82 | (ADR-0123) **Damage.** Every open that fails on damage of the database shall return `StoreError::Corrupt { component: Database }`, log the SQLite code, and leave the marker of R61. Damage is what ADR-0096 decision 5 names: a page check that does not report `ok`, the SQLite codes for a corrupt file and for a file that is not a database, and an I/O error while a page is read. A stored text that is not valid UTF-8, or a stored number that does not fit its type, is damage too, although the page check passes it. The same holds for damage that only `Engine::open` meets, for example in `settings` or `roots`; a failed `Engine::open` shall end the store and its workers, so that it holds no file of the index, before it returns. A lock held elsewhere, a denied access, and a schema newer than the build shall leave no marker. A database whose newer schema version can be read shall be reported as `SchemaTooNew`, also when it is damaged. **What can be kept.** While no engine is open, the store shall read the folders (path, date, watch switch, excluded subfolders) and every row of `settings` from the damaged database: read-only, without virtual-table modules, with its WAL, and without a change to the database or the WAL. It shall run `PRAGMA integrity_check` on `roots`, `settings`, and `store_meta` first. It shall keep nothing when one of the three does not pass or cannot be read, or when a folder ID is not the BLAKE3 hash of its path. A folder whose removal is recorded (R69) shall not be kept. An unreadable list of excluded subfolders shall be copied as it is (SPEC-0007-R70), one that is not valid UTF-8 as a blob of the same bytes. The columns that it reads exist since schema v11. **Rebuild.** The store shall rebuild only when a caller asks for it (SPEC-0014-R150), and shall refuse when the marker is missing or a newer Seeky wrote the index. The rebuild holds `index.lock` (SPEC-0007-R13) from the first step to the last; while another process holds it, it shall be refused with nothing read or changed. It shall (1) write the complete new database of the latest schema, with the kept folders and settings and no row of `search_history`, as `seeky.db.new.tmp`, without a WAL, then sync it, close it, and read it back; (2) make sure that no other program has the old files open, and on Windows try again for 2 s before it refuses; (3) write the identity of the old `seeky.db`, its length and modification time, into the marker and sync it, then commit by renaming the file to `seeky.db.new`; (4) finish: close the memory maps of `index/` that the process holds, delete `.clean-shutdown`, `index/`, `seeky.db-wal`, and `seeky.db-shm`, rename `seeky.db.new` to `seeky.db`, and delete the marker. On Linux and macOS it shall sync the data folder after the commit, after it has deleted the old log and `index/` and before the last rename, and before it deletes the marker. It shall also sync the folder once before the commit, so that a file system that cannot do this refuses the rebuild while nothing of the old index has changed. The marker shall be synced when it is written, and a later report of damage shall keep what it holds. Its presence keeps the meaning of R61, and an older version never reads its content. Before the commit it shall delete nothing but its own `.tmp` files and a `seeky.db.new` that must not be used (below), which goes before the marker gets the identity; a full disk shall be reported as a full disk and leave no `.tmp` file. When the caller expects the folders and they can no longer be read, it shall refuse before the commit; when the caller accepts a start without folders and they can be read, it shall keep them. It shall keep no copy of the damaged file and change nothing outside the data folder. After a rebuild the next `Engine::open` shall index the kept folders without another action, and a paused index stays paused. The engine shall log one event `index.rebuild` with the outcome, the numbers of folders and settings, the size, and the duration, and with no name or path. **What an open does with `seeky.db.new`.** When `Store::open` finds `seeky.db.new` and the marker, it shall run the finish before anything else, and only when `seeky.db` is absent or still has the identity that the marker holds. Otherwise, also when the marker holds no identity while `seeky.db` exists, it shall delete `seeky.db.new` and nothing else, and go on as without it. The same holds for a `seeky.db.new` from which the folders and settings can no longer be read, for as long as `seeky.db` exists; a failure that is no damage, such as a lock, shall delete nothing. It shall ask whether the marker, `seeky.db.new`, and `seeky.db` exist so that an access error is an error (`try_exists`); when one of them cannot be looked up or read, the open shall fail and delete nothing. If the finish fails, the open shall report `Corrupt { Database }`, the folders are read from `seeky.db.new`, and a new rebuild only repeats the finish. `Store::open` shall delete `seeky.db.new` without the marker, and `seeky.db.new.tmp` with its side files, and use none of them. It still deletes a `quarantine/` folder that an older version left. | store `an_open_that_fails_on_damage_leaves_the_marker`; store `a_page_that_cannot_be_read_is_reported_as_damage`; store `other_open_failures_leave_no_marker`; store `a_damaged_index_of_a_newer_seeky_is_reported_as_newer`; store `folders_and_settings_are_read_from_a_damaged_database`; store `folders_are_read_from_a_damaged_index_of_an_older_schema`; store `a_folder_that_is_only_in_the_wal_is_read`; store `reading_changes_neither_the_database_nor_its_wal`; store `a_damaged_folder_table_is_refused_although_its_index_answers`; store `a_folder_whose_id_does_not_match_its_path_is_refused`; store `an_unreadable_settings_table_keeps_nothing`; store `a_recorded_removal_does_not_come_back`; store `text_that_is_not_utf8_keeps_nothing`; store `an_exclusion_list_that_is_not_utf8_stays_unreadable`; unit `a_value_that_cannot_be_read_is_damage`; engine `a_setting_that_is_not_utf8_fails_the_open_as_damage`; store `a_committed_file_that_went_bad_is_not_used_while_the_old_one_exists`; store `a_folder_that_cannot_be_synced_stops_the_rebuild_before_the_commit`; engine `damaged_settings_fail_the_open_and_leave_the_marker`; engine `a_damaged_folder_list_fails_the_open_and_leaves_the_marker`; engine `a_failed_open_leaves_no_file_of_the_index_open`; store `a_rebuild_keeps_folders_exclusions_and_settings`; store `a_rebuild_copies_no_history`; store `a_rebuild_leaves_no_file_of_the_old_index`; store `a_rebuild_changes_nothing_outside_the_data_folder`; store `the_new_database_is_one_complete_file_before_the_commit`; store `a_full_disk_before_the_commit_changes_nothing`; store `a_stop_after_any_step_leaves_the_old_index_or_the_new_one`; store `the_old_wal_never_meets_the_new_database`; store `a_new_database_without_the_marker_is_deleted_and_not_used`; store `an_index_without_the_marker_is_not_rebuilt`; store `a_finish_that_fails_is_reported_as_damage_and_can_be_repeated`; engine `a_rebuild_is_refused_while_another_process_holds_the_index`; engine `a_rebuild_is_refused_when_promised_folders_cannot_be_read`; engine `a_rebuilt_index_finds_the_files_again`; engine `excluded_files_stay_out_after_a_rebuild`; engine `a_paused_index_stays_paused_after_a_rebuild`; engine `the_rebuild_logs_counts_and_no_names`; engine, Windows only, `a_file_held_by_another_program_stops_the_rebuild_before_the_commit`; store `a_damaged_store_meta_keeps_nothing`; store `a_committed_file_never_replaces_a_database_made_after_it`; store `a_later_damage_report_keeps_what_the_marker_holds`; store `readable_folders_are_kept_although_an_empty_start_was_accepted`; store `a_leftover_temporary_database_goes_with_its_side_files`; store `a_quarantine_folder_of_an_older_version_is_deleted`; unit `a_marker_that_cannot_be_looked_up_deletes_nothing`; engine `an_unreadable_exclusion_list_stays_blocked_after_a_rebuild`; engine, Windows only, `a_file_held_for_a_moment_does_not_stop_the_rebuild` | Implemented (ADR-0123, plan `2026-12-26-rebuild-damaged-index`, S1.2 to S2.5) |
| SPEC-0006-R83 | (v0.38) The writer shall publish the snapshot of a commit before it applies the commit to an index outside SQLite, and again after an apply that changed such an index, so that no read waits until the files of an index are written. It shall do so only when that apply cannot rebuild the index: while the applier does not hold the index open, as for the first apply after a start, the commit shall be published after the apply. What R44 refreshes after a commit shall be done before the first publication, and `CommitStep::Visible` belongs to the first one. A read between the two sees SQLite as of that commit, while the index outside SQLite may still be at the commit before: it may lack the vectors that the commit added, and name units that the commit removed or whose number it used again. Each hit shall be scored with the vector that SQLite has for its unit, and a unit without one shall be dropped. A search that is limited to some files shall leave out a unit whose file in SQLite is not one of them, whatever file the index stored for it. A submission shall resolve after the apply, as before (R8, R17), and a job shall count as in flight until its submission resolves. | unit `a_read_does_not_wait_for_an_index_outside_sqlite`; unit `a_submission_resolves_after_the_index_outside_sqlite`; unit `a_commit_is_published_after_an_apply_that_may_rebuild_the_index`; unit `the_word_sets_are_refreshed_before_a_commit_is_published`; unit `a_number_used_again_does_not_pass_the_filter_of_another_file`; unit `a_job_is_in_flight_until_its_commit_resolves` | Open (plan `2026-12-27-economical-and-full-speed-modes`, S4.8) |

Status: `Open` → `Implemented` (code and its test merged; the WP is named, for
example `Implemented (WP-2.4)`) → `Verified` (benchmark gate passed; report
linked). The commit that implements or verifies a requirement updates its row;
the header status and the [specs index](README.md#index) follow (README rule 6).

## 4. Interfaces

Signatures are normative in shape; names of private helpers are not. All new
public types live in `seeky-core` unless stated. `seeky-core` keeps its
dependency limit (SPEC-0001-R14): only `serde` and `thiserror`.

### 4.1 Storage layout

```text
<data-dir>/                          passed in StoreConfig by seeky-engine (PoC location kept, SPEC-0002-R16)
  seeky.db, seeky.db-wal, seeky.db-shm
  seeky.db.new.tmp                   only while a rebuild writes the new database (R82)
  seeky.db.new                       from the commit of a rebuild to the end of its finish (R82)
  .database-damaged                  marker: damage was found (R61, R82); in a rebuild it also holds the
                                     length and modification time of the replaced seeky.db
  index/
    components/
      <build-key>/                   one external component instance (lexical, filename, or vectors-<modality>)
    gen-<generation-id>/
      GENERATION.json                written last; references component instances; see below
  cache/
    embeddings/                      only if WP-2.9 moves the cache out of SQLite
```

- As-built backends store everything inside `seeky.db` (location `sqlite`);
  such a generation still gets a `GENERATION.json` (with no component
  directories) so that layout and recovery have one code path.
- The OCR provenance tables (`ocr_files`, `ocr_pages`, §4.2 step 4) live inside
  `seeky.db` like the other as-built data: no component instance, no
  `index/components/<build-key>/` directory, no `cache/` entry, and no
  `GENERATION.json` reference, so writing OCR provenance never touches a
  generation directory and needs no outbox row (v0.4).
- **Shared components (content-addressed).** A component instance is stored
  under `index/components/<build-key>/`, never inside a generation directory.
  Two generations whose components have equal build keys reference the same
  instance; a generation directory holds only its `GENERATION.json`.
  Ownership stays logical per generation (glossary, ADR-0023); an instance is
  collected when no live or retained generation references it (R37), so
  retiring one generation never deletes part of another. Decided at H7 (§7
  Q3).
- `GENERATION.json`: `{ "format": 1, "generation_id", "channel", "recipe_key",
  "space_key", "components": [{ "kind", "modality", "backend",
  "backend_version", "build_key", "location", "applied_through", "files":
  [{ "name", "bytes", "blake3" }] }] }` — `location` is `sqlite` or
  `components/<build-key>` relative to `index/`, and file names are relative
  to that location; no absolute path, no user path, no content. It is written to a
  temporary name, flushed, and renamed after the component files are flushed.

### 4.2 Schema v11 (SQLite DDL)

`PRAGMA journal_mode=WAL; synchronous=NORMAL; foreign_keys=ON; busy_timeout;
page_size=8192; auto_vacuum=INCREMENTAL` as built (the last two on a new
database only). `user_version`: 0 = empty or PoC (distinguished by
fingerprint), 1 = PoC schema (logical), 2 = the v2 schema, 3 = the job-key
migration (SPEC-0007 v0.4 §4.6), 4 = `search_history` (SPEC-0002 §11.4.3),
5 = the OCR provenance tables (v0.4, below), 6 = `file_coverage` (ADR-0058,
below), 7 = the hot-path query indexes, 8 = the OCR backfill repair
(SPEC-0007-R47), 9 = the trigger-ordered ready index (SPEC-0007-R48), 10 =
the embedding-cache orphan tables (ADR-0065), 11 = the compact storage format
(ADR-0066, below), and 12 to 16 = the steps below. A fresh database is created
directly at the newest version. A non-empty
pre-release database at `1 <= user_version < 11`, or a PoC fingerprint, is
quarantined and a fresh v11 store is created (v0.11 D1); only v11+ walk the
forward migration steps (R3).

```sql
CREATE TABLE store_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
-- keys: 'commit_seq' (monotonic u64 as text), 'schema_created_by' (app version)

CREATE TABLE roots (
  id TEXT PRIMARY KEY,                    -- PoC IDs kept
  path TEXT NOT NULL UNIQUE,              -- canonical absolute path (needed to watch)
  created_at INTEGER NOT NULL,
  watch_enabled INTEGER NOT NULL DEFAULT 1,
  exclusions TEXT                         -- JSON array of relative paths; NULL = none (R70, SPEC-0007-R69)
);

CREATE TABLE files (
  id INTEGER PRIMARY KEY,                 -- internal FileId, stable across renames
  doc_id TEXT NOT NULL UNIQUE,            -- public opaque DocId (PoC IDs kept on migration)
  root_id TEXT NOT NULL REFERENCES roots(id) ON DELETE CASCADE,
  rel_path TEXT NOT NULL,                 -- root-relative, '/' separators (SPEC-0002 §9.5.5)
  path TEXT NOT NULL UNIQUE,              -- absolute, OS form
  title TEXT NOT NULL,
  ext TEXT NOT NULL,                      -- lowercase, no dot
  file_class TEXT,                        -- 'document' | 'code' | NULL (unclassified), ADR-0024
  size INTEGER NOT NULL,
  modified INTEGER NOT NULL,
  modified_ns INTEGER NOT NULL DEFAULT 0, -- 0 = unknown (legacy sentinel)
  file_key TEXT,                          -- OS file identity, SPEC-0007
  content_hash BLOB, simhash INTEGER, language TEXT,   -- content_hash: the identity of R71
  status TEXT NOT NULL DEFAULT 'indexed',
  indexed_at INTEGER NOT NULL,
  UNIQUE (root_id, rel_path)
);
CREATE INDEX idx_files_root ON files(root_id);
CREATE INDEX idx_files_ext ON files(ext);
CREATE INDEX idx_files_modified ON files(modified_ns);
CREATE INDEX idx_files_size ON files(size);

CREATE TABLE file_contents (file_id INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
                            text TEXT NOT NULL);           -- document view; §7 Q8

CREATE TABLE chunkings (id INTEGER PRIMARY KEY, chunking_key TEXT NOT NULL UNIQUE,
                        recipe TEXT NOT NULL);              -- canonical JSON; 'poc-v1' on migration

CREATE TABLE passages (
  id INTEGER PRIMARY KEY,                 -- PassageId (PoC chunk IDs kept on migration)
  file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
  chunking_id INTEGER NOT NULL REFERENCES chunkings(id),
  ordinal INTEGER NOT NULL,
  text TEXT NOT NULL,
  start_offset INTEGER NOT NULL, end_offset INTEGER NOT NULL,
  page INTEGER,
  locator TEXT,                           -- JSON {page|slide|sheet,row,col|line}
  heading_path TEXT, token_len INTEGER,
  text_hash BLOB,                         -- blake3 of passage text
  source TEXT NOT NULL DEFAULT 'extracted', -- 'extracted' | 'ocr'
  UNIQUE (file_id, chunking_id, ordinal)
);
CREATE INDEX idx_passages_chunking ON passages(chunking_id, file_id);

CREATE TABLE visual_units (               -- empty unless an image-modality channel exists (R25)
  id INTEGER PRIMARY KEY,
  file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
  ordinal INTEGER NOT NULL,
  kind TEXT NOT NULL,                     -- 'image' | 'slide' | 'figure' | 'page_region'
  locator TEXT NOT NULL, width INTEGER, height INTEGER,
  content_hash BLOB NOT NULL,
  UNIQUE (file_id, ordinal)
);

CREATE TABLE channels (id TEXT PRIMARY KEY,       -- 'text' always; e.g. 'visual'
                       modalities TEXT NOT NULL,  -- JSON array, e.g. ["text"] or ["text","image"]
                       created_at INTEGER NOT NULL);

CREATE TABLE generations (
  id INTEGER PRIMARY KEY,
  channel_id TEXT NOT NULL REFERENCES channels(id),
  state TEXT NOT NULL,                    -- 'building'|'active'|'retired'|'abandoned'|'collected'
  recipe TEXT NOT NULL, recipe_key TEXT NOT NULL,
  space_key TEXT,                         -- NULL for a lexical-only text generation
  chunking_id INTEGER REFERENCES chunkings(id), -- text channel only
  retained INTEGER NOT NULL DEFAULT 0,    -- ADR-0025 item 6 room; never collected while 1
  created_at INTEGER NOT NULL, promoted_at INTEGER, retired_at INTEGER
);
CREATE UNIQUE INDEX one_active_per_channel ON generations(channel_id) WHERE state = 'active';
CREATE UNIQUE INDEX one_building_per_channel ON generations(channel_id) WHERE state = 'building';

CREATE TABLE index_instances (
  id INTEGER PRIMARY KEY,
  kind TEXT NOT NULL,                     -- 'lexical' | 'filename' | 'vector'
  modality TEXT,                          -- vector only
  backend TEXT NOT NULL, backend_version INTEGER NOT NULL,
  build_key TEXT NOT NULL UNIQUE,
  space_key TEXT, parity_group TEXT, dimension INTEGER, encoding TEXT, metric TEXT, -- vector only
  location TEXT NOT NULL,                 -- 'sqlite' or 'index/components/<build-key>' (relative)
  state TEXT NOT NULL,                    -- 'building' | 'ready' | 'invalid'
  applied_through INTEGER NOT NULL DEFAULT 0,
  units INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE generation_components (
  generation_id INTEGER NOT NULL REFERENCES generations(id),
  instance_id INTEGER NOT NULL REFERENCES index_instances(id),
  PRIMARY KEY (generation_id, instance_id)
) WITHOUT ROWID;

-- As-built lexical instance: one external-content FTS5 table per instance,
-- maintained by the writer (no triggers), named lexical_fts_<instance_id>:
--   CREATE VIRTUAL TABLE lexical_fts_<n> USING fts5(text, content='passages',
--     content_rowid='id', tokenize='unicode61 remove_diacritics 2');
-- As-built vector instance: unit → cache-key mapping; vector bytes live once,
-- in embedding_cache (no duplicate copy, R4 budget; WP-2.9 may change this).
CREATE TABLE vector_entries (
  instance_id INTEGER NOT NULL REFERENCES index_instances(id),
  unit_kind TEXT NOT NULL,                -- 'passage' | 'visual'
  unit_id INTEGER NOT NULL,
  embed_key BLOB NOT NULL,
  PRIMARY KEY (instance_id, unit_kind, unit_id)
) WITHOUT ROWID;

CREATE TABLE embedding_cache (
  space_key TEXT NOT NULL,
  embed_key BLOB NOT NULL,                -- blake3 of the embedding input recipe output
  encoding TEXT NOT NULL,                 -- 'f32le' as built; others by WP-2.9
  dimension INTEGER NOT NULL,
  vector BLOB NOT NULL,
  created_at INTEGER NOT NULL,
  PRIMARY KEY (space_key, embed_key)
) WITHOUT ROWID;

CREATE TABLE index_outbox (               -- only for instances stored outside SQLite (R17)
  seq INTEGER NOT NULL, instance_id INTEGER NOT NULL,
  unit_kind TEXT NOT NULL, unit_id INTEGER NOT NULL, op TEXT NOT NULL, -- 'upsert'|'delete'
  PRIMARY KEY (instance_id, seq, unit_kind, unit_id)
) WITHOUT ROWID;

CREATE TABLE jobs (                        -- skeleton; semantics in SPEC-0007
  id INTEGER PRIMARY KEY, root_id TEXT NOT NULL REFERENCES roots(id) ON DELETE CASCADE,
  rel_path TEXT NOT NULL, kind TEXT NOT NULL, priority INTEGER NOT NULL,
  attempts INTEGER NOT NULL DEFAULT 0, not_before INTEGER, last_error_kind TEXT,
  UNIQUE (root_id, rel_path)
);

CREATE TABLE models (                      -- skeleton; semantics in SPEC-0005
  id TEXT NOT NULL, revision TEXT NOT NULL, manifest TEXT NOT NULL,
  state TEXT NOT NULL, verified_at INTEGER,
  PRIMARY KEY (id, revision)
) WITHOUT ROWID;

CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
```

#### Schema step 4 — OCR provenance tables (v3 → v4)

Added by this revision for [SPEC-0009](SPEC-0009-ocr-asset-pack.md) v0.3 §4.3
(§7.1 A-2), which owns the **data contract**; this spec owns the DDL, the
`user_version` bump, and the migration. A fresh database is created at v4 with
these tables; a v2 or v3 database applies one forward step that **creates these
two tables only**.

```sql
-- OCR provenance. No column is added to files or any other table, and no
-- generation, channel, vector, or index instance is created (SPEC-0009-R21).
-- The transcribed text itself is passages with source = 'ocr' (§4.2); these
-- rows hold no text and no pixel bytes, only identity, counts, and hashes.
CREATE TABLE ocr_files (                   -- one row per file with OCR provenance
  file_id INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
  engine_id TEXT NOT NULL,                 -- OcrCapabilityIdentity::engine_id()
  engine_revision TEXT NOT NULL,           -- OcrCapabilityIdentity::engine_revision()
  preprocessing_version INTEGER NOT NULL,  -- ocr.preprocessing_version
  outcome TEXT NOT NULL,                   -- 'text_only' | 'ocred' | 'partial_ocred'
                                           -- | 'image_only' | 'unavailable' | 'failed':
                                           -- 1:1 with SPEC-0009's OcrFileOutcome, no free text
  pages_total INTEGER NOT NULL,            -- candidate pages, not the PDF page count
  pages_ocred INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);

CREATE TABLE ocr_pages (                   -- unique per (file, page), so a re-OCR replaces
  file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
  page INTEGER NOT NULL,                   -- 1-based; an image file is page 1, a TIFF can have more
  engine_id TEXT NOT NULL,
  engine_revision TEXT NOT NULL,
  preprocessing_version INTEGER NOT NULL,
  mean_confidence REAL,                    -- NULL when the engine scores nothing
  raster_sha256 BLOB NOT NULL,             -- SHA-256 of the rendered page
  text_sha256 BLOB NOT NULL,               -- SHA-256 of the transcribed text
  characters INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  PRIMARY KEY (file_id, page)
) WITHOUT ROWID;
```

Migration rules (R3):

- Forward-only and additive: one step from 3 to 4 inside its own `IMMEDIATE`
  transaction that also sets `user_version = 4`, `CREATE TABLE` only, no
  `ALTER TABLE`, no data rewrite, no backfill. Existing `files`, `passages`,
  `index_instances`, `generations`, and `generation_components` rows are
  unchanged, so no reindex is needed and nothing is rebuilt (SPEC-0009-R21).
- R4's PoC migration is unchanged: it still lands the PoC content at v2, and the
  same open continues through steps 3 and 4, so a PoC database also ends at v4.
- Because the version rises, a binary that supports at most v3 refuses a v4
  store with R6's `StoreError::SchemaTooNew { found: 4, supported: 3 }` without
  writing to it; in-place downgrade is not supported and the documented
  backup/restore path applies (SPEC-0009-R21). The added tables are
  content-harmless to a newer binary.
- The step is idempotent under crash recovery: a step that fails rolls back with
  its `user_version` (R3), so a half-created pair of tables is impossible.

> **Numbering note (recorded, not silent).** SPEC-0009 §7.1 A-2, written before
> WP-3.1 merged, calls this "schema step 3" with `user_version` 3. Migration v3
> is already SPEC-0007 v0.4 §4.6's job-key change and is implemented
> (`LATEST_SCHEMA = 3`), so the OCR tables are step 4 and a v3 binary is the one
> that must refuse a v4 store. Everything else in A-2 is applied as written; the
> decision is reported in the PR for the orchestrator to confirm or renumber.

#### Schema step 6 — file coverage (v5 → v6)

Added for [ADR-0058](../adr/0058-large-document-work-budgets.md) decision 9.
The row records how much of a source the fast lane has committed; an absent row
means complete, so every pre-v6 file remains complete without a backfill.

```sql
CREATE TABLE IF NOT EXISTS file_coverage (
  file_id INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
  complete INTEGER NOT NULL,
  chars_indexed INTEGER NOT NULL DEFAULT 0,
  chars_total INTEGER,
  pages_indexed INTEGER NOT NULL DEFAULT 0,
  pages_total INTEGER,
  reason TEXT,                              -- PartialReason label; NULL when complete
  next_char INTEGER,
  next_page INTEGER,
  updated_at INTEGER NOT NULL
);
```

Migration rules (R3): forward-only and additive, one `IMMEDIATE` transaction
from 5 to 6, `CREATE TABLE IF NOT EXISTS` only, no `ALTER TABLE`, no data
rewrite, no reindex. `file_coverage` is content-free (counts and a typed
reason); a binary that supports at most v5 refuses a v6 store with R6's
`SchemaTooNew`. The table is cleared or replaced by the fast lane's atomic file
commit, never updated in place outside that transaction.

#### Schema step 7 — hot-path query indexes (v6 → v7)

Recorded in v0.8; the code has carried it since before this spec named it.
Covering secondary indexes for the passage document-frequency, last-indexed,
and document-language queries:

```sql
CREATE INDEX IF NOT EXISTS idx_passages_text_hash ON passages(text_hash, file_id);
CREATE INDEX IF NOT EXISTS idx_files_indexed_at ON files(indexed_at);
CREATE INDEX IF NOT EXISTS idx_files_language ON files(language)
  WHERE language IS NOT NULL AND language != '';
```

Migration rules (R3): forward-only and additive, one `IMMEDIATE` transaction
from 6 to 7, `CREATE INDEX IF NOT EXISTS` only, no data rewrite, no reindex.

#### Schema step 8 — OCR backfill repair (v7 → v8)

Added for [SPEC-0007-R47](SPEC-0007-indexing-pipeline.md) (plan
`2026-12-04-indexing-ocr-and-provider-speed`, step S2.2). A data-only step: no
table, column, or index changes.

```sql
UPDATE jobs SET trigger = 'OcrBackfill', priority = 5
WHERE lane = 'semantic' AND state = 'pending' AND trigger = 'CapabilityReady'
  AND (EXISTS (SELECT 1 FROM files f JOIN ocr_files o ON o.file_id = f.id
               WHERE f.root_id = jobs.root_id AND f.rel_path = jobs.rel_path)
    OR EXISTS (SELECT 1 FROM jobs fast
               WHERE fast.root_id = jobs.root_id AND fast.rel_path = jobs.rel_path
                 AND fast.lane = 'fast' AND fast.generation_id = 0
                 AND fast.last_error_kind = 'image_only'));
```

Migration rules (R3): one `IMMEDIATE` transaction from 7 to 8; idempotent (a
second run matches no row); every other row unchanged. The version bump is the
point: a binary that supports at most v7 refuses a v8 store with R6's
`SchemaTooNew` instead of reading a job trigger it does not know.

#### Schema step 9 — trigger-ordered ready index (v8 → v9)

Added for [SPEC-0007-R48](SPEC-0007-indexing-pipeline.md) (plan
`2026-12-04-indexing-ocr-and-provider-speed`, step S2.4, D23). The aged ready
window reads one partition per stored priority and trigger in
`enqueued_at, id` order; this index makes each partition, and the walk from one
`(priority, trigger)` pair to the next, a single seek. `idx_jobs_ready` stays:
the companion query orders by priority, then age.

```sql
CREATE INDEX IF NOT EXISTS idx_jobs_ready_trigger
  ON jobs(lane, state, generation_id, priority, trigger, enqueued_at, id);
```

Migration rules (R3): forward-only and additive, one `IMMEDIATE` transaction
from 8 to 9, `CREATE INDEX IF NOT EXISTS` only, no data rewrite, no reindex.

#### Schema step 10 — embedding-cache orphans (v9 → v10)

Added for [SPEC-0007-R51](SPEC-0007-indexing-pipeline.md) and
[ADR-0065](../adr/0065-embedding-cache-orphan-grace.md) (plan
`2026-12-05-deleted-file-cache-and-rename-reuse`, step S1.2). Every deletion of
a vector entry outside `RemoveRoot` records the `(space_key, embed_key)` it
released; a bounded sweep deletes the cache row after the grace period only
when no vector entry of that space still carries the key. The index makes that
reference check a seek instead of a scan of `vector_entries`.

```sql
CREATE TABLE IF NOT EXISTS embedding_cache_orphans (
  space_key TEXT NOT NULL,
  embed_key BLOB NOT NULL,
  orphaned_at INTEGER NOT NULL,          -- Unix seconds, like embedding_cache.created_at
  PRIMARY KEY (space_key, embed_key)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS idx_embedding_cache_orphans_age
  ON embedding_cache_orphans(orphaned_at);
CREATE INDEX IF NOT EXISTS idx_vector_entries_embed_key
  ON vector_entries(instance_id, embed_key);
```

Migration rules (R3): forward-only and additive, one `IMMEDIATE` transaction
from 9 to 10, `CREATE … IF NOT EXISTS` only, no data rewrite. The step does
not scan: the first sweep after the upgrade runs the one-time backfill of
ADR-0065 decision 5 in bounded batches and records completion in `store_meta`
(`cache_orphan_backfill = done`). A binary that supports at most v9 refuses a
v10 store with R6's `SchemaTooNew`.

#### Schema step 11 — compact storage v11 (v10 → v11; pre-release reset)

Added for [ADR-0066](../adr/0066-compact-sqlite-v11-storage.md) and
[ADR-0067](../adr/0067-mmap-int8-flat-vector-backend.md). The software has not
been released, so this step does **not** rewrite a v1–v10 database in place:
any non-empty pre-release store below v11 is deleted with its `-wal`/`-shm`
siblings, the `index/` directory, and the `.clean-shutdown` marker, any
existing `quarantine/` directory is removed, and a fresh v11 database is
created (R4/R5 retired; no copy of the old database is kept, v0.13, R53).
A v11 database differs from v10 in:

```sql
-- embedding_cache: a rowid table with one unique key, f16le vectors.
CREATE TABLE embedding_cache (
  id INTEGER PRIMARY KEY,
  space_key TEXT NOT NULL,
  embed_key BLOB NOT NULL,
  encoding TEXT NOT NULL,                 -- 'f16le'
  dimension INTEGER NOT NULL,
  vector BLOB NOT NULL,                   -- dimension * 2 bytes, little-endian
  created_at INTEGER NOT NULL,
  UNIQUE (space_key, embed_key)
);

-- passages: no plain-text column, no file_contents table.
-- (existing columns unchanged except `text` is replaced by:)
--   text_zstd BLOB NOT NULL               -- bounded zstd frame of the passage text

-- file_coverage gains the extracted character count used by incremental OCR.
--   extracted_chars INTEGER NOT NULL DEFAULT 0
```

Each `lexical_fts_<n>` is created with `content='', contentless_delete=1`, so
an insert stores `(rowid, text)`, a delete names the rowid, and a rebuild is
performed by `seeky-store` streaming decompressed passages (FTS5's own
`rebuild` command needs a content table and is not used). `file_contents` is
removed; `db::get_document` reconstructs the preview from the ordered
passages. A bounded `WriteCommand::IncrementalVacuum { pages }` is issued by
idle maintenance after cache-orphan sweeps and generation GC.

Future forward migrations (v11 → v12+) keep the transactional harness (R3). A
v10 binary refuses a v11 store with R6's `SchemaTooNew`; an unknown non-empty
file remains `UnrecognizedSchema` and is not written to.

#### Schema step 13 — `files.lossy_replacements` (v12 → v13)

Added for [ADR-0087](../adr/0087-text-encoding-detection-and-backfill.md) and
R58 (plan `2026-12-08-text-encoding-detection-and-backfill`). Records the
extractor's replacement-character count on `files` so upgraded databases and
future diagnostics can identify lossily decoded files without decompressing
passages.

```sql
ALTER TABLE files ADD COLUMN lossy_replacements INTEGER NOT NULL DEFAULT 0;
```

Migration rules (R3): forward-only and additive, one `IMMEDIATE` transaction
from 12 to 13, `ALTER TABLE` only (guarded for idempotence when the column
already exists), no data rewrite, no reindex. A v12 binary refuses a v13 store
with R6's `SchemaTooNew`. The one-time backfill runs asynchronously on the
background indexing worker and sets `store_meta['encoding_backfill_v1'] = '1'`.

#### Schema step 14 — extraction recipe stamps (v13 → v14)

Added for [ADR-0091](../adr/0091-extractor-recipe-versions.md) and R59 (plan
`2026-12-08-extractor-recipe-versions`). Records which extraction recipe
produced each file's stored text, and which recipe table each root was last
swept against, so an extractor fix re-extracts only the files of the bumped
formats.

```sql
ALTER TABLE files ADD COLUMN extract_format TEXT;
ALTER TABLE files ADD COLUMN extract_version INTEGER;
ALTER TABLE roots ADD COLUMN extract_recipes TEXT;
CREATE INDEX IF NOT EXISTS idx_files_extract_recipe
  ON files(root_id, extract_format, extract_version);
```

Migration rules (R3): forward-only and additive, one `IMMEDIATE` transaction
from 13 to 14, each `ALTER TABLE` guarded by `PRAGMA table_info` for
idempotence, no data rewrite, no reindex. Legacy rows keep NULL stamps, which
mean recipe version 1. A v13 binary refuses a v14 store with R6's
`SchemaTooNew`.

#### Schema step 15 — per-file status rows (v14 → v15)

Added for [ADR-0097](../adr/0097-status-is-read-not-computed.md), R63 to R65
(plan `2026-12-22-large-index-responsiveness`). One row says how much of one file
is embedded in one live generation, so that status is a read of small rows.

```sql
CREATE TABLE IF NOT EXISTS file_semantic (
  generation_id INTEGER NOT NULL, root_id TEXT NOT NULL, file_id INTEGER NOT NULL,
  passages INTEGER NOT NULL,       -- in the generation's chunking
  embedded INTEGER NOT NULL,       -- of those, with a vector in the generation
  complete INTEGER NOT NULL,       -- SPEC-0007-R17, SPEC-0008-R31
  partial_reason TEXT,             -- ADR-0058 decision 9
  skip_reason TEXT,                -- SPEC-0008-R26, R29
  PRIMARY KEY (generation_id, root_id, file_id)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS idx_file_semantic_reasons
  ON file_semantic(generation_id, partial_reason, skip_reason)
  WHERE partial_reason IS NOT NULL OR skip_reason IS NOT NULL;
CREATE TABLE IF NOT EXISTS root_semantic (   -- the sums of the rows above; passages: R64
  generation_id INTEGER NOT NULL, root_id TEXT NOT NULL,
  files INTEGER NOT NULL,          -- with a passage in the chunking
  passages INTEGER NOT NULL, embedded INTEGER NOT NULL, complete INTEGER NOT NULL,
  PRIMARY KEY (generation_id, root_id)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS idx_jobs_backoff
  ON jobs(lane, not_before) WHERE state = 'pending' AND not_before IS NOT NULL;
-- The last file counted; NULL once every file is.
ALTER TABLE generations ADD COLUMN counted_through INTEGER DEFAULT 0;
```

`store_meta` holds the version of the rules for the rows under
`status_rows_version`, and the totals under `total_files`, `total_passages`, and
`total_vectors`. The migration removes them, and the writer counts them once and
stores them when the files are counted, or with the first commit before that.

Migration rules (R3): forward-only and additive, one transaction from 14 to 15,
no passage or vector read, no reindex. The tables start empty and are filled as
R65 says. A v14 binary refuses a v15 store with R6's `SchemaTooNew`.

#### Schema step 16 — the version of a recognized page (v15 → v16)

Added for [ADR-0117](../adr/0117-schema-16-waits-for-the-page-check.md), R80
(plan `2026-12-26-changed-scans`).

```sql
-- The size and the time of the file from which the page was read; NULL: not known.
ALTER TABLE ocr_pages ADD COLUMN source_size INTEGER;
ALTER TABLE ocr_pages ADD COLUMN source_modified_ns INTEGER;
```

Migration rules (R3): forward-only and additive, one transaction from 15 to 16,
no row read or changed, no reindex. A v15 binary refuses a v16 store with R6's
`SchemaTooNew`.

### 4.3 Generation recipe and keys

```rust
pub struct ChannelId(pub String);            // "text" always exists
pub struct GenerationId(pub i64);
pub struct ChangeSeq(pub u64);
pub enum Modality { Text, Image }

pub struct GenerationRecipe {                // canonical JSON (sorted keys, compact), versioned
    pub format: u16,                         // 1
    pub channel: ChannelId,
    pub space: Option<SpaceRecipe>,          // None = lexical-only text generation
    pub chunking_key: Option<String>,        // text channel only; from SPEC-0008
    pub lexical: Option<BackendChoice>,      // text channel only; analyzer config inside
    pub filename: Option<BackendChoice>,     // text channel only
    pub vectors: Vec<VectorChoice>,          // one per modality the channel embeds
}
pub struct SpaceRecipe {                     // the embedding-space elements (ADR-0019 decision 7)
    pub space_id: String,                    // manifest `space` (SPEC-0005)
    pub model_id: String, pub revision: String,
    pub dimension: u32,                      // incl. Matryoshka truncation
    pub tokenizer_revision: String,
    pub input_recipe_version: u32,           // heading path + text; never filename/path
    pub parity_group: String,                // variants/providers that passed parity share it
    pub image_preprocessing: Option<String>, // recipe ID; image modality only
}
pub struct BackendChoice { pub backend: String, pub backend_version: u32, pub config: String /* canonical JSON */ }
pub struct VectorChoice { pub modality: Modality, pub backend: BackendChoice, pub encoding: String, pub metric: Metric }
pub enum Metric { Dot, Cosine }
```

- `recipe_key = blake3(canonical recipe)`; `space_key = blake3(canonical
  SpaceRecipe)`; component `build_key = blake3(kind, inputs)` where the
  inputs are: lexical → (`chunking_key`, `lexical`); filename → (`filename`);
  vector → (`space_key`, `chunking_key` for text or visual-unit rules version
  for image, the `VectorChoice`). Keys are computed in `seeky-store` (which
  already depends on `blake3`) and carried in `seeky-core` as lowercase hex
  strings.
- Precision: the variant used to embed is not part of `space_key`; its
  `parity_group` is. A variant or provider that has not passed parity against
  the group's reference has no parity group and cannot write (R32; parity
  itself is SPEC-0005/SPEC-0012). This is how ADR-0019 decision 7 ("share a
  generation only when they pass the vector-parity threshold") is applied.
- Vector storage quantization (int8, binary) is part of the `VectorChoice`,
  hence of the vector build key but not of the space key.

### 4.4 Index traits (in `seeky-core`)

```rust
pub struct FileId(pub i64);
pub struct PassageId(pub i64);
pub struct VisualUnitId(pub i64);
pub enum UnitRef { Passage(PassageId), Visual(VisualUnitId), File(FileId) } // File: R72, a file without a passage

pub struct Scored<U> { pub unit: U, pub score: f32 }  // finite; higher is better

pub enum UnitFilter<'a> { All, Files(&'a FileSet) }   // FileSet: sorted, deduplicated FileIds
                                                      // built by the store from SPEC-0002 filters

pub struct BackendDescriptor {
    pub kind: IndexKind,                     // Lexical | Filename | Vector
    pub backend: &'static str,               // e.g. "fts5", "sql-filename", "exact-f32"
    pub backend_version: u32,
    pub build_key: String,
    pub supports_pushdown: bool,
}
pub struct VectorSpace {
    pub space_key: String, pub parity_group: String,
    pub modality: Modality, pub dimension: u32, pub encoding: String, pub metric: Metric,
}

pub struct LexicalQuery {                     // never logged
    pub concepts: Vec<Concept>,               // the words with their folded forms (SPEC-0010-R78)
    pub function_words: Vec<String>,          // folded (SPEC-0010-R81)
    pub bm25: Bm25Parameters,                 // SPEC-0010-R34
}
pub struct LexicalAnswer {
    pub passages: Vec<Scored<PassageId>>,     // best first
    pub by_start: Vec<bool>,                  // for each concept: was its start searched? (R74)
}
// `text` is read by `Substring` alone, `concepts` (SPEC-0010-R78) by `Scored`.
pub struct FilenameQuery { pub text: String, pub concepts: Vec<Concept>, pub scoring: FilenameScoring }
pub struct NameHit { pub file: FileId, pub unit: UnitRef, pub score: f32 }

pub trait LexicalIndex: Send + Sync {
    fn descriptor(&self) -> &BackendDescriptor;
    fn search(&self, q: &LexicalQuery, filter: UnitFilter<'_>, limit: usize)
        -> Result<LexicalAnswer, IndexError>;
}
pub trait FilenameIndex: Send + Sync {
    fn descriptor(&self) -> &BackendDescriptor;
    fn search(&self, q: &FilenameQuery, filter: UnitFilter<'_>, limit: usize)
        -> Result<Vec<NameHit>, IndexError>;
}
pub trait VectorIndex: Send + Sync {
    fn descriptor(&self) -> &BackendDescriptor;
    fn space(&self) -> &VectorSpace;
    fn search(&self, query: &QueryVector<'_>, filter: UnitFilter<'_>, limit: usize)
        -> Result<Vec<Scored<UnitRef>>, IndexError>;
}
pub struct QueryVector<'a> { pub space_key: &'a str, pub values: &'a [f32] }

// Writer side: owned and driven only by the store-writer actor (R7).
pub enum PassageChange<'a> { Upsert { id: PassageId, file: FileId, text: &'a str }, Delete { id: PassageId } }
pub enum FileChange<'a>    { Upsert { id: FileId, title: &'a str, rel_path: &'a str }, Delete { id: FileId } }
pub enum VectorChange<'a>  { Upsert { unit: UnitRef, file: FileId, space_key: &'a str,
                                      parity_group: &'a str, values: &'a [f32] },
                             Delete { unit: UnitRef } }

pub trait LexicalIndexWriter: Send {
    fn apply(&mut self, changes: &[PassageChange<'_>]) -> Result<(), IndexError>;
    fn commit(&mut self, through: ChangeSeq) -> Result<(), IndexError>; // durable, records applied_through
    fn applied_through(&self) -> ChangeSeq;
}
// FilenameIndexWriter (FileChange) and VectorIndexWriter (VectorChange) have the same shape.
```

- `FilenameIndex` returns each file as its first passage, or as itself when it has
  none (R72).
- In-SQLite backends implement the writer by executing inside the writer's
  open transaction (their `commit` is a no-op that the transaction makes
  durable); external backends implement it with their own durable commit
  after the SQLite commit (R17).
- Backend factories and the `IndexBackends` registry (backend name →
  constructor) live in `seeky-store`; `seeky-core` holds only the traits.

### 4.5 Store API (in `seeky-store`)

```rust
pub struct StoreConfig {
    pub data_dir: PathBuf,
    pub reader_pool_size: usize,     // store.readers.pool_size; default 4; owner WP-1.6/S5
    pub max_batch_units: usize,      // store.writer.max_batch_units; default 512; owner WP-3.2 (I1)
    pub max_batch_ms: u64,           // store.writer.max_batch_ms; default 500 (indexing.md §2.5)
    pub writer_queue: usize,         // store.writer.queue_capacity; default 1024 (backpressure)
    pub min_free_bytes: u64,         // store.disk.min_free_bytes; default open, §7 Q5
    pub backends: BackendDefaults,   // store.backends.{lexical,filename,vector}; as-built until WP-2.7–2.9 ADRs
    pub defer_checks: bool,          // default false; the engine sets it (R61, ADR-0096)
}

pub struct Store { /* Arc<inner>; Clone + Send + Sync */ }
impl Store {
    pub fn open(config: StoreConfig, disk: Arc<dyn DiskSpace>) -> Result<Store, StoreError>;
    pub fn writer(&self) -> WriterHandle;                       // cheap clone; submits to the actor
    pub fn read(&self) -> Result<ReadSnapshot, StoreError>;     // R11
    pub fn generation_status(&self) -> Result<Vec<GenerationStatus>, StoreError>; // R40
    pub fn storage_report(&self) -> Result<StorageReport, StoreError>;           // R14
    pub fn resume_writes(&self) -> Result<(), StoreError>;                       // R15
    pub fn subscribe(&self) -> StorageEventReceiver;           // typed StorageEvent
    pub fn page_check_pending(&self) -> bool;                  // R61
    pub fn page_versions_known(&self) -> bool;                 // R80
    pub fn run_deferred_checks(&self, pages_sound: impl FnOnce()) -> Result<CheckReport, StoreError>; // R61
    pub fn cancel_deferred_checks(&self);                      // R61
    pub fn lexical_merge_due(&self) -> bool;                   // R67
    pub fn shutdown(self) -> Result<(), StoreError>;           // cancels the checks, drains the writer queue
    pub fn shutdown_within(self, grace: Duration) -> Result<StoreShutdown, StoreError>; // R68
}
// R18, R82: without an open `Store`.
pub fn read_kept(data_dir: &Path) -> Result<Salvage, StoreError>;          // what a rebuild keeps
pub fn rebuild_damaged_store(config: &StoreConfig, accepts_empty_start: bool, hooks: &TestHooks)
    -> Result<Rebuilt, RebuildError>;                                      // only with the marker of R61
pub fn report_open_failure(data_dir: &Path, error: StoreError) -> StoreError; // damage that a caller meets

/// How the writer ended (R68).
pub enum StoreShutdown { Drained, Stopped, StillRunning }

impl WriterHandle {
    pub fn submit(&self, cmd: WriteCommand) -> Result<Pending<ChangeSeq>, StoreError>; // blocks only on a full queue
}
pub enum WriteCommand {
    /// Fast-lane commit: the file row, its passages for every live text
    /// chunking, and the job completions, in one transaction (SPEC-0007 R16,
    /// R37). Replaces the pre-v0.3 `UpsertFile`; `jobs_done` is empty on the
    /// PoC-migration and reindex paths.
    CommitFile { file: FileRecord, passages: Vec<PassageRecord>, jobs_done: Vec<JobId> },
    DeleteFile(FileId), RenameFile { id: FileId, rel_path: String, path: String },
    /// Semantic-lane commit: embedding-cache entries, vector entries, and the
    /// job completions, in one transaction (SPEC-0007 R22, R37). Replaces the
    /// pre-v0.3 `PutVectors` + `PutCache`.
    CommitEmbeddings { generation: GenerationId, entries: Vec<EmbeddedUnit>, jobs_done: Vec<JobId> },
    BeginGeneration(GenerationRecipe), Promote(GenerationId), Abandon(GenerationId),
    CollectGarbage, Settings(Vec<(String, String)>), /* roots, jobs, models: per SPEC-0007/0005 */
    MergeLexical { pages: u32 },                 // R67
    FinishRootRemovals { max_passages: usize },  // R69
}

pub struct ReadSnapshot { /* one read txn + Arc<GenerationSnapshot> per channel */ }
impl ReadSnapshot {
    pub fn channel(&self, id: &ChannelId) -> Option<&GenerationSnapshot>;
    pub fn filter_files(&self, filter: &MetadataFilter) -> Result<FileSet, StoreError>; // SPEC-0002 §9.4.3
    pub fn hydrate_passages(&self, ids: &[PassageId]) -> Result<Hydrated<PassageView>, StoreError>;
    pub fn hydrate_files(&self, ids: &[FileId]) -> Result<Hydrated<FileView>, StoreError>;
}
pub struct GenerationSnapshot {
    pub generation: GenerationId, pub channel: ChannelId,
    pub lexical: Retriever<Arc<dyn LexicalIndex>>,      // text channel only
    pub filename: Retriever<Arc<dyn FilenameIndex>>,    // text channel only
    pub vectors: Vec<(Modality, Retriever<Arc<dyn VectorIndex>>)>, // opened lazily per modality (R28)
}
pub enum Retriever<T> { Ready(T), Unavailable(UnavailableReason), Absent }
pub trait DiskSpace: Send + Sync { fn free_bytes(&self) -> std::io::Result<u64>; } // real + fake (tests)
```

`JobId` is `seeky_core::indexing::JobId`, and `EmbeddedUnit` is SPEC-0007 §4.6's
`(unit, parity_group, input, values)` record: it folds the pre-v0.3
`VectorRecord` + `CacheRecord` pair into one value so the cache entry and the
vector are written together. `CommitFile` and `CommitEmbeddings` are the **only**
data commits — the same change deletes `UpsertFile`, `PutVectors`, and
`PutCache` from every caller (engine, store tests, PoC-migration test), so no
second path to a file or vector commit exists (SPEC-0007 §4.6, Q3b; decision log
D-0014).

The store API is synchronous. The search pipeline takes its `ReadSnapshot`
after the query embedding is computed and drops it before returning, so no
snapshot spans inference (R10). From step S6.2 of plan `2026-12-25-search-ranking` on
(SPEC-0002-R82), the embedding runs on a thread of its own, which holds no snapshot, while other threads of the
search read.

### 4.6 Errors and events

```rust
// seeky-core
#[derive(Debug, thiserror::Error)]
pub enum IndexError {
    #[error("vector dimension mismatch: expected {expected}, got {got}")] DimensionMismatch { expected: u32, got: u32 },
    #[error("vector contains a non-finite value")]                     NonFiniteVector,
    #[error("embedding space mismatch")]                               SpaceMismatch,
    #[error("index component {kind:?} is corrupt")]                    Corrupt { kind: IndexKind },
    #[error("index component {kind:?} is unavailable")]                Unavailable { kind: IndexKind },
    #[error("disk full")]                                              DiskFull,
    #[error("index I/O error: {0:?}")]                                 Io(std::io::ErrorKind),
    #[error("backend {backend} error code {code}")]                    Backend { backend: &'static str, code: i32 },
    #[error("BM25 parameters are invalid or unsupported for this query")] InvalidBm25Parameters,
}

// seeky-store (replaces Error::Message(String))
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("database schema {found} is newer than supported {supported}")] SchemaTooNew { found: u32, supported: u32 },
    #[error("database schema not recognized")]                  UnrecognizedSchema,
    #[error("migration from {from} to {to} failed")]            MigrationFailed { from: u32, to: u32 },
    #[error("{component:?} is corrupt")]                        Corrupt { component: StoreComponent },
    #[error("disk full")]                                       DiskFull,
    #[error("insufficient disk: need {needed} bytes, {available} available")] InsufficientDisk { needed: u64, available: u64 },
    #[error("writer stopped")]                                  WriterClosed,
    #[error("writes paused")]                                   WritesPaused,
    #[error("generation conflict: {0:?}")]                      GenerationConflict(GenerationConflict),
    #[error("not found: {0:?}")]                                NotFound(EntityKind),
    #[error("sqlite error code {0}")]                           Sqlite(i32),     // extended result code only
    #[error("io error: {0:?}")]                                 Io(std::io::ErrorKind),
    #[error(transparent)]                                       Index(#[from] IndexError),
}

pub enum StorageEvent { DiskFull, LowDisk { available: u64 }, InstanceInvalid { generation: GenerationId, kind: IndexKind },
                        GenerationStateChanged { channel: ChannelId, generation: GenerationId, state: GenerationState },
                        PageVersionsReady } // R80
```

`EngineError::Storage(#[from] seeky_store::Error)` (SPEC-0002 §4.3) is kept;
`seeky_store::Error` becomes an alias of `StoreError`. Message texts may change;
the conditions that produced a PoC error still produce an error.

`IndexError::InvalidBm25Parameters` is the typed refusal for BM25 `k1`/`b`
that are out of range, or that a backend cannot honor for the query's match
expression (SPEC-0010-R34). A backend shall never silently substitute its own
constants for an explicit pair; R12's closed error set is this enum, so the
variant is listed with the others rather than carried as free text.

## 5. Behavior details

### 5.1 Writer actor

- One OS thread owns the only write connection and every index writer. It
  receives `WriteCommand`s over a bounded channel (`writer_queue`); a full
  queue is the indexing pipeline's backpressure signal (overview §4 rule 4).
- Loop: take the first command, keep taking until `max_batch_units` units or
  `max_batch_ms` elapsed (fake clock in tests), `BEGIN IMMEDIATE`, apply all
  commands, bump `commit_seq`, write outbox rows for external instances,
  `COMMIT`, publish the snapshot when the apply cannot rebuild an index
  (R83), then apply to external instances and commit them, publish, then
  resolve each `Pending` with the `commit_seq`. A command that fails validation (for
  example `DimensionMismatch`) fails alone: the batch is retried without it.
- `CommitFile` writes the file row, passages for every chunking referenced by a
  live (`active` or `building`) text generation (R34), and its `jobs_done`, in one
  transaction; the chunker output for each chunking is prepared by the caller.
  Passage text is written once as `text_zstd`; an in-SQLite contentless FTS5
  instance receives `(rowid, text)` and a delete by rowid, so no second copy
  of the document is stored.
- FTS5 counts a deleted row as a written page when it decides how much to merge
  in a flush. The writer keeps large deletes out of that count (R66), and idle
  steps do the merge that is left (R67, ADR-0098).
- Shutdown drains the queue, commits, and joins the thread (SPEC-0002-R14). With a
  limit (`shutdown_within`, R68) the writer is stopped after the grace: a progress
  handler on its connection ends the statement in flight, and each command does
  what its class says (ADR-0099).

### 5.2 Readers and snapshots

- A pool of `reader_pool_size` connections opened with `query_only=ON`. A
  `ReadSnapshot` starts a deferred read transaction and clones the current
  `Arc<GenerationSnapshot>` per channel. The published snapshot pointer is
  replaced under a `std::sync::RwLock<Arc<…>>` held only for the pointer swap
  or clone, never across I/O (no new dependency).
- Hydration is authoritative: an index hit whose unit is not in the read
  transaction is dropped and counted in `Hydrated::dropped`, which feeds
  search telemetry. Deleted files are therefore never shown (vision §6).
- Read transactions are short (one search); long reads would starve WAL
  checkpoints. Checkpointing stays SQLite's automatic one until WP-8.2 measures
  otherwise.
- The high-DF term set of R44 lives on `StoreInner` beside the published
  generation pointer. At open the store publishes the validated memo of each
  active lexical instance; a missing or stale memo starts empty and the engine
  queues `WriteCommand::WarmHighDf` on the writer connection, so the open path
  never walks the term dictionary. The writer refreshes the set from
  `fts5vocab` after a commit that moved an instance's units by at least 20%,
  on an asynchronous warm, and on promotion, then publishes an immutable
  `Arc<HashSet<String>>`; a reader only clones the pointer. Reader connections
  stay `query_only` because `PRAGMA query_only=ON` rejects the `temp` schema
  write `fts5vocab` needs. The memo is derived data: an absent, corrupt, or
  out-of-band row only costs one warm, and collecting an instance deletes its
  row.

### 5.3 Generation state machine

```text
  BeginGeneration ─► building ──Promote(ok)──► active ──(next promotion)──► retired ──GC──► collected
                        │                                                       ▲
                        └── new recipe for channel / user cancel ──► abandoned ─┘ (GC)
```

- `BeginGeneration` computes keys, reuses every instance whose build key
  already exists (shared component), creates `building` instances for the
  rest, and returns the generation ID. A second request for the same channel
  abandons the current `building` one (R38).
- The engine's generation manager (`seeky-engine`) drives the build: it reads
  passages and the embedding cache through read snapshots, embeds misses with
  the indexing-pool embedder (no store lock held, R10), and submits
  `CommitEmbeddings`. Priority relative to the active generation's
  semantic backlog is SPEC-0007's; this spec requires only that the active
  generation keeps serving (R34, R36).
- **Promotion rule** (R35): caught up (`applied_through = commit_seq` for every
  building instance), integrity checks (unit counts match SQLite; external
  instance files match `GENERATION.json` checksums), and coverage per
  component ≥ the active generation's. In the steady state the active
  generation is complete, so this means full coverage (indexing.md §3). When
  the active text generation is lexical-only (first model after install or
  after PoC migration) the candidate shares the lexical and filename instances
  and its vector coverage starts at 0 ≥ 0, so it is promoted at once and
  semantic coverage grows in place, as ADR-0018 requires. Coverage is
  compared over the same `commit_seq`, so deleted files never count as
  coverage, and a vector instance without a parity group is never promoted
  (R32). Decided at H7 (§7 Q2); this refines indexing.md §3.
- Promotion: one transaction sets old `active` → `retired`, new → `active`,
  `promoted_at`; after commit the writer publishes the new snapshot pointer.
  Readers holding the old `Arc` finish on the old generation.
- GC (R37) runs as a writer command when the retired generation's
  `Arc` strong count reaches one (only the registry's): it marks rows, deletes
  the generation's `index/gen-<id>/` directory and every
  `index/components/<build-key>/` directory no live or retained generation
  references (paths checked to be inside `index/`), deletes
  `vector_entries`, FTS tables, and outbox rows of exclusive instances, then
  deletes cache rows whose `space_key` no live or retained generation uses.
  Every step is idempotent; on open, the store finishes any generation in
  `retired`/`abandoned` whose files or rows still exist.
- A `retained` generation (ADR-0025 item 6, post-1.0) is never collected and
  never served; re-promoting it is out of scope for v0.1.

### 5.4 Space safety

- The query embedder for a channel is chosen from the active generation's
  `SpaceRecipe` (engine/infer); the query vector carries its `space_key`; the
  vector instance compares keys and returns `SpaceMismatch` otherwise (R33).
  This replaces the PoC `seeky_infer::DIM` length check.
- A unified multimodal model is one channel with modalities `["text","image"]`
  and two vector instances (one per modality) sharing one `space_key`. They
  are still queried separately and fused by rank (R27, ADR-0023 decision 1.5).
- Changing provider or precision inside a parity group writes into the same
  generation; outside it, the engine must either fall back to a variant in the
  group (ADR-0025 item 1) or request a new recipe explicitly (R40). This closes
  audit A5 together with SPEC-0005.

### 5.5 Crash consistency and recovery on open

0. (v0.37, R82) Before anything else: with `seeky.db.new` and the damage marker,
   finish the committed rebuild when `seeky.db` is absent or still has the
   identity in the marker, or report `Corrupt { Database }` when the finish
   fails. Otherwise delete `seeky.db.new` only. Delete `seeky.db.new` without the
   marker, and `seeky.db.new.tmp` with its side files; never use them. A file
   that cannot be looked up or read fails the open, and nothing is deleted.
1. Open SQLite; check `user_version` and fingerprint (R2, R6). A pre-release
   store below v11 is quarantined and recreated at v11 (ADR-0066 decision 1);
   v11+ runs the forward steps (R3). A SQLite corruption code →
   `Corrupt { Database }` (R18). No full `integrity_check` on open. A
   verified clean-shutdown stamp (R60) skips `PRAGMA quick_check(1)`; a
   missing stamp or a non-empty WAL runs it, or leaves it to R61 when the
   caller defers the checks, the schema is current, v14, or v15 (R63, R80), the file length matches its
   header, and no damage marker exists. (v0.37, R82) An open that fails on
   damage, also on a page that cannot be read, leaves the marker. A newer schema
   version that can be read is reported as newer, also when pages are damaged.
2. For each live generation's instances: verify presence, recorded sizes and
   checksums (external only; the checksums are left to R61 when the caller
   defers the checks) and `applied_through ≤ commit_seq`; mark failures
   `invalid` (R19).
3. Replay outbox entries above each external instance's `applied_through`
   (R17), then prune. Steps 3 and 4 wait for a deferred page check (R61).
4. Finish interrupted GC (R37). Delete `index/gen-*` directories that no
   generation row references and `index/components/*` directories that no
   instance row references (only names matching the patterns, only inside
   `index/`).
5. Publish snapshots. The engine schedules rebuilds of invalid instances and
   resumes `building` generations (R38).

`synchronous=NORMAL` (as built) means a power loss can roll back the last
committed transactions; the store stays consistent and durable jobs replay
(SPEC-0007). See §7 Q14.

### 5.6 Disk

- `storage_report()` sums file sizes under the data directory by component
  and SQLite page counts per table (`dbstat` when compiled in, otherwise file
  totals only, reported as such).
- Build estimate: `units × bytes_per_unit(encoding, dimension)` for each new
  vector instance + lexical/filename estimate from the current instance sizes
  when they are not shared + 10 % slack. The estimate formula is provisional
  and checked against measured R4 numbers in the WP-3.7 report.
- `DiskSpace` is a trait so tests inject free-space values; the production
  implementation queries the volume of the data directory.

### 5.7 Privacy

- `tracing` spans: `store.open`, `store.migrate`, `store.write_batch`,
  `store.read`, `store.hydrate`, `store.gc`, `generation.begin`,
  `generation.promote`, `index.<kind>.search`. Fields: IDs, counts, sizes,
  `commit_seq`, durations, backend name, error kind.
- `rusqlite` errors are converted to their extended result code; SQL text,
  bound parameters, and paths are never placed in an error (R13).
- `GENERATION.json`, `generation_status()`, and `storage_report()` contain no
  path, file name, or content.

## 6. Acceptance

### 6.1 Tests

Written first, hardware-free unless marked; fixtures are synthetic and live in
`crates/seeky-store/tests/fixtures/` (including the frozen PoC DDL as SQL).
Crash tests run a child process (the test binary re-invoked with an
environment variable selecting a fail point) and kill it; they are integration
tests in `crates/seeky-store/tests/` and say so in their doc comment.

| Test | Layer | Requirements |
|---|---|---|
| `store_writes_only_under_data_dir`, `db_records_relative_locations_only`, `gc_refuses_paths_outside_index_dir` | unit / fault | R1, R37 |
| `empty_db_gets_latest_schema`, `current_db_open_runs_no_ddl` | unit | R2 |
| `current_db_open_runs_no_ddl`, `older_known_schema_is_recreated_cleanly_at_open` | unit | R3 (v0.11 has no forward step) |
| `pre_release_schema_quarantines_and_recreates_at_v11`, `pre_release_poc_fingerprint_is_quarantined` | integration | R2, R6 (v0.11; R4/R5 retired) |
| `newer_schema_is_refused_without_writes`, `unknown_schema_is_refused_without_writes` | unit | R6 |
| `reader_connections_reject_writes` | unit | R7 |
| `writer_batches_respect_unit_and_time_bounds`, `committed_write_visible_to_next_snapshot` | unit | R8 |
| `search_completes_while_writer_txn_is_open` | integration | R9 |
| `writer_api_takes_prepared_data_only` + inspection | unit | R10 |
| `snapshot_pins_one_committed_state`, `hydration_drops_units_deleted_after_index_read` | unit | R11 |
| `malformed_rows_yield_typed_errors`, `corrupt_index_bytes_never_panic` (proptest) | unit / property | R12 |
| `store_errors_contain_no_sentinels`, `store_spans_contain_no_sentinels` | unit | R13 |
| `storage_report_sums_components` | unit | R14 |
| `disk_full_rolls_back_and_pauses_writer`, `search_works_while_writer_paused`, `a_refusal_from_before_the_resume_pauses_nothing` | fault / integration | R15 |
| `kill_during_commit_is_atomic` | crash | R16 |
| `external_apply_follows_sqlite_commit`, `commit_with_a_long_outbox_is_never_half_applied`, `outbox_replay_after_kill_converges`, `replay_is_idempotent` | unit / crash / property | R17 (with a fake external backend in tests) |
| `corrupt_db_is_reported_and_untouched`, `an_index_without_the_marker_is_not_rebuilt`, `a_file_that_is_not_a_database_is_rebuilt_empty`, `a_rebuild_changes_nothing_outside_the_data_folder` | fault / integration | R18 |
| `missing_instance_is_marked_invalid`, `instance_ahead_of_db_is_invalid`, `checksum_mismatch_is_invalid`, `lexical_serves_while_vector_instance_rebuilds` | fault / integration | R19 |
| inspection + `cargo tree` check | inspection | R20 |
| `backend_conformance::*` (sorted, bounded, finite, deterministic, tie order, deleted units absent, snapshot isolation), `results_sorted_bounded_finite_deterministic` | unit / property, instantiated per backend | R21 |
| `pushdown_returns_top_k_of_allowed_units`, `non_pushdown_backend_reports_post` | unit | R22 |
| `golden_lexical`, `golden_hybrid_cpu` (`hw-tests`), unchanged snapshot | integration | R23, R30 |
| `vector_index_accepts_any_recorded_dimension`, `wrong_length_vector_is_rejected`, `non_finite_vector_is_rejected` | property / unit | R24 |
| `text_channel_always_exists`, `visual_units_empty_without_image_channel` | unit | R25 |
| `one_active_and_one_building_per_channel`, `non_text_generation_rejects_lexical_component` | unit | R26 |
| `vector_hits_never_mix_modalities` | unit | R27 |
| `text_query_opens_no_image_instance` | unit | R28 |
| `rebuilding_text_channel_leaves_visual_channel_untouched` (+ converse) | integration | R29 |
| `recipe_change_creates_new_generation`, `generation_recipe_is_immutable`, `space_key_ignores_build_only_elements` | unit / property | R31 |
| `foreign_space_vector_is_rejected`, `cache_lookup_is_scoped_by_space` | unit | R32 |
| `query_in_foreign_space_is_typed_error`, `lexical_results_survive_space_mismatch` | unit / integration | R33 |
| `active_serves_during_build`, `changes_during_build_reach_both_generations` | integration | R34 |
| `promotion_refused_until_caught_up`, `a_build_that_another_thread_ended_serves_the_recipe`, `promotion_refused_below_active_coverage`, `readers_never_observe_mixed_generations` | unit / concurrency | R35 |
| `search_continues_through_model_swap` | integration (`seeky-engine`, fake `Embedder`) | R36 |
| `gc_waits_for_snapshot_release`, `gc_resumes_after_kill`, `gc_keeps_shared_and_retained_components` | unit / crash | R37 |
| `build_resumes_after_restart_without_reembedding`, `new_request_abandons_building_generation` | integration / unit | R38 |
| `build_refused_when_disk_insufficient`, `build_pauses_on_low_disk` | unit | R39 |
| `generation_status_has_no_paths`, `provider_change_in_parity_group_keeps_generation` | unit | R40 |
| `ocr_step_adds_tables_and_leaves_existing_rows_unchanged` (v3 fixture → v4, row counts and file hashes of untouched tables compared), `v5_binary_refuses_a_v6_store` (R6 `SchemaTooNew` one step past the latest version, database file hash unchanged) | integration / unit | R2, R3, R6 (v0.4 step 4) |
| `file_coverage_round_trips_and_segment_merges`, `v5_binary_refuses_a_v6_store` | integration / unit | R2, R3, R6 (v0.7 step 6) |
| `hot_queries_use_covering_indexes_not_full_table_scans` | integration | R3 (v0.8 step 7) |
| `ready_window_index_exists_on_new_and_upgraded_stores` | integration | R2, R3 (v0.9 step 9; SPEC-0007-R48) |
| `schema_upgrade_adds_cache_orphans_and_embed_key_index` | integration | R2, R3 (v0.10 step 10; SPEC-0007-R51) |
| *(the v8 OCR-backfill repair test is retired with the v11 reset; SPEC-0007-R47 retired)* | — | R2, R3 |
| `f16_codec_round_trips_unit_vectors_and_rejects_non_finite` | unit + property | R41 |
| `embedding_cache_is_rowid_table_without_overflow_for_384d_f16` | unit | R41 |
| `zstd_passage_codec_round_trips_and_rejects_corrupt_or_bomb_blobs` | unit + property | R42 |
| `contentless_delete_fts5_deletes_rebuilds_and_scores_custom_bm25` | integration | R23, R42 |
| `document_preview_reconstructs_overlapping_passages_without_file_contents` | unit + property | R42 |
| `flat_int8_mmap_conformance::*` | unit / property | R21, R22, R24, R43 |
| `flat_int8_mmap_rescore_matches_exact_f32_top_k`, `flat_int8_mmap_per_vector_scale_survives_outlier_appends` | unit + property | R43 |
| `flat_int8_mmap_compaction_reclaims_tombstones_while_readers_pinned`, `flat_int8_mmap_outbox_replay_converges_after_kill`, `flat_int8_mmap_corrupt_files_trigger_rebuild_from_cache`, `flat_int8_mmap_corrupt_bytes_never_panic` | concurrency / crash / property | R12, R16, R17, R19, R43 |
| `fts5vocab_reports_exact_term_document_frequencies` | unit | R44 |
| `high_df_cache_refreshes_on_corpus_growth_and_generation_switch` | integration | R44 |
| `store_open_loads_a_valid_high_df_memo_without_a_vocabulary_scan` | integration | R44 (v0.19) |
| `cold_high_df_warm_runs_on_the_writer_and_publishes` | integration | R44 (v0.19) |
| `stale_or_corrupt_memo_starts_empty_and_warms` | integration | R44 (v0.19) |
| `high_df_memo_of_a_retired_instance_is_deleted` | integration | R44 (v0.19) |
| `an_old_memo_is_replaced` | unit | R44 (v0.26) |
| `a_memo_of_other_rules_is_rebuilt` | unit | R44 (v0.27) |
| `nfd_filename_matches_nfc_query_and_preserves_os_path` | integration | R45 |
| `filename_match_folds_unicode_case_and_diacritics` | integration | R45 |
| `custom_bm25_matches_uppercase_diacritics_and_nfd_text` | unit + property | R45 |
| `nfd_ocr_passage_normalizes_to_nfc_before_commit` | integration (`seeky-engine`) | R45 |
| `collect_garbage_deletes_cached_mmap_generation_on_windows` | integration (`crates/seeky-store/tests/flat_mmap.rs`) | R46 (v0.13) |
| `flat_int8_mmap_tiered_compaction_bounds_write_amplification` | unit | R47 (v0.13) |
| `flat_int8_mmap_honors_manifest_probe_config` | unit | R49 (v0.13) |
| `incremental_vacuum_reclaims_freelist_without_redundant_statements` | integration (`crates/seeky-store/tests/compact_storage.rs`) | R50 (v0.13) |
| `remove_root_rearms_idle_vacuum_until_freelist_empty` | unit (`seeky-engine` scheduler, fake store) | R51 (v0.13) |
| `storage_report_total_bytes_does_not_double_count_embedding_cache`, `storage_report_categories_sum_to_the_total` | unit | R52 (v0.13) |
| `pre_v11_store_recreates_cleanly_without_quarantine_or_stale_index_dir` | integration | R53 (v0.13) |
| `overwrite_vector_entry_and_aborted_cache_record_orphans` | integration | R54 (v0.13) |
| `chunk_contexts_matches_ocr_partial_status_without_correlated_subqueries` | unit | R55 (v0.13) |
| `chunk_contexts_batch_statement_count` | microbenchmark (`#[ignore]`, release) | R55 (v0.13) |
| `filename_substring_mode_keeps_the_as_built_order`, `filename_scorer_ranks_higher_term_coverage_above_newer_partial_match`, `filename_scorer_numeric_terms_match_whole_tokens_only`, `filename_scorer_ignores_root_and_user_path_components`, `filename_scorer_folds_latin_diacritics_and_handles_punctuation`, `filename_scorer_preserves_as_built_tiebreak_for_equal_scores`, `filename_scorer_keeps_non_latin_names_unfolded`, `filename_scorer_monotonic_in_matched_idf_mass`, `filename_scorer_handles_hostile_and_empty_queries_without_panic`, `filename_scorer_keeps_single_digit_terms_as_whole_tokens`, `filename_scorer_keeps_single_letter_terms` | integration / unit / property (`seeky-store`) | R57 (v0.15, ADR-0083; v0.16, ADR-0086) |
| `schema_v12_migrates_cleanly_to_v13_and_is_idempotent`, `file_commit_persists_lossy_replacements_count`, `encoding_backfill_reenqueues_only_text_files_with_replacement_chars_once`, `upgraded_engine_repairs_previously_corrupted_latin1_tex_file_for_search` | integration (`seeky-store`, `seeky-engine`) | R58 (v0.17, ADR-0087) |
| `idle_stamp_survives_a_kill_and_skips_quick_check`, `dirty_write_after_idle_stamp_runs_quick_check` | integration (`crates/seeky-store/tests/startup.rs`) | R60 (v0.20, ADR-0095) |
| `open_does_not_scan_the_embedding_cache`, `stale_space_is_still_swept` | unit (`crates/seeky-store/src/generations.rs`) | R62 (v0.21, ADR-0096) |
| `page_check_skips_the_fts_integrity_method` | unit (`crates/seeky-store/src/page_check.rs`) | R61 (v0.21, ADR-0096) |
| `only_unreadable_pages_count_as_damage` | unit (`crates/seeky-store/src/checks.rs`) | R61 (v0.21, ADR-0096) |
| `an_unreadable_page_leaves_the_marker` | unit (`crates/seeky-store/src/checks.rs`) | R61, R65 (v0.22, ADR-0097) |
| `deferred_open_checks_the_pages_later`, `cancelled_checks_leave_no_stamp`, `full_disk_during_recovery_still_gives_the_signal` | integration (`crates/seeky-store/tests/deferred_checks.rs`) | R60, R61 (v0.21, ADR-0096) |
| `high_df_memo_waits_for_the_page_check`, `a_shortened_file_is_checked_at_once` | integration (`crates/seeky-store/tests/deferred_checks.rs`) | R61 (v0.21, ADR-0096) |
| `a_running_check_is_interrupted` | unit | R61 (v0.21, ADR-0096) |
| `background_page_damage_reports_corrupt`, `marker_is_removed_when_the_pages_pass`, `migration_after_a_kill_checks_pages_first`, `recovery_waits_for_the_page_check` | integration (`crates/seeky-store/tests/deferred_checks.rs`) | R18, R61 (v0.21, ADR-0096) |
| `fts_damage_is_found_and_rebuilt_in_the_background`, `an_instance_left_invalid_is_rebuilt` | integration (`crates/seeky-store/tests/deferred_checks.rs`) | R19, R61 (v0.21, ADR-0096) |
| `damaged_segment_is_invalidated_in_the_background`, `segments_are_not_merged_before_their_checksums_pass`, `stale_generation_file_is_not_damage`, `outbox_replay_waits_for_the_page_check` | integration (`crates/seeky-store/tests/flat_mmap.rs`) | R17, R19, R61 (v0.21, ADR-0096) |
| `stamp_tick_waits_for_drained_lanes_and_no_query`, `stamp_due_is_first_tick_then_one_per_interval` | unit (`seeky-engine` scheduler) | R60 (v0.20, ADR-0095) |
| `v14_store_upgrades_without_blocking_open`, `v14_store_is_upgraded_after_the_deferred_page_check`, `failed_upgrade_opens_at_v14_and_is_tried_again`, `v14_store_without_a_model_has_a_coverage` | integration (`crates/seeky-store/tests/status_rows.rs`) | R63 (v0.22, ADR-0097) |
| `schema_v14_migrates_to_v15_and_is_idempotent`, `failed_v15_step_leaves_the_v14_store_unchanged` | unit (`crates/seeky-store/src/schema.rs`) | R63 (v0.22, ADR-0097) |
| `the_dates_of_a_replaced_text_leave_with_it` (`crates/seeky-store/tests/ocr_provenance.rs`), `the_dates_of_a_scan_are_those_of_every_page`, `a_terminal_outcome_keeps_the_dates_of_the_stored_pages` (`seeky-engine`) | integration / unit | R56 (v0.34) |
| `old_dates_of_scans_are_repaired_once`, `the_repair_of_dates_leaves_a_file_committed_meanwhile` (`crates/seeky-store/tests/ocr_provenance.rs`), `a_start_repairs_the_dates_of_a_scan` (`seeky-engine`) | integration | R56 (v0.34, the repair of old dates) |
| `an_unreadable_passage_does_not_repeat_the_repair` (`crates/seeky-store/tests/ocr_provenance.rs`) | integration | R56 (v0.34) |
| `a_page_recognized_again_keeps_its_place`, `a_new_first_page_makes_only_the_first_passages_again` | integration | R72 (v0.34) |
| `schema_16_adds_the_version_of_a_page_and_is_idempotent`, `failed_v16_step_leaves_the_v15_store_unchanged` | unit (`crates/seeky-store/src/schema.rs`) | R80 (v0.34, ADR-0117) |
| `a_v15_store_is_upgraded_by_the_open_after_a_clean_stop`, `a_v15_store_is_upgraded_after_the_deferred_page_check`, `a_failed_upgrade_to_16_is_tried_again` | integration (`crates/seeky-store/tests/status_rows.rs`) | R80 (v0.34, ADR-0117) |
| `no_ocr_runs_before_schema_16` | integration (`crates/seeky-engine/tests/ocr_integration.rs`) | R80 (v0.34, ADR-0117) |
| `file_semantic_matches_a_full_recount` | property (`crates/seeky-store/src/status_rows/tests.rs`) | R64 (v0.22, ADR-0097) |
| `status_steps_do_not_grow_with_passages`, `counts_come_from_the_stored_totals`, `job_counts_read_no_job_row`, `rows_of_other_rules_are_counted_again` | unit (`crates/seeky-store/src/status_rows/tests.rs`) | R64 (v0.22, ADR-0097) |
| `interrupted_backfill_resumes`, `counting_does_not_hold_back_commands`, `a_new_generation_is_counted`, `rows_written_while_counting_are_exact`, `a_failed_counting_step_fails_no_command`, `totals_are_exact_after_the_open_collects`, `totals_are_exact_after_dead_rows_are_pruned`, `a_lost_transaction_fails_its_whole_batch`, `damage_found_by_the_count_is_checked_by_the_next_open` | integration (`crates/seeky-store/tests/status_rows.rs`) | R64, R65 (v0.22, ADR-0097) |
| `large_delete_commits_without_merging` | unit | R66 |
| `many_small_deletes_in_one_transaction_do_not_merge` | unit | R66 |
| `merge_setting_is_restored_after_each_transaction` | unit | R66 |
| `failed_command_restores_the_merge_setting` | unit | R66 |
| `insert_after_a_large_delete_still_merges` | unit | R66 |
| `merge_steps_are_bounded_and_finish` | unit | R67 |
| `merge_step_changes_no_result_and_no_commit_seq` | integration | R67 |
| `merge_waits_for_the_store_checks` | integration | R67 |
| `shutdown_stops_a_statement_that_never_ends` | integration | R68 |
| `stopped_batch_loses_no_committed_data` | integration | R68 |
| `user_writes_survive_a_stopped_batch` | integration | R68 |
| `short_batch_is_finished_not_stopped` | integration | R68 |
| `shutdown_returns_when_the_writer_does_not_end` | integration | R68 |
| `exit_commands_are_applied_in_order` | integration | R68 |
| `stop_during_a_savepoint_flush_commits_nothing` | unit | R68 |
| `queued_search_history_is_kept_at_an_exit` | unit | R68 |
| `shutdown_does_not_block_on_a_full_queue` | integration | R68 |
| `shutdown_with_a_held_reader_is_bounded` | integration | R68 |
| `stopped_folder_removal_is_recorded` | integration | R69 |
| `recorded_removal_hides_the_folder` | integration | R69 |
| `recorded_removal_leaves_no_job` | integration | R69 |
| `recorded_removal_is_finished_in_steps` | integration | R69 |
| `adding_the_folder_again_cancels_its_removal` | integration | R69 |
| `folder_added_again_finishes_its_partial_files` | integration | R69 |
| `exclusions_survive_a_restart`, `unreadable_exclusions_are_an_error_not_an_empty_list`, `an_index_without_exclusions_opens_unchanged`, `a_folder_added_again_has_no_exclusions` | integration | R70 |
| `two_scans_with_different_text_are_two_results`, `the_empty_text_is_no_identity`, `an_older_index_gets_the_identity_of_its_scans_once`, `a_new_date_keeps_the_identity_of_a_scan`, `equal_recognized_text_of_files_of_different_size_is_not_one_identity`, `a_document_in_parts_has_the_identity_of_all_its_passages` | integration / unit | R71 |
| `a_file_without_text_is_in_the_table_of_names`, `recognizing_page_one_again_keeps_the_name`, `a_page_recognized_again_keeps_its_place`, `a_new_first_page_makes_only_the_first_passages_again`, `the_table_of_names_answers_for_words_folders_and_copies` | integration / unit | R72 |
| `a_name_gives_its_counts_per_word`, `a_folder_counts_once_for_each_word`, `a_file_without_text_gives_the_counts_of_its_name` | unit / integration | R75 (v0.30) |
| `evidence_of_the_whole_file_counts_every_passage`, `the_evidence_of_the_candidates_needs_no_second_search`, `a_later_read_of_the_evidence_takes_the_files_as_they_are` | unit / integration | R76 (v0.31) |
| `names_after_a_commit_equal_a_full_reload`, `a_vector_commit_does_not_reload_names`, `an_older_snapshot_does_not_see_newer_names`, `the_small_part_is_joined_at_its_limit`, `the_extension_list_after_a_commit_equals_the_query` | property / integration / unit | R77 (v0.33) |
| `a_cancelled_search_leaves_sqlite_within_the_budget`, `a_cancelled_scan_stops_at_the_next_block`, `an_interrupted_search_is_cancelled_not_degraded`, `a_connection_that_was_stopped_serves_the_next_search` | integration / unit | R78 (v0.33) |
| `a_new_snapshot_takes_over_the_segments_it_has`, `a_rebuilt_component_takes_over_no_segment`, `a_retired_segment_is_let_go_before_the_sweep` | unit / integration | R79 (v0.33) |
| `an_open_that_fails_on_damage_leaves_the_marker`, `a_page_that_cannot_be_read_is_reported_as_damage`, `other_open_failures_leave_no_marker`, `a_damaged_index_of_a_newer_seeky_is_reported_as_newer`, `folders_and_settings_are_read_from_a_damaged_database`, `folders_are_read_from_a_damaged_index_of_an_older_schema`, `a_folder_that_is_only_in_the_wal_is_read`, `reading_changes_neither_the_database_nor_its_wal`, `a_damaged_folder_table_is_refused_although_its_index_answers`, `a_folder_whose_id_does_not_match_its_path_is_refused`, `an_unreadable_settings_table_keeps_nothing`, `a_recorded_removal_does_not_come_back`, `a_damaged_store_meta_keeps_nothing` | integration / unit | R82 (v0.37), wave 1, store |
| `damaged_settings_fail_the_open_and_leave_the_marker`, `a_damaged_folder_list_fails_the_open_and_leaves_the_marker`, `a_failed_open_leaves_no_file_of_the_index_open`, `a_setting_that_is_not_utf8_fails_the_open_as_damage` | integration | R82 (v0.37), wave 1, engine |
| `a_rebuild_keeps_folders_exclusions_and_settings`, `a_rebuild_copies_no_history`, `a_rebuild_leaves_no_file_of_the_old_index`, `a_rebuild_changes_nothing_outside_the_data_folder`, `the_new_database_is_one_complete_file_before_the_commit`, `a_full_disk_before_the_commit_changes_nothing`, `a_stop_after_any_step_leaves_the_old_index_or_the_new_one`, `the_old_wal_never_meets_the_new_database`, `a_new_database_without_the_marker_is_deleted_and_not_used`, `an_index_without_the_marker_is_not_rebuilt`, `a_finish_that_fails_is_reported_as_damage_and_can_be_repeated`, `a_committed_file_never_replaces_a_database_made_after_it`, `a_later_damage_report_keeps_what_the_marker_holds`, `readable_folders_are_kept_although_an_empty_start_was_accepted`, `a_leftover_temporary_database_goes_with_its_side_files`, `a_quarantine_folder_of_an_older_version_is_deleted`, `text_that_is_not_utf8_keeps_nothing`, `an_exclusion_list_that_is_not_utf8_stays_unreadable`, `a_committed_file_that_went_bad_is_not_used_while_the_old_one_exists`, `a_folder_that_cannot_be_synced_stops_the_rebuild_before_the_commit` | integration / unit | R82 (v0.37), wave 2, store |
| `a_marker_that_cannot_be_looked_up_deletes_nothing`, `a_value_that_cannot_be_read_is_damage` | unit | R82 (v0.37), wave 2, store |
| `a_rebuild_is_refused_while_another_process_holds_the_index`, `a_rebuild_is_refused_when_promised_folders_cannot_be_read`, `a_rebuilt_index_finds_the_files_again`, `excluded_files_stay_out_after_a_rebuild`, `a_paused_index_stays_paused_after_a_rebuild`, `the_rebuild_logs_counts_and_no_names`, `an_unreadable_exclusion_list_stays_blocked_after_a_rebuild` | integration | R82 (v0.37), wave 2, engine |
| `a_file_held_by_another_program_stops_the_rebuild_before_the_commit`, `a_file_held_for_a_moment_does_not_stop_the_rebuild` | integration, Windows only | R82 (v0.37) |
| `a_read_does_not_wait_for_an_index_outside_sqlite`, `a_submission_resolves_after_the_index_outside_sqlite`, `a_commit_is_published_after_an_apply_that_may_rebuild_the_index`, `the_word_sets_are_refreshed_before_a_commit_is_published`, `a_number_used_again_does_not_pass_the_filter_of_another_file`, `a_job_is_in_flight_until_its_commit_resolves` | unit | R83 (v0.38) |

Concurrency tests synchronize with barriers and channels, never sleeps
(AGENTS.md §6 Tests). Unit tests never assert ranking quality.

### 6.2 Benchmark gates

Budgets are provisional until the "Locked budgets v1" ADR (WP-1.7); until
then the gate is "no regression outside the CI versus the B0 report".

| Gate | Dataset/split | Tier | Threshold | Baseline report |
|---|---|---|---|---|
| S1, S2 (WP-2.4/2.5: store v2 + traits) | `sdc-s` | T1 CPU-only | no regression vs B0 outside CI; then the locked budget | B0 (WP-1.7) |
| I1 (writer batching) | `sdc-s` | T1 CPU-only | ≤ 2 s p95 | B0 |
| S5 during a generation rebuild (WP-3.7) | `sdc-s` | T1 CPU-only | ≤ 1.5 | B1/B2 |
| R3 peak RSS during a model swap (two embedders resident) | `sdc-m` | T1 CPU-only | ≤ 1.75 GB (ADR-0064) | B2 |
| R4 disk per 1M passages, steady state; transient peak during rebuild reported | `sdc-m` | T1 | ≤ 2.5 GB steady state | WP-2.9 report |
| R5 cold start to Instant-capable, including schema check and recovery steps | `sdc-s` | T1 | ≤ 1.5 s | B0 |
| R7 status read while the store is written (v0.22, ADR-0097) | synthetic store, 4.6M passages, 133,000 files | T1 CPU-only | p95 ≤ 50 ms | [large-index baseline](../benchmarks/results/2026-12-23-large-index-baseline/report.md) |
| V4 (only when a visual channel exists) | `sdc-s` visual slice | T1 CPU-only | S2 still met | Phase 10 |

The WP-2.4 PR also reports the PoC → v2 migration duration on an `sdc-s`-sized
PoC database (no budget; §7 Q11).

### 6.3 Inspection

- `seeky-core` depends only on `serde` and `thiserror`; `seeky-search` has no
  `rusqlite` dependency and no SQL; `seeky-store` depends on neither
  `seeky-infer` nor `seeky-extract` (SPEC-0001 §4.4).
- No dimension, model ID, tensor name, or path constant in `seeky-store`,
  `seeky-search`, or `seeky-core` (P8).
- No code path starts a generation from hardware detection, provider change
  within a parity group, or a governor mode change (ADR-0025, SPEC-0007-R7).
- Exactly one place constructs the write connection.
- No `unwrap`/`expect` on database or index I/O paths.

## 7. Risks and open questions

| # | Question or risk | Proposed default in this draft | Who decides / when | Blocking acceptance? |
|---|---|---|---|---|
| Q1 | PoC vectors on migration: drop them (R5) or import them into a `poc-legacy` generation when every vector has one length? Import cannot rule out the mixed-backend problem (A5). | Drop; re-embed in the background; lexical search works immediately | **Decided at H7 (2026-11-27): drop** (R5) | Resolved |
| Q2 | Promotion rule "coverage ≥ active per component" refines indexing.md §3 "full coverage" so the first model after a lexical-only start activates progressively (ADR-0018). Accept the refinement, or require full coverage always and treat the lexical-only case as a special in-place attach? | Coverage ≥ active (§5.3) | **Decided at H7: coverage ≥ active**, over the same `commit_seq` and only with a parity group (R35, §5.3) | Resolved |
| Q3 | Physical sharing of instances across generations by build key, with `GENERATION.json` references (§4.1), versus strictly separate `gen-<id>/` contents per generation (overview §5). Sharing avoids rebuilding FTS5 on every model swap. | Share | **Decided at H7: share**, content-addressed under `index/components/<build-key>/` so GC is a per-instance reference count (§4.1) | Resolved |
| Q4 | Doc conflict: overview §5 and indexing.md §2.6 key the embedding cache by "(unit hash, generation)", while indexing.md §3, ADR-0023 decision 1.2, and the glossary require reuse across generations of one space. This draft keys by `(space_key, embed_key)`. | Correct overview §5 and indexing.md §2.6 in a docs commit | Default accepted at H7; fixed with this acceptance | Resolved |
| Q5 | Default `store.disk.min_free_bytes` and the build-estimate formula. | Provisional 1 GiB or 5 % of the volume, whichever is smaller; measured in WP-3.7 | Maintainer; WP-3.7 report | Default accepted at H7 |
| Q6 | Keep embedding-cache entries of a retired space for a while (fast rollback) or delete at GC (disk, R4)? | Delete at GC unless `retained` | Maintainer, WP-3.7 | Default accepted at H7 |
| Q7 | Chunking depends on the embedding model's tokenizer (indexing.md §2.4). A lexical-only generation has no model tokenizer, so the first model may change the chunking key and force a full re-chunk and lexical rebuild. | Raise with SPEC-0008 / WP-2.10 (a model-independent chunking key would avoid it) | SPEC-0008 author | Default accepted at H7 |
| Q8 | Full document text (`file_contents`) doubles passage text on disk; compression would need a new dependency (ADR-0022 review). | **Resolved in v0.11:** `file_contents` is removed and passage text is zstd-compressed; the preview is reconstructed from passages (ADR-0066). | Maintainer; ADR-0066 | Resolved |
| Q9 | Public API for model selection, rebuild progress, and generation status (needed by WP-7.6 diagnostics) belongs to SPEC-0002 v2; WP-3.7 tests use the engine-internal generation manager. | Defer to SPEC-0002 v2 (WP-4.3) | Maintainer | Default accepted at H7 |
| Q10 | After a damaged database is replaced, are the folders lost? Keep a small roots sidecar (`roots.json`, paths only, local), read them from the damaged file, or ask the user to add them again? | (v0.37, ADR-0123) Read the folders, exclusions, and settings from the damaged file (R82); ask the user (SPEC-0014 flow) only when they cannot be read; no sidecar | Maintainer | Default accepted at H7; changed 2026-12-26 |
| Q11 | PoC → v2 migration time on a large PoC database (FTS5 rebuild) is unbudgeted and runs at open. | Report it in WP-2.4; show progress if > R5 | Maintainer | Default accepted at H7 |
| Q12 | The `jobs` and `models` tables are skeletons; SPEC-0007 and SPEC-0005 may change them through later migrations. | Accept skeletons | Spec authors | Default accepted at H7 |
| Q13 | Lexical analyzer changes (WP-3.9 language analyzers) create a new text generation because the lexical build key changes, even with the same model. | Accept; vectors are shared by build key, so only the lexical instance is rebuilt | Maintainer | Default accepted at H7 |
| Q14 | `synchronous=NORMAL` (as built) versus `FULL`: NORMAL may lose the last transactions on power loss (never corrupts). | Keep NORMAL; durable jobs replay | Maintainer; WP-8.2 crash tests | Default accepted at H7 |
| R-a | Two embedders resident during a model swap (old for queries, new for indexing) may exceed R3 on `sdc-m`. | Measure in WP-3.7; the governor's memory ceiling (SPEC-0007) may serialize | WP-3.7 | No |
| R-b | External backends (Tantivy, USearch) chosen by WP-2.7/2.9 must implement `applied_through` and idempotent replay; a backend that cannot is ineligible. | Add to the bake-off eligibility checklist | WP-2.7, WP-2.9 owners | No |

Document conflicts found while drafting, all resolved at acceptance (v0.2) by
correcting overview §5, indexing.md §2.6 and §3, inference-and-models §6, and
the glossary to this spec:
Q4 (cache key); indexing.md §3 and inference-and-models §6 list embedding
precision in the recipe, while ADR-0019 decision 7 lets parity-passing
variants share a generation — this draft follows the ADR (`parity_group`,
§4.3); overview §5's per-generation directories versus sharing (Q3); the
generation recipe in the glossary and indexing.md §3 omits lexical, filename,
and vector backend choices even though the text generation owns those indexes
(this draft adds build keys, §4.3); "full coverage" promotion versus ADR-0018
progressive activation (Q2).

## 8. Changelog

| Version | Date | Change |
|---|---|---|
| 0.38 | 2026-12-27 | Adds R83, open: a commit is published before it is applied to the vector files, so that no read and no search waits for them, and a search that is limited to some files goes by the file that SQLite names; amends §5.1 (plan `2026-12-27-economical-and-full-speed-modes`, step S4.8). Until its step a read waits as before. Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation) |
| 0.37 | 2026-12-27 | Adds R82, open: every open that fails on damage leaves the marker, what can be kept is read from the damaged database, the rebuild and its one commit point, and what an open does with `seeky.db.new`. Amends R18 (the rebuild replaces `quarantine_and_recreate`), Q10 (the folders are read from the damaged file), §4.1, §4.5, and §5.5 (plan `2026-12-26-rebuild-damaged-index`, step S1.1, [ADR-0123](../adr/0123-a-damaged-index-is-rebuilt-on-request.md)). Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation) |
| 0.36 | 2026-12-27 | `main` and the plan `2026-12-25-search-ranking` are joined. Both had versions 0.27 and 0.34, and R72 with the same order of the pages. R56: the repair of dates that numbers passages again also updates the table of names (R72) and the identity of the text (R71) |
| 0.35 | 2026-12-26 | R45: the words of quotes, `+`, `-`, `AND`, and `OR` are searched in both spellings too, as those of a plain query are (plan `2026-12-25-search-ranking`, step S10.1, finding B37). |
| 0.34 | 2026-12-26 | R81: data files are complete without vectors, and the vectors that exist leave in the background. R35: the gate of a promotion does not count them (plan `2026-12-25-search-ranking`, step S8.4, [ADR-0116](../adr/0116-data-files-are-found-by-their-words.md)). |
| 0.33 | 2026-12-26 | **Speed of a search (plan `2026-12-25-search-ranking`, step S6.1).** Adds R77 (the table of names and the list of extensions follow a commit by its difference), R78 (a cancelled search leaves SQLite and the vector scan), and R79 (a new snapshot takes over the mapped segments that it still has). Amends R10, R46, R57, R73, and §4.5: what they say today holds until the step that each names. |
| 0.32 | 2026-12-26 | R30: the lists are the sources of the candidates, and the score of SPEC-0010-R85 orders them. R72: `NameHit` has no `every_word`, because the score counts the words itself (step S4.11) |
| 0.31 | 2026-12-26 | R76: the evidence that a search keeps is memory only (SPEC-0002-R31). The passages of a file come from the reader that the caller gives, which can be a later read. Adds the test `a_later_read_of_the_evidence_takes_the_files_as_they_are` |
| 0.30 | 2026-12-26 | **One relevance score ([ADR-0110](../adr/0110-one-relevance-score.md), plan `2026-12-25-search-ranking`, step S4.1).** Adds R75 (the counts of the names and folders for each word) and R76 (the counts of the passages and of the whole file). Amends R30 (no fusion from step S4.11), R57 (names with a code first), and R72. |
| 0.29 | 2026-12-26 | **The words of a query are read once ([ADR-0109](../adr/0109-the-words-of-a-query-are-read-once.md), plan `2026-12-25-search-ranking`, step S3.1).** Adds R73 (the full text is scored by concept, by one function inside FTS5) and R74 (it says which words it searched by their start), `Open` until their steps. R44, R45, and R57 say what they become: one list of function words, no second BM25 in Rust, and names that match whole words and their forms. R45, R57, R73, and R74 hold since the full text and the names search by concept (step S3.8). No schema change. |
| 0.28 | 2026-12-26 | **Every file can be found ([ADR-0106](../adr/0106-every-file-can-be-found.md), plan `2026-12-25-search-ranking`, step S2.1).** Adds R71 (`files.content_hash` is the identity of the text that the index holds; a file without text has none; scans get theirs once, in the background) and R72 (the table of names holds every file; the passages of recognized pages are numbered in the order of the pages; a name says whether it holds every word), both `Open` until their steps. R57 reads the names of files without passages too. §4.4 names the file as a unit and the hit of the names. No schema change. |
| 0.27 | 2026-12-25 | **A derived set names its rules (ADR-0105, plan `2026-12-25-search-ranking`, step S1.1).** R44: the memo stores the version of the rules that made it, and a memo of other rules is not used and is made again in the background. A store of 0.7.9 or before makes it once. R23 and R30 speak of the current golden baseline. No schema change. |
| 0.34 | 2026-12-26 | **ADR-0117 accepted (plan `2026-12-26-changed-scans`, step S1.1).** Adds R80: schema v16, the version of the file from which a page was read. R61 and R63: its step, and the one to v15, run after the deferred page check and before the signal. `StorageEvent::PageVersionsReady` is new. Step S1.2: R56, the dates of a scan are replaced; adds R72, the page order of passages, taken from the plan `2026-12-25-search-ranking` without the rest of that requirement. Step S1.3: R80, no OCR runs before schema 16. Step S1.4: R56, the dates of recognized documents in an existing database are repaired once more (F118: a scan without a first passage gets one). Step S1.6: R56, a passage that cannot be read does not repeat the repair (F124) |
| 0.27 | 2026-12-26 | R15: a transaction that began before `resume_writes()` and is refused after it pauses nothing. Before, the pipeline could wait half an hour for room that it had (SPEC-0007-R33). It names `WritesPaused`, which later writes always got. R35: a build that another thread took into use first serves the request |
| 0.26 | 2026-12-25 | **ADR-0104 accepted (plan `2026-12-25-common-words-in-search`).** R44: the set holds the terms to drop and the short prefixes to search as whole words; its memo is `high_df_v2:<instance_id>`, and old `high_df_v1` rows are deleted. |
| 0.25 | 2026-12-23 | **Excluded subfolders of a root (ADR-0101, plan `2026-12-23-user-exclusions`).** Adds R70: the first use of `roots.exclusions`. No schema change. |
| 0.24 | 2026-12-23 | **What code leaves out is not missing (plan `2026-12-23-idle-gpu-memory-and-code-coverage`).** Amends R64: the sums of a complete file count the passages with a vector; rules version 2, so an existing store counts again in the background as this requirement says. |
| 0.23 | 2026-12-23 | **Bounded full-text merge and bounded exit (ADR-0098, ADR-0099, plan `2026-12-23-bounded-fts-merge`, step S0.1).** Adds R66 (a delete does not add to the merge allowance of FTS5), R67 (`MergeLexical` steps), R68 (`Store::shutdown_within` and the class of each write command), and R69 (a stopped folder removal is recorded, hidden, and finished later). R17 now says that `applied_through` never passes a commit whose outbox rows are only partly applied. No schema change. |
| 0.22 | 2026-12-23 | **Status rows kept by the writer (ADR-0097, plan `2026-12-22-large-index-responsiveness`, step S3.1).** Adds R63 (schema v15: `file_semantic`, `root_semantic`, `generations.counted_through`, `idx_jobs_backoff`; the upgrade does not hold back the open), R64 (the writer keeps one row per file and live generation, and coverage and counts read only those), and R65 (a store without complete rows is counted in the background and reports `counting`). After the review of the code (plan D9), R64 also says that a batch whose transaction SQLite gave up fails as a whole, and R65 that a counting step that finds damage, or a page that the disk cannot return, leaves the marker file of R61 instead of trying again. Amends R60, R61 and §5.5: a clean stop at v14 counts, and a store at v14 opens before its pages are checked and is migrated after the check (R63). |
| 0.21 | 2026-12-23 | **Deferred store checks (ADR-0096, plan `2026-12-22-large-index-responsiveness`, step S2.1).** Adds R61: the engine opens the store without the page check, the FTS5 integrity method, and the vector checksums, and runs them after the open; damaged index instances are rebuilt, damaged pages are reported and checked before the next open returns. The outbox replay, garbage collection and pruning wait for a deferred page check (R17, §5.5), and a component's files are those its own manifest names (R19). Adds R62: the cache sweep seeks distinct spaces. Amends R18, R19 and R60 to match; the clean-shutdown stamp now also means that no check is pending. No schema version change. |
| 0.20 | 2026-12-11 | **ADR-0095 accepted (plan `2026-12-11-startup-critical-path`, step S3.4).** Adds R60: the writer refreshes the clean-shutdown stamp after one `wal_checkpoint(TRUNCATE)` on an idle tick with both indexer lanes drained and no query/walk, at most once per 300,000 ms; `Store::open` skips `quick_check(1)` only for a stamp that matches the file and has an empty WAL, and still runs it after a crash or external edit. Also writes the stamp from a normal Tauri `Exit`/`ExitRequested`. §5.5 step 1 amended; §6.1 names the tests. No schema change. |
| 0.19 | 2026-12-11 | **ADR-0095 accepted (plan `2026-12-11-startup-critical-path`, step S2.4).** Amends R44: the high-DF set is published at open from a validated derived memo in `store_meta` (`high_df_v1:<instance_id>`, 20% band), a missing/stale memo is warmed asynchronously on the writer through `WriteCommand::WarmHighDf`, a collected instance's memo is deleted, and the open path never walks `fts5vocab`. Adds the four §6.1 integration tests. No schema version change; older builds ignore the memo keys. |
| 0.18 | 2026-12-09 | **ADR-0091 accepted (plan `2026-12-08-extractor-recipe-versions`, step S1.2).** Adds R59 (`Open`) and schema step 14: `files.extract_format`, `files.extract_version`, `roots.extract_recipes`, and `idx_files_extract_recipe`; NULL stamps mean recipe version 1; the stale query compares with `<` and is scoped to one root. R59 is `Implemented` (plan step S5.2). |
| 0.17 | 2026-12-08 | **ADR-0087 accepted (plan `2026-12-08-text-encoding-detection-and-backfill`, step S1.1).** Adds schema step 13 (`files.lossy_replacements INTEGER NOT NULL DEFAULT 0`, v12 → v13 forward migration) and R58 (`Open` until Wave 3; renumbered from plan draft R57 because R57 was already assigned to ADR-0083/ADR-0086) for persisting `lossy_replacements` on file commit and running the one-time async `encoding_backfill_v1` startup backfill. |
| 0.16 | 2026-12-08 | **Plan `2026-12-08-filename-digit-terms` step S1.2, ADR-0086 (`Proposed`; Decision 1 is adopted or reverted at S1.4).** R57 keeps a one-character query token in the `scored` mode when it is a single decimal digit; it matches only an equal whole token. Other one-character tokens stay dropped. Two new §6.1 tests. `substring` mode and `baseline_config` unchanged; no schema change. |
| 0.15 | 2026-12-07 | **ADR-0083 accepted (delegated, ADR-0029), plan `2026-12-07-search-relevance-funnel-bottlenecks` steps S1.2 / S4.1–S4.4 / S5.2.** Adds R57 (the `scored` `sql-filename` mode: token-boundary matching, IDF coverage over title and `rel_path`, snapshot-pinned folded table cache, as-built tie-break; `substring` unchanged and kept by `baseline_config`), status `Implemented` with §6.1 test names. R23 names the as-built matcher the `substring` mode and leaves the `scored` order to R57. Records R56, added with ADR-0081 without a changelog row. No schema change. (First drafted as v0.14 on the plan branch with a `poc` mode that kept SQLite's ASCII-only `lower()`; that freeze was reversed and the fold landed for every mode as v0.14 on `main`.) |
| 0.14 | 2026-12-07 | **Direct fix, maintainer-directed.** Amends R45: filename query terms and `files.title`/`files.path` are compared after the BM25 fold (NFC, Unicode lowercase, diacritics removed) in Rust, replacing SQLite's ASCII-only `lower()`, under which `PRESTAÇÃO` never matched `prestação`. The as-built candidate order and cap are unchanged. §6.1 names `filename_match_folds_unicode_case_and_diacritics`. No schema or public contract change. |
| 0.13 | 2026-12-06 | **Plan `2026-12-06-performance-auto-storage-and-bench-hardening` step S1.2 and Wave 5.** Adds R46 (the snapshot cache is invalidated before a segment sweep and before a generation directory is removed, so Windows mmap handles no longer pin retired files), R47 (size-tiered compaction bounded at 32 live segments, replacing the every-16-segments full rewrite), R48 (one pooled applier reader per instance), R49 (manifest `probe_multiplier` and `probe_floor`), R50 (one bounded vacuum statement per pass, checked against `freelist_count`), R51 (the idle vacuum is re-armed after a root removal and a generation GC), R52 (single-count storage totals and a build estimate that includes the embedding cache), R53 (a pre-v11 store is recreated cleanly with no quarantine copy and no stale `index/`), R54 (the two remaining orphan-recording leaks are closed), and R55 (bounded passage-context hydration without per-row correlated OCR subqueries). Amends R1 to drop `quarantine/` from the store's file list and §4.2 step 11 to match R53. Additive and `Open`; the schema version stays v11. |
| 0.12 | 2026-12-05 | **ADR-0070 accepted (plan `2026-12-05-lexical-query-pruning-and-nfc`).** Adds R44 (read-only in-memory high-DF term set per lexical instance, built from `fts5vocab(..., 'row')`, writer-side refresh, no search-path SQL) and R45 (NFC `files.title`, exact OS-bytes `files.path`, NFC filename query terms, NFC/folded BM25 term counting, NFC OCR passage text). No schema change, no public contract change. §5.2 records the cache publication. §6.1 names the new tests. |
| 0.11 | 2026-12-05 | **ADR-0066 and ADR-0067 accepted (plan `2026-12-05-sota-vector-and-storage-engine`).** Schema v11: `page_size=8192`, `auto_vacuum=INCREMENTAL`, `rowid` `embedding_cache` with `f16le`, `passages.text_zstd`, contentless-delete FTS5, no `file_contents`, `file_coverage.extracted_chars`; pre-release `< v11` stores quarantine and recreate. R4/R5 retired. R23 names `flat-int8-mmap` as the default vector backend with `exact-f32` as the diagnostic control. New R41–R43 (`f16le` cache, zstd passages and preview reconstruction, mmap vector snapshot isolation and rescoring). §4.4 `VectorChange::Upsert` carries `file: FileId`. §6.1 names the new tests. |
| 0.10 | 2026-12-05 | Adds schema step 10 (`embedding_cache_orphans`, `idx_embedding_cache_orphans_age`, `idx_vector_entries_embed_key`, v9 → v10) and widens the cache's garbage collection from "by space" to also "by reference after a grace period" (ADR-0065, SPEC-0007-R51; plan `2026-12-05-deleted-file-cache-and-rename-reuse`, S1.1). Additive; no requirement text or status changed. |
| 0.9 | 2026-12-04 | Adds schema step 9 (`idx_jobs_ready_trigger`, v8 → v9), the index SPEC-0007-R48's aged ready window seeks (plan `2026-12-04-indexing-ocr-and-provider-speed`, S2.4, D23). Additive; no requirement text or status changed. |
| 0.8 | 2026-12-04 | Doc correction, approved by the maintainer (plan `2026-12-04-indexing-ocr-and-provider-speed`, D21): §4.2 records schema step 7 (the hot-path query indexes, v6 → v7), which the code already had, and step 8 (the OCR backfill repair, v7 → v8, SPEC-0007-R47). §6.1 names their tests. No requirement text or status changed. |
| 0.7 | 2026-12-03 | **ADR-0058 accepted (D-0213).** Adds schema step 6 (`file_coverage`, v5 → v6), the counts-only coverage row used by the fast lane; `user_version` 4 is recorded as `search_history` and 5 as OCR so the numbering matches the code. No requirement text changed; R2/R3 own the migration and refusal behavior. |
| 0.6 | 2026-12-03 | Doc correction (D-0203): the §6.1 row for schema step 4 named `v3_binary_refuses_a_v4_store`, which was never written; the refusal test that exists is `v4_binary_refuses_a_v5_store` (`SchemaTooNew` one step past the latest version), so the row names it. No requirement text or status changed. |
| 0.6 | 2026-12-01 | Status only: every one of the 40 requirements is Implemented, so the spec moves from Accepted to Implemented in the header and the [specs index](README.md). No requirement text changed. |
| 0.5 | 2026-11-30 | §4.6 amendment for SPEC-0010-R34: `IndexError::InvalidBm25Parameters` joins the closed error set. It is the typed refusal for BM25 `k1`/`b` that are out of range, or that a backend cannot honor for the query's match expression; a backend never silently substitutes its own constants for an explicit pair. No requirement ID or requirement text changed. |
| 0.4 | 2026-11-29 | Schema step 4 for [SPEC-0009](SPEC-0009-ocr-asset-pack.md) v0.3 §4.3 (§7.1 A-2, decision log D-0041): the `ocr_files` and `ocr_pages` tables, `user_version` 4, and one forward-only step that creates the two tables and nothing else — no `files` column, no generation, channel, or vector, no backfill, no reindex; a binary that supports at most v3 refuses a v4 store with R6's `SchemaTooNew`, and §6.1 gets `ocr_step_adds_tables_and_leaves_existing_rows_unchanged` and `v3_binary_refuses_a_v4_store`. No requirement ID or requirement text changed. SPEC-0009 A-2 calls this step 3 with `user_version` 3; WP-3.1's job-key migration already owns v3 (SPEC-0007 v0.4 §4.6, `LATEST_SCHEMA = 3`), so the number shifts to 4 and the note in §4.2 records it. |
| 0.3 | 2026-11-29 | §4.5 command-list amendment (decision log D-0014, authorized for the third Phase 3 pass): `CommitFile { file, passages, jobs_done }` replaces `UpsertFile`, and `CommitEmbeddings { generation, entries, jobs_done }` replaces `PutVectors` + `PutCache`, so each data commit is atomic with its job completions and has one canonical path; `EmbeddedUnit` folds `VectorRecord` + `CacheRecord`. No requirement changes — R8/R9/R10/R16/R17 hold unchanged. §5.1/§5.3 prose updated. |
| 0.2 | 2026-11-27 | Accepted at gate H7: Q1 drop PoC vectors; Q2 coverage ≥ active over the same `commit_seq` and only with a parity group (R35); Q3 shared, content-addressed component instances under `index/components/<build-key>/` (§4.1, §5.3, §5.5); Q4–Q14 defaults accepted; architecture docs corrected |
| 0.1 | 2026-11-27 | Initial draft (Lane N): storage layout and schema v2, PoC migration, writer actor and WAL readers, typed errors and privacy, backend traits and as-built adapters, embedding channels and modality, index generations with promotion and GC |
