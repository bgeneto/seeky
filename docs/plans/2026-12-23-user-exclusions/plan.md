# Let the user exclude subfolders and name patterns

- **Status:** done
- **Owner:** llm:claude-opus-5-6@user-exclusions
- **Approved:** maintainer (bgeneto) via session directive, 2026-12-23
- **Updated:** 2026-12-23
- **Branch:** plan/2026-12-23-user-exclusions
- **Records:** ADR-0101 (new: user exclusions), SPEC-0007 R69 to R71 (new), SPEC-0014 R128 and R129 (new: the two controls), SPEC-0006 R70 (new: use of `roots.exclusions`)

## Current state

- **Next:** nothing; the manual check waits in the maintainer queue.
- **Work in progress:** none
- **Verify before continuing:** `cargo test -p seeky-engine --test user_exclusions`
- **Notes for the next agent:** the plan for event-driven lanes changes the same
  `scheduler.rs` and `engine.rs` and starts from here.

## Context and goal

Every changed file under a folder costs a read, an extraction, index writes, and
embeddings. A user who adds a whole drive also gets its temporary folder, where
builds and programs write all day. The exclusions of ADR-0079 are fixed in code, do
not cover such a folder, and cannot be changed. That ADR already names a per-root
configuration as possible future work.

**Goal:** the user excludes a subfolder with a folder picker, or files and folders by
a name pattern, and Seeky neither indexes nor processes them from then on.

## Scope and non-scope

- In scope: excluded subfolders per folder; one list of patterns for all folders; a
  preview of what leaves the index; removal and return of the files; `Temp` and `tmp`
  directly under the root of a drive as new fixed exclusions.
- Not in scope: regular expressions; negated patterns (`!name`); switching off the
  fixed exclusions of ADR-0079, which protect secrets; reading `.gitignore`; a
  different pattern list per folder.

## Approach and rejected alternatives

### Pattern rules

Patterns are globs, matched without regard to case against the path below the folder.

| Pattern | Excludes |
|---|---|
| `thumbs.db`, `.venv` | a file or folder of that name at any depth |
| `.venv/` | only a folder of that name, with its content |
| `*draft*` | names that contain `draft`, at any depth |
| `*/thumbs.db` | the same as `thumbs.db` |
| `*/.kilo/*` | everything in any folder named `.kilo` |
| `/Temp/` | only the folder `Temp` directly under the added folder |
| `docs/old/` | that folder path at any depth |

- `*` matches any characters inside one path segment and `?` matches one. A leading
  `*/` or `**/` means any depth. A trailing `/*` or `/**` means the content.
- `\` and `/` are the same. Surrounding spaces and empty lines are dropped.
- A pattern that excludes a folder excludes everything in it.
- Refused with a reason: a pattern without any letter or digit (`*`, `*.*`, `/`), a
  `..` segment, an absolute path, more than 256 characters, or more than 200 patterns.
- The matcher is our own small, non-backtracking function, as ADR-0079 did for its
  name rules. It is compiled once per change of the settings, not per file.

### One decision point

`ExclusionSet` holds the fixed rules, the patterns, and the subfolders of each root.
Every entry point of SPEC-0007-R61 asks it: `scan_root`, the reconcile, the watcher
(`is_excluded`), `rename_event`, `class_of_rel_path`, and `prepare_file`. A lane checks
again when it claims a job, so a file queued before the change is not processed. The
set is replaced as a whole, so one check never sees half a change.

### Storage

- Subfolders: a JSON array of relative paths in `roots.exclusions`. The column exists,
  so there is no migration. `NULL` means none.
- Patterns: the setting `index.exclude_patterns`, a JSON array. Absent means none.
- An unreadable value is logged without its content and is shown as an error. It must
  not count as "no exclusions", which would index what the user had excluded.

### Applying a change

The worker behind the file-class switches (`class_change.rs`) already queues or
removes many files in small batches, lets the last value win, and leaves an
interrupted sweep to the next reconcile. Exclusions use the same worker.

- Added: matching files leave the index in batches. No file on disk is touched.
- Removed: one reconcile of the folders concerned finds the files again. The embedding
  cache avoids new embeddings within its grace period.

### Interface

- **Local Files**, per folder: "Ignored subfolders", with a folder picker and a list.
  A path outside the folder, or the folder itself, is refused.
- **Settings**: "Ignore by name", one pattern per line, with three examples.
- Before saving, both show how many indexed files would leave the index and up to ten
  of them. The count reads stored paths, not the disk. Zero needs no confirmation.

### Limits that the documentation states

- Windows reports changes for the whole added folder. Changes in an excluded
  subfolder still arrive and are dropped by path, before any file access. A large
  burst can still overflow the buffer and cause a walk; that walk skips the subfolder.
- Linux watches each directory. S3.3 finds out whether the watcher library can leave
  excluded directories out. If not, they are dropped as on Windows.

### Rejected

- **Regular expressions:** a small mistake excludes far too much, `\` conflicts with
  Windows paths, and the examples that the maintainer gave are globs.
- **`Temp` at any depth:** it would hide a user's folder of that name without notice.
- **The `globset` or `ignore` crate:** a new dependency for a small rule set. To be
  reconsidered if S1.2 needs more than the table above.

## Waves

### Wave 1 — Rules and storage

- [x] S1.1 ADR, spec amendments, and their review
- [x] S1.2 Pattern parser and matcher in `exclusions.rs`, with a microbenchmark
- [x] S1.3 Store: read and write `roots.exclusions`; the setting for the patterns

**Acceptance:** every row of the pattern table is a test; an index of 0.7.8 opens
unchanged and reports no exclusions.
**Tests:** `each_documented_pattern_matches_as_documented`,
`separators_and_case_do_not_matter`, `patterns_that_exclude_everything_are_refused`;
properties `matching_never_panics` and `a_folder_match_covers_everything_below`;
`exclusions_survive_a_restart`, `unreadable_exclusions_are_an_error_not_an_empty_list`,
`an_index_without_exclusions_opens_unchanged`.

### Wave 2 — Engine

- [x] S2.1 `ExclusionSet` at every entry point, still with the fixed rules only
- [x] S2.2 Subfolders and patterns in the set, and the check when a job is claimed
- [x] S2.3 Apply a change in the background; `Engine` calls to list, preview, and set
- [x] S2.4 `Temp` and `tmp` directly under the root of a drive

**Acceptance:** an excluded file creates no job, row, or filename entry by any way in;
taking an exclusion back brings every file back; search keeps answering meanwhile.
**Tests:** `every_entry_point_refuses_an_excluded_path`,
`a_rename_into_an_excluded_folder_removes_the_entry`,
`a_rename_out_of_an_excluded_folder_indexes_the_file`,
`a_queued_file_is_not_processed_after_its_exclusion`,
`taking_an_exclusion_back_restores_the_files`,
`an_interrupted_exclusion_is_finished_at_the_next_start`,
`the_preview_counts_what_the_change_removes`,
`only_a_temp_folder_at_a_drive_root_is_excluded`. The existing `exclusions_r61` tests
pass unchanged. Gate: I4 and the scan rate do not get worse (`seeky-bench`, with 0 and
200 patterns).

### Wave 3 — Interface and watcher

- [x] S3.1 Commands, TypeScript wrappers, and "Ignored subfolders" in **Local Files**
- [x] S3.2 "Ignore by name" in **Settings**, with the preview and the messages in en/pt
- [x] S3.3 Linux: leave excluded directories out of the watch, or record why not
- [x] S3.4 User docs in en/pt, changelog, manual check in the maintainer queue

**Acceptance:** both controls work with the keyboard, in both themes and languages;
10,000 changes in an excluded folder create no job and read no file.
**Tests:** `the_confirmation_names_the_number_of_files`,
`a_refused_pattern_shows_its_reason`, `a_subfolder_outside_the_folder_is_refused`;
engine `a_burst_in_an_excluded_folder_creates_no_work`.

## Affected files and modules

- `crates/seeky-engine/src/`: new `exclusions.rs`, `indexer.rs`, `watcher.rs`,
  `class_change.rs`, `engine.rs`, `indexing/{ingress,reconcile,scheduler}.rs`
- `crates/seeky-store/src/`: root queries and commands (no schema change)
- `apps/desktop/src-tauri/src/`, `apps/desktop/src/{api,indexing,settings,i18n}`
- the ADR and specs under **Records**, `docs/user/`, `CHANGELOG.md`

Public contracts: new `Engine` calls and Tauri commands, one new setting key, and a
column that gets its first use. An existing install sees no change until the user adds
an exclusion, except S2.4: files in `Temp` or `tmp` directly under an added drive leave
the index. An older version ignores both values and would index the files again.

## Risks and rollback

- **A pattern removes more than intended:** the preview and the refused patterns; the
  files on disk are never touched, and taking the pattern back restores the entries.
- **An entry point is forgotten:** an excluded file comes back. One decision point and
  one test over all entry points.
- **Slower scans:** compiled patterns and the microbenchmark of S1.2.
- **Private names in logs:** patterns and subfolders are logged as counts only.
- Rollback: Wave 3 reverts alone. Reverting Wave 2 indexes the files again.

## Open questions

None.

## Decisions

### D5 — Findings of the review of the code (2026-12-23)

- By: llm:claude-opus-5-6, after a read-only review of the diff (llm:claude-sonnet-5-6),
  which found nothing that blocks
- Fixed: a saved list that is readable again releases the held jobs at once
  (`ReleaseDeferredJobs`); a subfolder name with `\` outside Windows no longer makes its
  list unreadable; the confirmation counts no file of a folder that stays blocked, and
  counts those that a new list would release for removal; Greek final sigma; a wait keeps
  the paths that an interrupted sweep did not remove; the pattern field is read-only while
  it is saved.
- Left: in a folder whose list is unreadable, a deleted file that the watcher reports as
  changed leaves the index with the first reconcile after the list is readable.
- Revert: not needed

### D4 — Linux keeps watching excluded directories (2026-12-23)

- By: llm:claude-opus-5-6
- Found: `notify` 9.0.0 adds the subdirectories of a recursive watch by itself and has no
  filter for them, neither in its configuration nor in its inotify backend.
- Options: walk the tree and add one non-recursive watch per directory ourselves; ask for
  a filter upstream; drop the events by path, as on Windows and macOS
- Chosen: drop the events by path. An excluded change still costs one path comparison and
  creates no job, and an excluded directory still uses one inotify watch. Our own tree of
  watches would have to repeat what the library does for new and moved directories.
- Revert: when the library offers a filter, pass `RootExclusions` to it

### D3 — Findings of the review of ADR-0101 (2026-12-23)

- By: llm:claude-opus-5-6, after the delegated review (llm:claude-sonnet-5-6)
- Chosen: all of them. While a list is unreadable, waiting jobs are held, a health issue
  says so, and the save of a valid list reconciles what was blocked. An interrupted change
  is finished from the stored paths, so also for an offline folder. The `Temp` rule is a
  requirement of its own (R71), so R61 stays as implemented.
- Also found in the code: a folder rename moves all rows first, so files that land under
  an exclusion must be removed afterwards; two added folders may overlap.
- Revert: a superseding ADR

### D2 — `Temp` directly under a drive (2026-12-23)

- By: the maintainer, with the approval of this plan
- Options: excluded by default, also for existing installs; only for newly added
  folders; not excluded
- Chosen: excluded by default, also for existing installs; the changelog says so
- Revert: a new decision

### D1 — Subfolders and patterns (2026-12-23)

- By: the maintainer
- Options: only subfolders; subfolders and patterns with partial matches
- Chosen: both. The author proposes globs in place of regular expressions, since the
  examples given are globs; the maintainer confirmed that with the approval
- Revert: a new decision

## Log

- 2026-12-23 — llm:claude-opus-5-6 — plan written.
- 2026-12-23 — llm:claude-opus-5-6 — approved by the maintainer; not started.
- 2026-12-23 — llm:claude-opus-5-6 — S1.1: ADR-0101 and the spec amendments, accepted with changes by a delegated review; next S1.2.
- 2026-12-23 — llm:claude-opus-5-6 — S1.2: pattern parser and matcher; per path 137 ns with 200 plain names and 3.2 µs with 200 mixed patterns (release build, one run).
- 2026-12-23 — llm:claude-opus-5-6 — S1.3: `roots.exclusions` is read and written, an unreadable list is its own value; the patterns setting uses the same `SavedList` form under `index.exclude_patterns` and is read by the engine in S2.2.
- 2026-12-23 — llm:claude-opus-5-6 — S2.1: the scan, the reconcile, the watcher, the renames, the ingress gate and the class sweep ask one `RootExclusions`, still with the name rules of R61; `exclusions_r61` unchanged, 805 engine tests pass. `class_of_rel_path` and `prepare_file` keep the name rules of their own as a second line.
- 2026-12-23 — llm:claude-opus-5-6 — S2.2: patterns and subfolders in the set; a claimed job of an excluded path leaves no job and no entry; an unreadable list holds the jobs of its folder, skips it in the reconcile, and raises `exclusions_unreadable`. Tests `user_exclusions` (6) with a counting extractor: excluded files are never read, and 10,000 changes in an excluded folder make no commit. The tests that change the lists while the engine runs come with S2.3.
- 2026-12-23 — llm:claude-opus-5-6 — S2.3: `Engine::exclusions`, `preview_exclusions`, `set_exclusions`; the class-change worker removes by stored paths in batches of 32, then the changed folders are reconciled. `index.exclusions_sweep_pending` marks an unfinished change, so it also ends for a folder that is offline. 14 tests in `user_exclusions`.
- 2026-12-23 — llm:claude-opus-5-6 — S2.4: `Temp` and `tmp` directly under a root without a parent folder. Gate of Wave 2 (harness of I4, 20,000 small files in 800 folders, startup reconcile without changes, five alternating runs, release build): before this plan 41 ms (34 to 48), with 0 patterns 32 ms (all runs), with 200 mixed patterns 48 ms (44 to 57). The scan is not slower without patterns; 200 patterns cost about 0.8 µs per file. The budget is 5 s for `sdc-s`, which is not on this machine.
- 2026-12-23 — llm:claude-opus-5-6 — S3.1: `get_exclusions`, `preview_exclusions`, `set_exclusions`; one controller for both screens; "Ignored subfolders" on each folder card; own copy for `exclusions_unreadable`. 7 new frontend tests.
- 2026-12-23 — llm:claude-opus-5-6 — S3.2: "Ignore by name" under **Search and index** in Settings: one pattern per line, saved by its button, with three examples. Both controls were looked at in a browser with a scripted engine, in light and dark and in en and pt. 4 new frontend tests.
- 2026-12-23 — llm:claude-opus-5-6 — S3.3: Recorded why not (D4): the watcher library has no filter for a recursive watch.
- 2026-12-23 — llm:claude-opus-5-6 — S3.4: User docs in en and pt, changelog, manual check queued.
- 2026-12-23 — llm:claude-opus-5-6 — done: every check of AGENTS.md §5 is green on Windows (2,779 Rust and 640 frontend tests; the `hw-tests` were compiled, not run); the code was reviewed and the findings fixed (D5). Not done: the manual check in the app, and I4 on `sdc-s`.
