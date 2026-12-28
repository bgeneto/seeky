# SumoOCR tiny becomes the OCR model, and nothing is read again

- **Status:** done
- **Owner:** llm:claude-opus-5-6
- **Approved:** llm:claude-sonnet-5-6@revision-unavailable (delegated, ADR-0029; same-model-family limitation), 2026-12-27, with
  ADR-0129 and ADR-0131, after two rounds of changes; ADR-0130 as a proposal
- **Updated:** 2026-12-28
- **Branch:** `plan/2026-12-27-sumoocr-default`
- **Records:** ADR-0129 (supersedes in part ADR-0060 and ADR-0128), ADR-0130 and ADR-0131 (each supersedes in part ADR-0049); SPEC-0009 (R19,
  R20, R31, R33), SPEC-0008-R23, SPEC-0012, SPEC-0013, SPEC-0014 (one new requirement each)

## Current state

- **Next:** nothing in this plan. The asset release is public, the new model is the default in `main`, and the update is proved in the real app with the
  files from GitHub ([`update-check.md`](update-check.md)). Users get it with 0.8.0, which the maintainer publishes. The manual look at
  the card in **Settings › Optional packs** (S2.5) waits in the [maintainer queue](../maintainer-queue.md)
- **Work in progress:** none
- **Verify before continuing:** `cargo test -p seeky-engine --test ocr_scheduling --test ocr_model_change --test ocr_pack_update`
- **Notes for the next agent:** never delete the release `assets-stable-2026.12.11.1`; every version up to 0.7.9 downloads from it. 0.8.0 is
  released from the `main` that has this plan (the maintainer's word, 2026-12-28), so it is the first version with the new model.

## Context and goal

The [comparison of the OCR models](../../benchmarks/results/2026-12-27-ocr-sumoocr/report.md) recommends SumoOCR tiny in FP32
instead of PP-OCRv6 tiny: faster, with less energy, and at least as good, on the processor in both speed modes and on the
card. The maintainer accepted what it cannot read (D2) and asked for this plan.

Two things stand in the way:

1. **The rule about reading again.** SPEC-0009-R20 makes every scanned page be read and embedded again when the OCR model
   changes. The maintainer decided that this rule is wrong (D1). The engine is compared in these places:
   `reocr_candidates` and `pages_of_this_reading` (`crates/seeky-store/src/ocr.rs`), and `StoredPage::counts`,
   `StoredPage::may_keep_text`, `settled`, and `new_record` (`crates/seeky-engine/src/indexing/ocr.rs`).
2. **An installation with the old pack.** When the app is updated, its manifest names another OCR pack, and the old one works
   on until the user downloads the new one. In that time the code treats the old pack as an error:
   - the third-party notices fail with `UncataloguedAsset` (`Provisioner::notices`), and Settings shows an error;
   - Repair calls the pack failed, although its files are whole (`Provisioner::repair`);
   - Settings lists OCR as not installed (`optional_packs_of` compares ids);
   - the card that offers the download has the title "Set up semantic search";
   - after the download the app keeps the old model until its sessions are released (`load_installed_ocr` returns early).

   These errors are older than this plan and concern each pack that is replaced. This change would show them to every user.

**What the new model makes of signs and of other scripts** (a check with made-up pages, 2026-12-27, not a benchmark). On 8
pages with 24 different sentences in Portuguese and English, each with a Greek letter or a mathematical sign, in two fonts and two
sizes, both models read all 644 other words of three letters or more. The new one writes a similar letter for the sign (λ becomes
A, ∇ becomes V). On pages in Chinese, Japanese, and Greek it gives no text. On pages in Russian it gives wrong Latin letters,
less than half as many as the model of today.

**Done when** a new installation gets the new pack; an installation where OCR was on keeps its text and its vectors, is never without
OCR, gets the new pack without a click, and reads new scans with it on the same processor or card as before; and a report shows that
search does not get worse.

## Scope and non-scope

- In scope: the rule, the replaced pack, the recipe, the evidence on search, the manifest, and the texts that name the scripts.
- Not in scope:
  - publishing the asset release and the app (the maintainer; AGENTS.md §4.5);
  - cutting the lines from the full page, and the number of OCR threads at full speed (follow-ups of the report, own plans);
  - a second OCR pack for other scripts;
  - the replacement of other packs by themselves (ADR-0131, decision 7).

## Approach and rejected alternatives

**The rule (ADR-0129).** The engine id and revision leave every comparison. The preprocessing version stays, as the way to
read again on purpose. SPEC-0009-R20 will say:

> A page has a record when a pass has finished with it: with text, without text, or as failed. A page shall be recognized only
> when it has no record, when its stored text cannot be read (R19), when its record is of another version of the file and either
> the picture differs or the page had failed (R27), or when `ocr.preprocessing_version` differs from the recorded one. A record of
> this version of the file and of this preprocessing counts without a look at the page, and a page of another version of the file with the same
> picture keeps its text.
> The engine id and the engine revision shall decide nothing: when another OCR model is active, every record counts as before, no
> file is queued, and nothing is rendered, recognized, embedded, or written (ADR-0129). The pages of one file may come from
> different models, each with its own record. What an update tries again (R33) stays as it is.

R19 loses the idea that a file has one engine: the row of the file names the model of the last pass that stored something. R31 no
longer finds "a page that another engine read", and says what the code does and the text never said: it finds a page with another
preprocessing version. R33 folds a page of any engine. §5.2 and §5.3 follow. SPEC-0008-R23 loses its
comparison, which SPEC-0009-R20 owns; the function `OcrProvenance::requires_reocr` is used by no code and goes with its test.

**The replaced pack.** An installed asset that the manifest does not name, while it names another one of the same class, is
*replaced*, not unknown. The record of an installed asset has no license data (`InstalledAsset`), and a new field there would make
an older app refuse the file. So the app gets a second embedded list, `manifests/replaced.json`, with the full entries of the
packs that the manifest no longer names. It starts empty, the tests put their own entries in, and S4.1 moves PP-OCRv6 tiny from the
manifest into it. The notices, Repair, the list of packs, and the rebuild of the
record from the files (`rebuild_from_cache`) look there too; a rebuild takes the replaced pack when both are complete, because the new
one is not proved then (D6). Nothing is ever downloaded from this list. When the files of a replaced
pack are damaged, Repair offers the new pack in its place. An asset in neither list stays an error.

**The update without a click (ADR-0131).** After the start, when OCR is on and the installed OCR pack is a replaced one, the app plans
and installs only the OCR pack (`plan_optional_pack` for this class, then `install_pack`). Between the check of the hashes and the
activation, the engine loads the new model on the processor and lets it read the page of the speed test; until that has worked, the
record names the old pack. If the download fails, the old pack stays and the next start tries again. If the new model fails its
proof, it is deleted, and an internal key remembers its id so that it is not downloaded at each start. After it, the OCR part of the speed test runs once if the
old model had a measurement here, so that `Auto` does not leave the graphics card. What the user of an earlier version sees:

| Before the update | After it |
|---|---|
| OCR on, online | OCR works all the time; the new model reads from the next pass on; nothing to click |
| OCR on, offline or download blocked | OCR works with the old model; each start tries again; Settings says that an update waits |
| OCR on, `Auto` with the card | the card is measured again for OCR and stays in use when it is still faster |
| OCR on, and the new model does not work on this computer | OCR works with the old model, and the new one is not downloaded again |
| OCR off | nothing is downloaded; when the user turns it on, the old pack works at once and the new one comes |
| No OCR pack ever | as today: the card for the first installation |

**The files.** The recipe downloads the published INT8 files at a fixed revision, checks their hashes, converts them with our own
command, and checks the hashes of the result. The conversion exists (`remove_quantization` in `ocr_compare.py`) and moves to the
recipe tool.

| Alternative | Why not |
|---|---|
| Keep the rule and read everything again in the background | Refused by the maintainer; ADR-0129 |
| Give the new pack the id of the old model, so that the rule does not fire | The record of each page would lie about its model |
| Put the pack into the installer | It fits, but OCR also needs ONNX Runtime, which is downloaded, and there would be two ways to install a pack |
| Wait for a click of the user | Refused by the maintainer (D5): many would never click; ADR-0131 |
| Remove the old pack at the update | OCR would stop until the download, and offline for good |

### Order of landing

1. Waves 1 to 3 by pull request, without the change of the manifest. They are right for the model of today too.
2. The maintainer publishes the asset release. It needs **all** files of the manifest, not only the OCR pack, and comes from the
   maintainer's machine (`seeky-publish --store gh`), because three packs have no automated recipe.
3. The pull request with S4.1 (manifest) is merged. Before step 2, a first installation of a build from `main` would fail; an
   installation with the old pack would only stay on it.
4. S4.2, then the maintainer publishes the app.

## Waves

### Wave 1 — A page that was read stays

- [x] S1.1 The text of SPEC-0009 (R19, R20, R31, R33, §5.2, §5.3) and `docs/architecture/indexing.md`; the status
  lines of ADR-0060 and ADR-0128, and the index. The names of the tests stay until the step that changes a test (CI checks them)
- [x] S1.2 The store: `reocr_candidates` and the coverage of a partly read file do not look at the engine
- [x] S1.3 The pass: a stored page counts, and an unchanged picture keeps its text, whichever model read it; no row is written
  only for a new model
- [x] S1.4 The whole way in one test of the engine: an index with scans gets another OCR model, restarts, and does nothing;
  then a new scan and a changed page are read by the new model
- [x] S1.5 SPEC-0008-R23 without the comparison; `requires_reocr` and its test go in the same commit

**Acceptance:** with another OCR model, no job is queued, no page is rendered or recognized, no row, passage, or vector changes.
A changed preprocessing version still reads everything again. Each page names its own model.
**Tests:** store `another_ocr_model_queues_no_file`, `another_preprocessing_version_queues_the_file`,
`coverage_counts_the_pages_of_every_model`; integration `a_new_ocr_model_leaves_read_pages_alone` (replaces
`engine_change_reocrs_only_affected_files`), `a_new_ocr_model_reads_only_the_rest_of_a_long_scan` (replaces
`a_new_engine_reads_every_page_of_a_long_scan`), `an_unchanged_picture_keeps_its_text_with_another_model`,
`a_failed_page_waits_for_a_change_of_the_file_not_of_the_model`; engine
`an_index_does_nothing_when_the_ocr_model_changes` (counts jobs, renderings, calls of the OCR and of the embedding model, and
compares all rows). The two replaced tests state the rule that ADR-0129 ends; their part about the preprocessing version stays.

### Wave 2 — A replaced pack is not an error

- [x] S2.1 The requirements (delegated review), `Open` until the step that brings their tests: SPEC-0013-R48 (the list), R49 (the proof),
  and R50 (the update by itself), SPEC-0012-R72 (the measurement), SPEC-0014-R157 (the interface; R46 gets the exception)
- [x] S2.6 The list of replaced packs; the notices and the list of packs in Settings use it
- [x] S2.7 Repair and the rebuild of the record use it; a damaged replaced pack offers the new one
- [x] S2.2 The change of the pack without a restart and without a gap: the proof before the activation, then the loaded model is
  released and the next pass loads the new one. A pass that runs ends with the old one. The proof has its place in `apply` between
  `install_all` and `write_metadata`, through a hook of the engine. It guards each change of the OCR pack, also in
  `apply_first_run` and with OCR off; there a failed proof does not fail the rest of the set. It also runs for files that an
  interrupted start has left. Only a model that does not load or read while the runtime works is refused, not one that lacks memory
- [x] S2.8 The old folder: when Windows holds a file of it, the change succeeds all the same, and a sweep at a later start removes it.
  The sweep takes only folders that the record does not name, of packs in the list of replaced packs and of a refused pack
- [x] S2.9 One installation at a time: an action of the user ends a download that runs by itself (the next start tries again) and
  waits only for the short change of the pack; the update waits for what the user started
- [x] S2.3 The update by itself: after the start and when OCR is turned on, under the conditions of ADR-0131, once for each start
- [x] S2.10 The OCR part of the speed test can run alone, with the same guard, lock, and limits; no change for the whole test
- [x] S2.4 It runs once after a replacement, when the old model had a measurement
- [x] S2.5 The interface: the card for the first installation does not appear for a replaced pack; Settings shows the OCR pack as
  installed, being updated, or with an update that waits, with a button that also tries a refused pack again. en and pt. The user guide says what is downloaded and when,
  and the sentence "Optional components download only when you choose to install them" (`settings.packs.note`) gets the exception

**Acceptance:** with an old OCR pack, OCR on, and a manifest that names a new pack: OCR reads scans before, during, and after the
download; the next pass after it uses the new model; the old folder is gone or goes at a later start; the switches of the user are
unchanged; no card appears. With a download that fails at any point (offline, a wrong hash, a full disk, the app closed in the
middle) the old pack works, and the next start tries again, once. With a new model that does not load or does not read its page, the old
pack works, and no later start downloads it again. A click on another download or on Repair during the update succeeds. With OCR off or without a pack no request goes to the network. The
notices are complete and Repair finds no fault while the old pack is installed. An asset that neither list knows is still an error.
**Tests:** `seeky-provision`: `notices_cover_a_replaced_pack`, `repair_checks_a_replaced_pack_by_its_recorded_hashes`,
`a_damaged_replaced_pack_offers_the_new_one`, `a_rebuild_finds_a_replaced_pack`, `a_replaced_pack_is_never_downloaded`,
`a_rebuild_takes_the_old_pack_while_the_new_one_is_not_proved`, `an_unknown_asset_without_a_replacement_is_still_refused`,
`a_locked_folder_of_a_replaced_ocr_pack_does_not_fail_the_update`, `a_left_folder_of_a_replaced_pack_goes_at_a_later_start`;
engine, with a transport that counts requests: `a_replaced_ocr_pack_in_use_is_updated_after_the_start`,
`ocr_reads_with_the_old_pack_until_the_new_one_has_read_a_page`,
`a_new_ocr_model_that_does_not_load_leaves_the_old_pack_and_is_not_downloaded_again`,
`the_first_run_set_keeps_the_old_ocr_pack_when_the_new_one_does_not_load`,
`too_little_memory_does_not_refuse_an_ocr_pack`, `another_version_of_the_app_tries_a_refused_pack_again`,
`an_action_of_the_user_ends_the_download_of_the_ocr_update`, `the_ocr_update_waits_for_another_installation`, `a_failed_ocr_update_keeps_the_old_pack_and_waits_for_the_next_start`,
`no_ocr_update_when_ocr_is_off_or_was_never_installed`, `turning_ocr_on_starts_the_waiting_update`,
`an_ocr_update_waits_for_the_runtime_of_the_manifest`, `an_ocr_update_downloads_nothing_else`,
`an_ocr_update_keeps_the_switches_of_the_user`, `a_new_ocr_model_is_measured_once_when_the_old_one_was`,
`a_waiting_ocr_measurement_runs_when_ocr_is_turned_on_or_at_the_next_start`,
`the_new_ocr_pack_reads_the_next_pass_without_a_restart`; frontend unit tests of the card and of the three states in Settings.

### Wave 3 — The pack and its evidence

- [x] S3.1 The recipe `tools/model-export/recipes/sumoocr-tiny`: source, conversion with fixed versions, hashes of source and
  result, `model.json`, characters, LICENSE, and a NOTICE that names both origins and our change. `stage_pack` can build it
- [x] S3.2 The parity of the pack: FP32 against the published INT8 files, and the processor against the card, on the redistributable
  pages of the fixture; the test with the real model and its reference move from the old pack to the new one; the page of the
  speed test is read by the new model
- [x] S3.3 The effect on search, with a new index for each model and nothing else different, on the processor, and a report:
  (a) the `dev` split of `sdc-desk` with pictures and code (45 scanned PDF files and 340 scanned pictures; 52 questions of the kind
  `scan`, made by a rule from the true text of the files, which favors neither, D10); (b) two questions for each
  of the 120 printed pages of the comparison, made by a rule from the **true** text, which favors neither. The rule is written down
  before the first run
- [x] S3.5 (before S3.3) The text of a line does not depend on the other lines of its batch (D7): only lines of one padded width share a
  batch, so the processor (4 lines) and the card (16) see the same picture. An amendment of SPEC-0009-R35. Its cost and its effect on the
  accuracy are measured on the 420 pages of the comparison, with both models, on the processor and the card
- [x] S3.4 ADR-0130 accepted with that result; the places of SPEC-0009 that name the old model; `candidates.md`; the queue

**Acceptance:** two builds of the recipe on one computer give the same hashes. The pack meets O1 to O4. On `sdc-desk` no group with at
least 50 distinct questions loses more than 2.0 points of nDCG@10 (Q2), the kind `scan` included. In (b) the lower end of the
interval of the difference is above −2.0. With 52 questions (a) is weak evidence for scans alone, and the report says so. If one of
the two fails, S3.4 and Wave 4 stop and the maintainer decides. The report names what stays unmeasured from methodology §8.8: photos
of documents, tables, several columns, and the damage of real old scans beyond the 300 forms.
**Tests:** `tools/model-export`: the recipe refuses a source with another hash, and a result with another hash; `hw-tests`:
`sumoocr_reads_the_reference_page`, `sumoocr_reads_the_same_on_processor_and_card`; for S3.5 `lines_of_another_padded_width_never_share_a_batch`.
**Report:** `docs/benchmarks/results/<date>-ocr-search-effect/report.md`.

### Wave 4 — The switch

- [x] S4.1 The manifest: the new pack instead of the old one, a new `manifest_id`, `committed_manifest.rs`, the golden notices, the
  size of the download in the user guide and on the site, README (scripts that OCR reads), and the changelog. A pull request of
  its own; it waits for the asset release
- [x] S4.2 The proof in the real app, apart from the user's own (own identifier): an installation with the old pack and an index with
  scans gets the new build and the new pack from the release. No page is read again, old text is found, a new scan is read by the
  new model, on the processor and on the card; and a new installation gets only the new pack

**Acceptance:** S4.2 as described, with the counts of queued jobs, renderings, and embeddings from the log.
**Tests:** `committed_manifest.rs`: the default set names the new pack and the `replaced` list the old one, and no id is in both; the
golden notices; `an_installation_with_the_old_pack_plans_only_the_new_one`. The card in both themes and both languages goes to the
maintainer queue.

## Affected files and modules

- `crates/seeky-store/src/ocr.rs`, `reader.rs`, and `tests/ocr_backfill_enqueue.rs`
- `crates/seeky-engine/src/indexing/{ocr,ocr_lane,scheduler}.rs`, `src/engine.rs`, `src/capability.rs`, and tests
- `crates/seeky-core/src/extraction.rs` (one function goes)
- `crates/seeky-provision/src/{provision,cache}.rs`, `manifests/{stable,replaced}.json`, and tests
- `crates/seeky-infer/src/{benchmark,runtime}.rs` (the OCR part of the speed test alone) and `tests/` (the test with the real model, its
  fixture)
- `apps/desktop/src-tauri/src/` (one command, one event token)
- `apps/desktop/src/indexing/`, `src/settings/`, `src/i18n/locales/`
- `tools/model-export/`
- docs: ADR-0049, 0060, 0128 (status lines), 0129, 0130, 0131; SPEC-0008, 0009, 0012, 0013, 0014; architecture; candidates; user guide; site

Public contracts (AGENTS.md §4.2):

| Contract | Change | What an existing installation sees |
|---|---|---|
| Asset manifest | another OCR pack, new `manifest_id` | the old pack works until the new one is there |
| List of replaced packs | new embedded file, in the form of the manifest; never published, never a source of a download | nothing |
| `provisioned.json` | none | an older app still reads it |
| `OptionalPack` payload (packs in Settings) | one additive field: the state of the update (none, waits, runs, refused) | the interface is built with the app, so both change together |
| Tauri command | one new: install the update of the OCR pack now | the same |
| Provision events | one new token of `ProvisionOperation` for this update; its events tell Settings when to read the list again | the same; the card for the first installation ignores the token |
| `DefaultSetPlan` payload (`plan_first_run`, the card) | a replaced pack counts as installed, so the card does not appear for it | no card after the update |
| Network | one download of the OCR pack after an update of the app, without a click, only with OCR on (ADR-0131) | described in the user guide |
| `ocr_files`, `ocr_pages` | no change of the schema; a file can have pages of two models | the old rows count as they are |
| Settings | two internal keys: the id of a pack that failed its proof with the version of the app that tried it, and a measurement of OCR that waits (SPEC-0012-R72); `ocr.preprocessing_version` stays 1 | an old file loads as it is |

An older app that opens an index of the new one still has the old rule. With the new pack installed it reads all pages of the old
model again and can lose text in other scripts; with the old pack, it reads those of the new model again. Going back to an older
version is not supported, and the changelog of the release says it.

Performance: Wave 1 removes work. Its queries lose conditions and gain none. No budget gets worse; O1 to O4 are measured in S3.2, and
R3, S2, and S5 do not depend on the model beyond its smaller memory.

## Risks and rollback

| Risk | How it shows | What then |
|---|---|---|
| A file with a stale outcome waits for ever, because only the change of the engine queued it | S1.2 tests each outcome (`image_only`, `unavailable`, `partial_ocred`, `failed`) with another model | the outcome keeps its own condition in the search |
| A page on which the old model failed for a reason of its own stays without text, because a new model is no reason to try it again | the count of failed pages in the health of the folder | the file changes, or an update raises the recipe version (R33); accepted in ADR-0129 |
| The converted files differ on another computer | hash check in S3.1 | the files are built once, and the release holds them |
| The new model harms search in a kind of scan that nobody measured | S3.3; reports of users | revert S4.1: the old pack comes back as "the new one". What the new model has read by then stays, also where it is wrong; only `ocr.preprocessing_version` repairs it, and that reads everything again. So the revert is only partial, and S3.3 has to come before the switch |
| The asset release misses a file | the download fails; the release tool refuses the tag | S4.1 waits; nothing reached a user |
| Another installed pack is damaged, and each activation checks all of them | the update fails at each start, OCR stays on the old model | Repair; accepted in ADR-0131 |
| The measurement after the replacement fails or is cut off | OCR on the processor, faster than the old model there | the speed test in Settings, as for any model without a measurement |
| A download that nobody asked for surprises someone | a report of a user | the user guide says it; it happens only with OCR on, for one pack of a few megabytes |

Waves 1 to 3 can be reverted alone, and Wave 1 changes no stored data. Wave 4 can be reverted only in part (table).

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| Q1 | When is the asset release published? | with the next app version; at once | after Wave 3, just before the next app version | S4.1 |

Q1 is answered: at once. The maintainer authorized an agent to publish it on 2026-12-28.

## Decisions

### D10 — The questions about scans on the desk favor no model (2026-12-28)

- By: llm:claude-opus-5-6
- The plan said that the 52 questions of the kind `scan` were made from text that the old model had read. That is wrong: `seeky-bench desk-questions` reads
  the corpus, not an index, and its passages are the text that the generator wrote (SPEC-0004-R31). Found when the new model gained 19.9 points on them, which the
  wrong sentence could not explain
- Nothing changes in the questions, the limits, or the runs. The report says it
- Revert: nothing to revert

### D9 — How an installation takes its turn (2026-12-27)

- By: llm:claude-opus-5-6
- **The turn is in the engine** (`installations.rs`), in front of the lock of the provisioner, which still only refuses. An action of
  the user waits and is never refused; the update starts only when nothing runs and nobody waits
- **A source that hangs keeps nobody waiting.** The timeout of the transport is 60 s and covers a whole file, so a shorter one would
  fail on slow lines. The requests and reads of the update run on a thread that is left behind when an action arrives; it ends with
  the timeout. The download goes on from its part file at the next try
- **The button is an action of the user.** Another action waits for its download, as for each other download today
- **A failed update has a line in the log** and no event of a failure, because the interface shows nothing then (SPEC-0014-R157)
- Revert: `installations.rs`, `engine/ocr_update.rs`, `cancel.rs` in `seeky-provision`

### D8 — What the proof and the sweep do in the corners (2026-12-27)

- By: llm:claude-opus-5-6
- **A second try.** ONNX Runtime does not say that memory ran out; it gives an error like any other. So a new pack that fails is refused
  only when the installed one reads the page right after it and the new one then fails again. A lasting fault repeats, a shortage passes
- **The sweep needs a record that names an OCR pack.** With an empty or torn record nothing is removed, because the only pack that is
  left may be any of them
- **An installed pack that is damaged** still fails the whole apply when the new one cannot be proved, because each activation checks all
  packs (ADR-0131 says so). Repair offers the new pack then
- **The import of a bundle** takes the OCR pack of the bundle without the proof. No part of the app calls it today; whoever connects it has
  to add the proof
- Revert: `ocr_proof.rs`; `left_packs` in `provision.rs`

### D7 — The fault of the batches is repaired before the search is measured (2026-12-27)

- By: llm:claude-opus-5-6
- What was found: Seeky pads the lines of a batch to the widest one, and the width of the padding changes what the model reads. The batches
  are of 4 lines on the processor and of 16 on the card, so on the page of the speed test SumoOCR reads 3 of 24 lines with another letter
  on the card. With equal batches there is no difference. SPEC-0009-R35 already asks for the same text as line by line. The model in use
  has the same fault; there it changes only the confidence on that page
- Options: leave it; the same batch size on both; only lines of one padded width in a batch
- Chosen: the last. The text of a line then depends only on the line. The first run of S3.3 was stopped, because it measured the old way
- `ocr.preprocessing_version` stays: raising it reads all pages of all users again, and the maintainer decided against that (D3). What was
  read stays as it is
- Revert: `line_batches`

### D6 — Which pack does a rebuild of the record take when both are complete? (2026-12-27)

- By: llm:claude-opus-5-6
- Options: the pack of the manifest; the replaced one
- Chosen: the replaced one. A proved change deletes the old folder, so when both are there, the new one is not proved, and OCR must work.
  The update then finds the files of the new pack and only has to prove them. The plan said the opposite before; the reviewer found the gap
- Revert: one condition in `rebuild_from_cache`

### D5 — Whoever used OCR before the update gets the new model without a click (2026-12-27)

- By: the maintainer
- Options: a card with a button; an update by itself
- Chosen: by itself, and OCR must not be off after the update. ADR-0131 says when it happens and what happens when it fails. The
  measurement for the graphics card and the exclusion of the other packs are additions of llm:claude-opus-5-6
- Revert: supersede ADR-0131; the button in Settings stays

### D4 — The new model comes from the asset release, not with the installer (2026-12-27)

- By: llm:claude-opus-5-6, after a question of the maintainer
- Options: the asset release on GitHub, as today; inside the installer
- Chosen: the asset release. OCR needs ONNX Runtime, which is downloaded too, so the installer would gain nothing alone
- Revert: add the pack to the resources of the installer and a second source to the provisioner

### D3 — The preprocessing version still reads everything again (2026-12-27)

- By: llm:claude-opus-5-6
- Options: only the model leaves the rule; the preprocessing version leaves it too
- Chosen: only the model. The maintainer's decision is about the model, and an error of Seeky's own preprocessing must stay
  repairable. This plan does not raise the version
- Revert: remove the condition in the same places

### D2 — The lost characters are acceptable (2026-12-27)

- By: the maintainer
- Options: accept them and plan the change; keep the model of today
- Chosen: accept. Latin script is enough for OCR, and a search does not contain Greek letters or mathematical signs, so the
  match is not affected
- Revert: keep PP-OCRv6 tiny

### D1 — A new OCR model reads and embeds nothing again (2026-12-27)

- By: the maintainer
- Options: SPEC-0009-R20 as it is; change it
- Chosen: change it. The change of the OCR model is no reason to read or to embed again
- Revert: ADR-0129 would have to be superseded

## Log

- 2026-12-28 — llm:claude-opus-5-6 — S4.2 done, and with it the plan. With the maintainer's authorization the agent published `assets-stable-2026.12.28.1` (36 files; all of them
  downloaded again without a login, and each has its SHA-256) and merged pull requests 260, 261, and 262. In the real app the new pack came from GitHub 2.6 seconds after the engine
  opened, without a click; the rows of jobs, pages, passages, and vectors were the same before and after, so nothing was queued, read, or embedded again. New scans were read by the
  new model on the processor and on the card, and a first installation got only the new pack. The table is in [`update-check.md`](update-check.md).
- 2026-12-28 — llm:claude-opus-5-6 — The update was tried in the real app before the release, with the files on a server on the same computer: it works, without a click, without
  a network too, and no page was read again. The table is in [`update-check.md`](update-check.md). S4.2 stays open for the files on GitHub.
- 2026-12-28 — llm:claude-opus-5-6 — S4.1 done, on a branch of its own that waits for the asset release. Of the nine packs only the one of OCR changes; its seven files have the hashes and sizes of the
  pack that the recipe builds. PP-OCRv6 tiny is the first entry of the list of replaced packs. `stage_pack --reuse` takes the files that are published already, because three packs have no recipe.
  The check of the release payload lists each address that the program contains, so `huggingface.co/docsumo/` is there now. 3,834 Rust tests and 767 of the frontend pass.
- 2026-12-28 — llm:claude-opus-5-6 — S3.4 done: ADR-0130 and SPEC-0009 v0.22 accepted by another session (llm:claude-sonnet-5-6). It recomputed the numbers from the data files
  and first asked for changes: the ADR still said that the old model misses O2 on the card, which S3.5 has ended, and it had the speed and energy from before S3.5. `candidates.md`, both indexes, ADR-0049,
  and the queue follow; `publishing.md` and `update-check.md` are the scripts for what waits for the maintainer.
- 2026-12-28 — llm:claude-opus-5-6 — S3.3 done; both conditions hold ([report](../../benchmarks/results/2026-12-28-ocr-search-effect/report.md)). (a) Over 988 questions nDCG@10 rises by 2.3 points,
  and by 19.9 on the 52 about a scanned page, because the new model has 196 of their 234 words and the old one 141. No group loses more than 2.0. (b) On 240 questions about printed pages the
  right page keeps its place in every one; the texts differ, but both models miss less than 0.3 % of the words there, so this set could only have shown a loss. Speed and energy were measured again with
  S3.5 on a quiet computer: 31 % to 48 % more pages per second and 24 % to 31 % less energy for a page. O1 to O4 hold on T2.
- 2026-12-28 — llm:claude-opus-5-6 — S2.4 done; SPEC-0012-R72 is Implemented and Wave 2 complete. A small file beside the measurements says that the test is due. It goes
  before the test begins, so a crash or a failure never repeats it, and an end of the app before it leaves it for the next start. Not covered by a test: the end of the app
  during the test, which behaves as in the manual one.
- 2026-12-28 — llm:claude-opus-5-6 — S2.10 done: the speed test takes the parts that it measures; without the text model it makes no session of it and leaves its records.
  Only the whole test tries refused providers again, because that is the retry of the user (SPEC-0012 §5.6).
- 2026-12-27 — llm:claude-opus-5-6 — S3.5 done (D7), with SPEC-0009 v0.21 accepted at the second review: R9 had promised the same text on every platform, which was
  never true. On the 420 test pages the processor and the card differ on 5 pages instead of 239 with SumoOCR, and on 9 instead of 278 with the
  current model. No language and no kind of page is worse beyond its interval; the card now reads as well as the processor. The cost, measured on a computer
  that was not quiet: recognition on the processor takes 6 % to 8 % longer (median 238 instead of 224 ms, SumoOCR 143 instead of 133 ms), a whole page 3 % to 4 %; on the card
  there is no difference. The report of S3.3 gets the final numbers.
- 2026-12-27 — llm:claude-opus-5-6 — S2.5 done; SPEC-0014-R157 is Implemented. The card for the first installation leaves a replaced pack out, unless
  something else is missing too: then the click downloads both, and the card counts both. **Optional packs** shows the state and has the
  button, and a repair of a damaged replaced pack says where the update is. The user guide no longer calls OCR planned. The manual check is in the queue.
- 2026-12-27 — llm:claude-opus-5-6 — S2.9 and S2.3 done in one commit, because the tests of the one need the other; SPEC-0013-R50 is Implemented. An
  engine with OCR on and a replaced pack downloads the new one after the start, proves it, and uses it, and an action of the user ends
  that download within a moment, also when the source hangs (D9). The commit of S2.2 had left the check `inspection` red, because only
  the tests near the change had run; the commit after it repaired that.
- 2026-12-27 — llm:claude-opus-5-6 — S2.2 and S2.8 done in one commit, because they were tested together; SPEC-0013-R49 is Implemented. A new OCR
  pack loads on the processor and reads the page of the speed test before the record names it, and the next pass uses it without a
  restart. A refused pack is noted in a file of its own with the version of the app. D8 has the corners.
- 2026-12-27 — llm:claude-opus-5-6 — S3.2 done. The converted FP32 pack reads the pages of the fixture as the published INT8 files do in another
  runtime, and as they were written; the processor and the card give the same text there. The page of the speed test is read by both packs. It also
  showed a fault that is older than the new model: D7 and the new step S3.5. O1 to O4 are measured with S3.5 and S3.3.
- 2026-12-27 — llm:claude-opus-5-6 — S1.4 done, and with it Wave 1; SPEC-0009-R20 is Implemented. The test compares all rows of all tables before and after
  another model arrives, with a restart, OCR switched off and on, and a scan that the first model had only partly read. No fault of the app came up.
  `seeky-store` gets the feature `every-row` for it, which no program asks for, because only that crate may open the database (SPEC-0001-R13).
- 2026-12-27 — llm:claude-opus-5-6 — S2.7 done; R48 is Implemented. Repair checks a replaced pack by its record, the rebuild takes a complete
  one before the pack that replaces it, and a request for a pack of the list is refused in the one place that all downloads pass.
  Seen and left alone, older than this plan: no code of the application calls `rebuild_from_cache`, so a torn record is not rebuilt.
- 2026-12-27 — llm:claude-opus-5-6 — S2.6 done: `manifests/replaced.json` is compiled into the application and empty until S4.1. An installed
  pack of the list is in the notices, and in the list of packs it stands where the pack that replaces it would say "not installed".
- 2026-12-27 — llm:claude-opus-5-6 — S3.3, the tool, before the first run: `tools/seeky-bench/scripts/ocr_search.py` has the rule of the questions
  (b) in its first lines and makes 240 questions for the 120 pages (33 were made again because another text had all their words). The interval draws pages,
  not questions, because the two questions of a page depend on each other. The questions and the pages stay outside the repository. `sdc-desk` was
  built again and has the hash that its questions ask for.
- 2026-12-27 — llm:claude-opus-5-6 — S3.1 done: `stage_pack` builds the pack from the published INT8 files at the full revision
  `09471fb1612668491f9904a14e0407e76d7aaae8`. In a new environment with the pinned versions (onnx 1.19.1) it gave twice the same bytes as
  the files that were measured (made with onnx 1.24.0). The NOTICE also has the credits that the source asks for its training data.
- 2026-12-27 — llm:claude-opus-5-6 — S1.5 done: SPEC-0008 v0.31 (delegated review: accepted), and the unused comparison is gone.
- 2026-12-27 — llm:claude-opus-5-6 — S1.3 done: a pass keeps every page that was read, whichever model read it. A row of a file that says
  less than its pages do is written again without a look at the pages: a reading that ended early with another model left such rows.
  `ocr_second_pass_over_an_unchanged_file_calls_no_engine` stated the old rule too and states the new one now.
- 2026-12-27 — llm:claude-opus-5-6 — S1.2 done: the store looks for files by the preprocessing version, never by the model. Without an
  engine it finds only what waits with any engine. Next: S1.3.
- 2026-12-27 — llm:claude-opus-5-6 — the maintainer asked in chat for all waves of this plan, without a merge into `main`. S2.1 done:
  SPEC-0012 v0.22, SPEC-0013 v0.13, SPEC-0014 v0.57. The reviewer refused the first texts (six findings of one sentence each) and
  accepted the corrected ones.
- 2026-12-27 — llm:claude-opus-5-6 — the maintainer asked in chat for this wave, at the same time as Wave 4 of
  `2026-12-27-economical-and-full-speed-modes`. S1.1 done: SPEC-0009 v0.20. The reviewer refused the first text (it contradicted R40
  when no engine is installed, and three places still had the old rule) and accepted the corrected one. Next: S1.2.
- 2026-12-27 — llm:claude-opus-5-6 — plan, ADR-0129, and ADR-0130 written; next: the review.
- 2026-12-27 — llm:claude-opus-5-6 — third look: plan, ADR-0129, and ADR-0131 accepted, ADR-0130 accepted as a proposal. The six
  notes of the reviewer are in S2.2, S2.5, S2.8, and S2.9. Next: S1.1.
- 2026-12-27 — llm:claude-opus-5-6 — second review: ADR-0129 accepted, the plan and ADR-0131 rejected. Worked in: the new model has to
  read a page before the old one goes, one installation at a time, the missing contracts, the folder that Windows holds, the empty
  list until S4.1, smaller steps.
- 2026-12-27 — llm:claude-opus-5-6 — the maintainer asked for an update without a click (D5): ADR-0131, Wave 2 rewritten.
- 2026-12-27 — llm:claude-opus-5-6 — first review (llm:claude-sonnet-5-6): plan rejected, both ADRs accepted as proposals. All eight
  findings are worked in: the license data of a replaced pack, the order of the spec and its tests, the text of R20 for failed and
  empty pages, the payload of the card, the locked folder, the limits of a rollback, the questions about scans, and what ADR-0130
  left out.
