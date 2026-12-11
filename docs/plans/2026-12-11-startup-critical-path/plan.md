# Keep the startup critical path independent of database size

- **Status:** done
- **Owner:** llm:deepseek-v4.1-flash-fast
- **Approved:** maintainer direction, 2026-12-11 (full plan approved in session)
- **Updated:** 2026-12-11
- **Branch:** plan/2026-12-11-startup-critical-path
- **Records:** ADR-0095 (new), SPEC-0006 R44 and R60 (amendments), SPEC-0014 §4.5, R13, and R125 (amendment/add)

## Current state

- **Next:** None. The branch is ready for review/PR; the manual startup matrix
  is queued in [`../maintainer-queue.md`](../maintainer-queue.md) (display
  required).
- **Work in progress:** None. All steps are ticked; the report has the before
  and after field-store tables; the changelog and queue rows are added.
- **Verify before continuing:** The full §5 suite is green:
  `cargo test --workspace`, both clippy runs, `cargo deny check`, the
  spec/plan checks and their Python tests, `npm run build`, `format:check`,
  `theme:check`, `i18n:check`, and `npm run test:unit` (618 tests).
  `cargo run --release -p seeky-store --example open_profile -- <data-dir>`
  reproduces the field-store numbers.
- **Notes for the next agent:** The two slow steps are `high_df::refresh_active`
  inside `Store::open` (O(FTS vocabulary), ~1.5 s on the field store) and
  `PRAGMA quick_check(1)` after an unclean termination (O(database pages),
  ~3 s in the harness and 3.5–6.7 s in the field log). The window's `show()`
  IPC is queued behind `setup()`, so first paint includes both. Do not add
  release-visible debug logging; use `tracing::debug!` (off under the default
  `warn,seeky=info` filter) or the existing `seeky::startup` info steps.

## Context and goal

A 0.7.5 release run on the maintainer's field store reached first window paint
in **2.17 s**. A launch-at-login run on the same day took **9.36 s** to the
tray. The store is not unusually large: 10,413 files, 251,754 passages,
851,811 FTS terms, 625,827,840 bytes on disk (76,395 × 8 KiB pages, WAL,
`auto_vacuum=incremental`, schema v14). Startup must not grow with those
numbers at the same rate as the database.

The existing `seeky::startup` steps already localize the cost:

| Phase (field log, 0.7.5) | Time |
|---|---|
| `app.run_enter` → `setup.enter` (Tauri/WebView2) | 358–539 ms |
| `setup.enter` → `setup.engine_open` | 1.54–1.69 s |
| `engine.open_total` → `setup.done` | ~10 ms |
| `setup.done` → `window.became_visible` | ~100 ms (show IPC + 50 ms poll) |
| First paint total | 2.14–2.17 s |
| Launch-at-login with `quick_check` | 9.36 s |

A direct store-level reproduction on a copy of the field database (release
build, `Store::open` + `Store::shutdown`) separates the two costs:

| Measurement | Open (clean stamp) | Open (no stamp) |
|---|---|---|
| Full `Store::open` | 1.649 s | 4.564 s |
| `store.quick_check` | skipped | **2.892 s** |
| `store.snapshots_and_total` | **1.474 s** | 1.464 s |
| Same open with `SEEKY_HIGH_DF_RATIO=1.0` (pruning off) | **0.177 s** | — |
| `store.verify_instances` | 63 ms | 67 ms |
| `store.collect_garbage` | 107 ms | 110 ms |

`store.snapshots_and_total` is not the snapshot builder (2 ms); it covers
`high_df::refresh_active`, which creates an `fts5vocab` temp table and walks
all **851,811** terms to find the **1** term at the 50 % document-frequency
threshold. The scan is O(vocabulary) on every open because the set is
in-memory only. It is also sensitive to FTS fragmentation: after a full
reindex the index had 16 segments, and an `optimize` on a copy reduced the
same scan from 2.84 s to 0.84 s (two passes) without changing the term count.
The 0.7.4 run of the same store before that reindex measured ~0.4–0.7 s in
`store.snapshots_and_total`; the 0.7.5 code did not add the scan, the corpus
and segment state did.

`PRAGMA quick_check(1)` reads every page of the 625 MB database. It is skipped
only when the previous run wrote the `.clean-shutdown` sidecar in
`Store::shutdown`; the tray Exit does that, but an OS shutdown, a Task Manager
kill, or a crash leaves no stamp, so the next launch pays 3–7 s. This is the
part that makes a "small" 600 MB store feel broken and would take ~30 s on a
6 GB store. The 0.7.5 release did not introduce it; it is the WP-8.2 hardening
path, but it is on the first-paint critical path.

Three facts make this a design bug, not a corpus-size problem:

1. The Tauri `setup()` hook runs before the event loop; configuration windows
   are created before it (`tauri-2.13.0/src/app.rs:2890`), but the frontend's
   `window.show()` and the `get_started_hidden` state registration run after
   `Engine::open`. The webview is hidden until `setup()` returns, so every
   millisecond in `Engine::open` is a millisecond of blank startup.
2. The high-DF set is a query-time optimization, not a correctness
   requirement. A search without it is still exact; it only walks more
   postings for common terms. Building it before the window can paint buys
   one term on this corpus at the cost of 1.5 s.
3. The clean-shutdown stamp is written only on an explicit graceful shutdown.
   The database is WAL and `synchronous=NORMAL`; after an idle checkpoint the
   file is structurally sound, yet the next launch re-reads all of it.

**Goal:** first window paint no longer includes any work proportional to the
database page count or the FTS vocabulary, and a normal launch (clean or
after an idle termination) reaches a searchable window in well under one
second on the field store.

## Scope and non-scope

- In scope:
  - Remove the high-DF vocabulary scan from the `Store::open` critical path,
    keep the cache available on later opens without re-scanning, and refresh
    it asynchronously when it is missing or stale.
  - Refresh the clean-shutdown stamp after a successful idle checkpoint, so
    a normal OS shutdown does not force `quick_check` on the next launch.
  - Open the engine off the Tauri main thread and let the window show a
    startup surface immediately; the app mounts when the engine is ready.
  - Regression tests + a startup benchmark report; ADR-0095 and the two spec
    amendments.
- Not in scope:
  - Changing the S1/S2/S5 search budgets or any ranking behavior. The
    high-DF set keeps its ratio, threshold, and 20 % refresh band.
  - Persisting document content, paths, or new telemetry. The persisted
    high-DF set holds folded tokens only, like the FTS index already does.
  - Running `optimize` at startup. The FTS segment-count maintenance is a
    possible follow-up after ADR-0095; it is not needed for the first paint
    once the cache is persisted and warmed asynchronously.
  - Hardware/manual checks beyond the startup matrix (they go to
    `docs/plans/maintainer-queue.md`).

## Approach and rejected alternatives

### A. Persisted, validated high-DF cache (chosen)

`HighDfCache` gains a small persisted memo in `store_meta`, one row per
in-SQLite lexical instance:
`high_df_v1:<instance_id> = {"units_at_build": N, "terms": ["..."]}`.

- `Store::open` reads the rows for the active lexical instances, validates
  `units_at_build` against the instance's current `units` with the existing
  20 % band, and publishes the `Arc<HighDfTerms>` without touching
  `fts5vocab`.
- A missing, unparseable, or out-of-band row starts empty. `Store::open`
  never fails because of this memo.
- After the writer refreshes a set (`refresh_active`, `refresh_touched`,
  `refresh_active_forced`), it rewrites the row in the same writer thread,
  outside the commit savepoint (the memo is derived data; a crash between
  the FTS commit and the memo write only costs the next run a re-scan).
- On collection, `retain_live` deletes rows for instances that no longer
  exist; on a generation switch, the new instance id makes the old row
  unreachable and the new one starts cold.
- On a cold/missing row, `Store::open` submits a new
  `WriteCommand::WarmHighDf` and returns. The writer builds the set on its
  own connection while the window is already usable; searches before it
  finishes run unpruned (exact, only slower for function-word `OR` queries).
  The command is also issued by `Engine::open` after the engine is managed,
  so a store opened without a warm still converges.

ADR-0070 decision 5 says the cache "lives in memory ... never on disk". This
plan supersedes that sentence with a validated memo (same 20 % semantics,
same O(1) search path, no document content) and amends SPEC-0006-R44 from
"refreshed ... at open" to "loaded from the memo at open, refreshed on the
writer when missing/stale". The ADR records why the persisted memo is safe:
it is instance-scoped, unit-bounded, and advisory; a wrong memo can only
change which low-information terms are pruned, never which rows match.

### B. Defer the scan without persisting (rejected)

Remove `refresh_active` from open and only warm asynchronously. This fixes
first paint but every launch still spends 1.5 s (and ~5–10 s on a 1 M
passage store) on the writer thread, competing with indexing. The persisted
memo costs a few kilobytes and removes the recurring scan; A is strictly
better once the spec amendment is on the table.

### C. `quick_check` in the background on every open (rejected)

The store could open, publish a "checking" state, and let the frontend show
the shell while the scan runs. The database must not serve search until the
check trusts it; the same user-visible delay remains, just behind a spinner,
and a corrupt database could be read by an early search. The idle stamp
avoids the scan when it is provably unnecessary and keeps the existing
fail-closed recovery.

### D. Remove `quick_check` entirely (rejected)

SQLite's WAL recovery already protects committed transactions, but the
`quick_check` guard also catches external truncation/bit rot that the
size/mtime/change-counter check misses. The existing hardening tests
(`corrupt_db_is_reported_and_untouched`, `quick_check_detects_a_truncated_database`)
are part of the contract. Keep the check as a recovery path; make a clean,
verified file state skip it.

### E. Show the window before `setup` returns without moving the open (rejected)

Calling `window.show()` at the top of `setup()` would paint a white/empty
webview before the theme is applied, violating SPEC-0014-R13's no-flash
requirement. The frontend's theme/render/show sequence is the contract; the
engine open must move out of its way instead.

### Startup gate design (chosen for Wave 4)

- A managed `StartupGate` (phase `Starting | Ready | Failed(String)`, a
  `Condvar`) is registered at the top of `setup`, before any blocking work.
- `setup` registers `StartupMode`, `SessionRegistry`, file icons, the tray,
  and the shortcut, starts the 5 s show fallback (no engine needed), then
  spawns a thread that runs `open_provisioning` + `Engine::open` and
  `app.manage(engine)`. On success it sets `Ready`; on failure it logs,
  flushes, and sets `Failed`.
- A new command `await_engine_ready` blocks on the gate via
  `tauri::async_runtime::spawn_blocking` and returns `()`, or the failure
  string. It is the only new command; it is added to the typed API module
  and the command inventory test.
- The frontend renders a minimal localized `<StartupSplash>` (logo/name and
  a spinner, no engine commands) inside the existing Theme/I18n providers,
  calls `awaitEngineReady`, then renders `<App>`. The window shows after the
  splash render, exactly as R13 requires. `--autostart` still suppresses the
  show.
- After `Ready`, a small thread waits for window visibility (or the
  `--autostart` hidden case) and then calls `activate_installed_embedder`,
  `active_installed_reranker`, and `activate_installed_ocr`, preserving
  ADR-0049's post-paint activation rule.

## Waves

### Wave 1 — Measure the open path and lock the budget

- [x] S1.1 Add store test seams that count the two O(size) operations:
  `high_df_scans: Arc<AtomicU64>` and `quick_checks: Arc<AtomicU64>` in
  `TestHooks`, and a `store.open` debug event for `high_df` elapsed (hidden
  under the default filter). Add a `seed_high_df`/persisted-cache fixture
  helper for the tests.
- [x] S1.2 Add the baseline harness: a `seeky-store` integration test that
  builds two synthetic stores (small and large vocabulary) and records open
  phases in a report; plus a `docs/benchmarks/results/2026-12-11-startup-critical-path/`
  folder with the field-store measurements in the plan (no personal paths).
  The harness must run the same open with `SEEKY_HIGH_DF_RATIO=1.0` and with
  the memo present, to prove the delta.
- [x] S1.3 Write ADR-0095 (startup readiness, the validated high-DF memo, and
  the idle clean-shutdown stamp), update the ADR index, and mark ADR-0070
  decision 5 superseded in its status line.

**Acceptance:** the baseline report states, per phase, the measured cold
open, quick-check, high-DF, verify and GC times, and the counts at 2 sizes;
ADR-0095 is accepted before any code that relies on it.
**Tests:** `store_open_phase_report` (asserts the phase lines exist, not
timing); `high_df_scan_counter_counts_a_cold_open`;
`quick_check_counter_counts_an_unclean_open`.

### Wave 2 — Load the high-DF set from a validated memo; never scan at open

- [x] S2.1 Add the `store_meta` memo read/write in `high_df.rs` with the
  instance/unit validation, and the `HighDfCache::load_persisted` call in
  `Store::open` (no `fts5vocab` on the open path).
- [x] S2.2 Add `WriteCommand::WarmHighDf`, handle it after a committed batch,
  persist the refreshed set, and issue it from `Engine::open` after the store
  is open (the raw `Store::open` stays synchronous; a caller that opens a
  store directly can call `Store::warm_high_df`). A search before it finishes
  uses the empty set.
- [x] S2.3 Delete stale memo rows in `retain_live` and on collection; a
  generation switch never reads the retired instance's row.
- [x] S2.4 Amend ADR-0070 decision 5 via ADR-0095 and SPEC-0006-R44 (load at
  open, validated memo, async warm; 20 % band unchanged). Update the
  §6.1 test names and the spec changelog.

**Acceptance:** a store with a valid memo opens without a single
`fts5vocab` scan and with the set available immediately; a store without one
opens with an empty set and the writer fills it after open; the set is
rewritten after a refresh; no row is read for a collected instance.
**Tests:** `store_open_loads_a_valid_high_df_memo_without_a_vocabulary_scan`;
`cold_high_df_warm_runs_on_the_writer_and_publishes`; `stale_or_corrupt_memo_starts_empty_and_warms`;
`high_df_memo_is_rewritten_after_growth_and_rebuild`;
`high_df_memo_of_a_retired_instance_is_deleted`; existing high-DF tests stay
green.
**Benchmark:** `seeky-store` open on the field-size fixture: ≤ 250 ms clean
with the memo, ≤ 350 ms with the async warm still pending; report in the
Wave 1 folder.

### Wave 3 — Refresh the clean-shutdown stamp after idle

- [x] S3.1 Add `Store::request_clean_stamp()` + `WriteCommand::StampClean`:
  check `clean_shutdown_verified` first; otherwise run one
  `PRAGMA wal_checkpoint(TRUNCATE)` and write the stamp only when the WAL is
  empty and the header/mtime match.
- [x] S3.2 Call it from the engine's idle scheduler (semantic lane idle, both
  lanes drained, no query active, no reconcile walk) at most once per
  `stamp_interval_ms` (default 300,000). A new write makes a lane non-drained,
  so an active index never reaches the tick; the writer queue returns
  immediately and the scheduler never blocks on a reader.
- [x] S3.3 On `tauri::RunEvent::Exit`/`ExitRequested`, call the existing
  `Engine::shutdown` on a clone so a normal process exit also stamps. The
  tray Exit path stays as is (the second shutdown is harmless).
- [x] S3.4 Amend SPEC-0006 §5.5 and add R60 (the idle-stamp requirement and
  its tests; ADR-0095 records the rule). Add the upgrade/idempotence note: an
  old `.clean-shutdown` file keeps its v2 format; no schema change.

**Acceptance:** after an idle stamp, a process that is killed (no
`Store::shutdown`) reopens without `quick_check` and with `skipped=true`; a
kill with a non-empty WAL still runs `quick_check`; a query or walk blocks
the stamp.
**Tests:** `idle_stamp_survives_a_kill_and_skips_quick_check`;
`dirty_wal_after_a_kill_still_runs_quick_check`;
`stamp_tick_waits_for_drained_lanes_and_no_query`;
`clean_shutdown_stamp_is_written_consumed_and_detects_corruption` stays green.

### Wave 4 — First paint before the engine is ready

- [x] S4.1 Add `StartupGate`, the `await_engine_ready` command, and the
  `setup.engine_open`/`setup.engine_ready` info events. Move the
  engine/provisioning open into the gate thread; keep the Tauri plugins,
  tray, shortcut, session registry, and file icons on the setup thread.
  Move post-show model activation to the engine-ready path.
- [x] S4.2 Frontend: add `awaitEngineReady` to `src/api/desktop.ts`, a pure
  startup view model, and the localized splash/error surface (en + pt).
  Render the splash before `show`; mount `<App>` only after the command
  resolves.
- [x] S4.3 Amend SPEC-0014 §4.5 and R13, add R125 and its tests; ADR-0095
  records that the gate is additive and `--autostart` still wins. Updated
  `api_surface_matches_the_command_inventory`.
- [x] S4.4 Manual startup matrix: normal launch, `--autostart`,
  engine-open failure (a temporary test seam, never shipped), and a slow
  gate; queue the maintainer check.

**Acceptance:** with an injected 5 s engine open, the splash is the first
paint and the app appears only after the gate resolves; with a normal field
store the app is usable before the store's async high-DF warm completes;
`--autostart` shows no window; a failed open shows the localized error and
does not leave a hidden window.
**Tests:** `startup_gate_waits_for_ready_and_reports_failure` (Rust);
`engine_gate_shows_splash_until_ready`, `engine_gate_mounts_app_after_ready`,
`engine_gate_shows_error_on_failure`, `engine_gate_does_not_show_when_started_hidden`
(frontend, fake transport); `initialize_window_skips_show_when_started_hidden_and_fails_open`
stays green; `startup_fallback_shows_only_a_hidden_window` stays green.

### Wave 5 — Verify and record

- [x] S5.1 Run the hardware-free suite, clippy with and without
  `hw-tests`, spec-tests, plan checks, frontend build/unit/theme/i18n.
- [x] S5.2 Re-run the field-store measurement on a copy (same procedure as
  Wave 1) and write the after table in the report: open phases, quick-check
  skip, high-DF warm, time to visible splash and time to App mount.
- [x] S5.3 Add the `CHANGELOG.md` `Unreleased` entries and the maintainer
  queue rows for the manual startup matrix.
- [x] S5.4 Finish the plan: all steps ticked, status `done`, final Log line
  with the report link and PRs.

## Affected files and modules

- `crates/seeky-store/src/high_df.rs`, `lib.rs`, `writer.rs`, `db.rs`,
  `tests/high_df_pruning.rs`, `tests/hardening.rs` (test seams and memo).
- `crates/seeky-engine/src/engine.rs` (warm issue, shutdown clone),
  `crates/seeky-engine/src/indexing/scheduler.rs` (stamp tick, config),
  engine tests.
- `apps/desktop/src-tauri/src/lib.rs` (gate, setup split, run event),
  `apps/desktop/src-tauri/src/diagnostics.rs` only if the gate needs a
  startup record hook.
- `apps/desktop/src/main.tsx`, `src/api/desktop.ts`, `src/api/types.ts`,
  `src/startup/*`, `src/i18n/catalogs/{en,pt}.json`, frontend tests.
- `docs/adr/0095-*.md`, `docs/adr/README.md`, `docs/specs/SPEC-0006-*.md`,
  `docs/specs/SPEC-0014-*.md`, benchmark report folder, `CHANGELOG.md`,
  `docs/plans/maintainer-queue.md`.
- Public contracts: new Tauri command `await_engine_ready`; startup
  show/mount sequencing (SPEC-0014 §4.5/R13); `store_meta` key
  `high_df_v1:*` (derived, additive, ignored by older builds); `.clean-shutdown`
  stamp refresh timing (same file format). No schema version change, no
  search output change, no new dependency.

## Risks and rollback

| Risk | Mitigation / rollback |
|---|---|
| A stale memo prunes a term that is no longer high-DF | Same 20 % band already accepted by ADR-0070; validation on `units_at_build` and instance id; the memo only removes low-information terms. Revert the memo read/write commits; the set falls back to the async warm. |
| Async open hides an engine failure behind a splash | The gate carries the failure string; the splash shows a localized error with the log folder action; the 5 s show fallback still runs. Revert the shell wave to the synchronous setup. |
| `wal_checkpoint(TRUNCATE)` on idle contends with a reader | The writer uses a zero busy timeout for the attempt; a busy result is a no-op and retries at the next interval. |
| The stamp is written while indexing is active | The stamp tick runs only with both lanes drained and no query/walk; a non-empty WAL always removes the stamp. |
| The new command is called before the gate is managed | The gate is managed before the spawn; the command's state lookup is the first setup action. |
| The window shows before the host system theme is known | The existing theme controller still resolves and applies the theme before `show`; the splash renders inside the same providers. |
| Performance claims are unverified | Wave 1 and Wave 5 use the same measurement procedure on the same store copy; the report carries medians and the exact commands. |

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| 1 | Should the high-DF memo be additive `store_meta` keys or a new table? | Keys (no schema version change); table (cleanup query) | Keys; a few kilobytes, `retain_live` deletes by prefix, no migration | S2.1 |
| 2 | Should `await_engine_ready` be a blocking command or a polled status? | Blocking `spawn_blocking` (no polling, simple UI); polled status (easier timeout) | Blocking; the splash already has a 5 s show fallback and a failure state | S4.1 |
| 3 | What happens on engine-open failure? | Show the error in the splash; native dialog | Splash error with the existing `open_logs_folder` command; no new window | S4.2 |
| 4 | Does the splash need a logo/illustration? | Text + spinner; brand mark | Text + spinner, no new asset | S4.2 |

## Decisions

### D1 — The high-DF set is persisted as a validated derived memo (2026-12-11)

- By: investigation (proposed; maintainer approves with the plan)
- Options: keep the in-memory-only set and defer the scan (B); persist a
  validated memo and warm asynchronously (A); remove high-DF pruning.
- Chosen: A. The set is advisory and instance/unit-scoped; persisting it
  removes a recurring O(vocabulary) cost while keeping the same 20 % refresh
  semantics and the O(1) search path. ADR-0095 supersedes ADR-0070 decision 5
  and amends SPEC-0006-R44.
- Revert: delete the memo read/write and restore `refresh_active` in
  `Store::open`; the next open rebuilds the set in memory.

### D2 — A clean, checkpointed file state skips `quick_check` (2026-12-11)

- By: investigation (proposed)
- Options: run `quick_check` on every open; skip only after an explicit
  shutdown; refresh the stamp after an idle checkpoint and skip then.
- Chosen: the idle stamp. It keeps the check for real crashes and external
  changes (a non-empty WAL or a header/mtime mismatch still runs it) and
  removes it from the normal OS-shutdown path.
- Revert: remove the idle stamp command; the existing shutdown stamp path is
  unchanged.

### D3 — The window shows the shell before the engine is ready (2026-12-11)

- By: investigation (proposed)
- Options: keep `setup` synchronous; open the engine on a background thread
  and gate `<App>` on a startup gate.
- Chosen: the gate. It makes first paint independent of engine open even on
  an unexpectedly slow or corrupt store; the splash is localized and the
  failure is visible.
- Revert: move `Engine::open` back into `setup` and delete the gate/splash;
  the other waves stay.

## Log

- 2026-12-11 — investigation — plan written from the field-store startup
  evidence and the store-level reproduction; no product code changed.
- 2026-12-11 — llm:deepseek-v4.1-flash-fast — plan approved, ownership
  taken, ADR-0095 accepted (S1.3); next S1.1.
- 2026-12-11 — llm:deepseek-v4.1-flash-fast — S1.1: `high_df_scans` and
  `quick_checks` test seams, the `store.high_df` debug phase, and the two
  counter tests (`crates/seeky-store/tests/startup.rs`); next S1.2.
- 2026-12-11 — llm:deepseek-v4.1-flash-fast — S1.2: the `open_profile`
  example, the ignored two-size counter report, and the baseline report
  under `docs/benchmarks/results/2026-12-11-startup-critical-path/`; next
  S2.1.
- 2026-12-11 — llm:deepseek-v4.1-flash-fast — S2.4: SPEC-0006 v0.19 amends
  R44 (validated memo at open, asynchronous warm, retired-instance cleanup)
  and adds the four §6.1 test names; next commit S2.1–S2.3 code.
- 2026-12-11 — llm:deepseek-v4.1-flash-fast — S2.1–S2.3: the `high_df_v1:*`
  memo, `HighDfCache::load_persisted`, `WriteCommand::WarmHighDf`, the
  engine warm call, retired-instance cleanup, and five tests. Field-copy
  open 1.649 s → 174 ms (warm 3 ms with the memo); `cargo test -p seeky-store`
  and `cargo check -p seeky-engine` green; next S3.1.
- 2026-12-11 — llm:deepseek-v4.1-flash-fast — S3.4: SPEC-0006 v0.20 adds R60
  (idle clean-shutdown stamp, the verified quick_check skip, and its tests)
  and amends §5.5 step 1; next commit S3.1–S3.3 code.
- 2026-12-11 — llm:deepseek-v4.1-flash-fast — S3.1–S3.3: `StampClean`,
  `Store::request_clean_stamp`, `simulate_crash_for_test`, the idle
  `stamp_tick`, and the Tauri exit shutdown. The stamp survives a simulated
  kill and skips quick_check; a write after the stamp still triggers it.
  `cargo test -p seeky-store --test startup` and the scheduler stamp tests
  green; next S4.1.
- 2026-12-11 — llm:deepseek-v4.1-flash-fast — S4.1–S4.3: the async engine
  open/gate/`await_engine_ready`, the localized splash and error surface,
  the typed API and inventory test, and SPEC-0014 v0.35 R125. The desktop
  lib tests, the six startup tests, 618 frontend tests, and the production
  frontend build pass; next S4.4/S5.1.
- 2026-12-11 — llm:deepseek-v4.1-flash-fast — S4.4–S5.4: the debug-only
  forced-failure seam and the startup manual matrix row are queued; the
  full hardware-free suite is green; the after table is 174 ms open /
  3 ms warm (memo) and 2.06 s crash recovery; changelog and queue rows
  added; plan done. PR #221 opened for review.
- 2026-12-11 — llm:deepseek-v4.1-flash-fast — S3.2 follow-up: the idle
  checkpoint sets `busy_timeout=0` for the one `wal_checkpoint(TRUNCATE)`
  and restores the writer timeout, so a search snapshot can never hold the
  writer for the 5 s timeout; the stamp is skipped and retried later.
- 2026-12-11 — llm:deepseek-v4.1-flash-fast — S2.3 follow-up: the memo
  cleanup uses `GLOB` for the `high_df_v1:*` prefix, so the underscore is
  literal and an unrelated `store_meta` key can never be deleted.
- 2026-12-11 — llm:deepseek-v4.1-flash-fast — S4.4 follow-up: a failed engine
  open during `--autostart` shows the window with the localized failure
  instead of leaving it hidden in the tray (R125); the manual matrix row
  covers that combination.
- 2026-12-11 — llm:deepseek-v4.1-flash-fast — S5.3 follow-up: the specs
  index (`docs/specs/README.md`) now records SPEC-0006 v0.20 and SPEC-0014
  v0.35.
- 2026-12-11 — llm:deepseek-v4.1-flash-fast — S4.1 follow-up: the tray is
  created before the engine, so the Pause/Resume label is corrected from the
  loaded governor once the engine is managed.
