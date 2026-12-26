# The tests that the specs promise: indexing, providers, installation, release

- **Status:** done
- **Owner:** llm:claude-opus-5-6
- **Approved:** maintainer (bgeneto) via session directive, 2026-12-26
- **Updated:** 2026-12-26
- **Branch:** plan/2026-12-25-spec-promised-tests (one pull request per wave)
- **Records:** no new ADR. Amendments: SPEC-0007 (§4.5, §4.6, §5.2, §5.3, §5.6, §5.8, §5.9,
  R9, R12, R20, R21, R22, R27, R33, R36, R39, R41, R42, R63, R64, R70, R72, R73, R74, R75),
  SPEC-0008 (§5.9, R3, R4, R36), SPEC-0009 (§5.6, R13), SPEC-0012 (§6.1), SPEC-0013 (R23),
  SPEC-0015 (R2, R6, R11, R20, R26, R28, R30, R33, R34, R35, §4.1, §5.1, §5.3).
  Only test names: SPEC-0002 (R19, R22, R61, R62), SPEC-0006 (R53, R59), SPEC-0009 (R36),
  SPEC-0010 (R17), SPEC-0011 (R32)

## Current state

- **Next:** nothing. The findings F5, F11, F82, and F88 go on in the plan `2026-12-26-one-release-tool`
- **Work in progress:** none
- **Verify before continuing:** `python tools/spec-tests/spec_tests.py --check`
- **Notes for the next agent:** the other 37 lines of `known-missing.txt` and
  `crates/seeky-search` belong to the plan `2026-12-25-search-ranking` (pull request 234).
  Line numbers in this file are of commit `e064e169`.

## Context and goal

`tools/spec-tests/known-missing.txt` lists 84 tests that the specs name as the proof of a
requirement marked `Implemented`, and that do not exist. The plan `2026-12-25-search-ranking`
takes 37 of them. This plan takes the other 47: 20 of SPEC-0007 (indexing), 6 of SPEC-0012
(providers), 3 of SPEC-0013 (installation), and 18 of SPEC-0015 (release).

Where there is no test, a defect can hide. To sort the 47 lines, each requirement was read
next to the code, and that alone found the defects of
[What the reading found](#what-the-reading-found). Two of them reach the user:

1. **Reindex can empty the index of a folder.** When the folder is out of reach (an external
   disk that is not plugged in, a network share that is down), the **Reindex** button removes
   all its files from the index. Seen in a throwaway test: 3 files before, 0 after. The files
   themselves are not touched, but the folder has to be indexed again.
2. **The released program obeys variables made for tests.** Six environment variables change
   how it works, and `SEEKY_STORE_FAIL_POINT` stops it in the middle of a write.

**Done when** the four specs have no line left in `known-missing.txt`, or a line that stays
has a new approved reason; every check of `AGENTS.md` §5 passes; and the pull requests list
the defects that the tests found.

## Scope and non-scope

- In scope: the 47 lines; the defects that they or the reading show in the same code; the
  checker, where it reads a spec wrongly.
- Not in scope: the 37 lines of the search plan; writing the missing test of SPEC-0008-R4
  (F13), which S1.4 puts in the list; the future of `tools/seeky-release` (question 3); runs on
  an NPU (maintainer queue).

## The 47 lines

| Kind | Lines | Meaning |
|---|---:|---|
| write | 34 | no failure is expected, but only the test will tell |
| write, fails | 7 | the reading shows that the code or the workflow breaks the requirement |
| other name | 2 | the test exists; the spec names it wrongly |
| checker | 2 | the requirement is `Open`; the checker reads the table wrongly |
| device | 1 | needs hardware that the maintainer or a tester has |
| question | 1 | depends on [question 1](#open-questions) |

The four lines whose reason was "inspection, not a code test" (42, 43, 44, 47) become tests
that read the workflow file ([D1](#decisions)).

| # | Requirement and test | Kind | What the test proves, or what exists | Step |
|---:|---|---|---|---|
| | **SPEC-0007, indexing** | | | |
| 1 | R9 `job_enqueue_is_idempotent_per_path_lane_and_generation` | other name | `job_rows_are_keyed_by_root_path_lane_and_generation` | S1.1 |
| 2 | R9 `active_and_building_generations_hold_separate_jobs` | write | one file, two generations, two jobs; the end of one leaves the other | S2.2 |
| 3 | R9 `done_job_rearms_on_a_signature_change` | write | the same file again changes nothing; a changed file reuses its row | S2.2 |
| 4 | R11 `bulk_jobs_run_between_user_work` | write | user work goes first, and the first scan still advances (fake clock) | S2.2 |
| 5 | R12 `cancelled_lane_resumes_without_rework` | write | cancel, close, open: only the rest is done. The test of today stays in one session | S2.3 |
| 6 | R14 `index_status_reads_no_user_files` | write | a counting extractor sees no read | S2.5 |
| 7 | R16 `fast_commit_uses_one_writer_transaction_per_batch` | write | a reader sees all parts of a file or none | S2.5 |
| 8 | R20 `pipeline_backpressure_is_bounded` | write | property: the work in flight does not grow with the number of files | S2.6 |
| 9 | R22 `cache_hit_skips_inference` | other name | `no_inference_on_hit` | S1.1 |
| 10 | R35 `indexer_progress_events_carry_ids_and_counts_only` | write | every kind of event, so that a new kind does not compile without a decision | S2.7 |
| 11 | R36 `pipeline_errors_are_typed_without_free_text` | write | every kind of error, in the same way | S2.7 |
| 12 | R36 `unreadable_and_vanished_files_yield_typed_outcomes` | write | a reason for each case, no panic | S2.16 |
| 13 | R39 `indexer_spans_contain_no_sentinels` | write | the test of today misses file names, the data folder, and the semantic lane | S2.8 |
| 14 | R39 `v1_index_progress_payload_is_the_only_path_bearing_event` | write | `only_the_v1_payloads_may_carry_a_path`: the health of the index names a folder too (F53), and no other event carries a path | S2.7 |
| 15 | R41 `index_path_runs_through_the_scheduler_and_is_single_flight` | write | the test of today does not look at the scheduler | S2.3 |
| 16 | R41 `cancel_indexing_cancels_the_scope_and_unblocks_index_path` | write | the call returns, and the rest stays pending | S2.3 |
| 17 | R42 `deleted_file_is_absent_from_the_next_snapshot` | write | name, words, and vectors leave together | S2.4 |
| 18 | R42 `removal_bypasses_the_ingress_gate` | write | a file of a kind that is switched off can still be removed | S2.4 |
| 19 | R42 `removal_finishes_pending_jobs_as_vanished` | write | in every lane | S2.4 |
| 20 | R7 `mode_change_keeps_model_and_generation` | write | every change of mode | S2.2 |
| | **SPEC-0012, providers** | | | |
| 21 | R3 `gate_r3_peak_rss_with_accelerator` | checker | belongs to R25, which is `Open` | S1.2 |
| 22 | R6 `gate_r6_warm_start_with_compiled_cache` | checker | belongs to R26, which is `Open` | S1.2 |
| 23 | R6 `npu_parity_gate_on_real_device` | device | needs an Intel NPU; ADR-0038 leaves it for after 1.0 | S1.3 |
| 24 | R7 `search_succeeds_when_every_accelerator_fails` | write | failure at load, in the comparison with the CPU, and while it runs | S3.1 |
| 25 | R12 `provider_change_does_not_change_space_recipe` | write | in the engine: model, variant, and generation stay. The tests of today see only parts of it | S3.1 |
| 26 | R12 `provider_change_keeps_ranked_output_within_parity_tolerance` | write | the same order after a change of provider | S3.1 |
| | **SPEC-0013, installation** | | | |
| 27 | R23 `adr_0007_is_marked_deprecated` | write | in the ADR and in the index | S3.2 |
| 28 | R27 `no_account_or_key_prompt_in_provisioning` | write | in the code and in the texts of the screen | S3.2 |
| 29 | R29 `no_self_update_of_app_binary` | write | in the code, the settings of Tauri, and the dependencies | S3.2 |
| | **SPEC-0015, release** | | | |
| 30 | R2 `installer_contains_no_model_weights_or_ir` | write | nobody looks inside the installers today (F3) | S4.5 |
| 31 | R2 `installer_excludes_development_tooling` | write | the same | S4.5 |
| 32 | R6 `release_notes_state_system_requirements` | write, fails | F8 | S4.2 |
| 33 | R11 `artifacts_contain_no_build_paths_or_wall_clock_timestamps` | write, fails | F4 | S4.5 |
| 34 | R11 `release_workflow_builds_twice_for_comparison` | question | F5 | S4.7 |
| 35 | R12 `installer_and_asset_signatures_are_distinct` | write | the signature of an installer never makes the program trust a download | S4.1 |
| 36 | R14 `release_notes_state_signature_status` | write | the notes say which files are signed and which are not | S4.2 |
| 37 | R20 `built_artifact_has_no_update_or_release_manifest_fetch` | write | F3 | S4.5 |
| 38 | R24 `release_notes_claims_match_reports` | write, fails | F8 | S4.2 |
| 39 | R25 `cargo_deny_licenses_green_at_tag` | write | the CI that a tag asks for includes the check of licenses | S4.1 |
| 40 | R26 `deny_ignores_have_justification_and_expiry` | write, fails | F9 | S4.6 |
| 41 | R30 `dev_overrides_absent_from_release` | write, fails | F2 | S4.4 |
| 42 | R33 `tag_push_publishes_verified_artifacts` | write | draft, upload, download again, compare, and only then publish | S4.1 |
| 43 | R33 `release_workflow_fails_closed` | write | a failed check stops the release; a public release is never replaced | S4.1 |
| 44 | R33 `build_jobs_have_read_only_tokens` | write | only the job that publishes can write | S4.1 |
| 45 | R34 `release_requires_green_ci_at_tag` | write, fails | F7 | S4.3 |
| 46 | R34 `builder_images_are_pinned_and_recorded` | write, fails | F6 | S4.3 |
| 47 | R34 `tag_workflow_blocks_on_red_ci` | write | without a green run of CI, nothing is built | S4.3 |

## What the reading found

*Run* means that it was seen happening. *Read* means that the code says so, and the test
will confirm it. "Release 0.7.9" is the program file that the release workflow built.

| # | Found | How | Goes to |
|---|---|---|---|
| F1 | **Reindex** empties the index of a folder out of reach. It walks the folder in its own way and removes what it did not see (`scheduler.rs:1851`). The automatic check of the same folder refuses this case (`reconcile.rs:1113`, SPEC-0007 §7 Q11). A subfolder that cannot be read loses its files in the same way | run | S2.1 |
| F2 | The released program obeys `SEEKY_STORE_FAIL_POINT`, `SEEKY_HIGH_DF_RATIO`, `SEEKY_HIGH_DF_MIN_PASSAGES` (`seeky-store/src/lib.rs:1688`), `SEEKY_ANALYZER_POLICY`, `SEEKY_CHUNK_PROFILE` (`engine.rs:3079`, `3171`), and `SEEKY_INDEX_BATCH_SIZE` (`seeky-core/src/infer.rs:676`) | read; the names are in release 0.7.9 | S4.4 |
| F3 | Nothing looks inside the installers before they are published | read | S4.5 |
| F4 | The program file carries the time of its build, which R11 forbids | run, on release 0.7.9 | S4.5 |
| F5 | The release builds once. R11 says that it builds twice and compares | read | question 1: the plan `2026-12-26-one-release-tool` |
| F6 | The Windows builder is `windows-latest`, which changes without notice (`release.yml:147`) | read | S4.3 |
| F7 | A tag asks for green CI but not for the smoke gate, and it accepts the run of a pull request, where the tests do not run (`release.yml:106`) | read | S4.3 |
| F8 | The release notes do not name WebView2, WebKitGTK, and GTK, have no Portuguese part, and nothing checks their claims (`release.yml:511`) | read | S4.2 |
| F9 | Seven exceptions in `deny.toml` have no expiry date | read | question 2 |
| F10 | CI never runs the 91 tests of `tools/seeky-release`. They pass here | run | S4.1 |
| F11 | No release uses `tools/seeky-release`. It still asks for macOS and for the old signing keys, so it would refuse a release of today. Many requirements of SPEC-0015 are `Implemented` only there | read | question 3: the plan `2026-12-26-one-release-tool` |
| F12 | The checker takes the "R3" of "gate (R3, §6.2)" for requirement R3 of the spec | run: the correction changes lines 21 and 22 and no other of 2,026 names | S1.2 |
| F13 | The checker does not see 315 names: those that are only in the column Verification, in the tables of the extensions of SPEC-0002, or in a sentence. Of these, 303 exist, nine are old names of tests that exist (SPEC-0002-R19, R22, and R61, SPEC-0006-R53 and R59, SPEC-0009-R36, SPEC-0010-R17, SPEC-0011-R32, SPEC-0013-R23), one is a second name of a test that is in the list (SPEC-0004-R20), and two do not exist (SPEC-0008-R4, SPEC-0015-R30) | run | S1.4; SPEC-0015-R30 in S4.5 |
| F14 | Four tests prove less than their names: one never looks at the pending jobs (SPEC-0007-R12); two only call a third one, and one only compares two lists of numbers (SPEC-0007-R45) | read | S2.3, S2.5 |
| F15 | A walk keeps one small record per file of the folder in memory. SPEC-0007-R20 asks for no buffer without a limit | read; then measured: 0.5 KB for each file, given back at the end | S2.6: R20 now says so ([D9](#decisions)) |
| F16 | SPEC-0007 does not list two kinds of error (§4.5), and describes a removal with commands that the code no longer uses (R42) | read | S2.4, S2.7 |
| F17 | A file that arrives, or comes back, while the automatic check or a reindex walks its folder leaves the index again: the walk had listed the folder before, so the file counts as missing. Nothing brings it back until the next check | run | S2.9 |
| F18 | When the listing of a folder ends with an error, the walk does not notice it, and the files that it did not see count as missing | read | S2.10 |
| F19 | When a folder goes out of reach, a change that still waits removes the entry of its file | read | S2.10 |
| F20 | The automatic check removes files in a way of its own: at least one transaction for each file, and a reindex that waits for one of these files never ends | read | S2.9 |
| F21 | On Linux and macOS, a file that is renamed and then deleted while the check runs makes the check fail | read | S2.10 |
| F22 | Each reindex leaves the table of its files in memory until Seeky closes: about 17 MB for 100,000 files | read | S2.3 |
| F23 | On Linux, a disk that the system mounts into a fixed folder leaves an empty folder when it is not there. The check takes it for a folder whose files were all deleted, and empties its index | read | a plan of its own: it needs a Linux machine with a second disk |
| F24 | On Linux, the system reports every folder of an unmounted disk as removed. Seeky then takes its files out of the index | read | S2.10; with a fixed folder (F23), the plan of its own |
| F25 | On Linux, a file is also recognized by the number of its disk. This number can change at a restart (btrfs, USB); then every file could count as changed at each start | read, not run | the same plan of its own |
| F26 | A store that ends late takes the search history of the store that was opened after it. The app opens one store, so this only made tests fail at times | run: 1 of 240 runs of `tests/history.rs` under load | a direct fix with its test, in this branch |
| F27 | A file that arrives or changes while the index of a new embedding model is built gets no job there. The build never ends, and the search by meaning stays off until the next start. No released version has a second model, so F27 to F32 reach no user today | run | S2.12 |
| F28 | The lane for vectors does not compare the loaded model with the index that it fills, so the vectors of one model enter the index and the cache of another (against SPEC-0006-R32) | run | S2.12 |
| F29 | When the last file that a build waits for leaves, nobody takes the new index into use | read | S2.12 |
| F30 | The jobs of a build that was given up count as waiting for ever, so the lane never counts as finished | read | S2.12 |
| F31 | Going back to the model that is in use does not give up the build of the other one. When the analyzer changes too, each start gives up the build of the new model | read | S2.12 |
| F32 | A code file that changed after its job in the new index is not looked for again | read | S2.12 |
| F33 | A cancel is lost while `index_path` still waits for the model or for another call: the call goes on as if nobody had asked. F33 to F36 and F43 reach no user today, because the app has no button for a cancel | run | S2.3 |
| F34 | A cancel during a walk misses the files that the walk is preparing: they are queued after it | run | S2.13 |
| F35 | The automatic check and a change of the kinds of files queue again what a cancel had stopped, but the lanes still read past it until a restart | run | S2.13 |
| F36 | A cancel of one folder also stops the jobs that a reindex of all folders waits for, and that one then waits for ever | run | S2.13 |
| F37 | A folder that is removed during its first scan leaves the names of its waiting files in memory until a restart, and each choice of a file for the vectors reads past all of them. Measured with 100,000 files that wait: 0.1 ms for a choice without such names, 10.5 ms with 10,000, 132 ms with 200,000 | run | S2.13 |
| F38 | A folder that is removed while **Reindex all folders** runs ends the whole reindex with an error, so the other folders are not looked at | run | S2.13 |
| F39 | A reindex waits for ever for a job that ends without running, because its index is no longer used | run | S2.13 |
| F40 | An exit does not answer who waits for a reindex | run | S2.13 |
| F41 | What a lane finds about a cancelled job is still written down, as failed or as gone. The numbers of removed jobs are given again, so a late answer about a file of a removed folder (a network drive that is down) can end the job of a file of the next folder, which then stays out of the search until the next start | run | S2.13 |
| F42 | R42 and §5.2 "Latest change wins" describe a comparison with the job row that the code does not make: the lane looks at the file again after it has read it, and a file that changed stays in the queue | read | S2.4 |
| F43 | A file that a cancel reaches while it is read, and that is asked for again before the reading ends, enters the index with the text that was read so far, as if that were all | run | S2.13 |
| F44 | On a very busy machine, six older tests fail at times. One looks at a counter before the lane has raised it, one gives a step of the exit one second, one expects that a search never ends before it is cancelled, one counts the transactions while the engine still writes some of its own after it opened, and two failed once and left no message. A test of the window, `search_rerank_switch_persists_without_searching_when_no_query_submitted`, types faster than the search starts by itself, and on a busy machine it does not | run: five copies of the unit tests at once; the last one in one run of the whole suite | not here: [D14](#decisions). The third and the fourth are corrected already, each in a commit of its own |
| F45 | Some older tests hold a lane until the test lets it go. When such a test fails, nobody lets it go, and the run never ends instead of showing the failure | run: a rule broken on purpose | not here: [D14](#decisions) |
| F46 | What the folder watchers report waits in a list without a limit: 20 MB for 20,000 new files that arrive at once. The worker that empties it also looks through its whole batch again for each event | run | S2.6 |
| F47 | Each change that a watcher reports is a transaction of its own: 13 s for 20,000 new files, against 0.4 s for a walk that finds them | run | not done. The limit of F46 keeps this to about 10,000 files (7 s), after which a walk takes over. It runs in the background, no search waits for it, and reading the files takes far longer |
| F48 | The error type of the pipeline can hold a message with a path in it, against R36. Nothing in the program makes such an error today | read; the test does not compile with that type | S2.7 |
| F49 | A file that another program holds while Seeky wants to read it is given up: it stays out of the search until it changes, or until the next start. R10 asks for a new try. The lane that reads files also takes a failure of the database for a file that is gone | read | S2.16 |
| F50 | A spreadsheet or an image that another program holds is called damaged. The other 22 formats say that they cannot read it. The other way round, a broken container (Word, PowerPoint, OpenDocument, EPUB) is called unreadable, not damaged | run: all 25 formats, with a file that is held | S2.15 |
| F51 | A file whose access is denied is recorded as "could not be read", although the engine and the screen have a text for "access was denied" | read | S2.16 |
| F52 | The old functions of `seeky-extract` that read a file (`extract.rs`) are still there. SPEC-0008-R6 says that they are gone. Only one tool still uses them | read | a small plan of its own, after pull request 234, which changes the spec of that tool |
| F53 | R39 says that only one payload of v1 may hold a path. The health of the index names the folder that has a problem, as ADR-0092 decided | read | S2.7: R39 now says so |
| F54 | A scanned page that cannot be opened at the instant of the OCR counts as failed for good. With many scans in the queue, the OCR comes hours after the file was read | read | S2.16 |
| F55 | A change that Seeky sees while the disk is full is lost: it is written nowhere, and nothing looks for that file again when there is room | run | S2.17 |
| F56 | A passing failure is tried five times, for about 42 seconds. A file that a program holds for longer waits for its next change or for the next start | read | S2.16 |
| F57 | While the disk is full, each lane reads one file again every second, and cannot write what it found | run | S2.17 |
| F58 | A spreadsheet with the wrong extension, such as an `.xlsx` that a system saved as `.xls`, is called damaged: the library picks its reader by the extension, which SPEC-0008-R3 forbids | run | S2.15 |
| F59 | A document of Word, Excel, or PowerPoint that is protected with a password is called damaged, not protected | run | not here: no line of this plan is about it. A small fix of its own, to be offered at the end. Before the next release, the spreadsheets need no further version for it ([D10](#decisions)) |
| F60 | A job that failed once and waits for its next try is told as ended with an error. A reindex then answers too early, with an error for a file that is in the index half a second later | run: a test of S2.16 | S2.19 |
| F61 | PDFium reads the pages of a PDF one by one and does not say when it could not read the file. A PDF whose disk goes away in the middle is called damaged, or loses its last pages, and each page of a scan counts as failed for good | run: with the real library and a PDF that is held | S2.16 |
| F62 | A watched change, a rename, or a reindex drops a file without a word when nothing can be read about it at that moment | read | S2.16 |
| F63 | When the disk of a folder goes away, the waiting jobs of its files end as "gone". For a scan that waits for its OCR, and for a file that has to be read once more after an update, nothing changes on the disk, so no check takes them up when the disk is back. The scans wait for the next start; the others are never taken up. A long text whose disk goes away between two passes keeps only its first part | run: a folder that is renamed away | S2.18 |
| F64 | Two older tests read a job right after the engine ends. The watcher can have reported the file once more by then, so the job waits again and the test fails. One of them is switched off since 2026-12-09 for this reason | run: on a busy machine | not here: [D14](#decisions) |
| F65 | The pages of a scan that older versions recorded as failed while the file could not be read stay without text, also after S2.16 | read | solved by [2026-12-26-changed-scans](../2026-12-26-changed-scans/plan.md) |
| F66 | A scan that changes, and that is too long for one pass, keeps its old text: the first pass compares its pages, and the next one takes every stored page for a new one | run: 3 pages, one in each pass. Only the first was read again | solved by [2026-12-26-changed-scans](../2026-12-26-changed-scans/plan.md) |
| F67 | A scan that changes while the text recognition is off keeps its old text, also after it is on again | run | solved by [2026-12-26-changed-scans](../2026-12-26-changed-scans/plan.md) |
| F68 | A scan that loses pages keeps the text of the pages that are gone | run: 3 pages, then 2 | solved by [2026-12-26-changed-scans](../2026-12-26-changed-scans/plan.md) |
| F69 | More than single files waits for the next start when a full disk refuses it: the check of a folder, a change of the exclusions, a kind of files that is switched, and the scans that a new OCR pack can read | run | S2.17 |
| F70 | With less than 1 GiB free, the index of a new model is given up file by file, after five tries for each, and all indexing stops for a moment each time. A build that the disk refuses to begin is not tried again before the next start. No released version has a second model | run | S2.17 |
| F71 | When there is too little room for a changed way to split words, Seeky does not open | run | S2.17 |
| F72 | A disk that is full at the moment when a model or an OCR pack is ready ends its loading with an error, although it is loaded. The search by meaning then stays off until the next start | run | S2.17 |
| F73 | A disk that is full while Seeky opens, before the engine listens to the store, leaves all writes refused until the next start | run | S2.17 |
| F74 | A job whose end does not fit on the full disk is told as ended, and it runs again later | run | S2.17 |
| F75 | During a pause, a check of one folder can take the place of the check of all folders that waits for the end of the pause | run | S2.17 |
| F76 | A watched change that the store refuses for another passing reason, such as a failed write, is lost until the next start. R63 asks for a walk of its folder | read | not here: [D14](#decisions) |
| F77 | A command that finds the disk full in the middle of a transaction tells nobody by itself, against SPEC-0006-R15 | read | not needed: after such an error SQLite refuses the whole transaction, and that refusal pauses the writes and is told |
| F78 | A kind of files that is switched off, when an exit or a crash interrupts the removal and the disk of a folder is away, stays in the search for that folder until the disk is back | read | not done: rare, and it ends by itself when the disk is back |
| F79 | Many older tests leave their folders in the temporary folder of the system. On this machine there were about 24,000 of them, with 2 GB | run: counted | not here: [D14](#decisions) |
| F80 | R12 of SPEC-0012 says that a change of provider keeps the variant of the model, while SPEC-0005 §5.5 chooses the variant by provider. The two agree as long as a model has one variant for all, as every shipped one has | read | nothing to do now. Whoever adds a model with two variants has to decide it |
| F81 | Before a release becomes public, the files that GitHub gives back were compared only with the list of digests that came back with them, not with the build. An older run, whole in itself, would have passed | run | S4.2 |
| F82 | `tools/seeky-release` has a second, weaker rule for claims: one report anywhere in the text is enough | read | the plan `2026-12-26-one-release-tool` |
| F83 | The new test of S3.1 for the ranked output compared the names of the first hundred files of two indexes. Files that are equally near have another order in each index (SPEC-0002 §9.5.2), so it failed on Linux in CI. A fault of the test, not of the engine | run: CI | corrected on the branch of wave 3 |
| F84 | A seventh variable changes the released program too: `OCR_REC_MAX_BATCH`, without the `SEEKY_` of the others. Also in the file are the names of six variables for folders and libraries, which a released program does not obey | run, on release 0.7.9 | S4.4 |
| F85 | The `.deb` and the `.rpm` carry a library that nobody here knew of, `libgsttauriasset.so`. Tauri's packer adds it. It plays media from the `asset:` addresses of a window, which Seeky does not turn on. Its license is the one of Tauri (MIT or Apache-2.0) | run, on the trial of S4.9 | S4.9: it is now an expected file |
| F86 | The AppImage carries `libjbig`, which is under the GPL. ADR-0022 forbids that in anything that is shipped. ADR-0062, which decided that the AppImage brings the libraries of Ubuntu along, does not speak of licenses. Nobody has looked at the other 110 packages in it one by one | run, on the trial of S4.9; the license read at its source | decided by the maintainer on 2026-12-26: accepted ([ADR-0116](../../adr/0116-the-appimage-carries-system-libraries.md)) |
| F87 | SPEC-0015-R6 and the release notes say that every Linux file needs WebKitGTK and GTK. The AppImage contains them | run, on the trial of S4.9 | S4.9 |
| F88 | Tauri downloads the program that packs the AppImage from a release named `continuous`, which changes without notice | read, in the log of the trial | the plan `2026-12-26-one-release-tool` |
| F89 | Since S2.1 (`7a62eb43`) a reindex walks a folder with several threads, and the files entered the index in the order in which the threads ended. Passages that match equally well are ranked in that order, so two indexes of one folder could give two lists. The check of a folder at the start did the same before this plan | run: the smoke gate of pull request 238, which indexes one folder twice | S2.20 |
| F90 | The smoke gate compares `main` with a branch in two folders named `baseline` and `candidate`. Its old way to match file names looks at the whole path, and `and` is inside `candidate`: 8 of its 40 questions find other files because of the folder. A pull request without any code shows 0.56 points of gain | run, on pull request 235 | not here: the search plan, S1.3, lets the gate measure the app, which reads only the path below the folder. Its session has a note |
| F91 | A reindex by hand can report its end while the second run of a file still waits. That happens when the check of the folder works on the same file at that moment: the end of its run counts for the reindex, too. The first test of S2.1 took the folder away in that gap and failed at times | run: 16 of 1,000 runs, 12 at once | S2.21, the test. The engine, not here: [D14](#decisions). The file is in the index, and the second run finds nothing new |
| F92 | Tests with a made-up model looked at the real memory of the computer. When other programs leave little of it free, the index of meaning waits, as it should, and a new test took that for a fault | run: 1 of 4,400 runs of the new tests, 12 at once | S2.21 |
| F93 | On Windows, `seeky-bench` can fail with "cannot publish the artifact directory: Access is denied". It renames a folder that it has just written, and another program can still hold a file in it. The older test `wp18_gate_fails_above_threshold` then fails | run: 1 of 60 runs, 12 at once. Two runs of the whole suite in a row failed in tests of `seeky-bench` that take this step. Who holds the file was not looked at | not here: [D14](#decisions). This plan does not change `seeky-bench`, and the search plan works on it |
| F94 | The look into the installers passes over an address with a name before the host, the form that Sentry uses, over one in capitals, and over an update check at our own addresses | run, by the review of S4.10 | S4.10 |
| F95 | When the folder of the pages is not there, the look reads no page and says nothing | run, by the review | S4.10 |
| F96 | The look can refuse a good program by chance. Nothing in a program separates two texts, and `http://` from `manifest.rs` stood once right before `hardware.vendor` | run, on release 0.7.9 | S4.10: the code of the program has no scheme alone any more |
| F97 | The look also passes over a private key with `\n` written out, a folder of the builder with doubled backslashes, and every text with two bytes for each character | run, by the review | S4.10 |
| F98 | One of our own files in an installer can be empty or a link, and nobody looks at scripts that run at the installation | run, by the review, with a `.deb` | S4.10: an empty file and a link are refused. A script can only come from the settings of the bundle, and a test now fixes them. Not done: to compare each file with the one that was packed. The digest of PDFium is checked before that, and no packer was seen to damage a file |
| F99 | When somebody moves the tag while the builds run, the files of the old commit become public under it | run, by the review | S4.10 |
| F100 | An error of GitHub counts as "there is no public release". And a release that is started again after a newer one became public is shown as the newest | run and read, by the review | S4.10 |
| F101 | The smoke gate can be green without having compared anything. And after 50 runs without a green one it forgets the last commit that passed | run, by the review | S4.10 |
| F102 | Since S4.2, a file that is damaged on its way to the last job becomes public with a digest that does not fit. Before, it was compared with `SHA256SUMS.txt` | run, by the review | S4.10 |
| F103 | Some rules of the workflows could be broken without a failing test, such as the one that a problem in an installer stops the release | run, by the review | S4.10 |
| F104 | A trial of a version that is public already shows the old changes in its notes, and a sentence among them stopped the second trial | run, on GitHub | S4.11 |
| F105 | `a_full_intake_holds_the_watcher_back`, a test of this plan, looks for the new file among the waiting jobs. On a busy computer the job was done already | run, on GitHub; it fails each time with a delay of three seconds | S4.11 |
| F106 | A commit that began while the disk was full can be refused after Seeky saw room again. This began a new wait, for more room than there was or for half an hour. And between a refusal and the pause, a lane could take another job | the whole suite failed once; then run under load, 22 of 1,040 runs | plan `2026-12-26-one-release-tool`, S2.6 |
| F107 | A change of model can end with an error when the indexing takes the complete build into use a moment earlier. Since S2 of this plan the indexing does that on its own | run under load, 11 of 960 runs | the same, S2.6 |
| F108 | Three tests of the indexing depend on which thread is first: `a_build_goes_on_until_no_file_lacks_a_vector` (of this plan), and the older `remove_root_rearms_idle_vacuum_until_freelist_empty` and `the_power_source_is_watched_only_while_it_matters` | run under load, and on GitHub | the same, S2.6 |
| F109 | Two builds of the AppImage were equal only when both machines came from the same provider. It has three folders of GTK with the time at which the image of the builder was made, and that differs by minutes between the providers of GitHub. The `.deb` lists its files in the order of the disk | run, on GitHub: the third trial, then twelve builds of one commit | the same, S2.5 |
| F110 | A test of the engine that opens the same index twice fails when the disk stalls: the exit gives up after 5 s and keeps the index locked. That is right for the program, which ends then, but a test goes on | run, on GitHub (`unchanged_recipes_do_no_upgrade_work`); then run here with a stall of 12 s, the same error | the same, S2.5 |
| F111 | `older_known_schema_is_recreated_cleanly_at_open` drops its store without closing it, and the writer still has the file open when it must be deleted | the whole suite failed once; then run under load, 279 of 300 runs | the same, S2.5 |

## Approach and rejected alternatives

1. **The test follows the requirement, not the code.** When it fails, the code is wrong: the
   fix goes into the same commit. A fix that is too large for one step gets its own step here,
   and its line stays in the list until then.
2. **A test that passes at once proves nothing yet.** Each new test is seen failing once, with
   the code broken on purpose, before its line leaves the list.
3. **One cause, one fix.** F1 exists because two parts of the program walk the same folder with
   different rules. Reindex takes the walk of the automatic check, not a second guard.
4. **Release checks have two halves.** Tests with small made-up packages prove that the check
   refuses a bad one, and the release workflow runs the same check on the real packages before
   it uploads them. The check does not install anything.
5. **Test variables leave the released program.** `SEEKY_STORE_FAIL_POINT` works only in debug
   builds, like the other switches of this kind. The five variables for measurements work in a
   release build only with a Cargo feature that `seeky-bench` alone turns on. The check of
   S4.5 looks for the names in the program file.

Rejected:

- *Rename the closest existing test.* Most of them prove less than the requirement (lines 5,
  13, 15, 16, and 25).
- *Mark the requirement `Open`.* Honest only when nobody will do the work now: question 1.
- *Block the variables in every release build.* `seeky-bench` measures in release mode and
  needs them (ADR-0056, decision 3).

## Waves

The waves do not depend on each other. Each one lands by its own pull request, whose text
lists the defects that it found. A step deletes its lines of `known-missing.txt` in its commit.

### Wave 1 — The list tells the truth

- [x] S1.1 SPEC-0007 names the two tests that exist (lines 1 and 9)
- [x] S1.2 The checker takes requirement numbers only from the column of requirements
  (lines 21 and 22, F12)
- [x] S1.3 Line 23 gets its real reason. One item in `maintainer-queue.md` for the runs that
  need a device: lines 21, 22, and 23
- [x] S1.4 The checker also reads the column Verification, the tables of an extension of a
  spec, and the names inside a sentence. The nine old names are corrected, and the other three
  enter the list, where they can be seen (F13, [D4](#decisions))

**Acceptance:** the checker changes the state of no name besides those of this wave.
**Tests:** `requirement_ids_come_only_from_their_column`,
`names_in_the_verification_column_are_enforced`,
`a_manual_check_in_the_verification_column_is_not_enforced`,
`the_test_tables_of_an_extension_are_enforced`,
`a_name_of_three_words_counts_inside_a_sentence`, and
`a_title_with_a_variable_names_every_variant`, in `tools/spec-tests/tests`.

### Wave 2 — Indexing (SPEC-0007)

- [x] S2.1 Reindex keeps the entries of a folder out of reach, watched or not, and of a subfolder
  that cannot be read, and says that it failed. With **Reindex all folders**, the others go
  on (F1)
- [x] S2.9 What a walk did not find leaves the index only after a second look at the file. The
  automatic check, a reindex, and the exclusions remove files in one way (F17, F20)
- [x] S2.10 An error in the middle of a walk, or a folder that goes out of reach, removes nothing,
  and a rename that is no longer true does not stop the check (F18, F19, F21, F24)
- [x] S2.12 A change of the embedding model ends without a restart, and no index gets vectors of
  another model (F27 to F32)
- [x] S2.2 Jobs and modes: lines 2, 3, 4, and 20
- [x] S2.3 Cancel, `index_path`, and `cancel_indexing`: lines 5, 15, and 16, and the existing test
  of R12 looks at the pending jobs (F14, F33)
- [x] S2.13 A cancel reaches all that it covers and nothing else, and a reindex ends when its jobs
  are gone, whatever ended them. Then it gives its memory back (F22, F34 to F41, F43)
- [x] S2.4 Removal: lines 17, 18, and 19; R42 describes the commands of today (F16)
- [x] S2.5 Status and writes: lines 6 and 7; the two tests of R45 prove their own names (F14)
- [x] S2.6 Limits: line 8. What waits between the watchers and their worker gets a limit, and past
  it the folder is walked (F46). The memory of a walk is measured, and R20 names it (F15)
- [x] S2.7 Events and errors: lines 10, 11, and 14; §4.5 lists every kind of error (F16), and
  none of them can hold a message (F48, F53)
- [x] S2.15 No reader calls a file damaged that it could not read, or unreadable when it is
  damaged (F50), and a spreadsheet is read by what it is (F58). Spreadsheets and images are read
  once more after the update
- [x] S2.19 A job that waits for its next try has not ended (F60)
- [x] S2.16 A file that cannot be read for a moment is tried again, also when it is the turn of the
  OCR, and each end of a job has its own reason: line 12 (F49, F51, F54, F56, F61, F62)
- [x] S2.18 What ended without an answer, because a disk was away, is taken up again when the disk
  is back (F63)
- [x] S2.17 Nothing is lost that a full disk refuses, and Seeky goes on when there is room (F55,
  F57, F69 to F75, [D13](#decisions))
- [x] S2.8 Trace spans: line 13, in a test program of its own, because the listener is global
- [x] S2.20 A walk gives its files in a fixed order (F89)
- [x] S2.21 Two new tests do not depend on how busy the computer is (F91, F92)

**Acceptance:** SPEC-0007 has no line left. A manual reindex of 20,000 files is not slower than
today, measured before and after S2.1.
**Tests:** the names of the table, and `a_flood_of_watched_changes_loses_no_file`,
`a_full_intake_holds_the_watcher_back`, `a_walk_takes_in_the_new_files_of_its_batch`,
`reindex_of_a_folder_out_of_reach_keeps_its_entries`,
`reindex_keeps_the_entries_of_an_unreadable_subfolder`,
`reindex_all_goes_on_after_a_folder_out_of_reach`,
`a_disk_that_goes_away_during_a_walk_keeps_its_entries`,
`a_file_that_arrives_during_a_walk_stays_in_the_index`,
`a_file_replaced_during_a_walk_stays_in_the_index`,
`a_renamed_spelling_leaves_no_second_entry`,
`a_scope_does_not_wait_for_a_file_that_a_reconcile_removed`,
`a_watched_change_does_not_empty_a_folder_out_of_reach`,
`a_listing_that_ends_with_an_error_is_not_complete`,
`a_rename_that_is_old_news_does_not_fail_the_run`, and for S2.12, S2.13, S2.17, and S2.18 the
names that SPEC-0007 gained in R21, R12, R41, R33, R64, R72, and R75.

### Wave 3 — Providers and installation (SPEC-0012, SPEC-0013)

- [x] S3.1 Providers: lines 24, 25, and 26, with models and sessions made for tests
- [x] S3.2 Installation: lines 27, 28, and 29, in `repository_hygiene.rs`

**Acceptance:** SPEC-0013 has no line left, and SPEC-0012 only line 23, with its new reason.
**Tests:** the names of the table.

### Wave 4 — Release (SPEC-0015)

- [x] S4.1 CI runs the tests of `tools/seeky-release` (F10). Lines 35, 39, 42, 43, and 44
- [x] S4.2 A function with tests writes the release notes, in English and Portuguese. It names
  the system requirements and refuses a claim without a report (lines 32, 36, and 38, F8)
- [x] S4.3 A fixed Windows image. The smoke gate also runs on `main`, and a tag needs both runs
  of its own commit, never the run of a pull request (lines 45, 46, and 47, F6 and F7)
- [x] S4.4 The six variables leave the released program (line 41, F2)
- [x] S4.5 Before the upload, the contents of each installer are checked: only expected files,
  and no model, tool, variable of S4.4, address for updates or telemetry, build path, or build
  time (lines 30, 31, 33, and 37, F3 and F4, and the test of R30 from F13)
- [x] S4.6 Each exception of `deny.toml` has an expiry date. A release refuses an expired one;
  the daily CI only asks for a date, so no build turns red by the calendar (line 40)
- [x] S4.7 The second build, as question 1 decides (line 34)
- [x] S4.8 A run of the release workflow with `publish=false` accepts a commit without a tag, so
  that a release can be tried before its tag exists. Only a tag can publish, as today
- [x] S4.9 A first such run on this branch. The lists of S4.5 get what the packers of the real
  installers add (F85, F87)
- [x] S4.10 What an independent review of this wave found (F94 to F103)
- [x] S4.11 A second run is green, with every check on real installers

**Acceptance:** SPEC-0015 has no line left. The run of S4.11 is green, with the checks of S4.5 on
real installers of Windows and Linux. Nothing is published.
**Tests:** the names of the table, and a made-up bad package for each rule of S4.5.

No wave changes a budget. S2.1 is the only step that can change a speed.

## Affected files and modules

- `crates/seeky-engine` (`src/indexing`, `src/generations.rs`, `src/engine.rs`, `tests`),
  `crates/seeky-store` (`src/{db,exit,generations,history,jobs,lib,reader,writer}.rs`, `tests`),
  `crates/seeky-core/src/{indexing,infer,storage}.rs`,
  `crates/seeky-infer` (tests), the `Cargo.toml` of these crates and of `tools/seeky-bench`
- `crates/seeky-extract/src/{detect,read,recipe,registry,zip_support}.rs`, its
  `ocr/{image,pdfium,raster}.rs` and `formats/{image,office,pdf,sheets}.rs`, and its tests
  (S2.15, S2.16)
- `tools/spec-tests`, `tools/seeky-release`, `.github/workflows` (`release.yml`, `ci.yml`,
  `smoke-gate.yml`), `deny.toml`
- the specs of the header, `docs/architecture/indexing.md`, `docs/user` (troubleshooting, in both
  languages), `AGENTS.md` §5 (one more command), `CHANGELOG.md`,
  `docs/plans/maintainer-queue.md`

Shared with `2026-12-25-search-ranking`: `known-missing.txt`, `engine.rs`, `scheduler.rs`,
SPEC-0008, SPEC-0009, and `smoke-gate.yml`. S4.3 changes the last one only after an agreement with the owner
of that plan.

| Public contract | Change | An existing install or caller |
|---|---|---|
| Reindex of a folder | out of reach: an error that exists today, not an empty index | the screen shows today's message "Couldn't start reindexing" |
| Variables for tests and measurements | no effect in the released program | `seeky-bench` and the tests: no change |
| Release workflow | refuses more: a red smoke gate, an unexpected file, an expired exception | a tag that passes today can be refused, with the reason |
| Recipe version of spreadsheets and images (ADR-0091) | from 1 to 2 | these files are read once more in the background after the update ([D10](#decisions)) |
| The pause `disk_full` of a lane | it lasts until there is room, not a second or two. The semantic lane also shows it while only the index of a new model waits for room | the screen shows it as today: "paused: disk full" |
| Database, settings, manifests | none | none |

## Risks and rollback

- **A release check that is too strict blocks a release.** This is why S4.9 comes before the
  merge, and why Wave 4 is a pull request of its own.
- **The variables of S4.4 could come back** if the application and `seeky-bench` were built by
  one command, because Cargo then joins their features. A release builds the application
  alone, and S4.5 looks at the result.
- **Tests that fail on a slow machine.** No fixed waits. A wait ends with an event, and has a
  limit of one minute that only a real failure reaches (see `aa8f6479`).
- **Two plans edit `known-missing.txt`.** Each deletes only its own lines.
- **Rollback:** revert the pull request of the wave. No wave changes the data of an install.

## Open questions

Answered by the maintainer on 2026-12-26: the three recommendations ([D3](#decisions)).

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| 1 | Does each release build everything twice and compare (F5)? | (a) yes, now; (b) the spec says that this part is not done (`Open`), and it waits for a plan of its own | (b). The installers carry their own dates, so someone would have to explain differences at each release, and the user gains little | S4.7 |
| 2 | Until when are the seven exceptions of `deny.toml` valid (F9)? | one date for all; one date for each | 2027-03-31 for all. They came on 2026-11-27, to be removed after updates of other projects | S4.6 |
| 3 | What happens to `tools/seeky-release`, which no release uses (F11)? | (a) a plan of its own: connect it or remove it, and correct the status of its requirements; (b) leave it | (a), after this plan. The 18 tests of this plan check the real workflow and do not need the answer | nothing here |

## Decisions

### D14 — This plan keeps to the promised tests (2026-12-26)

- By: llm:claude-opus-5-6, after the maintainer asked where the time goes
- Most of the time of wave 2 went into defects around the promised tests, and S2.14 would add
  more of it. From here on, this plan corrects a defect only when a promised test shows it.
  Every other one is written into the table of findings and offered at the end.
- So S2.14 leaves the plan. Two small pieces of work are offered instead: the older tests that
  depend on the speed of the machine, that never end when they fail, or that leave folders
  behind (F44, F45, F64, F79); and the watched change that the store refuses (F76).
- Revert: put S2.14 back

### D13 — What waits for room on the disk, and what follows (2026-12-26)

- By: llm:claude-opus-5-6
- Options: (1) each place that writes takes note of what the full disk refused, and for which
  folder; (2) nobody takes note: while the disk is full Seeky does nothing by itself, and when
  there is room it does what it does at a start; (3) the store keeps what it refused
- Chosen: (2). A start already finds everything again, so there is one way and not two. With (1)
  every place needs a note of its own, and the next one forgets it: this is how F69 came to be.
  (3) is against SPEC-0006-R15, which refuses writes until there is room.
- The disk is tried again when 16 MiB more are free than at the refusal. A lane looks each time
  that it wakes, which is at least every 30 seconds, so no timer runs for it. After half an hour
  it is tried in any case, because a system can report a wrong number, for example with a quota.
  Until now it was tried every second or two, each time by reading a file for nothing (F57).
- What the user asks for is always tried: it may need little, or make room.
- A low disk (less than 1 GiB free) holds back only the index of a new model. To pause the whole
  semantic lane would leave new files without vectors on a computer that is always that full.
- Not done: a fixed number of free bytes to go on (a small disk may never have them), and a queue
  that waits together with its write (the watcher would then hold its folder for hours).
- Revert: `crates/seeky-engine/src/indexing/room.rs` and what calls it

### D12 — Scans that change get a plan of their own (2026-12-26)

- By: llm:claude-opus-5-6
- The search for all that S2.18 has to take up found F65 to F68: the search can show the old text
  of a scan that has changed. They have one cause. The index does not know to which version of
  the file a stored page belongs, and guesses it from the reason of the job.
- Options: (1) a better guess in each of the four places; (2) a mark at the stored page, "from an
  older version", that the commit of a changed file sets and that goes when the page was compared
- Chosen: (2), in a plan of its own. It needs a new column, a migration, and changes of SPEC-0006
  and SPEC-0009. None of the promised tests is about it, this plan changes no database, and the
  search plan is editing SPEC-0006. The plan is offered to the maintainer when this one ends, to
  be done before the next release.
- Done on 2026-12-26, at the maintainer's direction, in [2026-12-26-changed-scans](../2026-12-26-changed-scans/plan.md). It stores the version of each page
  instead of a mark: a pass that runs while its file changes would store old pages without the mark.
- S2.18 covers F65 no more: the same mark is the place for pages that older versions gave up.
- Revert: nothing to revert

### D11 — What S2.16 leaves as it is (2026-12-26)

- By: llm:claude-opus-5-6
- A file that stays held is tried five times, for about 42 seconds, as R10 and the default ask
  (F56). Then it waits for its next change or for the next check of its folder. A longer time
  would change a default, which needs an ADR; it is offered to the maintainer at the end.
- The files of a folder that is out of reach still end as "gone" at once. Trying each of them five
  times would wait for the network again and again. S2.18 takes them up when the folder is back.
- PDFs are not read once more after the update. An unchanged file gives the same text as before;
  only one whose disk went away in the middle could differ, and nothing tells which one it was.
- The preview of a PDF and the old functions of F52 still open the file in the old way. They store
  nothing.
- Revert: `OpenDocument` in `crates/seeky-extract/src/read.rs`, and `not_indexed` in
  `crates/seeky-engine/src/indexing/lanes.rs`

### D10 — Which files are read once more after the update (2026-12-26)

- By: llm:claude-opus-5-6
- Options: (1) none, so that a file that was called damaged by mistake stays so until it changes;
  (2) spreadsheets and images, as ADR-0091 describes; (3) also the formats whose broken
  containers were called unreadable
- Chosen: (2). The wrong word was written together with the version of the file, so nothing else
  opens it again. The files of (3) have no such entry: each start tries them again
- Cost: once, in the background. A spreadsheet is read again, and text that did not change keeps
  its vectors. Of an image only the size is read: the text that the OCR found stays, and no OCR
  runs. Images are in the index only when the user asked for them
- Revert: the versions in `crates/seeky-extract/src/recipe.rs`

### D9 — What R20 limits, and what happens past the limit (2026-12-26)

- By: llm:claude-opus-5-6
- Options for the watchers: (1) the watcher waits until there is room; (2) past 32,768 events
  (about 10,000 new files, 10 MB), drop the events and walk their folder; (3) walk whenever a
  batch has many changes
- Chosen: (2). The engine already does the same when the operating system loses events. With (1)
  the system loses them instead, because nobody reads its small buffer meanwhile. With (3) many
  renamed files would be read again on Windows, where a walk cannot tell that a file was renamed
- Options for a walk: compare folder by folder; keep a shorter record; say in R20 what a walk
  keeps
- Chosen: say it. 0.5 KB for each file is 50 MB for 100,000 files, for a second or two. A removal
  and a rename are only known when the whole folder was seen
- Revert: `WATCH_QUEUE` in `crates/seeky-engine/src/watcher/queue.rs`

### D8 — A renamed file that cannot be looked at leaves the index (2026-12-26)

- By: llm:claude-opus-5-6
- Options: (1) keep the entry of the old name until the new name can be looked at; (2) take the
  old entry out, and treat the new name as a new file
- Chosen: (2). The old name exists no more, so a result with it would open nothing. Since S2.16,
  the new name has a job, so the lane reads the file when it can. The text is read again, and the
  vectors of a text that did not change are reused
- Revert: `rename_path` in `crates/seeky-engine/src/indexing/scheduler.rs`

### D7 — What S2.3 and S2.13 leave as it is (2026-12-26)

- By: llm:claude-opus-5-6
- A lane that is choosing a job in the instant of a pause still takes it, as if the pause had
  come a moment later. The tests wait until the lanes have seen the pause.
- A cancelled `index_path` that waits for the model returns when the model is loaded, not at
  once. Nobody waits for that call today.
- The jobs that a cancel holds back count as waiting, so **Full speed** does not end by itself
  while there are some. Without a button for a cancel, this cannot happen in the app.
- When the check sees a rename, the job of the old name stays, and a lane ends it as gone.
- The commands `DeleteFile` and `PruneJobs` of the store are used by its tests only. SPEC-0006
  names them, and pull request 234 is changing that spec, so they stay for now.

### D6 — A file that cannot get a vector still holds back a new model (2026-12-26)

- By: llm:claude-opus-5-6
- Options: (1) leave it: the old index serves until every file has a vector in the new one;
  (2) take the new index into use although some files failed
- Chosen: (1). The file is tried again after it changes and at each start. (2) changes the rule
  for a promotion (SPEC-0006-R35), and a passing fault of the disk or of the model could then
  put an index with holes into use. No released version has a second model, so the plan that
  brings one decides
- Revert: a change of SPEC-0006-R35

### D5 — A second look before a file leaves the index (2026-12-26)

- By: llm:claude-opus-5-6
- Options: (1) read the stored list before the walk, so that a new file is not in it; (2) the
  watcher notes what it takes in while a walk runs; (3) compare the change numbers of the job
  rows; (4) look at each missing file once more right before its removal
- Chosen: (4). It is the only one that also covers a file that comes back, a rule that changes,
  and a disk that goes away. With (1) a replaced file still counts as missing; (2) covers no
  folder without a watcher; with (3) a rename changes no job row. It costs one question to the
  disk for each file that leaves, and nothing when no file leaves
- Not covered: a disk that leaves an empty folder behind (F23)
- Revert: `look` in `crates/seeky-engine/src/indexing/removal.rs`

### D4 — S1.4 closes every blind spot of the checker that was found (2026-12-26)

- By: llm:claude-opus-5-6
- Options: read only the column Verification, as planned; also read the two other places where
  the same measurement found names that nobody checks
- Chosen: all of them. One rule covers the three: a name of three or more words in backticks is
  a test. On the specs of today it takes no other word for a test
- Revert: `_long_names` and `_TESTS_HEADING` in `tools/spec-tests/spec_tests.py`

### D3 — The three open questions (2026-12-26)

- By: maintainer (bgeneto), with the approval of the plan
- Options: the table above
- Chosen: the recommendations. (1) SPEC-0015 says that the second build is not done (`Open`);
  (2) every exception of `deny.toml` is valid until 2027-03-31; (3) `tools/seeky-release` gets a
  plan of its own after this one
- Revert: a new answer of the maintainer

### D2 — F1 enters this plan although no line names it (2026-12-25)

- By: llm:claude-opus-5-6
- Options: a separate fix; a step here
- Chosen: a step here, the first of Wave 2, because it is in the code that lines 8 and 12 test
  and because it makes the user lose the index of a folder
- Revert: move S2.1 to a direct fix on `main` (`AGENTS.md` §4.1)

### D1 — The four "inspection" lines (2026-12-25)

- By: llm:claude-opus-5-6
- Options: a table of manual checks in the spec, which the checker skips; tests that read the
  workflow file
- Chosen: tests. Other inspections of this spec are tests already (`test_matrix.py`), and a
  test looks at every change, while a person has to remember
- Revert: move the four rows of SPEC-0015 §6.1 to a table with the header "Manual check"

## Log

- 2026-12-25 — llm:claude-opus-5-6 — plan written after reading the 47 requirements next to the
  code. F1 was confirmed with a throwaway test that is not in the repository.
- 2026-12-26 — llm:claude-opus-5-6 — approved by the maintainer, with the three recommendations.
  Work starts at S1.1.
- 2026-12-26 — llm:claude-opus-5-6 — S1.1: SPEC-0007 (R9, R22) names the two tests that exist.
  The list goes from 84 to 82 lines.
- 2026-12-26 — llm:claude-opus-5-6 — S1.2: the checker reads requirement numbers only in their
  own column. Of 1,832 enforced names, exactly the two of lines 21 and 22 change. 80 lines left.
- 2026-12-26 — llm:claude-opus-5-6 — S1.3: line 23 stays in the list with its real reason, and
  `maintainer-queue.md` has one item for the three runs that need a device. For WebGPU, two
  older items already ask for lines 21 and 22.
- 2026-12-26 — llm:claude-opus-5-6 — The commit of S1.2 left one older test of the checker red:
  a row with fewer cells than its header lost its requirements. Fixed: such a row is read in
  full. The output of the tests had been cut, so from here on every check is judged by its exit
  code.
- 2026-12-26 — llm:claude-opus-5-6 — S1.4: the checker enforces 2,139 names, 309 more than
  before. Nine old names are corrected and three lines enter the list, which now has 83. Wave 1
  is complete.
- 2026-12-26 — llm:claude-opus-5-6 — S2.1: a reindex walks a folder as the automatic check does.
  A folder out of reach, or a subfolder that cannot be read, keeps its entries, and the scan
  shows as failed. Measured in release mode with 20,000 small files, on a quiet machine: a
  reindex without changes takes 253 ms (287 ms before), and one after 5,000 files left takes
  0.50 to 0.55 s (0.36 to 0.58 s before). The command `PruneMissing`, which deleted everything
  that it was not told to keep, left the store. While writing the tests, F17 to F21 were found;
  they get the steps S2.9 and S2.10.
- 2026-12-26 — llm:claude-opus-5-6 — S2.9: a file that a walk did not find is looked at once
  more right before it leaves, and there is one way to remove files (`indexing/removal.rs`).
  Measured in release mode with 20,000 small files, old and new code in turns, on a machine that
  was also doing other work: when 5,000 files left, the automatic check takes 0.5 s (4.9 to 7.5
  s before) and a reindex 0.64 to 0.87 s (0.49 to 0.68 s before, without the second look). A
  reindex without changes takes the same time. The five new tests were seen to fail with their
  rule broken on purpose. F22 and F23 were found by reading the code; F23 gets the step S2.11.
- 2026-12-26 — llm:claude-opus-5-6 — S2.10: a folder whose listing ends with an error keeps its
  entries; a change or a removal that the watcher reports about a folder out of reach is not
  applied; a rename that is no longer true does not stop the check. The three new tests were
  seen to fail with their rule broken on purpose. There is no S2.11: F23, with F25 and the rest
  of F24, needs a Linux machine with a second disk, so it goes to a plan of its own. Two smaller
  notes from the reading: a cancelled reindex no longer counts as a full walk of its folder
  (corrected here), and the state of the last scan does not show a reindex that is walking (left
  as it is: the screen has its own message, "Reindexing").
- 2026-12-26 — llm:claude-opus-5-6 — S2.12: found while the test of line 2 was designed. A test
  with a second model showed F27: the new index waited for ever for a file that arrived during
  its build. F28 to F32 came from reading the same code. Now the lane for vectors, when it has
  no work, queues what the build lacks and asks for the promotion; it computes nothing for the
  index of another model; and the store lets no job of an unused index count as work. Each new
  test was seen to fail with its rule broken on purpose. Not measured on a large index: the
  question that follows each write while a build exists. For S2.10, measured in release mode
  with 20,000 small files on a busy machine, old and new code in turns: a reindex without
  changes takes 696 to 784 ms (723 to 764 ms before).
- 2026-12-26 — llm:claude-opus-5-6 — S2.2: the four tests exist and pass with the code of S2.12;
  each rule was broken on purpose once, and each time only the test of that rule failed. They
  found no other defect: the ones of line 2 are F27 to F32. 79 lines left.
- 2026-12-26 — llm:claude-opus-5-6 — S2.3 and S2.13: a cancel reaches all that it covers and
  nothing else, and a reindex ends as soon as none of its jobs is left. Writing the three tests
  showed F33 to F43. Each new test was seen failing with its rule broken, and ran 200 times or
  more on a busy machine without a failure. Measured in release mode with 20,000 small files,
  old and new code in turns, on a machine that was also doing other work: a reindex without
  changes takes 0.83 s (0.86 s before). 76 lines left.
- 2026-12-26 — llm:claude-opus-5-6 — S2.4: the three tests of R42 exist and pass with the code
  of S2.3; they found no defect in it. Each rule was broken on purpose once, and each time a new
  test failed. A fourth test covers a file that changes while a lane reads it (F42). R42 and
  §5.2 now describe a removal and such a change as the engine handles them. Reading that code
  raised one doubt, whether a file that is saved again while its vectors are computed can stay
  without vectors. It cannot: the engine queues it when the fast lane has no more work, and an
  older test proves that. 73 lines left.
- 2026-12-26 — llm:claude-opus-5-6 — S2.5: lines 6 and 7 have their tests, and both tests of R45
  prove their own names; no defect found. The status test compares the status before and after
  the folder is gone. The test of R16 counts the transactions of a file. The one of R45 gives a
  file 4,001 passages and follows it through two passes; it also replaces a fourth test that
  only compared two lists of numbers (F14). `index_status_matches_job_rows` now reads the rows
  on disk; before, it only saw zeros. Each rule was broken on purpose once, and a new test
  failed each time. That showed F45. 71 lines left.
- 2026-12-26 — llm:claude-opus-5-6 — S2.6: line 8 found F46. What waits between the watchers and
  their worker now has a limit; past it the folder is walked, and that walk also takes in the
  new files of the same batch. Measured in release mode, old and new code in turns, files
  written by eight threads: 20,000 new files wait in the queue after 6.2 s (14.8 s before) and
  60,000 after 26.6 s (45.8 s before; writing them took 23 to 25 s). 3,000 files stay below the
  limit and take as long as before (2.6 s). 20,000 files in an ignored folder ask for no walk. A
  walk of 20,000 files holds 0.5 KB for each (F15). Nine rules were broken on purpose, and a new
  test failed each time. Each new test ran 400 times or more on a busy machine without a
  failure. 70 lines left.
- 2026-12-26 — llm:claude-opus-5-6 — S2.7: every field of every event and of every error is
  checked by its type, so a new event or a new error does not compile without a decision. The
  test refused the error type of the pipeline, which could hold a message with a path (F48); it
  now has the typed error. A run with private names in the data folder, the folder, the files,
  and their text shows none of them in an event. The checks were seen refusing a text in an
  event, a text in an error, and a path in the name of a device. Reading the same code found F49
  to F55; line 12 moves to S2.15 with them. 67 lines left.
- 2026-12-26 — llm:claude-opus-5-6 — S2.15 done. The first reading of a file, which finds its
  format, hid every error of the system, so each reader had to tell by itself, and those of
  spreadsheets and images did not. One function now decides for all of them. Three tests saw the
  defect before the correction: a held file, a container that does not unpack, and an `.xlsx`
  with the name of an `.xls` (F58). A property test damages containers, old spreadsheets, and
  images at random and sees none of them called unreadable. Of 18 rules broken on purpose, the
  tests notice 15. The other three need a file that becomes unreadable in the middle of a
  reading that has already begun: no test can do that from outside. S2.15 was too large, and
  what is left of it is now S2.16 and S2.17.
- 2026-12-26 — llm:claude-opus-5-6 — S2.19: the first test of S2.16 on the whole engine held a
  file of each format, and the reindex answered before the second try (F60). An event and a
  scope now hear of a job when it leaves the queue, as §5.2 says. The new test saw the wrong
  answer before the correction. Three older tests used the event of a failed try to know that
  the job waits; they now look at the queue.
- 2026-12-26 — llm:claude-opus-5-6 — S2.16: line 12 has its test. A file that is held, or whose
  disk goes away, is tried again wherever Seeky reads it: when a change is reported, when a file
  is renamed, in a reindex, in both lanes, in the middle of a PDF, and in the OCR of a scan
  (F49, F54, F61, F62). Access that is denied has its own reason (F51), and a failed reading of
  the database is no longer taken for a file that is gone. With the real PDFium and a real lock
  of Windows, four tests saw the defect before the correction. On the whole engine, a file of
  each of 22 formats was held while it was read, and is in the search about half a second after
  it is free. Of 41 rules broken on purpose, the tests notice 38. Of the other three, one only
  matters on Linux, one is repeated by the next step of a rename, and one needs a database that
  fails for a single reading. What it leaves: D11. Reading the same code found F63 to F65. 66
  lines left.
- 2026-12-26 — llm:claude-opus-5-6 — S2.18: a walk asks again for each file whose last job could
  not reach it (F63), for the same lane and index and with the same trigger, so that the text
  recognition still knows that the pages of a changed scan may be old. Its tests fail without
  the correction: a scan, a scan that changed, a long text whose disk goes away between two
  passes, and a file that an update reads once more, each with the automatic check and with a
  manual reindex. Of 23 rules broken on purpose, the tests notice all; one of them only after
  the test got a file with two such jobs. In an index of 200,000 files, the new question to the
  database takes 10 to 90 ms for each walk of a folder. The search for all that a disk can
  interrupt found F66 to F68; they and F65 go to a plan of their own (D12). 66 lines left.
- 2026-12-26 — llm:claude-opus-5-6 — S2.17: while there is no room, the engine's own work waits,
  and nobody takes note of what was refused; when there is room again, the engine does what it
  does at a start (D13). That covers F55, F57, and F69 to F75 with one rule instead of nine
  corrections. The tests run on a disk that they fill and empty themselves. Of 51 rules broken
  on purpose, the tests notice 50. The other one is the pause of 50 ms after a refused commit,
  which only matters until the lanes hear of the full disk. Breaking the rules also showed two
  tests that proved less than they said, and three pieces of code that nothing needed; both are
  corrected. Reading the same code found F76 to F79, and none of them is corrected here. 66
  lines left.
- 2026-12-26 — llm:claude-opus-5-6 — S2.8: a test program of its own listens to all spans and
  events while an engine reads, searches, watches, excludes, meets a broken file and a full
  disk, loses a folder, and stops. No line holds a name, a path, or a text. Seven values put in
  on purpose, each at another place, are all noticed. No line of SPEC-0007 is left, 65 in all.
  The test found a mistake of S2.17: a refusal that is heard late began the wait for room anew.
  Corrected in a commit of its own
- 2026-12-26 — llm:claude-opus-5-6 — Wave 2 is complete: no line of SPEC-0007 is left. Measured
  in release mode with 20,000 small files, the code of today and that before this wave in turns,
  six times each: a reindex without changes takes 250 to 292 ms (285 to 327 ms before), and one
  that finds 20,000 new files queues them in 555 ms (597 ms before). One after 5,000 files left
  takes 564 to 609 ms (381 to 385 ms before): each of them is looked at once more (F17). Merged
  `main`
- 2026-12-26 — llm:claude-opus-5-6 — First run of the new tests on GitHub: all pass on Linux. On
  Windows one test of S2.6 failed: the temporary folder has a second, short name there, and the
  test used it for its events, which the watcher never does. Corrected. Repeated here with a
  temporary folder behind a link: 2,945 tests pass and only this one failed, before its
  correction
- 2026-12-26 — llm:claude-opus-5-6 — S3.1 done: lines 24, 25, and 26. A small text model with
  made-up sessions goes through the real loader, the comparison with the CPU, the fallback, the
  index, and both ways to search, with each of the five accelerators. No defect found: what an
  accelerator cannot do is done on the CPU in the same call, and a change of provider keeps the
  model, the generation, and the vectors. Five rules broken on purpose were noticed, and 60 runs
  in parallel passed
- 2026-12-26 — llm:claude-opus-5-6 — S3.2 done, and with it Wave 3: lines 27, 28, and 29, in
  `repository_hygiene.rs`. ADR-0007 is marked in both places. No text of the screens in English
  or Portuguese, no field, and no download asks for an account or a key; three texts say that
  there is none. Nothing in the packages, the settings, or the code replaces the program. No
  defect found. Nine rules broken on purpose were noticed
- 2026-12-26 — llm:claude-opus-5-6 — S4.1 done: lines 35, 39, 42, 43, and 44. The tests run the
  scripts of `release.yml` as they are, with made-up installers and a made-up GitHub: 16 faults,
  from a changed installer to a file that comes back damaged, and none ends in a public release.
  No defect found there. Sixteen rules broken on purpose: 15 were noticed, and the other, the
  size of a file, is also covered by its digest. CI now runs the tests of `tools/seeky-release`.
  Line 47 moves to S4.3, which changes the same script
- 2026-12-26 — llm:claude-opus-5-6 — S4.2 done: lines 32, 36, and 38. The two programs inside
  `release.yml` moved to `tools/seeky-release/tag_release.py`, first without a change: old and
  new wrote the same files. Now the notes are in both languages and name what each file needs,
  the same as the matrix of the spec, the packages, and the image of the build. A signature that
  is not known stops the release, and so does a claim without a report. CI looks at the claims
  of the open section too, so that an entry is refused when it is written and not at the tag. In
  all of 0.7, four entries would have been refused, one of them without need. F81 was found and
  corrected. Thirteen rules broken on purpose were all noticed
- 2026-12-26 — llm:claude-opus-5-6 — S4.3 done: lines 45, 46, and 47. A tag is refused unless CI
  and the smoke gate each have a green run of its own commit, started by a push or by hand. The
  run of a pull request, which passes over the tests, no longer counts. The smoke gate runs for
  each commit of `main` and compares it with the last one that passed there, so a drop that was
  merged all the same stays red; what the merged pull request was allowed to change stays
  allowed. Windows is built on `windows-2025`, the image that `windows-latest` means today, and
  the notes name both images. The tests run both scripts in a made-up repository. Twenty-one
  rules broken on purpose: all noticed, three of them only after the tests were made more
  precise
- 2026-12-26 — llm:claude-opus-5-6 — Correction of S3.1 (F83). CI on Linux gave another order to
  files that are equally near, which the test did not allow. It now compares how near the files
  are, computed from whole numbers, and allows a difference of 0.001: the index keeps 16 bits
  for each number of a vector, and three files that differ by 0.0004 are equal for it. 64 runs
  in parallel passed, and the same five broken rules are noticed
- 2026-12-26 — llm:claude-opus-5-6 — S4.4 done: line 41 (F2, F84). The variables for tests exist
  only in debug builds, and those for measurements only with the Cargo feature
  `measurement-variables`, which `seeky-bench` alone turns on; one module of `seeky-core` reads them all.
  `OCR_REC_MAX_BATCH` is now `SEEKY_OCR_REC_MAX_BATCH`. Seen in a release build of the app: none
  of the names is in its file, except the two for everybody, `SEEKY_LOG` and
  `SEEKY_STARTUP_LOG`. Eight rules broken on purpose were noticed
- 2026-12-26 — llm:claude-opus-5-6 — S4.5 done: lines 30, 31, 33, and 37, and the test of R30
  from F13. `tools/seeky-release/payload.py` unpacks each installer before the step that copies
  it to the upload. It refuses a missing or unexpected file, an address that nobody decided on,
  a way to update itself, a variable for developers, a secret, a folder of the builder, and the
  time of the build. The pages of the window are read from their folder, because they are
  compressed in the program, which has to name each of them. The linker of Windows now writes a
  number made from the content in place of the time (`/Brepro`): linked twice here, the two
  programs were the same to the last byte. Tried on that program, the checks found nothing after
  two rules were made precise. Twenty-nine rules broken on purpose were all noticed. Not seen
  yet: real installers (S4.9)
- 2026-12-26 — llm:claude-opus-5-6 — S4.8 done: a run that somebody starts without a tag builds
  and checks the installers of a branch. It needs no green CI, and its commit need not be on
  `main`. A new job, `assemble`, gathers the files and writes the notes in every run, so that a
  trial sees them too; the job that publishes only sends those files. Only a tag can be
  published. In a trial the changes of the version can still stand under Unreleased. Of thirteen
  rules broken on purpose, twelve were noticed; for the last one the test became stricter
- 2026-12-26 — llm:claude-opus-5-6 — S4.6 done: line 40. Each of the seven exceptions of
  `deny.toml` says who approved it, until when (2027-03-31), and what ends it. The first job of
  a release, and of a trial, refuses one that is over. The CI of each commit looks only at the
  form, without the day of today. The step was done by a second agent and reviewed here. It
  found four entries that ended the first draft with an error of Python in place of a refusal:
  one without a reason, one for a crate, an impossible day, and a file without exceptions.
  Thirteen rules broken on purpose were all noticed
- 2026-12-26 — llm:claude-opus-5-6 — S4.7 done: SPEC-0015 v0.9 says what the release really
  does. R11 keeps the part that is done; the second build is the new R35, `Open`, as question 1
  decided (line 34). R20 is `Implemented`, because both its tests exist. R2, R26, R30, R33, and
  R34 name the checks of this wave. Promised tests that run now are no longer called inspections
- 2026-12-26 — llm:claude-opus-5-6 — S4.9 done: a first trial on this branch (run 51954530423,
  commit `f300e4e4`) built the five real installers and looked into them. Nothing was missing.
  There was no secret, no folder of the builder, and no time of the build in the program. Not on
  the lists were a picture in the Windows setup, a library of Tauri in the `.deb` and the `.rpm`
  (F85), two addresses in texts of the D-Bus library, and 402 files of WebKitGTK and GTK in the
  AppImage. They are expected now, each at its place, and a `*` stands for a part of one name
  only. What Seeky downloads on request, such as the ONNX Runtime, stays refused among these
  libraries. The notes and R6 said that the AppImage needs WebKitGTK; it brings it along (F87).
  F86 waits for the maintainer. The step was done by a second agent and reviewed here; all 46
  rules broken on purpose were noticed
- 2026-12-26 — llm:claude-opus-5-6 — S2.20 done (F89). The smoke gate of pull request 238
  failed: it indexes one folder twice, and the second time one question had another order. The
  cause is S2.1, which gave the reindex the walk with several threads. A walk now gives its
  files in the order of their paths. Two new tests failed before the correction, each time, and
  pass with it; the one with threads passed 20 times in a row. To sort 100,000 files takes about
  17 ms. The same look at the gate showed F90
- 2026-12-26 — llm:claude-opus-5-6 — S2.21 done (F91, F92). One run of the whole suite failed in
  `reindex_of_a_folder_out_of_reach_keeps_its_entries`. Repeated with 12 at once, 16 of 1,000
  runs failed; the jobs in the database showed why. The test now waits until no work is left,
  and 1,000 runs passed. Then every test that this branch adds ran 40 times in the same way. One
  of 4,400 runs failed, because the computer had little free memory. A test with a made-up model
  does not look at that any more. Then 4,400 runs with 20 at once passed.
- 2026-12-26 — llm:claude-opus-5-6 — S4.10 done. An agent that wrote none of this wave read it
  and reported twelve findings; each was checked in the code and most were tried. All are
  corrected with a test (F94 to F103), but for one part of F98, with its reason. The review is
  not an approval: that is the pull request. The corrections were made by two other agents and
  reviewed here. The rules of the new parts were broken one by one, 65 in all; each break is
  noticed, the one about a link only on Linux. The old way to find a folder of the builder
  failed its test on Linux, which CI had not run yet, and is corrected too
- 2026-12-26 — llm:claude-opus-5-6 — S4.11, second run. Both builds are green and the look into
  the five real installers found no problem. The job that writes the notes stopped (F104), and
  one test failed in CI on Linux (F105). Both are corrected; a third run follows
- 2026-12-26 — llm:claude-opus-5-6 — S4.11 done, and with it the plan. The third run of the
  release workflow is green (run 51968200701): both builds, the look into the five real
  installers, the notes, and the digests; nothing was published. The whole CI is green on the
  same commit (run 51968205678). All 47 lines are settled; one of them,
  `npu_parity_gate_on_real_device`, stays in `known-missing.txt` with its approved reason and
  waits for a device. The notes link to files of the repository with addresses that do not work
  on the page of a release; the next plan corrects that.
