# SumoOCR tiny becomes the OCR model, and nothing is read again

- **Status:** draft
- **Owner:** llm:claude-opus-5-6
- **Approved:**
- **Updated:** 2026-12-27
- **Branch:** `plan/2026-12-27-sumoocr-default`
- **Records:** ADR-0129 (supersedes in part ADR-0060 and ADR-0128), ADR-0130 (supersedes in part ADR-0049); SPEC-0009 (R19,
  R20, R31, R33), SPEC-0008-R23, SPEC-0013 (one new requirement), SPEC-0014 (one new requirement)

## Current state

- **Next:** the review of this plan and of ADR-0129; then S1.1
- **Work in progress:** none
- **Verify before continuing:** `cargo test -p seeky-engine --test ocr_scheduling`
- **Notes for the next agent:** ADR-0130 stays `Proposed` until S3.3 has its result. S4.1 is not merged before the maintainer
  has published the asset release (see "Order of landing").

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

**Done when** a new installation gets the new pack; an installation with the old pack keeps its text and its vectors, is
offered the new pack with the right words, and reads new scans with it; and a report shows that search does not get worse.

## Scope and non-scope

- In scope: the rule, the replaced pack, the recipe, the evidence on search, the manifest, and the texts that name the scripts.
- Not in scope:
  - publishing the asset release and the app (the maintainer; AGENTS.md §4.5);
  - cutting the lines from the full page, and the number of OCR threads at full speed (follow-ups of the report, own plans);
  - a second OCR pack for other scripts;
  - an automatic speed test after the replacement (SPEC-0012); the card says that the test is needed.

## Approach and rejected alternatives

**The rule (ADR-0129).** The engine id and revision leave every comparison. The preprocessing version stays, as the way to
read again on purpose. SPEC-0009-R20 will say:

> A page shall be read only when it has no stored text of this version of the file: it was never read, its picture differs from
> the recorded one, or its stored text cannot be read; or when `ocr.preprocessing_version` differs from the recorded one. The
> engine id and the engine revision shall decide nothing: when another OCR model is active, a stored page keeps its text, its
> passages, and its vectors, no file is queued for it, and nothing is rendered or written (ADR-0129). The pages of one file may
> come from different models, each with its own record. A page that failed is recognized again when the file changed, or by R33,
> not because the model changed.

R19 loses the idea that a file has one engine: the row of the file names the model of the last pass that stored something. R31 no
longer finds "a page that another engine read". R33 folds a page of any engine. §5.2 and §5.3 follow. SPEC-0008-R23 loses its
comparison, which SPEC-0009-R20 owns; the function `OcrProvenance::requires_reocr` is used by no code and goes with its test.

**The replaced pack.** An installed asset that the manifest does not name, while it names another one of the same class, is
*replaced*, not unknown. It works, its notices come from its own installed license files, Repair checks it against the hashes
recorded at its installation, and Settings shows it as installed with an update. Any other asset that the manifest does not name
stays an error.

**The files.** The recipe downloads the published INT8 files at a fixed revision, checks their hashes, converts them with our own
command, and checks the hashes of the result. The conversion exists (`remove_quantization` in `ocr_compare.py`) and moves to the
recipe tool.

| Alternative | Why not |
|---|---|
| Keep the rule and read everything again in the background | Refused by the maintainer; ADR-0129 |
| Give the new pack the id of the old model, so that the rule does not fire | The record of each page would lie about its model |
| Put the pack into the installer | It fits, but OCR also needs ONNX Runtime, which is downloaded, and there would be two ways to install a pack |
| Download the new pack without asking | The app promises "Nothing is downloaded until you ask" |
| Remove the old pack at the update | OCR would stop until the download, and offline for good |

### Order of landing

1. Waves 1 to 3 by pull request, without the change of the manifest. They are right for the model of today too.
2. The maintainer publishes the asset release. It needs **all** files of the manifest, not only the OCR pack, and comes from the
   maintainer's machine (`seeky-publish --store gh`), because three packs have no automated recipe.
3. The pull request with S4.1 (manifest) is merged. Before step 2, the download of a build from `main` would fail.
4. S4.2, then the maintainer publishes the app.

## Waves

### Wave 1 — A page that was read stays

- [ ] S1.1 ADR-0129 accepted; SPEC-0009 (R19, R20, R31, R33, §5.2, §5.3) and SPEC-0008-R23 amended, with the names of the tests
  below; `docs/architecture/indexing.md`; the status lines of ADR-0060 and ADR-0128, and the index. `requires_reocr` goes
- [ ] S1.2 The store: `reocr_candidates` and the coverage of a partly read file do not look at the engine
- [ ] S1.3 The pass: a stored page counts, and an unchanged picture keeps its text, whichever model read it; no row is written
  only for a new model
- [ ] S1.4 The whole way in one test of the engine: an index with scans gets another OCR model, restarts, and does nothing;
  then a new scan and a changed page are read by the new model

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

- [ ] S2.1 SPEC-0013 and SPEC-0014 get one requirement each (delegated review). The notices, Repair, and the list of packs know a
  replaced pack
- [ ] S2.2 After the download the app uses the new pack without a restart: the loaded OCR model is released and loaded again, and
  the folder of the old pack goes, also when its model was loaded
- [ ] S2.3 The card says what it offers: with everything else installed it has a title and a text for an update. When the replaced
  model had a speed test, it says that the test has to run again before OCR can use the graphics card. en and pt

**Acceptance:** with an old OCR pack and a manifest that names a new one: the notices are complete, Repair finds no fault, Settings
shows OCR as installed with an update, OCR reads scans. After the download the next page is read by the new model, and the old
folder is gone. An asset that the manifest does not know and that has no replacement is still an error.
**Tests:** `seeky-provision`: `notices_cover_a_replaced_pack`, `repair_checks_a_replaced_pack_by_its_recorded_hashes`,
`an_unknown_asset_without_a_replacement_is_still_refused`; engine: `a_replaced_ocr_pack_is_installed_with_an_update`,
`the_new_ocr_pack_reads_the_next_page_without_a_restart`; a Windows test that the folder of a loaded pack can be removed
(`hw-tests`); frontend unit tests of the card for a first installation, an update, and an update with a former speed test.

### Wave 3 — The pack and its evidence

- [ ] S3.1 The recipe `tools/model-export/recipes/sumoocr-tiny`: source, conversion with fixed versions, hashes of source and
  result, `model.json`, characters, LICENSE, and a NOTICE that names both origins and our change. `stage_pack` can build it
- [ ] S3.2 The parity of the pack: FP32 against the published INT8 files, and the processor against the card, on the redistributable
  pages of the fixture; the test with the real model and its reference move from the old pack to the new one; the page of the
  speed test is read by the new model
- [ ] S3.3 The effect on search: the `dev` split of `sdc-desk`, a new index for each model with nothing else different, processor,
  report. First count the questions whose answer is a scanned file. With fewer than 50 distinct ones, also one question for each of
  the 120 printed pages of the comparison, made from the page by a rule and not by a model
- [ ] S3.4 ADR-0130 accepted with that result; the places of SPEC-0009 that name the old model; `candidates.md`; the queue

**Acceptance:** two builds of the recipe on one computer give the same hashes. The pack meets O1 to O4. On `sdc-desk` no group with at
least 50 distinct questions loses more than 2.0 points of nDCG@10 (Q2), and the questions about scans lose no more than 2.0 points;
the interval is reported, and where it reaches below −2.0 the report says so. If this fails, S3.4 and Wave 4 stop and the maintainer
decides.
**Tests:** `tools/model-export`: the recipe refuses a source with another hash, and a result with another hash; `hw-tests`:
`sumoocr_reads_the_reference_page`, `sumoocr_reads_the_same_on_processor_and_card`.
**Report:** `docs/benchmarks/results/<date>-ocr-search-effect/report.md`.

### Wave 4 — The switch

- [ ] S4.1 The manifest: the new pack instead of the old one, a new `manifest_id`, `committed_manifest.rs`, the golden notices, the
  size of the download in the user guide and on the site, README (scripts that OCR reads), and the changelog. A pull request of
  its own; it waits for the asset release
- [ ] S4.2 The proof in the real app, apart from the user's own (own identifier): an installation with the old pack and an index with
  scans gets the new build and the new pack from the release. No page is read again, old text is found, a new scan is read by the
  new model, on the processor and on the card; and a new installation gets only the new pack

**Acceptance:** S4.2 as described, with the counts of queued jobs, renderings, and embeddings from the log.
**Tests:** the tests of the manifest and of the notices; the card in both themes and both languages goes to the maintainer queue.

## Affected files and modules

- `crates/seeky-store/src/ocr.rs`, `reader.rs`, and `tests/ocr_backfill_enqueue.rs`
- `crates/seeky-engine/src/indexing/{ocr,ocr_lane,scheduler}.rs`, `src/engine.rs`, `src/capability.rs`, and tests
- `crates/seeky-core/src/extraction.rs` (one function goes)
- `crates/seeky-provision/src/provision.rs`, `manifests/stable.json`, and tests
- `crates/seeky-infer/tests/` (the test with the real model, its fixture)
- `apps/desktop/src/indexing/`, `src/settings/`, `src/i18n/locales/`
- `tools/model-export/`
- docs: ADR-0049, 0060, 0128 (status lines), 0129, 0130; SPEC-0008, 0009, 0013, 0014; architecture; candidates; user guide; site

Public contracts (AGENTS.md §4.2):

| Contract | Change | What an existing installation sees |
|---|---|---|
| Asset manifest | another OCR pack, new `manifest_id` | the old pack works until the user downloads the new one |
| `OptionalPack` payload | one additive field for the update | nothing, if it does not read the field |
| `ocr_files`, `ocr_pages` | no change of the schema; a file can have pages of two models | the old rows count as they are |
| Settings | none; `ocr.preprocessing_version` stays 1 | nothing |

An older app version that opens an index of the new one reads the pages of the new model again, because it still has the old rule. It
loses no file.

Performance: Wave 1 removes work. Its queries lose conditions and gain none. No budget gets worse; O1 to O4 are measured in S3.2, and
R3, S2, and S5 do not depend on the model beyond its smaller memory.

## Risks and rollback

| Risk | How it shows | What then |
|---|---|---|
| A file with a stale outcome waits for ever, because only the change of the engine queued it | S1.2 tests each outcome (`image_only`, `unavailable`, `partial_ocred`, `failed`) with another model | the outcome keeps its own condition in the search |
| The converted files differ on another computer | hash check in S3.1 | the files are built once, and the release holds them |
| The new model harms search in a kind of scan that nobody measured | S3.3; reports of users | revert S4.1: the old pack comes back as "the new one". No page is read again then either |
| The asset release misses a file | the download fails; the release tool refuses the tag | S4.1 waits; nothing reached a user |
| `Auto` leaves the card after the update until the speed test runs | OCR on the processor, faster than the old model there | the card says it (S2.3) |

Each wave can be reverted alone. Wave 1 changes no stored data.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| Q1 | When is the asset release published? | with the next app version; at once | after Wave 3, just before the next app version | S4.1 |

Q1 is in [`maintainer-queue.md`](../maintainer-queue.md).

## Decisions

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

- 2026-12-27 — llm:claude-opus-5-6 — plan, ADR-0129, and ADR-0130 written; next: the review.
