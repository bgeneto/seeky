# SPEC-0010 — Ranking pipeline: query analysis, retrieval, fusion, document layer, reranking, diversity

| Field | Value |
|---|---|
| Status | Accepted (delegated: llm:deepseek-flash@2026-11-29 for v0.2; llm:deepseek-flash@2026-11-30 for v0.3, ADR-0029; maintainer direction, 2026-12-01 for v0.4, ADR-0055; maintainer directive 2026-12-05 for v0.5, ADR-0070); v0.6 adds R64–R68 with plan `2026-12-06-performance-auto-storage-and-bench-hardening` (single-pass hydration, parallel `Instant` retrieval, length-sorted rerank micro-batches, rolling per-pair cost, `Reranked` snippet reuse), all `Implemented`; v0.7 adds R70 (`Implemented`) and clarifies R15 and R42 for [ADR-0083](../adr/0083-relevance-funnel-filename-scoring-and-identifier-clause.md); v0.8 names [ADR-0085](../adr/0085-navigational-filename-fusion-weight.md) in R42 (amendment reviewed under ADR-0029); v0.9 names [ADR-0086](../adr/0086-filename-digit-terms-and-navigational-rerun.md) in R42 (maintainer-approved plan) |
| Version | 0.18 (plan `2026-12-25-search-ranking`, step S4.8, [ADR-0115](../adr/0115-a-word-that-no-file-has-is-missing.md): a word that no file has counts as missing, §5.9), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.17 (plan `2026-12-25-search-ranking`, step S4.1, [ADR-0110](../adr/0110-one-relevance-score.md)), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.16 (plan `2026-12-25-search-ranking`, step S5.1, [ADR-0111](../adr/0111-the-screen-says-what-happened.md): §5.1, snippets in every emission), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.15 (plan `2026-12-25-search-ranking`, step S3.1, [ADR-0109](../adr/0109-the-words-of-a-query-are-read-once.md)), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.14 (plan `2026-12-25-search-ranking`, step S2.1, [ADR-0106](../adr/0106-every-file-can-be-found.md): a file without text is a result, typed filters are filters, dates and folders, the name in exact searches, copies, an index that does not answer; amends R8, R14, R17, R18, R28, R31 to R33, R61, §4.4, §5.1, §5.2, §5.4, §5.8, adds R71 to R77), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.13 (the same plan: how many pairs a call on WebGPU holds, R45); 0.12 (the same plan, step S1.10: R45 names the smallest call on WebGPU, §5.5 says what R49 says, R17 and R45 say what is not done yet), both accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.11 (plan `2026-12-25-search-ranking`, [ADR-0105](../adr/0105-a-measurement-names-what-it-measured-and-expires.md): one search, R1, R4, R42, R58, R70, accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-25, ADR-0029)); 0.10 (plan `2026-12-25-common-words-in-search`, ADR-0104: R63, function words and wide short prefixes, accepted by maintainer directive, 2026-12-25); 0.9 (plan `2026-12-08-filename-digit-terms`, ADR-0086: R42 names the adopted Navigational row `filename 4 : lexical 1 : dense 1`) |
| Owner | Maintainer |
| Phase / work packages | Phase 4 — WP-4.1, WP-4.2, WP-4.4, WP-4.5, WP-4.6, WP-4.7, WP-4.8, WP-4.9 |
| Crates touched | `seeky-core` (`RankingConfig` and its sub-configs, ranking-diagnostics types, `RankingStage`, `RankingConfigError` — data only, `std`/`serde`/`thiserror`); `seeky-search` (stage modules, `RankingError`, fusion, document layer, dedupe, rerank orchestration, diversity, `RankingOutcome`); `seeky-engine` (wiring, `search_ranked`, outcome assembly); no schema change (SPEC-0006 owns storage) |
| Governing docs | [vision](../product/vision.md) P1, P3, P4, P5, P7, P8 and §4; [ADR-0003](../adr/0003-hybrid-retrieval-rrf.md); [ADR-0013](../adr/0013-hierarchical-multilingual-retrieval.md); [ADR-0018](../adr/0018-lexical-first-availability.md); [ADR-0019](../adr/0019-single-inference-engine.md); [ADR-0023](../adr/0023-multimodal-ready-engine.md); [ADR-0024](../adr/0024-source-code-indexing-opt-in.md); [ADR-0027](../adr/0027-progressive-reranking-budget.md); [architecture/retrieval-engine.md](../architecture/retrieval-engine.md) §2–§11; [methodology](../benchmarks/methodology.md) §3.1, §5.1, §5.5, §6–§7 |
| Benchmark gates | S1, S2, S3, S4, S5, S6, R3, Q1, Q2, Q4, Q6, Q7; report B3 (WP-4.12) |
| References, does not redefine | [SPEC-0002](SPEC-0002-engine-api.md) §4, §9.4 (request, outcome, telemetry, filter report, config snapshot); SPEC-0002 v2 (WP-4.3: progressive sessions, stage emission, cancellation transport — **not yet written**); [SPEC-0005](SPEC-0005-model-manifest-and-ort-adapter.md) §4.2 (`TextEmbedder`, `CrossEncoderReranker`, `RerankOptions`, `CancelToken`); [SPEC-0006](SPEC-0006-storage-index-backends-and-generations.md) §4.4 (index traits, tagged rankings), §4.5 (`ReadSnapshot`); [SPEC-0007](SPEC-0007-indexing-pipeline.md) (index-time digests); [SPEC-0008](SPEC-0008-document-extraction.md) (passage character spans, locators, boilerplate blocks); [SPEC-0011](SPEC-0011-snippet-engine.md) (snippet extraction) |

## 1. Problem and goal

The as-built retrieval path is chunk-level BM25 plus filename matching plus an
exact dense scan, fused with RRF in one `search.rs`, with no document layer, no
dedupe, no length correction, no reranking, no diversity, and no query
cancellation. The architecture
([retrieval-engine.md](../architecture/retrieval-engine.md)) specifies a cascade
instead: a deterministic query analysis and router, three or more first-stage
retrievers fused by rank, a document layer that first-classes document retrieval,
near-duplicate collapsing, length-bias correction, a bounded fail-open
cross-encoder, MMR diversity, and every mechanism switchable so a benchmark can
ablate it. Phase 4 must deliver that contract while every budget still holds on
CPU.

This spec fixes **what each stage computes and what it may not do**, and the one
versioned configuration that carries every ranking knob into the run. It is the
contract the Phase 4 bake-offs (WP-4.7 fusion, WP-4.8 reranker, WP-4.9
diversity, WP-4.12 ablations) measure; it deliberately fixes no winning numeric
default that a bake-off owns. The RRF baseline of ADR-0003 and the progressive
reranking budget of ADR-0027 are kept exactly.

Done means: for a fixed index, config, query, and set of component outcomes the
ranked output is byte-identical on every run; every stage is individually
switchable and reported; disabling an optional stage reproduces the previous
stage's ordering; no result list repeats a document; a quoted phrase present in
the filtered candidate set is never lost; a filtered-out document never returns;
the ablation data reaches `seeky-bench` through a named engine API; and the
pipeline stays inside S1–S6 on T1 CPU-only.

## 2. Scope

- **In:**
  - The `seeky-search` stage modules and the refactor of the PoC `search.rs`
    behind unchanged golden tests (WP-4.1).
  - `RankingConfig` in `seeky-core` — one versioned, canonical-JSON, hashed
    configuration carrying every ranking knob, consumed by `seeky-search` and
    `seeky-engine` (WP-4.1).
  - Query analysis and routing: normalization, quoted phrases, identifier and
    filename-like detection, inline metadata filters including Portuguese and
    English relative dates, and the query class that sets the stage budget
    (WP-4.2).
  - Retrieval orchestration over the SPEC-0006 traits with per-channel depths and
    filters pushed down (WP-4.1, WP-4.2); fusion over N tagged rankings with the
    ADR-0003 RRF baseline and the challenger slots WP-4.7 measures (WP-4.7).
  - The document layer: grouping, per-document candidate caps, aggregation over
    named signals, and per-signal ablation switches (WP-4.4).
  - Near-duplicate handling: exact content-hash collapse, index-time SimHash
    near-duplicate collapse with a false-collapse guard, passage dedupe, and
    boilerplate down-weighting (WP-4.5).
  - Length-bias correction for BM25, dense, cross-encoder, and document scores
    (WP-4.6).
  - Reranker **integration mechanics**: pair selection, adaptive budget, score
    cache, token truncation, fail-open, re-aggregation (WP-4.8). The reranker
    model choice, the default depth, and CPU vs NPU-only are the WP-4.8
    bake-off's.
  - MMR diversity and final per-document limits (WP-4.9).
  - The evaluation-only ranking diagnostics path `seeky-bench` needs for the
    WP-4.4–WP-4.12 ablations (WP-4.1).
  - Typed stage events, typed errors, cancellation polling, privacy rules, and
    the property tests for the invariants (WP-4.1, WP-4.9).
- **Out (and where it is handled instead):**
  - Progressive delivery itself — sessions, stage emission, `SearchSink`
    transport, query-embedding LRU, staleness generations → SPEC-0002 v2
    (WP-4.3). This spec defines the stage results that API emits, not the API.
  - Lexical engine, analyzer, filename index structure, vector store, ANN, and
    quantization → SPEC-0006 (WP-2.5–WP-2.9) and ADR-0030/ADR-0031.
  - Chunking, passage character spans, locators, boilerplate/content-hash
    **production** at index time → SPEC-0008 and SPEC-0007; this spec consumes
    their recorded fields (§4.3).
  - Snippet extraction, sentence segmentation, highlights, char→byte slicing →
    SPEC-0011 (WP-4.10).
  - Reranker/snippet-scorer model selection, fusion strategy decision, MMR
    lambda, document weights, and length-correction parameters as *final*
    values → WP-4.7/WP-4.8/WP-4.9 bake-off reports and an ADR when a default
    changes.
  - Visual-unit selection, visual fusion, and image queries → SPEC-0016
    (ADR-0023). A visual channel enters this pipeline only as one more tagged
    first-stage ranking.
  - UI, filter UI, and strings → SPEC-0014 (WP-7.3, WP-7.5).

## 3. Requirements (EARS)

Requirements are grouped by work package in the heading rows, so an implementer
picks the rows of one WP. Values named "initial" are provisional and owned by the
report or ADR named beside them (§4.2); a requirement never locks a value that a
bake-off decides, and no default changes without that report and, where a rule is
set, an ADR (ADR-0029).

| ID | Requirement | Verification | Status |
|---|---|---|---|
| | **Stage pipeline and `RankingConfig` (WP-4.1)** | | |
| SPEC-0010-R1 | The `seeky-search` retrieval path shall be composed of the stage modules in §4.1, each a pure function of an explicit input, and shall be the only way to rank results (ADR-0105): every pass takes a `RankingConfig`, and no function ranks without one; `seeky-search` shall contain no SQL, no `rusqlite` type, and no model identifier, dimension, or path constant; `RankingConfig` and every type it contains shall live in `seeky-core`, and `seeky-core` shall not depend on `seeky-search`, `seeky-store`, or `seeky-infer`. | inspection (`cargo tree -p seeky-search`; `cargo tree -p seeky-core` shows `serde`/`thiserror` only; no SQL string); `golden_lexical` and `golden_hybrid_cpu` pass with the committed snapshot of their baseline (SPEC-0002 §5.5) | Implemented (WP-4.1) |
| SPEC-0010-R2 | `RankingConfig` shall be the only place in the engine crates that defines a ranking, fusion, document, dedupe, length, rerank, diversity, or snippet knob or its default, and every such value shall be read from it; each knob shall be observable either in a stage output or in the evaluation diagnostics of §4.3, except a knob documented in §4.2 as inert until another knob enables it, which shall be listed there with its owner. | inspection of every stage module's constructor; unit `every_ranking_knob_is_threaded_from_config` (a sentinel value per knob must change a stage output or a named diagnostics field, or the knob appears in the inert list; a knob with neither fails) | Implemented (WP-4.1) |
| SPEC-0010-R3 | When a `RankingConfig` value is outside its documented range (§4.2) — `k > 0`, ratios and margins in `[0, 1]`, a depth of `0` only for a disabled retriever and otherwise `≥ 1`, weights finite and `≥ 0`, similarity thresholds in `(0, 1]`, a SimHash Hamming threshold in `0..=64`, a size ratio `≥ 1` — the engine shall return `RankingConfigError::InvalidField { field }` before any retrieval and shall not clamp, panic, or fall back to a default; a depth of `0` shall disable that retriever and shall be reported, never treated as a one-item depth. | unit `out_of_range_config_is_rejected` (one case per field family, including `0` for an enabled depth); unit `zero_depth_disables_the_retriever_and_is_reported`; unit `config_validation_names_the_field_and_no_content` | Implemented (WP-4.1) |
| SPEC-0010-R4 | `RankingConfig` shall carry a `version`, shall render canonical JSON (sorted keys, compact separators, shortest round-trippable numbers, UTF-8, no trailing newline) and a lowercase SHA-256 of those bytes; the version and hash shall be exposed on the evaluation diagnostics (§4.3) and written into the run record as a component of the harness `config_hash` (SPEC-0003 §4.9); the `EngineConfigSnapshot` carries both since its schema 2 (SPEC-0002-R42). | unit `ranking_config_hash_is_stable_and_platform_independent`; unit `semantic_ranking_change_changes_hash`; integration `run_record_carries_ranking_config_hash` (`seeky-bench` artifact); integration `v1_config_snapshot_is_byte_identical` (fixture of the shape) | Implemented (WP-4.1) |
| SPEC-0010-R5 | The pipeline shall execute the stages in the per-emission order of §5.1, shall treat the stage set as a closed enum, and within one emission shall report each executed stage at most once and in that emission's canonical order; a stage listed for one emission shall not run in another except where §5.1 names it. | unit `stages_run_in_canonical_order_once_per_emission` (instrumented stage hooks; one case per emission); unit `stage_enum_is_closed` (exhaustive match without a wildcard) | Implemented (WP-4.1) |
| SPEC-0010-R6 | Each stage shall return a re-ordering or a subset of its input, plus only the documented additions of §5.1 (a passage's document when a document-level stage runs, and a candidate's cluster representative); no stage shall introduce a retrieval unit that no earlier stage produced from the index. | property `stages_never_invent_units` (seeded synthetic index; every stage's output set ⊆ documented closure of its input) | Implemented (WP-4.1) |
| SPEC-0010-R7 | For a fixed index state, `RankingConfig`, query, and fixed component outcomes — every first-stage ranking, every model score vector, the active generation, and the recorded budget decision — the pipeline shall return identical hits, scores, order, and stage counters on every run and process, with no dependence on hash-map iteration order or floating-point reduction order; a decision taken from measured time (adaptive depth reduction, reranker or scorer abandonment) is not part of that claim: it shall be recorded in the rerank outcome and stage events, and only it may change the emitted ordering. | property `ranking_is_deterministic_given_fixed_component_outcomes` (fake reranker and fake backends return fixed vectors; two runs in one process and one in a fresh process; ordered comparison); unit `timing_decisions_are_reported_not_implicit` (a fake clock trips the rerank budget; the same query yields `Degraded` + previous ordering and the report says why) | Implemented (WP-4.1) |
| SPEC-0010-R8 | The pipeline shall order every ranked list by score descending and then by a total-order tie-break of stable IDs (document ID, then passage ID, both ascending as unsigned values; a file without a passage, R71, is the only unit of its document), so that no two returned items compare equal; only a file without a passage among reranked documents stands where R49 puts it. The scores as computed decide the order, once: the response shows them rounded (SPEC-0002-R18), and rounding shall move no item (ADR-0106). From step S4.6 of plan `2026-12-25-search-ranking` on (ADR-0110), with the score of R85, a list of documents or results is ordered by R88 (the codes of the query) before the score. From step S4.7 on, equal scores in a list of documents, of the passages of one document, or of results are ordered by R89 in place of the IDs. The lists of the retrievers keep the order of their backends. | property `ties_are_broken_by_stable_ids` (all scores forced equal); unit `tie_break_is_total_and_ascending`; unit `rounding_a_score_moves_no_result`; from S4.7: `ties_prefer_the_newer_file` (R89) | Implemented (WP-4.1; ADR-0106, plan `2026-12-25-search-ranking`) |
| SPEC-0010-R9 | A returned result list shall contain each document at most once and each `(document, passage)` pair at most once, including after dedupe, reranking, and diversity. | property `no_duplicate_documents_or_passages`; unit `dedupe_and_mmr_preserve_uniqueness` | Implemented (WP-4.1) |
| SPEC-0010-R10 | Each stage shall bound its work by the configured depths and caps (§4.2): a retriever shall return at most its requested depth (a disabled retriever is not called), the document layer shall keep at most `passages_per_document` passages per document in later stages, the reranker shall score at most `max_pairs` pairs, and MMR shall compute at most `n·(n−1)/2` document similarities for a candidate list of `n`. | property `stage_work_is_bounded_by_config` (counting fakes; every bound asserted exactly at the limit) | Implemented (WP-4.1) |
| SPEC-0010-R11 | While a `CancelToken` is active, the pipeline shall poll it at every stage boundary and before every unit of reranker or scorer work, shall stop within the S4 budget, and shall return `RankingError::Cancelled` without emitting a partial result or mutating engine state. | unit `cancel_is_polled_at_every_stage_boundary` (instrumented fake stages); unit `cancel_between_rerank_pairs_stops_work`; gate S4 (§6.2) | Open |
| SPEC-0010-R12 | Where an optional stage is disabled by config, the pipeline's output shall equal the previous stage's ordering for the same input, so that every optional stage fails open rather than changing the ranking silently. | property `disabling_each_stage_restores_previous_order` (one case per optional stage: dedupe, length, rerank, diversity) | Implemented (WP-4.1) |
| | **Query analysis and routing (WP-4.2)** | | |
| SPEC-0010-R13 | The analyzer shall normalize the query to NFC for matching, shall case-fold and diacritic-fold the keys given to the lexical and filename retrievers, and shall pass the original (unfolded, NFC) query text to the dense retrievers and the reranker. | unit `lexical_keys_are_folded_and_dense_input_is_original`; unit `nfc_normalization_is_applied_once` | Implemented (WP-4.2) |
| SPEC-0010-R14 | When the query contains a quoted phrase, the analyzer shall emit it as a strict exact-phrase constraint (ADR-0055): within the request's filtered candidate set, only documents containing the contiguous folded phrase (or excluding it for `-"phrase"`), in their text or in a name as R75 says, shall be eligible, and no later ranking stage (fusion, dedupe, reranking, diversity, per-document limits) shall drop an eligible phrase match (a copy that R76 joins to its result is not dropped) or resurrect a non-matching or filtered-out document. From step S4.6 of plan `2026-12-25-search-ranking` on (ADR-0110), the score of R85 takes the place of the fusion among these stages: it drops no eligible phrase match, also one whose score is 0. A match that has fewer codes of the query than another stands below it (R88). | property `quoted_phrase_matches_survive_every_ranking_stage` (synthetic corpus where the phrase match is ranked last by every retriever); integration `quoted_phrase_result_is_never_dropped`; unit `quoted_phrase_outside_filter_is_not_resurrected` (phrase match filtered out; absent from every stage and from the response); integration `quoted_phrase_excludes_non_matching_documents` | Implemented (WP-4.2; tightened by ADR-0055) |
| SPEC-0010-R15 | When a token is a code (R83: a UUID, a hexadecimal hash of 32, 40, or 64 characters, letters together with at least three digits, a version, an e-mail address, or a path that ends in the name of a file), the analyzer shall mark the query as identifier-bearing and shall emphasize the lexical and filename retrievers for it; the emphasis is realized by the Identifier row of the class-weight table (R42, ADR-0054) and by the identifier lexical clause (R70), not by a separate boost; the detection shall be a documented, deterministic rule table, not a heuristic whose output depends on the index. From step S4.6 of plan `2026-12-25-search-ranking` on (ADR-0110) with `score.enabled`, and from step S4.11 on always, the emphasis is R88: the files that have the code come first. There is no row of a class, and the search by text does not require the code (R70). | unit `identifier_detection_matches_the_rule_table` (one fixture per rule); unit `identifier_query_emphasizes_lexical_and_filename`; from S4.6: `files_with_the_code_come_first` (R88) | Implemented (WP-4.2) |
| SPEC-0010-R16 | When the query contains the name of a file with an extension of the index (`report.pdf`), a path that ends in one, or a snake-case token, the analyzer shall mark it filename-like and shall emphasize the filename retriever; an extension typed as a word (`pdf`, `.pdf`), `ext:`, a folder, and a capital inside a word shall not mark it; filename-like queries shall never be routed to a stage set that omits filename retrieval. Until the weights by class go away (Wave 4 of plan `2026-12-25-search-ranking`), a word followed by an extension of the index (`contrato pdf`) shall still make the class `navigational` (§5.2), without marking the query filename-like. From step S4.11 of plan `2026-12-25-search-ranking` on (ADR-0110), nothing is emphasized for a filename-like query: a name has the same weight in every query. The filename retriever stays in every stage set. | unit `filename_like_detection_matches_the_rule_table`; unit `an_extension_word_changes_the_type_only_after_another_word`; unit `filename_query_keeps_filename_retriever` | Implemented (WP-4.2) |
| SPEC-0010-R17 | When the query contains an inline filter (`ext:`, `in:`, `after:`, `before:`, `date:`, an ISO-8601 date range, or a Portuguese or English relative date expression of §5.2), the analyzer shall remove the filter tokens from the text sent to every retriever and shall build the corresponding filter, and the pipeline shall resolve it, together with the filter of the request, into one set of files that every enabled retriever gets before its depth cap; no candidate shall be removed by a filter after a cap, except behind a backend that cannot take the set and reports `Post` (SPEC-0006-R22), and the application has none. | unit `inline_filters_are_removed_from_retriever_text`; unit `inline_filter_reaches_every_retriever_before_cap` (counting fake backends record the filter and the limit); unit `filter_is_applied_before_the_first_ranking_stage` | Implemented (WP-4.2; before the cap: ADR-0106, plan `2026-12-25-search-ranking`) |
| SPEC-0010-R18 | Date expressions shall resolve deterministically against a caller-supplied `now` in UTC and a caller-supplied offset from it (R72), shall accept ISO-8601 absolute dates and ranges plus the Portuguese and English relative forms listed in §5.2, and shall leave an ambiguous numeric date (`03/04/2025`) as literal query text rather than guessing; the resolver shall never read the wall clock. | property `date_resolution_depends_only_on_supplied_now` (same query, different system clock, same filter); unit `relative_dates_pt_and_en_resolve_to_expected_ranges` (table); unit `ambiguous_numeric_date_stays_literal` | Implemented (WP-4.2) |
| SPEC-0010-R19 | The analyzer shall assign exactly one query class from `navigational`, `identifier`, `conceptual`, or `mixed` by the deterministic rules of §5.2, shall record it in the evaluation diagnostics, and shall use it to choose the stage budget; a class shall only shorten work (stop after Instant or Hybrid, or skip reranking), never enable a stage the class forbids. The content terms of §5.2 are the different words of the person that are concepts (R78): function words and repeated words shall not count, and the pieces of one word shall count once (ADR-0109). Until the weights by class go away (Wave 4 of plan `2026-12-25-search-ranking`), a word directly followed by a word that is an extension of the index, without a dot, shall make the class `navigational` when the identifier row did not match (R16). From step S4.6 of plan `2026-12-25-search-ranking` on (ADR-0110) with `score.enabled`, the class changes no weight and no order: it only decides the stage budget and whether the reranker may run. From step S4.11 on, `query.class_rules.conceptual_min_terms` and the class `conceptual` end; a query that had it is `mixed`, with the same budget. | unit `query_class_assignment_table` (one fixture per class); unit `an_extension_word_changes_the_type_only_after_another_word`; unit `content_terms_are_the_different_words_of_the_person`; unit `navigational_class_may_stop_after_instant`; unit `class_never_enables_a_forbidden_stage`; from S4.6: `the_class_changes_no_order` (R87) | Implemented (WP-4.2) |
| SPEC-0010-R20 | No stage shall reintroduce a document excluded by the request's metadata filter: a filtered-out document shall not appear in any stage output, dedupe cluster, or diversity selection, even when it is the duplicate representative or the highest-scoring item. | property `filters_are_honored_by_every_stage` (fake backends ignore the filter for one case, then the pipeline's pre-filter and post-filter must still hold); unit `dedupe_never_resurrects_filtered_document` | Implemented (WP-4.2) |
| SPEC-0010-R21 | Query analysis shall be total and bounded: it shall not panic or return an error for any UTF-8 query up to 4,096 bytes, malformed filter syntax shall stay literal text or yield a typed `RankingError::InvalidQueryFilter`, and analysis shall complete within 1 ms p95 for queries of at most 512 bytes on T1. | property `analysis_never_panics_on_arbitrary_utf8` (proptest over Unicode categories and truncated byte sequences); microbenchmark `query_analysis_under_one_millisecond`; unit `malformed_filter_is_typed_or_literal` | Implemented (WP-4.2) |
| SPEC-0010-R22 | When a routing rule is enabled, the benchmark shall report every query category and language slice separately, and a rule that regresses any category beyond the Q2 tolerance shall be removed rather than kept. | gate Q2 per category (§6.2); report row per class and category in the WP-4.2 report | Implemented (WP-4.2) |
| | **Document layer (WP-4.4)** | | |
| SPEC-0010-R23 | After fusion, the pipeline shall group passage candidates by document, shall keep at most `passages_per_document` passages per document for later stages, ordered by the fused passage score with the R8 tie-break, and shall record how many passages were dropped by the cap. From step S4.6 of plan `2026-12-25-search-ranking` on (ADR-0110) with `score.enabled`, the passages are ordered by the score of R85, after the factor of R32, with the tie-break of R89 from step S4.7 on. | unit `document_cap_keeps_top_passages`; unit `cap_drops_are_counted` | Implemented (WP-4.4) |
| SPEC-0010-R24 | The document score shall be the configured weighted sum of the normalized signals of §5.4 (`p_max`, `p_topk` with configurable `k`, `coverage`, `title`, `consensus`, `length_prior`), each in `[0, 1]` by the exact normalization formulas of §5.4, computed in a fixed reduction order over the capped candidate set, and shall never use a signal that the config disables. From step S4.6 of plan `2026-12-25-search-ranking` on (ADR-0110) with `score.enabled`, the document score is that of R87: the highest score of its candidates. From step S4.11 on this requirement ends: no signal is computed, and its tests leave with the code. | unit `document_score_matches_reference_formula` (hand-computed fixture with distinct min/max, plus an all-equal case); property `document_score_is_bounded_and_monotone_in_each_weight`; from S4.6: `a_document_is_worth_its_best_candidate` (R87) | Implemented (WP-4.4) |
| SPEC-0010-R25 | `consensus` shall count the distinct retriever kinds and channels whose tagged ranking surfaced the document and shall be normalized by the number of enabled retriever rankings in the pass (capped at 1), `coverage` shall be the fraction of the concepts of the query (R78), codes included, that at least one of the document's candidate passages has, and `title` shall be the min-max normalized filename score for the document's ordinal-0 passage over the documents a filename hit surfaced, or 0 when filename retrieval did not surface it. From step S4.11 of plan `2026-12-25-search-ranking` on (ADR-0110) this requirement ends: `consensus`, `coverage`, and `title` leave, and the evidence of R84 takes their place. | unit `consensus_counts_distinct_retrievers_and_normalizes_by_enabled_rankings`; unit `coverage_matches_analyzed_terms_and_is_capped`; unit `title_signal_is_zero_without_filename_hit` | Implemented (WP-4.4) |
| SPEC-0010-R26 | Every document-layer signal shall be individually disableable by config, and the ablation report shall state each signal's measured contribution on the dev split; disabling a signal shall change only the document score and its descendants, never retrieval recall. From step S4.11 of plan `2026-12-25-search-ranking` on (ADR-0110) this requirement ends: there is no signal to disable. | unit `each_signal_can_be_disabled_independently` (one case per signal); gate Q1/Q2 report (WP-4.4 ablation) | Implemented (WP-4.4) |
| SPEC-0010-R27 | The document ordering shall be deterministic for a fixed config and candidate set, and when the candidate list is truncated the outcome's depth report shall say so using the SPEC-0002 §9.4.1 semantics rather than a new flag. | property `document_order_is_deterministic`; unit `truncation_sets_candidate_cap_reached` | Implemented (WP-4.4) |
| | **Near-duplicate detection and collapsing (WP-4.5)** | | |
| SPEC-0010-R28 | Documents with the same text shall be one result; R76 says which documents are copies, when they are joined, and which one is shown. Of near duplicates (R29), the canonical member shall be chosen by fused document score (descending), then by indexed modified time (newest first), then by path quality — fewest relative-path components, then shortest relative path in bytes, then byte-wise ascending relative path — then by document ID ascending. From step S4.6 of plan `2026-12-25-search-ranking` on (ADR-0110) with `score.enabled`, the document score of this order is that of R87. From step S4.7 on, the last key is the full path in byte order in place of the document ID (R89). | unit `exact_duplicates_collapse_to_one_result`; unit `canonical_choice_order_is_score_freshness_path_id` (all three ties present, including two paths with the same component count and different length); from S4.7: `ties_then_prefer_the_better_path` (R89) | Implemented (WP-4.5; copies: ADR-0106, plan `2026-12-25-search-ranking`) |
| SPEC-0010-R29 | Where the index records a 64-bit SimHash for a document, the pipeline shall collapse documents whose Hamming distance is at or below `dedupe.simhash_hamming_threshold`, only within the same recorded extension (`files.ext`, lowercase without a dot — never a hardcoded list) and with `max(size_a, size_b) / min(size_a, size_b)` at or below `dedupe.max_size_ratio`, and shall never collapse a pair whose recorded version-group or labeled duplicate-cluster identity differs. | unit `simhash_within_threshold_collapses`; unit `simhash_below_threshold_does_not_collapse`; unit `collapse_never_crosses_extension_or_size_ratio` (records the ratio direction); unit `version_group_members_never_collapse` (labeled contract-version fixture) | Implemented (WP-4.5) |
| SPEC-0010-R30 | Where the index records no content hash or SimHash for a document (an index built before WP-3.2), the pipeline shall treat that document as unique, shall count it, and shall not fail or guess. | unit `missing_digest_is_treated_as_unique_and_counted` | Implemented (WP-4.5) |
| SPEC-0010-R31 | The pipeline shall dedupe the passages of one document, or of one group of copies (R76), by recorded passage content hash and, only where the read snapshot can hydrate a passage vector in the active text generation, by cosine at or above `dedupe.passage_cosine_threshold`, keeping the best-scored member; where the snapshot cannot hydrate vectors, the cosine rule shall be skipped and counted (`DedupeReport::passage_vector_unavailable`), never guessed; passage dedupe shall be idempotent. | property `passage_dedupe_is_idempotent` (apply twice, same list); unit `passage_cosine_threshold_is_enforced` (fake vector hydration); unit `passage_cosine_rule_is_skipped_and_counted_without_vectors` | Implemented (WP-4.5; inside one document: ADR-0106, plan `2026-12-25-search-ranking`) |
| SPEC-0010-R32 | A passage whose content hash occurs in at least `dedupe.boilerplate_df_threshold` distinct documents, where copies count as one (R76), shall have its score multiplied by `dedupe.boilerplate_factor` (default below 1) and shall never be removed by this rule. From step S4.6 of plan `2026-12-25-search-ranking` on (ADR-0110) with `score.enabled`, the factor multiplies the score of R85 before the document takes its best (R87). | unit `boilerplate_passage_is_down_weighted_not_removed`; property `boilerplate_down_weight_never_increases_score`; integration `copies_do_not_make_a_text_repeated` | Implemented (WP-4.5; copies count once: ADR-0106, plan `2026-12-25-search-ranking`) |
| SPEC-0010-R33 | A collapsed alternate shall not be returned as a result, shall remain reachable through the duplicate-cluster indicator carried on its canonical result (for a caller of the engine, SPEC-0002-R73), and the outcome shall report collapsed counts by reason (exact, near, passage, boilerplate) plus the counts of documents with a missing digest and passages whose cosine rule was skipped. | unit `collapsed_alternates_are_hidden_and_reachable`; unit `collapse_counts_are_reported_by_reason` | Implemented (WP-4.5) |
| | **Length-bias correction (WP-4.6)** | | |
| SPEC-0010-R34 | BM25 parameters `k1` and `b` shall be read from config per analyzer family and passed to the lexical backend with the query; no analyzer or backend default shall override them. From step S4.6 of plan `2026-12-25-search-ranking` on (ADR-0110), `k1` and `b` still select the candidates by text, and `b` is also the `b` of R85. | unit `bm25_parameters_reach_the_lexical_query` (fake backend records them); inspection: `Bm25Parameters::FTS5_DEFAULT` equals `LengthConfig::default()` (test `bm25_carrier_default_matches_the_length_config`); from S4.5: `the_score_matches_the_reference_formula` (R85) | Implemented (WP-4.6; PR #127, PR #132) |
| SPEC-0010-R35 | Where `length.dense_min_tokens` is set, the dense retriever shall multiply each candidate's raw dense score by the configured length-bucket factor **before** the dense ranking (order and depth truncation) is formed, so the calibration can change the dense rank order; the fused pipeline shall then use only that ranking's ranks. Filename, lexical, and cross-modal scores shall not be rescaled by this rule. From step S4.6 of plan `2026-12-25-search-ranking` on (ADR-0110) with `score.enabled`, the score reads the calibrated cosines of that list, not only its ranks (R85). | unit `dense_calibration_precedes_the_ranking` (two candidates whose order flips after calibration; fake dense backend records the order); unit `dense_calibration_does_not_rescale_lexical_or_filename` | Implemented (WP-4.6) |
| SPEC-0010-R36 | When a passage's cross-encoder score is integrated, the pipeline shall apply the configured length-bucket calibration for the passage's token bucket before re-aggregation. From step S4.10 of plan `2026-12-25-search-ranking` on (ADR-0110) with `score.enabled`, the factor multiplies the probability `r` of R91, and there is no re-aggregation. | unit `rerank_scores_are_calibrated_per_length_bucket` | Implemented (WP-4.6) |
| SPEC-0010-R37 | Where the `length` document-signal weight is greater than zero, the document score shall include the `length_prior` term of §5.4 computed from the document's token count, `length.reference_tokens`, and `length.prior_gamma`, clamped to `[0, 1]`; with the weight at zero the term is not computed. From step S4.11 of plan `2026-12-25-search-ranking` on (ADR-0110) this requirement ends: the length prior leaves. R85 divides the counts by their length. | unit `length_prior_matches_reference_curve` (table of token counts); unit `length_prior_is_absent_with_zero_weight` | Implemented (WP-4.6) |
| SPEC-0010-R38 | No length correction shall be enabled by default before its WP-4.6 ablation: `document.weights.length` shall be 0, `length.dense_min_tokens` unset, and every bucket factor 1.0 until the report enables a correction that shows a gain without a Q2 regression; the evaluation shall report length-bias error per length bucket for the configured pipeline and for each correction disabled. From step S4.11 of plan `2026-12-25-search-ranking` on (ADR-0110), `document.weights` leaves; the dense and cross-encoder calibrations stay off by default. | unit `length_corrections_are_off_by_default` (defaults asserted); unit `length_report_has_one_row_per_bucket`; gate/report row (§6.2, B3 and WP-4.6 report) | Implemented (WP-4.6) |
| SPEC-0010-R39 | No correction shall produce a non-finite or negative score; a correction that would do so shall be treated as a defect and surfaced as `RankingError::NonFiniteScore`, never silently clamped. | unit `correction_keeps_scores_finite_and_non_negative`; unit `non_finite_correction_is_typed_error` | Implemented (WP-4.6) |
| | **Fusion (WP-4.7 integration; baseline ADR-0003)** | | |
| SPEC-0010-R40 | Fusion shall accept a variable-length list of tagged first-stage rankings (retriever kind, channel, modality), shall compute `Σ w_r / (k + rank_r)` per unit with `k` and `w_r` from config (baseline `k = 60`, equal weights, ADR-0003), and shall use only ranks and configured weights, never a raw retriever score. From step S4.11 of plan `2026-12-25-search-ranking` on (ADR-0110) this requirement ends: the application has no fusion, and `fuse.rs` leaves with its tests. | unit `rrf_matches_reference_values` (hand-computed); property `rescaling_a_retriever_score_changes_nothing`; `golden_lexical`, `golden_hybrid_cpu` unchanged | Implemented (WP-4.7) |
| SPEC-0010-R41 | Fusion shall never compare, add, average, or normalize-and-compare raw scores from two different rankings or modalities; a challenger that needs normalized scores shall normalize per ranking before any cross-ranking operation and shall be labeled as such in its outcome tags. From step S4.6 of plan `2026-12-25-search-ranking` on (ADR-0110), the score of R85 is the one place that joins the evidence of the sources. It counts words in the index and reads no raw score of the full text or of the names, and it reads a cosine of the list by meaning only after scaling it inside that list. No raw score of one list is added to or compared with a raw score of another. | inspection of `fuse.rs` (no cross-ranking arithmetic on `Scored::score`); property `fusion_uses_ranks_not_raw_scores` (extends the SPEC-0006 R30 test to the challenger strategies); from S4.5: `the_score_stays_between_zero_and_one` (R85) | Implemented (WP-4.7) |
| SPEC-0010-R42 | The fusion strategy shall be selected by config from the closed set `rrf`, `weighted_rrf`, `convex`, `query_class_weighted`; the default is `query_class_weighted` (ADR-0054, which superseded ADR-0003 for this decision), and a change to a class-weight row of the default needs an ADR (ADR-0083 pre-registers the Identifier and Conceptual row sweeps; ADR-0085 pre-registered the Navigational row sweep of the filename weight, not adopted; ADR-0086 re-ran it and set the Navigational row to `filename 4 : lexical 1 : dense 1`). From step S4.11 of plan `2026-12-25-search-ranking` on (ADR-0110) this requirement ends: there is no strategy and no table of weights by class; `fusion` leaves `RankingConfig` (R93). | unit `fusion_strategy_enum_is_closed`; unit `default_fusion_navigational_row_matches_adr_0086`; inspection: the default is `query_class_weighted` and the ADR-0054 citation is present in `config`; from S4.11: `an_old_ranking_config_is_refused_by_name` (R93) | Implemented (WP-4.7) |
| SPEC-0010-R43 | Fusion shall preserve each unit's per-retriever ranks and retriever tags for diagnostics and result tags, and shall collapse a unit that appears twice in one ranking by keeping its best rank and counting the duplicate. From step S4.11 of plan `2026-12-25-search-ranking` on (ADR-0110) there is no fused unit: the union of the candidate lists keeps for each unit its rank and tag in each list, and a unit that one list holds twice keeps its best rank. | unit `fused_unit_keeps_per_retriever_ranks`; unit `duplicate_unit_in_one_ranking_keeps_best_rank` | Implemented (WP-4.7) |
| | **Reranker integration (WP-4.8; budget ADR-0027)** | | |
| SPEC-0010-R44 | The pipeline shall select reranking pairs as the best `rerank.passages_per_document` (1–2) passages of the top `rerank.documents` documents, shall never request more than `rerank.max_pairs` pairs in one call, and shall keep a configured floor of at least 10 pairs when enough candidates exist (ADR-0027 decision 3); the floor bounds the configured depth, it never overruns S6: when the remaining S6 headroom cannot fit one micro-batch of the floor, the pipeline shall skip reranking, record `RerankOutcome::Skipped { reason: SkipReason::Budget }`, and keep the previous ordering (§5.5). | unit `pair_selection_takes_best_passages_of_top_documents`; property `pair_count_respects_max_and_floor`; unit `budget_below_one_batch_skips_rerank_instead_of_overrunning` (fake clock) | Implemented (WP-4.8) |
| SPEC-0010-R45 | The reranker shall be invoked through `CrossEncoderReranker::score_pairs` with `RerankOptions` carrying the token budget and micro-batch size from config (on WebGPU the micro-batch is at least 10 pairs, within `rerank.max_pairs`, because a small call takes longer per pair there; the last call holds the pairs that are left), and the pipeline shall not hold a store read snapshot, database lock, or writer lock across that call (SPEC-0006 R10). | unit `rerank_call_uses_configured_options`, `webgpu_reranker_batches_up_to_10_pairs_while_cpu_keeps_config`; inspection: the snapshot is dropped before reranking; integration `search_completes_while_reranker_holds_a_barrier` (no sleeps) | Implemented (WP-4.8) in a session, which the application uses; the blocking `search` holds its snapshot until step S7.2 of plan `2026-12-25-search-ranking` |
| SPEC-0010-R46 | Where the query class is navigational or identifier and the leading exact filename hit has a confidence margin above `rerank.skip_margin`, the pipeline shall skip reranking for that query and record the skip; a skipped rerank shall leave the Refined ordering as the final ordering. | unit `confident_navigational_query_skips_rerank`; unit `skip_reason_is_recorded` | Implemented (WP-4.8) |
| SPEC-0010-R47 | The pipeline shall cache reranker scores per `(query hash, passage content hash, active reranker variant)` in a bounded LRU of `rerank.cache_capacity`, shall reuse a cached score instead of calling the model, and shall never persist or log the key material. | unit `rerank_cache_hit_avoids_inference` (counting fake reranker); unit `rerank_cache_evicts_at_capacity`; unit `rerank_cache_key_never_appears_in_logs` | Implemented (WP-4.8) |
| SPEC-0010-R48 | If the reranker is absent (including while lazily warming up on first search or after idle/memory-pressure eviction per ADR-0071), returns a typed error, exceeds the adaptive latency budget, or is cancelled, then the pipeline shall keep the previous ordering, emit a typed `Degraded` event naming the reranker stage and reason, and return a successful result. | unit `absent_reranker_keeps_refined_order`; unit `reranker_error_fails_open_with_typed_event`; unit `slow_reranker_is_abandoned_without_error` (fake clock/signal, no sleeps) | Implemented (WP-4.8) |
| SPEC-0010-R49 | When reranked scores arrive, the pipeline shall run the `Reaggregate` stage strictly over the reranked document prefix $R$ (computing `p_max` and `p_topk` exclusively from scored passages inside each multi-passage document, weighting cross-encoder `p_max` 10:1 over filename `title` while respecting disabled signals), stitch $R$ strictly above the unreranked tail $U$ via monotonic affine band mapping when both are non-empty, re-run diversity for the reranked emission, emit `document.score` when collapsing reranked hits to one per document, and let the reranked ordering replace the previous one without blocking it (ADR-0081). A unit without a passage (R71) belongs to neither group: it keeps the number of the place that it had in the previous list, and the documents fill the other places in their order, first $R$ and then $U$. It carries the score of the nearest document before it, else of the first document after it; in a list without a document, each keeps its own score. Here the place decides between equal scores, not the ID (ADR-0106). From step S4.10 of plan `2026-12-25-search-ranking` on (ADR-0110) with `score.enabled`, and from step S4.11 on always, R91 takes the place of this requirement: no signals are computed again, no band is mapped, and a file without text has no fixed place. | unit `reaggregation_uses_same_signals_and_weights`; unit `reranked_pass_reports_reaggregate_not_document` (stage-event assertion); integration `reranked_order_replaces_refined_order`; unit `reranked_negative_logits_never_sink_below_unreranked_tail`; unit `reranked_multi_passage_doc_ignores_unscored_sibling_rrf_in_reaggregate`; unit `reranked_hit_collapse_preserves_reaggregate_document_score_order`; unit `reranked_cross_language_hit_is_not_overruled_by_lexical_coverage_or_consensus`; property `reranked_prefix_strictly_outranks_unreranked_tail_property`; from S4.10: `the_reranker_adds_to_the_score`, `a_document_outside_the_reranked_ones_can_stay_above` (R91) | Implemented (WP-4.8, ADR-0081; units without a passage: ADR-0106, plan `2026-12-25-search-ranking`) |
| SPEC-0010-R50 | The pipeline shall never send a visual unit to the cross-encoder or any text scorer, and shall not rerank visual results; with a visual channel present, text and visual rankings remain separate inputs to fusion. | unit `visual_units_are_never_reranked` (fake visual ranking + fake reranker records inputs); inspection (ADR-0023 decision 1) | Open |
| | **Diversity and final limits (WP-4.9)** | | |
| SPEC-0010-R51 | Diversity shall select results with MMR `λ·rel(d) − (1−λ)·max sim(d, selected)` using `diversity.lambda` (initial 0.8), document vectors (mean of the document's passage vectors) when the active generation has them, and the configured fallback similarity `diversity.fallback_similarity` (`jaccard_shingles` — the default — or `none`, which skips the penalty) when it does not; `rel` shall be the min-max normalized document score over the current candidate list, with all-equal scores normalizing to 1.0. | unit `mmr_matches_reference_selection` (hand-computed 4-document fixture); unit `mmr_uses_vector_similarity_when_available`; unit `mmr_falls_back_without_vectors`; unit `mmr_none_fallback_skips_the_penalty` | Implemented (WP-4.9) |
| SPEC-0010-R52 | MMR shall never select a document whose normalized relevance is below `diversity.min_rel_ratio` times the best candidate's relevance; when the pool is exhausted, the list shall be shorter than the requested depth rather than padded, and the outcome shall report the shortfall. | unit `mmr_never_selects_below_relevance_floor`; unit `mmr_returns_short_list_instead_of_padding` | Implemented (WP-4.9) |
| SPEC-0010-R53 | The final result shall show at most `diversity.passages_per_document` (initial 3) passages per document, and a further passage shall be shown only when it covers a query aspect not already covered by the shown passages. The aspects are the concepts of R78 and the quoted phrases. | unit `per_document_passage_limit_is_enforced`; unit `additional_passage_requires_new_aspect` | Implemented (WP-4.9) |
| SPEC-0010-R54 | Diversity shall be deterministic for a fixed config and candidate list, and when diversity is disabled the final ordering shall equal the reranked (or Hybrid) ordering exactly. | property `mmr_is_deterministic`; property `disabled_diversity_preserves_previous_order` | Implemented (WP-4.9) |
| | **Events, errors, privacy, and configuration ownership (WP-4.1, WP-4.9)** | | |
| SPEC-0010-R55 | Each executed stage shall emit one typed stage event carrying the emission, the stage, the switch that produced it, items in, items out, and duration; no event, span, or error shall contain query text, a query hash, passage or document text, a title, a file name, a root or file path, or a data-directory path. | unit `stage_events_are_typed_and_complete`; unit `ranking_spans_and_errors_contain_no_sentinels` (capturing subscriber, sentinel corpus) | Open |
| SPEC-0010-R56 | The pipeline shall fail only through the typed `RankingError` variants of §4.4, shall have no free-text catch-all variant, shall never emit a NaN or infinite score, and shall not panic on malformed index data, a backend contract violation, or a malformed config. | unit `non_finite_backend_score_is_typed_error`; property `pipeline_never_panics_on_malformed_inputs` (arbitrary scores, empty rankings, missing digests, out-of-range ranks); inspection of the enum | Open |
| SPEC-0010-R57 | Every initial value in §4.2 shall name its owner in that table, and no default shall change without the owner's report and, where the change sets a rule or replaces ADR-0003/ADR-0027, an ADR that cites it. | inspection of §4.2 against the `config` defaults; review of any default change in a PR | Open |
| SPEC-0010-R58 | `seeky-engine` shall expose an evaluation-only method `search_ranked(&self, request, options) -> Result<RankedOutcome, EngineError>` that returns the `SearchOutcome` of `search_with` (SPEC-0002-R69) plus a `RankingDiagnostics` value carrying exactly the §4.3 fields (config version and hash, query class and stage budget, stage events, document signals, dedupe report, rerank outcome, shortfall, ranked hit IDs and scores); it shall never be a shell command, shall not change any v1 response, and shall contain no query text, title, file name, or path. From step S4.6 of plan `2026-12-25-search-ranking` on (ADR-0110), the diagnostics also carry the parts of R92; from step S4.11 on they carry no document signals. | integration `bench_reads_ablation_signals_through_search_ranked` (`seeky-bench` harness reads signals, dedupe, rerank, stages, shortfall); unit `search_ranked_is_not_a_shell_command` (inspection of the command list); unit `ranking_diagnostics_contain_no_content_or_paths` (sentinel corpus); from S4.6: `the_diagnostics_carry_the_parts_of_the_score` (R92) | Implemented (WP-4.1) |
| | **Strict Boolean and exact-phrase search (ADR-0055)** | | |
| SPEC-0010-R59 | The query analyzer shall parse explicit Boolean operators — uppercase infix `AND` and `OR`, unary `+term` (mandatory), unary `-term` and `-"phrase"` (excluded), `"phrase"` (exact contiguous phrase), and balanced parentheses `(...)` — into a deterministic `BooleanQuery` AST with precedence `phrase/+/- > AND > OR`, while leaving plain queries without these operators (including lowercase `and`/`or`) unconstrained so hybrid search is unchanged; malformed operator syntax shall stay literal text and never panic. | unit `boolean_parser_handles_and_or_plus_minus_and_phrases`; unit `lowercase_and_or_stay_plain_hybrid_queries`; property `boolean_parser_never_panics_on_arbitrary_utf8` | Implemented (ADR-0055) |
| SPEC-0010-R60 | When a query carries a `BooleanQuery` constraint, the analyzer shall produce a semantic query string (`semantic_text`) with Boolean keywords (`AND`, `OR`), parentheses, unary `+`, and all `-excluded` terms and phrases removed, so dense embedding and reranking never embed excluded concepts. | unit `semantic_text_strips_operators_and_excluded_terms` | Implemented (ADR-0055) |
| SPEC-0010-R61 | When a query carries a `BooleanQuery` constraint, the engine shall resolve the exact set of matching documents at document scope for terms (`AND`/`OR`/`+`/`-` using whole folded tokens) and contiguous passage scope for phrases (`"phrase"`), in the text or in a name as R75 says, intersected with any metadata filter (`ext:`, `in:`, dates), and shall push that `FileSet` down as `UnitFilter::Files` to every retriever (lexical, dense, filename) and enforce it as a post-filter invariant so zero documents missing a mandatory term or containing an excluded term can appear regardless of semantic similarity. From step S4.6 of plan `2026-12-25-search-ranking` on (ADR-0110), an excluded term is no concept and gives no evidence, and the list by meaning inside the set may be short (R86). | integration `strict_boolean_and_plus_have_zero_tolerance_against_dense`; integration `strict_boolean_or_and_exclusion_are_enforced_at_document_scope`; integration `strict_boolean_composes_with_ext_filter`; property `strict_boolean_never_surfaces_non_matching_documents`; from S4.5: `a_short_list_does_not_stretch_meaning` (R86) | Implemented (ADR-0055) |
| SPEC-0010-R62 | When a strict `BooleanQuery` matches at least one document and dense embeddings are available, semantic similarity and fusion shall still rank the surviving matching documents without introducing any non-matching document. From step S4.6 of plan `2026-12-25-search-ranking` on (ADR-0110) with `score.enabled`, the score of R85 orders the surviving documents in place of the fusion. | integration `strict_boolean_ranks_survivors_with_semantic_complement` | Implemented (ADR-0055) |
| | **Query-time high-DF pruning (ADR-0070)** | | |
| SPEC-0010-R63 | In a corpus of at least 1,000 passages, the lexical backend shall apply these rules to the words of a query, from the set of the lexical instance (SPEC-0006-R44): (a) a Portuguese or English function word (R81), which is always a whole word, leaves the full text when it is in at least 10% of the passages; (b) any other concept leaves it, with all its forms, when its word is in at least 50% of the passages; (c) a concept of two or three Latin letters whose start R82 searches becomes a whole word when the passages of each word that starts with it, added up, are at least 30% of the passages of the index and the word itself has at most half of that sum; when only such concepts are left, the last one keeps its start. A code (R83) and a phrase shall never leave and never be narrowed, and no rule shall act on a query with a code whose context is `required` (R70). When no concept would stay, nothing leaves and only (c) applies. The rules shall not depend on `k1` and `b`, and shall need no additional SQL on the search path. From step S4.6 of plan `2026-12-25-search-ranking` on (ADR-0110), a term that these rules leave out still counts as evidence in the candidates that have it (R84). | unit `function_word_list_is_sorted_folded_and_unique`; unit `function_words_common_in_the_corpus_leave_the_query`; unit `a_function_word_that_is_rare_in_the_corpus_stays`; unit `a_short_fragment_with_a_wide_prefix_becomes_a_whole_word`; unit `a_short_word_common_by_itself_stays_a_prefix`; unit `a_query_of_common_words_only_keeps_every_word`; unit `high_df_pruning_skips_common_or_terms_when_content_terms_remain`; unit `high_df_pruning_keeps_all_terms_when_every_term_is_high_df`; unit + property `high_df_pruning_never_alters_phrases_boolean_or_identifiers`; integration `high_df_cache_refreshes_on_corpus_growth_and_generation_switch`; microbenchmark `high_df_pruning_microbenchmark`; from S4.6: `a_word_left_out_of_the_full_text_still_counts` (R84) | Implemented (ADR-0070, ADR-0104, ADR-0109) |
| | **Single-pass work reuse and rerank scheduling (v0.6; plan `2026-12-06-performance-auto-storage-and-bench-hardening`)** | | |
| SPEC-0010-R64 | Within one progressive pass, the pipeline shall hydrate each unique passage id at most once: the passage context read for the `Instant` emission shall be carried into the `Hybrid`, `Refined`, and `Reranked` stages, only passage ids absent from it shall be read from the store, and the emitted hits, scores, snippet text, and ordering shall equal those of a pass that reads every id independently (R7, R8). | unit `progressive_pass_hydrates_each_passage_id_at_most_once` (counting store reader, which asserts the bound over every unique id and therefore covers the property); `ranking_is_deterministic_given_fixed_component_outcomes` stays green | Implemented |
| SPEC-0010-R65 | Within the `Instant` retrieval stage, the lexical and filename retrievers shall execute concurrently over pooled read snapshots, and the fused result shall be identical to a sequential run: the same fused order and R8 tie-breaks, the same per-retriever ranks and tags (R43), the same depth report, and the same stage counters; a typed error, a cancellation, or a depth truncation of one retriever shall leave the other retriever's output unchanged. | unit `instant_retrieval_runs_lexical_and_filename_in_parallel_and_preserves_order` (it compares the concurrent result against the sequential reference, which is the equality the property stated); `ties_are_broken_by_stable_ids` stays green | Implemented |
| SPEC-0010-R66 | Before the uncached reranker pairs of a request are sliced into micro-batches, the pipeline shall sort all of them by estimated token length, so that each micro-batch holds adjacent lengths; the emitted results shall be ordered by score and the R8 tie-break, never by batch order, and a pair served by the R47 cache shall neither be re-scored nor counted into the uncached set, so that R44's pair selection and R10's bounds are unchanged. | unit `reranker_sorts_all_uncached_pairs_by_length_before_micro_batching` (fake reranker recording batch composition); `pair_count_respects_max_and_floor` stays green | Implemented |
| SPEC-0010-R67 | The engine's rerank wiring shall maintain a rolling measured per-pair cost from the micro-batches it actually runs and use that estimate for the rerank budget decision of R10 and R48, so that the budget follows the measured cost of the current provider instead of a fixed constant; the estimate shall be reported in the stage event and the rerank outcome (§5.1, §5.5) and shall expose no query or passage text. | unit `engine_updates_rolling_rerank_per_pair_ms_estimate` (fake clock and fake reranker); unit `budget_below_one_batch_skips_rerank_instead_of_overrunning` (the measured per-pair cost drives the budget decision); `timing_decisions_are_reported_not_implicit` stays green | Implemented |
| SPEC-0010-R68 | In the `Reranked` stage, the pipeline shall reuse the `Refined` snippet of every hit whose passage is unchanged and build a snippet only for a hit whose passage or offsets changed; the `Reranked` payload's snippet text and highlight ranges shall equal what a full rebuild would produce (SPEC-0011), and no hit shall carry two snippets. | inspection: `Reranked` rebuilds only changed hits; `snippet_details_align_one_to_one_with_hits` and `highlight_ranges_are_valid_into_the_hit_snippet` stay green | Implemented |
| SPEC-0010-R69 | Hidden document context (`files.doc_context`, ADR-0077, ADR-0081) indexed on passage 0 shall boost lexical, hybrid, and cross-encoder reranked retrieval of matching documents (prepended to passage 0 for the cross-encoder so `token_budget` truncation never strips it) while never appearing in returned extractive snippets or highlight text (`SPEC-0011`). | integration `doc_context_boosts_retrieval_without_leaking_into_snippets`; unit `reranker_receives_doc_context_without_leaking_into_snippets`; unit `reranker_prepends_doc_context_before_truncation_budget` | Implemented (WP-4.8, ADR-0081) |
| SPEC-0010-R70 | When the query is identifier-bearing (R15) and carries context words, the lexical clause shall follow the configured `IdentifierContext` mode: `required` (`(context) AND (identifier)`, a knob for variants since ADR-0105), `dropped` (only the identifier group or groups are required), or `scored` (`(identifier) AND (context OR identifier)`, so context words add BM25 mass but never exclude a document that contains the identifier). A passage has the identifier when it has one of the forms that R83 gives it (`E-3123`: `e 3123` in a row, or `e3123`), not when its parts stand anywhere in it (ADR-0109). In `scored`, the rules of R63 act on the context words. The default mode is `scored` (ADR-0083). From step S4.6 of plan `2026-12-25-search-ranking` on (ADR-0110) with `score.enabled`, the lexical clause requires no identifier: a code is a concept of the plain expression, and R88 puts the files that have it first; the three modes change nothing then. From step S4.11 on, `query.identifier_context` and the modes end, and their tests leave with the code. | unit `identifier_query_with_unmatched_context_word_keeps_exact_identifier_match`; unit `required_identifier_context_needs_every_part`; unit `short_identifier_segments_form_an_fts5_phrase`; integration `dropped_identifier_context_keeps_recall_for_foreign_label`; integration `scored_identifier_context_keeps_recall_and_ranks_context_bearing_document_first`; integration `single_letter_identifier_phrase_matches_only_the_adjacent_code`; from S4.6: `files_with_the_code_come_first` (R88) | Implemented (v0.7, ADR-0083) |
| | **Every file can be found (v0.14, [ADR-0106](../adr/0106-every-file-can-be-found.md))** | | |
| SPEC-0010-R71 | A file of the index without passages that the filename retriever returns shall go through every stage as a unit of its own (`UnitRef::File`): filters, fusion, the document layer, limits, and diversity, with the rank of its name as its only evidence. When its name holds a word of the query, and its name and folders together hold every word (SPEC-0006-R72), that rank shall count in the fusion a second time, with the highest weight among the other lists of the pass (§5.3); else it counts in the list of names only. It shall have no snippet and no highlight, shall never be sent to the reranker, take one of its places, or count in its report, nor be joined with another file, and shall keep its place while the reranked documents are ordered (R49). No stage shall drop a unit because it has no passage, no text, or no vector. From step S4.6 of plan `2026-12-25-search-ranking` on (ADR-0110) with `score.enabled`, and from step S4.11 on always: the name counts through R84 and R85, no rank counts twice, the score of the file is its text part (R86), and from step S4.10 on it keeps that score among reranked documents (R91). It is still never sent to the reranker. | integration `a_file_without_text_is_found_by_its_name`; unit `a_file_without_text_is_never_sent_to_the_reranker`; unit `a_file_without_text_keeps_its_place_among_reranked_documents`; unit `a_name_with_every_word_is_not_behind_the_candidates_of_the_meaning`; unit `a_name_with_some_of_the_words_counts_as_a_name`; unit `the_folder_alone_does_not_make_a_name_count_twice`; from S4.5: `a_file_without_a_vector_is_worth_its_text` (R86) | Implemented (ADR-0106, plan `2026-12-25-search-ranking`) |
| SPEC-0010-R72 | The analyzer shall take, beside `now`, the offset of the caller from UTC in minutes, and shall begin days, weeks, months, and years at midnight of that offset; without an offset they begin at midnight UTC. One offset holds for the whole query, so a bound on the other side of a change to summer time may be one hour off. The analyzer shall read neither a clock nor a time zone. | unit `today_is_the_local_day_late_in_the_evening`; property `date_resolution_depends_only_on_now_and_offset` | Implemented (ADR-0106, plan `2026-12-25-search-ranking`) |
| SPEC-0010-R73 | `after:D` shall keep the files modified from the start of D on, `before:D` those modified before the start of D, `date:D` those modified within D, and `date:D1..D2` those modified from the start of D1 to the end of D2. D is a day (`YYYY-MM-DD`), a month (`YYYY-MM`), or a year (`YYYY`). `D1..D2` without a word is the same filter when both ends are days or months. A date without one of these words is text. A value that cannot be read, a day that does not exist, and a range that ends before it starts stay text, and so do all dates of a query, the words of §5.2 among them, when no moment fulfills all of them. | unit `a_bare_date_is_text`; unit `after_and_before_filter_by_date`; unit `a_date_range_includes_its_last_day`; unit `an_unreadable_date_value_stays_text`; unit `dates_that_exclude_each_other_stay_text` | Implemented (ADR-0106, plan `2026-12-25-search-ranking`) |
| SPEC-0010-R74 | `in:F` shall keep the files below every folder with the name F, at any depth below any root, and all files of a root whose last component has that name. Names shall compare as whole path components after the fold of SPEC-0006-R45. `in:F/G`, with `/` or `\`, shall ask for a folder G directly inside a folder F. The analyzer shall ask its caller whether such a folder exists, as it asks for the extensions of the index; when none exists, the words stay text. | unit `in_takes_the_name_of_a_folder_under_any_root`; unit `in_ignores_case_and_accents`; unit `in_with_the_name_of_a_registered_folder`; unit `in_with_an_unknown_folder_stays_text` | Implemented (ADR-0106, plan `2026-12-25-search-ranking`) |
| SPEC-0010-R75 | For quotes, `+`, `-`, `AND`, and `OR`, a document has a word when its text has it, or when its file name (the extension is a word of it) or the name of one of its folders below the root has it, as a whole folded token; it has a phrase when one passage has it, or its file name, or the name of one of these folders. The path of the root shall never count. A file without text is matched by its names alone. So `-w` leaves out a file with `w` in its name. | integration `a_minus_word_in_the_name_excludes_the_file`; integration `a_plus_word_in_the_name_keeps_the_file`; integration `a_phrase_in_a_name_matches`; integration `a_word_of_the_root_path_never_matches` | Implemented (ADR-0106, plan `2026-12-25-search-ranking`) |
| SPEC-0010-R76 | In every emission after `Instant`, the documents with one identity (SPEC-0006-R71) shall be one result, joined before passages are compared. Its evidence is that of all its members, where equal passages count once. The member shown shall be the one whose name has the highest score for the query, then the newest, then the one with the better path (R28), then the one with the lower document ID, chosen among all files with that identity that the request may return, with its filters and the exact set of R61, also those that no candidate list held. The passage shown shall be the one with the same ordinal and the same content hash in that member; where it has none, the member that was retrieved is shown. The result shall carry the number of its other members and up to 20 of them. Passages of different documents shall never be joined, nor files without an identity. From step S4.9 of plan `2026-12-25-search-ranking` on (ADR-0110) with `score.enabled`, the `Instant` emission joins copies too (R90), and each candidate of a group takes the name and folder evidence of the member that is shown (R84). From step S4.7 on, the last key of the choice is the full path in byte order in place of the document ID (R89). | integration `the_newest_copy_is_shown`; integration `the_copy_whose_name_was_searched_is_shown`; integration `a_copy_outside_the_filter_is_neither_shown_nor_counted`; integration `two_documents_with_one_equal_page_are_two_results`; property `a_shown_copy_has_the_passage_that_was_found`; from S4.9: `the_quick_list_shows_a_document_once` (R90) | Implemented (ADR-0106, plan `2026-12-25-search-ranking`) |
| SPEC-0010-R77 | When the full text, the names, or the vectors are unavailable in the snapshot, or give a store or index error during a search, the pipeline shall rank with the others, shall report `Degraded` with `NoLexical`, `NoNames`, or `NoVectors` in that emission, and shall log the typed cause without query or content. A retriever that is switched off, has no model, or has a depth of zero is not enabled, and is not reported. The search shall fail only when no enabled retriever can answer. A query that needs the exact set of R61 while the full text is unavailable shall return an empty list with `NoLexical`, never one that was not checked. | integration `a_search_answers_without_the_vector_index`; integration `a_search_answers_without_the_full_text_index`; integration `a_search_answers_without_the_names`; integration `an_exact_search_without_the_full_text_is_empty_and_says_why` | Implemented (ADR-0106, plan `2026-12-25-search-ranking`) |
| SPEC-0010-R78 | (ADR-0109) The analyzer shall give, for a query, one list of at most 64 concepts, the first 64 in the order of the query, and beside it the function words of R81. A concept is one word of the person: the word as typed, its folded forms (first the word itself; a form is one token, or several tokens in a row), whether it is a word or a code, and whether its start may be searched (R82). A word that is typed again, or that is the singular or plural (R79) of one before it, shall be the same concept; a joined spelling (R80) that two concepts share shall not make them one. The words of a quoted phrase, its function words included, and the terms of a strict query (R59) shall be concepts with no form but themselves. The full text, the names, the class of the query, the term coverage of §5.4, the snippet with its highlights, and the words to mark in the previews (SPEC-0002-R76) shall be made from this list, and no other code shall split a query into words; the dense retrievers and the reranker keep the text of R13. | unit `a_word_and_its_plural_are_one_concept`; unit `pieces_of_one_word_stay_apart`; property `reading_never_panics_and_forms_are_folded`; integration `search_snippet_and_preview_agree_on_every_form`; integration `an_extension_word_is_evidence_for_files_of_that_type`; inspection: no word splitter reads the text of a query outside `seeky-search/src/query` | Implemented (ADR-0109, plan `2026-12-25-search-ranking`) |
| SPEC-0010-R79 | (ADR-0109) A concept of a word of at least three Latin letters shall have as forms its singular and its plural by one table of Portuguese and English endings and exceptions in `seeky-core`, and, for a word that ends in `-l`, the Spanish plural in `-les`. The table shall read the accents of the word as typed; the forms are folded. A form shall match only a word that is equal to it. The words of a quote and of a strict query (R59, R61) shall have no other form. | unit `the_plural_table_of_the_plan_holds_both_ways` (the pairs of section 8 of the evidence of the plan, with and without accents); unit `words_that_only_look_alike_stay_apart`; unit `no_form_is_a_prefix_match`; integration `quotes_stay_exact` | Implemented (ADR-0109, plan `2026-12-25-search-ranking`) |
| SPEC-0010-R80 | (ADR-0109) A word shall be split into pieces where a small letter meets a capital one, between letters and digits, and at one `-`, `_`, or `.` between them. Each piece of two or more characters shall be a concept, with these forms besides its own: the run of letters and digits that it stands in (`notafiscal123`), and the word joined over its separators when it has a letter (`covid-19`: `covid19`). A word of exactly two pieces of which one is a single character, or of single characters only, shall stay one concept, with the pieces in a row and the joined word as forms (`mp3`, `a4`, `utf-8`, `e-mail`), before R81 looks for function words. An ISO date shall be one concept, in a row and joined. `1º`, `1ª`, and `1°` shall also have the form with `o` or `a`. Any other single character shall be a concept, unless it is a function word or a letter beside an apostrophe. | unit `glued_names_split_at_case_and_digits`; integration `a_glued_word_still_finds_itself_in_the_text`; unit `joined_and_separate_spellings_are_one_word`; unit `a_single_character_that_stands_alone_counts`; unit `an_ordinal_has_both_spellings` | Implemented (ADR-0109, plan `2026-12-25-search-ranking`) |
| SPEC-0010-R81 | (ADR-0109) A word of the list of Portuguese and English function words in `seeky-core` shall be no concept, and shall count for nothing in names, class, snippet, and highlight, also while it is typed; the full text shall still search it as a whole word, within R63. A query of function words only shall keep all of them as concepts. A function word that is typed in capitals shall be a concept, except a single letter at the beginning of the query, and except in a query of which every letter is a capital and a word has more than four letters; R63 shall treat it by its folded text. | unit `function_words_are_never_a_concept`; unit `a_query_of_function_words_only_keeps_them`; unit `an_acronym_in_capitals_is_a_word`; unit `capitals_of_a_whole_sentence_do_not_count` | Implemented (ADR-0109, plan `2026-12-25-search-ranking`) |
| SPEC-0010-R82 | (ADR-0109) The start of a word shall be searched only for (a) the last word of a request that says `typing` (SPEC-0002-R75), when it has two or more characters, (b) a word that the index does not have, and (c) a word of which the index has no other form. The full text (SPEC-0006-R74) and the names shall each decide (b) and (c) by their own words. A number, a single character, a function word, a word of a strict query, and a form other than the word itself shall never match the start of a word; a code shall only in case (a), at the end of each of its forms. | integration `half_a_word_still_finds_after_enter`; integration `a_word_without_forms_keeps_its_prefix_search`; integration `the_word_being_typed_is_searched_by_its_start` | Implemented (ADR-0109, plan `2026-12-25-search-ranking`) |
| SPEC-0010-R83 | (ADR-0109) A code shall be a token of 4 to 32 ASCII letters, digits, `-`, and `_` that has a letter and at least three digits, in which no small letter stands before a capital one; the digits of a year (a run of exactly four, from 1900 to 2099) and of an ISO date do not count. A UUID, a hash, a version, an e-mail address, and a path, with `/` or `\`, whose last component has an extension of the index are codes too. The forms of a code shall be its tokens in a row, cut only at separators, as the index cuts them; the joined spelling, when it has only letters, digits, `-`, and `_`; and its pieces in a row, cut also between letters and digits. In names, the form of a path shall match in the whole path below the root with the extension, and every other form in one name. Every other mixture of letters, digits, and signs shall be read as words (R80). | unit `a_code_needs_three_digits`; unit `a_code_in_lower_case_is_a_code`; unit `a_year_glued_to_a_word_is_not_a_code`; unit `a_date_joined_to_a_word_is_not_a_code`; unit `a_glued_name_is_not_a_code`; integration `a_code_is_found_in_every_spelling` (with a UUID, a version, an e-mail address, and a path) | Implemented (ADR-0109, plan `2026-12-25-search-ranking`) |
| | **One score (v0.17, [ADR-0110](../adr/0110-one-relevance-score.md))** | | |
| SPEC-0010-R84 | (ADR-0110) For each candidate and each concept of R78 the pipeline shall have the four counts of §5.9 (the passage, the words of the file name, the folders below the registered folder, and all passages of the file), with their lengths and averages. R78 and R81 alone say what a concept is; an excluded term is none. Each candidate of one source shall get the counts of all sources. A term that R63 left out of the search shall be counted in the text of the candidate by the matcher of the highlights (SPEC-0011), and has no count of the whole file. The pipeline shall not read an index once per candidate. | integration `each_source_gets_the_evidence_of_the_others`; integration `a_word_left_out_of_the_full_text_still_counts` | Implemented (ADR-0110, plan `2026-12-25-search-ranking`) |
| SPEC-0010-R85 | (ADR-0110) The score of a candidate shall be the one of §5.9, computed by one pure function in `f64` from the counts of R84 and the cosines, with the values of `score.*` and `length.bm25_b`. Its sums shall add in the byte order of the first form of each concept, so that for a request that does not say `typing` the order of the words changes no bit of the text part. The score shall lie in [0, 1]. More places of a word, with all lengths and weights unchanged, shall never lower the text part. Of two passages of the average length with counts in the passage only and words of one weight, the one with one more of the words shall have a higher text part than any repetition of the others, for up to four words. | unit `the_score_matches_the_reference_formula`; property `one_more_word_beats_repetition_up_to_four_words`; property `more_evidence_never_lowers_a_text_score`; property `the_score_does_not_depend_on_the_order_of_words`; property `the_score_stays_between_zero_and_one` | Implemented (ADR-0110, plan `2026-12-25-search-ranking`) |
| SPEC-0010-R86 | (ADR-0110, ADR-0115) The cases without a value shall follow the table of §5.9: a candidate without a vector, one outside the list by meaning, a query whose words no candidate has, a search without a list by meaning, a short list by meaning, a model without a usual difference, and an index that is not available. The usual difference is an optional field of the model manifest (P8), which changes no `revision`, so that no vector is made again; the engine shall hold no constant of a model. | unit `a_file_without_a_vector_is_worth_its_text`; unit `a_word_that_no_file_has_counts_as_missing`; unit `a_stray_word_of_a_long_document_does_not_move_the_balance`; unit `a_short_list_does_not_stretch_meaning`; unit `a_model_without_the_usual_difference_scales_by_the_list`; integration `without_vectors_the_order_is_the_text_order`, `the_usual_difference_of_the_model_scales_the_meaning` | Implemented (ADR-0110, plan `2026-12-25-search-ranking`) |
| SPEC-0010-R87 | (ADR-0110) With `score.enabled`, and from step S4.11 on always, every query of every class shall take the best `candidate.lexical` passages by text, `candidate.dense` by meaning, and `candidate.filename` names, shall give each the score of R85 without a fusion, and shall rank a document, and a group of copies (R76), by the highest score of its candidates, after the factor of R32. A quoted phrase (R14) chooses the passage that is shown and not the place of its document. Its other passages add nothing; `document.passages_per_document` of them are kept for the snippet and the preview. The class shall decide only the stage budget and whether the reranker may run. With the switch off, the order shall be the one of before. | integration `a_document_is_worth_its_best_candidate`; integration `one_more_function_word_changes_nothing` (the same candidates and cosines); integration `the_class_changes_no_order`; integration `the_switch_off_keeps_the_order_of_today` | Implemented (ADR-0110, plan `2026-12-25-search-ranking`) |
| SPEC-0010-R88 | (ADR-0110) When the query has a code (R83), the results shall be ordered first by the number of the codes of the query that the file has, most first, then by the score, then by R89. A file has a code when a passage of it (also one that is no candidate), its name, or a folder of it has one of the forms (R63 leaves out no code). Diversity (R51) shall reorder only files with the same number of codes, and drop none that has one. A code that no candidate file has changes nothing. The cut of the passages by text and of the names shall take those with more codes first. | integration `files_with_the_code_come_first`; integration `a_code_that_no_file_has_changes_nothing`; integration `the_cut_keeps_the_passages_that_have_the_code` | Implemented (ADR-0110, plan `2026-12-25-search-ranking`) |
| SPEC-0010-R89 | (ADR-0110) Scores shall be compared as computed, never rounded. Equal scores shall be ordered by: the newer modification time of the file first; then the better path (fewest relative-path components, then shortest relative path in bytes, then byte-wise ascending relative path); then the full path, byte-wise ascending; then, inside one file, the start, the end, and the ordinal of the passage. No hash and no identifier of the database shall decide the order of documents or results. | unit `ties_prefer_the_newer_file`; unit `ties_then_prefer_the_better_path`; property `the_order_does_not_change_when_ids_change` | Implemented (ADR-0110, plan `2026-12-25-search-ranking`) |
| SPEC-0010-R90 | (ADR-0110) With `score.enabled`, the `Instant` emission shall order the candidates by text and by name by their score without meaning (the text part), shall apply R88 and R89, shall join copies as R76 does, and shall stay within S1. | integration `the_quick_list_shows_a_document_once`; integration `the_quick_list_is_ordered_by_the_text_part`; gate S1 (§6.2) | Implemented (ADR-0110, plan `2026-12-25-search-ranking`) |
| SPEC-0010-R91 | (ADR-0110) With `score.enabled`, the reranked emission shall set the score of each document that the reranker read to `score + rerank.weight · r`, where `r` is the highest probability of its read passages: the output of a manifest with `output_activation` `sigmoid`, or `1 / (1 + e^−z)` of the logit `z` of a manifest with `none`, times the factor of R36. Every other result keeps its score and may stay above a read one. R88 and R89 still hold, and a file without text is not read. A skip or a failure keeps the previous order (R48). | unit `the_reranker_adds_to_the_score`; unit `a_logit_becomes_a_probability`; unit `a_document_outside_the_reranked_ones_can_stay_above`; integration `after_the_reranker_codes_come_first_then_the_score_then_the_ties`, `a_skipped_or_failed_reranker_leaves_the_list_bit_for_bit` | Implemented (ADR-0110, plan `2026-12-25-search-ranking`) |
| SPEC-0010-R92 | (ADR-0110) The evaluation diagnostics of §4.3 shall carry, for each emission that used the score of R85, `cover`, the share `a`, the highest and the lowest cosine of the list by meaning (absent without a list), the usual difference that was used (absent without one), and for each result its text part, its meaning part, and its number of codes. No rule shall hide a result, change an order, or call a list weak by a threshold on these values until a later requirement sets one from a measurement. `cover = 0` means that no candidate has a word of the query. A field of the diagnostics holds no content (R55). | integration `the_diagnostics_carry_the_parts_of_the_score` | Implemented (ADR-0110, plan `2026-12-25-search-ranking`) |
| SPEC-0010-R93 | (ADR-0110) `RankingConfig` shall get the section `score` of §4.2, and with step S4.10 `rerank.weight`, with `version` 3. Until step S4.11 `score.enabled` shall be false by default and only tools turn it on. From step S4.11 on the score of R85 shall be the only order, and `score.enabled` and the fields that §4.2 lists as removed shall end. A tool that reads a configuration shall refuse a document of version 2 by its version and a removed knob by its name. An application settings file holds no `RankingConfig`, so an old one shall load as before. | unit `an_old_ranking_config_is_refused_by_name` (`seeky-bench`); `every_ranking_knob_is_threaded_from_config` | Open (v0.17): step S4.6 of plan `2026-12-25-search-ranking` added the section `score`, version 3, and the refusal of version 2, and step S4.10 `rerank.weight`; step S4.11 is still open |

## 4. Interfaces

### 4.1 Modules (in `seeky-search`)

The PoC `search.rs` becomes these modules, in the architecture §11 layout. No
module reads SQLite, the filesystem, or a model; retrieval goes through the
SPEC-0006 traits on a `ReadSnapshot` taken for the pass.

```text
query/      normalize.rs  classify.rs  filters.rs  route.rs  mod.rs
retrieve/   filename.rs   lexical.rs   dense.rs    mod.rs
fuse.rs
document/   group.rs      aggregate.rs  dedupe.rs   length.rs  mod.rs
rerank.rs
diversity.rs
pipeline.rs
config.rs        // impl blocks for the seeky-core config types only
outcome.rs       // RankingOutcome; builds RankingDiagnostics (seeky-core)
```

`pipeline.rs` is the only place that knows the stage order; every other module
exposes one entry point with explicit inputs and returns the output type of §4.3.
`query/` and `fuse.rs` are hardware-free and allocation-bounded; the modules never
read the clock except to stamp durations in events.

### 4.2 `RankingConfig` (in `seeky-core`; consumed by `seeky-search` and `seeky-engine`)

One struct, one version, canonical JSON, hashed into the run (R3, R4).
`seeky-core` owns the data-only type and its validation; `seeky-search` holds
only the `impl` blocks that compute with it. `seeky-core` cannot depend on
`seeky-search` (SPEC-0001 §4.4), so no re-export exists in either direction.

```rust
// seeky-core: plain data, serde only
pub struct RankingConfig {
    pub version: u32,                    // 1 at this spec version
    pub candidate: RankingCandidateDepths, // filename, lexical, dense, visual; 0 = disabled
    pub fusion: FusionConfig,            // kind, k, weights, per-class weights
    pub document: DocumentConfig,        // enabled, passages_per_document, k for p_topk, signal weights
    pub dedupe: DedupeConfig,            // enabled, simhash threshold, size ratio, passage cosine,
                                         // boilerplate df/factor
    pub length: LengthConfig,            // bm25 k1/b, dense min tokens (Option), buckets, prior
                                         // reference/gamma
    pub rerank: RerankConfig,            // enabled, documents, passages_per_document, token_budget,
                                         // max_pairs, micro_batch, skip_margin, cache_capacity,
                                         // latency_budget_ms
    pub diversity: DiversityConfig,      // enabled, lambda, min_rel_ratio, passages_per_document,
                                         // fallback_similarity
    pub snippets: SnippetConfig,         // enabled; SPEC-0011 v0.2 adds the rest at WP-4.10
    pub query: QueryConfig,              // filters enabled, date locales (pt, en), class rules
    pub score: ScoreConfig,              // from step S4.6 (ADR-0110): the values of R85 (R93)
}

pub struct RankingCandidateDepths {      // distinct from SPEC-0002 CandidateDepths (three fields)
    pub filename: usize,                 // 0 = disabled
    pub lexical: usize,                  // 0 = disabled
    pub dense: usize,                    // 0 = disabled
    pub visual: usize,                   // 0 = no visual pack (the default); SPEC-0016 owns the value
}
```

| Field | Initial value | As built (v1) | Owner |
|---|---|---|---|
| `candidate.filename` | 40 | 40 | WP-4.7 / WP-2.8 report |
| `candidate.lexical` | 200 (architecture §4) | 80 | WP-4.7 report |
| `candidate.dense` | 200 (architecture §4) | 80 | WP-4.9/WP-4.7 report; ANN in WP-8.1 |
| `candidate.visual` | 0 (pack off) | not deployed | SPEC-0016 / Phase 10 |
| `fusion.kind` | `rrf` (ADR-0003) | `rrf` | WP-4.7 report + ADR |
| `fusion.k` | 60 | 60 | WP-4.7 report + ADR |
| `fusion.weights` | all 1.0 | all 1.0 | WP-4.7 report |
| `document.enabled` | true | false (no document layer) | WP-4.4 report |
| `document.passages_per_document` | 8 | — | WP-4.4 report |
| `document.topk_k` | 3 | — | WP-4.4 report |
| `document.weights` | `p_max 1.0, p_topk 1.0, coverage 1.0, title 1.0, consensus 1.0, length 0.0` (provisional; the length term is **off** until WP-4.6) | — | WP-4.4 report; `length` weight WP-4.6 |
| `dedupe.enabled` | true | false | WP-4.5 report (gate Q4) |
| `dedupe.simhash_hamming_threshold` | unset → exact-hash collapse only | — | WP-4.5 report |
| `dedupe.max_size_ratio` | 1.5 (guard against merging differently sized files) | — | WP-4.5 report |
| `dedupe.passage_cosine_threshold` | unset → rule off until tuned | — | WP-4.5 report, per embedder |
| `dedupe.boilerplate_df_threshold` | 8 | — | WP-4.5 report |
| `dedupe.boilerplate_factor` | 0.5 | — | WP-4.5 report |
| `length.bm25_k1` / `bm25_b` | 1.2 / 0.75 | backend default | WP-4.6 report, per analyzer |
| `length.dense_min_tokens` | unset → dense calibration **off** | — | WP-4.6 report |
| `length.buckets` | `32, 64, 128, 256, 512, 1024, 2048` tokens, factor 1.0 each (neutral) | — | WP-4.6 report |
| `length.reference_tokens` / `prior_gamma` | 1000 / 0.1 (inert while the weight is 0) | — | WP-4.6 report |
| `rerank.enabled` | true when a reranker is provisioned (ADR-0027) | false | WP-4.8 report (gate Q6) |
| `rerank.documents` | 30 | — | WP-4.8 report (S6 cap, floor 10 pairs) |
| `rerank.passages_per_document` | 2 | — | WP-4.8 report |
| `rerank.token_budget` | 512 (ADR-0081; initially 192) | — | WP-4.8 / ADR-0081 report |
| `rerank.max_pairs` | 60 (30 × 2) | — | WP-4.8 report |
| `rerank.micro_batch` | 4 | — | SPEC-0005 R13 default |
| `rerank.skip_margin` | unset → never skip until tuned | — | WP-4.8 report |
| `rerank.cache_capacity` | 1024 | — | WP-1.6 report (S6) |
| `rerank.latency_budget_ms` | S6 remainder, computed at runtime | — | WP-4.8 report |
| `score.enabled` | false until step S4.11, then removed | — | ADR-0110, step S4.6 |
| `score.saturation` | 0.3 (finite, above 0) | — | ADR-0110; step S4.8 report |
| `score.name_weight` / `folder_weight` / `document_weight` | 40 / 3 / 0.1 (finite, 0 or more) | — | ADR-0110; step S4.8 report |
| `score.text_power` | 2 (finite, above 0) | — | ADR-0110; step S4.8 report |
| `score.meaning_height` | 0.5 (in [0, 1]) | — | ADR-0110; step S4.8 report |
| `score.share_min` / `share_slope` / `share_max` | 0.1 / 3 / 0.8 (`share_min` and `share_max` in [0, 1], `share_min` not above `share_max`; slope 0 or more) | — | ADR-0110; step S4.8 report |
| `score.cover_saturation` | 1.2 (finite, above 0) | — | ADR-0110 |
| `rerank.weight` | the value of the fit of step S4.8, from 0.1, 0.2, 0.35, 0.5 (in [0, 1]) | — | ADR-0110; step S4.8 report |
| `diversity.enabled` | false (ADR-0051; Q1 report) | false | WP-4.9 report (gate Q7), ADR-0051 |
| `diversity.lambda` | 0.8 | — | WP-4.9 report |
| `diversity.min_rel_ratio` | 0.25 (provisional; see §7 Q4) | — | WP-4.9 report |
| `diversity.passages_per_document` | 3 | — | WP-4.9 report |
| `diversity.fallback_similarity` | `jaccard_shingles` | — | WP-4.9 report |
| `snippets.enabled` | true | true | SPEC-0011 / WP-4.10 |
| `query.date_locales` | `["pt", "en"]` | — | this spec; a new locale needs a spec change |

Notes:

- ADR-0110, step S4.6 of plan `2026-12-25-search-ranking`: `version` becomes 3 with the first step of Wave 4 that changes
  the shape, and stays 3 for the whole wave (one number for the wave: no release holds a shape in between). From step S4.11 these fields are removed: `score.enabled`, all of `fusion`,
  `document.enabled`, `document.topk_k`, `document.weights`, `document.absolute_title_signal`,
  `document.order_non_reranked_by_document_score`, `length.reference_tokens`, `length.prior_gamma`,
  `query.identifier_context`, and `query.class_rules.conceptual_min_terms`. `document.passages_per_document`, `candidate.*`,
  `length.bm25_k1`, `length.bm25_b`, `length.buckets`, and `filename_scoring` stay.
- *As built (v1)* is history: the values of the first search, which
  [ADR-0105](../adr/0105-a-measurement-names-what-it-measured-and-expires.md) removed.
- **Not in `RankingConfig`:** the lexical analyzer, tokenizer and stemmer
  (ADR-0030), the filename backend structure (ADR-0031), the vector index and
  quantization (WP-2.9), model identity, chunker, and embedding recipe. Those are
  generation and build-key inputs (SPEC-0006 §4.3) and are hashed through the
  store/config snapshot, not duplicated here.
- `candidate.lexical`/`dense` are 200, as in the architecture. The first search
  read 80 (§7 Q1).
- A depth of `0` means "disabled" (R3) and matches the SPEC-0002
  `CandidateDepths` convention; a pack that is not deployed is
  `candidate.visual = 0`, not a missing field.
- A field marked "unset" is a typed absence, not a zero: the rule is off and the
  stage reports `disabled`. `length.dense_min_tokens` and the `length` weight are
  off by default (R38), which is why R35/R37 are conditional.
- `version` changes only when the JSON shape changes (a field added, removed, or
  retyped); a value change never bumps it. **SPEC-0011 v0.2 adds the remaining
  `snippets.*` fields at WP-4.10, which is a shape change: it bumps
  `RankingConfig.version` to 2 and must not be mixed with a value-only change.**
  The SPEC-0002 snapshot `schema_version` bump that will accompany the keys is
  SPEC-0002 v2's (§7 Q3).
- `query.date_locales` and `snippets.engine` are observable through the config
  echo and hash in `RankingDiagnostics` plus the parsed filter / snippet strategy;
  R2's test requires each knob to be observable that way or listed as inert.

### 4.3 Types (in `seeky-core`, re-exported by `seeky-search` for internal use)

```rust
pub struct QueryAnalysis {
    pub normalized: String,          // NFC, original case, filter tokens removed
    pub semantic_text: String,       // the text of R13, without operators and excluded terms
    pub concepts: Vec<Concept>,      // the words with their forms (R78)
    pub function_words: Vec<String>, // the function words beside them (R81)
    pub phrases: Vec<String>,        // exact-phrase constraints, NFC, original case
    pub filename_like: bool,
    pub filters: Option<InlineFilter>,             // what the query filters by
    pub filter_syntax: Vec<FilterFragment>,        // what was removed, for diagnostics
    pub class: QueryClass,                          // Navigational | Identifier | Conceptual | Mixed
    pub stage_budget: StageBudget,
}

pub struct FilterFragment { pub kind: FilterKind, pub text_span: (u32, u32) }

/// The typed filters of one query; all of them must hold (§5.2).
pub struct InlineFilter {
    pub extensions: Vec<String>,
    pub folders: Vec<Vec<String>>,                  // each: folded names, one inside the other (R74)
    pub modified_after_ns: Option<i64>, pub modified_before_ns: Option<i64>,
}

pub enum QueryClass { Navigational, Identifier, Conceptual, Mixed }

pub struct StageBudget { pub max_stage: MaxStage, pub rerank_allowed: bool }
pub enum MaxStage { Instant, Hybrid, Refined }

pub struct DocumentSignals {
    pub p_max: f32, pub p_topk: f32, pub coverage: f32,
    pub title: f32, pub consensus: f32, pub length_prior: f32,
}

pub struct DedupeReport {
    pub exact_collapsed: usize, pub near_collapsed: usize,
    pub passage_collapsed: usize, pub boilerplate_down_weighted: usize,
    pub missing_digest: usize, pub passage_vector_unavailable: usize,
}

pub struct RankedHit {
    pub doc_id: DocId, pub passage_id: PassageId,
    pub score: f32,
    pub ranks: Vec<RetrieverRank>,        // per-retriever rank and tag, R43
}

pub struct RetrieverRank { pub kind: RetrieverKind, pub rank: u32 }

pub enum RerankOutcome {
    Disabled,
    Skipped { reason: SkipReason },
    Applied { pairs: usize, reduced_by_budget: usize, degraded: Option<DegradeReason> },
}
pub enum SkipReason { QueryClass, ConfidentFilename, NoPairs, NoModel, Budget }

/// Returned only by Engine::search_ranked (evaluation only, never a shell command).
pub struct RankedOutcome {
    pub outcome: SearchOutcome,          // SPEC-0002 §9.4.2, unchanged shape
    pub ranking: RankingDiagnostics,
}

/// Everything the ablation reports need; no content, titles, names, or paths.
pub struct RankingDiagnostics {
    pub config_version: u32,
    pub config_hash: String,
    pub query_class: QueryClass,
    pub stage_budget: StageBudget,
    pub stages: Vec<StageEvent>,
    pub signals: Vec<(DocId, DocumentSignals)>,
    pub dedupe: Option<DedupeReport>,
    pub rerank: RerankOutcome,
    pub shortfall: Option<usize>,
    pub hits: Vec<RankedHit>,
}
```

From step S4.6 of plan `2026-12-25-search-ranking` on (ADR-0110), `RankingDiagnostics` also has the parts of R92, and
from step S4.11 on it has no `signals`, and `DocumentSignals` ends.

`RankingOutcome` (in `seeky-search`) keeps the internal view — it also carries
`QueryAnalysis`, the document list, and duplicate clusters — and is the input to
`RankingDiagnostics`, which drops every field that R55 forbids. `seeky-bench`
reads only `RankedOutcome` through `Engine::search_ranked` (R58); it never calls a
stage module.

### 4.4 Errors and events (in `seeky-core`; `RankingError` in `seeky-search`)

```rust
// seeky-core: config validation
#[derive(Debug, thiserror::Error)]
pub enum RankingConfigError {
    #[error("invalid ranking config: {field}")] InvalidField { field: &'static str },
}

// seeky-search
#[derive(Debug, thiserror::Error)]
pub enum RankingError {
    #[error(transparent)]                              InvalidConfig(#[from] RankingConfigError),
    #[error("invalid query filter: {kind}")]           InvalidQueryFilter { kind: FilterKind },
    #[error("non-finite score from {retriever}")]      NonFiniteScore { retriever: &'static str },
    #[error("cancelled")]                              Cancelled,
    #[error("index error: {0}")]                       Index(#[from] seeky_core::IndexError),
    #[error("store error: {0}")]                       Store(#[from] seeky_core::StoreError),
}

pub struct StageEvent {
    pub emission: Emission,           // Instant | Hybrid | Refined | Reranked
    pub stage: RankingStage,
    pub switch: StageSwitch,          // Enabled | DisabledByConfig | SkippedByQueryClass
    pub items_in: Option<u64>, pub items_out: Option<u64>,
    pub duration_ns: u64,
}

pub enum Emission { Instant, Hybrid, Refined, Reranked }
pub enum StageSwitch { Enabled, DisabledByConfig, SkippedByQueryClass }
pub enum RankingStage {
    Analyze, Retrieve, Fuse, Document, Dedupe, Length,
    Rerank, Reaggregate, Diversify, Snippets,
}

pub enum RankingEvent {
    Stage(StageEvent),
    Degraded { emission: Emission, stage: RankingStage, reason: DegradeReason },
}

pub enum DegradeReason {
    RerankerAbsent, RerankerError, RerankerBudget, Cancelled, NoVectors, MissingDigest,
    NoLexical, NoNames,                                             // with NoVectors: R77
    SnippetScorerAbsent, SnippetScorerError, SnippetScorerBudget,   // SPEC-0011 R26
}
```

`Cancelled` is returned to the engine, which maps it to the SPEC-0002 v2
cancellation outcome; it is not a user-visible error. `Degraded` is
informational (R48; SPEC-0011 R26). There is no catch-all variant (R56).

`RankingStage::Snippets` and the three `SnippetScorer*` reasons exist for
SPEC-0011 (which owns the snippet behavior); adding them here is what lets its
R26/R30 name a stage and a reason. `RankingEvent` is an in-crate signal: the
engine consumes it, maps stage timings onto the frozen v1.1 `SearchStage` values
(§4.5), and SPEC-0002 v2 decides what reaches the shell.

### 4.5 Wiring

- `Engine::search_with` keeps its SPEC-0002 §9.4.2 signature, and runs this
  pipeline with the configuration of the engine, as a session does (ADR-0105).
  `Engine::search_ranked` (R58) is the evaluation-only entry point that adds
  `RankingDiagnostics`; neither is a Tauri command, and no v1 payload changes.
- `EngineConfigSnapshot` schema 2 (SPEC-0002-R42) carries the ranking
  configuration, its version, and its hash, which are a component of the harness
  `config_hash`.
- Stage timings for the frozen v1.1 telemetry keep using the five `SearchStage`
  values. Mapping when v1.1 telemetry is enabled:

  | This spec's stage | v1.1 `SearchStage` |
  |---|---|
  | Filename retrieval | `Filename` |
  | Lexical retrieval | `Lexical` |
  | Dense retrieval | `Dense` |
  | Fuse, Document, Dedupe, Length | `Fuse` (one record, items in/out of the three-stage span) |
  | Rerank, Reaggregate, Diversify | no v1.1 slot → `RankingDiagnostics.stages` only |
  | Snippets | `Snippets` |

  A finer `SearchStage` set, or per-stage records for the reranked pass, is an
  additive SPEC-0002 v2 change (§7 Q3).
- `seeky-bench` reads `RankedOutcome` through `search_ranked` and writes
  `ranking_config_version`, `ranking_config_hash`, the ablation signals, the
  dedupe report, and the rerank outcome into its run record and reports.

## 5. Behavior details

### 5.1 Stage order (per emission)

```text
Instant:   analyze → retrieve(filename ∥ lexical) → document(group) → snippets
Hybrid:    retrieve(dense) → fuse → document(copies, group, passage-dedupe, aggregate,
                                                near collapse, length) → snippets
Refined:   diversify → snippets
Reranked:  rerank → reaggregate → diversify
```

The four names are the emission points of SPEC-0002 v2 (WP-4.3); this spec
defines the stage outputs, not their transport. Ordering rules:

- Instant includes analysis, filename, lexical, grouping, and snippets only; it applies no
  dense retrieval, no fusion, and no document scoring.
- Hybrid adds dense retrieval, fusion, and the full document layer (aggregation,
  exact and near-duplicate collapse, length correction). Passage dedupe runs
  here, before aggregation consumes the score, so a collapsed passage cannot
  contribute twice to `p_topk`. The dense calibration (R35) runs inside the dense
  retriever, before its ranking exists, so fusion still sees only ranks.
- Refined adds diversity and snippets over the current ordering (ADR-0027
  decision 1 keeps reranking out of S3).
- `snippets` is also the last stage of `Instant` and of `Hybrid` (ADR-0111), after their final limit, with the
  heuristic scorer only (SPEC-0002-R80). `Refined` keeps its place in the list above, and `Reranked` keeps the reuse
  of R68. A class whose budget ends at `Hybrid` so has snippets too.
- The reranked pass is its own emission with its own canonical order:
  `Rerank`, `Reaggregate`, `Diversify`. It never runs `Document`, `Dedupe`, or
  `Length` a second time — re-aggregation is the `Reaggregate` stage over the
  same capped, deduped, length-corrected candidates — and it never re-runs
  retrieval or re-opens a snapshot. It then replaces the Refined ordering
  (ADR-0027 decision 1).
- `stage_budget.max_stage` may cut the pass short (R19): `Instant` stops after
  the Instant emission, `Hybrid` after the Hybrid emission. `rerank_allowed =
  false` skips the reranked emission even when the stage budget reaches Refined.
- The request's metadata filter is applied before the first retrieval ranking
  stage; no ranking stage may undo it (R14, R20).

From step S4.6 of plan `2026-12-25-search-ranking` on (ADR-0110), with `score.enabled`: `fuse` computes the score of
R85 in place of a fusion (the stage and its name stay), and `document` takes the best candidate (R87). From step S4.9 on,
the `Instant` emission is `analyze → retrieve(filename ∥ lexical) → fuse(score without meaning) → document(copies,
group)`, in place of the first rule above. From step S4.10 on, `reaggregate` adds the result of the reranker (R91).

### 5.2 Query analysis rules

Normalization: NFC; matching uses case folding plus diacritic folding on a copy;
the original NFC query is what the embedder and reranker see (R13). Whitespace
runs collapse to one space in `normalized`; quoted content keeps its inner
spacing.

Quoted phrases: a `"…"` pair (or a `“…”` pair) delimits a phrase; an unbalanced
quote is literal text. A phrase is an exact constraint within the filtered
candidate set; it is also passed to the lexical backend as a phrase query when
the backend reports phrase support.

Identifier rules (each is a deterministic pattern over the NFC token, ASCII-case
insensitive where noted):

| Rule | Pattern |
|---|---|
| UUID | `8-4-4-4-12` hexadecimal groups |
| Hash | 32, 40, or 64 hexadecimal characters |
| Code | letters with at least three digits, length 4–32, joined by nothing, `-`, or `_`; not a glued name; the digits of a year or a date do not count (R83) |
| Version | `v?<digits>.<digits>(.<digits>)?(-<alnum>)?` |
| E-mail | local `@` domain with a dot, no spaces |
| Path | contains `/` or `\`, and its last component has an extension of the index |

Filename-like: the name of a file with its extension (`report.pdf`), a path that
ends in one, or a token in `snake_case` (R16). Extension recognition uses the
extension set recorded in the index metadata, never a hardcoded list (P8).

Inline filters:

| Form | Effect |
|---|---|
| `ext:pdf`, `ext:pdf,docx` | `MetadataFilter.extensions` |
| `in:Reports`, `in:Reports/2024`, `in:"annual reports"` | every folder with that name, or these folders one inside the other (R74) |
| `after:2024-03-01`, `before:2024-06`, `date:2024`, `2024-03-01..2024-06-30`, `date:2024-01..2024-03` | `modified_after_ns` / `modified_before_ns` (R73); a date alone is text |
| pt: `hoje`, `ontem`, `anteontem`, `esta semana`, `semana passada`, `este mês`, `mês passado`, `este ano`, `ano passado`, `últimos N dias` | the corresponding range, resolved against the supplied `now` |
| en: `today`, `yesterday`, `this week`, `last week`, `this month`, `last month`, `this year`, `last year`, `last N days` | same |

Relative ranges are computed in the day of the caller (R72): "today" is `[00:00, next 00:00)`, "this
week" starts Monday, "this month" is the calendar month, "last N days" is
`[now − N days, now]`. Locale words match case- and diacritic-insensitively
(`mês`, `mes`). Ambiguous numeric dates are literal (R18). Filter syntax is
removed from `normalized` only when it parses. In a search, a filter whose value
cannot be read stays text; the strict parser, for callers that want to know,
gives `InvalidQueryFilter` for it. An unrecognised prefix such as `foo:bar`
always stays text. Several filters of one query must all hold; several `ext:` add
their types.

Concepts (ADR-0109, R78 to R83), in
this order:

1. The text without filters, operators, and excluded terms is cut at white space, and the punctuation at both ends of each
   token is taken off. A token that R83 calls a code is taken out whole. The rest is cut at every sign, except one `-`, `_`, or
   `.` between letters or digits, and a `°` after a digit.
2. Words are split into pieces and get their joined spellings, and the words of two pieces with a single character are kept
   whole (R80). Only then are function words set aside (R81).
3. Each word gets its other number (R79). The same word again, or its other number, is the concept that is there already.
4. The index says which words it has, and R82 decides for which ones the start of a word is searched. The full text's
   answer is what the snippet, its highlights, and the previews mark.

Query class:

| Class | Assigned when | Stage budget |
|---|---|---|
| `Identifier` | any identifier rule matched and no quoted phrase | Instant + Hybrid; rerank skipped (exact-match query) |
| `Navigational` | filename-like, or a word followed by an extension of the index (`contrato pdf`; for now, see R16), or a single quoted phrase with ≤ 3 terms | Instant + Hybrid + Refined; with a confident filename hit above `rerank.skip_margin` the budget may stop after Instant and reranking is skipped (R46) |
| `Conceptual` | ≥ 4 content terms (R19), no identifier, no filename-like token | full budget including rerank |
| `Mixed` | anything else (for example a conceptual query with `ext:pdf`) | full budget; fusion weights may be class-specific |

Rules are ordered: the first matching row wins. Every rule and threshold is
recorded in `RankingConfig.query.class_rules`; WP-4.2 owns the values and the
per-category report (R22).

From step S4.6 of plan `2026-12-25-search-ranking` on (ADR-0110), the class changes no weight and no order (R19), and
from step S4.11 on the row `Conceptual` ends: its queries are `Mixed`.

### 5.3 Fusion

From step S4.6 of plan `2026-12-25-search-ranking` on (ADR-0110), with `score.enabled`, §5.9 takes the place of this
section; from step S4.11 on this section ends.

`RRF(u) = Σ_r w_r / (k + rank_r(u))` where `rank_r(u)` is 1-based and `k`, `w_r`
come from config. A unit absent from a ranking contributes 0 for that ranking.
A unit without a passage whose name holds a word of the query, and whose name and
folders together hold every word, adds `w_max / (k + rank_filename(u))`, with `w_max`
the highest `w_r` among the other rankings of the pass, and 0 when there is no other
(R71).
`weighted_rrf` uses per-retriever weights; `convex` normalizes each ranking's
scores to `[0, 1]` per ranking (min-max) before the weighted sum;
`query_class_weighted` applies a per-class weight table on top of RRF. The three
challengers exist as selectable strategies but the default is `rrf` with equal
weights (R42). Floating-point reduction is over rankings in the fixed order
filename, lexical, dense, sparse, visual, then by unit ID, so the sum is
reproducible.

### 5.4 Document layer

From step S4.6 of plan `2026-12-25-search-ranking` on (ADR-0110), with `score.enabled`, a document is worth its best
candidate (R87): the signals below are not computed, and from step S4.11 on they end. The ordering steps below stay, with
R89 for equal scores from step S4.7 on.

**Signal normalization** (R24/R25), over the capped candidate document set `D`
after passage dedupe, in the fixed order of R8:

```text
minmax(x; D) = (x − min_D x) / (max_D x − min_D x)   when max_D x > min_D x
             = 1.0                                    when all values are equal
p_max(d)     = minmax(best fused passage score of d)
p_topk(d)    = minmax(mean of the top k fused passage scores of d), k = document.topk_k
coverage(d)  = |concepts (R78) that any of d's capped passages has| / |concepts|
title(d)     = minmax(filename retriever score of d's ordinal-0 passage), over documents a
               filename hit surfaced; 0 when it did not
consensus(d) = |distinct (retriever kind, channel) rankings that surfaced d| / |enabled rankings|,
               capped at 1
length_prior(d) = clamp(1 − γ · max(0, ln(1 + tokens(d)) / ln(1 + ref) − 1), 0, 1)
               with ref = length.reference_tokens, γ = length.prior_gamma, and zero weight by default

doc_score(d) = Σ_s w_s · signal_s(d)   over the signals the config enables
```

`tokens(d)` is the sum of the document's passage token counts. Min-max is
computed once per pass over `D`; all-equal inputs normalize to 1.0, never 0, so a
uniform candidate set does not zero every document score. Disabling a signal
removes both its term and its min-max pass; the diagnostic report lists it as
`disabled`.

**Ordering inside the document layer:**

1. `document(copies)` joins the documents with one identity (R76). From here on, a
   group of copies is one document with the passages of all of them.
2. `document(group)` caps passages per document (R23). `dedupe`: passage hash and,
   where vectors are hydratable, passage cosine, inside one document only (R31); boilerplate down-weighting multiplies passage scores before aggregation
   (R32).
3. Aggregation computes `doc_score` once per pass with the formulas above.
4. Near-duplicate collapse runs over the score-ordered documents; the canonical
   member keeps its signals, alternates are attached to the cluster (R29/R33).
5. `length` corrects only the document `length_prior` term (weight 0 by default)
   and the cross-encoder bucket calibration; the dense bucket calibration already
   happened inside the dense retriever (R35).

### 5.5 Reranking

From step S4.10 of plan `2026-12-25-search-ranking` on (ADR-0110), with `score.enabled`, R91 takes the place of the
`Reaggregate` step with signals that this section ends with. Which pairs are read, the budget, the cache, and the failure
rules stay.

Pair selection: for the top `rerank.documents` documents after the Hybrid
aggregation, take the best `rerank.passages_per_document` passages each, order
pairs by document rank then passage rank, and truncate to `rerank.max_pairs`.
`max_pairs` must be at least 10 when at least 10 eligible pairs exist (R44). The
token budget is passed as `RerankOptions.max_pair_tokens` and clamped by
SPEC-0005 R13 to the manifest.

Adaptive budget: start from `rerank.latency_budget_ms` (the S6 remainder at the
moment reranking starts, computed from the stage clock), reduce the pair count by
whole micro-batches when the measured per-pair time of the current call predicts
an overrun, and abandon the call when the remaining budget is below one
micro-batch. **S6 wins over the 10-pair floor**: if the remaining headroom cannot
fit one micro-batch of at least the floor, the pipeline records
`RerankOutcome::Skipped { reason: SkipReason::Budget }` and keeps the Refined ordering;
ADR-0027's floor bounds the configured depth, it is not a licence to overrun S6.
The recorded `RerankOutcome` says how many pairs were scored and whether the
budget reduced them, so a benchmark can separate the quality effect from the
timing decision (R7).

Score cache: an LRU keyed by `(SHA-256 of NFC query bytes, passage content hash,
reranker variant identity)`. Entries are process-local; nothing is persisted,
and the key never reaches a log, span, or event (R47, R55).

Fail-open: absent model, typed inference error, budget exhaustion, or
cancellation keeps the previous ordering, emits `Degraded`, and returns success
(R48). A cancelled rerank still returns `Cancelled` from the whole pass when the
token was set for the whole query (R11); a per-call abandonment that the outer
request did not ask for is `Degraded`, not `Cancelled`.

The reranked emission then runs `Reaggregate` over the reranked passage evidence,
with the signals and the 10:1 weights of R49, and `Diversify`, never a second
`Document` stage.

### 5.6 Diversity

MMR runs over the current candidate documents. `rel` is min-max normalized over
that list (all-equal scores normalize to 1.0). `sim` is cosine between document
vectors (mean of the document's passage vectors in the active text generation),
clamped to `[0, 1]`; without vectors, `sim` is the configured
`diversity.fallback_similarity`: `jaccard_shingles` (Jaccard of the documents'
passage-shingle sets; no new dependency) or `none` (penalty skipped). The
selection loop stops when the candidate pool is exhausted or when the best
candidate's `rel` is below `diversity.min_rel_ratio` times the best `rel` of the
pool. The emitted list is the selected MMR prefix and may be shorter than the
requested depth (R52), with `shortfall` set.

Per-document passage limit: after selection, each document shows at most
`diversity.passages_per_document` passages, chosen by passage score with the R8
tie-break and filtered by the "covers a new query aspect" rule: a passage is
added only when it contains a concept (R78) or phrase that no already-shown
passage of that document contains.

### 5.7 Determinism, cancellation, concurrency

- Every reduction is over a fixed order: rankings in retriever order, units by
  ID, terms by first occurrence in the analyzed query.
- `f32` scores are compared with `partial_cmp`; equal scores fall back to IDs
  (R8). The pipeline never uses a hash map iteration order to produce output. From step S4.7 of plan
  `2026-12-25-search-ranking` on (ADR-0110), equal scores of documents and results fall back to R89.
- Determinism (R7) is claimed for fixed component outcomes. Timing may select
  which emission is final, how many pairs were scored, and whether a model call
  was abandoned; all three are recorded (`RerankOutcome`, `StageEvent.duration_ns`
  plus `DegradeReason`) and none is inferred from the output.
- Cancellation is polled in `pipeline.rs` between stages, in `retrieve/` between
  retriever calls, in `rerank.rs` between micro-batches (delegated to
  `CrossEncoderReranker`), and in the snippet call site (SPEC-0011).
- The pass takes one `ReadSnapshot`; it is dropped before reranking and before
  snippet extraction, so no snapshot spans inference (SPEC-0006 R10). Query
  embedding happens before the snapshot is taken (SPEC-0006 §4.5).
- No lock is held across a model call. Two concurrent searches share the engine
  but no mutable ranking state; the rerank cache is a lock-scoped LRU whose
  critical section contains no inference.

### 5.8 Failure policy summary

| Condition | Result |
|---|---|
| Invalid config | `RankingConfigError::InvalidField`, before retrieval |
| Unparsable inline filter value | the token stays text; `RankingError::InvalidQueryFilter` from the strict parser only |
| Backend returns a non-finite score | `RankingError::NonFiniteScore` (backend contract violation) |
| Backend unavailable in the snapshot, or failing during the search | that retriever is skipped and counted, `Degraded` names it, other retrievers serve (R77) |
| Missing digest / unhydratable passage vector | treated as unique / cosine rule skipped, counted (R30, R31) |
| Reranker absent/error/slow | previous ordering, `Degraded` |
| S6 headroom below one floor batch | reranking skipped, `Skipped { Budget }`, previous ordering |
| Cancel token set | `RankingError::Cancelled`, no partial result |
| Fewer eligible results than requested | shorter list, `shortfall`, never padded |

### 5.9 One score (from step S4.6 of plan `2026-12-25-search-ranking`, ADR-0110)

**The words.** The concepts of R78 and R81; an excluded term is none. The end of a word that is being typed counts like a form. The weight of a concept is
`w = ln(1 + (N − n + 0.5) / (n + 0.5))`. Filters do not change `N` or `n`.

| The word | `N` | `n` |
|---|---|---|
| some passage has it | passages of the text index | passages that have one of its forms |
| only names or folders have it | files of the table of names | files whose name or folders have it |
| R63 left it out of the search | passages of the text index | `N` times the share of the rule that left it out (0.1 for a function word, 0.5 for any other) |
| no file has it | the largest `N` of the other concepts | 0; it is in no sum of `text`, and in `cover` it is a word that is missing (ADR-0115) |

**The counts** of a candidate for a concept (SPEC-0006-R75 and R76 give them):

| Symbol | Count | Length that divides it | Average |
|---|---|---|---|
| `p` | places in the passage | tokens of the passage; the average for a passage that the search by text did not match | tokens of all passages / passages |
| `n_name` | words of the file name, without its extension, that have the word | words of the name | words of all names / files |
| `n_folder` | folders below the registered folder that have it | none | none |
| `d` | places in all passages of the file | passages of the file | passages of the index / files that have one |

One word of a name counts once for a concept, also when several of its pieces match, and so does a form of several tokens
in a row. A folder counts once. A matching path of R83 counts once in `n_name`. The extension is one more word of the name when
the query has it as a word. A file without a passage has `p = d = 0`. A divisor is `L = 1 − b + b · length / average`,
with `b = length.bm25_b`, and `L = 1` when the average is 0.

**The formula**, with the values of `score.*` at their initial values:

```text
y       = d / L_document
x       = p / L_passage + 40 · n_name / L_name + 3 · n_folder + 0.1 · y
has     = 1 when p + n_name + n_folder > 0, else y / (y + 1.2)
text    = ( Σ w · x / (x + 0.3)  /  Σ w )²                                  0 when Σ w = 0
cover   = largest Σ w · has / (Σ w + m) among the candidates of this list   0 when Σ w = 0
a       = the smaller of 0.8 and 0.1 + 3 · (1 − cover)
meaning = 0.5 · (cosine − lowest) / the larger of (highest − lowest) and u
score   = a · meaning + (1 − a) · text
```

`40`, `3`, `0.1` are `name_weight`, `folder_weight`, `document_weight`; `0.3` is `saturation`; the power `2` is
`text_power`; `0.5` is `meaning_height`; `0.8`, `0.1`, `3` are `share_max`, `share_min`, `share_slope`; `1.2` is
`cover_saturation`. `m` is, for each concept that no file has, `ln(1 + (N + 0.5) / 0.5)` with the largest `N` of the other
concepts: the weight of the rarest word there can be. The sums run over the concepts, in the byte order of the first form of each. `lowest` and `highest`
are the cosines of the list by meaning, after R35. `u` is the field `usual_cosine_range` of the manifest of the model
(SPEC-0005 has to add it before step S4.5), and 0 without it. When the divisor is 0, `meaning = 0`.

| Case | Rule |
|---|---|
| The candidate has no vector: a file without text, or a passage that still waits | `score = text` |
| It has a vector and is not in the list by meaning | `meaning = 0` |
| No candidate has any of the words | `cover = 0` and `text = 0` |
| There is no list by meaning (no model, switched off, failed, or the `Instant` emission) | `score = text` |
| A filter or a small index cuts the list by meaning short | the divisor is never smaller than `u` |
| The manifest has no `u` | the divisor is `highest − lowest` |
| The names are not available (R77) | `n_name = n_folder = 0`, and `L_document = 1` |
| The full text is not available (R77) | `p = d = 0`, and the weights are those of names and folders |

Which candidates outside the list have a vector is asked of the vector index once for all of them.

**The order** of documents and results: the number of codes of the query that the file has (R88), then the score, then
R89. A document is worth its best candidate (R87). In the reranked emission the score of a read document is R91.

## 6. Acceptance

### 6.1 Tests

Written before implementation, hardware-free unless marked. Fixtures are
synthetic and committed under `crates/seeky-search/tests/fixtures/` (tiny
documents, a labeled duplicate/version pair set, a length-stratified text set).
Retrieval in tests uses fake backends implementing the SPEC-0006 traits, so no
model, store, or PDFium is needed; the golden tests compare with the committed
snapshot of their baseline.

| Test | Layer | Requirements |
|---|---|---|
| `golden_lexical`, `golden_hybrid_cpu` + inspection (`cargo tree` for both crates, no SQL) | integration (`seeky-engine`) / inspection | R1 |
| `every_ranking_knob_is_threaded_from_config` + inspection | unit / inspection | R2 |
| `out_of_range_config_is_rejected`, `zero_depth_disables_the_retriever_and_is_reported`, `config_validation_names_the_field_and_no_content` | unit | R3 |
| `ranking_config_hash_is_stable_and_platform_independent`, `semantic_ranking_change_changes_hash`, `run_record_carries_ranking_config_hash`, `v1_config_snapshot_is_byte_identical` | unit / integration | R4 |
| `stages_run_in_canonical_order_once_per_emission`, `stage_enum_is_closed` | unit | R5 |
| `stages_never_invent_units` | property | R6 |
| `ranking_is_deterministic_given_fixed_component_outcomes`, `timing_decisions_are_reported_not_implicit` | property / unit (fake clock) | R7 |
| `ties_are_broken_by_stable_ids`, `tie_break_is_total_and_ascending` | property / unit | R8 |
| `no_duplicate_documents_or_passages`, `dedupe_and_mmr_preserve_uniqueness` | property / unit | R9 |
| `stage_work_is_bounded_by_config` | property (counting fakes) | R10 |
| `cancel_is_polled_at_every_stage_boundary`, `cancel_between_rerank_pairs_stops_work` | unit (instrumented fakes) | R11 |
| `disabling_each_stage_restores_previous_order` | property | R12 |
| `lexical_keys_are_folded_and_dense_input_is_original`, `nfc_normalization_is_applied_once` | unit | R13 |
| `quoted_phrase_matches_survive_every_ranking_stage`, `quoted_phrase_result_is_never_dropped`, `quoted_phrase_outside_filter_is_not_resurrected`, `quoted_phrase_excludes_non_matching_documents` | property / integration / unit | R14 |
| `identifier_detection_matches_the_rule_table`, `identifier_query_emphasizes_lexical_and_filename` | unit | R15 |
| `filename_like_detection_matches_the_rule_table`, `filename_query_keeps_filename_retriever` | unit | R16 |
| `inline_filters_are_removed_from_retriever_text`, `inline_filter_reaches_every_retriever_before_cap`, `inline_filter_is_applied_before_the_first_ranking_stage` | unit | R17 |
| `date_resolution_depends_only_on_supplied_now`, `relative_dates_pt_and_en_resolve_to_expected_ranges`, `ambiguous_numeric_date_stays_literal` | property / unit | R18 |
| `query_class_assignment_table`, `navigational_class_may_stop_after_instant`, `class_never_enables_a_forbidden_stage` | unit | R19 |
| `filters_are_honored_by_every_stage`, `dedupe_never_resurrects_filtered_document` | property / unit | R20 |
| `analysis_never_panics_on_arbitrary_utf8`, `query_analysis_under_one_millisecond` (microbenchmark), `malformed_filter_is_typed_or_literal` | property / microbench / unit | R21 |
| WP-4.2 per-category report + gate row | benchmark | R22 |
| `document_cap_keeps_top_passages`, `cap_drops_are_counted` | unit | R23 |
| `document_score_matches_reference_formula`, `document_score_is_bounded_and_monotone_in_each_weight` | unit / property | R24 |
| `consensus_counts_distinct_retrievers_and_normalizes_by_enabled_rankings`, `coverage_matches_analyzed_terms_and_is_capped`, `title_signal_is_zero_without_filename_hit` | unit | R25 |
| `each_signal_can_be_disabled_independently` + WP-4.4 ablation | unit / report | R26 |
| `document_order_is_deterministic`, `truncation_sets_candidate_cap_reached` | property / unit | R27 |
| `exact_duplicates_collapse_to_one_result`, `canonical_choice_order_is_score_freshness_path_id` | unit | R28 |
| `simhash_within_threshold_collapses`, `simhash_below_threshold_does_not_collapse`, `collapse_never_crosses_extension_or_size_ratio`, `version_group_members_never_collapse` | unit (labeled pair fixture) | R29 |
| `missing_digest_is_treated_as_unique_and_counted` | unit | R30 |
| `passage_dedupe_is_idempotent`, `passage_cosine_threshold_is_enforced`, `passage_cosine_rule_is_skipped_and_counted_without_vectors` | property / unit | R31 |
| `boilerplate_passage_is_down_weighted_not_removed`, `boilerplate_down_weight_never_increases_score`, `copies_do_not_make_a_text_repeated` | unit / property / integration | R32 |
| `collapsed_alternates_are_hidden_and_reachable`, `collapse_counts_are_reported_by_reason` | unit | R33 |
| `bm25_parameters_reach_the_lexical_query` + inspection | unit / inspection | R34 |
| `dense_calibration_precedes_the_ranking`, `dense_calibration_does_not_rescale_lexical_or_filename` | unit | R35 |
| `rerank_scores_are_calibrated_per_length_bucket` | unit | R36 |
| `length_prior_matches_reference_curve`, `length_prior_is_absent_with_zero_weight` | unit (table) | R37 |
| `length_corrections_are_off_by_default`, `length_report_has_one_row_per_bucket`, WP-4.6 report | unit / report | R38 |
| `correction_keeps_scores_finite_and_non_negative`, `non_finite_correction_is_typed_error` | unit | R39 |
| `rrf_matches_reference_values`, `rescaling_a_retriever_score_changes_nothing` | unit / property | R40 |
| `fusion_uses_ranks_not_raw_scores` (challenger strategies), inspection | property / inspection | R41 |
| `fusion_strategy_enum_is_closed`, `default_fusion_navigational_row_matches_adr_0086` + inspection of the default | unit / inspection | R42 |
| `fused_unit_keeps_per_retriever_ranks`, `duplicate_unit_in_one_ranking_keeps_best_rank` | unit | R43 |
| `pair_selection_takes_best_passages_of_top_documents`, `pair_count_respects_max_and_floor`, `budget_below_one_batch_skips_rerank_instead_of_overrunning` | unit / property / unit (fake clock) | R44 |
| `rerank_call_uses_configured_options`, `webgpu_reranker_batches_up_to_10_pairs_while_cpu_keeps_config`, `search_completes_while_reranker_holds_a_barrier` + inspection | unit / integration | R45 |
| `confident_navigational_query_skips_rerank`, `skip_reason_is_recorded` | unit | R46 |
| `rerank_cache_hit_avoids_inference`, `rerank_cache_evicts_at_capacity`, `rerank_cache_key_never_appears_in_logs` | unit | R47 |
| `absent_reranker_keeps_refined_order`, `reranker_error_fails_open_with_typed_event`, `slow_reranker_is_abandoned_without_error` | unit (fake clock/signal) | R48 |
| `reaggregation_uses_same_signals_and_weights`, `reranked_pass_reports_reaggregate_not_document`, `reranked_order_replaces_refined_order` | unit / integration | R49 |
| `visual_units_are_never_reranked` + inspection | unit / inspection | R50 |
| `mmr_matches_reference_selection`, `mmr_uses_vector_similarity_when_available`, `mmr_falls_back_without_vectors`, `mmr_none_fallback_skips_the_penalty` | unit | R51 |
| `mmr_never_selects_below_relevance_floor`, `mmr_returns_short_list_instead_of_padding` | unit | R52 |
| `per_document_passage_limit_is_enforced`, `additional_passage_requires_new_aspect` | unit | R53 |
| `mmr_is_deterministic`, `disabled_diversity_preserves_previous_order` | property | R54 |
| `stage_events_are_typed_and_complete`, `ranking_spans_and_errors_contain_no_sentinels` | unit (capturing subscriber, sentinel corpus) | R55 |
| `non_finite_backend_score_is_typed_error`, `pipeline_never_panics_on_malformed_inputs` + inspection | unit / property | R56 |
| §4.2 owner table against the defaults | inspection | R57 |
| `bench_reads_ablation_signals_through_search_ranked`, `search_ranked_is_not_a_shell_command`, `ranking_diagnostics_contain_no_content_or_paths` | integration / inspection / unit | R58 |
| `boolean_parser_handles_and_or_plus_minus_and_phrases`, `lowercase_and_or_stay_plain_hybrid_queries`, `boolean_parser_never_panics_on_arbitrary_utf8` | unit / property | R59 |
| `semantic_text_strips_operators_and_excluded_terms` | unit | R60 |
| `strict_boolean_and_plus_have_zero_tolerance_against_dense`, `strict_boolean_or_and_exclusion_are_enforced_at_document_scope`, `strict_boolean_composes_with_ext_filter`, `strict_boolean_never_surfaces_non_matching_documents` | integration / property | R61 |
| `strict_boolean_ranks_survivors_with_semantic_complement` | integration | R62 |
| `high_df_pruning_skips_common_or_terms_when_content_terms_remain`, `high_df_pruning_keeps_all_terms_when_every_term_is_high_df` | unit | R63 |
| `function_word_list_is_sorted_folded_and_unique`, `function_words_common_in_the_corpus_leave_the_query`, `a_function_word_that_is_rare_in_the_corpus_stays`, `a_short_fragment_with_a_wide_prefix_becomes_a_whole_word`, `a_short_word_common_by_itself_stays_a_prefix`, `a_query_of_common_words_only_keeps_every_word` | unit (`seeky-store`) | R63 (v0.10, ADR-0104) |
| `high_df_pruning_never_alters_phrases_boolean_or_identifiers` | unit + property | R63 |
| `high_df_cache_refreshes_on_corpus_growth_and_generation_switch` | integration (`seeky-store`) | R63 (with SPEC-0006-R44) |
| `high_df_pruning_microbenchmark` | microbenchmark (`#[ignore]`, release) | R63 |
| `progressive_pass_hydrates_each_passage_id_at_most_once` | unit (counting store reader; the bound covers every unique id) | R64 (v0.6) |
| `instant_retrieval_runs_lexical_and_filename_in_parallel_and_preserves_order` | unit (compares the concurrent result with the sequential reference) | R65 (v0.6) |
| `reranker_sorts_all_uncached_pairs_by_length_before_micro_batching` | unit (fake reranker recording batch composition) | R66 (v0.6) |
| `engine_updates_rolling_rerank_per_pair_ms_estimate`, `budget_below_one_batch_skips_rerank_instead_of_overrunning` | unit (`seeky-engine` and `seeky-search`, fake clock) | R67 (v0.6) |
| `Reranked` snippet reuse + inspection | inspection | R68 (v0.6) |
| `identifier_query_with_unmatched_context_word_keeps_exact_identifier_match`, `required_identifier_context_needs_every_part`, `short_identifier_segments_form_an_fts5_phrase`, `dropped_identifier_context_keeps_recall_for_foreign_label`, `scored_identifier_context_keeps_recall_and_ranks_context_bearing_document_first`, `single_letter_identifier_phrase_matches_only_the_adjacent_code` | unit / integration (`seeky-search`, `seeky-engine`) | R70 (v0.7, ADR-0083) |
| `a_file_without_text_is_found_by_its_name`, `a_file_without_text_is_never_sent_to_the_reranker`, `a_file_without_text_keeps_its_place_among_reranked_documents`, `a_name_with_every_word_is_not_behind_the_candidates_of_the_meaning`, `a_name_with_some_of_the_words_counts_as_a_name` | integration / unit | R71 (v0.14) |
| `today_is_the_local_day_late_in_the_evening`, `date_resolution_depends_only_on_now_and_offset` | unit / property | R72 (v0.14) |
| `a_bare_date_is_text`, `after_and_before_filter_by_date`, `a_date_range_includes_its_last_day`, `an_unreadable_date_value_stays_text`, `dates_that_exclude_each_other_stay_text` | unit | R73 (v0.14) |
| `in_takes_the_name_of_a_folder_under_any_root`, `in_ignores_case_and_accents`, `in_with_the_name_of_a_registered_folder`, `in_with_an_unknown_folder_stays_text` | unit | R74 (v0.14) |
| `a_minus_word_in_the_name_excludes_the_file`, `a_plus_word_in_the_name_keeps_the_file`, `a_phrase_in_a_name_matches`, `a_word_of_the_root_path_never_matches` | integration | R75 (v0.14) |
| `the_newest_copy_is_shown`, `the_copy_whose_name_was_searched_is_shown`, `a_copy_outside_the_filter_is_neither_shown_nor_counted`, `two_documents_with_one_equal_page_are_two_results`, `a_shown_copy_has_the_passage_that_was_found` | integration / property | R76 (v0.14) |
| `a_search_answers_without_the_vector_index`, `a_search_answers_without_the_full_text_index`, `a_search_answers_without_the_names`, `an_exact_search_without_the_full_text_is_empty_and_says_why` | integration | R77 (v0.14) |
| `each_source_gets_the_evidence_of_the_others`, `a_word_left_out_of_the_full_text_still_counts` | integration | R84 (v0.17) |
| `the_score_matches_the_reference_formula`, `one_more_word_beats_repetition_up_to_four_words`, `more_evidence_never_lowers_a_text_score`, `the_score_does_not_depend_on_the_order_of_words`, `the_score_stays_between_zero_and_one` | unit / property | R85 (v0.17) |
| `a_file_without_a_vector_is_worth_its_text`, `a_word_that_no_file_has_counts_as_missing`, `a_stray_word_of_a_long_document_does_not_move_the_balance`, `a_short_list_does_not_stretch_meaning`, `a_model_without_the_usual_difference_scales_by_the_list`, `without_vectors_the_order_is_the_text_order`, `the_usual_difference_of_the_model_scales_the_meaning` | unit / integration | R86 (v0.17) |
| `a_document_is_worth_its_best_candidate`, `one_more_function_word_changes_nothing`, `the_class_changes_no_order`, `the_switch_off_keeps_the_order_of_today` | integration | R87 (v0.17) |
| `files_with_the_code_come_first`, `a_code_that_no_file_has_changes_nothing`, `the_cut_keeps_the_passages_that_have_the_code` | integration | R88 (v0.17) |
| `ties_prefer_the_newer_file`, `ties_then_prefer_the_better_path`, `the_order_does_not_change_when_ids_change` | unit / property | R89 (v0.17) |
| `the_quick_list_shows_a_document_once`, `the_quick_list_is_ordered_by_the_text_part` | integration | R90 (v0.17) |
| `the_reranker_adds_to_the_score`, `a_logit_becomes_a_probability`, `a_document_outside_the_reranked_ones_can_stay_above`, `after_the_reranker_codes_come_first_then_the_score_then_the_ties`, `a_skipped_or_failed_reranker_leaves_the_list_bit_for_bit` | unit / integration | R91 (v0.17) |
| `the_diagnostics_carry_the_parts_of_the_score` | integration | R92 (v0.17) |
| `an_old_ranking_config_is_refused_by_name` | unit (`seeky-bench`) | R93 (v0.17) |

Concurrency and timing tests synchronize with barriers and channels, never
`sleep` (AGENTS.md §6). A test that must observe a budget (`slow_reranker_*`,
`budget_below_one_batch_*`) uses a fake clock and a signal, not real time.

### 6.2 Benchmark gates

Budgets are provisional until the locked-budgets ADR (WP-1.7); until then each
gate is "no regression outside the CI versus the named baseline". Baseline
reports: B0 (v1 pipeline), B1/B2 (store v2, index generations), B3 (WP-4.12),
and the WP-4.7/4.8/4.9 reports for the mechanism they own.

| Gate | Dataset/split | Tier | Threshold | Baseline report |
|---|---|---|---|---|
| Q1 (default pipeline beats BM25-only, B0, and the best single retriever; weighted nDCG@10) | `sdc-v2` dev (ADR-0047) | T1 CPU-only | statistical significance (methodology §6) | B0, B3 |
| Q2 (no language slice or category regresses > 2.0 nDCG@10 vs the current default; every routing rule and every ablation reported per category) | `sdc-v2` dev (ADR-0047) | T1 CPU-only | ≤ 2.0 points | B3 |
| Q4 (collapsible duplicate rate@10 on the duplicate-heavy slice, with family Recall@10 not lower than dedupe off; ADR-0036, SPEC-0003-R33) | `sdc-v2` dev duplicate slice | T1 CPU-only | ≤ 5 % | B3 |
| Q6 (reranker adds ≥ 3.0 nDCG@10 within S6, else NPU-only or off) | `sdc-v2` dev | T1 CPU-only | ≥ 3.0, significant | WP-4.8 |
| Q7 (diversity costs ≤ 1.0 nDCG@10 while improving distinct relevant@10) | `sdc-v2` dev exploratory slice | T1 CPU-only | ≤ 1.0 cost | WP-4.9 |
| S1 (Instant: analysis, filename, lexical, grouping) | `sdc-m` | T1 CPU-only | ≤ 30 ms p95 | B0 |
| S2 (Hybrid: + dense, fusion, document layer) | `sdc-m` | T1 CPU-only | ≤ 120 ms p95 | B0 |
| S3 (Refined: + diversity; snippets per SPEC-0011) | `sdc-m` | T1 CPU-only | ≤ 400 ms p95 | B0 |
| S4 (stale-query cancellation) | `sdc-m` | T1 CPU-only | ≤ 5 ms | B0 |
| S5 (interference ratio, S2 under indexing ÷ idle) | `sdc-m` | T1 CPU-only | ≤ 1.5 | B1/B2 |
| S6 (reranked refinement at the default depth, from query submission) | `sdc-m` | T1 CPU-only | ≤ 500 ms p95 (ADR-0027, amended by ADR-0081) | WP-4.8 / ADR-0081 |
| R3 (peak RSS during indexing with the document layer and rerank cache resident) | `sdc-m` | T1 CPU-only | ≤ 1.75 GB (ADR-0064) | B2 |
| B3 (full pipeline plus leave-one-out ablation of every mechanism) | `sdc-m` | T1 CPU-only | every mechanism has a row; failing mechanisms ship disabled | — |

A mechanism whose ablation shows no gain, or a Q2 regression, ships **disabled by
config** and its default is not enabled; the plan's Phase 4 exit evidence names
this explicitly. The default row set in §4.2 already ships the length corrections
off (R38).

### 6.3 Inspection

- `seeky-search` has no `rusqlite` dependency and no SQL text; all retrieval goes
  through the SPEC-0006 traits (R1).
- `seeky-core` depends only on `serde` and `thiserror`; `RankingConfig` and the
  diagnostics types live there and name no search, store, or inference type (R1).
- No model ID, dimension, tensor name, path, or analyzer literal in
  `seeky-search`; the analyzer belongs to the generation build key (ADR-0030).
- No ranking constant, depth, weight, threshold, or `λ` outside the `config`
  module (R2).
- No cross-ranking arithmetic on raw scores in `fuse.rs` (R41). From step S4.11 of plan `2026-12-25-search-ranking` on,
  `fuse.rs` is gone and the score function reads no raw score of the full text or of the names.
- `SearchStage` mapping only as §4.5 states; no new `SearchStage` variant in
  v1.x (R4).
- No engine crate depends on `tauri` (SPEC-0001 §4.4; `cargo deny check bans`,
  SPEC-0001 R13).
- Stage events, spans, and errors carry no content, names, or paths (R55); the
  diagnostics type carries IDs, scores, and counts only (R58).

## 7. Risks and open questions

Document conflicts and decisions recorded while drafting. None is a blocking
question; the default column says what this draft assumes. A resolved conflict
needing a decision-log entry is listed with the proposed entry text in the PR,
because a worker does not edit the decision log (AGENTS.md §4 parallel rule 3).

| # | Question or conflict | Proposed default in this draft | Who decides / when | Blocking acceptance? |
|---|---|---|---|---|
| Q1 | **Candidate depth conflict.** Architecture §4 gives lexical/dense depth 200; the implemented and snapshot-locked v1 value is 80 (SPEC-0002 §9.5.7), while ADR-0031's filename Stage A report measures the filename retriever on its own and does not cover lexical/dense depth. Raising depth changes S1/S2 and the fusion mix. | **Resolved (v0.11):** the default is 200, and sessions have read it since they exist. The 80 belonged to the first search, which ADR-0105 removed. | WP-4.7 owner + maintainer; before WP-4.7 starts | No |
| Q2 | **Near-duplicate inputs cross a spec boundary.** SPEC-0006 §4.1 has `files.content_hash`, `files.simhash`, `passages.text_hash`, and the SQL comment assigns filling them to SPEC-0007/0008/0010, but the implemented `FileView`/`PassageView` expose none of them, no passage vector, and no passage offsets or locator (verified against `crates/seeky-store/src/db.rs`); no version-group field exists and boilerplate document frequency is not stored. | SPEC-0006 (next version) exposes `content_hash`, `simhash`, `text_hash`, `start_offset`, `end_offset`, `locator`, and an optional passage vector in the views; SPEC-0007/0008 fill the digest fields at index time; boilerplate df is a grouped query over `passages.text_hash` (no new column); a version group is used only when a label exists (evaluation corpora). Until the read side lands, R30/R31 make absence a counted no-op. | SPEC-0006/0007/0008 authors; before WP-4.5 | No (R30/R31 fallbacks) |
| Q3 | **Two SPEC-0002 amendments are needed but frozen v1 must not move.** (a) v2 adds the §4.2 ranking keys to `EngineConfigSnapshot` and bumps `schema_version` (every config hash changes; baselines are not compared across the bump). (b) An additive v1.2 evaluation surface: `Engine::search_ranked` and `RankedOutcome`/`RankingDiagnostics` (R58), plus a finer `SearchStage` set in v2 so rerank/reaggregate/diversify get their own telemetry slots; v1.x keeps the five-value mapping of §4.5. | (a) belongs to SPEC-0002 v2; (b) is a narrow additive v1.x amendment because the v1 snapshot and payloads stay byte-identical (R4). | SPEC-0002 v2 author (WP-4.3) for (a); maintainer or delegated reviewer for the v1.2 additive row (b) | No |
| Q4 | **MMR relevance floor formula.** `min_rel_ratio` (default 0.25) is invented here to satisfy "never promotes an irrelevant document to fill a quota"; the architecture gives no value, and a too-high floor shortens result lists. | Provisional 0.25, reported as its own ablation row in WP-4.9; R52 keeps the rule so a value of 0.0 is expressible. | WP-4.9 report | No |
| Q5 | **Document aggregation weights are unspecified** in the architecture (only the term list). Equal weights are a neutral start but will not survive WP-4.4. | Equal weights, explicitly provisional (§4.2); the WP-4.4 ablation decides, and a rule change (for example "always keep `p_max`") needs an ADR. | WP-4.4 report | No |
| Q6 | **`length_prior` functional form.** The architecture names the signal but not its curve; the formula in §5.4 is this draft's proposal and constrains future tuning. It ships at weight 0 (R38). | Adopt the log curve with `reference_tokens` and `gamma`; tune the two parameters only. | WP-4.6 report | No |
| Q7 | **Ambiguous numeric dates stay literal** (R18). Users typing `03/04/2025` get a literal query; a locale-aware parser would need to know the shell's locale and would make the filter non-deterministic across machines. | Stay literal; record a decision-log entry when WP-7.5 ships the filter UI so the UI can offer explicit date pickers instead. | Maintainer + WP-7.5 | No |
| Q8 | **Reranker default on/off.** ADR-0027 keeps the reranker in the default download but Q6 decides whether it is on by default; the config table says "true when provisioned" while a Q6 failure flips it to off (or NPU-only), which amends vision §5.1. | Follow ADR-0027 decision 5 exactly; this spec implements the switch, not the outcome. | WP-4.8 report + ADR | No |
| Q9 | **Snippet stage ownership.** Refined includes snippets (architecture §8, S3), but SPEC-0011 owns their behavior and budget; this spec adds `RankingStage::Snippets` and the `SnippetScorer*` degrade reasons so SPEC-0011 can name them, and otherwise only calls the snippet engine for visible results. | SPEC-0011 v0.2 defines the call and the per-result work bound; S3 is reported by both specs and implemented once. | SPEC-0011 author (WP-4.10) | No |
| Q10 | **Challenger "convex" fusion needs per-ranking normalization**, which R41 allows only inside the ranking; a bug here would silently compare retriever scales (the Gety failure ADR-0003 exists to prevent). | R41 restricts normalization to per-ranking and requires a property test; the WP-4.7 report must label normalization parameters. | WP-4.7 owner | No |
| Q11 | **Timeout semantics for a slow reranker** are "abandon and degrade", but the reranker call is synchronous with a `CancelToken` (SPEC-0005 R13). Deterministic abandonment requires either a deadline in `RerankOptions` or the caller cancelling from another thread. | WP-4.8 implements abandonment by setting a cancel token from the query pool's timer; this draft does not add a deadline field to `RerankOptions`. If that is insufficient, SPEC-0005 gains an additive option by its own changelog. | SPEC-0005 + WP-4.8 | No |
| Q12 | **`seeky-search` may depend on `seeky-infer`** (SPEC-0001 §4.4) but this spec's traits live in `seeky-core`, so the crate keeps the dependency only for wiring a provisioned model. Inspection should confirm no model type leaks into a stage signature. | Keep the dependency out of stage signatures; only `seeky-engine` constructs the model and passes `&dyn CrossEncoderReranker`. | WP-4.8 implementer | No |
| Q13 | **S6 vs the 10-pair floor.** ADR-0027 decision 3 sets a floor and decision 5 lets Q6 turn the reranker off; it does not say what happens when the floor cannot fit S6 on one query. | S6 wins: skip reranking for that query, record `Skipped { Budget }`, keep the Refined ordering (R44); a systematic skip is a Q6 signal, not a silent overrun. | Recorded here; WP-4.8 report confirms | No |
| Q14 | **Dense calibration and depth.** Applying the length factor after the dense ranking would be a no-op under rank-only RRF (review finding). | Apply it inside the dense retriever before ranking and depth truncation (R35); it is a within-ranking operation, so R41 still holds. | Recorded here; WP-4.6 report tunes it | No |
| R-a | Boilerplate down-weighting may hide the one relevant copy of a template document (contract boilerplate vs the clause that matters); Q2 per-category reporting is the guard. | Down-weight only, never remove (R32); opt out by config | WP-4.5 report | No |
| R-b | Exact-duplicate collapse can hide a newer version whose content hash differs only in metadata; the version-group rule (R29) prevents collapsing labeled versions, but unlabeled ones rely on freshness. | Canonical order includes freshness; Q4 checks the duplicate-heavy slice with family Recall@10 not lower (ADR-0036) | WP-4.5 report | No |
| R-c | Near-duplicate collapse at index time needs a stable shingle definition across languages; a whitespace-shingle SimHash under-collapses CJK. | Record the shingle rule in SPEC-0007/0008; this spec consumes the digest only | SPEC-0007/0008 authors | No |

Cross-spec positions this draft takes, stated so a reviewer can check them:

- **SPEC-0002 (Implemented v1/v1.1):** payloads, `SearchOutcome`, telemetry
  stages, and the config snapshot stay byte-identical (R4); the only additions
  are the engine-only `search_ranked` (R58) and the diagnostics types, recorded
  as additive v1.2 asks in Q3 and never exposed to the shell.
- **SPEC-0002 v2 (WP-4.3, unwritten):** owns sessions, stage emission,
  cancellation transport, the query-embedding LRU, the snapshot keys/bump, and a
  finer telemetry stage set. This spec must not be accepted with a stage model
  that contradicts it; §5.1 names the four emissions it will use.
- **SPEC-0006:** owns storage, the traits, tagged rankings, and generation
  snapshots; this spec adds no schema and no trait. R40–R43 extend its R30 rule
  to the challenger strategies without changing the as-built RRF behavior.
- **SPEC-0005:** owns model traits and `RerankOptions`; `RerankOptions.max_pairs`
  is authoritative, and this spec's `rerank.max_pairs` must not exceed it.
- **SPEC-0008:** owns passage character spans and locators; SPEC-0011 converts
  them to byte ranges once, and this spec passes the character span unchanged.
- **ADR-0003:** RRF `k = 60` equal weights stays the default; no challenger
  becomes a default without the WP-4.7 report and a superseding ADR.
- **ADR-0027:** reranking is progressive, outside S3, fail-open, cancellable, and
  depth-capped by S6 with a 10-pair floor; R44–R49 implement that, add no budget,
  and record S6-over-floor precedence (Q13).
- **ADR-0023:** visual units enter as one tagged ranking, are never reranked
  (R50), and raw scores are never compared across modalities (R41).

## 8. Changelog

| Version | Date | Change |
|---|---|---|
| 0.18 | 2026-12-26 | R86 and §5.9 ([ADR-0115](../adr/0115-a-word-that-no-file-has-is-missing.md)): a word that no file has counts as missing in `cover`, so meaning weighs more. The test `a_word_that_no_file_has_counts_as_missing` takes the place of `a_word_that_no_file_has_does_not_move_the_balance` |
| 0.17 | 2026-12-26 | **One relevance score ([ADR-0110](../adr/0110-one-relevance-score.md), plan `2026-12-25-search-ranking`, step S4.1).** Adds R84 to R93 and §5.9: the evidence of each word, the score and its cases, a document is worth its best candidate, files with a code first, equal scores, the quick list, the reranker adds to the score, the parts in the diagnostics, and the configuration. Amends R8, R14 to R16, R19, R23 to R26, R28, R32, R34 to R38, R40 to R43, R49, R58, R61 to R63, R70, R71, and R76: what they say today holds until the step that each names. |
| 0.16 | 2026-12-26 | **The screen says what happened ([ADR-0111](../adr/0111-the-screen-says-what-happened.md), plan `2026-12-25-search-ranking`, step S5.1).** §5.1: from step S5.6 on, `Instant` and `Hybrid` end with the snippet stage. No requirement of ranking changes |
| 0.15 | 2026-12-26 | **The words of a query are read once ([ADR-0109](../adr/0109-the-words-of-a-query-are-read-once.md), plan `2026-12-25-search-ranking`, step S3.1).** Adds R78 (one list of concepts for every reader), R79 (singular and plural), R80 (pieces and joined spellings), R81 (function words count for nothing outside the full text), R82 (when the start of a word is searched), and R83 (what a code is); all hold since step S3.8. R15, R16, R19, R63, and R70 say what they become with those steps. §5.2 describes the reading. R63 and R70 hold since the full text searches by concept (step S3.8). Since the review: the digits of a date joined to a word do not make it a code (R83), as R80 reads the date as a word of its own (step S3.2). R16, R19, and §5.2 keep one rule until the weights by class go away (Wave 4 of plan `2026-12-25-search-ranking`): a word followed by an extension of the index makes the class `navigational`; measured on 2026-12-26, without it the exact questions lose 5.1 points. |
| 0.14 | 2026-12-26 | **Every file can be found ([ADR-0106](../adr/0106-every-file-can-be-found.md), plan `2026-12-25-search-ranking`, step S2.1).** Adds R71 (a file without text is a result), R72 (the day of the caller), R73 (`after:`, `before:`, `date:`; a date alone is text), R74 (`in:` takes the name of a folder), R75 (exact searches read the name), R76 (copies are joined as documents, and the newest one is shown), and R77 (an index that does not answer takes only its own answers away), all `Open` until their steps. Amends R8, R14, R17, R18, R28, R31 to R33, R49, R61, §4.1, §4.4, §5.1 to §5.4, and §5.8. |
| 0.13 | 2026-12-26 | R45 said that every call on WebGPU has at least 10 pairs. The size of the micro-batch is at least 10 there; a call has fewer when fewer pairs are left (plan `2026-12-25-search-ranking`) |
| 0.12 | 2026-12-26 | Plan `2026-12-25-search-ranking`, step S1.10. The promised tests of R45 and R49 exist. R45 says that a call on WebGPU takes at least 10 pairs, as the code does since 2026-12-02. §5.5 repeats the weights of R49 (ADR-0081) instead of "same weights". The status of R17 and R45 names what their tests found: a typed filter acts after the cap, and the blocking `search` holds its snapshot while the reranker works. |
| 0.11 | 2026-12-25 | **One search ([ADR-0105](../adr/0105-a-measurement-names-what-it-measured-and-expires.md), plan `2026-12-25-search-ranking`, step S1.1).** The frozen path (`baseline_config`, `search_first_stage`) ends: R1, R42, R58, R70, and §4.5 name one pipeline, always with a `RankingConfig`. R4 follows the snapshot schema 2 that is in use since SPEC-0002 v2. §4.2 says which depths are in use, and §7 Q1 is resolved: 200, not 80. |
| 0.10 | 2026-12-25 | **ADR-0104 accepted (plan `2026-12-25-common-words-in-search`).** R63: Portuguese and English function words leave a plain query when they are in at least 10% of the passages, and are whole words from 1%; a two- or three-letter prefix that is in very many words becomes a whole word; the 50% rule stays for every other term. |
| 0.9 | 2026-12-08 | Plan `2026-12-08-filename-digit-terms` step S2.3: R42 names [ADR-0086](../adr/0086-filename-digit-terms-and-navigational-rerun.md), which re-ran the ADR-0085 grid on the digit-term filename scorer (SPEC-0006 v0.16 R57) and adopted the `Navigational` row `filename 4 : lexical 1 : dense 1` (visual 1). Adds the unit test `default_fusion_navigational_row_matches_adr_0086` to R42. No other requirement text changed. |
| 0.8 | 2026-12-08 | Plan `2026-12-08-declared-mtimes-and-navigational-fusion` step S2.1: R42 names [ADR-0085](../adr/0085-navigational-filename-fusion-weight.md) (`Proposed`) as the ADR that pre-registers the `Navigational` row sweep of the filename weight. The row itself is unchanged until ADR-0085 records an outcome. No other requirement text changed. |
| 0.7 | 2026-12-07 | **ADR-0083 accepted (delegated, ADR-0029), plan `2026-12-07-search-relevance-funnel-bottlenecks` steps S1.2 / S2.1–S2.4 / S5.2.** Adds R70 (`IdentifierContext` modes `required`/`dropped`/`scored`, high-DF pruning of the context group, short-identifier phrase; `baseline_config` keeps `required`), status `Implemented` with §6.1 test names. R15 now says where the identifier emphasis lives (the class-weight row and the R70 clause). R42's stale "default remains `rrf`" text is corrected to the ADR-0054 default, with the v1 path keeping `rrf`. Records R69, added with ADR-0081 without a changelog row. No other requirement text changed. |
| 0.6 | 2026-12-06 | **Plan `2026-12-06-performance-auto-storage-and-bench-hardening` step S1.2 and Wave 3.** Adds R64 (one hydrate per unique passage id per progressive pass), R65 (lexical and filename retrieved concurrently with the sequential fused result unchanged), R66 (all uncached rerank pairs length-sorted before micro-batching, cache hits excluded), R67 (rolling measured per-pair cost feeding the rerank budget), and R68 (`Reranked` reuses the `Refined` snippet of an unchanged hit). Additive and `Open`; R1–R63 are unchanged and §6.1 gains the five pairing rows. |
| 0.5 | 2026-12-05 | **ADR-0070 accepted (plan `2026-12-05-lexical-query-pruning-and-nfc`).** Adds R63: corpus-adaptive, query-time high-DF pruning for pure flat unquoted FTS5 `OR` expressions (at least two terms, prefix pruning only at four characters or fewer, never prune every term, never alter phrases/Boolean/identifier forms), applied identically to stock and explicit BM25 with no extra search-path SQL. No other requirement text changed. |
| 0.4 | 2026-12-01 | Maintainer decision (ADR-0055): tightened R14 so quoted phrases are strict inclusion constraints; added R59–R62 for strict Boolean query syntax (`AND`, `OR`, `+term`, `-term`, `"phrase"`, `(...)`), clean semantic query text stripping excluded terms, document-level strict candidate gating across all retrievers, and semantic ranking over strictly matching survivors. |
| 0.3 | 2026-12-01 | Records only: section 6.1 now names the test that exists for R17, R35 (`config_resolves_explicit_locations`, `inline_filter_is_applied_before_the_first_ranking_stage`, `dense_calibration_precedes_the_ranking`, `highlight_ranges_are_valid_into_the_hit_snippet`, `pending_jobs_replay_after_a_restart`), as `tools/spec-tests` reports them; no requirement text changed. |
| 0.1 | 2026-11-29 | Initial Draft for WP-4.1, WP-4.2, WP-4.4–WP-4.9 |
| 0.2 | 2026-11-29 | First-review revision: `RankingConfig` moved to `seeky-core` (no reverse re-export); frozen v1 `EngineConfigSnapshot` kept and the ranking version/hash moved to the run record; added the evaluation-only `search_ranked`/`RankingDiagnostics` data path for `seeky-bench` (R58); per-emission stage order with `Reaggregate` and `Snippets`; determinism qualified to fixed component outcomes (R7); exact document-signal normalization formulas (R24/§5.4); `RankingCandidateDepths` with `0 = disabled` and `visual` (R3); dense calibration moved inside the dense retriever before ranking (R35); length corrections off by default (R38); quoted-phrase guarantee scoped to the filtered candidate set (R14); plus the review's non-blocking corrections (error type, version bump on shape change, telemetry stage mapping, config observability, path/ratio rules, vector-hydration skip, S6-over-floor precedence, fallback-similarity key) |
| 0.2 | 2026-11-29 | Delegated acceptance (ADR-0029) after the re-review of v0.2: status set to `Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029)`; the SPEC-0008 reference now links the accepted document (rebase onto `f760a91`); no requirement text changed. Decision log D-0029–D-0033. |
| 0.2 | 2026-11-29 | Maintainer decision (ADR-0036, D-0077): the §6 Q4 row and risk R-b now use the collapsible duplicate rate and family Recall@10 of SPEC-0003-R33; R29 and every requirement text are unchanged. |
| 0.3 | 2026-11-30 | ADR-0051 (Q1 re-run on `sdc-v2` dev): `diversity.enabled` initial value is **false**. The 0.25 floor lost 1.74 points overall [0.82, 2.83] and 12.6 in `mixed_semantic_metadata`; floor 0 tied off; duplicate rate did not improve. `fusion.kind` stays `rrf` (ADR-0003/ADR-0035); the identifier-emphasis candidate measured +4.87 but is not adopted because ADR-0035 decision 3's conditions and the new-index cross-lingual blocker remain open. R42/R51-R54 are unchanged. |
