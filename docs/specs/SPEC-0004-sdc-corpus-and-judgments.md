# SPEC-0004 — Seeky Desktop Corpus and relevance judgments

| Field | Value |
|---|---|
| Status | Accepted (maintainer pre-approval in /goal; amendments approved 2026-11-27 and 2026-11-28) |
| Version | 0.28 (plan `2026-12-25-search-ranking`, S1.6, S1.16: `sdc-desk-v1` is published; R31 and R32 are implemented, and §5.4 says where the set lives); 0.27 (a hosted model may read public text that anyone may pass on, after a decision of the maintainer for the corpus: R21, §5.5, §5.6, ADR-0108; plan `2026-12-25-search-ranking` S1.16); 0.26 (a published 0 of a public file is one that the rule and the checker both gave, the order of the work, and the smallest number of `trim`: §5.4, §5.6; plan `2026-12-25-search-ranking` S1.16); 0.25 (a rule judges the pooled files that are not synthetic, and a model on this computer checks it: R20, §5.6; plan `2026-12-25-search-ranking` S1.16); 0.24 (when the words of two places make another file a rival, two ways to ask in other languages, and no question about a file that the application does not read: R31, §5.4; plan `2026-12-25-search-ranking` S1.6); 0.23 (a second reviewer who does not accept a verified question disagrees with it: §5.5, §5.6; plan `2026-12-25-search-ranking` S1.16); 0.22 (which other file makes a question with words of two places useless: R31, §5.4; plan `2026-12-25-search-ranking` S1.9); 0.21 (the license of a dataset is that of its authors: §4.2, R29; plan `2026-12-25-search-ranking` S1.18), 0.11 to 0.26 accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.20 (what may be sent to a model, and a disagreement of two reviewers: §5.5, §5.6; plan `2026-12-25-search-ranking` S1.16); 0.19 (the words of a question that a rule makes: §5.4; plan `2026-12-25-search-ranking` S1.6); 0.18 (which words of a question without an answer count: §4.5); 0.17 (the smallest numbers of Portuguese and English questions in a set split by family: R17, R31); 0.16 (the questions that a model writes for `sdc-desk-v1`, and their pool); 0.15 (how the questions of `sdc-desk-v1` are drafted and checked); 0.14 (sets split by family, and the records of questions without an answer; 0.13: the sources of `sdc-desk` as they are built; 0.12: the words of a `content` question, and the targets of a `name` question; 0.11: names of tests, and three proportions of `sdc-desk`, corrected; 0.10: the desk corpus and its questions: R28–R32, [ADR-0105](../adr/0105-a-measurement-names-what-it-measured-and-expires.md), plan `2026-12-25-search-ranking`, accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-25, ADR-0029); 0.9: text corpus v1; offline `stamp-mtimes` restores declared dates on an existing tree, plan `2026-12-08-declared-mtimes-and-navigational-fusion`; adds category-scoped tool-draft provenance, model verification per ADR-0026, and hosted drafting for synthetic corpora per ADR-0028, a date revision for unversioned hosted models, per-document needles, and `sdc-v1` publication before run pooling; the WP-10.1 visual slice requires a later spec version) |
| Owner | Maintainer |
| Phase / work packages | Phase 1 — WP-1.3, WP-1.4; Phase 10 — WP-10.1 (later version) |
| Crates touched | None. Offline generator under `tools/sdc-generator/`; data under `bench/`; consumed by `seeky-eval` (SPEC-0003) |
| Governing docs | [vision](../product/vision.md) §2 (P3, P5–P8); [methodology](../benchmarks/methodology.md) §2, §6, §8.2 and §10; [ADR-0019](../adr/0019-single-inference-engine.md); [ADR-0021](../adr/0021-no-generative-models-in-product.md); [ADR-0026](../adr/0026-model-verified-evaluation-judgments.md); [ADR-0028](../adr/0028-hosted-drafting-for-synthetic-corpora.md); [ADR-0022](../adr/0022-permissive-license-gate.md); [ADR-0023](../adr/0023-multimodal-ready-engine.md); [ADR-0024](../adr/0024-source-code-indexing-opt-in.md); [SPEC-0001](SPEC-0001-workspace-and-crate-boundaries.md); [SPEC-0002](SPEC-0002-engine-api.md) |
| Benchmark gates | Supplies datasets for Q1–Q7 and the WP-1.8 smoke gate. This version defines no visual Q8 data and changes no latency or resource budget |

## 1. Problem and goal

Public passage-retrieval datasets do not reproduce the desktop-search jobs
Seeky must serve: forgotten filenames, identifiers buried in office files,
multilingual folders, long documents, duplicate versions, boilerplate, scanned
copies, and mixed semantic/metadata intent. Seeky therefore needs its own
reproducible corpus before it can choose models or ranking components without
overfitting to a public leaderboard or to a developer's files.

This specification defines the Seeky Desktop Corpus (SDC), its deterministic
generator, and its query and graded-judgment formats. The generated files must
exercise the real extractors through the headless `Engine` API, while canonical
text and passage locators remain independent of any engine chunking recipe.
Every source must be pinned and licensed for its intended redistribution mode.
Every item used for a gate must be traceable to its author or drafting model
and to its verification by a human or model reviewer; a draft is never an
authority (ADR-0021, ADR-0026).

Done for WP-1.3 is a reproducible `sdc-smoke` corpus committed within the size
cap, plus on-demand `sdc-s` and `sdc-m` profiles whose bulk output is not
committed. Done for WP-1.4 is a versioned set of at least 600 queries across
nine categories, with document- and passage-level judgments drafted and then
verified by a human or model reviewer before benchmark use. The WP-10.1 visual slice is deliberately
not part of version 0.1.

## 2. Scope

- **In:** source acquisition and license manifests; canonical document and
  passage representations; deterministic PDF, office, text, e-mail, and scanned
  rendering; exact/near-duplicate, version, rename/move, and boilerplate
  fixtures; `sdc-smoke`, `sdc-s`, and `sdc-m` profiles; nine text query
  categories; deterministic dev/test assignment; graded document and passage
  qrels; snippet evidence spans; duplicate-cluster labels; pooling and
  provenance; draft-to-verified workflow; validation of all committed SDC data.
- **Out:** public datasets and their download scripts (SPEC-0003/WP-1.5);
  metric and statistical definitions, TREC export, and test-split enforcement
  in `seeky-bench` (SPEC-0003); engine extractors and chunking (SPEC-0008);
  model weights or any inference in corpus generation; real-scan transcription
  procurement for OCR Stage A (WP-2.11 extends the truth data); visual units,
  visual queries, image-as-query data, and visual judgments (WP-10.1, later
  SPEC-0004 version); private user corpora; any product runtime or UI feature.

## 3. Requirements (EARS)

All requirements are open. The WP column is the implementation owner.

| ID | WP | Requirement | Verification | Status |
|---|---|---|---|---|
| SPEC-0004-R1 | WP-1.3 | The generator shall obtain every non-synthetic source item from a pinned source URL whose upstream revision, expected byte length, media type, and SHA-256 are recorded in a source manifest, and shall reject a missing pin or a digest mismatch. | `source_item_requires_complete_pin`; `source_download_rejects_sha256_mismatch` | Implemented (WP-1.3) |
| SPEC-0004-R2 | WP-1.3 | The generator shall record a license identifier, license-text URL and digest, redistribution class, and attribution/notice for every source item; if an item is ineligible for the committed permissive core, then it shall exclude that item from `sdc-smoke` and either reject it or isolate it in the separately licensed extension defined in §5.2. | `source_manifest_requires_license_and_notice`; `core_rejects_ineligible_or_missing_license`; inspection of notices | Implemented (WP-1.3) |
| SPEC-0004-R3 | WP-1.3 | When the source cache, profile, seed, generator version, and locked renderer environment are identical, the generator shall produce a byte-identical output tree, including file bytes, IDs, timestamps, JSONL ordering, and `corpus_hash`, without reading the wall clock, host name, user name, or absolute checkout path. | `same_seed_rebuild_is_byte_identical`; `manifest_contains_no_host_specific_data`; cross-platform golden hash check | Implemented (WP-1.3) |
| SPEC-0004-R4 | WP-1.3 | The generator shall emit the layout and versioned JSON/JSONL interfaces in §4.3, with POSIX relative paths, lowercase hexadecimal SHA-256 hashes, stable content references, and a manifest that detects any changed, missing, or additional output file. | `corpus_layout_matches_schema`; `manifest_detects_added_changed_and_missing_files`; `ids_and_target_hashes_survive_regeneration` | Implemented (WP-1.3) |
| SPEC-0004-R5 | WP-1.3 | The generator shall provide `sdc-smoke`, `sdc-s`, and `sdc-m` profiles with the limits in §4.4; the repository shall commit only the generated `sdc-smoke` corpus, and `sdc-s` and `sdc-m` shall be generated on demand without committing their bulk documents or sidecar JSONL. | `smoke_profile_meets_file_and_size_caps`; `scale_profiles_meet_document_and_passage_ranges`; repository-size inspection | Implemented (WP-1.3) |
| SPEC-0004-R6 | WP-1.3 | The generator shall use only public-domain or appropriately licensed sources or newly synthesized office content, and synthetic content shall use fictitious entities, reserved example identifiers, and no personal documents, credentials, real contact details, or secrets. | source review; `synthetic_content_uses_reserved_example_domains`; secret/personal-data scan | Implemented (WP-1.3) |
| SPEC-0004-R7 | WP-1.3 | The generator shall render the canonical block model into text PDF, DOCX, XLSX, PPTX, ODT, RTF, HTML, EPUB, EML, Markdown, TXT, and source-code fixtures, preserving canonical text references and structural locators for each renderer. | parameterized `renderer_round_trip_preserves_text_and_locators` for every format; extractor golden tests | Implemented (WP-1.3) |
| SPEC-0004-R8 | WP-1.3 | Where a scanned variant is requested, the generator shall render deterministic page images and image-only PDFs at the declared dpi, noise, skew, and compression settings, with no hidden text layer, and shall emit page-aligned known-text ground truth for extraction and OCR evaluation. | `scanned_pdf_has_no_text_layer`; `scan_recipe_is_deterministic`; `scan_truth_matches_canonical_pages` | Implemented (WP-1.3) |
| SPEC-0004-R9 | WP-1.3 | When duplicate injection is enabled, the generator shall create the configured exact-byte, exact-text, scanned, and near-duplicate relationships, assign cluster labels independently of file paths, and include renamed and moved copies without changing their stable document identities. | `duplicate_injection_counts_and_clusters_match_profile`; `renamed_and_moved_copies_keep_identity`; duplicate property tests | Implemented (WP-1.3) |
| SPEC-0004-R10 | WP-1.3 | When version injection is enabled, the generator shall create ordered version groups with explicit changed passages, `version_number`, and `is_latest` metadata, while assigning a distinct document ID to each version. | `version_groups_are_ordered_and_changed_spans_are_valid`; `each_version_has_distinct_document_id` | Implemented (WP-1.3) |
| SPEC-0004-R11 | WP-1.3 | When boilerplate injection is enabled, the generator shall insert the configured shared headers, footers, disclaimers, and navigation blocks and shall mark every injected passage and its source family without marking unique body text as boilerplate. | `boilerplate_counts_and_families_match_profile`; property test `only_injected_spans_are_boilerplate` | Implemented (WP-1.3) |
| SPEC-0004-R12 | WP-1.3 | Where a profile contains source code, the generator shall label it `file_class = "source_code"`, place it under a disjoint code root, and emit `default` and `code_enabled` roots such that `default` excludes all source code and `code_enabled` includes it, consistent with ADR-0024 and the conflict recorded in §7. | `default_root_contains_no_source_code`; `code_enabled_root_adds_only_code`; `code_queries_require_code_enabled_configuration` | Implemented (WP-1.3) |
| SPEC-0004-R13 | WP-1.3 | If a source manifest, cached source, profile, canonical document, or output sidecar is malformed, then the generator shall stop with a typed, location-bearing error and no panic, shall not silently skip the item, and shall leave any pre-existing output tree unchanged. | malformed-input matrix; `failed_build_is_atomic`; fuzz targets for JSON/JSONL and source-cache readers | Implemented (WP-1.3) |
| SPEC-0004-R14 | WP-1.3 | The generator shall be development-only tooling under `tools/sdc-generator/`, with the command interface in §4.1; only `fetch` may use the network, and `build`, `verify`, `stamp-mtimes`, and judgment validation shall work with networking disabled. | `build_and_verify_never_access_network`; command smoke tests; dependency/license inspection | Implemented (WP-1.3) |
| SPEC-0004-R15 | WP-1.4 | The query set shall represent exactly the nine category values in §4.5 in the query schema, and each query shall carry language, target-language, split, evaluation-configuration, and provenance fields; mixed metadata queries shall additionally carry structured filters rather than encoding them only in prose (the kind `typed_filter` of R30 is the exception). | `query_schema_accepts_all_nine_categories`; `mixed_metadata_queries_have_structured_filters`; malformed-query tests | Implemented (WP-1.4) |
| SPEC-0004-R16 | WP-1.4 | The full `sdc-v1` judgment set shall contain at least 600 distinct queries, at least 300 in each of `dev` and `test`, and at least 30 queries per category per split, assigned by the frozen stratified procedure in §5.4 before any system output is inspected. | `full_query_set_meets_category_and_split_minima`; `split_assignment_is_stratified_deterministic_and_predates_pools` | Implemented (WP-1.4) |
| SPEC-0004-R17 | WP-1.4 | The full query set of `sdc-v1` (R31 has the numbers for a set split by family) shall contain at least 100 Portuguese and 100 English monolingual queries overall and at least 40 of each per split, at least 30 cross-language queries per split, at least 20 queries each for Spanish, French, and German overall, and at least 10 non-Latin non-regression queries. | `language_and_cross_lingual_slices_meet_minima`; `non_latin_queries_are_non_regression_only` | Implemented (WP-1.4) |
| SPEC-0004-R18 | WP-1.4 | Document judgments shall use the graded schema in §4.6 with integer relevance 0–3 and the rubric in §5.5, and shall allow a known-item target, its explicitly judged duplicates, and multiple relevant exploratory documents without collapsing them into an assumed single answer. | `document_qrels_validate_grades_and_references`; `known_item_duplicates_and_multiple_relevant_docs_are_representable` | Implemented (WP-1.4) |
| SPEC-0004-R19 | WP-1.4 | Passage judgments shall reference stable canonical passage IDs and use integer relevance 0–3; where snippet evidence is supplied, its UTF-8 half-open offsets shall lie inside the referenced canonical passage and delimit the exact supporting text. | `passage_qrels_validate_grades_and_target_hashes`; `snippet_spans_are_ordered_in_bounds_and_exact` | Implemented (WP-1.4) |
| SPEC-0004-R20 | WP-1.4 | Every query, document judgment, and passage judgment shall carry `drafted_by`, `verified_by`, and `state` provenance; an LLM-drafted item shall also carry immutable model/revision and prompt-hash fields; a tool-drafted item shall carry an immutable tool id/version and config-hash field; `verified_by` shall name `human:<id>` or `llm:<model-id>@<revision>` reviewers, and an `llm:` reviewer shall never verify a record it drafted itself (ADR-0026); and an adjudicated item shall identify the adjudicator and at least two distinct participating reviewers. A tool draft is candidate data only: it has no authority over a relevance grade and must pass verification before any benchmark-eligible split; a tool shall draft only queries, and judgments of queries, in the §4.6 template-faithful categories and never a `cross_lingual` language slice. The one exception is the grade 0 that the rule of §5.6 gives a pooled file of a question on an invented file. | `provenance_is_complete_for_human_llm_and_tool_drafts`; `tool_draft_has_no_grade_authority`; `tool_draft_is_limited_to_template_faithful_categories`; `adjudication_requires_two_distinct_reviewers_and_an_adjudicator`; `model_reviewer_may_verify_but_not_its_own_draft` | Implemented (WP-1.4) |
| SPEC-0004-R21 | WP-1.4 | When an LLM drafts queries or candidate judgments, it shall run as development tooling, offline for any text that is neither synthetic nor public and free (a hosted model reads only synthetic, redistributable text, ADR-0028, and public text that anyone may pass on, ADR-0108), and a human or model reviewer (ADR-0026) shall verify the query intent and every relevance grade against the referenced corpus text before the item can enter a benchmark-eligible split. | workflow inspection; `llm_draft_cannot_be_promoted_without_verification`; `model_reviewer_may_verify_but_not_its_own_draft`; network-boundary test of drafting tool | Implemented (WP-1.4) |
| SPEC-0004-R22 | WP-1.4 | If an item is unverified or lacks required provenance, then the publisher shall refuse its promotion and the SDC loader shall reject any benchmark set containing it; rejected and draft records may retain an intended split only in the quarantined draft area and shall never enter `test`. | `draft_judgment_set_is_not_benchmark_eligible`; `unverified_item_never_enters_test`; `publish_refuses_unverified_and_missing_provenance` | Implemented (WP-1.4) |
| SPEC-0004-R23 | WP-1.4 | Once a judgment set has been used on `test`, the publisher shall keep its query membership and split assignments immutable and shall write corrections or additional judgments under a new judgment-set version rather than moving, deleting, or silently rewriting test history. | `frozen_test_membership_and_splits_are_immutable`; `correction_creates_new_judgment_set_version`; audit-trail inspection | Open |
| SPEC-0004-R24 | WP-1.4 | For each system under test, the pooling workflow shall union document and passage candidates through depth 20, include known targets and manually discovered candidates, and require every pooled candidate to have an explicit verified or adjudicated judgment before the judgment set is frozen; the `test` pooling panel shall be predeclared before the first test exposure and later candidates shall not expand it under the same judgment-set version. A question that asks for one known file by construction (R31) has no pool: that file and its copies are its only relevant files. | `pool_is_depth_20_union_of_all_systems`; `known_targets_and_manual_candidates_are_pooled`; `frozen_pool_has_no_unjudged_candidate`; `test_pool_panel_precedes_exposure` | Implemented (WP-1.4; sdc-v2 published) |
| SPEC-0004-R25 | WP-1.4 | The judgment schema shall distinguish an explicit grade 0 from an absent judgment and shall bind each judged target to its document or passage text SHA-256 so that stale judgments fail validation instead of silently attaching to changed content. | `explicit_zero_is_distinct_from_unjudged`; `changed_target_text_invalidates_qrel` | Implemented (WP-1.4) |
| SPEC-0004-R26 | WP-1.4 | The committed `sdc-smoke-v1` set shall provide at least five verified `dev` queries per category with document and passage judgments and no benchmark-eligible `test` split; its eight non-code categories shall support the default WP-1.8 run and its code category shall require a separate code-enabled run. | `smoke_queries_cover_every_category_five_times`; `smoke_has_no_test_split`; `smoke_default_and_code_runs_use_disjoint_configurations` | Implemented (WP-1.4, H6: `sdc-smoke-v1` published 2026-11-28) |
| SPEC-0004-R27 | WP-1.4 | Where `sdc-m` reuses the `sdc-s` query and judgment lineage, it shall preserve every judged target byte-for-byte and shall complete a new depth-20 pool top-up for candidates introduced at that scale before a new `test` gate is frozen. | `medium_profile_preserves_small_judged_targets`; `medium_test_freeze_requires_scale_specific_pool_topup` | Open |
| SPEC-0004-R28 | S1.5, S1.15 | The generator shall provide the profile `sdc-desk`, a corpus with the proportions of a real desk that §4.4 gives, within 2 points for each: kinds of files, exact copies, files without text, passages in long files, names of documents with glued words, and names of documents with a word of letters and digits. It shall be generated on demand, never committed, and byte-identical for the same seed and sources (R3). A picture without words and a PDF with one empty page (`format` `picture` and `empty-pdf`) are files without text: only their rows may have an empty `text`, they have no passage, and a judgment of them cites none, since their name is the evidence. | `the_desk_profile_is_deterministic`; `the_desk_profile_has_the_proportions_of_a_desk`; `only_a_file_without_text_may_have_an_empty_text`; `a_file_without_text_is_judged_by_its_name` | Implemented (S1.5, S1.15) |
| SPEC-0004-R29 | S1.15 | Where the corpus of a profile is never committed (§4.4), a source item may be a prepared public dataset of SPEC-0003 §4.2 (`origin = "dataset"`: dataset ID, language, fingerprint, hash of its texts, license) or a set of files of this repository (`origin = "repository"`: commit, paths, hash). Its class shall be `permissive-core` or `sharealike-extension` (§4.2), and, since the corpus is not committed, this repository redistributes nothing of it (ADR-0022). The notice of the source shall stand beside its manifest, in `bench/corpora/sdc/sources/notices/`, as that of every other source. The generator shall read them from the local copy, and shall refuse a copy whose hash is not the pinned one, and such a source in the profile of a committed corpus. | `a_dataset_source_is_refused_when_its_hash_differs`; `a_committed_corpus_refuses_a_dataset_source`; `a_dataset_source_names_the_terms_of_its_authors` | Implemented (S1.15) |
| SPEC-0004-R30 | S1.14 | A query may carry a `kind`, from the closed list of §4.5, that says how a person asked. Each kind of a question that has an answer belongs to one category. It may carry `answer`: `file` (only the judged files count, the default) or `family` (an exact copy counts as the file that it copies, SPEC-0003-R49). Sets without these fields stay valid, with the same query-set hash. | `every_kind_has_one_category`; `a_kind_goes_with_its_category_and_its_answer`; `a_set_without_kinds_keeps_its_hash` | Implemented (S1.14) |
| SPEC-0004-R31 | S1.6, S1.16 | The set `sdc-desk-v1` shall have the same number of distinct questions, at least 50, of each kind that has an answer in `dev` and in `test` (R32 has the rule for the others), and at least 200 Portuguese and 200 English ones in each split. No file, and no copy of it, shall be the target of questions in both splits. The number of words shall follow the lengths of real use (§5.4). Each question has a known target. For the kinds built from words of the target, the generator shall check that no other file outside its family has all of these words in one place (its name or one passage) and, for `name_and_detail` and `title_and_detail`, whose words come from two places, that none has the words of the name or title together and those of the detail together (§5.4), so the target and its copies are the only relevant files (for `name` and `no_text`, with the other files of the same name, §4.5). Questions of the kinds `conceptual`, `two_languages`, and `code` shall be drafted by a model or a person, not by a rule, and shall have the pool of R24 in both splits, made before any variant of the ranking runs on the set; a hosted model drafts them about synthetic files only (R21). Every question shall be verified as R20 to R22 say. | `the_desk_set_has_fifty_questions_of_each_kind_in_each_split`; `no_family_is_a_target_in_both_splits`; `the_target_is_the_only_family_with_the_words`; `a_question_of_two_places_has_no_rival_with_the_words_apart`; `another_language_is_asked_by_the_title_and_by_the_text`; `half_of_the_questions_of_another_language_have_words_of_the_title`; `a_file_that_the_application_does_not_read_is_no_target` | Implemented (ADR-0105, plan `2026-12-25-search-ranking`) |
| SPEC-0004-R32 | S1.6 | Questions without an answer shall be in a file of their own, `negative_queries.<split>.jsonl`, with the reason why nothing answers them, at least 50 in each split; the split is drawn from the ID of the question, since it has no target. They have no judgments, enter no average, and are reported by the number of results shown and how many of them have none of the words. | `questions_without_an_answer_never_enter_an_average` | Implemented (ADR-0105, plan `2026-12-25-search-ranking`) |

Status: `Open` → `Implemented` (code/data and tests merged, tagged with the WP)
→ `Verified` (applicable benchmark gate passed with a linked report). The
implementing commit updates only the relevant rows; the spec header and index
remain maintainer-controlled lifecycle records.

## 4. Interfaces

### 4.1 Tool location and commands

The implementation is a Python 3.12 package in `tools/sdc-generator/`,
installed only into an isolated development environment. It is dataset-prep
tooling, is never imported by an engine crate, and never ships. Its renderer,
font, and other dependency assets are hash-locked and license-checked as
required by §7.

After installation, commands run from the repository root:

```text
python -m sdc_generator fetch \
  --sources bench/corpora/sdc/sources \
  --cache <source-cache>

python -m sdc_generator build \
  --profile bench/corpora/sdc/profiles/sdc-smoke.json \
  --seed sdc-smoke-v1 \
  --sources bench/corpora/sdc/sources \
  --cache <source-cache> \
  --output bench/corpora/sdc/sdc-smoke \
  [--datasets <prepared-datasets>]

python -m sdc_generator verify \
  --output bench/corpora/sdc/sdc-smoke

python -m sdc_generator stamp-mtimes \
  --output bench/corpora/sdc/sdc-smoke

python -m sdc_generator judgments validate \
  --set bench/qrels/sdc/sdc-v1 \
  --corpus bench/corpora/sdc/sdc-s

python -m sdc_generator judgments validate \
  --set bench/qrels/sdc/drafts/sdc-v1 \
  --corpus bench/corpora/sdc/sdc-s \
  --allow-draft

python -m sdc_generator judgments draft \
  --questions <questions.json> [--questions <model.json>] \
  --corpus bench/corpora/sdc/sdc-desk \
  --set-id sdc-desk-v1 \
  --output bench/qrels/sdc/drafts/sdc-desk-v1 \
  [--missing-drafted-by llm:<id>@<revision> --missing-prompt-sha256 <hash>]

python -m sdc_generator judgments trim \
  --draft bench/qrels/sdc/drafts/sdc-desk-v1 [--per-kind <n>]

python -m sdc_generator judgments freeze-split \
  --draft bench/qrels/sdc/drafts/sdc-v1 [--corpus <corpus-dir>]

python -m sdc_generator judgments add-pool \
  --draft bench/qrels/sdc/drafts/sdc-desk-v1 \
  --pool <reviewed-pool> --corpus bench/corpora/sdc/sdc-desk

python -m sdc_generator judgments publish \
  --draft bench/qrels/sdc/drafts/sdc-v1 \
  --output bench/qrels/sdc/sdc-v1 [--corpus <corpus-dir>]
```

`fetch` downloads only public source and license URLs into a content-addressed
cache. `build` never downloads; a cache miss is an error. `--datasets` is the folder of the
prepared datasets that `sdc-desk` reads (default: `bench/datasets`). `verify` recalculates
all output hashes and validates cross-references. `stamp-mtimes` restores each
file's declared `metadata.modified_at` as its mtime on an existing tree (a
checkout or copy loses it; decision D-0095), validating every `corpus.jsonl`
row before touching any file, never creating a file, and exiting nonzero when a
declared file is missing. `judgments validate` checks
the schemas, cardinalities, target hashes, pool coverage, and provenance. It
rejects a frozen set containing drafts. `--allow-draft` is valid only under
`bench/qrels/sdc/drafts/` and never makes the set benchmark-eligible.
`judgments draft` makes the draft of a set split by family from files of questions (§5.4). It
refuses a file made from another corpus and an output that exists, and it writes the draft only
when it validates.
`judgments trim` cuts a reviewed set that is split by family (§5.4) to one number of
questions of each kind and split, by default the largest that every kind has: it keeps the
first accepted ones in the order of §5.4 and removes the others with their judgments.
`judgments freeze-split` requires verified query provenance, validates the
query minima, and records immutable query hashes before any run pool is added.
A set split by family needs `--corpus` there and in `publish`, since the corpus says which files are
one family.
`judgments add-pool` adds the reviewed pool of such a set to its split-frozen draft (§5.6).
`judgments publish` requires a split-frozen draft, omits records explicitly
marked `rejected`, fails if any other record is unverified or lacks provenance,
freezes all file hashes, and refuses to overwrite an existing frozen set.

All commands exit nonzero on the first structural error and print a machine-
readable error on stderr as
`{"code":"...","file":"...","line":123,"field":"...","message":"..."}`.
Paths in diagnostics are repository-relative or cache-relative, never absolute.
Successful `build`, `verify`, and `publish` also print the resulting SHA-256.

### 4.2 Source manifests and profiles

`bench/corpora/sdc/sources/<source-set>.json` is UTF-8 JSON with this shape:

```json
{
  "schema_version": 1,
  "source_set_id": "public-text-v1",
  "redistribution_class": "permissive-core",
  "items": [
    {
      "source_item_id": "stable-source-specific-id",
      "origin": "external",
      "url": "https://example.invalid/immutable/source-revision",
      "byte_length": 12345,
      "media_type": "text/plain",
      "sha256": "<64 lowercase hex characters>",
      "license": {
        "id": "CC-BY-4.0",
        "text_url": "https://example.invalid/immutable/license",
        "text_sha256": "<64 lowercase hex characters>",
        "attribution": "<required attribution or empty for public domain>",
        "notice_path": "notices/<source-item-id>.txt"
      }
    }
  ]
}
```

The example host is reserved and is not an actual source. Real manifests may
use a versioned release URL plus an immutable content hash; a mutable URL is
acceptable only if `sha256` pins the content and the manifest records the
upstream revision in `source_item_id`. Redirects do not relax the digest check.

For an `origin = "synthetic"` item, `url`, `byte_length`, `media_type`, and
`sha256` are replaced by `template_id` and `template_sha256`, which pin a
committed synthetic template. Its license is the repository's MIT license or
another declared permissive license. The generator records the resulting
canonical source bytes in each corpus row's `source_sha256`. Every other item
uses `origin = "external"` and the complete external pin shown above.

**Local origins (R29).** A profile whose corpus is never committed (`max_committed_bytes` is
null) may also name two origins that use no network. Such an item carries the class of its
license, `permissive-core` or `sharealike-extension`, as any other item does; `local-only`
stays refused.

| `origin` | What it is | Fields besides `source_item_id` and `license` |
|---|---|---|
| `dataset` | The texts of a public dataset that `dataset_fetch prepare` made (SPEC-0003 §4.2), read below `--datasets` | `dataset_id`, `language` (`pt` or `en`), `fingerprint`, `corpus_sha256` |
| `repository` | Files of this repository at one commit, read from Git and never from the working tree. A file of more than 400,000 bytes stays out | `commit`, `include` and `exclude` (patterns of paths), `files_sha256` (over each file in the order of its path: path, NUL, length, NUL, bytes) |

Three kinds of committed template belong to `sdc-desk`: `words` (pools of words for names and
data), `texts` (whole articles and notes), and `source_files` (small files of source code).

`redistribution_class` is one of:

| Value | Meaning |
|---|---|
| `permissive-core` | Public domain, CC0, CC-BY-4.0, or an ADR-0022-compatible permissive license; eligible for committed `sdc-smoke` with required notices |
| `sharealike-extension` | CC-BY-SA encyclopedia text, isolated as in §5.2 and never mixed into the MIT-licensed core output or its notices |
| `local-only` | Research-only or otherwise non-redistributable input; never an SDC source and rejected here (such datasets belong to SPEC-0003) |

License IDs use SPDX where one exists and otherwise a stable `LicenseRef-*`
value reviewed by the maintainer. `LicenseRef-Public-Domain` requires the
public-domain basis in `attribution`. Missing, unclear, NC, ND, or research-only
terms are errors in SDC, not warnings. The license of a dataset is the one that its
authors give. The card of a copy can state a wider one, which gives nobody more rights: the
narrower of the two counts, and the notice names the page of the authors. Every renderer dependency, embedded
font, and other non-source asset is pinned and licensed in an equivalent
`assets` array; its license is not inherited from the document source.

A profile in `bench/corpora/sdc/profiles/<scale>.json` contains:

```json
{
  "schema_version": 1,
  "corpus_id": "sdc-smoke",
  "source_set_ids": ["public-text-v1", "synthetic-office-v1"],
  "default_seed": "sdc-smoke-v1",
  "extends": null,
  "target_documents": 200,
  "target_passages": 2400,
  "max_committed_bytes": 67108864,
  "renderers": ["pdf", "scanned-pdf", "scanned-image", "docx", "xlsx", "pptx", "odt", "rtf", "html", "epub", "eml", "md", "txt", "code"],
  "injection": {
    "exact_byte_copies": 12,
    "exact_text_copies": 8,
    "scanned_variants": 12,
    "near_duplicate_documents": 12,
    "version_groups": 8,
    "boilerplate_documents": 32
  },
  "scan_recipes": ["clean-300dpi", "noise-skew-jpeg-300dpi"],
  "clock_start": "2018-01-01T00:00:00Z",
  "clock_end": "2025-12-31T23:59:59Z"
}
```

For smoke, `target_documents` and every `injection` value are exact required
counts; `target_passages` is a planning target rather than a required exact
count. `sdc-s` and `sdc-m` profiles use the same fields with
positive counts for every mechanism. `extends` is `null` for smoke and `sdc-s`,
and is `"sdc-s"` for `sdc-m`. Every random or generated timestamp is derived
from the seed inside the profile's closed UTC interval.

A profile may also set `needle_mode`: `"shared"` (the default) repeats each
long-report template's needle sentence verbatim, and `"per_document"` replaces
the needle's code with one unique to the work (`XT-<4471 + work index>`), so
every long report holds its own needle passage and a `needle_in_haystack` query
can name one report family. `sdc-s` and `sdc-m` use `"per_document"`;
`sdc-smoke` keeps `"shared"`.

`sdc-desk` adds the renderer IDs `json`, `xml`, `csv`, `yaml`, `toml`, `log`, `picture`, and
`empty-pdf`, and a `desk` object with the counts of its parts, which count files, copies
included: `formats`, `lengths` (rows of files, fewest passages, most passages), and `copies`
(size of the family to number of families) for each kind of file, the number of `folders`, how
many copies keep the name or stay in the folder, and the `proportions` of §4.4. No other profile
accepts these keys. The build stops when a proportion is more than 2 points away, or the number of
passages more than 5 percent.

### 4.3 Corpus output and JSONL records

The committed and generated trees have this layout:

```text
bench/corpora/sdc/
  sources/                         pinned JSON manifests + notices
  profiles/                        scale and renderer recipes
  sdc-smoke/                       only committed generated corpus
    manifest.json
    corpus.jsonl                   BEIR-compatible canonical documents
    passages.jsonl                 canonical gold passages, not engine chunks
    extraction-truth.jsonl         text/OCR truth by locator
    duplicate-clusters.jsonl
    versions.jsonl                 version membership and changed passages
    files/
      documents/                   default indexing root
      code/                        disjoint opt-in code indexing root
  sdc-s/                           generated locally; bulk not committed
  sdc-m/                           generated locally; bulk not committed

bench/qrels/sdc/
  drafts/<judgment-set-id>/        quarantined, not benchmark-eligible
  <judgment-set-id>/
    judgment-set.json
    queries.dev.jsonl
    queries.test.jsonl             omitted for sdc-smoke-v1
    qrels.dev.documents.jsonl
    qrels.test.documents.jsonl
    qrels.dev.passages.jsonl
    qrels.test.passages.jsonl
    pools.dev.jsonl
    pools.test.jsonl
    reviewers.json                 pseudonymous reviewer IDs and roles only
```

JSON is UTF-8 with LF newlines. Manifest JSON uses sorted keys and two-space
indentation. JSONL uses one compact object per line, sorted by the stable ID of
its primary record, with no blank lines or comments. For a hash over a JSON
object, canonical JSON instead means sorted keys, compact separators, no
insignificant whitespace, and no trailing newline. No record contains an
absolute path. A parser rejects unknown schema versions, duplicate primary
keys, invalid UTF-8, trailing data, and unknown enum values. Sort keys are
`_id` for corpus/passages/queries, `(document_id, canonical locator JSON)` for
extraction truth, `cluster_id` for duplicate clusters, `version_group_id` for
versions, `(query_id, document_id)` for document qrels, `(query_id, document_id,
passage_id)` for passage qrels, and `(query_id, document_id, passage_id, origin,
run_id)` for pools, with null represented by an empty sort string.

Each `corpus.jsonl` row is compatible with the BEIR document fields and adds
SDC metadata:

```json
{
  "_id": "doc-<stable-id>",
  "title": "<canonical title>",
  "text": "<canonical UTF-8 text>",
  "metadata": {
    "relative_path": "files/documents/<relative-file>",
    "media_type": "application/pdf",
    "format": "pdf",
    "languages": ["pt"],
    "file_class": "document",
    "source_set_id": "synthetic-office-v1",
    "source_item_id": "<stable-source-item>",
    "source_sha256": "<source bytes SHA-256>",
    "content_sha256": "<rendered file bytes SHA-256>",
    "text_sha256": "<canonical text SHA-256>",
    "byte_count": 12345,
    "modified_at": "2024-01-02T03:04:05Z",
    "render_recipe_id": "<profile-renderer-and-options>",
    "duplicate_cluster_ids": [],
    "version_group_id": null,
    "version_number": null,
    "is_latest": null,
    "boilerplate_family_ids": []
  }
}
```

`relative_path` is relative to the corpus root and uses `/`. `format` is one of
the §4.2 renderer IDs; scanned images use `scanned-image`, and scanned PDFs use
`scanned-pdf`. `languages` contains BCP-47 tags. `file_class` is `document` or
`source_code`. `content_sha256` hashes the exact bytes at `relative_path`;
`text_sha256` hashes the exact `text` string encoded as UTF-8. `text` is empty only
where `format` is `picture` or `empty-pdf` (R28). Synthetic
`modified_at` values support metadata queries and do not describe generation
time. Version fields are either all null or all populated for a versioned
record. The loader must not derive relevance or identity from a path or title.

Each `passages.jsonl` row is:

```json
{
  "_id": "doc-<stable-id>:p:<stable-block-id>",
  "document_id": "doc-<stable-id>",
  "text": "<exact substring of the canonical document text>",
  "start_utf8": 120,
  "end_utf8": 640,
  "text_sha256": "<passage text SHA-256>",
  "kind": "paragraph",
  "locator": {"page": 1, "block_id": "b-0004"},
  "boilerplate_family_id": null
}
```

Canonical text is NFC with LF line endings; case, punctuation, and diacritics
are preserved. Offsets are zero-based UTF-8 byte offsets into the document's
`text`, with an exclusive end. `passages[doc]` is ordered by `(start_utf8,
end_utf8, _id)`, may overlap only for a heading/context unit explicitly marked
`kind = "context"`, and never crosses a document boundary. `kind` is
`heading`, `paragraph`, `list_item`, `table_cell`, `code`, `page`, or `context`.
`boilerplate_family_id` is null for unique body text. Locator coordinates are
one-based where applicable; supported keys are `page`, `slide`, `sheet`, `row`,
`column`, `line_start`, `line_end`, `figure`, and `block_id`. These gold
passages are stable across engine chunking configurations.

`extraction-truth.jsonl` contains one row per document locator unit:

```json
{
  "document_id": "doc-<stable-id>",
  "locator": {"page": 1},
  "text": "<expected extracted text for this unit>",
  "text_sha256": "<truth text SHA-256>",
  "truth_origin": "generator-known"
}
```

`truth_origin` is `generator-known` for all rendered variants. A later real-
scan extension uses `human-verified` and the §4.6 provenance object. Reading
order follows canonical block order. OCR comparisons apply only NFC and LF
normalization unless a benchmark explicitly declares an additional
normalization; diacritic-sensitive truth is never destructively overwritten.

`duplicate-clusters.jsonl` contains:

```json
{
  "cluster_id": "dup-<stable-id>",
  "kind": "exact_byte",
  "canonical_document_id": "doc-<stable-id>",
  "member_document_ids": ["doc-<stable-id>", "doc-<stable-copy-id>"]
}
```

`kind` is `exact_byte`, `exact_text`, `near_duplicate`, `version`, or
`scanned_variant`. A document may occur in clusters of different kinds but at
most once in one cluster. Every member's `duplicate_cluster_ids` contains the
cluster ID. Boilerplate identity is represented by `boilerplate_family_id` on
passages, not by pretending that otherwise distinct documents are duplicates.

`versions.jsonl` contains one row per version group:

```json
{
  "version_group_id": "ver-<stable-id>",
  "members": [
    {
      "document_id": "doc-<stable-version-id>",
      "version_number": 1,
      "is_latest": false,
      "changed_passages": []
    },
    {
      "document_id": "doc-<stable-next-version-id>",
      "version_number": 2,
      "is_latest": true,
      "changed_passages": [
        {
          "change": "modified",
          "from_passage_id": "doc-<stable-version-id>:p:<old-block-id>",
          "to_passage_id": "doc-<stable-next-version-id>:p:<new-block-id>"
        }
      ]
    }
  ]
}
```

Version numbers are consecutive positive integers and exactly one member has
`is_latest = true`. The first version has an empty `changed_passages`; later
versions use `added`, `removed`, or `modified`. Added entries have a null
`from_passage_id`, removed entries a null `to_passage_id`, and modified entries
populate both. Referenced passages must exist in the respective adjacent
versions. The same group is also represented by a `version` duplicate cluster
whose `cluster_id` equals `version_group_id`, and by the version fields in every
member's corpus metadata.

`manifest.json` contains `schema_version`, `corpus_id`, `profile_sha256`,
`source_set_sha256`, `seed`, `generator_version`, `renderer_lock_sha256`,
`document_count`, `passage_count`, `default_roots`, `code_enabled_roots`,
`files`, `sidecars`, and `corpus_hash`. `default_roots` is
`["files/documents"]`; `code_enabled_roots` is
`["files/documents", "files/code"]`. The default SDC loader omits every
`source_code` row and selects only `configuration = "default"` queries; the
code-enabled loader includes both file classes and all nine query categories.
`files` is a path-sorted array of
`{path, byte_count, sha256}` for every rendered file. `sidecars` maps the five
JSONL filenames to their SHA-256. `corpus_hash` is SHA-256 over the canonical
JSON object `{files, sidecars, default_roots, code_enabled_roots}` and excludes
`manifest.json` itself, avoiding a self-hash cycle. `profile_sha256` and
`renderer_lock_sha256` hash their exact respective files. `source_set_sha256`
hashes the canonical JSON array of `{source_set_id, file_sha256}`, sorted by
`source_set_id`, where `file_sha256` hashes the exact source manifest bytes.

### 4.4 Scale profiles and deterministic derivation

| Profile | Rendered files | Canonical passages | Storage and use |
|---|---:|---:|---|
| `sdc-smoke` | Exactly 200, including code root | At least 2,000 | Committed; the generated tree plus its `sdc-smoke-v1` judgments is at most **67,108,864 bytes (64 MiB)**; CI/dev only |
| `sdc-s` | 9,500–10,500 | 90,000–110,000 | Generated, never committed in bulk; full `sdc-v1` judgments |
| `sdc-m` | 95,000–105,000 | 900,000–1,100,000 | Generated, never committed in bulk; extends `sdc-s` with distractors |
| `sdc-desk` | 6,000 | 50,000–100,000 | Generated, never committed; the deciding corpus of the ranking (ADR-0105) |

`sdc-desk` follows the proportions of a real index, measured on 2026-12-25
([`evidence.md`](../plans/2026-12-25-search-ranking/evidence.md) section 1). `seeky-bench desk-check`
(SPEC-0003-R46) prints them again for any index, beside those of this corpus.

| Proportion | `sdc-desk` | How it is counted |
|---|---:|---|
| Documents / code / data / images | 28 / 9 / 34 / 29 % of the files | by extension; data are `json`, `xml`, `csv`, `yaml`, `toml`, `log`, and the like |
| Files with an exact copy | 34 % | files whose bytes another file also has. An index keeps no hash of the bytes: `desk-check` counts the files with text that share text, type, and size with another, 26 % of all files here |
| Files without text | 26 % | pictures, and PDF files that hold only an empty page |
| Passages in long files | 79 % | passages of files with more than 50 passages, over all passages |
| Names of documents with glued words | 10 % | a small letter, then a capital: `RelatorioFinalObra.pdf` |
| Names of documents with letters and digits in one word | 18 % | codes, versions, dates |

Rendered-file counts include all document and code files, not JSONL or notices.
The smoke corpus includes every required renderer, at least one file in each of
the nine query categories' target populations, and the exact injection counts
in §4.2. Large profiles target the same proportions within ±1 percentage point
per mechanism and record exact realized counts in `manifest.json`.

For every stochastic choice, the generator derives a value independently of
iteration order:

```text
D = SHA-256(UTF8("SDC1\0" + seed + "\0" + purpose + "\0" + stable_key))
x = unsigned_big_endian_u64(D[0..8])
u = x / 2^64
```

Seeds, purposes, and stable keys are nonempty ASCII strings containing no NUL.
For an inclusive integer range `[lo, hi]`, use
`lo + floor(u * (hi - lo + 1))`. For a seeded ordering, sort by the full digest
`D` and break the astronomically unlikely digest tie by `stable_key`. For a
multi-block random stream, hash the tuple above plus `"\0" + counter`, where
`counter` is an unsigned decimal integer beginning at 0. The generator never
uses a language-runtime global PRNG, dictionary iteration order, filesystem
enumeration order, or wall-clock randomness.

Document IDs derive from source item, renderer role, injection role, and
occurrence index, not from checkout paths or output timestamps. Renaming or
moving a rendered copy therefore does not change its ID. `sdc-m` uses the same
seed and core recipes as `sdc-s`; candidate ordering by the derivation above
makes the small corpus an exact prefix/subset, and every document and passage
judged in `sdc-s` is copied unchanged into `sdc-m`.

### 4.5 Query records

Each `queries.<split>.jsonl` row is:

```json
{
  "_id": "q-sdc-v1-000001",
  "text": "<query text>",
  "language": "pt-BR",
  "target_languages": ["en"],
  "language_slice": "cross_lingual",
  "category": "cross_language",
  "configuration": "default",
  "split": "dev",
  "filters": null,
  "provenance": {
    "drafted_by": "human:reviewer-a",
    "verified_by": ["human:reviewer-a"],
    "state": "verified",
    "adjudicated_by": null
  }
}
```

`language` and `target_languages` are BCP-47. `language_slice` is `pt`, `en`,
`cross_lingual`, `other`, or `non_latin_non_regression`; it is assigned by the
verifier from the query/target language pair and is not inferred from a
folder name. `configuration` is `default` or `code_enabled`. `split` is `dev`
or `test`; in a quarantined draft it means the intended split and confers no
eligibility. `filters` is null except for `mixed_semantic_metadata`, where it
is an object with at least one of:

```json
{
  "extensions": ["pdf", "docx"],
  "modified_after": "2022-01-01T00:00:00Z",
  "modified_before": "2024-12-31T23:59:59Z",
  "folder_prefix": "files/documents/<relative-folder>/",
  "min_bytes": 1000,
  "max_bytes": 1000000
}
```

Bounds are inclusive except `modified_before`, which is exclusive. Folder
prefixes are corpus-relative and never user paths. A filter does not replace
relevance judgment: matching metadata is necessary but not sufficient for a
positive grade.

The nine category IDs and required intent coverage are:

| Category | Required fixture/intent |
|---|---|
| `known_item` | A specific known document, including a forgotten-name target and duplicate versions |
| `conceptual` | Semantic topic intent without requiring exact query terms in the target |
| `exact_identifier` | A UUID, invoice number, error code, or other exact synthetic identifier |
| `cross_language` | Portuguese query to English evidence and English query to Portuguese evidence, in both directions |
| `needle_in_haystack` | One canonical passage inside a long document, with document and passage judgments |
| `exploratory` | Broad intent with multiple relevant documents and subtopic labels for diversity evaluation |
| `mixed_semantic_metadata` | Semantic intent plus at least one structured type/date/folder/size constraint |
| `code_search` | Implementation intent in the opt-in code root; always `configuration = "code_enabled"` |
| `filename_partial` | Prefix, substring, extension, or typo intent over a filename, including an accented filename |

An exploratory query adds `subtopic_labels` to relevant document judgments, as
defined below. A cross-language query need not be the only query whose
`language_slice` is `cross_lingual`; category and language slice are separate
reporting dimensions.

**Kinds (v0.10, R30).** A kind says how a person asked; a category says what the
answer is. A kind is optional. The list is closed:

| Kind | A question of this kind | Category | `answer` |
|---|---|---|---|
| `name` | one to three words of the file name; one alone when it finds the file | `filename_partial` | `family` |
| `no_text` | words of the name of a file without text | `filename_partial` | `family` |
| `name_and_detail` | the name, and a word of the text | `known_item` | `family` |
| `title` | words of the title | `known_item` | `family` |
| `title_and_detail` | the title, and a word of the text | `known_item` | `family` |
| `folder` | the name of a folder, and words of a file in it | `known_item` | `file` |
| `copies` | words that only the name or the folder of one copy has | `known_item` | `file` |
| `scan` | words of a scanned page | `known_item` | `family` |
| `data` | words and values of a data file | `known_item` | `family` |
| `quotes_and_minus` | a phrase in quotes, or a word with a minus | `known_item` | `family` |
| `other_languages` | words of a file in Spanish, French, or German | `known_item` | `family` |
| `content` | three to five words of one sentence | `needle_in_haystack` | `family` |
| `number_swapped` | the same, singular and plural swapped | `needle_in_haystack` | `family` |
| `function_words` | the same, with prepositions and articles | `needle_in_haystack` | `family` |
| `code_number` | the number of an invoice, a process, a part, also in lower case | `exact_identifier` | `family` |
| `typed_filter` | words with a filter typed by the user (`ext:pdf`) | `mixed_semantic_metadata` | `family` |
| `conceptual` | an idea, in words that the file does not use | `conceptual` | `family` |
| `two_languages` | a question in one language, the file in another | `cross_language` | `family` |
| `code` | what a piece of source code does | `code_search` | `family` |
| `no_answer` | something that no file has | none: in a file of its own (R32) | none |

**Questions without an answer (R32).** They are in `negative_queries.<split>.jsonl`, sorted by ID.
A row has `_id`, `text`, `language`, `kind` (always `no_answer`), `reason`, `split`, and `provenance`,
and nothing else. `reason` is `subject_missing` (no file is about it) or `value_changed` (a file is
about it, with another number or name). No judgment may name such a question, and its ID is not one of a query.
A run asks them after the queries, and reports how many files it shows and how many of these have none
of the words. The words of a question are those of three letters or digits or more that are no function
words of Portuguese or English (the list of the maker of the questions); a question that has only
function words keeps them. Case and accents do not matter. A file has a word when it stands whole in its
name, title, or text. What the engine reads as a filter (`ext:`, `in:`) or as a word to leave out does
not count.

A query of the kind `typed_filter` has its filter in `text`, as the user types it, and
`filters` stays null: this is the only exception to the rule of R15. `sdc-desk-v1` is
evaluated in the configuration `code_enabled`, since a real desk has documents and code
together. Only its `code` questions carry `configuration = "code_enabled"`, and a run in that
configuration asks all of them (SPEC-0003-R18). Where `answer` is `file`, the words
of the question single out one copy: the generator takes only a target whose folder, or whose name,
no other copy shares. A question of the kind `name` or `no_text` has every file with that name as a
target, and a name that more than ten families have gives no question.

### 4.6 Judgment and provenance records

A row in `qrels.<split>.documents.jsonl` is:

```json
{
  "judgment_set_id": "sdc-v1",
  "query_id": "q-sdc-v1-000001",
  "document_id": "doc-<stable-id>",
  "document_text_sha256": "<canonical document text SHA-256>",
  "grade": 3,
  "evidence_passage_ids": ["doc-<stable-id>:p:<stable-block-id>"],
  "subtopic_labels": [],
  "provenance": {
    "drafted_by": "llm:<model-id>@<immutable-revision>",
    "llm_prompt_sha256": "<prompt template and input SHA-256>",
    "verified_by": ["human:reviewer-a"],
    "state": "verified",
    "adjudicated_by": null
  }
}
```

A row in `qrels.<split>.passages.jsonl` is:

```json
{
  "judgment_set_id": "sdc-v1",
  "query_id": "q-sdc-v1-000001",
  "document_id": "doc-<stable-id>",
  "passage_id": "doc-<stable-id>:p:<stable-block-id>",
  "passage_text_sha256": "<canonical passage text SHA-256>",
  "grade": 3,
  "evidence_spans": [
    {"start_utf8": 42, "end_utf8": 158}
  ],
  "provenance": {
    "drafted_by": "human:reviewer-b",
    "verified_by": ["human:reviewer-b"],
    "state": "verified",
    "adjudicated_by": null
  }
}
```

`grade` is an integer in `0..=3`; Boolean, float, and out-of-range grades are
invalid. `evidence_passage_ids` is empty for grade 0 and nonempty for document
grades 2 and 3, except for a file without text (R28), which has no passage to cite. Every evidence passage must belong to the document and have its
own positive passage judgment for the same query. `subtopic_labels` is empty
outside `exploratory`; for exploratory grade 2/3 documents it contains one or
more stable, query-local ASCII snake-case labels. Passage `evidence_spans` may
be empty; when present, spans are ordered, nonoverlapping, nonzero-length UTF-8
offsets relative to the passage text, not to the whole document. The referenced
passage and document hashes must match the corpus exactly.

Provenance fields have these rules:

| Field | Rule |
|---|---|
| `drafted_by` | `human:<reviewer-id>`, `llm:<model-id>@<immutable-revision>`, or `tool:<tool-id>@<version>`; never empty |
| `llm_prompt_sha256` | Required exactly for an LLM draft; hashes the versioned prompt template and actual input, which remain local drafting artifacts |
| `tool_config_sha256` | Required exactly for a tool draft; hashes the versioned drafter configuration and input selection, which remain local drafting artifacts |
| `verified_by` | Array of distinct `human:<reviewer-id>` or `llm:<model-id>@<immutable-revision>` values (ADR-0026); an `llm:` value never equals `drafted_by`; empty only for `draft` or `rejected` |
| `state` | `draft`, `verified`, `adjudicated`, or `rejected` |
| `adjudicated_by` | Null except for `adjudicated`, where it names a reviewer in `verified_by`; at least two distinct reviewers participate |

A tool draft is candidate data, not a judgment. It may propose a target or a
provisional grade, but it has no authority over relevance: every tool-drafted
query, document judgment, and passage judgment is verified by a human or model
reviewer (H6, ADR-0026) before it can be promoted. For a hosted model the
revision is the provider's pinned snapshot ID, never a moving alias. When the
provider publishes no snapshot or version ID for the model, the revision is the
UTC date the model was used, as `<model-id>-YYYY-MM-DD` (for example
`llm:google-neon@google-neon-2026-11-28`); the date records which deployment
produced the records and is never reused for a later session. Known-item and needle targets are likewise
candidates for pooling, not automatic grades (5.4).

A tool drafts only where copying from the corpus is faithful: queries in
`known_item`, `exact_identifier`, `needle_in_haystack`,
`mixed_semantic_metadata`, `filename_partial`, and `code_search`, and the
document and passage judgments of those queries. Semantic paraphrase
(`conceptual`, `exploratory`) and translation (`cross_language`, and any
query whose `language_slice` is `cross_lingual`) need `human:` or `llm:`
provenance, because a template copies target wording and would favour lexical
retrieval. The validator rejects a tool draft outside this scope with
`SCHEMA_INVALID` on `drafted_by`. §5.6 has the one exception.

A reviewer ID is a maintainer-issued pseudonym listed in `reviewers.json`, not
an e-mail address, account name, legal name, or personal path. Human-authored
queries are preferred. LLM-drafted queries and judgments follow the same schema
and carry no assumption of correctness.

`pools.<split>.jsonl` rows are:

```json
{
  "query_id": "q-sdc-v1-000001",
  "document_id": "doc-<stable-id>",
  "passage_id": "doc-<stable-id>:p:<stable-block-id>",
  "origin": "run",
  "run_id": "<committed-report-run-id>",
  "system_id": "<system-and-config-id>",
  "rank": 7,
  "corpus_hash": "<manifest corpus_hash>"
}
```

`origin` is `run`, `known_target`, or `manual`; for non-run origins, `run_id`,
`system_id`, and `rank` are null. For run origins, rank is an integer in
`1..=20`. Passage ID is null only for a document-only system. The judgment union
key is `(query_id, document_id, passage_id)`. Repeated discoveries are separate
rows with the uniqueness constraint `(query_id, document_id, passage_id,
origin, run_id)`, and the frozen pool retains every origin row.

### 4.7 Judgment-set manifest and draft quarantine

`judgment-set.json` contains:

```json
{
  "schema_version": 1,
  "judgment_set_id": "sdc-v1",
  "state": "draft",
  "split_seed": "sdc-v1-split-v1",
  "compatible_corpus_hashes": ["<sdc-s corpus_hash>"],
  "query_counts": {"dev": 0, "test": 0},
  "query_file_sha256": {},
  "file_sha256": {},
  "test_pool_system_ids": [],
  "supersedes": null,
  "test_exposure": "unexposed"
}
```

`state` is `draft`, `split_frozen`, or `frozen`. Draft and split-frozen sets
live below `bench/qrels/sdc/drafts/` and use combined files named
`queries.draft.jsonl`, `qrels.draft.documents.jsonl`,
`qrels.draft.passages.jsonl`, and `pools.draft.jsonl`; each record still
carries its intended split. In `draft`, all of these files are mutable. Moving
to `split_frozen` records the query file digest in `query_file_sha256` and
makes query membership and split assignments immutable while pools and qrels
remain drafts. Only a `frozen` set is published with the split filenames from
§4.3 and accepted by the SDC loader. `file_sha256` maps every published JSONL
filename to its digest. Publishing a set with test queries requires a nonempty
`test_pool_system_ids`, frozen to the predeclared baseline/reference systems
whose depth-20 outputs form the initial test pool; smoke uses an empty array.
Later candidate systems are evaluated against that frozen pool and do not
trigger new test pooling in the same judgment-set version.

Two fields are optional. `split_by` is `"family"` for a set that follows §5.4 for families;
then every query has a `kind` and an `answer`. `negative_query_counts` (`{"dev": 0, "test": 0}`)
is there exactly when the set has questions without an answer: in a draft in
`negative_queries.draft.jsonl`, in a published set in one file for each split, both in `file_sha256`,
with their digests in `query_file_sha256` as `negative.dev` and `negative.test`. Without this field a
reader leaves such a file alone: `sdc-context-dev-v1` has one that no hash pins.

`test_exposure` is `unexposed`, `exposed`, or `not-applicable`; publishing sets
`unexposed` (or `not-applicable` for smoke). The first benchmark run using
`test` atomically changes only this bookkeeping field to `exposed` and records
the same transition in its report. This field is outside `file_sha256`; every
other manifest field and all published JSONL remain immutable. Later
corrections use a new `judgment_set_id` and `supersedes`; they never reuse the
old directory.

## 5. Behavior details

### 5.1 Build pipeline, rendering, and failures

1. Parse and validate every source and asset manifest before creating output.
2. `fetch` writes to a temporary cache object, verifies length and SHA-256, and
   atomically renames it to `<cache>/sha256/<digest>`. A failed download leaves
   no usable object. No query, judgment, private path, or user document is ever
   sent by this command.
3. `build` reads only pinned cache objects, profiles, locked assets, and the
   seed. It creates canonical block models, applies injections, renders into a
   temporary sibling directory, emits sidecars, verifies the complete manifest,
   and atomically renames the directory. Existing output is replaced only after
   a complete verified build; failure leaves it untouched.
4. ZIP-based formats sort entries and use fixed entry timestamps and no host
   metadata. PDFs use deterministic IDs and no current-date fields. Rasterizers
   use pinned fonts and versions. Generated file permissions, path separators,
   JSON key ordering, and newlines do not depend on the host OS.
5. Every rendered document retains a mapping from canonical block IDs to output
   locators. Renderer round-trip tests compare extracted blocks to canonical
   truth rather than merely checking that a file opens. Formats supported by
   the Phase 0 engine are read through the `Engine` API. ODT, RTF, EPUB, and EML
   use an independent, permissively licensed reader in WP-1.3 because their
   engine extractors arrive only with WP-3.4; WP-3.4 must then add the same
   golden round-trip through the engine. Image-only scanned PDFs contain no
   text objects or OCR layer; their canonical page truth remains in
   `extraction-truth.jsonl`.

Errors use stable codes including `SOURCE_PIN_MISSING`, `SOURCE_HASH_MISMATCH`,
`LICENSE_INELIGIBLE`, `LICENSE_NOTICE_MISSING`, `CACHE_MISS`, `SCHEMA_INVALID`,
`RENDER_FAILED`, `OUTPUT_HASH_MISMATCH`, `QREL_TARGET_STALE`,
`PROVENANCE_INCOMPLETE`, `POOL_INCOMPLETE`, and `TEST_NOT_ELIGIBLE`. There is no
partial corpus or partially frozen judgment set.

### 5.2 Licensing and the sharealike extension

The permissive core and `sdc-smoke` contain only source material and generated
derivatives whose redistribution is compatible with the repository's MIT code
distribution and ADR-0022, including required attribution. Notices travel with
the corpus and identify the source items and render variants; they are not
collapsed into a generic URL list.

CC-BY-SA encyclopedia material, if used, is generated under
`bench/corpora/sdc/extensions/cc-by-sa/` with a separate corpus manifest,
query/qrels compatibility declaration, complete license text, attribution, and
sharealike notice. It is never committed into `sdc-smoke`, merged into the core
`corpus_hash`, uploaded as part of the application or model asset bundle, or
silently relicensed. A benchmark that includes it must name the extension and
its corpus hash separately. Any separate publication of that extension must
preserve its sharealike terms and requires maintainer license review.

`sdc-desk` (R29) is the one corpus that mixes such text with the rest, because it is never
committed and never leaves the machine that builds it. Each of its files names its source in
`corpus.jsonl`, and a copy that does leave the machine must keep the notices of
`bench/corpora/sdc/sources/notices/` and the terms of CC BY-SA 4.0.

### 5.3 Adversarial injection

- **Exact byte copies** share `content_sha256` but have distinct paths and
  document IDs. **Exact text copies** share canonical `text_sha256` but may use
  different formats or bytes. **Scanned variants** link the text original and
  scanned derivative through a `scanned_variant` cluster.
- **Near duplicates** change a bounded set of canonical blocks while retaining
  a cluster label; the profile records the edit recipe. Similarity is not
  inferred from filenames. **Versions** form an ordered chain, record changed
  passage IDs in the version metadata sidecar, and may change the latest target
  without changing older IDs.
- **Boilerplate** comes from a profile-defined family of synthetic canonical
  blocks. Injection counts refer to receiving documents, not repeated blocks;
  each inserted block is exactly identified in `passages.jsonl`. Unique target
  evidence remains outside boilerplate spans.
- Random injection never changes a judged source target without also changing
  its target hash and forcing re-judgment. Query and judgment files are inputs
  to validation, never sources of randomness for corpus mutation.

### 5.4 Query authoring and split assignment

Queries are authored from canonical source content before any compared system
is run. The author records intent, category, languages, and any metadata
filters; an LLM may propose additional text, but a reviewer must make the intent
coherent and answerable from the corpus. Known-item and needle queries identify
at least one candidate target for pooling, not an automatic relevance grade.
The same rule applies to every tool- or LLM-drafted record: it is a candidate,
and its provisional grade never substitutes for verification.

After query drafting, queries are grouped by `(category, language_slice,
configuration)`. Every nonempty stratum shall contain an even number of
queries; an odd stratum is a drafting error and is corrected by adding or
removing a draft before split freeze, never by weakening a minimum. Within each
stratum, sort query IDs by the §4.4 digest using purpose `query-split-order`
and `split_seed`, then form adjacent pairs. For each pair, derive another
digest with purpose `query-split-direction` and the lexicographically smaller
query ID as stable key: `u < 0.5` puts the first query in `dev` and the second
in `test`, otherwise the assignments are reversed. Thus every stratum, category,
language slice, and the complete set is exactly balanced between splits.

Query-level verification may occur before or after this intended
assignment, but it must be complete before `judgments freeze-split` so that
provenance edits cannot invalidate frozen query hashes. That command validates
all minima and freezes the seed, query membership, intended splits, and query
hashes before run pooling starts. Verification and pooling do
not reassign a split; removing a query after split freeze requires a new
judgment-set draft and split seed. No retrieval score, model preference, or
perceived difficulty may move a query between splits.

The non-Latin sample is reported separately for non-regression and does not
enter the weighted primary score. Code-search queries are likewise separate
from the default configuration, as required by ADR-0024; see resolved question
1 in §7.

**Sets split by family: `sdc-desk-v1` (R31).** A family is every file of the corpus with the same
bytes (`content_sha256`), and its key is the smallest document ID in it. The keys of all families are
ordered with the digest of §4.4 (purpose `desk-family-split`), and every other one goes to `test`. A
question takes the split of its target: the files with a positive grade, or, for a question with a
pool, its `known_target` rows only, since its pool can find other relevant files anywhere. All targets of
a question are in one split, and with `answer = "family"` all files of a family have one grade. A question
without an answer has no target: its split comes from its ID (purpose `negative-query-split`,
`u < 0.5` is `dev`), so that it stays when other questions are removed.

The strata and even numbers above, and the minima of R16 and R17, do not apply to such a set. In
their place every kind has the same number of questions in both splits, at least 50, each split has at
least 200 Portuguese, 200 English, and 50 questions without an answer, and no two questions have the same
text, without regard to case, accents, and spaces. These numbers are higher than those of R16 and R17 where
both sets have such a group: 19 kinds with 50 questions are 950 in each split, and the kinds
`two_languages` and `other_languages` have 50 each. Two groups of R17 are not in such a set, since the
desk that it copies does not have them: questions in a script that is not Latin, and a minimum for
Spanish, French, and German one by one. `sdc-v1` keeps them. The order of the work is: draft;
the lists of the systems, `check-others`, and `apply-review` of its rejections, while the questions are
drafts (§5.6); review; `trim`; `freeze-split`; the lists of the same index again, for the questions that
stay; the pools; `publish`. `trim` refuses to cut a set below 50 questions of a kind in a split, unless a
number is given.

**Where the questions of `sdc-desk-v1` come from.** `seeky-bench desk-questions` (SPEC-0003 §4.8)
makes those of the kinds that a rule makes. A model writes the `conceptual`, `two_languages`, and
`code` ones, in a file of the same shape with `drafted_by` (`llm:<id>@<revision>`) and
`llm_prompt_sha256` at its top, and with no question without an answer. A model writes the
`subject_missing` questions too, with
[`desk-missing-subjects-brief.md`](../benchmarks/desk-missing-subjects-brief.md) and without a file:
`desk-questions --missing` checks them, and `judgments draft` takes their author from
`--missing-drafted-by` and `--missing-prompt-sha256`. `draft` takes several files,
and each kind comes from one of them. An ID has the kind and the place of the question among those of
its kind.

**The words of a rule-made question.** A person would type them. No question has a word that nobody
types: more than 22 characters; 4 or more hexadecimal digits with two changes between letter and
digit; or 12 or more characters with three such changes. A content word is not common: it is not in
the text of more than one family in ten of the language of the file (primary tag; files without one
are a group), where at least 5 families have it. Each family counts once. The words that a question
takes from a text stand in one place: a sentence, or a line of a file of data or code and of a text
without sentences, cut after 40 words. A file outside the target families is a rival of a question
when one name or one passage of it has all the words. The words of `name_and_detail` and
`title_and_detail` come from two places of the target, and another version of a document has them in
two places too. So for these two a file is also a rival when it has the words of the name or title
together and the words of the detail together in one of its passages. The words of the name or title
are together in its folders and name, or in one of its passages. Words that are scattered over a long
file do not make it a rival. Half of the `other_languages` questions have words of the title, as a
`title` question has, and half words of one place of the text; when one way has too few, the other
fills up. A file with an extension that the application does not read (`.css`) is in no index, so no
question asks for it. A value goes with the nearest content words, and so does a
code; on a tie, the one before. A number with one decimal point, or a range of such numbers, is no
code, and a function word is no label of one. A `function_words` question is a piece of a sentence as
it stands, at most 7 words, with no number and no word that only one family has. A question has the
language of its file when its words are from a passage and that language is known. Otherwise it has
the one of `pt`, `en`, `es`, `fr`, and `de` (with 5 families or more) whose families have its words
most; 100 families without the words are added to each, so that one file of a rare language does not
decide. The quotas stay by the language of the file.

`draft` leaves out a question whose targets lie in both splits. Of questions with one text it keeps
the one whose kind comes first in the table of §4.5, and inside a kind the first one. A question
without an answer with the text of a question is left out. The number of a question that is left out
stays free. `draft` prints how many it left out of each kind.

`trim` keeps in each split, for each kind, the first accepted questions ordered by the number at the
end of the ID and then by the ID. So the two reasons of the questions without an answer take turns.

**Where `sdc-desk-v1` lives.** The questions, the grades, and the answers of the models are in the private repository
`seeky-bench-data` of the maintainer, under the same paths as here: they are too large for the public one
(plan `2026-12-25-search-ranking`, D31). The public repository keeps the tools, the recipe of the corpus, the reports, and
the `judgment-set.json` of the published set beside the first report that uses it, with the hash of each file. Who copies the
set into `bench/qrels/sdc/` checks it with `judgments validate`. The set is never committed here.

The lengths of the questions of `sdc-desk-v1` follow
69 searches that a person really made (words in the query, without half-typed ones): one
word 9 %, two 23 %, three 25 %, four 23 %, five or more 20 %, as far as the kind allows. The
old sets have a median of seven words, and a real desk three.

### 5.5 Relevance rubric and verification

| Grade | Document meaning | Passage meaning |
|---|---|---|
| 0 | Explicitly judged not to satisfy the intent, including a metadata mismatch | No useful evidence for the intent |
| 1 | Topically related or marginally useful, but does not satisfy the main intent | Background or indirect evidence only |
| 2 | Relevant and useful, but incomplete, superseded where recency matters, or only partly satisfies the intent | Substantial supporting evidence that is incomplete or indirect |
| 3 | Directly satisfies the intent; for known item, the intended item or an explicitly relevant copy/version | Contains the exact target, answer-bearing text, or decisive evidence |

Relevance is judged against the query intent and structured filters, not query
term overlap. Tool- and LLM-drafted records are candidates only; a reviewer — a
human or, per ADR-0026, a model other than the drafter — sets or confirms every
published grade, and a draft grade carries no authority. A model reviewer
follows the versioned instruction in
[`judgment-review-prompt.md`](../benchmarks/judgment-review-prompt.md), and for
the questions of `sdc-desk-v1` (R31, R32) the one in
[`desk-question-review-prompt.md`](../benchmarks/desk-question-review-prompt.md).
Unjudged means absent, not grade 0. Duplicate copies may all be
relevant; duplicate-cluster labels, rather than arbitrary zero grades, allow
deduplication metrics to distinguish redundancy from relevance. Exploratory
queries may have many grade 2/3 documents and use subtopic labels for diversity
metrics. For recency-sensitive known-item/version queries, the verifier records
whether an older version is grade 1/2 or remains fully valid; the generator
does not infer it.

Verification displays the query, canonical document/passage text, and
locator. The verifier confirms or changes the draft grade and evidence and then
sets `verified_by` and `state`. A disagreement may be adjudicated by a second
reviewer; `adjudicated` records the final grade, both participants, and the
adjudicator. Rejected records stay in drafts and are never published. At least
10% of test items should receive independent second review (a human or a
second model) as a quality check;
disagreements entering a frozen set must be adjudicated.
A second reviewer disagrees with a verified record by another grade, and with a verified
question by `reject`, `fix_query`, or `needs_adjudication`.
An open disagreement stays in the draft: `disputed_by` in the provenance of the record names
the reviewer who disagrees, and `trim`, `freeze-split`, `add-pool`, and `publish` refuse while
there is one. A third reviewer, with no earlier verdict on the question, decides it in either
direction: `accept`, `fix_grades`, or `reject`.

For corpora built from real, private, or restricted documents the LLM drafting
workflow is entirely offline: no corpus text, prompt, query, or judgment is
sent to a hosted service, and such corpora are drafted and reviewed by humans
or local models only. For synthetic, redistributable corpora such as SDC, a
hosted model may act as a reviewer (ADR-0026) and as a drafter (ADR-0028). A
hosted drafter is identified by its provider's pinned snapshot ID, works from a
committed, versioned drafting instruction whose SHA-256 is the record's
`llm_prompt_sha256` (today
[`query-drafting-brief.md`](../benchmarks/query-drafting-brief.md), and for the questions of
`sdc-desk-v1` that no rule can make
[`desk-question-drafting-brief.md`](../benchmarks/desk-question-drafting-brief.md)), and is
never the reviewer of its own drafts. `sdc-desk` also holds text that is not synthetic
(R29): public texts that anyone may pass on. A hosted model drafts questions about its
synthetic files only. It may check a question, or a pooled file, that shows public text when
the maintainer has allowed it for the corpus (ADR-0108); for `sdc-desk` they did on 2026-12-26.
A pool can hold any file; §5.6 says how its files that are not synthetic are judged. Without
`--all-sources` no tool sends a file that is not synthetic to another computer; the flag is for a
local model, or for a corpus that the maintainer has allowed. The files of a person never go to a hosted model. For the
kinds `name` and `no_text` the question is the name itself, so each file with that name has the
grade by rule, and the reviewer checks the question with one of the files and the number of the
others. `qrels-drafter` itself stays offline. Model ID, immutable
revision, and prompt/input hash are provenance only; the model and its outputs never become
a product component or a generated answer feature.

### 5.6 Pooling, publication, and scale changes

For `dev`, pool the top 20 documents and passages from every system under test
on the same corpus hash. For `test`, do this only for the predeclared baseline/
reference panel recorded in `test_pool_system_ids`, before the first candidate
confirmation run. Both splits also include known targets and manual discoveries.
Duplicate discoveries share one judgment target. Every pooled target receives
an explicit grade, including grade 0, before freezing. Judgment coverage and
remaining unjudged corpus counts are validation outputs so that later reports
can disclose pooling limitations rather than treating missing data as verified
nonrelevance.

Publishing validates all minima, cross-references, target hashes, provenance,
and pool coverage, then writes split files and their hashes atomically.

`sdc-v1` is published before any run pooling (maintainer decision
2026-11-28): its judgments come from the drafters' exhaustive discovery and
two model reviews, `test_pool_system_ids` declares the B0 panel, and its pool
files are empty. Reports on `sdc-v1` disclose the unjudged share of each
system's top 20 instead of treating it as non-relevant. The depth-20 pool of
the panel, with its new judgments, is published as `sdc-v2`
(`supersedes: sdc-v1`) before any decision rests on the `test` split. A
frozen `dev` set may be extended only under a new version as well, preventing
silent baseline drift. Once `test` is exposed, even a corrected typo in a query
or judgment creates a new judgment-set ID linked by `supersedes`; reports name
the exact version used.

The pool of `sdc-desk-v1` (R31) covers the kinds `conceptual`, `two_languages`, and
`code`, in both splits, from three systems: the application, its text search alone, and its
search by meaning alone. Their lists are written without any metric, before a variant of
the ranking runs on the set. The other kinds ask for one known file and need none.
`judgments add-pool` adds that pool, once it is reviewed, to the split-frozen draft: its run
rows, a `known_target` row for each target of these questions, and the verified or adjudicated
judgments of the pooled pairs that the draft does not judge yet. It changes no judgment of the
draft, and it refuses the whole pool when a pooled pair has no such judgment (R24). With
`answer = "family"` the judge and the reviewer read one file of each family, the one with the
smallest document ID, and every pooled copy takes that judgment. When the reviewer of the pool
does not accept a question that is already verified, two reviewers disagree (§5.5): the log changes
nothing of that question but the mark, and a third one decides.

A `conceptual`, `two_languages`, or `code` question of `sdc-desk-v1` is about an invented file, and
its pool also holds files of other sources, which are not synthetic. A rule drafts these pairs: a
file of another source does not answer a question about an
invented file, grade 0. A model checks the rule, one pair at a time, without knowing
what the rule says (`pool_drafter check-others`). It runs on this computer, or it is a hosted one
with `--all-sources` (ADR-0108); without that flag the command sends nothing to another computer.
It refuses a question whose judged target is not synthetic. When the model gives a pair any grade
above 0, it disagrees with the rule, and the question leaves the set. So a grade 0 that is published is
one that both gave: recall and MRR count grade 1 as relevant. `draft --others-checked` then writes grade 0 for each of these pairs, without evidence and
without a passage judgment: `drafted_by` is `tool:pool-drafter@<version>`, `tool_config_sha256` is the
hash of the rule, and the checker is in `verified_by`. The other pairs go to the drafter and the
reviewer as before. The check runs while the questions are still drafts: `apply-review` rejects a
draft question, and no later acceptance brings it back.

`sdc-m` retains the `sdc-s` targets and their text hashes. Its added distractors
may enter depth-20 pools and therefore require new judgments. Those judgments
are drafted and verified in a new judgment-set version before its `test`
split is exposed. Reusing small-scale judgments without this top-up is invalid
for a medium-scale gate.

## 6. Acceptance

### 6.1 Tests to write first

Generator tests live beside `tools/sdc-generator/`; cross-format integration
tests invoke the real engine extractors through temporary directories for the
formats supported by the current engine and use independent readers for ODT,
RTF, EPUB, and EML until WP-3.4. Tests are hardware-free except those that
explicitly require PDFium or an OCR model. Judgment loader tests live with the
SPEC-0003 SDC loader. Every test names or
comments its requirement IDs.

| Test | Requirement IDs |
|---|---|
| `source_item_requires_complete_pin` | R1 |
| `source_download_rejects_sha256_mismatch` | R1 |
| `source_manifest_requires_license_and_notice` | R2 |
| `core_rejects_ineligible_or_missing_license` | R2 |
| `same_seed_rebuild_is_byte_identical` on two checkout paths and all CI OSes | R3 |
| `different_seed_changes_corpus_hash_without_host_nondeterminism` | R3, R4 |
| `manifest_contains_no_host_specific_data` | R3, R6 |
| `corpus_layout_matches_schema` | R4 |
| `manifest_detects_added_changed_and_missing_files` | R4, R13 |
| `ids_and_target_hashes_survive_regeneration` | R4, R9, R25 |
| `smoke_profile_meets_file_and_size_caps` | R5 |
| `scale_profiles_meet_document_and_passage_ranges` (use reduced test fixtures for unit tests; full generation is an integration gate) | R5 |
| `synthetic_content_uses_reserved_example_domains` plus personal-data/secret scanning | R6 |
| Parameterized `renderer_round_trip_preserves_text_and_locators` for all formats | R7 |
| `scanned_pdf_has_no_text_layer` | R8 |
| `scan_recipe_is_deterministic` | R3, R8 |
| `scan_truth_matches_canonical_pages` | R8 |
| `duplicate_injection_counts_and_clusters_match_profile` | R9 |
| `renamed_and_moved_copies_keep_identity` | R9 |
| Duplicate property: cluster membership is symmetric, nonduplicated within a cluster, and path-independent | R9 |
| `version_groups_are_ordered_and_changed_spans_are_valid` | R10 |
| `each_version_has_distinct_document_id` | R10 |
| `boilerplate_counts_and_families_match_profile` | R11 |
| Property `only_injected_spans_are_boilerplate` | R11 |
| `default_root_contains_no_source_code` | R12 |
| `code_enabled_root_adds_only_code` | R12 |
| `code_queries_require_code_enabled_configuration` | R12, R15, R26 |
| Malformed-input matrix: bad UTF-8/JSON/JSONL, unknown versions/enums, duplicate IDs, dangling paths, bad hashes; typed errors and no panics | R13, R15, R18–R20, R25 |
| `failed_build_is_atomic` with injected read/write/render failures | R13 |
| `build_and_verify_never_access_network` with network denied | R14 |
| Command smoke tests for `build`, `verify`, draft validation, and publication | R14, R22 |
| `query_schema_accepts_all_nine_categories` | R15 |
| `mixed_metadata_queries_have_structured_filters` | R15 |
| `full_query_set_meets_category_and_split_minima` | R16 |
| `split_assignment_is_stratified_deterministic_and_predates_pools` | R16 |
| `odd_split_stratum_is_rejected_before_freeze` | R16 |
| `freeze_split_rejects_pool_rows` | R16, R23 |
| `publish_rejects_a_query_edit_after_freeze` | R16, R23 |
| `language_and_cross_lingual_slices_meet_minima` | R17 |
| `non_latin_queries_are_non_regression_only` | R17 |
| `document_qrels_validate_grades_and_references` | R18 |
| `known_item_duplicates_and_multiple_relevant_docs_are_representable` | R18 |
| `passage_qrels_validate_grades_and_target_hashes` | R19, R25 |
| `snippet_spans_are_ordered_in_bounds_and_exact` | R19 |
| `provenance_is_complete_for_human_llm_and_tool_drafts` | R20 |
| `adjudication_requires_two_distinct_reviewers_and_an_adjudicator` | R20 |
| `a_tool_may_write_the_zero_of_a_pooled_file` | R20, R24, R31 |
| `a_tool_writes_no_other_judgment_of_a_meaning_question` | R20 |
| `a_tool_writes_no_passage_judgment_of_a_meaning_question` | R20 |
| `a_tool_writes_no_zero_without_a_pool_or_for_a_known_target` | R20, R24 |
| `llm_draft_cannot_be_promoted_without_verification` | R21, R22 |
| `draft_judgment_set_is_not_benchmark_eligible` | R22 |
| `unverified_item_never_enters_test` | R22 |
| `publish_refuses_unverified_and_missing_provenance` | R20–R22 |
| `frozen_test_membership_and_splits_are_immutable` | R23 |
| `correction_creates_new_judgment_set_version` | R23 |
| `pool_is_depth_20_union_of_all_systems` | R24 |
| `known_targets_and_manual_candidates_are_pooled` | R24 |
| `frozen_pool_has_no_unjudged_candidate` | R24 |
| `test_pool_panel_precedes_exposure` | R23, R24 |
| `check_others_asks_only_about_files_of_other_sources` | R24 |
| `check_others_refuses_an_address_that_is_not_this_computer` | R24, R31 |
| `check_others_asks_a_hosted_model_only_with_all_sources` | R21, R24 |
| `check_others_never_sends_the_key` | R24 |
| `check_others_does_not_go_through_a_proxy` | R24 |
| `check_others_refuses_a_question_about_a_file_of_another_source` | R24 |
| `a_question_that_a_file_of_another_source_satisfies_leaves_the_set` | R24, R31 |
| `a_check_that_misses_replies_writes_no_rejects` | R24 |
| `draft_writes_the_zeros_that_were_checked` | R20, R24 |
| `draft_refuses_pairs_that_were_not_checked` | R24 |
| `draft_refuses_pairs_with_a_grade_that_breaks_the_rule` | R24, R31 |
| `a_hosted_review_reads_no_file_of_another_source` | R24, R31 |
| `explicit_zero_is_distinct_from_unjudged` | R25 |
| `changed_target_text_invalidates_qrel` | R25 |
| `smoke_queries_cover_every_category_five_times` | R26 |
| `smoke_has_no_test_split` | R26 |
| `smoke_default_and_code_runs_use_disjoint_configurations` | R12, R26 |
| `medium_profile_preserves_small_judged_targets` | R27 |
| `medium_test_freeze_requires_scale_specific_pool_topup` | R27 |
| Fuzz source/profile/corpus/query/qrel/pool readers with arbitrary bytes; no panic, no partial output, bounded diagnostics | R13, R25 |
| `the_desk_profile_is_deterministic` | R28 |
| `the_desk_profile_has_the_proportions_of_a_desk` | R28 |
| `only_a_file_without_text_may_have_an_empty_text` | R28 |
| `a_file_without_text_is_judged_by_its_name` | R28 |
| `a_dataset_source_is_refused_when_its_hash_differs` | R29 |
| `a_committed_corpus_refuses_a_dataset_source` | R29 |
| `a_dataset_source_names_the_terms_of_its_authors` | R29 |
| `every_kind_has_one_category` | R30 |
| `a_kind_goes_with_its_category_and_its_answer` | R30 |
| `a_set_without_kinds_keeps_its_hash` | R30 |
| `the_desk_set_has_fifty_questions_of_each_kind_in_each_split` | R31 |
| `no_family_is_a_target_in_both_splits` | R31 |
| `the_target_is_the_only_family_with_the_words` | R31 |
| `a_question_of_two_places_has_no_rival_with_the_words_apart` | R31 |
| `another_language_is_asked_by_the_title_and_by_the_text` | R31 |
| `half_of_the_questions_of_another_language_have_words_of_the_title` | R31 |
| `a_file_that_the_application_does_not_read_is_no_target` | R31 |
| `remembered_words_stand_in_one_line_of_code_or_of_a_text_without_sentences` | R31 |
| `a_line_of_more_than_40_words_is_cut_and_not_dropped` | R31 |
| `questions_without_an_answer_never_enter_an_average` | R32 |

No unit test asserts ranking quality. Quality is measured only by
`seeky-bench` under SPEC-0003 and the methodology.

### 6.2 Benchmark and data gates

| Gate | Dataset/split | Tier | Threshold | Baseline report |
|---|---|---|---|---|
| Corpus reproducibility | `sdc-smoke` | Windows, Linux, macOS CI | Same seed and lockfile produce identical `corpus_hash`; committed tree and smoke judgments total ≤ 64 MiB | Golden hash introduced with WP-1.3 |
| Scale generation | `sdc-s`; `sdc-m` when first consumed | Generation host | WP-1.3 generates and validates all of `sdc-s`; the `sdc-m` recipe is validated on a reduced test profile until its full materialization. Counts, passages, injections, and hashes validate; bulk output is absent from Git | WP-1.3 `sdc-s` generation log; later `sdc-m` generation log |
| Judgment readiness | `sdc-v1` dev/test | Offline | All §4.5–§4.7 invariants and minima pass; no unverified item is eligible | Frozen judgment-set manifest |
| WP-1.8 quality smoke | `sdc-smoke-v1` dev, default configuration | Hardware-free CI | nDCG@10 drop ≤ 1.0 point versus `main`, plus ranking invariants; calculation and baseline storage are SPEC-0003 | `main` baseline established by WP-1.8 |
| Code-enabled non-regression | `sdc-smoke-v1` dev, `code_search` | Hardware-free CI/manual | Reported separately; never substituted for the default smoke score | Established with code-enabled benchmark configuration |

SDC definition alone proves neither retrieval quality nor performance and must
not be used to claim that a model or ranking stage improved.

### 6.3 Inspection

- Every source item, font, and renderer asset has a pinned revision/digest,
  license, and notice appropriate to its redistribution class (R1, R2, R6).
- `sdc-smoke` contains no source cache, model weight, private document,
  personal path, real personal data, secret, or unverified judgment (R3, R6,
  R22).
- `sdc-s` and `sdc-m` bulk output is untracked; committed regeneration
  instructions contain no user-specific paths (R5).
- No engine crate depends on `tools/sdc-generator/`; the tool has no product
  runtime component or telemetry, no network call outside `fetch`, and no
  hosted-service call in the LLM drafting workflow except hosted drafting of
  synthetic, redistributable corpora under ADR-0028 (R14, R21).
- Default benchmark roots exclude source code; code search is reported only
  under `code_enabled` (R12, R15, R26).
- Frozen judgment sets have complete human provenance, stable target hashes,
  immutable test membership, and a visible `supersedes` chain for corrections
  (R20–R25).
- This version contains no visual query category, visual unit, generated image
  caption, or visual relevance claim. WP-10.1 requires a later accepted spec
  version and ADR-0023 conformance.

## 7. Risks and open questions

### Resolved blocking questions (H1)

Questions 1–3 are resolved by maintainer pre-approval in /goal. The
recommendations below are accepted and normative; the methodology and plan
corrections they name landed in the same commit.

| # | Question and conflict | Recommendation | Decides | By when |
|---|---|---|---|---|
| 1 | **Code search versus the default corpus.** Methodology §2.1 lists source code and §2.2 includes code search among nine text categories, while ADR-0024 says benchmark corpora and budgets measure the documents-only default and code-enabled configurations separately. This directly affects R12, R15, R26, Q2 category reporting, and the WP-1.8 smoke score. | Follow the higher-precedence ADR: include code only in a disjoint opt-in root; compute default Q1/Q2 and WP-1.8 over the eight non-code categories; report code search and its Q2 comparison only between code-enabled configurations. Correct methodology §2.2/§3.1 and the WP-1.8 wording to state this explicitly. | Maintainer | Before SPEC-0004 and SPEC-0003 acceptance (H1) |
| 2 | **The WP-1.8 dependency graph omits verified smoke judgments.** R26 assigns the smoke qrels to WP-1.4, and methodology §2.2 requires every gate judgment to be human-verified, but plan WP-1.8 depends only on WP-1.2 and WP-1.3. Starting the quality gate on generator-assumed or unverified labels would violate the higher-precedence protocol. | Keep R26 in WP-1.4, but deliver and human-verify its small `sdc-smoke-v1` subset before the full 600-query campaign. Change WP-1.8's dependency to `1.2, 1.3, 1.4 (sdc-smoke-v1 verified)`; no full WP-1.4 completion is needed to start WP-1.8. | Maintainer | Before H1 and scheduling WP-1.8 |
| 3 | **Generator language and renderer/font dependency set.** The plan permits Python only in `tools/`, while the implementation lane needs a fixed location and deterministic cross-platform renderers. Font and renderer licenses must not be assumed compatible merely because output is evaluation data. | Use Python 3.12 in `tools/sdc-generator/` with a hash-locked, license-checked dependency set and no product dependency. Pin renderer and font binaries/resources; allow only ADR-0022-compatible assets in committed smoke. If deterministic rendering needs an asset outside that gate (for example an unreviewed font license), stop for a maintainer license decision rather than bundling it. Choose Rust only if the maintainer rejects Python; keep the JSONL contracts unchanged either way. | Maintainer, with license review | Before acceptance and WP-1.3 dependency selection |

### Non-blocking questions and risks

| # | Item | Recommendation / mitigation | Decides | By when |
|---|---|---|---|---|
| 4 | The exact initial public source list and Portuguese/English balance are not selected by this document. | Prefer public-domain Portuguese classics and government works, CC-BY papers, and synthetic office documents; record the final pinned manifests in the WP-1.3 PR and review license before implementation effort. | WP-1.3 implementer + maintainer reviewer | WP-1.3 review |
| 5 | CC-BY-SA material can contaminate redistribution if merged into the core. | Keep the optional sharealike extension physically and cryptographically separate as in §5.2; do not publish it until maintainer review. Core acceptance does not depend on this extension. | Maintainer/license reviewer | Before any extension publication |
| 6 | A 600-query pool can still have sparse passage judgments or newly returned unjudged documents at `sdc-m`. | Require depth-20 top-up and report judgment coverage; never describe absent judgments as human-verified nonrelevance. Consider additional adjudication where metrics disagree. | WP-1.4 reviewer | Before each frozen gate |
| 7 | LLM drafts, and an LLM reviewer, may encode implausible queries or relevance bias (lexical overlap, preference for model-written text). | Never let a model verify its own draft; record the reviewer identity in every benchmark report; re-verify a sample with a human or a second model when a result looks suspect; adjudicate disagreements; retain model/revision/prompt hashes. No draft enters a benchmark split unverified (ADR-0026). | Judgment lead | WP-1.4/H6 |
| 8 | Generated scans do not capture all real scanner and camera failure modes. | Treat generated scans as deterministic v1 fixtures; add a licensed real-scan subset with human-verified transcriptions before OCR bake-off claims under methodology §8.8. Do not make WP-1.3 depend on an unplanned transcription campaign. | WP-2.11 owner + maintainer | Before OCR Stage A conclusions |
| 9 | Exact byte reproducibility across renderer upgrades can unnecessarily freeze bug fixes. | Version the generator and renderer lock; intentional output changes create a new corpus version and require revalidation of stale judgment hashes, never an in-place silent golden update. | Maintainer | WP-1.3 and every renderer upgrade |
| 10 | The 64 MiB smoke cap may pressure scanned and long-document fixtures as formats grow. | Keep smoke small and targeted; put additional bulk in generated profiles. Any cap change requires a spec changelog and repository-size measurement, not silent removal of coverage. | Maintainer | Before changing the cap |

## 8. Changelog

| Version | Date | Change |
|---|---|---|
| 0.28 | 2026-12-26 | Plan `2026-12-25-search-ranking` S1.6, S1.16: `sdc-desk-v1` is published. R31 and R32 are implemented. §5.4 says that its files live in a private repository, as the maintainer decided (D31), and that the public one keeps their hashes |
| 0.27 | 2026-12-26 | ADR-0108: a hosted model may read public text that anyone may pass on, after a decision of the maintainer for the corpus; `check-others` takes one with `--all-sources` (R21, §5.5, §5.6). Until now a model on the maintainer's computer had to do it (plan `2026-12-25-search-ranking` S1.16, D29) |
| 0.26 | 2026-12-26 | §5.6: grade 1 of the checker also takes the question out; before, it counted as agreement with a grade 0 (plan `2026-12-25-search-ranking`, D28). §5.4 has the whole order of the work: the check comes before the reviews, and the lists are made again after `freeze-split`; `trim` refuses a set below 50 questions of a kind in a split, unless a number is given |
| 0.25 | 2026-12-26 | R20, §5.5 and §5.6: the pool of a question about an invented file also has public files. A rule gives them grade 0, a model on this computer checks each pair, and a question that such a file satisfies leaves the set. Version 0.24 let the local model judge the whole pool with its evidence; its answers did not hold to the schema of the judgments (plan `2026-12-25-search-ranking` S1.16, D24) |
| 0.24 | 2026-12-26 | R31 and §5.4: for a question with words of two places, a file is a rival when it has the words of the name or title together, and those of the detail together in one passage. Version 0.22 counted words that are scattered over a file. A long file has almost every word somewhere, so only 62 of 200 `title_and_detail` questions were left. `other_languages` questions come from titles as well as from the text (113 of 200 before, 175 now). No question asks for a file that the application does not read (plan `2026-12-25-search-ranking` S1.6, findings C45, C46) |
| 0.23 | 2026-12-26 | §5.5 and §5.6: a second reviewer who says `fix_query` or `needs_adjudication` of a verified question disagrees with it, as one who says `reject`. Before, such a verdict left no mark, and the question could be published. A third reviewer decides with `accept`, `fix_grades`, or `reject` (plan `2026-12-25-search-ranking` S1.16) |
| 0.22 | 2026-12-26 | R31 and §5.4: a question with words of the name or title and of the text is dropped when the folders, the name, and the text of another file have all its words together. Another version of a document has them in two places, and counted as a wrong answer (plan `2026-12-25-search-ranking` S1.9, finding C38) |
| 0.21 | 2026-12-26 | §4.2 and R29: the license of a dataset is the one of its authors, and the notice names their page. The English texts of `sdc-desk` came from copies of FiQA and NFCorpus, whose cards say CC BY-SA 4.0, while the authors allow only non-commercial or academic use. They come from the English part of MLDR now, which is text of Wikipedia (plan `2026-12-25-search-ranking` S1.18, D23) |
| 0.20 | 2026-12-26 | §5.5: every tool that calls a model sends synthetic files only, unless `--all-sources` is given; before, only the check of questions held to it. An open disagreement of two reviewers is written in the draft (`disputed_by`), no set is published with one, and a third reviewer decides it. §5.6: the review of a pool uses the same mark (plan `2026-12-25-search-ranking` S1.16) |
| 0.19 | 2026-12-26 | §5.4 says which words a question that a rule makes may have, and which language it has. A second model accepted 72 of 117 questions of the rule before, and 103 of 117 of this one (plan `2026-12-25-search-ranking` S1.6) |
| 0.18 | 2026-12-26 | §4.5: in the lists of questions without an answer, a function word of Portuguese or English is no word of the question. A file that shared only `para` with it counted as one that has its words (plan `2026-12-25-search-ranking` S1.9) |
| 0.17 | 2026-12-26 | R31 and §5.4: a set split by family has at least 200 Portuguese and 200 English questions in each split, and §5.4 says why the numbers of R16 and R17 are not used there (plan `2026-12-25-search-ranking` S1.16) |
| 0.16 | 2026-12-26 | Plan `2026-12-25-search-ranking` S1.16: §4.1 has `judgments add-pool`. §5.5 names the instruction with which a model writes the questions of `sdc-desk-v1` that no rule can make. §5.6 says how their pool enters the set, that one file of a family is judged for all its copies, and what happens when its reviewer rejects a verified question |
| 0.15 | 2026-12-26 | Plan `2026-12-25-search-ranking` S1.6: §4.1 has `judgments draft`; §5.4 says where the questions of `sdc-desk-v1` come from, which of two with one text stays, and in which order `trim` keeps them. §5.5 names the prompt with which a model checks the questions of `sdc-desk-v1`, and says which of them a hosted model may read: those whose request shows synthetic files only |
| 0.14 | 2026-12-26 | Plan `2026-12-25-search-ranking` S1.6: the tools for `sdc-desk-v1` exist (R31, R32). §4.1 has `judgments trim`, and `--corpus` for a set split by family; §4.5 has the row of a question without an answer; §4.7 has `split_by` and `negative_query_counts`; §5.4 says what a family and a target are, how such a question gets its split, and which minima hold |
| 0.13 | 2026-12-26 | Plan `2026-12-25-search-ranking` S1.15: `sdc-desk` can be built (R28, R29). §4.2 has the fields of the two local origins as they are: a dataset also pins the hash of its texts, and the files of the repository are named by patterns, not one by one. The notices of the sources stand beside their manifests, as those of the other corpora. §5.2 says what holds for ShareAlike text in a corpus that is never committed |
| 0.12 | 2026-12-26 | Plan `2026-12-25-search-ranking` S1.7: the maker of the questions exists. `content` has three to five words, not three or four: with four, only 6 % of the questions could have five words or more, and real use has 20 % (§5.4). `name` may have one word, and every file with that name is a target |
| 0.11 | 2026-12-26 | Three proportions of `sdc-desk` (R28, §4.4) were measured wrongly and are corrected: 34 % of the files have an exact copy, not 60 %, because files without text had counted as copies of each other; the share of names with letters and digits is 18 %; and both shares of names count documents only. `toml` takes the place of `ini`, which the application does not index. Plan `2026-12-25-search-ranking` S1.5. Names of tests: The 22 tests of R12, R15–R22, and R24–R26 that this spec promised and nobody had written exist now. Three carry the name that ADR-0026 made true (`provenance_is_complete_for_human_llm_and_tool_drafts`, `adjudication_requires_two_distinct_reviewers_and_an_adjudicator`, `llm_draft_cannot_be_promoted_without_verification`), two were there under another name, and `medium_test_freeze_requires_scale_specific_pool_topup` belongs to R27 alone, which is open. Plan `2026-12-25-search-ranking` S1.17 |
| 0.10 | 2026-12-25 | **The desk ([ADR-0105](../adr/0105-a-measurement-names-what-it-measured-and-expires.md), plan `2026-12-25-search-ranking`, step S1.1).** Adds the profile `sdc-desk` with the proportions of a real desk (R28), sources from a prepared dataset or from this repository for corpora that are never committed (R29), the kinds of questions and the rule for copies (R30), the set `sdc-desk-v1` with the same number of distinct questions, at least 50, of each kind in each split (R31), and questions without an answer (R32). Amends R24 (a question for one known file has no pool) and §5.5 (who reads which text of `sdc-desk`). Step S1.14 implements R30, which `compare` needs to read questions by kind (SPEC-0003-R44, R45, R49). |
| 0.9 | 2026-12-08 | Plan `2026-12-08-declared-mtimes-and-navigational-fusion` step S1.1: §4.1 and R14 add the offline `stamp-mtimes` command, which restores declared `modified_at` mtimes on an existing tree (decision D-0095; SPEC-0003-R40 makes `seeky-bench index` require them). No requirement status changes; reviewed under ADR-0029 with the plan. |
| 0.8 | 2026-11-28 | Maintainer decision 2026-11-28: `sdc-v1` is published before run pooling (§5.6) so engine work is not held by it; second H6 pass by `llm:deepseek-flash@2026-11-28` and Opus, then `bench/qrels/sdc/sdc-v1/` (720 queries, 360 dev / 360 test, empty pools, panel `b0-poc-cpu` and `b0-poc-lexical`). The depth-20 top-up (R24) ships as `sdc-v2` |
| 0.7 | 2026-11-28 | Maintainer decision 2026-11-28 (WP-1.4 C3): optional profile field `needle_mode` (§4.2); `sdc-s` and `sdc-m` use `per_document`, so each long report carries a unique needle code. `sdc-s` rebuilt: same IDs, 85 long-report documents and 85 needle passages changed, corpus hash `3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4`; `sdc-smoke` unchanged |
| 0.6 | 2026-11-28 | R26 implemented: `sdc-smoke-v1` verified by two model reviewers (ADR-0026), frozen, and published at `bench/qrels/sdc/sdc-smoke-v1/` (45 dev queries, 246 document and 269 passage judgments) |
| 0.6 | 2026-11-28 | Accepted (maintainer decision 2026-11-28): when a hosted provider publishes no snapshot or version ID, the `llm:` revision is the UTC date of use, `<model-id>-YYYY-MM-DD` (§4.6); applies to the `google-neon` reviews of `sdc-smoke-v1` and `sdc-v1`. No validator change |
| 0.5 | 2026-11-28 | Accepted (maintainer decision 2026-11-28, ADR-0028): a hosted LLM may draft queries and candidate judgments for synthetic, redistributable corpora such as SDC, with a pinned snapshot ID, a committed hashed drafting instruction, and review by a different identity (ADR-0026); non-synthetic corpora stay offline; `qrels-drafter` stays offline. R21, §5.5, and §6.3 updated; no validator change (the validator never enforced offline drafting) |
| 0.4 | 2026-11-27 | Accepted (maintainer decision 2026-11-27, ADR-0026): `verified_by` and `adjudicated_by` accept `llm:<model-id>@<revision>` reviewers besides humans, with no mandatory human sample; a model never verifies its own draft; a hosted model may review only synthetic, redistributable corpora. R20, R21, R26, §4.6, §5.5, and risk 7 updated; test `model_reviewer_may_verify_but_not_its_own_draft` |
| 0.3 | 2026-11-27 | Added `qrels_drafter draft --smoke` and drafted `bench/qrels/sdc/drafts/sdc-smoke-v1/`: 45 dev-only queries (5 per category), 144 document and 144 passage judgments, no test split, `test_exposure: not-applicable`, and a smoke-specific tool config hash. R26 stays open until H6 verifies the set |
| 0.3 | 2026-11-27 | WP-1.4 implemented R15–R22 and R25 as draft tooling and data: `tools/qrels-drafter/` and `bench/qrels/sdc/drafts/sdc-v1/` (732 queries, 2,572 document and 2,572 passage judgments, 0 pools), 41 tool tests, a zero-failure language/copy audit, and `judgments validate --allow-draft` on `sdc-s`. Every record stays `state: draft` with `verified_by: []`, `test_exposure: unexposed`; R23, R24, R26, R27 remain open, and H6 human verification is still required before any benchmark-eligible split |
| 0.3 | 2026-11-27 | Second condition of the same maintainer approval: tool drafts are limited to the template-faithful categories in §4.6 and never a `cross_lingual` slice; semantic paraphrase and translation need `human:` or `llm:` provenance (R20, test `tool_draft_is_limited_to_template_faithful_categories`) |
| 0.2 | 2026-11-27 | Accepted (maintainer approval 2026-11-27): added `tool:<tool-id>@<version>` and `tool_config_sha256` provenance for offline deterministic drafters; tool drafts are candidate data with no grade authority and every item still requires human verification (H6) |
| 0.1 | 2026-11-27 | WP-1.3 full-scale `sdc-s` materialized and `verify` passed: 10,000 rendered files, 109,689 passages, 112.5 MB, corpus hash `1d65b8ff04091850b8deefa34f5658bee0b87ec4ff29667f002f6cec88ac2ef0`; R1-R14 complete |
| 0.1 | 2026-11-27 | WP-1.3 implemented R14: offline `judgments validate`, `freeze-split`, and `publish` with the canonical `bench/qrels/sdc/drafts` quarantine, schema/target-hash/provenance/minima/pool checks, immutable query digests, and atomic publication; R15-R27 remain with WP-1.4 |
| 0.1 | 2026-11-27 | Accepted (maintainer pre-approval in /goal); resolved H1 questions 1-3 with the draft recommendations: documents-only default benchmarks, verified smoke judgments for WP-1.8, and isolated Python 3.12 tooling |
| 0.1 | 2026-11-27 | WP-1.3 implemented R1-R13: deterministic licensed generator, all renderers/scans, injections, code root, atomic build/verify, committed `sdc-smoke`; R14 remains open for judgment commands and the external-source scope is still v1-synthetic-only |
| 0.1 | 2026-11-27 | Initial Draft for WP-1.3/WP-1.4: deterministic licensed SDC generation, scale profiles, adversarial fixtures, nine query categories, graded document/passage judgments, provenance, human verification, pooling, and split/version protection. Visual WP-10.1 deferred to a later version |
