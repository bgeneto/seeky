# SPEC-0010 — Ranking pipeline: query analysis, retrieval, fusion, document layer, reranking, diversity

| Field | Value |
|---|---|
| Status | Draft |
| Version | 0.1 |
| Owner | Maintainer |
| Phase / work packages | Phase 4 — WP-4.1, WP-4.2, WP-4.4, WP-4.5, WP-4.6, WP-4.7, WP-4.8, WP-4.9 |
| Crates touched | `seeky-search` (stage modules, `RankingConfig`, fusion, document layer, dedupe, rerank orchestration, diversity); `seeky-core` (public ranking and outcome types, `RankingConfig` re-export); `seeky-engine` (wiring, config snapshot, outcome assembly); no schema change (SPEC-0006 owns storage) |
| Governing docs | [vision](../product/vision.md) P1, P3, P4, P5, P7, P8 and §4; [ADR-0003](../adr/0003-hybrid-retrieval-rrf.md); [ADR-0013](../adr/0013-hierarchical-multilingual-retrieval.md); [ADR-0018](../adr/0018-lexical-first-availability.md); [ADR-0019](../adr/0019-single-inference-engine.md); [ADR-0023](../adr/0023-multimodal-ready-engine.md); [ADR-0024](../adr/0024-source-code-indexing-opt-in.md); [ADR-0027](../adr/0027-progressive-reranking-budget.md); [architecture/retrieval-engine.md](../architecture/retrieval-engine.md) §2–§11; [methodology](../benchmarks/methodology.md) §3.1, §5.1, §5.5, §6–§7 |
| Benchmark gates | S1, S2, S3, S4, S5, S6, R3, Q1, Q2, Q4, Q6, Q7; report B3 (WP-4.12) |
| References, does not redefine | [SPEC-0002](SPEC-0002-engine-api.md) §4, §9.4 (request, outcome, telemetry, filter report, config snapshot); SPEC-0002 v2 (WP-4.3: progressive sessions, stage emission, cancellation transport — **not yet written**); [SPEC-0005](SPEC-0005-model-manifest-and-ort-adapter.md) §4.2 (`TextEmbedder`, `CrossEncoderReranker`, `RerankOptions`, `CancelToken`); [SPEC-0006](SPEC-0006-storage-index-backends-and-generations.md) §4.4 (index traits, tagged rankings), §4.5 (`ReadSnapshot`); [SPEC-0011](SPEC-0011-snippet-engine.md) (snippet extraction) |

## 1. Problem and goal

The as-built retrieval path is chunk-level BM25 plus filename matching plus an
exact dense scan, fused with RRF in one `search.rs`, with a fixed `DIM`, no
document layer, no dedupe, no length correction, no reranking, no diversity, and
no cancellation. The architecture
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

Done means: a fixed index, config, and query produce a byte-identical ranked
output on every run, every stage is individually switchable and independently
reported, disabling an optional stage reproduces the previous stage's ordering,
no result list repeats a document, a quoted phrase never disappears between
stages, a filtered-out document never returns, and the pipeline stays inside
S1–S6 on T1 CPU-only.

## 2. Scope

- **In:**
  - The `seeky-search` stage modules and the refactor of the PoC `search.rs`
    behind unchanged golden tests (WP-4.1).
  - `RankingConfig`: one versioned, canonical-JSON, hashed configuration carrying
    every ranking knob (WP-4.1; consumed by SPEC-0002 §9.5.7 and SPEC-0003 R16).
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
  - Typed stage events, typed errors, cancellation polling, privacy rules, and
    the property tests for the invariants (WP-4.1, WP-4.9).
- **Out (and where it is handled instead):**
  - Progressive delivery itself — sessions, stage emission, `SearchSink`
    transport, query-embedding LRU, staleness generations → SPEC-0002 v2
    (WP-4.3). This spec defines the stage results that API emits, not the API.
  - Lexical engine, analyzer, filename index structure, vector store, ANN, and
    quantization → SPEC-0006 (WP-2.5–WP-2.9) and ADR-0030/ADR-0031.
  - Chunking, passage offsets, locators, boilerplate/content-hash **production**
    at index time → SPEC-0008 and SPEC-0007; this spec consumes their recorded
    fields (§4.3).
  - Snippet extraction, sentence segmentation, highlights → SPEC-0011
    (WP-4.10).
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
| SPEC-0010-R1 | The `seeky-search` retrieval path shall be composed of the stage modules in §4.1, each a pure function of an explicit input, and the PoC `search.rs` shall be replaced by them behind the unchanged SPEC-0002 golden tests; `seeky-search` shall contain no SQL, no `rusqlite` type, and no model identifier, dimension, or path constant. | inspection (`cargo tree -p seeky-search`, no SQL string); `golden_lexical` and `golden_hybrid_cpu` pass with the committed snapshot unchanged | Open |
| SPEC-0010-R2 | `RankingConfig` shall be the only place in the engine crates that defines a ranking, fusion, document, dedupe, length, rerank, or diversity knob or its default; every such value shall be read from it, and no module shall carry a private numeric or boolean fallback for one. | inspection of every stage module's constructor; unit `every_ranking_knob_is_threaded_from_config` (a sentinel value per knob must change the corresponding stage output; a knob with no observable effect fails) | Open |
| SPEC-0010-R3 | When a `RankingConfig` value is outside its documented range (§4.2: `k > 0`, `lambda` and ratio or margin fields in `[0, 1]`, depths `≥ 1`, weights finite and `≥ 0`, similarity thresholds in `(0, 1]`, a SimHash Hamming threshold in `0..=64`, a size ratio `≥ 1`), the engine shall return `RankingError::InvalidConfig { field }` before any retrieval, and shall not clamp, panic, or fall back to a default. | unit `out_of_range_config_is_rejected` (one case per field family); unit `config_validation_names_the_field_and_no_content` | Open |
| SPEC-0010-R4 | `RankingConfig` shall carry a `version`, shall render canonical JSON (sorted keys, compact separators, shortest round-trippable numbers, UTF-8, no trailing newline) and a lowercase SHA-256 of those bytes, and the engine's configuration snapshot (SPEC-0002 §9.5.7) and every run record shall expose that version and hash; two runs with the same effective config shall produce the same hash on any OS and architecture, and changing any semantic field shall change it. | unit `ranking_config_hash_is_stable_and_platform_independent`; unit `semantic_ranking_change_changes_hash`; integration `run_record_carries_ranking_config_hash` (test harness assembles the SPEC-0003 §4.9 snapshot) | Open |
| SPEC-0010-R5 | The pipeline shall execute the stages in the fixed order of §5.1 and shall treat the stage set as a closed enum; within one emission (Instant, Hybrid, Refined, Reranked) each executed stage shall be reported at most once and in canonical order, and no stage shall run out of order. | unit `stages_run_in_canonical_order_once_per_emission` (instrumented stage hooks); unit `stage_enum_is_closed` (exhaustive match without a wildcard) | Open |
| SPEC-0010-R6 | Each stage shall return a re-ordering or a subset of its input, plus only the documented additions of §5.1 (a passage's document when a document-level stage runs, and a candidate's cluster representative); no stage shall introduce a retrieval unit that no earlier stage produced from the index. | property `stages_never_invent_units` (seeded synthetic index; every stage's output set ⊆ documented closure of its input) | Open |
| SPEC-0010-R7 | For a fixed index state, `RankingConfig`, and query, the pipeline shall return identical hits, scores, order, and stage counters on every run and process; no wall clock, hash-map iteration order, floating-point reduction order, or thread schedule shall affect the result. | property `ranking_is_deterministic_across_runs` (same query set run twice in one process and once in a fresh process; ordered comparison); unit `score_reduction_order_is_fixed` | Open |
| SPEC-0010-R8 | The pipeline shall order every ranked list by score descending and then by a total-order tie-break of stable IDs (document ID, then passage ID, both ascending as unsigned values), so that no two returned items compare equal. | property `ties_are_broken_by_stable_ids` (all scores forced equal); unit `tie_break_is_total_and_ascending` | Open |
| SPEC-0010-R9 | A returned result list shall contain each document at most once and each `(document, passage)` pair at most once, including after dedupe, reranking, and diversity. | property `no_duplicate_documents_or_passages`; unit `dedupe_and_mmr_preserve_uniqueness` | Open |
| SPEC-0010-R10 | Each stage shall bound its work by the configured depths and caps (§4.2): a retriever shall return at most its requested depth, the document layer shall keep at most `passages_per_document` passages per document in later stages, the reranker shall score at most `max_pairs` pairs, and MMR shall compute at most `n·(n−1)/2` document similarities for a candidate list of `n`. | property `stage_work_is_bounded_by_config` (counting fakes; every bound asserted exactly at the limit) | Open |
| SPEC-0010-R11 | While a `CancelToken` is active, the pipeline shall poll it at every stage boundary and before every unit of reranker or scorer work, shall stop within the S4 budget, and shall return `RankingError::Cancelled` without emitting a partial result or mutating engine state. | unit `cancel_is_polled_at_every_stage_boundary` (instrumented fake stages); unit `cancel_between_rerank_pairs_stops_work`; gate S4 (§6.2) | Open |
| SPEC-0010-R12 | Where an optional stage is disabled by config, the pipeline's output shall equal the previous stage's ordering for the same input, so that every optional stage fails open rather than changing the ranking silently. | property `disabling_each_stage_restores_previous_order` (one case per optional stage: dedupe, length, rerank, diversity) | Open |
| | **Query analysis and routing (WP-4.2)** | | |
| SPEC-0010-R13 | The analyzer shall normalize the query to NFC for matching, shall case-fold and diacritic-fold the keys given to the lexical and filename retrievers, and shall pass the original (unfolded, NFC) query text to the dense retrievers and the reranker. | unit `lexical_keys_are_folded_and_dense_input_is_original`; unit `nfc_normalization_is_applied_once` | Open |
| SPEC-0010-R14 | When the query contains a quoted phrase, the analyzer shall emit it as an exact-phrase constraint, and no later stage (fusion, dedupe, reranking, diversity, per-document limits) shall remove a candidate that satisfies that constraint; such candidates may be reordered. | property `quoted_phrase_matches_survive_every_stage` (synthetic corpus where the phrase match is ranked last by every retriever); integration `quoted_phrase_result_is_never_dropped` | Open |
| SPEC-0010-R15 | When a token is a UUID, a hexadecimal hash of 32, 40, or 64 characters, an invoice- or error-code-like mixed alphanumeric token, a semantic version, an e-mail address, or a path, the analyzer shall mark the query as identifier-bearing and shall emphasize the lexical and filename retrievers for it; the detection shall be a documented, deterministic rule table, not a heuristic whose output depends on the index. | unit `identifier_detection_matches_the_rule_table` (one fixture per rule); unit `identifier_query_emphasizes_lexical_and_filename` | Open |
| SPEC-0010-R16 | When the query contains a file extension (`ext:pdf`, `.pdf`, `report.pdf`), a path separator, or a camel-case or snake-case token, the analyzer shall mark it filename-like and shall emphasize the filename retriever; filename-like queries shall never be routed to a stage set that omits filename retrieval. | unit `filename_like_detection_matches_the_rule_table`; unit `filename_query_keeps_filename_retriever` | Open |
| SPEC-0010-R17 | When the query contains an inline filter (`ext:`, `in:`, an ISO-8601 date or date range, or a Portuguese or English relative date expression of §5.2), the analyzer shall remove the filter tokens from the text sent to every retriever, shall build the corresponding `MetadataFilter` (SPEC-0002 §9.4.3), and the pipeline shall pass it to every enabled retriever as a pushdown or post-filter before that retriever's depth cap. | unit `inline_filters_are_removed_from_retriever_text`; unit `inline_filter_reaches_every_retriever_before_cap` (counting fake backends record the filter and the limit) | Open |
| SPEC-0010-R18 | Date expressions shall resolve deterministically against a caller-supplied `now` in UTC, shall accept ISO-8601 absolute dates and ranges plus the Portuguese and English relative forms listed in §5.2, and shall leave an ambiguous numeric date (`03/04/2025`) as literal query text rather than guessing; the resolver shall never read the wall clock. | property `date_resolution_depends_only_on_supplied_now` (same query, different system clock, same filter); unit `relative_dates_pt_and_en_resolve_to_expected_ranges` (table); unit `ambiguous_numeric_date_stays_literal` | Open |
| SPEC-0010-R19 | The analyzer shall assign exactly one query class from `navigational`, `identifier`, `conceptual`, or `mixed` by the deterministic rules of §5.2, shall record it in the ranking outcome, and shall use it to choose the stage budget; a class shall only shorten work (stop after Instant or Hybrid, or skip reranking), never enable a stage the class forbids. | unit `query_class_assignment_table` (one fixture per class); unit `navigational_class_may_stop_after_instant`; unit `class_never_enables_a_forbidden_stage` | Open |
| SPEC-0010-R20 | No stage shall reintroduce a document excluded by the request's metadata filter: a filtered-out document shall not appear in any stage output, dedupe cluster, or diversity selection, even when it is the duplicate representative or the highest-scoring item. | property `filters_are_honored_by_every_stage` (fake backends ignore the filter for one case, then the pipeline's post-filter must still hold); unit `dedupe_never_resurrects_filtered_document` | Open |
| SPEC-0010-R21 | Query analysis shall be total and bounded: it shall not panic or return an error for any UTF-8 query up to 4,096 bytes, malformed filter syntax shall stay literal text or yield a typed `RankingError::InvalidQueryFilter`, and analysis shall complete within 1 ms p95 for queries of at most 512 bytes on T1. | property `analysis_never_panics_on_arbitrary_utf8` (proptest over Unicode categories and truncated byte sequences); microbenchmark `query_analysis_under_one_millisecond`; unit `malformed_filter_is_typed_or_literal` | Open |
| SPEC-0010-R22 | When a routing rule is enabled, the benchmark shall report every query category and language slice separately, and a rule that regresses any category beyond the Q2 tolerance shall be removed rather than kept. | gate Q2 per category (§6.2); report row per class and category in the WP-4.2 report | Open |
| | **Document layer (WP-4.4)** | | |
| SPEC-0010-R23 | After fusion, the pipeline shall group passage candidates by document, shall keep at most `passages_per_document` passages per document for later stages, ordered by the fused passage score with the R8 tie-break, and shall record how many passages were dropped by the cap. | unit `document_cap_keeps_top_passages`; unit `cap_drops_are_counted` | Open |
| SPEC-0010-R24 | The document score shall be the configured weighted sum of the signals in §4.3 (`p_max`, `p_topk` with configurable `k`, `coverage`, `title`, `consensus`, `length_prior`), each normalized to `[0, 1]` (consensus by the number of enabled retrievers), with weights from `RankingConfig`, computed in a fixed reduction order, and shall never use a signal that the config disables. | unit `document_score_matches_reference_formula` (hand-computed fixture); property `document_score_is_bounded_and_monotone_in_each_weight` | Open |
| SPEC-0010-R25 | `consensus` shall count the distinct retriever kinds and channels whose tagged ranking surfaced the document, `coverage` shall be the fraction of analyzed content terms matched in at least one of the document's candidate passages and shall be capped at 1, and `title` shall be the filename retriever's score for the document's ordinal-0 passage or 0 when filename retrieval did not surface it. | unit `consensus_counts_distinct_retrievers`; unit `coverage_matches_analyzed_terms_and_is_capped`; unit `title_signal_is_zero_without_filename_hit` | Open |
| SPEC-0010-R26 | Every document-layer signal shall be individually disableable by config, and the ablation report shall state each signal's measured contribution on the dev split; disabling a signal shall change only the document score and its descendants, never retrieval recall. | unit `each_signal_can_be_disabled_independently` (one case per signal); gate Q1/Q2 report (WP-4.4 ablation) | Open |
| SPEC-0010-R27 | The document ordering shall be deterministic for a fixed config and candidate set, and when the candidate list is truncated the outcome's depth report shall say so using the SPEC-0002 §9.4.1 semantics rather than a new flag. | property `document_order_is_deterministic`; unit `truncation_sets_candidate_cap_reached` | Open |
| | **Near-duplicate detection and collapsing (WP-4.5)** | | |
| SPEC-0010-R28 | Documents whose recorded content hash is equal shall be collapsed to one canonical result, and the canonical member shall be chosen by fused document score, then by indexed modified time (newest first), then by shallowest relative path, then by document ID ascending. | unit `exact_duplicates_collapse_to_one_result`; unit `canonical_choice_order_is_score_freshness_path_id` (all three ties present) | Open |
| SPEC-0010-R29 | Where the index records a 64-bit SimHash for a document, the pipeline shall collapse documents whose Hamming distance is at or below `dedupe.simhash_hamming_threshold`, only within the same file extension and with a size ratio at or below `dedupe.max_size_ratio`, and shall never collapse a pair whose recorded version-group or labeled duplicate-cluster identity differs. | unit `simhash_within_threshold_collapses`; unit `simhash_below_threshold_does_not_collapse`; unit `collapse_never_crosses_extension_or_size_ratio`; unit `version_group_members_never_collapse` (labeled contract-version fixture) | Open |
| SPEC-0010-R30 | Where the index records no content hash or SimHash for a document (an index built before WP-3.2), the pipeline shall treat that document as unique, shall count it, and shall not fail or guess. | unit `missing_digest_is_treated_as_unique_and_counted` | Open |
| SPEC-0010-R31 | The pipeline shall dedupe passages by recorded passage content hash and, where both passages have a vector in the active text generation, by cosine at or above `dedupe.passage_cosine_threshold`, keeping the best-scored member; passage dedupe shall be idempotent. | property `passage_dedupe_is_idempotent` (apply twice, same list); unit `passage_cosine_threshold_is_enforced` | Open |
| SPEC-0010-R32 | A passage whose content hash occurs in at least `dedupe.boilerplate_df_threshold` distinct documents shall have its score multiplied by `dedupe.boilerplate_factor` (default below 1) and shall never be removed by this rule. | unit `boilerplate_passage_is_down_weighted_not_removed`; property `boilerplate_down_weight_never_increases_score` | Open |
| SPEC-0010-R33 | A collapsed alternate shall not be returned as a result, shall remain reachable through the duplicate-cluster indicator carried on its canonical result, and the outcome shall report collapsed counts by reason (exact, near, passage, boilerplate). | unit `collapsed_alternates_are_hidden_and_reachable`; unit `collapse_counts_are_reported_by_reason` | Open |
| | **Length-bias correction (WP-4.6)** | | |
| SPEC-0010-R34 | BM25 parameters `k1` and `b` shall be read from config per analyzer family and passed to the lexical backend with the query; no analyzer or backend default shall override them. | unit `bm25_parameters_reach_the_lexical_query` (fake backend records them); inspection: no `1.2`/`0.75` literal in `seeky-search` outside `config.rs` | Open |
| SPEC-0010-R35 | When a passage has fewer than `length.dense_min_tokens` tokens, the pipeline shall multiply its dense score by the configured length-bucket factor for that passage's bucket, and shall apply no factor to filename or lexical scores. | unit `short_passage_dense_score_is_calibrated`; unit `long_passage_scores_are_unchanged` | Open |
| SPEC-0010-R36 | When a passage's cross-encoder score is integrated, the pipeline shall apply the configured length-bucket calibration for the passage's token bucket before re-aggregation. | unit `rerank_scores_are_calibrated_per_length_bucket` | Open |
| SPEC-0010-R37 | The document score shall include the `length_prior` term of §5.4 computed from the document's token count, `length.reference_tokens`, and `length.prior_gamma`, clamped to `[0, 1]`. | unit `length_prior_matches_reference_curve` (table of token counts) | Open |
| SPEC-0010-R38 | The length evaluation shall report length-bias error per length bucket for the configured pipeline and for each correction disabled, and no correction shall be enabled by default unless its ablation shows a gain without a Q2 regression. | gate/report row (§6.2, B3 and WP-4.6 report); unit `length_report_has_one_row_per_bucket` | Open |
| SPEC-0010-R39 | No correction shall produce a non-finite or negative score; a correction that would do so shall be treated as a defect and surfaced as `RankingError::NonFiniteScore`, never silently clamped. | unit `correction_keeps_scores_finite_and_non_negative`; unit `non_finite_correction_is_typed_error` | Open |
| | **Fusion (WP-4.7 integration; baseline ADR-0003)** | | |
| SPEC-0010-R40 | Fusion shall accept a variable-length list of tagged first-stage rankings (retriever kind, channel, modality), shall compute `Σ w_r / (k + rank_r)` per unit with `k` and `w_r` from config (baseline `k = 60`, equal weights, ADR-0003), and shall use only ranks and configured weights, never a raw retriever score. | unit `rrf_matches_reference_values` (hand-computed); property `rescaling_a_retriever_score_changes_nothing`; `golden_lexical`, `golden_hybrid_cpu` unchanged | Open |
| SPEC-0010-R41 | Fusion shall never compare, add, average, or normalize-and-compare raw scores from two different rankings or modalities; a challenger that needs normalized scores shall normalize per ranking before any cross-ranking operation and shall be labeled as such in its outcome tags. | inspection of `fuse.rs` (no cross-ranking arithmetic on `Scored::score`); property `fusion_uses_ranks_not_raw_scores` (extends the SPEC-0006 R30 test to the challenger strategies) | Open |
| SPEC-0010-R42 | The fusion strategy shall be selected by config from the closed set `rrf`, `weighted_rrf`, `convex`, `query_class_weighted`; the default shall remain `rrf` with equal weights until the WP-4.7 report and, if a challenger wins, an ADR supersedes ADR-0003 for this decision. | unit `fusion_strategy_enum_is_closed`; inspection: default is `rrf` with unit weights and the ADR-0003 citation is present in `config.rs` | Open |
| SPEC-0010-R43 | Fusion shall preserve each unit's per-retriever ranks and retriever tags for diagnostics and result tags, and shall collapse a unit that appears twice in one ranking by keeping its best rank and counting the duplicate. | unit `fused_unit_keeps_per_retriever_ranks`; unit `duplicate_unit_in_one_ranking_keeps_best_rank` | Open |
| | **Reranker integration (WP-4.8; budget ADR-0027)** | | |
| SPEC-0010-R44 | The pipeline shall select reranking pairs as the best `rerank.passages_per_document` (1–2) passages of the top `rerank.documents` documents, shall never request more than `rerank.max_pairs` pairs in one call, and shall keep a configured floor of at least 10 pairs when enough candidates exist (ADR-0027 decision 3). | unit `pair_selection_takes_best_passages_of_top_documents`; property `pair_count_respects_max_and_floor` | Open |
| SPEC-0010-R45 | The reranker shall be invoked through `CrossEncoderReranker::score_pairs` with `RerankOptions` carrying the token budget and micro-batch size from config, and the pipeline shall not hold a store read snapshot, database lock, or writer lock across that call (SPEC-0006 R10). | unit `rerank_call_uses_configured_options`; inspection: the snapshot is dropped before reranking; integration `search_completes_while_reranker_holds_a_barrier` (no sleeps) | Open |
| SPEC-0010-R46 | Where the query class is navigational or identifier and the leading exact filename hit has a confidence margin above `rerank.skip_margin`, the pipeline shall skip reranking for that query and record the skip; a skipped rerank shall leave the Refined ordering as the final ordering. | unit `confident_navigational_query_skips_rerank`; unit `skip_reason_is_recorded` | Open |
| SPEC-0010-R47 | The pipeline shall cache reranker scores per `(query hash, passage content hash, active reranker variant)` in a bounded LRU of `rerank.cache_capacity`, shall reuse a cached score instead of calling the model, and shall never persist or log the key material. | unit `rerank_cache_hit_avoids_inference` (counting fake reranker); unit `rerank_cache_evicts_at_capacity`; unit `rerank_cache_key_never_appears_in_logs` | Open |
| SPEC-0010-R48 | If the reranker is absent, returns a typed error, exceeds the adaptive latency budget, or is cancelled, then the pipeline shall keep the previous ordering, emit a typed `Degraded` event naming the reranker stage and reason, and return a successful result. | unit `absent_reranker_keeps_refined_order`; unit `reranker_error_fails_open_with_typed_event`; unit `slow_reranker_is_abandoned_without_error` (fake clock/signal, no sleeps) | Open |
| SPEC-0010-R49 | When reranked scores arrive, the pipeline shall re-aggregate document scores with the same aggregation contract and the same disabled signals, shall re-run diversity for the reranked emission, and shall let the reranked ordering replace the previous one without blocking it. | unit `reaggregation_uses_same_signals_and_weights`; integration `reranked_order_replaces_refined_order` | Open |
| SPEC-0010-R50 | The pipeline shall never send a visual unit to the cross-encoder or any text scorer, and shall not rerank visual results; with a visual channel present, text and visual rankings remain separate inputs to fusion. | unit `visual_units_are_never_reranked` (fake visual ranking + fake reranker records inputs); inspection (ADR-0023 decision 1) | Open |
| | **Diversity and final limits (WP-4.9)** | | |
| SPEC-0010-R51 | Diversity shall select results with MMR `λ·rel(d) − (1−λ)·max sim(d, selected)` using `diversity.lambda` (initial 0.8), document vectors (mean of the document's passage vectors) when the active generation has them, and the configured fallback similarity when it does not; `rel` shall be the min-max normalized document score over the current candidate list. | unit `mmr_matches_reference_selection` (hand-computed 4-document fixture); unit `mmr_uses_vector_similarity_when_available`; unit `mmr_falls_back_without_vectors` | Open |
| SPEC-0010-R52 | MMR shall never select a document whose normalized relevance is below `diversity.min_rel_ratio` times the best candidate's relevance; when the pool is exhausted, the list shall be shorter than the requested depth rather than padded, and the outcome shall report the shortfall. | unit `mmr_never_selects_below_relevance_floor`; unit `mmr_returns_short_list_instead_of_padding` | Open |
| SPEC-0010-R53 | The final result shall show at most `diversity.passages_per_document` (initial 3) passages per document, and a further passage shall be shown only when it covers a query aspect not already covered by the shown passages. | unit `per_document_passage_limit_is_enforced`; unit `additional_passage_requires_new_aspect` | Open |
| SPEC-0010-R54 | Diversity shall be deterministic for a fixed config and candidate list, and when diversity is disabled the final ordering shall equal the reranked (or Hybrid) ordering exactly. | property `mmr_is_deterministic`; property `disabled_diversity_preserves_previous_order` | Open |
| | **Events, errors, privacy, and configuration ownership (WP-4.1, WP-4.9)** | | |
| SPEC-0010-R55 | Each executed stage shall emit one typed stage event carrying the stage, items in, items out, duration, and the configured switch that produced it; no event, span, or error shall contain query text, a query hash, passage or document text, a title, a file name, a root or file path, or a data-directory path. | unit `stage_events_are_typed_and_complete`; unit `ranking_spans_and_errors_contain_no_sentinels` (capturing subscriber, sentinel corpus) | Open |
| SPEC-0010-R56 | The pipeline shall fail only through the typed `RankingError` variants of §4.4, shall have no free-text catch-all variant, shall never emit a NaN or infinite score, and shall not panic on malformed index data, a backend contract violation, or a malformed config. | unit `non_finite_backend_score_is_typed_error`; property `pipeline_never_panics_on_malformed_inputs` (arbitrary scores, empty rankings, missing digests, out-of-range ranks); inspection of the enum | Open |
| SPEC-0010-R57 | Every initial value in §4.2 shall name its owner in that table, and no default shall change without the owner's report and, where the change sets a rule or replaces ADR-0003/ADR-0027, an ADR that cites it. | inspection of §4.2 against `config.rs` defaults; review of any default change in a PR | Open |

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
config.rs
outcome.rs
```

`pipeline.rs` is the only place that knows the stage order; every other module
exposes one entry point with explicit inputs and returns the output type of §4.3.
`query/` and `fuse.rs` are hardware-free and allocation-bounded; the modules never
read the clock except to stamp durations in events.

### 4.2 `RankingConfig` (in `seeky-search`, re-exported by `seeky-core`)

One struct, one version, canonical JSON, hashed into the run (R3, R4). Values
below are the **initial** values the architecture gives
([retrieval-engine.md](../architecture/retrieval-engine.md) §9); `as built`
marks the v1 value where the implementation differs and the owner that must
change it. Every owner is a report; a value that sets a rule needs an ADR.

```rust
pub struct RankingConfig {
    pub version: u32,                    // 1; bump on a shape change, never on a value change
    pub candidate: CandidateDepths,      // filename, lexical, dense, visual (pack only)
    pub fusion: FusionConfig,            // kind, k, weights, per-class weights
    pub document: DocumentConfig,        // enabled, passages_per_document, k for p_topk, signal weights
    pub dedupe: DedupeConfig,            // enabled, simhash threshold, passage cosine, boilerplate df/factor
    pub length: LengthConfig,            // bm25 k1/b, dense min tokens, buckets, prior reference/gamma
    pub rerank: RerankConfig,            // enabled, documents, passages_per_document, token_budget,
                                         // max_pairs, micro_batch, skip_margin, cache_capacity,
                                         // latency_budget_ms
    pub diversity: DiversityConfig,      // enabled, lambda, min_rel_ratio, passages_per_document, metric
    pub snippets: SnippetConfig,         // enabled, engine (SPEC-0011 owns the fields it adds)
    pub query: QueryConfig,              // filters enabled, date locales (pt, en), class rules
}
```

| Field | Initial value | As built (v1) | Owner |
|---|---|---|---|
| `candidate.filename` | 40 | 40 | WP-4.7 / WP-2.8 report |
| `candidate.lexical` | 200 (architecture §4) | 80 | WP-4.7 report |
| `candidate.dense` | 200 (architecture §4) | 80 | WP-4.9/WP-4.7 report; ANN in WP-8.1 |
| `candidate.visual` | 50 | not deployed | SPEC-0016 / Phase 10 |
| `fusion.kind` | `rrf` (ADR-0003) | `rrf` | WP-4.7 report + ADR |
| `fusion.k` | 60 | 60 | WP-4.7 report + ADR |
| `fusion.weights` | all 1.0 | all 1.0 | WP-4.7 report |
| `document.enabled` | true | false (no document layer) | WP-4.4 report |
| `document.passages_per_document` | 8 | — | WP-4.4 report |
| `document.topk_k` | 3 | — | WP-4.4 report |
| `document.weights` | `p_max 1.0, p_topk 1.0, coverage 1.0, title 1.0, consensus 1.0, length 1.0` (provisional equal start) | — | WP-4.4 report |
| `dedupe.enabled` | true | false | WP-4.5 report (gate Q4) |
| `dedupe.simhash_hamming_threshold` | unset → dedupe off until tuned | — | WP-4.5 report |
| `dedupe.max_size_ratio` | 1.5 (conservative guard against merging differently sized files) | — | WP-4.5 report |
| `dedupe.passage_cosine_threshold` | unset → rule off until tuned | — | WP-4.5 report, per embedder |
| `dedupe.boilerplate_df_threshold` | 8 | — | WP-4.5 report |
| `dedupe.boilerplate_factor` | 0.5 | — | WP-4.5 report |
| `length.bm25_k1` / `bm25_b` | 1.2 / 0.75 | backend default | WP-4.6 report, per analyzer |
| `length.dense_min_tokens` | 8 | — | WP-4.6 report |
| `length.buckets` | `32, 64, 128, 256, 512, 1024, 2048` tokens, factor 1.0 each | — | WP-4.6 report |
| `length.reference_tokens` / `prior_gamma` | 1000 / 0.1 | — | WP-4.6 report |
| `rerank.enabled` | true when a reranker is provisioned (ADR-0027) | false | WP-4.8 report (gate Q6) |
| `rerank.documents` | 30 | — | WP-4.8 report (S6 cap, floor 10 pairs) |
| `rerank.passages_per_document` | 2 | — | WP-4.8 report |
| `rerank.token_budget` | 192 | — | WP-4.8 report |
| `rerank.max_pairs` | 60 (30 × 2) | — | WP-4.8 report |
| `rerank.micro_batch` | 4 | — | SPEC-0005 R13 default |
| `rerank.skip_margin` | unset → never skip until tuned | — | WP-4.8 report |
| `rerank.cache_capacity` | 1024 | — | WP-1.6 report (S6) |
| `rerank.latency_budget_ms` | S6 remainder, computed at runtime | — | WP-4.8 report |
| `diversity.enabled` | true | false | WP-4.9 report (gate Q7) |
| `diversity.lambda` | 0.8 | — | WP-4.9 report |
| `diversity.min_rel_ratio` | 0.25 (provisional; see §7 Q4) | — | WP-4.9 report |
| `diversity.passages_per_document` | 3 | — | WP-4.9 report |
| `snippets.enabled` | true | true | SPEC-0011 / WP-4.10 |
| `query.date_locales` | `["pt", "en"]` | — | this spec; a new locale needs a spec change |

Notes:

- **Not in `RankingConfig`:** the lexical analyzer, tokenizer and stemmer
  (ADR-0030), the filename backend structure (ADR-0031), the vector index and
  quantization (WP-2.9), model identity, chunker, and embedding recipe. Those are
  generation and build-key inputs (SPEC-0006 §4.3) and are hashed through the
  store/config snapshot, not duplicated here.
- `candidate.lexical`/`dense` show the as-built 80 against the architecture's 200.
  The as-built value stays until a report changes it (WP-4.7 owns the interaction
  of depth with fusion and latency); §7 Q1 records the discrepancy.
- A field family marked "unset" is a typed absence, not a zero: the rule is off
  and the stage reports `disabled` rather than applying a guessed threshold.
- `version` changes only when the JSON shape changes (a field added, removed, or
  retyped). A shape change bumps SPEC-0002's snapshot `schema_version` too (v2,
  WP-4.3) and makes old config hashes incomparable; `seeky-bench` already rejects
  a mismatched index sidecar (SPEC-0003 R17).

### 4.3 Types (in `seeky-core`, re-exported by `seeky-search`)

```rust
pub struct QueryAnalysis {
    pub normalized: String,          // NFC, original case, filter tokens removed
    pub lexical_keys: Vec<String>,   // folded terms for lexical/filename
    pub phrases: Vec<String>,        // exact-phrase constraints, NFC, original case
    pub identifiers: Vec<String>,
    pub filename_like: bool,
    pub filters: Option<MetadataFilter>,           // SPEC-0002 §9.4.3
    pub filter_syntax: Vec<FilterFragment>,        // what was removed, for diagnostics
    pub class: QueryClass,                          // Navigational | Identifier | Conceptual | Mixed
    pub stage_budget: StageBudget,
}

pub struct FilterFragment { pub kind: FilterKind, pub text_span: (u32, u32) }

pub enum QueryClass { Navigational, Identifier, Conceptual, Mixed }

pub struct StageBudget { pub max_stage: MaxStage, pub rerank_allowed: bool }
pub enum MaxStage { Instant, Hybrid, Refined }

pub struct DocumentSignals {
    pub p_max: f32, pub p_topk: f32, pub coverage: f32,
    pub title: f32, pub consensus: u32, pub length_prior: f32,
}

pub struct DedupeReport {
    pub exact_collapsed: usize, pub near_collapsed: usize,
    pub passage_collapsed: usize, pub boilerplate_down_weighted: usize,
    pub missing_digest: usize,
}

pub struct RankingOutcome {
    pub hits: Vec<RankedHit>,             // passage-level, deduped, ordered
    pub documents: Vec<RankedDocument>,   // document-level view
    pub config_version: u32,
    pub config_hash: String,
    pub analysis: QueryAnalysis,
    pub signals: Vec<(DocId, DocumentSignals)>,
    pub dedupe: Option<DedupeReport>,
    pub rerank: RerankOutcome,            // Skipped{reason} | Applied{ pairs } | Degraded{ reason }
    pub stages: Vec<StageEvent>,
    pub shortfall: Option<usize>,         // R52
}

pub struct RankedDocument {
    pub doc_id: DocId, pub score: f32,
    pub passage_ids: Vec<PassageId>,      // shown passages, R53
    pub cluster: Option<DuplicateCluster>,// R33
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
pub enum SkipReason { QueryClass, ConfidentFilename, NoPairs, NoModel }

pub struct DuplicateCluster { pub canonical: DocId, pub alternates: Vec<DocId>, pub reason: CollapseReason }
pub enum CollapseReason { Exact, NearDuplicate, VersionGroup, Passage }
```

`RankingOutcome` is engine-internal; the SPEC-0002 v2 payload is built from it
and does not expose these fields wholesale. `DocumentSignals` and `DedupeReport`
are evaluation diagnostics: they are returned to `seeky-bench` only and never
logged (R55).

### 4.4 Errors and events

```rust
#[derive(Debug, thiserror::Error)]
pub enum RankingError {
    #[error("invalid config: {field}")]                 InvalidConfig { field: &'static str },
    #[error("invalid query filter: {kind}")]            InvalidQueryFilter { kind: FilterKind },
    #[error("non-finite score from {retriever}")]       NonFiniteScore { retriever: &'static str },
    #[error("cancelled")]                               Cancelled,
    #[error("index error: {0}")]                        Index(#[from] seeky_core::IndexError),
    #[error("store error: {0}")]                        Store(#[from] seeky_store::Error),
}

pub struct StageEvent {
    pub emission: Emission,           // Instant | Hybrid | Refined | Reranked (v2 owns the transport)
    pub stage: RankingStage,          // Analyze|Retrieve|Fuse|Document|Dedupe|Length|Rerank|Diversify
    pub switch: StageSwitch,          // Enabled | DisabledByConfig | SkippedByQueryClass
    pub items_in: Option<u64>, pub items_out: Option<u64>,
    pub duration_ns: u64,
}

pub enum Emission { Instant, Hybrid, Refined, Reranked }
pub enum StageSwitch { Enabled, DisabledByConfig, SkippedByQueryClass }
pub enum RankingStage { Analyze, Retrieve, Fuse, Document, Dedupe, Length, Rerank, Diversify }

pub enum RankingEvent {
    Stage(StageEvent),
    Degraded { stage: RankingStage, reason: DegradeReason },
}

pub enum DegradeReason { RerankerAbsent, RerankerError, RerankerBudget, Cancelled, NoVectors, MissingDigest }
```

`Cancelled` is returned to the engine, which maps it to the SPEC-0002 v2
cancellation outcome; it is not a user-visible error. `Degraded` is
informational (R48, R51). There is no catch-all variant (R56).

`RankingEvent` is an in-crate signal: the engine consumes it, adds stage timings
to telemetry (SPEC-0002 §9.4.5), and SPEC-0002 v2 decides what reaches the shell.
The `Emission` labels attribute a stage pass to a progressive update; they do not
define the update itself.

### 4.5 Wiring

- `Engine::search_with` (SPEC-0002 §9.4.2) builds one `RankingConfig` at open
  time from engine settings, passes it by reference, and assembles
  `SearchOutcome` from `RankingOutcome`; no ranking logic lives in
  `seeky-engine`.
- `EngineConfigSnapshot` (SPEC-0002 §9.5.7) gains the ranking keys of §4.2 under
  `search` (kept keys keep their names and meaning); the `schema_version` bump
  that accompanies the new keys is SPEC-0002 v2's (WP-4.3).
- `seeky-bench` reads `RankingOutcome` through `search_with`; it never calls a
  stage module directly, so an evaluation measures the shipped pipeline.

## 5. Behavior details

### 5.1 Stage order

```text
analyze ─► retrieve(filename ∥ lexical) ─► [Instant boundary]
        ─► retrieve(dense) ─► fuse ─► document(group, passage-dedupe, aggregate,
                                             exact+near collapse, length)
        ─► [Hybrid boundary]
        ─► diversify ─► snippets ─► [Refined boundary]
        ─► rerank(bounded, fail-open) ─► aggregate ─► diversify
        ─► [Reranked boundary]
```

The brackets are the emission points of SPEC-0002 v2 (WP-4.3); this spec defines
the stage outputs, not their transport. Ordering rules:

- Instant includes analysis, filename, lexical, and grouping only; it applies no
  dense retrieval, no fusion, and no document scoring.
- Hybrid adds dense retrieval, fusion, the full document layer (aggregation,
  exact and near-duplicate collapse, length correction). Passage dedupe runs
  here, before aggregation consumes the score, so a collapsed passage cannot
  contribute twice to `p_topk`.
- Refined adds diversity and snippets over the current ordering (ADR-0027
  decision 1 keeps reranking out of S3).
- The reranked pass re-aggregates and re-diversifies, then replaces the Refined
  ordering (ADR-0027 decision 1). A reranked pass never re-runs retrieval and
  never re-opens a snapshot.
- `stage_budget.max_stage` may cut the pass short (R19): `Instant` stops after
  the Instant boundary, `Hybrid` after the Hybrid boundary. `rerank_allowed =
  false` skips the reranked pass even when the stage budget reaches Refined.

### 5.2 Query analysis rules

Normalization: NFC; matching uses case folding plus diacritic folding on a copy;
the original NFC query is what the embedder and reranker see (R13). Whitespace
runs collapse to one space in `normalized`; quoted content keeps its inner
spacing.

Quoted phrases: a `"…"` pair (or a `“…”` pair) delimits a phrase; an unbalanced
quote is literal text. A phrase is an exact constraint; it is also passed to the
lexical backend as a phrase query when the backend reports phrase support.

Identifier rules (each is a deterministic pattern over the NFC token, ASCII-case
insensitive where noted):

| Rule | Pattern |
|---|---|
| UUID | `8-4-4-4-12` hexadecimal groups |
| Hash | 32, 40, or 64 hexadecimal characters |
| Code | a token with at least one digit and one letter, length 4–32, no spaces, not a date |
| Version | `v?<digits>.<digits>(.<digits>)?(-<alnum>)?` |
| E-mail | local `@` domain with a dot, no spaces |
| Path | contains `/` or `\` and at least one separator-delimited component |

Filename-like: a recognised extension token (`.pdf`, `ext:pdf`), a path
separator, or an identifier-shaped token in `camelCase`, `PascalCase`, or
`snake_case`. Extension recognition uses the extension set recorded in the index
metadata, never a hardcoded list (P8).

Inline filters:

| Form | Effect |
|---|---|
| `ext:pdf`, `ext:pdf,docx` | `MetadataFilter.extensions` |
| `in:Reports/2024`, `in:"annual reports"` | `MetadataFilter.folder` (resolved against registered roots; a prefix that matches no root or more than one root is `InvalidQueryFilter`) |
| `2024-03-01`, `2024-03-01..2024-06-30` | `modified_after_ns` / `modified_before_ns` (ISO-8601, UTC; the range end is exclusive, matching SPEC-0002 §9.4.3) |
| pt: `hoje`, `ontem`, `anteontem`, `esta semana`, `semana passada`, `este mês`, `mês passado`, `este ano`, `ano passado`, `últimos N dias` | the corresponding range, resolved against the supplied `now` |
| en: `today`, `yesterday`, `this week`, `last week`, `this month`, `last month`, `this year`, `last year`, `last N days` | same |

Relative ranges are computed in UTC: "today" is `[00:00, next 00:00)`, "this
week" starts Monday, "this month" is the calendar month, "last N days" is
`[now − N days, now]`. Locale words match case- and diacritic-insensitively
(`mês`, `mes`). Ambiguous numeric dates are literal (R18). Filter syntax is
removed from `normalized` only when it parses; an unparsable `ext:` value is an
`InvalidQueryFilter`, while an unrecognised prefix such as `foo:bar` stays text.

Query class:

| Class | Assigned when | Stage budget |
|---|---|---|
| `Identifier` | any identifier rule matched and no quoted phrase | Instant + Hybrid; rerank skipped (exact-match query) |
| `Navigational` | filename-like, or a known-item shape (`"<name> <ext>"`), or a single quoted phrase with ≤ 3 terms | Instant + Hybrid + Refined; with a confident filename hit above `rerank.skip_margin` the budget may stop after Instant and reranking is skipped (R46) |
| `Conceptual` | ≥ 4 analyzed content terms, no identifier, no filename-like token | full budget including rerank |
| `Mixed` | anything else (for example a conceptual query with `ext:pdf`) | full budget; fusion weights may be class-specific |

Rules are ordered: the first matching row wins. Every rule and threshold is
recorded in `RankingConfig.query.class_rules`; WP-4.2 owns the values and the
per-category report (R22).

### 5.3 Fusion

`RRF(u) = Σ_r w_r / (k + rank_r(u))` where `rank_r(u)` is 1-based and `k`, `w_r`
come from config. A unit absent from a ranking contributes 0 for that ranking.
`weighted_rrf` uses per-retriever weights; `convex` normalizes each ranking's
scores to `[0, 1]` per ranking (min-max) before the weighted sum;
`query_class_weighted` applies a per-class weight table on top of RRF. The three
challengers exist as selectable strategies but the default is `rrf` with equal
weights (R42). Floating-point reduction is over rankings in the fixed order
filename, lexical, dense, sparse, visual, then by unit ID, so the sum is
bit-stable.

### 5.4 Document layer

`coverage` uses the analyzed content terms (folded lexical keys minus stopwords
recorded by the analyzer of the active lexical generation) and counts a term as
matched when it occurs in any of the document's capped candidate passages; the
denominator is the number of content terms, so `coverage ∈ [0, 1]`.

`length_prior(d) = clamp(1 − γ · max(0, ln(1 + tokens(d)) / ln(1 + ref) − 1), 0, 1)`
with `tokens(d)` the sum of the document's passage token counts, `ref =
length.reference_tokens`, `γ = length.prior_gamma`.

After aggregation, documents whose recorded content hash is equal collapse to the
best canonical member, which contributes its signals; alternates are removed and
attached to the cluster (R28). Near-duplicate collapse runs after exact collapse
over the score-ordered candidate documents, so the canonical representative of a
near cluster is the best-scoring member. Boilerplate down-weighting applies to
passage scores before aggregation and again after reranking (the reranker's score
is the input there).

Aggregation is computed once per pass; weights come from config; disabled signals
are omitted from both the sum and the diagnostic report.

### 5.5 Reranking

Pair selection: for the top `rerank.documents` documents after the Hybrid
aggregation (or after diversity when diversity already ran), take the best
`rerank.passages_per_document` passages each, order pairs by document rank then
passage rank, and truncate to `rerank.max_pairs`. `max_pairs` must be at least
10 when at least 10 eligible pairs exist (R44). The token budget is passed as
`RerankOptions.max_pair_tokens` and clamped by SPEC-0005 R13 to the manifest.

Adaptive budget: start from `rerank.latency_budget_ms` (the S6 remainder at the
moment reranking starts, computed from the stage clock), reduce the pair count by
whole micro-batches when the measured per-pair time of the current call predicts
an overrun, and abandon the call when the remaining budget is below one
micro-batch. The recorded `RerankOutcome` says how many pairs were scored and
whether the budget reduced them.

Score cache: an LRU keyed by `(SHA-256 of NFC query bytes, passage content hash,
reranker variant identity)`. Entries are process-local; nothing is persisted,
and the key never reaches a log, span, or event (R47, R55).

Fail-open: absent model, typed inference error, budget exhaustion, or
cancellation keeps the previous ordering, emits `Degraded`, and returns success
(R48). A cancelled rerank still returns `Cancelled` from the whole pass when the
token was set for the whole query (R11); a per-call abandonment that the outer
request did not ask for is `Degraded`, not `Cancelled`.

### 5.6 Diversity

MMR runs over the current candidate documents. `rel` is min-max normalized over
that list (all-equal scores normalize to 1.0). `sim` is cosine between document
vectors (mean of the document's passage vectors in the active text generation),
clamped to `[0, 1]`; without vectors, `sim` is the Jaccard similarity of the
documents' passage-shingle sets (configurable fallback, no new dependency). The
selection loop stops when the candidate pool is exhausted or when the best
candidate's `rel` is below `diversity.min_rel_ratio` times the best `rel` of the
pool. Remaining candidates keep their relative order, so the emitted list is
always a prefix of the MMR order but may be shorter than the requested depth
(R52), with `shortfall` set.

Per-document passage limit: after selection, each document shows at most
`diversity.passages_per_document` passages, chosen by passage score with the R8
tie-break and filtered by the "covers a new query aspect" rule: a passage is
added only when it contains a content term or phrase that no already-shown
passage of that document contains.

### 5.7 Determinism, cancellation, concurrency

- Every reduction is over a fixed order: rankings in retriever order, units by
  ID, terms by first occurrence in the analyzed query.
- `f32` scores are compared with `partial_cmp`; equal scores fall back to IDs
  (R8). The pipeline never uses a hash map iteration order to produce output.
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
| Invalid config | `RankingError::InvalidConfig`, before retrieval |
| Unparsable inline filter value | `RankingError::InvalidQueryFilter` |
| Backend returns a non-finite score | `RankingError::NonFiniteScore` (backend contract violation) |
| Backend unavailable in the snapshot | that retriever is skipped, `Degraded { NoVectors }` where it removes the dense stage; other retrievers serve |
| Missing digest | treated as unique, counted (R30) |
| Reranker absent/error/slow | previous ordering, `Degraded` |
| Cancel token set | `RankingError::Cancelled`, no partial result |
| Fewer eligible results than requested | shorter list, `shortfall`, never padded |

## 6. Acceptance

### 6.1 Tests

Written before implementation, hardware-free unless marked. Fixtures are
synthetic and committed under `crates/seeky-search/tests/fixtures/` (tiny
documents, a labeled duplicate/version pair set, a length-stratified text set).
Retrieval in tests uses fake backends implementing the SPEC-0006 traits, so no
model, store, or PDFium is needed; the golden tests keep using the committed
snapshot.

| Test | Layer | Requirements |
|---|---|---|
| `golden_lexical`, `golden_hybrid_cpu` unchanged + inspection (`cargo tree`, no SQL) | integration (`seeky-engine`) / inspection | R1 |
| `every_ranking_knob_is_threaded_from_config` + inspection | unit / inspection | R2 |
| `out_of_range_config_is_rejected`, `config_validation_names_the_field_and_no_content` | unit | R3 |
| `ranking_config_hash_is_stable_and_platform_independent`, `semantic_ranking_change_changes_hash`, `run_record_carries_ranking_config_hash` | unit / integration | R4 |
| `stages_run_in_canonical_order_once_per_emission`, `stage_enum_is_closed` | unit | R5 |
| `stages_never_invent_units` | property | R6 |
| `ranking_is_deterministic_across_runs`, `score_reduction_order_is_fixed` | property / unit | R7 |
| `ties_are_broken_by_stable_ids`, `tie_break_is_total_and_ascending` | property / unit | R8 |
| `no_duplicate_documents_or_passages`, `dedupe_and_mmr_preserve_uniqueness` | property / unit | R9 |
| `stage_work_is_bounded_by_config` | property (counting fakes) | R10 |
| `cancel_is_polled_at_every_stage_boundary`, `cancel_between_rerank_pairs_stops_work` | unit (instrumented fakes) | R11 |
| `disabling_each_stage_restores_previous_order` | property | R12 |
| `lexical_keys_are_folded_and_dense_input_is_original`, `nfc_normalization_is_applied_once` | unit | R13 |
| `quoted_phrase_matches_survive_every_stage`, `quoted_phrase_result_is_never_dropped` | property / integration | R14 |
| `identifier_detection_matches_the_rule_table`, `identifier_query_emphasizes_lexical_and_filename` | unit | R15 |
| `filename_like_detection_matches_the_rule_table`, `filename_query_keeps_filename_retriever` | unit | R16 |
| `inline_filters_are_removed_from_retriever_text`, `inline_filter_reaches_every_retriever_before_cap` | unit | R17 |
| `date_resolution_depends_only_on_supplied_now`, `relative_dates_pt_and_en_resolve_to_expected_ranges`, `ambiguous_numeric_date_stays_literal` | property / unit | R18 |
| `query_class_assignment_table`, `navigational_class_may_stop_after_instant`, `class_never_enables_a_forbidden_stage` | unit | R19 |
| `filters_are_honored_by_every_stage`, `dedupe_never_resurrects_filtered_document` | property / unit | R20 |
| `analysis_never_panics_on_arbitrary_utf8`, `query_analysis_under_one_millisecond` (microbenchmark), `malformed_filter_is_typed_or_literal` | property / microbench / unit | R21 |
| WP-4.2 per-category report + gate row | benchmark | R22 |
| `document_cap_keeps_top_passages`, `cap_drops_are_counted` | unit | R23 |
| `document_score_matches_reference_formula`, `document_score_is_bounded_and_monotone_in_each_weight` | unit / property | R24 |
| `consensus_counts_distinct_retrievers`, `coverage_matches_analyzed_terms_and_is_capped`, `title_signal_is_zero_without_filename_hit` | unit | R25 |
| `each_signal_can_be_disabled_independently` + WP-4.4 ablation | unit / report | R26 |
| `document_order_is_deterministic`, `truncation_sets_candidate_cap_reached` | property / unit | R27 |
| `exact_duplicates_collapse_to_one_result`, `canonical_choice_order_is_score_freshness_path_id` | unit | R28 |
| `simhash_within_threshold_collapses`, `simhash_below_threshold_does_not_collapse`, `collapse_never_crosses_extension_or_size_ratio`, `version_group_members_never_collapse` | unit (labeled pair fixture) | R29 |
| `missing_digest_is_treated_as_unique_and_counted` | unit | R30 |
| `passage_dedupe_is_idempotent`, `passage_cosine_threshold_is_enforced` | property / unit | R31 |
| `boilerplate_passage_is_down_weighted_not_removed`, `boilerplate_down_weight_never_increases_score` | unit / property | R32 |
| `collapsed_alternates_are_hidden_and_reachable`, `collapse_counts_are_reported_by_reason` | unit | R33 |
| `bm25_parameters_reach_the_lexical_query` + inspection | unit / inspection | R34 |
| `short_passage_dense_score_is_calibrated`, `long_passage_scores_are_unchanged` | unit | R35 |
| `rerank_scores_are_calibrated_per_length_bucket` | unit | R36 |
| `length_prior_matches_reference_curve` | unit (table) | R37 |
| `length_report_has_one_row_per_bucket` + WP-4.6 report | unit / report | R38 |
| `correction_keeps_scores_finite_and_non_negative`, `non_finite_correction_is_typed_error` | unit | R39 |
| `rrf_matches_reference_values`, `rescaling_a_retriever_score_changes_nothing` | unit / property | R40 |
| `fusion_uses_ranks_not_raw_scores` (challenger strategies), inspection | property / inspection | R41 |
| `fusion_strategy_enum_is_closed` + inspection of the default | unit / inspection | R42 |
| `fused_unit_keeps_per_retriever_ranks`, `duplicate_unit_in_one_ranking_keeps_best_rank` | unit | R43 |
| `pair_selection_takes_best_passages_of_top_documents`, `pair_count_respects_max_and_floor` | unit / property | R44 |
| `rerank_call_uses_configured_options`, `search_completes_while_reranker_holds_a_barrier` + inspection | unit / integration | R45 |
| `confident_navigational_query_skips_rerank`, `skip_reason_is_recorded` | unit | R46 |
| `rerank_cache_hit_avoids_inference`, `rerank_cache_evicts_at_capacity`, `rerank_cache_key_never_appears_in_logs` | unit | R47 |
| `absent_reranker_keeps_refined_order`, `reranker_error_fails_open_with_typed_event`, `slow_reranker_is_abandoned_without_error` | unit (fake clock/signal) | R48 |
| `reaggregation_uses_same_signals_and_weights`, `reranked_order_replaces_refined_order` | unit / integration | R49 |
| `visual_units_are_never_reranked` + inspection | unit / inspection | R50 |
| `mmr_matches_reference_selection`, `mmr_uses_vector_similarity_when_available`, `mmr_falls_back_without_vectors` | unit | R51 |
| `mmr_never_selects_below_relevance_floor`, `mmr_returns_short_list_instead_of_padding` | unit | R52 |
| `per_document_passage_limit_is_enforced`, `additional_passage_requires_new_aspect` | unit | R53 |
| `mmr_is_deterministic`, `disabled_diversity_preserves_previous_order` | property | R54 |
| `stage_events_are_typed_and_complete`, `ranking_spans_and_errors_contain_no_sentinels` | unit (capturing subscriber, sentinel corpus) | R55 |
| `non_finite_backend_score_is_typed_error`, `pipeline_never_panics_on_malformed_inputs` + inspection | unit / property | R56 |
| §4.2 owner table against `config.rs` defaults | inspection | R57 |

Concurrency and timing tests synchronize with barriers and channels, never
`sleep` (AGENTS.md §6). A test that must observe a budget (`slow_reranker_*`)
uses a fake clock and a signal, not real time.

### 6.2 Benchmark gates

Budgets are provisional until the locked-budgets ADR (WP-1.7); until then each
gate is "no regression outside the CI versus the named baseline". Baseline
reports: B0 (v1 pipeline), B1/B2 (store v2, index generations), B3 (WP-4.12),
and the WP-4.7/4.8/4.9 reports for the mechanism they own.

| Gate | Dataset/split | Tier | Threshold | Baseline report |
|---|---|---|---|---|
| Q1 (default pipeline beats BM25-only, B0, and the best single retriever; weighted nDCG@10) | `sdc-test` | T1 CPU-only | statistical significance (methodology §6) | B0, B3 |
| Q2 (no language slice or category regresses > 2.0 nDCG@10 vs the current default; every routing rule and every ablation reported per category) | `sdc-test` | T1 CPU-only | ≤ 2.0 points | B3 |
| Q4 (duplicate rate@10 on the duplicate-heavy slice, with Recall@10 not lower) | `sdc-test` duplicate slice | T1 CPU-only | ≤ 5 % | B3 |
| Q6 (reranker adds ≥ 3.0 nDCG@10 within S6, else NPU-only or off) | `sdc-test` | T1 CPU-only | ≥ 3.0, significant | WP-4.8 |
| Q7 (diversity costs ≤ 1.0 nDCG@10 while improving distinct relevant@10) | `sdc-test` exploratory slice | T1 CPU-only | ≤ 1.0 cost | WP-4.9 |
| S1 (Instant: analysis, filename, lexical, grouping) | `sdc-m` | T1 CPU-only | ≤ 30 ms p95 | B0 |
| S2 (Hybrid: + dense, fusion, document layer) | `sdc-m` | T1 CPU-only | ≤ 120 ms p95 | B0 |
| S3 (Refined: + diversity; snippets per SPEC-0011) | `sdc-m` | T1 CPU-only | ≤ 400 ms p95 | B0 |
| S4 (stale-query cancellation) | `sdc-m` | T1 CPU-only | ≤ 5 ms | B0 |
| S5 (interference ratio, S2 under indexing ÷ idle) | `sdc-m` | T1 CPU-only | ≤ 1.5 | B1/B2 |
| S6 (reranked refinement at the default depth, from query submission) | `sdc-m` | T1 CPU-only | ≤ 1.5 s p95 (ADR-0027) | WP-4.8 |
| R3 (peak RSS during indexing with the document layer and rerank cache resident) | `sdc-m` | T1 CPU-only | ≤ 1.5 GB | B2 |
| B3 (full pipeline plus leave-one-out ablation of every mechanism) | `sdc-m` | T1 CPU-only | every mechanism has a row; failing mechanisms ship disabled | — |

A mechanism whose ablation shows no gain, or a Q2 regression, ships **disabled by
config** and its default is not enabled; the plan's Phase 4 exit evidence names
this explicitly.

### 6.3 Inspection

- `seeky-search` has no `rusqlite` dependency and no SQL text; all retrieval goes
  through the SPEC-0006 traits (R1).
- No model ID, dimension, tensor name, path, or analyzer literal in
  `seeky-search`; the analyzer belongs to the generation build key (ADR-0030).
- No ranking constant, depth, weight, threshold, or `λ` outside `config.rs`
  (R2).
- No cross-ranking arithmetic on raw scores in `fuse.rs` (R41).
- No engine crate depends on `tauri` (SPEC-0001 §4.4; `cargo deny check bans`, SPEC-0001 R13).
- Stage events, spans, and errors carry no content, names, or paths (R55).

## 7. Risks and open questions

Document conflicts and decisions recorded while drafting. None is a blocking
question; the default column says what this draft assumes. A resolved conflict
needing a decision-log entry is listed with the proposed entry text in the PR,
because a worker does not edit the decision log (AGENTS.md §4 parallel rule 3).

| # | Question or conflict | Proposed default in this draft | Who decides / when | Blocking acceptance? |
|---|---|---|---|---|
| Q1 | **Candidate depth conflict.** Architecture §4 gives lexical/dense depth 200; the implemented and snapshot-locked v1 value is 80 (SPEC-0002 §9.5.7), while ADR-0031's filename Stage A report measures the filename retriever on its own and does not cover lexical/dense depth. Raising depth changes S1/S2 and the fusion mix. | Keep the as-built 80 as the default; record 200 as the benchmark target owned by WP-4.7/WP-4.9. Changing it needs that report. | WP-4.7 owner + maintainer; before WP-4.7 starts | No |
| Q2 | **Near-duplicate inputs cross a spec boundary.** SPEC-0006 §4.1 already has `files.content_hash`, `files.simhash`, `passages.text_hash`, and the SQL comment assigns filling them to SPEC-0007/0008/0010, but no version-group field exists, boilerplate document frequency is not stored, and `hydrate_files`/`hydrate_passages` return `FileView`/`PassageView` whose fields SPEC-0006 does not enumerate. This spec therefore needs a read-side addition it does not own. | SPEC-0006 (next version) exposes `content_hash`, `simhash`, and `text_hash` in the views; SPEC-0007/SPEC-0008 fill them at index time; boilerplate df is computed by a grouped query over `passages.text_hash` (no new column); a version group is used only when a label exists (evaluation corpora), otherwise R29's extension and size guards apply. Until the read side lands, R30 makes absence a counted no-op. | SPEC-0006/0007/0008 authors; before WP-4.5 | No (R30 is the fallback) |
| Q3 | **`RankingConfig` projection into SPEC-0002 §9.5.7.** The snapshot's JSON keys and `schema_version` 1 are normative and implemented; the §4.2 fields must appear there for hashing, which changes every existing config hash (baselines must not be compared across the bump). | SPEC-0002 v2 (WP-4.3) adds the keys and bumps `schema_version` to 2; SPEC-0010 only names the fields. | SPEC-0002 v2 author (WP-4.3) | No |
| Q4 | **MMR relevance floor formula.** `min_rel_ratio` (default 0.25) is invented here to satisfy "never promotes an irrelevant document to fill a quota"; the architecture gives no value, and a too-high floor shortens result lists. | Provisional 0.25, reported as its own ablation row in WP-4.9; R52 keeps the rule so a value of 0.0 is expressible. | WP-4.9 report | No |
| Q5 | **Document aggregation weights are unspecified** in the architecture (only the term list). Equal weights are a neutral start but will not survive WP-4.4. | Equal weights, explicitly provisional (§4.2); the WP-4.4 ablation decides, and a rule change (for example "always keep `p_max`") needs an ADR. | WP-4.4 report | No |
| Q6 | **`length_prior` functional form.** The architecture names the signal but not its curve; the formula in §5.4 is this draft's proposal and constrains future tuning. | Adopt the log curve with `reference_tokens` and `gamma`; tune the two parameters only. | WP-4.6 report | No |
| Q7 | **Ambiguous numeric dates stay literal** (R18). Users typing `03/04/2025` get a literal query; a locale-aware parser would need to know the shell's locale and would make the filter non-deterministic across machines. | Stay literal; record a decision-log entry when WP-7.5 ships the filter UI so the UI can offer explicit date pickers instead. | Maintainer + WP-7.5 | No |
| Q8 | **Reranker default on/off.** ADR-0027 keeps the reranker in the default download but Q6 decides whether it is on by default; the config table says "true when provisioned" while a Q6 failure flips it to off (or NPU-only), which amends vision §5.1. | Follow ADR-0027 decision 5 exactly; this spec implements the switch, not the outcome. | WP-4.8 report + ADR | No |
| Q9 | **Snippet stage ownership.** Refined includes snippets (architecture §8, S3), but SPEC-0011 owns their behavior and budget; this spec only calls the snippet engine for visible results. | SPEC-0011 v0.1 defines the call and the per-result work bound; S3 is reported by both specs and implemented once. | SPEC-0011 author (WP-4.10) | No |
| Q10 | **Challenger "convex" fusion needs per-ranking normalization**, which R41 allows only inside the ranking; a bug here would silently compare retriever scales (the Gety failure ADR-0003 exists to prevent). | R41 restricts normalization to per-ranking and requires a property test; the WP-4.7 report must label normalization parameters. | WP-4.7 owner | No |
| Q11 | **Timeout semantics for a slow reranker** are "abandon and degrade", but the reranker call is synchronous with a `CancelToken` (SPEC-0005 R13). Deterministic abandonment requires either a deadline in `RerankOptions` or the caller cancelling from another thread. | WP-4.8 implements abandonment by setting a cancel token from the query pool's timer; this draft does not add a deadline field to `RerankOptions`. If that is insufficient, SPEC-0005 gains an additive option by its own changelog. | SPEC-0005 + WP-4.8 | No |
| Q12 | **`seeky-search` may depend on `seeky-infer`** (SPEC-0001 §4.4) but this spec's traits live in `seeky-core`, so the crate keeps the dependency only for wiring a provisioned model. Inspection should confirm no model type leaks into a stage signature. | Keep the dependency out of stage signatures; only `seeky-engine` constructs the model and passes `&dyn CrossEncoderReranker`. | WP-4.8 implementer | No |
| R-a | Boilerplate down-weighting may hide the one relevant copy of a template document (contract boilerplate vs the clause that matters); Q2 per-category reporting is the guard. | Down-weight only, never remove (R32); opt out by config | WP-4.5 report | No |
| R-b | Exact-duplicate collapse can hide a newer version whose content hash differs only in metadata; the version-group rule (R29) prevents collapsing labeled versions, but unlabeled ones rely on freshness. | Canonical order includes freshness; Q4 checks the duplicate-heavy slice with Recall@10 not lower | WP-4.5 report | No |
| R-c | Near-duplicate collapse at index time needs a stable shingle definition across languages; a whitespace-shingle SimHash under-collapses CJK. | Record the shingle rule in SPEC-0007/0008; this spec consumes the digest only | SPEC-0007/0008 authors | No |

Cross-spec positions this draft takes, stated so a reviewer can check them:

- **SPEC-0002 (Implemented v1/v1.1):** unchanged. `SearchRequest`, `SearchHit`,
  `SearchOutcome`, filter, telemetry, and snapshot shapes are referenced, not
  redefined. The only needed amendment (snapshot keys, §7 Q3) is SPEC-0002 v2's.
- **SPEC-0002 v2 (WP-4.3, unwritten):** owns sessions, stage emission,
  cancellation transport, and the query-embedding LRU. This spec must not be
  accepted with a stage model that contradicts it; §5.1 names the four emission
  points it will use.
- **SPEC-0006:** owns storage, the traits, tagged rankings, and generation
  snapshots; this spec adds no schema and no trait. R40–R43 extend its R30 rule
  to the challenger strategies without changing the as-built RRF behavior.
- **SPEC-0005:** owns model traits and `RerankOptions`; `RerankOptions.max_pairs`
  is authoritative, and this spec's `rerank.max_pairs` must not exceed it.
- **ADR-0003:** RRF `k = 60` equal weights stays the default; no challenger
  becomes a default without the WP-4.7 report and a superseding ADR.
- **ADR-0027:** reranking is progressive, outside S3, fail-open, cancellable, and
  depth-capped by S6 with a 10-pair floor; R44–R49 implement that and add no
  budget of their own.
- **ADR-0023:** visual units enter as one tagged ranking, are never reranked
  (R50), and raw scores are never compared across modalities (R41).

## 8. Changelog

| Version | Date | Change |
|---|---|---|
| 0.1 | 2026-11-29 | Initial Draft for WP-4.1, WP-4.2, WP-4.4–WP-4.9: stage modules, `RankingConfig` and hashing, query analysis and routing, fusion over tagged rankings with the ADR-0003 baseline, document layer, near-duplicate collapsing, length correction, reranker integration under ADR-0027, MMR and final limits, typed events and errors, and property tests for the invariants |
