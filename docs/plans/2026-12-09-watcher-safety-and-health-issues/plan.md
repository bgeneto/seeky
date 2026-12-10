# Watcher safety, typed health issues, and honest recovery copy

- **Status:** done
- **Owner:** claude-opus-5-5 (Claude Code)
- **Approved:** 2026-12-09, maintainer (in chat, after reviewing PR #214: "implement the plan yourself and amend the PR")
- **Updated:** 2026-12-09
- **Branch:** `copilot/fix-watcher-symlink-loops` (the branch of PR #214, at the maintainer's direction; the older `plan/2026-12-09-watcher-safety-and-health-issues` holds only the draft)
- **Records:** ADR-0092 (Proposed); SPEC-0007 amendment (new R63, v0.23); SPEC-0014 amendment (R36, v0.30); SPEC-0017 amendment (watcher events, v0.5)

## Current state

- **Next:** nothing in this plan. Before merge: the maintainer (or a delegated
  reviewer, ADR-0029) accepts ADR-0092; whoever merges adds the shared-file
  edits proposed in the PR description (ADR index row, `CHANGELOG.md`, the
  maintainer-queue manual check in both themes and both locales).
- **Work in progress:** none.
- **Verify before continuing:** `cargo test -p seeky-engine --test watcher_safety`;
  `npm run test:unit` in `apps/desktop`.
- **Notes for the next agent:**
  - The bug is a **watcher** error, not an indexing error. `notify` 9 follows
    symlinks by default (`Config::follow_symlinks = true`), while the indexer
    uses `WalkDir::follow_links(false)` (`crates/seeky-engine/src/indexer.rs:98`).
    A root that contains a symlink back to itself makes notify report
    `symbolic link loop`; the callback stores it in `IndexHealth.last_error`
    without logging it, and the Folders card renders the generic
    `folders.health.lastError` copy.
  - Do **not** fix this with a one-line `with_follow_symlinks(false)` only. That
    removes the loop but leaves the misattributed copy, the stale banner, the
    silent failure, and the persisted `watch_enabled = false` on a transient
    failure.
  - Do **not** rely on pruning ignored directories. It is a footprint/parity
    optimization, not a correctness fix: a loop, permission denial, or watch
    limit can occur in an included directory too. The plan must pass its matrix
    with pruning not implemented; pruning is a measured follow-up (Q4).
  - Keep the one-recursive-`notify`-watcher-per-root decision of ADR-0005. A
    custom per-directory watch manager is a separate, benchmark-gated change;
    it is out of scope here.
  - Degraded watching must never stop index convergence: automatic retry/backoff
    plus a conservative per-root reconcile fallback (D4), and a supervisor for
    the batch worker.
  - Personal data stays out of the plan and commits: describe the reproducer as
    "a root containing a self-referential symlink", never with a user path.

## Context and goal

**Reported symptom.** On a real Linux install, adding a broad home-directory
folder makes the Folders panel say *"The last indexing run reported an error."*
The index keeps working: the same session shows `fast_failed=0`,
`semantic_failed=0`, and coverage rising normally. The log has no `WARN` or
`ERROR` line.

**Root cause (confirmed on the running process).** In-memory `IndexHealth`
contained:

```text
last_error = "<root-id>: symbolic link loop about [\"<symlink>\"]"
errors     = 1
details    = [same string]
watching   = true
```

The symlink pointed back to the watched root. The sequence is:

1. `WatchManager::start` creates a recursive watcher with
   `notify::recommended_watcher` (`crates/seeky-engine/src/engine.rs:884`),
   which uses `notify::Config::default()`: symlinks are followed and the
   default event mask includes `ACCESS_OPEN`/`ACCESS_CLOSE`.
2. notify walks the recursive tree, follows the symlink back to the root, and
   reports `notify::ErrorKind::Generic("symbolic link loop")`.
3. The callback sends `WatchMessage::Error` (`engine.rs:892-897`).
4. `process_watch_batch` writes the raw string into
   `IndexHealth.last_error`, increments `health.errors`, and appends to
   `health.details` (`engine.rs:7269-7275`). It logs nothing at `WARN`/`ERROR`.
5. `status.ts:554` sets `hasRecordedError` from `last_error`, and
   `FoldersView.tsx:436` renders the generic `folders.health.lastError` key
   (*"The last indexing run reported an error."*).
6. The banner persists: a successful reindex does not clear `last_error`
   (`engine.rs:4752-4754` only sets it when errors > 0), removing the root does
   not clear it, and only the *start* of `reindex_root`/`index_path` clears it
   (`engine.rs:4709`). A transient watcher failure also calls
   `disable_watching`, which persists `watch_enabled = false`
   (`engine.rs:1956-1966`), so watching never retries.

**Goal.** Make the watcher safe and its failures honest:

- the watcher never follows symlinks, matching the indexer's walk;
- watcher failures are typed, logged at `WARN` (paths redacted), and never
  presented as indexing-run failures;
- the health card says what actually happened, in English and Portuguese, and
  clears when the condition is resolved;
- a transient watch failure does not silently change the user's watching
  preference;
- the index remains authoritative: the watcher is an accelerator, and
  reconcile recovers missed events.

## Scope and non-scope

- **In scope:**
  - ADR-0092: watcher safety rules, benign/typed error policy, runtime vs
    persisted watching, and typed health-issue lifecycle.
  - SPEC-0007 amendment: new R63 for watcher construction, error taxonomy,
    recovery, and the reconcile fallback; named tests.
  - SPEC-0014 amendment: R36 v0.30 for typed issues, localized copy, and
    clearing; named UI tests.
  - SPEC-0017 amendment: the new `watcher.state_changed`, `watcher.recovered`,
    and `watcher.rescan` events (root id and typed kind only; no path per R4).
  - Engine watcher: `follow_symlinks(false)`, `EventKindMask::CORE`, typed
    `notify::ErrorKind` classification, benign-error filtering, structured
    logging, runtime failure state, retry/backoff, periodic reconcile fallback,
    and batch-worker supervision.
  - Engine health: typed `HealthIssue` values, separate watcher and indexing
    domains, dedupe/bounds/timestamps, and clear rules.
  - Desktop: typed view model, Folders card copy, status bar/issue dot,
    Diagnostics Index rows, en/pt catalogs, and tests.
  - CHANGELOG and the maintainer-queue manual check.
- **Not in scope:**
  - Replacing `notify`'s recursive watcher with a custom per-directory watch
    manager that prunes ignored directories. Pruning is desirable for footprint
    and parity but is **not** the correctness fix: a loop or permission error
    can occur in an included folder too. It is a larger, platform-specific
    change with rename/race risk; measure the idle wakeup and watch footprints
    first (Q4).
  - A per-root warning icon in the Folders list (Q1); the health card and
    Diagnostics carry the typed issue for now.
  - Refusing or specially warning about `$HOME` roots. ADR-0079 exclusions keep
    the index correct; a broad-root warning is a separate UX decision.
  - Excluding the resolved app data directory from a broad root (Q3). This is
    a separate defense-in-depth change that also needs scan/reconcile plumbing.
  - Nested/overlapping roots, configurable ignore lists, and OS change journals.
  - Any schema, migration, or persisted health state: health remains in memory.

## Approach and rejected alternatives

### Why pruning ignored directories is not the fix

Pruning dot-prefixed and build directories from watch installation is a
performance/parity optimization, not a correctness fix. A symlink loop,
permission denial, OS watch limit, or backend start failure can occur in **any
included directory**. If pruning is the only change, the next loop under
`Documents/` (or a permission error under a non-excluded folder) reproduces
exactly the same false banner, because the code path that turns any watcher
error into `IndexHealth.last_error` is still there. The plan must therefore
make the watcher failure handling correct without relying on pruning:

1. remove the known loop cause by never following symlinks;
2. treat the watcher as a **capability with typed states and a fallback**, so
   every error class is handled by kind, not by string;
3. keep indexing correct while watching is degraded by reconciling;
4. tie the UI wording and persistence to the capability state, never to the
   index-run state.

Pruning remains a desirable follow-up (Q4), but it cannot be the only defense.

### Error classes

`notify::ErrorKind` is mapped to one of these classes; the class, not the
formatted string, drives the runtime state and the UI. The same classifier runs
on the synchronous `watch()` error and on callback errors, so a setup failure
and an async failure cannot diverge:

| notify kind | Class | Watcher runtime | Health/UI | Reconcile fallback |
|---|---|---|---|---|
| `PathNotFound` | Benign | unchanged | none | no |
| `Generic("symbolic link loop")` | Benign (defense in depth; should not occur with `follow_symlinks(false)`) | unchanged | none (DEBUG log only) | no |
| `WatchNotFound` | Benign (stale unwatch/TOCTOU) | unchanged | none | no |
| `Io(PermissionDenied)` under every excluded path | Ignored | unchanged | none | no |
| `Io(PermissionDenied)` under an included path | Partial | keep watching the rest; some subtree is unwatched | degraded/partial | yes |
| `MaxFilesWatch` / `Io(ENOSPC)` | Unavailable | drop the root's watcher (no silent partial coverage) | degraded/unavailable | yes |
| `WatchStartFailed` | Unavailable | drop the root's watcher | degraded/unavailable | yes |
| `InvalidConfig` | Internal-permanent | drop the root's watcher; no automatic retry loop | degraded/internal | yes |
| other `Generic`/`Io`/unknown | Internal-transient | drop the root's watcher | degraded/internal | yes |
| batch/store failure while processing events | Index-store (not watcher) | watcher keeps running | indexing/store issue | no (normal job retry) |

A **partial** degradation keeps the watcher for the rest of the tree and marks
the root as "live updates may be incomplete"; an **unavailable** degradation
drops the watcher entirely, because silently watching part of a root is worse
than a clear fallback. A partial error retries on app open or an explicit
action, not on a timer (the permission will not fix itself); an unavailable
error retries with backoff.

### Lost events and rescans

An inotify queue overflow (Linux), a Windows event-buffer overflow, and a macOS
`MustScanSubDirs` all arrive as `EventKind::Other` with `Flag::Rescan`
(`Event::need_rescan()`), not as an `ErrorKind`. The current batcher treats that
as a pathless upsert and does nothing, so lost events are missed until the next
open. A production watcher must treat a rescan as **lost events**: schedule a
per-root reconcile immediately, log a throttled `watcher.rescan`, and set no
persistent health error (the index catches up). This is the correctness safety
net for every event-loss path, including a queue overflow the OS reports but
the user never sees.

### Watcher capability state machine

`watch_enabled` stays the user's persisted preference. The runtime state is
per root and is reported separately:

```text
Stopped ── user turns watching on / app open ──► Active
Active ── partial error ──► DegradedPartial { kind } ── retry/open ──► Active
Active ── unavailable/internal error ──► Degraded { kind, retry_at }
Degraded* ── retry success ──► Active
Degraded* ── root removed or user disables watching ──► Stopped
```

- **Retry with backoff.** An unavailable watcher retries automatically (for
  example 30 s, 2 min, 10 min, 30 min, capped) and on app open or an explicit
  "Retry" action. A transient USB/network condition clears itself; a permanent
  limit stays visible and actionable instead of disappearing. A partial error
  retries on open/explicit action; an internal-permanent error has no retry
  timer (it needs a fix or a report) but still offers Retry.
- **Periodic reconcile fallback.** While a root is degraded, the engine
  schedules a bounded reconcile for that root at a conservative interval
  (for example 10 min, backing off to 30 min and then 2 h while it stays
  degraded), subject to the governor and Pause. The watcher is an accelerator;
  the index must still converge without it. This is the production guarantee
  that "changes still appear even when watching is broken".
- **Watch-worker supervision.** The `seeky-watcher` batch thread is a single
  point of silent failure today. A supervisor detects its exit, marks every
  root degraded, restarts the worker, and schedules a reconcile. The interval
  and retry policy are internal constants, not a new settings key.
- **No persisted watch-off.** A failed watcher never writes
  `watch_enabled = false`. The next open, the backoff retry, or the Retry
  action tries again; the user can turn watching off explicitly at any time.
- **Clearing.** A watcher issue clears on a successful start/retry, on root
  removal, or on user disable. A real, unresolved degradation stays visible
  on purpose — with the correct wording and a Retry action — until it is
  resolved. A successful reindex never clears it, and it never appears as an
  indexing-run error.

### Typed health issues

Replace the raw `last_error`/`details` UI contract with a bounded
`issues: Vec<HealthIssue>` on `IndexHealth`:

- `domain`: `watcher` or `indexing` (store failures get an indexing-domain
  issue with a store kind);
- `kind`: typed (`partial`, `unavailable`, `internal`, `index_failed`,
  `index_completed_with_errors`, `store_failed`);
- `root_id` and `root_path` (UI/diagnostics only; logs never carry a path);
- `occurrences`, `first_at_unix_s`, `last_at_unix_s`, optional `retry_at`.
- Deduplicate by `(domain, root_id, kind)`, cap the list, and keep the newest
  occurrence.

`errors` becomes the last index run's failure count only; watcher occurrences
do not increment it. The ghost `extractionIssues` count stops reading
`details.length` and is derived from the active text channel's coverage
(`files_truncated + files_skipped`), matching SPEC-0008-R29.

### Logging

Emit one `watcher.state_changed` `WARN` on Active -> Degraded (with `root_id`,
`kind`, `partial`, `occurrences`, and no path, SPEC-0017-R4), `DEBUG` for
repeated errors, one `INFO` on Degraded -> Active, one `INFO` (throttled) when
the periodic reconcile fallback is scheduled, and one `INFO` (throttled) for a
`watcher.rescan` event. Benign loops and ignored paths log at `DEBUG` only.

### Rejected alternatives

| Option | Why not chosen |
|---|---|
| Minimal `with_follow_symlinks(false)` only | Fixes the loop but leaves the wrong copy, the stale banner, the silent failure, the persisted `watch_enabled = false`, and the `details`/`errors` conflation. It does not meet the requested wording/persistence fix. |
| Custom per-directory watch manager that prunes ignored dirs | Correct in principle but a large platform-specific subsystem (create/delete/rename bookkeeping, race handling, kqueue/FSEvents/Windows differences). ADR-0005 chose notify recursion for a reason; there is no measured idle-wakeup deficit yet. Benchmark first (Q4). |
| A new watcher dependency (`watchexec`, `hotwatch`, `notify-debouncer-full`) | Adds a dependency without fixing the policy; `notify` already exposes the needed config and typed errors. ADR-0022/license and binary-size work is unjustified. |
| Ignore every watcher error | Hides permission errors and resource limits, leaving the user with a silently incomplete watch. Typed issues + reconcile are the honest middle. |
| Keep persisting `watch_enabled = false` on failure | A transient permission/limit error would permanently change the user's preference; the next open must retry. |
| Persist health issues across restarts | Health describes the current process; persisted warnings go stale. The database already records `last_indexed_at` and coverage, which are the durable facts. |

## Waves

### Wave 1 — Contracts and decision

- [x] S1.1 Write `docs/adr/0092-watcher-safety-and-typed-health-issues.md` and add it to `docs/adr/README.md` (next free number at planning: 0092).
- [x] S1.2 Amend SPEC-0007 (new R63, v0.23), SPEC-0014 (R36 v0.30), and SPEC-0017 (watcher events, v0.5); add the named tests to §6.1.

**Acceptance:** ADR-0092 is Accepted by the maintainer or a delegated reviewer; the three specs name the new behavior and tests; `python tools/spec-tests/spec_tests.py --check` and `python tools/plan-status/plan_status.py --check` pass.
**Tests:** the spec-named tests below are declared in SPEC-0007 §6.1, SPEC-0014 §6.1, and SPEC-0017 §6.1; no code yet.

### Wave 2 — Watcher safety, taxonomy, and lifecycle

- [x] S2.1 Add one `watcher_config()` helper returning `follow_symlinks(false)` + `EventKindMask::CORE`, and use it in `WatchManager::start`; unit-test both fields.
- [x] S2.2 Add `WatchError`/`WatchErrorKind` and a pure classifier over `notify::ErrorKind`/`paths`; send typed errors through `WatchMessage::Error`; ignore symlink loops and missing paths; log benign errors at debug.
- [x] S2.3 Turn setup and async failures into typed watcher issues: resource-limit and start-failure stop the root's watcher, keep `watch_enabled` true, and set the issue; a permission error on an included path keeps the watcher but marks the root partial; permission errors under excluded paths are ignored; `WARN` once per `(root, kind)` with no path.
- [x] S2.4 Update the root lifecycle: `remove_root`, `set_root_watching(false)`, and a successful `set_root_watching(true)` clear the root's watcher issue; a reindex does not touch it; the next open retries a failed watch.
- [x] S2.5 Handle `Event::need_rescan()` as lost events: schedule an immediate per-root reconcile, log a throttled `watcher.rescan` event, and set no persistent health error.

**Acceptance:** A root with a self-referential symlink watches without an error or health issue; the same holds for a loop in an included, non-pruned subfolder; a fake/real `MaxFilesWatch` produces a typed issue and keeps the preference; no watcher failure is written to `last_error`/`errors`/`details`; a rescan event reconciles without a banner; logs contain no paths.
**Tests:** `watcher_config_disables_symlink_following`; `watcher_config_drops_access_events`; `symlink_loop_is_not_a_health_issue`; `symlink_loop_in_an_included_non_pruned_subdirectory_is_not_a_health_issue`; `path_not_found_is_ignored`; `permission_error_in_an_included_folder_degrades_watcher_not_index`; `watch_limit_sets_watcher_issue_and_keeps_preference`; `watcher_failure_does_not_persist_watch_enabled_false`; `watcher_issue_clears_on_root_removal`; `watcher_issue_clears_on_successful_watch_toggle`; `watcher_issue_ignores_excluded_paths`; `watcher_issue_logs_once_without_paths`; `rescan_flag_triggers_a_reconcile`; `rescan_does_not_set_a_health_issue`.

### Wave 3 — Watcher capability, retry/fallback, and typed health

- [x] S3.1 Add `HealthIssueDomain`, `HealthIssueKind`, and `HealthIssue` to `seeky-core`; extend `IndexHealth` with `issues` and last-run `index_errors`; remove the UI-visible raw `last_error`/`details`/`last_message` coupling (keep only what Diagnostics needs).
- [x] S3.2 Implement the watcher-issue state machine: dedupe by `(root, kind)`, bounded list, occurrences/timestamps, set/clear rules; no watcher occurrence touches the index counters.
- [x] S3.3 Implement the indexing-issue state machine: failure and completed-with-errors kinds, clear at run start and on a clean run; `errors` is last-run only.
- [x] S3.4 Derive `extractionIssues` from the active text channel's coverage (`files_truncated + files_skipped`) instead of `details.length`; update the health view tests.
- [x] S3.5 Keep the shell event/status projections in step and extend the engine event test so a reindex updates health without a restart and without clearing a watcher issue.
- [x] S3.6 Add the per-root runtime watch state (`Active`, `DegradedPartial`, `Degraded`) with automatic retry/backoff, retry on app open and on an explicit action, and no persisted watch-off; expose `retry_at` in the issue.
- [x] S3.7 Schedule a bounded per-root reconcile fallback while a root is degraded (governor/Pause aware), stop it on recovery or removal, and do not fall back for benign/ignored errors.
- [x] S3.8 Supervise the `seeky-watcher` batch thread: detect an exit or poisoned state, mark every root degraded, restart the worker, and schedule a reconcile; do not restart during shutdown.

**Acceptance:** The health payload contains no raw engine strings; watcher and index issues are distinct; counts and timestamps are correct; a successful reindex clears only the index issue; removing a root clears only its watcher issue; health remains bounded under repeated failures; a degraded watcher retries and recovers without a restart; while degraded, a bounded reconcile still picks up changes; a dead batch worker is detected and recovered.
**Tests:** `watcher_issue_counts_and_timestamps_dedupe`; `health_issues_are_bounded`; `reindex_does_not_clear_watcher_issue`; `successful_reindex_clears_index_issue`; `failed_reindex_sets_index_issue`; `index_errors_are_last_run_only`; `extraction_issue_count_uses_coverage_not_details`; `reindex_updates_health_without_a_restart`; `degraded_watch_retries_with_backoff_and_recovers`; `partial_watch_keeps_watcher_and_marks_partial`; `unavailable_watch_drops_watcher_and_falls_back`; `degraded_watch_reconciles_periodically`; `reconcile_fallback_stops_after_recovery`; `watch_worker_exit_degrades_and_restarts`; `retry_now_restarts_watching`; `retry_backoff_is_bounded`; `periodic_reconcile_respects_pause_and_governor`; `degraded_watcher_never_reports_an_index_error`; `unresolved_degradation_stays_visible_with_watcher_copy`.

### Wave 4 — Desktop wording, view model, and diagnostics

- [x] S4.1 Update `apps/desktop/src/types.ts` and `indexing/status.ts`: typed `HealthIssue` view, no raw fields, and a distinct `degraded` health state (neutral, "Live updates limited") separate from `issue` (index failures). The status dot and card consume the same view.
- [x] S4.2 Render the Folders health card by domain/kind: a neutral watcher line ("Live updates are unavailable for 1 folder — changes will appear after the next scan") with a **Retry** action and the existing "View index details" link, a partial variant ("Live updates may be incomplete"), a distinct indexing line ("The last indexing run reported errors/failed"), and a resource-limit variant; en and pt. This is a capability status, not the red index-error banner. Remove `folders.health.lastError` or repurpose it only for an actual index-run failure.
- [x] S4.3 Render typed issue rows in Settings › Diagnostics › Index (domain, kind, root path truncated until reveal, partial flag, occurrences, last seen, next retry); no raw engine strings; en and pt.
- [x] S4.4 Update the status bar/issue dot to distinguish watcher degradation ("Live updates limited") from indexing issues ("Indexing needs attention"); keep the existing `status.indexIssue` fallback for unknown kinds. A partial watcher uses "Live updates limited"; an unavailable watcher uses "Live updates off".
- [x] S4.5 Run `npm run format:check`, `npm run i18n:check`, `npm run theme:check`, `npm run test:unit`; add the two-theme/two-locale manual check to `docs/plans/maintainer-queue.md`.

**Acceptance:** The Folders card never says "last indexing run" for a watcher failure; a watcher issue clears after removal/recovery; an index issue clears after a clean run; both locales and both themes render; no raw engine error/path crosses into translated copy.
**Tests:** `folders_health_watcher_issue_uses_watcher_copy`; `folders_health_index_issue_uses_index_copy`; `degraded_health_state_is_neutral_and_distinct_from_index_issue`; `health_issue_body_names_the_recovery_action`; `health_issue_clears_after_recovery`; `raw_engine_error_is_not_rendered`; `diagnostics_lists_typed_issues`; `status_bar_distinguishes_watcher_and_index_issues`; `retry_action_restarts_watching`; `health_issue_keys_exist_in_en_and_pt`; `npm run i18n:check`.

### Wave 5 — Closeout

- [x] S5.1 Measure the degraded-reconcile fallback and retry overhead on a broad fixture (watched-directory count, idle wakeups, one reconcile duration), tune the internal intervals, and record the result in the plan.
- [x] S5.2 Add the `CHANGELOG.md` entry, run the full hardware-free suite, verify every spec test exists, and close the plan with the evidence.

**Acceptance:** `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo test --workspace`; `cargo deny check`; `npm run build`; `npm run test:unit`; `python tools/spec-tests/spec_tests.py --check`; `python tools/plan-status/plan_status.py --check`; all pass. The S5.1 measurement is committed as a note in this plan; no locked budget is claimed unless a report exists.
**Tests:** the full green suite; the manual check is queued, not claimed. The test matrix must pass with exclusion-aware pruning **not** implemented.

## Affected files and modules

- `crates/seeky-core/src/lib.rs` — `IndexHealth`, `HealthIssue`, watcher capability state types.
- `crates/seeky-engine/src/engine.rs` — `WatchManager`, `WatchMessage`, `process_watch_batch`, health updates, root lifecycle, retry timer, periodical reconcile fallback, batch-worker supervision.
- `crates/seeky-engine/src/indexing/scheduler.rs` — per-root reconcile scheduling used by the degraded fallback (no new persisted state).
- `crates/seeky-engine/src/indexer.rs` — exclusion helpers reused by the watcher policy.
- `crates/seeky-engine/tests/` — real-watcher safety and degraded-fallback tests.
- `apps/desktop/src/types.ts`, `apps/desktop/src/indexing/status.ts`,
  `apps/desktop/src/indexing/FoldersView.tsx`,
  `apps/desktop/src/settings/diagnostics.ts`,
  `apps/desktop/src/i18n/locales/en.json`,
  `apps/desktop/src/i18n/locales/pt.json`.
- `apps/desktop/tests/unit/folders-health.test.ts`,
  `apps/desktop/tests/unit/status-bar.test.ts`,
  `apps/desktop/tests/unit/status-bar-app.test.ts`,
  `apps/desktop/tests/unit/folders-fixtures.ts`,
  `apps/desktop/tests/unit/desktop-fixtures.ts`.
- `docs/adr/0092-...md`, `docs/adr/README.md`,
  `docs/specs/SPEC-0007-indexing-pipeline.md`,
  `docs/specs/SPEC-0014-desktop-experience.md`,
  `docs/specs/SPEC-0017-local-diagnostics-and-logging.md`,
  `docs/plans/maintainer-queue.md`, `CHANGELOG.md`.

**Public contracts:** the Tauri `index-health` event and the `health` field of
`get_status` change shape (typed `issues`, per-root watcher capability state,
`retry_at`; raw `last_error`/`details` removed from the UI contract). The
bundled desktop UI is the only consumer and ships with the engine, so no
cross-version compatibility is required. `Root.watch_enabled` keeps its meaning
as the user's preference; runtime watching is reported by
`IndexHealth.watching`/`watched_roots`, the per-root capability state, and the
typed issues. A failed watch no longer changes the stored preference. The
SQLite schema, persisted settings, commands, and event names do not change;
the degraded-reconcile interval is an internal constant. New watcher log events
are additive and path-free.

## Risks and rollback

- **Symlink policy change.** A symlinked subdirectory is no longer watched; the
  indexer already does not index it (`WalkDir::follow_links(false)`), so this is
  a consistency fix. A root that is itself a symlink still works (notify
  follows the root); test it explicitly.
- **Event mask change.** `CORE` drops access events; if a backend needs an
  access variant for correctness, the rename/create/remove tests would fail.
  Keep the mask in one helper so it can be reverted in one line.
- **Health payload change.** Removing raw fields touches the status bar,
  Folders, Diagnostics, and fixtures. The plan updates all consumers in the
  same PR; an old UI is not supported. Rollback is a revert of the wave, not a
  schema action.
- **Clearing semantics.** A bug in the state machine could hide a real issue or
  resurrect a stale one. The named tests pin each domain and the restart
  behavior; the engine health is in memory, so a restart is a clean reset.
- **No persisted watch disable.** A permanently unwatchable root retries on a
  bounded backoff and on open; the typed issue explains it and offers Retry.
  The user can turn watching off explicitly. Do not persist the preference off.
- **Fallback cost.** A degraded root gets a periodic reconcile. On a very large
  root this is real CPU/IO; the interval is conservative, respects Pause and the
  governor, runs one root at a time, and stops on recovery. Measure it in S5.1
  and tune the internal constant; it is not a new settings key.
- **Retry/supervisor loops.** A permanent failure must not hot-loop retries or
  worker restarts. The backoff is capped, the supervisor backs off, and the
  state is visible. Tests pin the bounds and the shutdown behavior.
- **Partial coverage.** A permission error keeps the watcher but leaves a
  subtree unwatched; the root is marked partial and the reconcile fallback
  covers it. Never report a partial watcher as fully active.
- **Overlapping roots.** Out of scope; no behavior change.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| Q1 | Should each Folders root row show a watcher warning, or only the health card + Diagnostics? | Row icon; card only | Card + Diagnostics for now (minimal UI, ADR-0012); a row icon can follow if support asks | Wave 4 |
| Q2 | Keep raw `last_message`/`last_error`/`details` anywhere in the UI contract? | Remove; keep diagnostics-only | Remove from the UI payload; logs and Diagnostics carry typed facts. Raw paths stay out of logs per SPEC-0017-R4 | Wave 3 |
| Q3 | Exclude the resolved app data directory from indexing/watching when it sits under a broad root? | Yes now; follow-up | Follow-up: it needs scan/reconcile plumbing and a separate exclusion test. It is a real hardening item on macOS, where `~/Library` is not dot-hidden | Wave 2/4 |
| Q4 | Implement exclusion-aware watch pruning (do not watch dot/build dirs) now? | Now; measure first | Not as the correctness fix. Measure the watched-directory count and idle wakeups with a broad root; if P4 shows a deficit, write a follow-up plan for a per-directory manager. This plan must pass its tests with pruning *not* implemented | Waves 2–5 |
| Q5 | Should the app warn when the user adds a home-directory-sized root? | Warn; allow silently | Allow silently for now; ADR-0079 exclusions keep the index correct. Revisit with Q4 data | Wave 5 |
| Q6 | What are the retry and degraded-reconcile intervals? | 30 s/2 m/10 m/30 m + 10 min reconcile; other | Start with those internal constants, measure the fallback in S5.1, and tune without adding a settings key | Wave 3 |
| Q7 | On a permission error inside an included folder, keep the watcher (partial) or drop it? | Keep partial; drop | Keep the watcher for the rest and mark partial. Dropping it would lose events in healthy subtrees; the reconcile fallback covers the unreadable one | Wave 2/3 |

## Decisions

### D1 — Keep notify's recursive watcher; fix policy and state, not the mechanism (2026-12-09)

- By: planning agent
- Options: keep one recursive `notify` watcher with `follow_symlinks(false)` + typed errors; replace it with a custom per-directory manager now.
- Chosen: keep the recursive watcher. ADR-0005 already chose it; notify 9 exposes the exact safety and error knobs; a custom manager adds rename/race/platform risk without a measured benefit. Pruning stays a benchmark-gated follow-up (Q4).
- Revert: revert the `watcher_config()` helper (one line) and the health-state waves; no data migration.

### D2 — Typed health issues replace raw error strings in the UI (2026-12-09)

- By: planning agent
- Options: keep `last_error` and add a kind; replace it with a bounded typed issue list.
- Chosen: typed list. It is the only way to separate watcher from indexing domains, localize the copy (SPEC-0014-R36), and define clearing per domain without string matching.
- Revert: revert the payload/types/UI wave; health is in-memory, so no persisted data needs repair.

### D3 — A failed watcher does not persist `watch_enabled = false` (2026-12-09)

- By: planning agent
- Options: keep the current persist-off behavior; keep the preference and retry.
- Chosen: keep the preference. `watch_enabled` is a user choice; a transient permission or resource-limit failure must not silently change it. The runtime state and typed issue carry the failure.
- Revert: restore `disable_watching` in the failure paths; the stored value is unchanged until the next failure, so no migration.

### D4 — Degraded watching must not stop index convergence (2026-12-09)

- By: planning agent
- Options: rely on the next open/manual reindex; add a periodic reconcile fallback while degraded.
- Chosen: add a conservative per-root reconcile fallback while degraded, subject to the governor and Pause. The watcher is an accelerator; a production search engine must not silently stop seeing changes when the OS watcher fails. The interval is an internal constant, measured in S5.1, not a new user setting.
- Revert: disable the fallback timer; the normal open/resume reconcile remains.

### D5 — Error classes decide partial vs unavailable (2026-12-09)

- By: planning agent
- Options: treat every watcher error the same; classify by impact.
- Chosen: classify. A permission error inside an included subtree keeps the watcher and marks the root partial; a resource-limit/start-failure/internal error drops the root's watcher and marks it unavailable. Benign loops and missing paths are ignored. This prevents both silent partial coverage and unnecessary watcher loss.
- Revert: revert the classifier; the error-state tests pin the behavior.

### D6 — Pruning is a follow-up optimization, not this fix (2026-12-09)

- By: planning agent
- Options: require exclusion-aware pruning in this plan; fix the correctness/state model first and measure pruning separately.
- Chosen: correctness/state first. Pruning cannot cover loops or errors in included folders, so it cannot be the only fix; bundling a platform-specific watcher rewrite would add risk to a production bug fix. Measure and plan it separately (Q4).
- Revert: none; no pruning code lands here.

### D7 — Record the approval accurately; shared files go through the PR (2026-12-09)

- By: claude-opus-5-5
- Options: keep "approved by the maintainer in issue #213"; record the chat approval.
- Chosen: the review of PR #214 found no approval in issue #213 (it still called the plan a draft). The maintainer then directed implementation in chat, which is recorded as the approval. Per AGENTS.md §4.6, the ADR index row, the CHANGELOG entry, and the maintainer-queue item are shared files: they are proposed in the PR description for the merger to add, not committed here (overrides the "add it to `docs/adr/README.md`" part of S1.1 and S4.5/S5.2).
- Revert: none.

### D8 — Implementation shape (2026-12-09)

- By: claude-opus-5-5
- Chosen: the pure parts (watcher config, classifier, backoff and recovery schedule) live in a new `crates/seeky-engine/src/watcher.rs`, and the issue-list operations in `crates/seeky-engine/src/health.rs`, so they are unit-tested without a filesystem; `engine.rs` only wires them. The Retry action reuses the existing `set_root_watching(id, true)` command, so no Tauri command is added. A watch limit gets its own `resource_limit` kind so the UI can show the limit variant S4.2 asks for. A root watch failure at start (`PathNotFound` for the root itself) is *unavailable*, not benign: the root, not a stale child, is missing.
- Revert: fold the modules back into `engine.rs`; no contract depends on the split.

### D9 — A worker panic raises one worker issue, not one per root (2026-12-09)

- By: claude-opus-5-5
- Options: mark every root degraded (S3.8 wording); raise one watcher issue with no root.
- Chosen: one `internal` watcher issue with no root id, raised when the supervisor catches the panic and cleared once the restarted worker applies a batch or idles for a second. The per-root watchers never stopped (only the batch thread died), so marking every root degraded would show a false per-root state and start per-root retries for watchers that work. Every root is still reconciled (the batch in flight is lost), and the restart backs off 0.1 s, 1 s, 5 s, 30 s.
- Revert: raise per-root issues in `supervise_watch_worker`.

### D10 — Reconcile requests are queued, not dropped (2026-12-09)

- By: claude-opus-5-5
- Options: keep `ReconcileCoordinator::spawn` returning early while a run is active; queue one merged request.
- Chosen: queue it. Before this change a rescan or a fallback reconcile requested during any other walk was silently lost, which would undo the S2.5/S3.7 guarantees. One slot holds the merged scope (the same root stays that root; anything else widens to every root), and the running thread takes it without a gap, so `wait_for_reconcile` waits for both. A paused governor turns it into the existing deferred-to-resume run. Test: `reconcile_requested_during_a_run_is_queued_not_dropped`. This touches `crates/seeky-engine/src/indexing/reconcile.rs`, beside the listed `scheduler.rs`.
- Revert: restore the early return.

### D11 — Retry and lifecycle details (2026-12-09)

- By: claude-opus-5-5
- Chosen: a watcher error that drops the watcher, and any transition into a degraded state, reconciles that root once immediately (events between the failure and its handling may be lost), then on the fallback backoff. The old "reconcile every root on any watcher error" is gone. `index_path` clears a degraded root's state when its watcher starts there, but leaves a partial root (whose watcher still runs) alone. `set_root_watching(id, true)` re-installs a degraded root's watcher, so Retry also works for a partial root, and returns the root even when the watch fails: the failure is the typed issue, the preference stays on.
- Revert: per item, in `engine.rs`.

### D12 — Diagnostics shows the folder name, not the path (2026-12-09)

- By: claude-opus-5-5
- Options: S4.3's truncated path with a reveal; the folder's last path segment only.
- Chosen: the last segment, as the status bar already does (SPEC-0014-R101), so no path reaches the view model or a screenshot of Diagnostics; the card shows the next automatic retry time. An unknown indexing kind keeps the generic "Indexing needs attention"; an unknown watcher kind is dropped.
- Revert: add a reveal control in `DiagnosticsView.tsx`.

### D13 — S5.1 measurement: intervals unchanged (2026-12-09)

- By: claude-opus-5-5
- Measured (Windows 11, release build, warm cache, lexical engine, one temporary uncommitted test): an unchanged reconcile of one root with 2,041 directories and 4,000 files took 13–15 ms over three runs (on NTFS the reconcile may replay the change journal instead of walking). A healthy root never wakes the watch worker (no deadline: a blocking receive). A degraded root wakes it only at its own deadlines: at most 4 retries in the first 43 minutes, then one every 30 minutes, plus the fallback reconcile at 10 min, 30 min, then every 2 h. That cost is negligible, so the ADR-0092 intervals stay. No budget is claimed.
- Revert: n/a.

## Log

- 2026-12-09 — planning agent — plan written after a field investigation: the watcher symlink loop, the silent health write, the misattributed Folders copy, the stale banner, and the persisted watch-off were reproduced and traced to `engine.rs`/`status.ts`/`FoldersView.tsx`. No code changed yet; awaiting ADR/spec review in S1.1–S1.2.
- 2026-12-09 — Copilot — plan approved by the maintainer in issue #213; implementation begins with S1.1. ADR and spec review remain required.
- 2026-12-09 — claude-opus-5-5 — approval record corrected (D7); resumed at S1.1. S1.1–S1.2: ADR-0092 (Proposed), SPEC-0007-R63 (v0.23), SPEC-0014-R36 (v0.30), SPEC-0017-R17 (v0.5) with named tests, all `Open`.
- 2026-12-09 — claude-opus-5-5 — S2.1–S2.5, S3.1–S3.3, S3.5–S3.8: `watcher.rs` (config, classifier, recovery schedule), `health.rs` (typed issues), engine wiring, supervised worker, queued reconciles (D9–D11). SPEC-0007-R63 and SPEC-0017-R17 Implemented: `watcher_safety` 18 integration tests, 16 unit tests, extended `reindex_updates_health_without_a_restart`; `cargo test --workspace` and both clippy runs green.
- 2026-12-09 — claude-opus-5-5 — S3.4, S4.1–S4.5, S5.1, S5.2: typed issues in the desktop view model, watcher copy and Retry on the Folders card, a neutral degraded state, "Live updates limited/off" in the status bar, typed rows in Diagnostics, en/pt strings; SPEC-0014-R36 Implemented (606 unit tests pass); S5.1 recorded in D13. Full green suite passed. Shared-file edits are proposed in the PR description (D7). Plan done; ADR-0092 awaits acceptance at review.
