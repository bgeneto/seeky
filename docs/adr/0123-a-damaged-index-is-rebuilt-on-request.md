# ADR-0123 — A damaged index is rebuilt on request

- **Status:** Accepted (delegated: llm:claude-sonnet-5-6@2026-12-27, ADR-0029)
- **Date:** 2026-12-27
- **Related:** supersedes in part [ADR-0096](0096-background-store-verification.md) (the consequence that nothing in
  the product rebuilds an index with damaged pages); [ADR-0045](0045-local-search-history.md),
  [ADR-0101](0101-user-exclusions.md); SPEC-0002-R57; SPEC-0006-R18 and R82; SPEC-0007-R13; SPEC-0014-R125, R127
  and R150; plan [`2026-12-26-rebuild-damaged-index`](../plans/2026-12-26-rebuild-damaged-index/plan.md)

## Context

When `seeky.db` has damaged pages, the open returns `Corrupt { Database }`. The window says that Seeky could not
open the search index, and its only button opens the logs folder. To use Seeky again, the user has to delete the
index by hand. The user guide only describes how to delete the whole data folder, which also deletes the downloaded
models. ADR-0096 left an action on this screen as a follow-up.

`Store::quarantine_and_recreate` exists, but only tests call it. Checked with synthetic stores on 2026-12-26:

- the store that it makes has no folders, no excluded subfolders, and default settings;
- the next open deletes its copy in `quarantine/`, so it is no backup;
- a stop after the old files are moved and before the new database exists gives an empty index without a message;
- it does not take `index.lock`;
- an open whose page check fails leaves no marker.

The index is derived data: it can be made again from the files. The folders, their exclusions, and the settings
cannot.

## Decision

1. **Only on request, and only after a second failed open.** Seeky rebuilds an index only after the user confirms
   an action on the startup screen. Nothing rebuilds by itself, and nothing rebuilds while the engine is open. The
   action is offered only when the open failed on damage. An index of a newer Seeky, a lock held elsewhere, and a
   denied access do not offer it. After the confirmation Seeky opens the index once more, and the marker makes this
   open check every page. An index that opens now is used as it is, and nothing is deleted. Only an open that fails
   on damage again starts the rebuild.
2. **Damage is reported in one way.** Every open that fails on damage, also on a page that cannot be read and on
   damage that only the engine meets (for example in `settings` or `roots`), returns the same typed error, logs
   the SQLite code, and leaves the marker `.database-damaged`. A failed open closes the store and its workers
   before it returns. A newer schema that can be read is reported as newer, also when the database is damaged. A
   rebuild is refused without the marker.
3. **What is kept and what goes.**

   | | After the rebuild |
   |---|---|
   | Files of the user | not touched |
   | Folders, with their watch switch and excluded subfolders | kept, read from the damaged file |
   | All settings stored in the index, the history switch among them | kept |
   | Models, speed measurements, shortcut, start at login, theme, language, logs | kept, stored elsewhere |
   | Search history | deleted with the old file; no row is copied |
   | Index, extracted text, OCR text, embedding cache | deleted, then made again from the files |

4. **The list comes from the damaged file, all or nothing.** The file is read with its write-ahead log, read-only
   and without virtual tables. Neither file changes. `PRAGMA integrity_check` on `roots`, `settings`, and
   `store_meta` runs first. Every folder ID must be the BLAKE3 hash of its path. A folder whose removal is recorded
   does not come back. An unreadable list of excluded subfolders is copied as it is, so the folder stays blocked.
   If one of these checks fails, nothing is kept: the confirmation says so, and the new index starts empty. If the
   confirmation promised the folders and they can no longer be read, the rebuild is refused before the commit.
5. **One commit point, `seeky.db.new`.** The rebuild holds `index.lock` from the first to the last step.
   - It writes the complete new database as `seeky.db.new.tmp`, without a write-ahead log, syncs it, closes it,
     and reads it back. It makes sure that no other program has the old files open.
   - Right before the commit, it writes the identity of the old `seeky.db` (length and modification time) into the
     marker file and syncs it.
   - **Commit:** it renames the file to `seeky.db.new`. Before this step nothing of the old index is deleted.
   - **Finish:** it closes the memory maps of `index/`; deletes `.clean-shutdown`, `index/`, `seeky.db-wal`, and
     `seeky.db-shm`; renames `seeky.db.new` to `seeky.db`; and deletes the marker.

   The old log and `index/` go before the rename: SQLite would apply an old log to the new database of the same
   name, and a new generation must not find old vectors in its component folder. Where the system allows it (Linux,
   macOS), the data folder is synced after the commit, again after the old log and `index/` are deleted and before
   the last rename, and again before the marker is deleted.
6. **The next open finishes, only for the database that was replaced.** An open that finds `seeky.db.new` and the
   marker runs the finish before anything else, when `seeky.db` is absent or still has the identity in the marker.
   Otherwise, also when the marker holds no identity while `seeky.db` exists, it deletes `seeky.db.new`, nothing
   else, and goes on as without it. So a committed file never replaces a database that was made after it. If the
   finish fails, the open reports damage, and the action only repeats the finish. `seeky.db.new` without the marker,
   and a `.tmp` file with its side files, are deleted and never used. An answer that is not known is not a no: if
   the marker or one of these files cannot be looked up or read, the open fails and deletes nothing.
7. **The marker goes last.** It stays until the finish has put the new database in place. It is synced when it is
   written, and a later report of damage keeps what it holds. Its presence means what it meant before; an older
   version never reads its content.
8. **No copy of the damaged file stays, and the history goes with it.** `quarantine_and_recreate` and its
   `quarantine/` folder are removed. An open still deletes a `quarantine/` folder that an older version left.

## Consequences

- One confirmed action gives a working index with the same folders, exclusions, and settings, as long as the
  damaged file still holds them. An interruption leaves the old index or the new one.
- The price is time. Keyword search comes back first; embeddings take longest. At the 44 to 53 passages per second
  measured on eight CPU cores, the 4.6 million passages of the large test index would take 24 to 29 hours.
- The search history is lost. A user who wants a copy of the damaged file makes it before the confirmation; the
  user guide says how.
- The disk needs about 0.5 MB more during the rebuild. Afterwards the space of the old file is free.
- A disk that is failing can damage the new index too. The confirmation advises to check the disk.
- A damaged write-ahead log can silently give an older list of folders or exclusions: SQLite stops at the first
  frame that does not fit, and the check of the three tables cannot see it. The confirmation shows the folders, so
  the person can compare.
- A later schema step that changes `roots`, `settings`, or `store_meta` must keep this reading correct, for the
  old form too.
- An older version ignores `seeky.db.new` and reports the damage as before. If a stopped finish had already
  deleted the write-ahead log and the read error then passes for that older version, the last changes of folders or
  exclusions can be lost.
- Not covered: damage that the page check does not find, and a `seeky.db` of 0 bytes, which opens as a new index.
- Forbidden: any other code that deletes or replaces a database because of damage.
- No schema change, no new dependency, no new setting. New contracts: the command `rebuild_damaged_index`, a typed
  reason from `await_engine_ready`, the files `seeky.db.new` and `seeky.db.new.tmp`, and the log event
  `index.rebuild`.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Connect `quarantine_and_recreate` as it is | It loses folders and settings, keeps no backup, and can leave an empty index |
| Rebuild without asking | It costs hours and the history, and a read error that passes would start it |
| A second file with the folder list | It helps only if one of about nine pages is damaged; it must follow every change |
| A database of its own for folders and settings | It moves the data of every install because of a rare failure |
| Keep the damaged file until the new index is complete | Document text and history take much disk for hours; nothing reads it |
| Take vectors and OCR text from the damaged file | SQLite has no checksum per page, so a wrong vector would stay unnoticed |
| Delete and create without a commit point | A stop leaves the old database without its last changes, or an empty one |
| Restart the process after the rebuild | The engine can open again in the same window |
| The recovery extension of SQLite | One more C component, for rows of unknown content that can be made again |

## Evidence

Measured with synthetic stores for the plan; no benchmark gate is claimed.

- With 30 folders and 25 settings, the tables `roots`, `settings`, and `store_meta`, their indexes, and the schema
  take 9 pages of 8 KB. The large test index has 1.4 million pages.
- The check of the three tables takes 1 ms. A plain read is not enough: with the page of `roots` destroyed, an
  index still returned all 30 folders, and with one row gone from the table a full read returned 29 without an
  error.
- A model of the steps on SQLite files, stopped after each one and then opened, always gave the complete old index
  or the complete new one.
- Indexing speed: [B1](../benchmarks/results/2026-11-30-b1/report.md),
  [B0](../benchmarks/results/2026-11-30-baseline-b0/report.md); size of the large test index:
  [baseline](../benchmarks/results/2026-12-23-large-index-baseline/report.md).
