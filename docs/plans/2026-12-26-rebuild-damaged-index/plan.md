# Rebuild a damaged index from the startup screen

- **Status:** done
- **Owner:** llm:claude-opus-5-6
- **Approved:** maintainer, in chat, 2026-12-26 (with the recommended answers to Q1 to Q3; see D1)
- **Updated:** 2026-12-27
- **Branch:** plan/2026-12-26-rebuild-damaged-index-impl
- **Records:** new ADR (a damaged index is rebuilt on request; it replaces one consequence
  of ADR-0096). Amended: SPEC-0006 R18 and Q10, SPEC-0002 R57, SPEC-0007 R13, SPEC-0014
  R125 and R127. New: one requirement each in SPEC-0006 and SPEC-0014

## Current state

- **Next:** nothing. The check on the built app is in the maintainer queue.
- **Work in progress:** none
- **Verify before continuing:** `cargo test -p seeky-store --test rebuild`
- **Notes for the next agent:** none

## Context and goal

When `seeky.db` has damaged pages, `Store::open` returns `Corrupt { Database }` and the
window says "Seeky could not open the search index." Its only button opens the logs
folder. To use Seeky again, the user has to delete the index by hand. The user guide only
describes how to delete the whole data folder, which also deletes the downloaded models.
ADR-0096 left an action on this screen as a follow-up.

`Store::quarantine_and_recreate` in `crates/seeky-store/src/lib.rs` exists, but only tests
call it, and it is not fit for use. Checked on 2026-12-26 with synthetic stores and the
store crate of 0.7.9:

| Today | Result |
|---|---|
| `quarantine_and_recreate`, then open | no folders, no excluded subfolders, default settings |
| The copy in `quarantine/` | that same open deletes it, so it is no backup |
| Seeky ends after the old files are moved and before the new database exists | the next open makes an empty index without a message |
| An open whose page check fails | leaves no `.database-damaged` marker |

From reading the code: the function does not take `index.lock`. A page that cannot be read
(`SQLITE_IOERR_READ`) makes the open fail with `Sqlite(code)` instead of `Corrupt`, although
ADR-0096 decision 5 counts it as damage. The page check runs before the schema check, so an
older Seeky reports a damaged index of a newer one as damaged and not as newer.

**Done when** one confirmed action on the startup screen gives the user a working index with
the same folders, exclusions, and settings, as long as the damaged file still holds them,
and no interruption can leave a mixed index, or an empty one without a message.

## Scope and non-scope

- In scope: the action and its texts in en and pt; reading what can be kept from the
  damaged file; a safe replacement of the index; a typed reason for a failed start.
- Not in scope:
  - a rebuild that nobody asked for, or one while the engine is open. The health text
    sends the user to the next start;
  - taking vectors, extracted text, or OCR text out of the damaged file (Q3);
  - other failures at the start: an index of a newer Seeky, damaged or not; a lock held
    elsewhere; no access. They keep the screen of today;
  - damage that the page check does not find. The index opens, as today;
  - `seeky.db` with 0 bytes, which opens as a new index without a message. It needs a fix
    of its own.

## Approach and rejected alternatives

### What stays and what goes

| | After the rebuild |
|---|---|
| Files on disk | not touched |
| Folders, with their watch switch and excluded subfolders | kept, read from the damaged file |
| All settings stored in the index: name patterns, source code, OCR, reranking, processor and graphics card, pause, history switch | kept |
| Models, speed measurements, shortcut, start at login, theme, language, logs | kept; they are stored elsewhere |
| Search history | deleted with the old file; SPEC-0002-R57 forbids a copy in the new one |
| Index, extracted text, OCR text, and the embedding cache | deleted, then made again from the files |

The price is time. Keyword search comes back first; the embeddings take longest. At the 44
to 53 passages per second measured on eight CPU cores
([B1](../../benchmarks/results/2026-11-30-b1/report.md),
[B0](../../benchmarks/results/2026-11-30-baseline-b0/report.md)), the 4.6 million passages of
the [large test index](../../benchmarks/results/2026-12-23-large-index-baseline/report.md)
would take 24 to 29 hours.

### The folder list comes from the damaged file

SPEC-0006 Q10 decided against a second file with the folders and asks the user to add them
again when they cannot be read. This plan adds the reading. It is likely to work: with 30
folders and 25 settings, the tables `roots`, `settings`, and `store_meta`, their indexes,
and the schema take 9 pages of 8 KB. The large test index has 1.4 million pages.

- The file is opened read-only without virtual tables (`page_check::open`) and with its
  write-ahead log (WAL). Neither file changes. `immutable=1` would skip the WAL and miss
  the folder that was added last.
- `PRAGMA integrity_check('<table>')` runs on each of the three tables first, 1 ms in all.
  A plain read is not enough. With the page of `roots` destroyed, `SELECT id FROM roots`
  still returned all 30 folders from an index. With one row gone from the table, a full read
  returned 29 folders and no error. The check reports both cases.
- It reads path, date, watch switch, and exclusions. These columns exist since schema v11,
  the oldest one that Seeky still migrates. `extract_recipes` describes the old index and
  stays behind.
- Each `roots.id` must be the BLAKE3 hash of its path, as `insert_root` writes it.
- A folder whose removal is recorded (SPEC-0006-R69) does not come back. An unreadable list
  of excluded subfolders is copied as it is, so the folder stays blocked (SPEC-0007-R70).
- All or nothing. Folders without their exclusions would index what the user had excluded
  (ADR-0101 decision 7). If one of the tables fails, the dialog says so before the user
  confirms, and the new index starts empty.

### One point of no return

When the user has confirmed, Seeky first opens the index once more. The marker makes this
open check every page again: 10 s for the large test index. If the index opens now, for
example because a read error has passed, it is used as it is, and nothing is deleted. Only
an open that fails on damage again starts the rebuild. It holds `index.lock` from the first
to the last step:

1. Refuse if the marker `.database-damaged` is missing. A healthy index has none, and one
   that could not be written is written by the next try.
2. Read what is kept.
3. Write the complete new database as `seeky.db.new.tmp`: schema, folders, settings. It is
   written without a WAL, so all of it is in this one file. Sync it, close it, and read it
   back. An empty one has 512 KB.
4. Make sure that no other program has the old files open (Windows).
5. **Commit:** write the length and the modification time of `seeky.db` into the marker and
   sync it, then rename `seeky.db.new.tmp` to `seeky.db.new`. The finish and every later open
   use `seeky.db.new` only while `seeky.db` is absent or still has this identity (D2).
6. **Finish:** close the memory maps of `index/` that this process still has; delete
   `.clean-shutdown`, `index/`, `seeky.db-wal`, and `seeky.db-shm`; rename `seeky.db.new` to
   `seeky.db`; delete the marker.

Before the commit nothing is deleted. After it, `Store::open` runs the finish before
anything else when it finds both `seeky.db.new` and the marker, so the next open completes
an interrupted rebuild. If the finish fails, for example because a file is locked, the open
reports damage and the screen returns. The dialog then reads the folders from
`seeky.db.new`, and the button only repeats the finish. `seeky.db.new` without the marker,
or a `.tmp` file with its side files, is deleted and never used.

A model of these steps on SQLite files, stopped after each one and then opened, always gave
the complete old index or the complete new one. Two facts make the commit necessary:

- SQLite applies an old WAL to a new database of the same name. In the model, a folder of
  the old index appeared in the new one and `quick_check` said `ok`; the real store was
  reported as damaged again. So the WAL has to go before the rename.
- Without a commit, a stop between those two operations leaves the old database without its
  last changes. After a passing read error it opens as sound, with a folder missing.

`index/` goes before the rename too: a new generation with the same recipe uses the same
component folder and must not find old vectors in it.

### The marker and the old file

- `Store::open` leaves the marker whenever it fails on damage, so it is there when the
  screen offers the rebuild. The finish deletes it last. If Seeky ends just before that, the
  next open checks the new database, which takes milliseconds, and deletes the marker as
  today (SPEC-0006-R61).
- No copy of the damaged file stays (Q2). It holds the text of documents and the search
  history, takes as much space as the index, and nothing in Seeky reads it. During the
  rebuild the disk needs 0.5 MB more; afterwards the space of the old file is free. A user
  who wants a copy can make one before confirming; the guide says how.
- `quarantine_and_recreate` goes away. `Store::open` still deletes a `quarantine/` folder
  that an older version left.

### While the engine is not open

- `seeky-engine` gets two functions that need no `Engine`: `Engine::damaged_index(&config)`
  returns the folders that can be kept, and `Engine::rebuild_damaged_index(&config, …)` runs
  the steps above.
- A failed open ends what it started before it returns. Today a store that is dropped keeps
  `seeky.db` open until its writer thread has emptied its queue, so the rebuild would take
  Seeky itself for another program.
- The startup gate keeps a reason. `await_engine_ready` rejects with
  `{ code: "index-damaged", folders: [...] | null }`, or with `{ code: "failed" }` for
  everything else.
- The new command `rebuild_damaged_index` takes one argument, whether the user agreed to
  start without folders, and no path. It is refused unless the gate failed with
  `index-damaged`, and in the same step it moves the gate back to `Starting`. So a second
  call is refused, and a window that reloads waits. It runs on a worker thread and must not
  ask for `State<Engine>`, which does not exist yet.
- The command runs the open of the start again, then the rebuild if that fails on damage,
  then the open once more, all in the same process. The gate ends as `Ready`, or as `Failed`
  with the reason of the last open. If the rebuild is refused or fails, the command returns
  a code and the gate goes back to `index-damaged`, so the button stays. Today `Ready` and
  `Failed` are final, in the shell and in `nextStartupPhase`.
- After a success the screen waits for `await_engine_ready` again and mounts the app.
- Another open in the same process is possible: `Engine` is only managed on success, and
  `Provisioner::open` holds no lock. Every open already starts a scan of all folders, so
  indexing starts by itself, or when the user resumes it if it was paused.
- If the dialog promised the folders and they can no longer be read, the rebuild is refused
  before the commit (`folders-unreadable`) and the dialog opens in its other form. In the
  opposite case they are kept.

### What can get in the way

| Case | What happens |
|---|---|
| A read error that has passed | the open before the rebuild succeeds; nothing is deleted |
| The user starts Seeky a second time | the first window comes to the front, as today |
| Another process holds `index.lock` | `index-in-use`; nothing is read or changed |
| A backup, a virus scanner, or a database viewer has the files open | tried again for 2 s, then `index-in-use`. On Windows both the rename and the delete fail; before the commit nothing has changed, after it the button or the next start finishes |
| The disk is full | only step 3 needs space: `disk-full`, nothing is deleted, the `.tmp` file goes |
| Exit from the tray, a kill, a power cut | the old index with its marker, or the new one |
| The new index is damaged again | the same screen; the dialog recommends to check the disk |

### What the user sees

The screen gets the button **Rebuild index…** next to **Open logs folder**. It opens the
existing `ConfirmDialog`: the focus is on Cancel, and Escape cancels. The dialog lists up to
ten folders and "and {count} more". Then the screen shows the progress text, and the app
opens in the same window.

| Where | en | pt |
|---|---|---|
| Title | The search index is damaged. | O índice de busca está danificado. |
| Text | Seeky can’t open it, but your files are not affected. Rebuild the index to use Seeky again. | O Seeky não consegue abri-lo, mas seus arquivos não foram afetados. Reconstrua o índice para voltar a usar o Seeky. |
| Button | Rebuild index… | Reconstruir índice… |
| Dialog title | Rebuild the search index? | Reconstruir o índice de busca? |
| Dialog, folders kept | Seeky deletes the damaged index and your search history. Your folders then have to be indexed again. With many files this can take hours; keyword search comes back first. Your files on disk are not touched. Your settings and these folders are kept: | O Seeky exclui o índice danificado e o seu histórico de busca. Depois, suas pastas precisam ser indexadas de novo. Com muitos arquivos, isso pode levar horas; a busca por palavras-chave volta primeiro. Seus arquivos no disco não são alterados. Suas configurações e estas pastas são mantidas: |
| Dialog, folders not readable | Seeky deletes the damaged index and your search history. It can’t read the list of your folders or your settings. Add your folders again afterwards, and check your settings, including what Seeky should ignore. Your files on disk are not touched. | O Seeky exclui o índice danificado e o seu histórico de busca. Ele não consegue ler a lista das suas pastas nem suas configurações. Depois, adicione suas pastas de novo e confira suas configurações, inclusive o que o Seeky deve ignorar. Seus arquivos no disco não são alterados. |
| Advice | If this happens again, check the disk for errors. | Se isso acontecer de novo, verifique se o disco tem erros. |
| Confirm / cancel | Delete and rebuild / Cancel | Excluir e reconstruir / Cancelar |
| Progress | Rebuilding the index… | Reconstruindo o índice… |
| `index-in-use` | Another program is using the index. Close that program and try again. | Outro programa está usando o índice. Feche esse programa e tente de novo. |
| `disk-full` | The disk is full. Nothing was deleted. Free some space and try again. | O disco está cheio. Nada foi excluído. Libere espaço e tente de novo. |
| `rebuild-failed` | Seeky could not rebuild the index. The details are in the local log. | O Seeky não conseguiu reconstruir o índice. Os detalhes estão no registro local. |

The health text of a running Seeky (`folders.health.indexIssue.databaseDamaged`) ends today
with "it does not open a damaged index". Its last sentence becomes "Close Seeky and open it
again. If the index cannot be opened then, Seeky offers to rebuild it." / "Feche o Seeky e
abra-o de novo. Se o índice não abrir, o Seeky oferece a reconstrução." Two pt texts of
the startup screen follow the rest of the app: "índice de pesquisa" becomes "índice de
busca", and "A iniciar o Seeky…" becomes "Iniciando o Seeky…".

### Rejected

- **Connect `quarantine_and_recreate` as it is:** see the table under **Context and goal**.
- **Rebuild without asking:** it costs hours and the search history, and a passing read
  error would start it.
- **A second file with the folder list:** Q1.
- **A database of its own for folders and settings:** it would end this risk, but it moves
  the data of every install because of a rare failure.
- **Restart the process afterwards:** the gate can open the engine again in the same window.
- **SQLite's recovery extension:** one more C component, for rows of unknown content that
  can be made again from the files.

## Waves

All tests are hardware-free. Engine tests use `Engine::open_lexical`. Every wave adds its
line to `CHANGELOG.md`.

### Wave 1 — Damage is reported in one way, and the list can be read

- [x] S1.1 ADR and spec amendments, and their review. In SPEC-0006 also §4.1, §4.5, and
      §5.5; in SPEC-0002 also §11.7 Q2; in SPEC-0014 also the command list in §4.8.1
- [x] S1.2 Store: an open that fails on damage, also on a page that cannot be read, returns
      `Corrupt`, logs the SQLite code, and leaves the marker; a damaged index of a newer
      Seeky is reported as newer
- [x] S1.3 Engine: the same for damage that only the engine meets, for example in `settings`
      or `roots`; a failed open closes the store and its workers before it returns
- [x] S1.4 Store: read folders, exclusions, and settings from a damaged database

**Acceptance:** every open that fails on damage ends in the same typed error and leaves the
marker; a lock, a newer schema, and a denied access do not. What can be kept is read without
a change to the database or its WAL, and a list that is wrong or not complete is refused. An
index without damage opens as before.
**Tests:** store `an_open_that_fails_on_damage_leaves_the_marker`,
`a_page_that_cannot_be_read_is_reported_as_damage`,
`other_open_failures_leave_no_marker`,
`a_damaged_index_of_a_newer_seeky_is_reported_as_newer`,
`folders_and_settings_are_read_from_a_damaged_database`,
`folders_are_read_from_a_damaged_index_of_an_older_schema`,
`a_folder_that_is_only_in_the_wal_is_read`,
`reading_changes_neither_the_database_nor_its_wal`,
`a_damaged_folder_table_is_refused_although_its_index_answers`,
`a_folder_whose_id_does_not_match_its_path_is_refused`,
`an_unreadable_settings_table_keeps_nothing`, `a_damaged_store_meta_keeps_nothing`,
`a_recorded_removal_does_not_come_back`;
engine `damaged_settings_fail_the_open_and_leave_the_marker`,
`a_damaged_folder_list_fails_the_open_and_leaves_the_marker`,
`a_failed_open_leaves_no_file_of_the_index_open`.
Gate: R5. An open without damage does nothing new.

### Wave 2 — The rebuild

- [x] S2.1 Store: write the complete new database next to the old one
- [x] S2.2 Store: commit and finish, with a fail point after each step
- [x] S2.3 Store: the open finishes a committed rebuild and deletes leftovers
- [x] S2.4 Remove `quarantine_and_recreate`; its tests move to the rebuild, and the test names
      in SPEC-0006 and SPEC-0002 change in the same commit
- [x] S2.5 Engine: `damaged_index` and `rebuild_damaged_index` under `index.lock`, with typed
      errors and one log event without names

**Acceptance:** stopped after any step, the next open finds the complete old index or the
complete new one. A healthy index is never replaced. After a rebuild the folders are indexed
again without another action.
**Tests:** store `a_rebuild_keeps_folders_exclusions_and_settings`,
`a_rebuild_copies_no_history`, `a_rebuild_leaves_no_file_of_the_old_index`,
`a_rebuild_changes_nothing_outside_the_data_folder`,
`the_new_database_is_one_complete_file_before_the_commit`,
`a_full_disk_before_the_commit_changes_nothing`,
`a_stop_after_any_step_leaves_the_old_index_or_the_new_one`,
`the_old_wal_never_meets_the_new_database`,
`a_new_database_without_the_marker_is_deleted_and_not_used`,
`an_index_without_the_marker_is_not_rebuilt`,
`a_finish_that_fails_is_reported_as_damage_and_can_be_repeated`,
`a_committed_file_never_replaces_a_database_made_after_it`,
`a_later_damage_report_keeps_what_the_marker_holds`,
`readable_folders_are_kept_although_an_empty_start_was_accepted`,
`a_marker_that_cannot_be_looked_up_deletes_nothing`,
`a_leftover_temporary_database_goes_with_its_side_files`,
`a_quarantine_folder_of_an_older_version_is_deleted`,
`a_file_that_is_not_a_database_is_rebuilt_empty`; engine
`a_rebuild_is_refused_while_another_process_holds_the_index`,
`a_rebuild_is_refused_when_promised_folders_cannot_be_read`,
`a_rebuilt_index_finds_the_files_again`, `excluded_files_stay_out_after_a_rebuild`,
`a_paused_index_stays_paused_after_a_rebuild`,
`an_unreadable_exclusion_list_stays_blocked_after_a_rebuild`,
`the_rebuild_logs_counts_and_no_names`;
Windows only `a_file_held_by_another_program_stops_the_rebuild_before_the_commit`,
`a_file_held_for_a_moment_does_not_stop_the_rebuild`.
Gate: R5. A start looks for two more file names; `startup_open_report` runs before and after
the wave. No search or indexing path changes.

### Wave 3 — The startup screen

- [x] S3.1 Shell: the reason of a failed start
- [x] S3.2 Shell: the command, and a gate that can start again
- [x] S3.3 Screen: states as a pure function, the button, the dialog, and the texts in en/pt
- [x] S3.4 The health text of a running Seeky in en/pt
- [x] S3.5 User guide in en/pt, `docs/architecture/indexing.md` §4, and the manual check for
      the maintainer queue

**Acceptance:** the user gets from a damaged index to the working app in the same window,
with the keyboard alone, in both themes and languages. No other failure shows the action.
Cancel changes nothing.
**Tests:** Rust `startup_gate_names_a_damaged_index`,
`startup_gate_starts_again_only_for_a_rebuild`,
`a_second_rebuild_call_is_refused`, `a_refused_rebuild_can_be_tried_again`,
`a_window_that_reloads_waits_for_the_rebuild`,
`an_index_that_opens_after_all_is_not_rebuilt`,
`the_rebuild_command_is_refused_unless_the_index_is_damaged`,
`every_failure_of_a_rebuild_has_its_code`; frontend
`a_damaged_index_offers_the_rebuild_in_en_and_pt`, `other_failures_do_not_offer_it`,
`the_confirmation_names_the_folders_and_what_is_lost`,
`the_confirmation_says_when_the_folders_cannot_be_read`,
`only_the_second_form_agrees_to_start_without_folders`, `cancel_changes_nothing`,
`a_refused_rebuild_shows_its_reason`, `the_app_mounts_after_the_rebuild`; the command
inventory in `api-boundary.test.ts`. `engine_gate_*` pass unchanged.
Gate: no budget; the app mounts as before when the index opens.
Manual check: with a test data folder, once with pages destroyed in the middle of `seeky.db`
and once with its first pages destroyed.

## Affected files and modules

- `crates/seeky-store/src/`: new `rebuild.rs`; `lib.rs`, `checks.rs`
- `crates/seeky-engine/src/`: new `rebuild.rs`; `engine.rs`
- `apps/desktop/src-tauri/src/lib.rs`; `apps/desktop/src/{startup,api,i18n}`, `App.css`
- tests of these modules; the ADR and specs under **Records**; `docs/user/`, `CHANGELOG.md`

On 2026-12-26 the open branches of the plans `2026-12-25-search-ranking` and
`2026-12-25-spec-promised-tests` change `engine.rs` and `seeky-store/src/lib.rs`, and those of
the first plan also the shell and the text catalogs. Start after they land. They already use
ADR numbers up to 0107, SPEC-0006 up to R72, SPEC-0007 up to R75, and SPEC-0014 up to R134,
so S1.1 takes the next free ones.

Public contracts:

| Contract | Change | Existing installs and callers |
|---|---|---|
| `await_engine_ready` | rejects with an object instead of a text | only `EngineGate` calls it, and it ignores the value today |
| `rebuild_damaged_index` | new command; errors are stable codes, as `network-root-refused` is | none |
| `Engine` | two new functions | no signature changes |
| `Store` | `quarantine_and_recreate` goes; an open can finish a committed rebuild | only tests call it |
| Files in the data folder | `seeky.db.new` and `seeky.db.new.tmp` during a rebuild; the marker also after a failed open | an older version ignores them and reports the damage as today |
| Log | one new event, `index.rebuild`, with counts only | nothing reads it |

There is no schema change, no new dependency, and no new setting. An install sees no
difference until its index is damaged.

## Risks and rollback

- **A good index is deleted.** Three things must hold first: the index failed to open on
  damage twice, the second time after the user confirmed; the marker is there; nobody else
  holds the index. The loss would be time and the search history, never a file of the user.
- **The kept list is wrong:** the check of each table, the hash of each path, and all or
  nothing.
- **The disk is failing:** the new index can be damaged too. The dialog recommends a check.
- **Names in the log:** the event has the outcome, the number of folders and settings, the
  size, and the duration (SPEC-0017-R4).
- Rollback: Wave 3 reverts alone, and the screen is as today. Without Wave 2, a
  `seeky.db.new` that was left is ignored, and the old file reports its damage.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| Q1 | Where does the folder list come from? | (a) from the damaged file; if it cannot be read, the user adds the folders again; (b) also from a small second file that Seeky keeps up to date | (a). The second file helps only when one of about nine pages is damaged. It must follow every change of folders and exclusions, holds paths outside the index, and can bring back a folder that the user removed | Wave 1 |
| Q2 | What happens to the damaged file? | (a) deleted with the rebuild; (b) kept until the new index is complete, then deleted | (a). With (b) a file with document text and search history takes up to the size of the index for hours, and nothing reads it | Wave 2 |
| Q3 | Should the rebuild reuse vectors and OCR text from the damaged file? | (a) no, make them again; (b) yes, in a later plan | (a). It would save most of the hours, but SQLite has no checksum per page, so a wrong vector that looks valid would stay unnoticed. Look again if users report damage | nothing |

Answered on 2026-12-26: (a) for all three (D1).

## Decisions

### D1 — Q1 to Q3: folder list, damaged file, old vectors (2026-12-26)

- By: maintainer
- Options: see **Open questions**
- Chosen: (a) for each. The folder list comes from the damaged file, or else from the user;
  the damaged file is deleted with the rebuild; vectors and OCR text are made again. The
  reasons are the recommendations in the table.
- Revert: Q1 and Q3 can be added later without a change to what this plan builds. Q2 needs
  a new step before the finish and a rule for when the copy goes.

### D2 — What the independent review of S1.1 changed (2026-12-27)

- By: llm:claude-opus-5-6, on the findings of a separate reader (llm:claude-sonnet-5-6)
- A committed `seeky.db.new` could have replaced a healthy database: the finish fails, the
  user deletes the index by hand and an older Seeky makes a new one, the marker stays, and a
  newer Seeky finishes the old rebuild. So the marker holds the identity of the file that
  the rebuild replaces, and any other `seeky.db` is left alone
- An access error is never read as "there is no marker"; the open fails and deletes nothing
- On Linux and macOS the folder is synced between the steps, or a power cut could undo their
  order
- A held `index.lock` is met first by the open that the command repeats. The command returns
  `index-in-use` then, and the button stays
- A later damage report keeps what the marker holds, so it must not truncate the file
- Eleven more tests. No change to what the user sees

### D3 — Nothing of this plan runs while Seeky is idle (2026-12-27)

- By: maintainer (bgeneto) via session directive: the rebuild must not add CPU or energy use
  to an idle Seeky
- So this plan adds no watchdog, timer, polling, file watcher, or thread that outlives a start
  or a rebuild. Damage is recognized only where the database is read anyway: at the open, and
  by the one check after an unclean stop that ADR-0096 already has
- A sound start only looks for file names in the data folder. The failure screen waits for a
  click and asks nothing in the background
- Checked in the review of each wave (no new thread, timer, or loop) and, before the merge, by
  `startup_open_report` before and after, and by the CPU time of an idle Seeky of both versions

### D4 — An open that cannot read its folders or settings fails (2026-12-27)

- By: llm:claude-opus-5-6
- Four reads of the open (provider settings, OCR settings, time of the last indexing, folder
  list) ignored every error, so Seeky could start as if it had no folders. They now fail the
  open with the error as it is; only damage leads to the marker

### D5 — What the code of the rebuild added to the design (2026-12-27)

- By: llm:claude-opus-5-6
- A leftover `seeky.db.new` goes before the marker gets the identity. Otherwise the next open
  would take the leftover for the committed database
- The rebuild itself refuses the index of a newer Seeky, whatever the caller has accepted
- "Is the file free" is asked by opening it with the right to delete it; nothing is deleted
  or renamed for the question. It waits for up to 2 s, only inside a rebuild (D3)

### D6 — What the independent review of the code changed (2026-12-27)

- Text that is not valid UTF-8 did not count as damage, so a rebuild of such an index failed every time.
  It counts now. An exclusion list like that keeps its bytes.
- A new database that went bad before the finish is not used while the old one exists. The folder is
  synced once before the commit. A panic settles the startup gate.
- Accepted as it is: when a finish stops after the old log is gone, and the new database then goes bad
  too, the old one is opened without its last changes. Two failures have to meet for that.
- The ADR is 0123, and the rule R150, not 0122 and R149: `2026-12-27-cpu-or-gpu-badge` reached `main`
  first with those numbers. Commits before this one say 0122 and R149.

## Log

- 2026-12-26 — llm:claude-opus-5-6 — plan written. A second agent checked it against the
  code, and its ten findings are worked in; this does not replace the approval. Next: Q1 to
  Q3.
- 2026-12-26 — llm:claude-opus-5-6 — the maintainer approved the plan with the recommended
  answers (D1). Next: S1.1, after the two plans under **Current state** are in `main`.
- 2026-12-27 — llm:claude-opus-5-6 — the maintainer asked to start and to release it with 0.8.0.
  `main` (f6633d09) is merged; the join had no conflict. Next: S1.1 and S1.2.
- 2026-12-27 — llm:claude-opus-5-6 — S1.2 done (`report_open_failure`, `is_damage`): seeky-store 568
  passed, 0 failed. A reader refused the first text of S1.1; D2 has what changed.
- 2026-12-27 — llm:claude-opus-5-6 — S1.1 done: ADR-0123 and the amendments of SPEC-0002, 0006, 0007,
  and 0014 are accepted by the same reader (llm:claude-sonnet-5-6) after a second reading.
- 2026-12-27 — llm:claude-opus-5-6 — S1.3 done (`OpeningStore`, `from_settings`): seeky-engine 1,118
  passed, 0 failed. No new thread or timer (D3).
- 2026-12-27 — llm:claude-opus-5-6 — S1.4 done (`read_kept`): seeky-store 579 passed, 0 failed. Wave 1 is
  complete; the full suite runs as CI of the branch.
- 2026-12-27 — llm:claude-opus-5-6 — S3.3 and S3.4 done ahead of Wave 2, whose code they do not touch;
  the shell offers nothing yet, so nobody sees the button. The command takes `withoutFolders` and
  rejects with a bare code. An index without folders says so in the dialog.
- 2026-12-27 — llm:claude-opus-5-6 — S2.1, S2.2, and S2.3 done (`rebuild_damaged_store`, `settle`): seeky-store
  597 passed, 0 failed; a stop after each of the nine steps leaves the old index or the new one. CI on
  Linux had refused the set-up of one test of S1.4; repaired here.
- 2026-12-27 — llm:claude-opus-5-6 — S2.4 done: `quarantine_and_recreate` is gone; each of its three tests
  has its proof in the tests of the rebuild. seeky-store 595 passed, 0 failed.
- 2026-12-27 — llm:claude-opus-5-6 — S3.5 done: user guide en/pt, architecture, and the manual check in the
  maintainer queue. Its recipe for damaging a copy was not tried yet.
- 2026-12-27 — llm:claude-opus-5-6 — S2.5 done (`Engine::damaged_index`, `Engine::rebuild_damaged_index`):
  seeky-engine 1,127 passed, 0 failed. The hardware-free tests of S2.1 to S2.3 pass on Linux in CI.
- 2026-12-27 — llm:claude-opus-5-6 — S3.1 and S3.2 done (`startup.rs`): shell 107 passed, 0 failed. CI of
  `f3e52be9` is green on Windows and Linux. While another program holds the index lock, the screen
  keeps the folders that it had (SPEC-0014-R150).
- 2026-12-27 — llm:claude-opus-5-6 — an independent reader refused the code; its findings are repaired (D6).
  Store 600 passed, shell 108 passed, 0 failed.
- 2026-12-27 — llm:claude-opus-5-6 — D3 measured, `main` (`0bfe6a1f`) and this branch (`e61597ed`) at the
  same time on one desktop, release builds. Idle for 300 s with 200 files and the text model
  (`seeky-bench idle`): 15 ms of processor time before, 16 ms after; 0.07 wake-ups a second in both.
  Open (`startup_open_report`, 20 opens each, up to 2,000 files): 4.1 ms and 4.7 ms on average, single
  values from 3 to 8 ms in both. One run on a machine in use. Plan done.
