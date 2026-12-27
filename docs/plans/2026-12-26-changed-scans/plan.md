# A scan that changes is recognized again

- **Status:** done
- **Owner:** llm:claude-opus-5-6
- **Approved:** delegated reviewer, a separate agent that wrote none of it (llm:claude-opus-5-6, ADR-0029), 2026-12-26, after two rounds, with the changes in [D2](#decisions) and [D3](#decisions)
- **Updated:** 2026-12-26
- **Branch:** `plan/2026-12-26-changed-scans`, on top of `plan/2026-12-26-one-release-tool`
- **Records:** ADR-0117 (extends ADR-0096 and ADR-0097); SPEC-0009 v0.14 (R14, R18, R20, R21, R31 to R34 change; R40 and R41 are new; Q8); SPEC-0006 v0.34 (R80 is new: schema 16; R56, R61, and R63 change; the page order of R72 comes from the plan `2026-12-25-search-ranking`)

## Current state

- **Next:** nothing in this plan; the pull request waits for the maintainer
- **Work in progress:** none
- **Verify before continuing:** `cargo test --workspace --test ocr_provenance --test ocr_integration --test ocr_scheduling`
- **Notes for the next agent:** the plan `2026-12-25-search-ranking` changes `crates/seeky-store/src/ocr.rs`, `ocr_lane.rs`, and SPEC-0009 on its own branches; keep the change small

## Context and goal

The search can show text that a scanned document no longer has. The maintainer on 2026-12-26: "This
is wrong. It has to go through OCR again."

The first four were found by the plan
[`2026-12-25-spec-promised-tests`](../2026-12-25-spec-promised-tests/plan.md) (its decision D12
asks for this plan); the others were found by reading the code for this one.

| # | What happens today |
|---|---|
| F65 | Pages that older versions recorded as failed, while the file could not be read, stay without text |
| F66 | A changed scan that is too long for one pass keeps old text: the first pass compares its pages, the next one takes every stored page for a new one |
| F67 | A scan that changes while OCR is off keeps its old text, also after OCR is on again |
| F68 | A scan that loses pages keeps the text of the pages that are gone |
| F112 | When the OCR engine changes, and a scan is too long for one pass, only the pages of the first pass are read by the new engine. The cause is that of F66 |
| F113 | The dates of the old text stay with the file (`files.doc_context` only grows), so a search for an old date still finds it |
| F114 | A scan that changes into a file without any content keeps its old text: the store keeps the recognized pages of every file without text, and only a file with pictures gets OCR |
| F115 | A changed scan that the page reader cannot open, or that has no page left, keeps its old text |
| F116 | A scan that changes while its OCR runs keeps the old text: the new job joins the one that is running, and ends with it |
| F117 | A scan that becomes a text file while its OCR runs can get the old text beside its own: SQLite gives the number of the deleted file to the new one |
| F118 | When page 1 of a longer scan is read again, the dates of the document are in no passage any more, so a search for them does not find it. The plan `2026-12-25-search-ranking` has solved this on its branch (page order, SPEC-0006-R72) |
| F119 | When OCR is turned on again and its engine was still loaded, the scans that changed meanwhile are read only after the next start of Seeky (found in S1.3) |
| F120 | A scan whose pass runs without an engine while OCR comes back is left out of the search for files, and is read only after the next start (found in S1.3) |
| F121 | A changed scan that is renamed before its pass keeps its old text for good: the reading of the renamed file ends without the word "pictures only", so it gets no pass and no search finds it (review of the code) |
| F122 | When PDFium cannot be loaded, each scan looks like a file that cannot be opened, and loses its text (review of the code) |
| F123 | A read error of the store counts as "nothing stored": text of a page that is blank or gone now can stay, and a passage that cannot be read makes a long scan start at page 1 each time (review of the code) |
| F124 | One passage that cannot be read makes the repair of old dates run at each start (review of the code) |
| F125 | A scan that changes while OCR is off, is renamed, and then gets its old name again, is not read when OCR is back: the first rename left "no such file" at the old name (second look at S1.6) |

They have one cause. **The index does not know from which version of the file, and by which engine,
a stored page was read.** It guesses this from the reason of the job (`lanes.rs`, `ocr_step`) and
from a map that is lost with the process.

Done means: a stored page counts only when the index knows that it was read from this version of
the file by this engine. Every other page is compared or read again, and the text of a page that is
different or gone leaves the search.

## Scope and non-scope

- In scope: what is stored about a recognized page, the OCR pass, the search for files that need
  one, and the repair of indexes that have old text already
- Not in scope:
  - the rest of SPEC-0006-R72 of the plan `2026-12-25-search-ranking` (the table of names); only its
    page order is taken over
  - a file that changes into one that cannot be read (damaged, protected): SPEC-0008-R10 keeps the
    earlier version, for text as for scans
  - an engine without an embedding model: its OCR waits for the model, as today

## Approach and rejected alternatives

**What is stored.** `ocr_pages` gets two columns, `source_size` and `source_modified_ns`: the size
and the time of the file from which the page was read, the same two values by which Seeky tells
that a file has changed (`FileSignature`). `NULL` means "not known", for each page of an older
index. The engine of each page is stored already; now it is also read.

**One rule for the pass, without a guess.** The signature is taken before the file is opened. For
each page:

1. A stored page of this signature and this engine counts. The page is not rendered.
2. Any other stored page is compared: the page is rendered, and when its picture and its engine are
   the same, its text stays and it gets the new signature. OCR does not run.
3. Any other page is recognized, and replaces what was stored.

Pages that the file no longer has go with the first commit, and with them their text, vectors, and
rows. The reason of the job, the map `ocr_revalidated`, and `content_may_have_changed` go away.

**Which files get the pass.** One whose last reading ended with "pictures only", as today. Also one
that has recognized pages and whose reading ended with "empty" (F114), or that has no reading job
(a renamed file). The pass then finds no page, or pages that are different, and removes the text. A
file that became damaged or protected is not one of them (SPEC-0008-R10).

**A file that changes during the pass** (F116, F117). Two changes in the store, each inside the
transaction that already runs:

- The pass takes the size and time in the row of the file at its start, and `CommitOcr` carries
  them. When the row says something else by then, or is gone, nothing is written, and the job waits
  and starts again.
- Every commit of a file that is in the index already, a scan or a text, sets the semantic jobs that
  this file has to waiting, whatever their state, and gives them a new number. A job that is running
  then no longer finds itself (`StaleJob`, which exists for this), and one that ended too early runs
  again. An old run never reports the end of the new job: when the path has a waiting job of another
  number, the old one is only given back.

**When OCR is off or cannot run** (no pack, switched off, the engine does not load), rule 2 still
works, because it needs no engine:

- only stored pages that do not count are rendered. One with the same picture keeps its text, its
  engine, and gets the new signature; any other is removed. A page without a stored one is neither
  rendered nor deferred, so the job ends after at most one look at each stored page.
- the file is then stored as `partial_ocred` when some pages are left, and as `image_only` when none
  is. Both are found when OCR comes back (R14). The outcome stays only when
  every page of the file has a stored one; a scan that gained a page is `partial_ocred`, with the new
  number of pages.
- a file that was only copied or touched loses nothing.
- a file whose pages all count is not opened further, as today.

**A file that the page reader cannot open, or without pages** (F115): stored pages of another
version are removed, with an engine or without; pages of this version stay.

**Long scans.** A compared page now is a result that is stored. So the time limit, a pause, the
speed test, and a file that cannot be read any more count from the first page that was rendered, not
from the first that was recognized: the pass ends and stores what it has. Today a scan of 500
unchanged pages is rendered in one go, and a pause throws the comparison away. The limit of pages
still counts only recognized ones.

**Dates.** The pass makes the dates from the text of all pages that the file has after the commit.
The store replaces the old ones, and adds to them only when the file also has text of its own. The
passages get their numbers in the order of the pages, and the first one gets its full-text row and
its vector again when it or the dates changed. This numbering is taken over, with its words and
tests, from the branch of the plan `2026-12-25-search-ranking` (SPEC-0006-R72), without the rest of
that requirement.

Dates that are in an index now and belong to no page any more are repaired once: the step that gave
older scans their dates (SPEC-0006-R56) runs once more, under a new name, over all scans, reads only
stored text, and replaces what differs. It also gives the passages of a scan without a first one
their numbers (F118). It writes only when the dates are still the ones that it read, and a first
passage that needs a new vector gets a job.

**Indexes that have old text already.** The search for files that need OCR, which runs when OCR is
ready, also finds a file with

- a page that another engine read,
- a page of another version than the file (compared by size and whole second, as the check of a
  folder does), or
- a page of an unknown version that failed, or that was read before or in the same second as the
  last reading of the file (`updated_at <= files.indexed_at`): F66 to F68 need a change of the file
  after the page was read.

Only files that get the pass (above) are found, so none is found again and again. The other pages of
unknown version are compared at the next job of their file. A page that was read after the last
reading of its file, and whose file changed during the OCR (F116), cannot be told apart from a good
one; it is compared at the next job too. The plan accepts this: it needs a change within the seconds
of one pass.

**Migration** ([ADR-0117](../../adr/0117-schema-16-waits-for-the-page-check.md)). Schema 16 adds the
two columns, without reading or changing a row. It is one more step of the upgrade that brought
schema 15: the open runs it after a clean stop; after an unclean stop the writer runs it when the
page check has passed, before the lanes start; when it fails, the store stays at its version, and the
step is tried again with the status rows. Until then no OCR work runs: an OCR job is put
off for 30 seconds, without counting an attempt, so that the jobs of other files go on, and the
search for files runs when the upgrade is done. An older Seeky refuses a store of version 16 (SPEC-0006-R6).

**Cost.** A file that did not change: two numbers more for each stored page, nothing rendered. A
changed scan: each page rendered once, as today, and OCR for the pages that differ. After the
update, once: the pages of the files that the third point finds are rendered, in the background,
with the limits that OCR has now. No budget of the search is touched.

Rejected:

- **Remove everything and recognize the file from the start.** The simplest, but a note on one page
  of a scan of 300 pages would cost 300 pages of OCR, and the document would be missing meanwhile.
  R20 promises that only changed pages are read again.
- **A digest of the file at each page.** Exact also for a touched file, but each pass would read the
  whole file, and rule 2 gives the same result.
- **A mark "old" that the commit of a changed file sets** (D12, choice 2). A pass that is running
  at that moment would store pages of the old version without the mark.
- **A better guess in each of the four places** (D12, choice 1).

## Waves

### Wave 1 — No old text of a scan in the search

- [x] S1.1 Schema 16 and its upgrade; ADR-0117; SPEC-0006-R61, R63, R80
- [x] S1.2 The store: a page is written, confirmed, removed, and read with its version; page order
  and dates; the version of the file at `CommitOcr`; the new number of the job; the search for files
  that need OCR; SPEC-0006-R56 and R72 (page order)
- [x] S1.3 The pass: the rule above, also without an engine; which files get it; the guesses go;
  SPEC-0009 v0.14
- [x] S1.4 The one repair of old dates
- [x] S1.6 What the review of the code found: F121 to F125
- [x] S1.5 The rows F65 to F68 and D12 of the older plan, `CHANGELOG.md`, the whole suite, and CI

**Acceptance:** F65 to F68 and F112 to F125 each have a test that failed before; no code of the
engine asks for the reason of a job to decide about a stored page; every check of AGENTS.md §5
passes.

**Tests** (written first):

| Requirement | Test | Where |
|---|---|---|
| SPEC-0006-R80 | `schema_16_adds_the_version_of_a_page_and_is_idempotent` (from 11, 14, and 15; rows unchanged) | `seeky-store`, `schema.rs` |
| SPEC-0006-R80 | `a_v15_store_is_upgraded_after_the_deferred_page_check`, `a_failed_upgrade_to_16_is_tried_again` | `seeky-store/tests/` |
| SPEC-0006-R80 | `no_ocr_runs_before_schema_16`, and the waiting job does not spin | `seeky-engine/tests/ocr_integration.rs` |
| SPEC-0009-R40 | `a_commit_removes_pages_that_are_gone`, `a_confirmed_page_keeps_its_text_and_gets_the_new_version` | `seeky-store/tests/ocr_provenance.rs` |
| SPEC-0009-R40 | `an_ocr_result_of_an_older_file_is_refused` (F116, F117: the row changed; the number belongs to a new file), `a_changed_file_gets_new_semantic_jobs` (scan and text; the old run is running, or ended before the file was read) | same |
| SPEC-0006-R56 | `the_dates_of_a_replaced_text_leave_with_it` (F113); from the other branch: `a_page_recognized_again_keeps_its_place`, `a_new_first_page_makes_only_the_first_passages_again` (F118) | same |
| SPEC-0006-R56 | `old_dates_of_scans_are_repaired_once`, `the_repair_of_dates_leaves_a_file_committed_meanwhile`; `a_start_repairs_the_dates_of_a_scan` in `seeky-engine/tests/ocr_integration.rs` | same |
| SPEC-0009-R41 | `pages_of_an_unknown_version_are_compared_once` (F65; found, compared, not found again; not found: a page read after the last reading, a damaged file) | `seeky-store/tests/ocr_backfill_enqueue.rs` |
| SPEC-0009-R33 | `changed_scan_longer_than_one_pass_is_compared_page_by_page` (F66), `a_new_engine_reads_every_page_of_a_long_scan` (F112) | `seeky-engine/tests/ocr_scheduling.rs` |
| SPEC-0009-R32, R34 | `a_page_of_a_changed_scan_is_rendered_once` (time limit, pause, and unreadable file with unchanged pages) | same |
| SPEC-0009-R14, R40 | `without_an_engine_only_stored_pages_are_compared_and_the_job_ends` (also with an engine that does not load, and with a page more) | same |
| SPEC-0009-R14, R40 | `a_scan_that_changes_while_ocr_is_off_loses_its_old_text_and_is_read_later` (F67; a touched scan keeps its text) | `seeky-engine/tests/ocr_integration.rs` |
| SPEC-0009-R40 | `a_scan_that_loses_pages_loses_their_text` (F68), `a_scan_that_cannot_be_opened_any_more_loses_its_old_text` (F115), `a_scan_without_content_loses_its_old_text` (F114), `a_scan_that_changes_during_its_ocr_is_read_again` (F116) | same |
| SPEC-0009-R14 | `a_scan_that_changed_while_ocr_was_off_is_read_when_it_is_on_again` (F119), `a_scan_is_read_when_ocr_comes_back_during_its_comparison` (F120) | same |
| SPEC-0009-R40 | `a_changed_scan_that_is_renamed_before_its_pass_loses_its_old_text` (F121; also found by the search in an index that has it already), `a_changed_scan_that_gets_its_old_name_again_is_read` (F125), `without_the_page_reader_no_text_is_removed` (F122), `a_read_error_of_the_store_ends_the_pass`, `a_page_without_readable_text_is_read_again` (F123) | `seeky-engine/tests/`, `seeky-store/tests/` |
| SPEC-0006-R56 | `an_unreadable_passage_does_not_repeat_the_repair` (F124) | `seeky-store/tests/ocr_provenance.rs` |
| SPEC-0009-R33 | `resumed_ocr_pass_never_rasterizes_committed_pages`, `changed_identity_or_content_falls_back_to_raster_hash_reuse`, `modified_scanned_pdf_reuses_unchanged_ocr_pages` stay | exist |

## Affected files and modules

- `crates/seeky-store/src/`: `schema.rs`, `status_rows.rs`, `checks.rs`, `lib.rs`, `ocr.rs`, `writer.rs`, `reader.rs`, `jobs.rs`
- `crates/seeky-engine/src/indexing/`: `ocr.rs`, `ocr_lane.rs`, `ocr_store.rs`, `lanes.rs`,
  `scheduler.rs`; `engine.rs` (the repair of dates)
- the tests in the table; `docs/specs/SPEC-0006-*.md`, `SPEC-0009-*.md`
- Public contracts: the SQLite schema (15 → 16), and the types `OcrCommit` and `OcrPageRow` of
  `seeky-store`. No setting, command, event, or text of the app changes.

New requirements, in short:

- **SPEC-0006-R80** schema 16, as in "Migration".
- **SPEC-0009-R40** after the pass that follows a change of a file, the search holds no text of a page
  that is different in this version of the file or gone from it, whether OCR is on or not. Until
  then the text stays. Two cases have no pass: an engine without an embedding model, and a file
  whose format the page reader does not support or for which PDFium is missing.
- **SPEC-0009-R41** a page of an unknown version, as in "Indexes that have old text already".

Changed:

- R14: without OCR, a changed page loses its text. R18: "the previous version is kept" holds for
  pages of the same version of the file. R20: compared by version, engine, and picture. R21: a
  commit replaces dates, and may remove pages. R31: what the search for files finds. R32, R34: from
  the first rendered page. R33: version instead of "content hash", which was never stored.
- Q8: a failed page is tried again when the file or the engine changes. It said that a reindex by
  the user does so, which passes over unchanged files.
- SPEC-0006-R56: the dates of a scan are replaced, not only added to.

## Risks and rollback

- **Merge conflicts** with `2026-12-25-search-ranking`. Its `forget_failures` stays useful: it
  removes failed pages when Seeky learns to read a format better. Its R72 numbers the passages after
  a commit and works with removed pages. Whoever merges second runs the tests of both.
- **Old text for a moment.** Between the change of a file and its comparison the old text can be
  found, as with a text file that waits for its reading. With a long queue this can take longer. It
  ends by itself, and does so after a restart too.
- **More work once after the update**, for the files that may have old text: rendering only.
- Rollback: a revert of the code needs a build that accepts schema 16; the columns can stay unused.

## Open questions

None for the maintainer.

## Decisions

### D5 — What the review of the code changed (2026-12-26)

- By: llm:claude-opus-5-6, after a delegated review of S1.1 to S1.4 (verdict: accept with changes)
- Taken over, all four: F121 to F124, in step S1.6
- F121: a file gets the pass also when its reading ended without an error, as long as it was
  recognized before and has no text of its own. So an index that has such a file already is found too
- F125, which the reviewer found in a second look (verdict: accept), is solved with the same rule
- F122: a page reader that is missing or does not load has an error of its own, and the file has no
  pass. F123: a read error puts the job off, as any other error of the store
- The whole suite then showed two older tests of `two_speed` that had to change.
  `done_job_rearms_on_a_signature_change` asked for the same number of the semantic job; it has a new
  one now, on purpose, and the test counts the rows instead.
  `companions_commit_in_single_transaction_and_emit_job_finished` counted two transactions, but the
  lane hands over the second commit while the first is on its way, and a slow writer joins them
- Two more tests failed once each, on a busy computer, and passed in every later run.
  `cancelled_reconcile_resumes_without_duplicate_jobs` went over its limit of 60 s; the program takes
  about as long as before this plan. `a_job_that_finds_no_room_has_not_failed` could not remove its
  folder, because a file was in use; 48 more runs passed, and the cause is not known
- Revert: —

### D4 — What the pass showed (2026-12-26)

- By: llm:claude-opus-5-6, in the review of S1.3
- F119 and F120 are solved here, because they leave a changed scan without text until a restart
- Accepted: between the last look of a pass at OCR and the end of its job there are some milliseconds
  in which F120 can still happen; the next search for files finds the scan. A scan that an older
  engine read, and that the page reader can no longer open, is tried once at each start; it costs one
  failed open, and a newer page reader may open it
- The page limit of a pass also ends its comparisons. The next pass goes on from there
- A scan whose dates are repaired gets a job for its first vector. That job also compares its pages,
  whose version is not known, so each of these scans is rendered once. A scan that has no recognized
  text any more is not repaired: its dates are in no passage, so no search reads them
- The tests of `ocr_integration` waited 10 s at most, and one that was there before failed once in 20
  runs on a busy machine. The limit is now 120 s; it only ends a test that hangs
- Revert: —

### D3 — What the second review changed (2026-12-26)

- By: llm:claude-opus-5-6, after a delegated review (verdict: accept with changes)
- Taken over, all six: the new number for every semantic job of a changed file, also when it ended
  and also for a text; a scan that gains a page while OCR is off; the wait for schema 16 that does not
  hold up other files; the old run that must not report the end of the new job; the details of the
  repair of dates; a wrong link in ADR-0117
- Revert: —

### D2 — What the first review changed (2026-12-26)

- By: llm:claude-opus-5-6, after a delegated review (verdict: accept with changes)
- Taken over: the file that changes during the pass (F116, F117); the upgrade that waits for the
  page check, with ADR-0117; only files that get a pass are searched for; what the pass does without
  an engine; the page order; the repair of old dates; the comparison that a pause must not throw away
- F114 is solved in the pass, not in the store: the commit of a file without text does not say why it
  has none, and the pass repairs old indexes too
- Revert: —

### D1 — One pull request (2026-12-26)

- By: llm:claude-opus-5-6
- Chosen: no default, budget, or dependency changes. ADR-0058 and ADR-0060 (a pass resumes and never
  renders a finished page) stay as they are.
- Revert: —

## Log

- 2026-12-26 — llm:claude-opus-5-6 — plan written, at the maintainer's direction.
- 2026-12-26 — llm:claude-opus-5-6 — first review: accept with changes, taken over ([D2](#decisions)).
- 2026-12-26 — llm:claude-opus-5-6 — second review: accept with changes, taken over ([D3](#decisions)); the work begins.
- 2026-12-26 — llm:claude-opus-5-6 — S1.1: schema 16. The store tells with
  `StorageEvent::PageVersionsReady` when an upgrade that waited is done; S1.3 needs it. Next:
  S1.2.
- 2026-12-26 — llm:claude-opus-5-6 — S1.2: the store writes, confirms, removes, and reads pages
  with their version, refuses a result of an older file, renumbers the semantic jobs of a file
  that is committed again, replaces the dates of a scan, and keeps pages in order. Until S1.3
  the pass confirms no page, so a page of unknown version can be searched for again, and OCR in
  a store below schema 16 fails when it commits. One existing test now expects `StaleJob`,
  because the commit gives the job a new number. Next: S1.3.
- 2026-12-26 — llm:claude-opus-5-6 — S1.3: a stored page counts only when this engine read it
  from this version of the file; any other is compared or read again, also without an engine.
  The guesses from the reason of the job are gone. OCR waits for schema 16. Found and solved:
  F119 and F120 ([D4](#decisions)). Next: S1.4.
- 2026-12-26 — llm:claude-opus-5-6 — S1.4: the dates of the scans in an existing index are made
  once more from their stored text, one file at a time, and a scan without a first passage gets
  one. Next: S1.5.
- 2026-12-26 — llm:claude-opus-5-6 — S1.6: the four findings of the review of the code are
  solved ([D5](#decisions)). Next: S1.5.
- 2026-12-26 — llm:claude-opus-5-6 — S1.6: the reviewer looked at the step again, accepted it,
  and found F125, which is solved too. The whole suite passed before this last correction (2,986
  tests). Next: S1.5.
- 2026-12-26 — llm:claude-opus-5-6 — S1.5: every check passed at 63a5b80c, here (2,987 tests)
  and in the full CI run 52022283379 on Windows, Linux, and macOS. The rows of the older plan
  and `CHANGELOG.md` are written. Not tried in the installed app with a real scan. Done.
