# ADR-0092 — Watcher safety, typed health issues, and runtime watch state

- **Status:** Proposed (written under the plan approved by the maintainer on 2026-12-09; accepted when the maintainer approves PR #214)
- **Date:** 2026-12-09
- **Related:** ADR-0005 (incremental watcher), ADR-0012 (minimal UI), ADR-0079 (default exclusions), SPEC-0007 (R27, R61, new R63), SPEC-0014 (R36), SPEC-0017 (R4, new watcher events); plan `2026-12-09-watcher-safety-and-health-issues`

## Context

Issue #213: a root that contains a symlink back to itself made the Folders
panel say "The last indexing run reported an error" while indexing was
succeeding. The cause is the watcher, not the indexer:

- `notify` 9 follows symlinks by default; the indexer's walk does not
  (`WalkDir::follow_links(false)`). The recursive watcher walked the loop and
  reported `symbolic link loop`.
- Every watcher error was written as a raw string into
  `IndexHealth.last_error`, `errors`, and `details`, the fields the UI reads as
  "the last indexing run". Nothing logged it at `WARN`.
- The banner stayed after a successful scan and after the root was removed.
- A watch-start failure wrote `watch_enabled = false` to the store, so a
  transient failure (a USB drive not yet mounted, an OS watch limit) silently
  and permanently turned off the user's preference.
- A lost-event notification (`Flag::Rescan`: inotify queue overflow, Windows
  `ERROR_NOTIFY_ENUM_DIR`, macOS `MustScanSubDirs`) was treated as a pathless
  update and dropped.

P3 (local-first: no paths in logs), P4 (no wasted reconciles), and vision §5.3
(honest, local diagnostics) apply.

## Decision

1. **Watcher construction.** Every root watcher is built from one
   `watcher_config()`: `follow_symlinks(false)` (the indexer's rule) and
   `EventKindMask::CORE` (the engine ignores access events). ADR-0005 stays:
   one recursive `notify` watcher per root.
2. **Typed error classes.** One pure classifier maps a `notify::Error`, the
   root, and its paths to a class, for setup and callback errors alike:
   - *benign* (stale path, stale watch, defensive symlink loop) and *ignored*
     (permission denied under a path ADR-0079 excludes): `DEBUG` log only, no
     health, no reconcile;
   - *partial* (permission denied under an included path): keep the watcher,
     mark the root partial;
   - *resource limit* (`MaxFilesWatch`, `ENOSPC`), *unavailable* (start failed,
     the root itself missing), *internal* (anything else; `InvalidConfig` is
     permanent): drop the root's watcher.
3. **Runtime state, not the preference.** `Root.watch_enabled` is only the
   user's choice. No watcher failure writes it. A degraded root retries
   automatically with a capped backoff (30 s, 2 min, 10 min, 30 min), on app
   open, and when the user asks (the existing `set_root_watching(id, true)`).
   A partial or permanently failed root retries only on open or on request.
4. **Convergence without the watcher.** While a root is degraded, the engine
   reconciles that root on a conservative backoff (10 min, 30 min, 2 h),
   through the scheduler, so Pause and the governor apply. A rescan flag
   schedules an immediate reconcile of its root and sets no health issue. The
   old "reconcile every root on any watcher error" is removed.
5. **Typed health issues.** `IndexHealth` carries a bounded `issues` list of
   `HealthIssue { domain, kind, root_id, root_path, occurrences,
   first_at_unix_s, last_at_unix_s, retry_at_unix_s }`, deduplicated by
   `(domain, root_id, kind)`, at most 32 entries. Domains are `watcher` and
   `indexing`. A watcher issue clears on a successful start or retry, on root
   removal, and when the user turns watching off; a reindex never clears it.
   An indexing issue clears when a run starts and when a batch succeeds.
   `errors` counts only the last index run. The raw `last_error`, `details`,
   and `last_message` strings leave the health payload.
6. **Logging.** One `WARN` `watcher.state_changed` per transition into a
   degraded state, `INFO` `watcher.recovered` on recovery, throttled `INFO`
   `watcher.rescan` and `watcher.fallback_reconcile`, and `WARN`
   `watcher.worker_restarted`. Fields are the root id and the typed kind; never
   a path (SPEC-0017-R4).
7. **Supervised batch worker.** A panic while processing a watch batch is
   caught, logged, followed by a reconcile of every root, and the worker resumes
   after a capped backoff. It does not restart during shutdown.

## Consequences

- A symlinked subdirectory inside a root is no longer watched; it was already
  not indexed. A root is canonicalized when added, so a symlinked root still
  works.
- The health payload changes shape. The bundled UI is its only consumer and
  ships with the engine, so no compatibility shim is kept.
- A permanently unwatchable root costs a reconcile every 2 h at most, and
  retries on a capped backoff. Both are internal constants, not settings.
- Forbidden from now on: writing a watcher error into an indexing field;
  persisting `watch_enabled = false` on a failure; logging a path from the
  watcher; treating a rescan flag as an ordinary event.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Only `with_follow_symlinks(false)` | Leaves the wrong copy, the stale banner, the silent failure, and the persisted watch-off. |
| A per-directory watch manager that prunes excluded folders | Large, platform-specific, with rename races; no measured deficit yet. Pruning cannot fix a loop or a permission error in an included folder. |
| A new watcher crate | `notify` 9 already exposes the configuration and the typed errors. |
| Ignore every watcher error | Hides resource limits and permission errors: a silently incomplete watch. |
| Persist health issues | Health describes the running process; persisted warnings go stale. |

## Evidence

Field investigation in the plan's Context; the S5.1 measurement in the plan's
Log.
