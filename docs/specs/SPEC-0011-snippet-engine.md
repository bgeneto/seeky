# SPEC-0011 — Snippet engine

| Field | Value |
|---|---|
| Status | Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029) |
| Version | 0.4 (plan `2026-12-25-search-ranking`, step S5.1, [ADR-0111](../adr/0111-the-screen-says-what-happened.md): R30, snippets in every emission), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.3 (plan `2026-12-25-search-ranking`, step S3.1, [ADR-0109](../adr/0109-the-words-of-a-query-are-read-once.md)), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.2 |
| Owner | Maintainer |
| Phase / work packages | Phase 4 — WP-4.10 (snippet engine and the snippet-scorer bake-off) |
| Crates touched | `seeky-search` (`snippet/`: offset conversion, segmentation, windowing, highlighting, heuristic scorer; the engine-side call site); `seeky-core` (`SnippetScorer` trait slot and snippet types); `seeky-engine` (wiring and config projection); `seeky-infer` (model-backed scorers only, after the bake-off); `seeky-eval`/`tools/seeky-bench` (the two §6.2 metrics, report only) |
| Governing docs | [vision](../product/vision.md) P3, P4, P5, P6, P8 and §4; [ADR-0018](../adr/0018-lexical-first-availability.md); [ADR-0019](../adr/0019-single-inference-engine.md); [ADR-0021](../adr/0021-no-generative-models-in-product.md); [ADR-0023](../adr/0023-multimodal-ready-engine.md); [ADR-0027](../adr/0027-progressive-reranking-budget.md); [ADR-0030](../adr/0030-lexical-engine-and-analyzer.md); [architecture/retrieval-engine.md](../architecture/retrieval-engine.md) §7–§8; [methodology](../benchmarks/methodology.md) §3.1, §5.1, §6, §8 |
| Benchmark gates | S3 (Refined p95 with snippets), S4 (cancellation); snippet evidence-hit rate and span F1 are defined in §6.2 and reported, not a new budget |
| References, does not redefine | [SPEC-0002](SPEC-0002-engine-api.md) §4.1 (`SearchHit.snippet`), §9.4.2 (`SearchOutcome`), §9.4.5 (telemetry stages); [SPEC-0005](SPEC-0005-model-manifest-and-ort-adapter.md) §4.2 (`TextEmbedder`, `TaggedVector`, `CrossEncoderReranker`, `RerankOptions`, `CancelToken`); [SPEC-0006](SPEC-0006-storage-index-backends-and-generations.md) §4.2 (passage columns), §4.4–§4.5 (units, `ReadSnapshot`); [SPEC-0008](SPEC-0008-document-extraction.md) (§4.1 `TextSpan` in **characters**, locators); [SPEC-0010](SPEC-0010-ranking-pipeline.md) §4.4 (`RankingStage::Snippets`, `SnippetScorer*` reasons), §5.1 (Refined emission) |

## 1. Problem and goal

Seeky's result list must let a person recognise the right passage without
opening the file. That is the search-engine "pruner": it selects **original**
text — never summary, paraphrase, or generated wording (P6,
[ADR-0021](../adr/0021-no-generative-models-in-product.md)). The as-built
snippet is a single helper that collapses whitespace with
`split_whitespace().join(" ")`, counts characters, cuts 320 characters around the
first token of three or more characters, and wraps the result in `…`. It has no
sentence awareness, no locator fidelity (the collapsed text no longer matches the
document's offsets), no multi-passage handling, no language awareness, no
highlight spans, no budget, and no way to evaluate it. WP-4.10 replaces it with a
contract and a bake-off.

The unit question is central and is fixed here: **the index stores passage spans
in characters** (SPEC-0008 `TextSpan`; `passages.start_offset/end_offset`;
`SearchHit.start/end`), while Rust string slicing and the gold evidence spans in
SPEC-0004 qrels are in **UTF-8 bytes**. The snippet engine therefore converts the
passage's character span into a byte range **exactly once**, with `char_indices`,
on character boundaries (R33), and every offset it returns is a byte offset into
the canonical document text. Without that rule a Portuguese accent, a CJK
character, or a combining mark silently slices the wrong bytes.

This spec fixes the snippet **contract**: what a snippet is (an exact slice of
the extracted document, with byte offsets, a locator, and highlight spans), how
it is selected (sentence-aware windows in characters, query-aware scoring), what
may never happen (rewriting, reflowing, HTML generation, locale-dependent output,
panics on bad offsets, content in logs), how it is measured (two metrics defined
in §6.2, because SPEC-0003 §4.4 does not define them), and how a model-based
scorer may replace the heuristic one — only through the `SnippetScorer` trait,
only after winning the WP-4.10 bake-off, and only fail-open.

Done means: for any result the engine returns a snippet whose `text` is
byte-identical to `document_text[start_utf8..end_utf8]` for pt, en, CJK, and
combining-mark text alike; whose locator still points at the passage; whose
highlights are exact spans inside that slice; which never appears for a result
the user cannot see; which costs the Refined stage within S3; and which degrades
to nothing (never to a wrong slice) when the index lacks the offsets.

## 2. Scope

- **In:**
  - The character-span → byte-range conversion rule and its tests (R33).
  - Snippet extraction over an extracted document and a query: passage choice,
    sentence segmentation, window selection and clipping, exact and
    diacritic-folded highlighting, locator passthrough, and the empty-result
    fallback (WP-4.10).
  - The `SnippetScorer` trait in `seeky-core` and its heuristic baseline
    implementation in `seeky-search`, which needs no model.
  - The snippet-scorer bake-off interface: bi-encoder and cross-encoder
    challengers reusing the existing embedder and reranker traits, with the
    fallback rule, the bounded work budget, and the adoption rule (WP-4.10).
  - The two snippet-quality metrics defined in §6.2 (adoption gate), their
    report shape, and the SPEC-0003 amendment ask (§7 Q1).
  - Typed failures for missing or invalid offsets, and the per-result
    degradation policy, with the `RankingStage::Snippets` degrade reasons that
    SPEC-0010 v0.2 now defines.
  - Determinism, locale independence, UTF-8 and CJK/whitespace handling, and
    privacy of snippet data.
  - Compatibility with the v1 `SearchHit.snippet` string (SPEC-0002 R25) and the
    additive v2 fields.
- **Out (and where it is handled instead):**
  - Passage extraction, canonical document text, chunking, and locator
    production → SPEC-0008 and SPEC-0007.
  - Storage of text, passages, locators, and vectors → SPEC-0006. The
    `ReadSnapshot` does not currently expose passage offsets or vectors; that
    read-side addition is SPEC-0006's (§7 Q3).
  - Retrieval, fusion, the Refined/Reranked stage order, and the stage budget →
    SPEC-0010 and SPEC-0002 v2 (WP-4.3).
  - Model choice for a model-backed scorer, model manifests, ONNX variants, and
    provisioning → SPEC-0005 and SPEC-0013; the scorer model itself is decided
    by the WP-4.10 bake-off and recorded in an ADR.
  - HTML escaping, preview rendering, scroll-to-highlight, bidi isolation, and
    open-at-locator → SPEC-0014 (WP-7.7) and the shell. The engine never emits
    markup (§5.6).
  - OCR text and visual results: a visual result shows a locally generated
    thumbnail and its locator, never a generated caption
    ([ADR-0021](../adr/0021-no-generative-models-in-product.md),
    [ADR-0023](../adr/0023-multimodal-ready-engine.md)).

## 3. Requirements (EARS)

Requirements are grouped by work package in the heading rows. Values named
"initial" are provisional and owned by the report named beside them (§4.2); no
default changes without that report and, where a rule is set, an ADR
(ADR-0029). R33 was added in v0.2; existing IDs are unchanged.

| ID | Requirement | Verification | Status |
|---|---|---|---|
| | **Snippet extraction (WP-4.10)** | | |
| SPEC-0011-R1 | When a visible result is presented, the snippet engine shall compute its snippet from the canonical document text, the result passage's **character** span (`start_char`, `end_char`, SPEC-0008 `TextSpan` semantics), the passage locator, and the query, all supplied by the caller; it shall not read the file, the store, or the index, and shall not require any model. | inspection of `snippet/` signatures (no I/O type, no store handle); unit `snippet_extraction_is_pure_over_its_inputs` | Implemented (WP-4.10) |
| SPEC-0011-R2 | A snippet's `text` shall equal `document_text[start_utf8..end_utf8]` byte for byte, where `[start_utf8, end_utf8)` is the byte range produced from the passage's character span by R33, and `start_utf8 < end_utf8` shall hold for every non-empty snippet. | property `snippet_text_is_the_exact_document_slice` (random texts, character spans, and queries); unit `slice_offsets_round_trip` | Implemented (WP-4.10) |
| SPEC-0011-R3 | Snippet boundaries and highlight boundaries shall fall on UTF-8 code-point boundaries and, where a grapheme boundary can be determined, on grapheme boundaries; no snippet shall split a combining sequence, a Hangul jamo syllable, or a ZWJ emoji sequence. | property `boundaries_never_split_a_code_point_or_grapheme` (combining marks, emoji ZWJ, Hangul jamo fixtures); unit `combining_marks_stay_with_their_base` | Implemented (WP-4.10) |
| SPEC-0011-R4 | The snippet engine shall not normalize, reflow, re-wrap, collapse, or otherwise alter the text it selects: internal newlines, tabs, multiple spaces, and the original case and diacritics shall be preserved exactly. | property `snippet_preserves_whitespace_and_diacritics` (texts with CRLF, tabs, double spaces, decomposed accents); unit `legacy_whitespace_collapse_is_not_applied` | Implemented (WP-4.10) |
| SPEC-0011-R5 | Truncation and elision shall be reported as structured flags (`leading_truncated`, `trailing_truncated`) and never by inserting an ellipsis, "…", or any marker into the snippet text; the v1 `SearchHit.snippet` string shall carry the bare slice (no marker), and the shell renders a marker for a flag under the locale's conventions. | unit `snippet_text_never_contains_an_injected_ellipsis`; property `truncation_flags_match_the_offsets`; unit `v1_snippet_string_is_the_bare_slice` | Implemented (WP-4.10) |
| SPEC-0011-R6 | The snippet window shall be chosen within `snippets.window_min_chars`–`window_max_chars` (initial 200–320 **characters**), shall be clipped to a sentence boundary when one exists inside the window, and otherwise to the nearest preceding word boundary; clipping shall never cross the passage's character span. Character counts are converted to byte offsets by R33's one conversion. | unit `window_respects_min_and_max_bounds`; unit `window_clips_at_sentence_then_word_boundary`; unit `window_never_crosses_passage_span`; unit `window_bounds_are_characters_not_bytes` (CJK window keeps 200 characters, not 200 bytes) | Implemented (WP-4.10) |
| SPEC-0011-R7 | Sentence segmentation shall follow Unicode sentence rules over the passage, shall not split after the Portuguese and English abbreviations listed in §5.1, shall handle scripts without spaces, shall need no dictionary or locale data supplied by the OS, and shall produce the same character boundaries for the same text on every platform. | unit `segmentation_abbreviation_table_pt_and_en`; unit `segmentation_handles_cjk_and_thai`; property `segmentation_is_platform_independent` (committed golden boundary fixture, identical on every CI OS that runs the suite) | Implemented (WP-4.10) |
| SPEC-0011-R8 | When a document has more than one candidate passage, the engine shall select the snippet from the single best-scoring passage of the result and shall never emit a snippet that spans two non-adjacent passages or concatenates text across a gap. | unit `snippet_comes_from_one_passage_only`; property `snippets_never_concatenate_gaps` | Implemented (WP-4.10) |
| SPEC-0011-R9 | Where the window has words of the query, the engine shall emit highlight spans for exact and diacritic-folded matches, sorted ascending, non-overlapping, and fully inside the snippet's byte range, each tagged `Exact` or `Folded`. The words are the forms of the concepts of SPEC-0010-R78 as the full text searched them, matched as whole words (inside the text for the scripts of R12) or, where SPEC-0010-R82 allows it, as the start of one. | unit `highlights_are_sorted_non_overlapping_and_in_bounds`; property `highlight_spans_match_the_original_text` (folded match maps back to the original byte range); property `no_highlight_overlaps_another` | Implemented (WP-4.10; ADR-0109) |
| SPEC-0011-R10 | Where no query term occurs in the selected passage (a semantic-only match), the engine shall still return a snippet chosen by the scorer, with an empty highlight list, and shall never fabricate a highlight or a query term. | unit `semantic_only_match_returns_snippet_without_highlights`; property `highlights_only_where_a_query_term_occurs` | Implemented (WP-4.10) |
| SPEC-0011-R11 | When the query has no word, the engine shall return the leading window of the best passage, deterministically, with no highlights. A query of function words only has them as its words (SPEC-0010-R81). | unit `a_query_without_a_word_returns_the_leading_window` | Implemented (WP-4.10; ADR-0109) |
| SPEC-0011-R12 | The engine shall make no assumption that words are space-separated: for CJK, Thai, and other scripts without spaces, window selection and highlight matching shall operate on the text as recorded, without inserting spaces, zero-width characters, or line breaks. | property `no_whitespace_is_inserted_for_unspaced_scripts` (CJK, Thai, Japanese fixtures byte-compared) | Implemented (WP-4.10) |
| SPEC-0011-R13 | Snippet output shall be independent of the host locale, time zone, and environment, and folding shall use the Unicode tables of the analyzer version recorded in the active lexical generation (ADR-0030 `LexicalAnalyzer`/`DEFAULT_ANALYZER_CONFIG`): the same document, passage, query, config, and analyzer version shall produce identical offsets, text, order, and highlights regardless of `LANG`, `LC_*`, and `TZ`; a table change is a generation build-key change, never a silent runtime difference. The snippet shall have no list of stopwords of its own (SPEC-0010-R81). | property `snippet_is_locale_and_timezone_independent` (same fixture run under two locale/timezone settings); unit `folding_tables_match_the_active_analyzer_version` | Implemented (WP-4.10) |
| SPEC-0011-R14 | The engine shall emit plain text plus structured spans only: it shall never generate HTML, Markdown, ANSI escapes, or any markup around highlights, and characters in the source text (`<`, `>`, `&`, `"`) shall pass through unchanged. | property `snippet_never_emits_generated_markup` (sentinel texts with markup characters); unit `angle_brackets_pass_through_unchanged` | Implemented (WP-4.10) |
| SPEC-0011-R15 | For a fixed index state, passage span, query, config, scorer variant, **and fixed scorer outcome** (the scores a scorer returns and the budget decision for that call), snippet extraction shall be deterministic across runs, processes, and platforms, with no dependence on hash-map iteration order or wall clock; a budget-driven fallback is not part of that claim: it shall be recorded in the snippet's `strategy` and in the `Degraded` event. | property `snippet_extraction_is_deterministic_given_a_fixed_scorer_outcome` (fake scorer returns a fixed vector; two runs in one process, one in a fresh process; byte comparison); unit `budget_fallback_is_reported_as_strategy` (fake clock) | Implemented (WP-4.10) |
| SPEC-0011-R16 | The engine shall bound its work: at most `snippets.max_sentences_examined` (initial 60) sentences per result, at most one snippet per result, and at most `snippets.max_results` results per query, where the default is the response depth after mode clamping and an evaluation run may raise it to its requested depth up to `snippets.max_results_cap` (initial 1000); hits beyond that cap shall carry no snippet and the count shall be reported. | unit `work_is_bounded_by_config` (counting scorer); unit `no_snippet_beyond_max_results`; unit `evaluation_depth_above_cap_gets_no_snippet_and_is_counted` | Implemented (WP-4.10) |
| SPEC-0011-R17 | While a `CancelToken` is active, the engine shall stop within the S4 budget, shall check the token before each result and before each sentence batch handed to a scorer, and shall return `SnippetError::Cancelled` without a partial snippet list. | unit `cancel_is_polled_between_results_and_batches` (instrumented fake scorer); gate S4 (§6.2) | Implemented (WP-4.10) |
| SPEC-0011-R18 | If a passage's character span is absent, reversed, beyond the document's character count, or maps to a non-boundary byte offset, then the engine shall return the typed error of §4.5 for that result, shall produce no snippet for it, and the search shall still succeed with that result shown without a snippet. | unit `missing_offsets_are_typed_and_degrade_one_result`; unit `offsets_out_of_range_do_not_fail_the_search`; unit `reversed_span_is_reported_not_sliced` | Implemented (WP-4.10) |
| SPEC-0011-R19 | The engine shall not panic on any document text, character span, query, or scorer output, including arbitrary bytes, zero-length spans, reversed spans, and non-finite scores. | property `snippet_engine_never_panics_on_arbitrary_input` (proptest over text and spans); unit `non_finite_scorer_output_is_rejected` | Implemented (WP-4.10) |
| SPEC-0011-R20 | No snippet text, query text, document title, file name, path, or absolute path shall appear in any `SnippetError`, `tracing` span, or event emitted by the snippet engine or a scorer; only IDs, counts, byte lengths, offsets, durations, booleans, and model identities are permitted. | unit `snippet_errors_and_spans_contain_no_sentinels` (sentinel corpus and capturing subscriber) | Implemented (WP-4.10) |
| SPEC-0011-R21 | A snippet shall carry the passage's locator unchanged (page, slide, sheet/row/column, line, or figure), and the engine shall never synthesize, shift, or recompute a locator from character or byte offsets. | unit `locator_is_passed_through_unchanged` (all SPEC-0004 locator kinds); property `locator_never_derived_from_offsets` | Implemented (WP-4.10) |
| SPEC-0011-R33 | The snippet engine shall convert the passage's character span into a byte range exactly once, with `char_indices` over the canonical document text, requiring `start_char <= end_char <= char_count` and both byte ends on character boundaries; it shall not convert again inside windowing or highlighting, and every offset it returns shall be a byte offset into that same text. | property `char_span_maps_to_the_expected_byte_range` (ASCII, pt/en accents, CJK, Thai, combining marks, emoji); unit `char_to_byte_conversion_happens_once` (counting map accessor); unit `char_span_at_the_text_end_maps_to_the_last_boundary` | Implemented (WP-4.10) |
| | **Scorer interface and the bake-off (WP-4.10)** | | |
| SPEC-0011-R22 | `seeky-core` shall define the `SnippetScorer` trait and snippet types of §4.1 using only `std`, `serde`, and `thiserror`; the heuristic baseline shall implement the same trait in `seeky-search` and shall be the default scorer. | inspection (`cargo tree -p seeky-core`); `snippet_scorer_is_send_sync` compile assertion; unit `heuristic_scorer_implements_the_trait` | Implemented (WP-4.10) |
| SPEC-0011-R23 | The default configuration shall need no model: with a lexical-only index and no provisioned model, the engine shall still return a full-quality heuristic snippet, and the text query path shall load no model session for snippets. | integration `heuristic_snippets_work_without_any_model`; unit with a counting model registry `snippets_load_no_session` | Implemented (WP-4.10) |
| SPEC-0011-R24 | The active scorer shall be selected by config from the closed set `heuristic`, `bi_encoder`, `cross_encoder` and, for a model scorer, by the manifest entry whose `task` is `snippet`; the default shall remain `heuristic` until the WP-4.10 bake-off report and an ADR that cites it decide otherwise. | unit `scorer_selection_enum_is_closed_and_defaults_to_heuristic`; unit `model_scorer_is_resolved_by_manifest_task`; inspection of the `config` defaults (ADR citation present) | Implemented (WP-4.10) |
| SPEC-0011-R25 | Where a model scorer is active, the engine shall pass at most `snippets.max_sentences_examined` candidate sentences, each truncated by the model's declared tokenizer budget (a bi-encoder: the manifest `tokenizer.max_tokens`; a cross-encoder: `RerankOptions.max_pair_tokens` for the `(query, sentence)` pair); a bi-encoder shall embed them through the query-latency session's batch method `TextEmbedder::embed_query_batch`, and until that additive SPEC-0005 method exists it shall use at most `snippets.query_batch_limit` (initial 8) `embed_query` calls and otherwise fall back to the heuristic; a scorer whose manifest declares no tokenizer is ineligible. It shall not call a scorer during indexing, and only for visible results. | unit `model_scorer_receives_bounded_truncated_candidates` (recording fake); unit `bi_encoder_uses_query_batch_within_the_limit`; unit `scorer_without_tokenizer_is_ineligible`; inspection of call sites | Open |
| SPEC-0011-R26 | If the active scorer is absent, returns a typed error, exceeds `snippets.scorer_time_budget_ms`, or cannot fit the remaining S3 headroom (which takes precedence: below one call the scorer is not invoked), then the engine shall fall back to the heuristic ordering for that result, emit `RankingEvent::Degraded { emission: Refined, stage: RankingStage::Snippets, reason }` with the `SnippetScorerAbsent`/`SnippetScorerError`/`SnippetScorerBudget` reason of SPEC-0010 §4.4, and return a successful snippet whose `strategy` records the fallback. | unit `absent_scorer_falls_back_to_heuristic`; unit `scorer_error_fails_open_with_typed_event`; unit `slow_scorer_is_abandoned_within_its_budget` (fake clock and signal, no sleeps); unit `s3_headroom_below_one_call_skips_the_scorer` | Implemented (WP-4.10) |
| SPEC-0011-R27 | A bi-encoder challenger shall reuse `TextEmbedder` and its tagged vectors, and a cross-encoder challenger shall reuse `CrossEncoderReranker`; no challenger shall add an inference engine, a runtime, or a model format (ADR-0019), and no challenger shall be required for the default path. | inspection of the challenger implementations (no new engine dependency, `cargo deny check bans`); unit `challengers_run_behind_the_scorer_trait` | Open |
| SPEC-0011-R28 | The bake-off shall compare the heuristic, bi-encoder, and cross-encoder scorers on the two metrics defined in §6.2 (snippet evidence-hit rate and span F1), each with 95 % CIs and a paired test, plus S3 latency, on the same frozen inputs; the report shall preregister the minimum effect before the run, and adoption shall require that effect with a CI excluding zero on at least one metric, no significant regression on the other, and S3 met; the outcome shall be a committed report and an ADR. | `seeky-bench` snippet-scorer mode; unit `snippet_metrics_match_reference_values` (hand-computed fixtures); gate/report row (§6.2); review of the pre-registration, report, and ADR | Open |
| SPEC-0011-R29 | Where snippet scoring is cached, the key shall be `(query hash, sentence content hash, scorer variant)`, the cache shall be bounded by `snippets.cache_capacity`, entries shall be process-local and never persisted, and the key material shall never appear in a log, span, or event. | unit `scorer_cache_hit_avoids_model_call` (counting fake); unit `scorer_cache_is_bounded_and_not_persisted`; unit `scorer_cache_key_never_appears_in_logs` | Open |
| | **Integration and compatibility (WP-4.10)** | | |
| SPEC-0011-R30 | The engine shall compute snippets only in the Refined emission of SPEC-0010 §5.1, after diversity and final limits, for the results that emission will show, and shall report the `Snippets` stage and any `Degraded` event under `RankingStage::Snippets`; a snippet shall never delay the Instant or Hybrid emission. From step S5.6 of plan `2026-12-25-search-ranking` on (ADR-0111), the engine computes them in every emission, after its final limit, for the results that it shows (SPEC-0002-R80): `Instant` and `Hybrid` with the heuristic scorer only, which asks no model, so that no inference delays them; their cost counts within S1 and S2. That step replaces the test `hybrid_emits_before_any_snippet_is_computed` by `every_emission_carries_its_snippets` in §6.1. | integration `hybrid_emits_before_any_snippet_is_computed` (instrumented engine, barrier-synchronized); unit `snippet_degradation_reports_the_snippets_stage`; inspection of the pipeline call site | Implemented (WP-4.10) |
| SPEC-0011-R31 | `SearchHit.snippet` shall remain a single plain-text string in the v1 JSON payload and shall be exactly the snippet's `text`; structured fields (`start_utf8`, `end_utf8`, highlights, truncation flags, locator, strategy) shall travel only in the v2 result payload that SPEC-0002 v2 defines, never by changing a v1 field. | `v1_search_results_and_payload_are_unchanged` (SPEC-0002), `golden_lexical`, `golden_hybrid_cpu`; unit `search_hit_snippet_is_the_snippet_text` | Implemented (WP-4.10) |
| SPEC-0011-R32 | The snippet engine's output shall be usable by the preview UI without parsing: a highlight is a byte range into the snippet `text`, and the shell alone escapes text for rendering. | unit `highlight_ranges_are_valid_into_the_snippet_text`; inspection of the payload contract (no markup, no HTML field) | Implemented (WP-4.10) |

## 4. Interfaces

### 4.1 Types and trait (in `seeky-core`, re-exported by `seeky-search`)

```rust
/// The passage's span as the index records it: CHARACTERS into the canonical
/// document text (SPEC-0008 TextSpan). Never bytes, never derived from the query.
pub struct PassageSpan {
    pub start_char: u32,          // inclusive, characters
    pub end_char: u32,            // exclusive, characters
    pub locator: Locator,         // SPEC-0006/SPEC-0004 locator; never derived from offsets
}

/// What a snippet is chosen and marked for.
pub struct SnippetQuery<'a> {
    pub text: &'a str,            // NFC, original case, for a scorer that reads it with a model
    pub words: &'a QueryWords,    // the concepts as the full text searched them (SPEC-0010-R78)
    pub phrases: &'a [String],    // quoted phrases of the analysis
}

pub struct SnippetRequest<'a> {
    pub query: SnippetQuery<'a>,
    pub document_text: &'a str,   // canonical text; character spans index it
    pub passage: &'a PassageSpan,
    pub passage_rank: usize,      // within the result's shown passages
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HighlightKind { Exact, Folded }

/// Byte offsets into Snippet::text (and, by construction, into document_text).
pub struct Highlight { pub start_utf8: u32, pub end_utf8: u32, pub kind: HighlightKind }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SnippetStrategy { Heuristic, BiEncoder, CrossEncoder }

pub struct Snippet {
    pub start_utf8: u32,          // bytes into document_text, on a char boundary (R33)
    pub end_utf8: u32,            // exclusive
    pub text: String,             // == document_text[start_utf8..end_utf8]
    pub highlights: Vec<Highlight>,
    pub leading_truncated: bool,
    pub trailing_truncated: bool,
    pub locator: Locator,
    pub strategy: SnippetStrategy,
}

pub struct SnippetOptions {
    pub max_sentences: usize,     // snippets.max_sentences_examined
    pub max_tokens: usize,        // manifest tokenizer.max_tokens (bi-encoder)
    pub query_batch_limit: usize, // snippets.query_batch_limit until embed_query_batch exists
}

/// Identity of the active scorer: a versioned heuristic, or a model from the manifest.
pub enum SnippetScorerId {
    Heuristic { version: u16 },           // the baseline; implies no model and no session
    Model(ActiveModelDescriptor),         // SPEC-0005 §4.2
}

pub trait SnippetScorer: Send + Sync {
    fn id(&self) -> &SnippetScorerId;
    fn score_sentences(
        &self,
        query: &SnippetQuery<'_>,
        sentences: &[&str],
        options: SnippetOptions,
        cancel: &CancelToken,
    ) -> Result<Vec<f32>, InferError>;    // finite, aligned 1:1 with input order
}
```

The heuristic baseline is a `SnippetScorer` with `SnippetScorerId::Heuristic
{ version: 2 }`, so it needs no manifest entry and no model identity, while still
having a stable identity for the config snapshot and the cache key. A model
scorer's id comes from the manifest (SPEC-0005 §4.2). A bi-encoder challenger's
batch method is the additive `TextEmbedder::embed_query_batch(&self, texts:
&[&str], cancel: &CancelToken) -> Result<Vec<TaggedVector>, InferError>` asked
for in §7 Q2; until SPEC-0005 provides it, R25 caps the batch.

### 4.2 Configuration (projected from `RankingConfig.snippets`)

| Key | Initial value | Owner |
|---|---|---|
| `snippets.enabled` | true | SPEC-0010 |
| `snippets.engine` | `heuristic` (one of `heuristic`, `bi_encoder`, `cross_encoder`; a model value selects the manifest entry with `task = "snippet"`) | WP-4.10 report + ADR |
| `snippets.window_min_chars` / `window_max_chars` | 200 / 320 characters | WP-4.10 report |
| `snippets.max_sentences_examined` | 60 | WP-4.10 report (S3) |
| `snippets.max_results` | response depth after mode clamping (≤ 50 interactive) | SPEC-0010 |
| `snippets.max_results_cap` | 1000 (evaluation only; the interactive path never exceeds its clamp) | WP-4.10 report |
| `snippets.highlight_folded` | true | WP-4.10 report |
| `snippets.scorer_time_budget_ms` | 20 per result, never more than the remaining S3 headroom | WP-4.10 report |
| `snippets.query_batch_limit` | 8 (only while `embed_query_batch` is missing) | WP-4.10 report + SPEC-0005 |
| `snippets.cache_capacity` | 1024 | WP-1.6 report |

The window bounds are counted in **characters** (as the architecture's
"200–320 characters" says) and the passages are indexed in **characters**
(SPEC-0008), while Rust slicing and the returned offsets are **bytes**: R33
performs the single conversion, and §4.3 keeps all window arithmetic in
characters. A window minimum that cannot be met without crossing the passage span
is shortened to the span, never padded.

### 4.3 Offset conversion and window selection

`SnippetRequest` gives a character span and the document text. The engine builds
one conversion for the passage's text once:

```text
char_to_byte(i) = byte index of the i-th character of document_text
                  (from char_indices; char_to_byte(0) = 0,
                   char_to_byte(char_count) = document_text.len())
```

Validation (R18/R33): `start_char <= end_char <= char_count`, and both mapped
offsets land on character boundaries. The byte range is then fixed for the whole
call; window and sentence arithmetic use character indices and are converted
only when a byte range is produced for the output. `Snippet.end_utf8 -
Snippet.start_utf8` is therefore not the character count for non-ASCII text, and
a test asserts the difference explicitly (R6, R33).

`snippet::window::select` returns the window's `(start_char, end_char)`:

1. Segment the passage into sentences (§5.1). If the passage has no sentence
   boundary, treat the whole passage as one sentence.
2. Score sentences with the active scorer (§5.3); keep the score order with the
   R8-style total tie-break of SPEC-0010 (score desc, sentence start asc).
3. Take the best sentence; expand the window forward sentence by sentence while
   the result stays within `window_max_chars` characters, then backward while it
   stays within `window_min_chars` characters (stopping at the passage span
   either way).
4. If a single sentence exceeds `window_max_chars`, clip its window forward from
   the first query-term match position (or from the sentence start when there is
   none) to the nearest word boundary (or, for scripts without spaces, to the
   last character boundary before the maximum), and set `trailing_truncated`.

### 4.4 Highlight mapping

The places come from `QueryWords` in `seeky-core`, the one matcher of the words of
a query, which the coverage of SPEC-0010 §5.4 and the PDF and HTML previews use
too (ADR-0109 decision 10). It compares folded words, and of the forms that begin
at one word it takes the longest. Places that touch or overlap are one highlight.
Its edges move outward to grapheme boundaries (R3), and the R33 conversion makes a
byte range of it. A highlight is `HighlightKind::Exact` when its text is a form
letter for letter, and `HighlightKind::Folded` otherwise. A match that starts
before the window or ends after it is dropped; a match is never clipped into a
partial word.

### 4.5 Errors

```rust
#[derive(Debug, thiserror::Error)]
pub enum SnippetError {
    #[error("passage span missing")]                        MissingOffsets,
    #[error("passage span out of range")]                   OffsetsOutOfRange { start: u32, end: u32, chars: u32 },
    #[error("span is not on a character boundary")]         NotCharBoundary { char_index: u32 },
    #[error("cancelled")]                                   Cancelled,
    #[error("invalid snippet config: {field}")]             InvalidConfig { field: &'static str },
    #[error("scorer output invalid")]                       InvalidScorerOutput,
}
```

There is no catch-all variant. `MissingOffsets`, `OffsetsOutOfRange`, and
`NotCharBoundary` are **per-result** failures: the engine records a degraded
result (no snippet) and the search succeeds (R18). `InvalidConfig` is a startup
validation error (R24). `InvalidScorerOutput` covers a score vector of the wrong
length or a non-finite value and triggers the heuristic fallback (R26).

### 4.6 Events

The engine forwards snippet degradation through SPEC-0010's event type, not a new
one: `RankingEvent::Degraded { emission: Refined, stage: RankingStage::Snippets,
reason: SnippetScorerAbsent | SnippetScorerError | SnippetScorerBudget }`.
`Snippet.strategy` records which scorer actually produced the snippet, so a
timing-driven fallback is visible in the output as well as in the event (R15,
R26). No event carries snippet or query text (R20).

## 5. Behavior details

### 5.1 Sentence segmentation

- Boundaries follow the Unicode sentence-boundary rules over the passage text and
  are expressed as **character** indices into the canonical text; terminators
  include `.`, `!`, `?`, `。`, `！`, `？`, and the ellipsis, plus paragraph
  breaks. A terminator inside a decimal number, an abbreviation, or an initial
  does not end a sentence.
- Abbreviation list (committed fixture; extend only with a test): Portuguese
  `sr.`, `sra.`, `dr.`, `dra.`, `prof.`, `art.`, `n.º`, `pág.`, `ex.`, `etc.`,
  `vs.`, `cf.`; English `mr.`, `mrs.`, `ms.`, `dr.`, `prof.`, `no.`, `fig.`,
  `eq.`, `e.g.`, `i.e.`, `vs.`, `etc.`, `approx.`, `dept.`, `inc.`
- A terminator followed by a lowercase letter and no space (for example
  `example.com`) is not a boundary; a terminator inside a quoted span keeps the
  quote with the sentence.
- Scripts without spaces (CJK, Thai) use the script's own terminators and
  paragraph breaks; a sentence may be long. No dictionary is required and none
  may be assumed to exist.
- Segmentation runs on the original text (no normalization), so every boundary is
  also a character index into the canonical text and maps to a byte offset by
  R33; the same input always yields the same boundaries.
- A crate providing Unicode segmentation (`unicode-segmentation`, already in the
  workspace lock at 1.13.3, MIT/Apache-2.0) may be used as a direct dependency;
  adding it to `seeky-search`'s `Cargo.toml` is a root-workspace change proposed
  in the WP-4.10 PR (agent-briefs §2 shared files), subject to the ADR-0022
  license check (it passes).

### 5.2 Heuristic scoring (baseline)

Per sentence, in `[0, 1]`:

```text
score = 0.6·coverage + 0.3·position + 0.1·exact_phrase
coverage      = concepts of the query (SPEC-0010-R78) in the sentence / all its concepts
position      = 1 − (sentence index / number of sentences)
exact_phrase  = 1 when a quoted phrase from the query occurs in the sentence, else 0
```

A sentence with no matched term still scores on `position`; the heuristic never
returns NaN, and its score vector is aligned 1:1 with the input.

### 5.3 Model scorers (challengers)

- **Bi-encoder:** embed the query once (reuse the pipeline's query embedding from
  the LRU, SPEC-0002 v2) and each candidate sentence with `TextEmbedder`, using
  `embed_query_batch` when available and at most `snippets.query_batch_limit`
  `embed_query` calls otherwise; score by cosine of the tagged vectors, requiring
  the same `space_id` for both; a space mismatch is `InvalidScorerOutput` and
  fails open. A sentence batch is the unit for cancellation polling.
- **Cross-encoder:** score `(query, sentence)` pairs with `CrossEncoderReranker`
  using `RerankOptions { max_pairs = max_sentences, max_pair_tokens = max_tokens,
  micro_batch_size = 4 }`, which already polls the cancel token between
  micro-batches (SPEC-0005 R13).
- Both are candidates only, never defaults, and both operate on visible results
  only (R25, R30). Their cost is bounded by `max_sentences_examined`; the report
  states the pair count that fits S3.

### 5.4 Degradation and budget

- A per-result failure produces a result without a snippet; the search returns
  success. Counts of degraded results are reported in the outcome, not logged
  with content.
- The remaining S3 headroom takes precedence over `scorer_time_budget_ms`: when
  it is below one call, the scorer is not invoked for that result and the
  heuristic produces the snippet (`SnippetScorerBudget`, `strategy = Heuristic`).
  When a call is started and exceeds the per-result budget, it is abandoned for
  that result and not retried for the next result in the same query while the
  headroom stays below one call. The budget is computed from the stage clock,
  not from the wall clock at request start.
- Snippets are computed sequentially in result order (a bounded batch); the
  engine may parallelize across results only while preserving R15 and R16, and no
  result order may depend on completion order.

### 5.5 Locators and preview

The snippet's locator is the passage's locator, unchanged (R21). The shell uses
it to open the file at the page/line where the OS application supports it
(SPEC-0014 WP-7.7) and to scroll preview to the snippet's byte range; the engine
ships no rendering instructions and no markup (R14, R32). Bidi isolation for RTL
text is the shell's job (SPEC-0014), because the engine must return the exact
slice.

### 5.6 v1 compatibility

SPEC-0002 R25 keeps the v1 `SearchHit` JSON shape. `SearchHit.snippet` is the
snippet `text` (R31) — the bare slice, with no leading or trailing marker (R5);
the shell renders a marker from `leading_truncated`/`trailing_truncated` in the
v2 payload. v1 golden tests do not compare snippet content: the committed
snapshot compares path, character `start`/`end`, page, matched channels, and
score. That exclusion is currently implicit in the snapshot's comparison code;
§7 Q4 asks SPEC-0002 to list the snippet string in the golden test's documented
exclusion list so a future snapshot change cannot start comparing it by accident.
The new engine may produce a different, better snippet string without breaking
the golden test, but no v1 field is added, renamed, or removed.

## 6. Acceptance

### 6.1 Tests

Written before implementation, hardware-free. Fixtures are synthetic and
committed under `crates/seeky-search/tests/fixtures/snippet/`: multilingual
sentences (pt, en, CJK, Thai, Arabic RTL), abbreviation cases, combining-mark and
emoji sequences, CRLF and tab-heavy text, markup-looking text (`<script>` as
literal text), a locator set across page/slide/sheet/line kinds, and a
char/byte fixture where `end_utf8 − start_utf8` differs from the character count.
The heuristic scorer is exercised without any model; model scorers use recording
fakes of the SPEC-0005 traits.

| Test | Layer | Requirements |
|---|---|---|
| `snippet_extraction_is_pure_over_its_inputs` + inspection | unit / inspection | R1 |
| `snippet_text_is_the_exact_document_slice`, `slice_offsets_round_trip` | property / unit | R2 |
| `boundaries_never_split_a_code_point_or_grapheme`, `combining_marks_stay_with_their_base` | property / unit | R3 |
| `snippet_preserves_whitespace_and_diacritics`, `legacy_whitespace_collapse_is_not_applied` | property / unit | R4 |
| `snippet_text_never_contains_an_injected_ellipsis`, `truncation_flags_match_the_offsets`, `v1_snippet_string_is_the_bare_slice` | unit / property | R5 |
| `window_respects_min_and_max_bounds`, `window_clips_at_sentence_then_word_boundary`, `window_never_crosses_passage_span`, `window_bounds_are_characters_not_bytes` | unit | R6 |
| `segmentation_abbreviation_table_pt_and_en`, `segmentation_handles_cjk_and_thai`, `segmentation_is_platform_independent` | unit / property | R7 |
| `snippet_comes_from_one_passage_only`, `snippets_never_concatenate_gaps` | unit / property | R8 |
| `highlights_are_sorted_non_overlapping_and_in_bounds`, `highlight_spans_match_the_original_text`, `no_highlight_overlaps_another` | unit / property | R9 |
| `semantic_only_match_returns_snippet_without_highlights`, `highlights_only_where_a_query_term_occurs` | unit / property | R10 |
| `a_query_without_a_word_returns_the_leading_window` | unit | R11 |
| `no_whitespace_is_inserted_for_unspaced_scripts` | property (byte comparison) | R12 |
| `snippet_is_locale_and_timezone_independent`, `folding_tables_match_the_active_analyzer_version` | property / unit | R13 |
| `snippet_never_emits_generated_markup`, `angle_brackets_pass_through_unchanged` | property / unit | R14 |
| `snippet_extraction_is_deterministic_given_a_fixed_scorer_outcome`, `budget_fallback_is_reported_as_strategy` | property / unit (fake clock) | R15 |
| `work_is_bounded_by_config`, `no_snippet_beyond_max_results`, `evaluation_depth_above_cap_gets_no_snippet_and_is_counted` | unit (counting scorer) | R16 |
| `cancel_is_polled_between_results_and_batches` | unit (instrumented fake) | R17 |
| `missing_offsets_are_typed_and_degrade_one_result`, `offsets_out_of_range_do_not_fail_the_search`, `reversed_span_is_reported_not_sliced` | unit | R18 |
| `snippet_engine_never_panics_on_arbitrary_input`, `non_finite_scorer_output_is_rejected` | property / unit | R19 |
| `snippet_errors_and_spans_contain_no_sentinels` | unit (capturing subscriber) | R20 |
| `locator_is_passed_through_unchanged`, `locator_never_derived_from_offsets` | unit / property | R21 |
| `char_span_maps_to_the_expected_byte_range`, `char_to_byte_conversion_happens_once`, `char_span_at_the_text_end_maps_to_the_last_boundary` | property / unit | R33 |
| `snippet_scorer_is_send_sync`, `heuristic_scorer_implements_the_trait` + inspection | compile / unit / inspection | R22 |
| `heuristic_snippets_work_without_any_model`, `snippets_load_no_session` | integration / unit | R23 |
| `scorer_selection_enum_is_closed_and_defaults_to_heuristic`, `model_scorer_is_resolved_by_manifest_task` + inspection | unit / inspection | R24 |
| `model_scorer_receives_bounded_truncated_candidates`, `bi_encoder_uses_query_batch_within_the_limit`, `scorer_without_tokenizer_is_ineligible` + inspection | unit | R25 |
| `absent_scorer_falls_back_to_heuristic`, `scorer_error_fails_open_with_typed_event`, `slow_scorer_is_abandoned_within_its_budget`, `s3_headroom_below_one_call_skips_the_scorer` | unit (fake clock/signal) | R26 |
| `challengers_run_behind_the_scorer_trait` + `cargo deny check bans` | unit / inspection | R27 |
| `snippet_metrics_match_reference_values` + WP-4.10 pre-registration, report, and ADR | unit (`seeky-eval`) / benchmark / review | R28 |
| `scorer_cache_hit_avoids_model_call`, `scorer_cache_is_bounded_and_not_persisted`, `scorer_cache_key_never_appears_in_logs` | unit | R29 |
| `hybrid_emits_before_any_snippet_is_computed`, `snippet_degradation_reports_the_snippets_stage` + inspection | integration / unit | R30 |
| `v1_search_results_and_payload_are_unchanged`, `golden_lexical`, `golden_hybrid_cpu`, `search_hit_snippet_is_the_snippet_text` | integration (`seeky-engine`) / unit | R31 |
| `highlight_ranges_are_valid_into_the_hit_snippet` (engine, `tests/progressive_sessions.rs`) + inspection | unit / inspection | R32 |

Timing and concurrency tests use a fake clock, barriers, and channels; never
`sleep` (AGENTS.md §6). Unit tests never assert ranking quality; snippet quality
is the WP-4.10 report and the metric test above only checks the metric
implementation against hand-computed fixtures.

### 6.2 Benchmark gates and the two snippet metrics

SPEC-0003 §4.4 does not define snippet metrics (it only reserves an optional
"passage/snippet" slot in the report aggregate). The adoption gate is therefore
measured with the two definitions below, implemented in `seeky-eval` and used by
`seeky-bench`; §7 Q1 asks SPEC-0003 to adopt them in §4.4.

**Unit of evaluation.** A judged (query, document) pair from the split's qrels
with document grade ≥ 2 and at least one gold `evidence_spans` entry on a judged
passage of that document (SPEC-0004 §4.6). Both the gold span and the returned
snippet are byte ranges into the same canonical document text
(`evidence_spans.start_utf8/end_utf8`; `Snippet.start_utf8/end_utf8`).

**Returned snippet for a pair.** The snippet of the highest-ranked returned
passage of that document; a pair with no returned snippet (not returned, beyond
`max_results`, or degraded) counts as a miss with zero overlap and is reported by
count, never silently dropped.

**Evidence-hit rate.**

```text
hit(pair) = 1 if the returned snippet's byte range intersects the union of the
                pair's gold evidence spans (intersection ≥ 1 byte), else 0
micro     = Σ hit(pair) / N(pairs)
macro     = mean over queries of (Σ hit / pairs in that query)
```

**Span F1** (byte granularity, so nested or overlapping gold spans cannot
double-count):

```text
overlap(pair) = |snippet_bytes ∩ union(gold_span_bytes)|
precision     = overlap / max(1, |snippet_bytes|)
recall        = overlap / max(1, |gold_span_bytes|)
F1            = 2·P·R / (P + R)   (0 when P + R = 0)
micro         = harmonic mean of (Σ overlap / Σ |snippet|) and (Σ overlap / Σ |gold|)
macro         = mean of per-pair F1 over queries
```

Both metrics are reported per language slice and per query category, with 95 %
bootstrap CIs and the paired randomization test of methodology §6; a difference
inside the CI is a tie. A snippet that spans another passage cannot occur (R8),
so gold spans and snippets are compared inside one passage.

| Gate | Dataset/split | Tier | Threshold | Baseline report |
|---|---|---|---|---|
| S3 (Refined with snippets over the Hybrid ordering; reranking excluded per ADR-0027) | `sdc-m` | T1 CPU-only | ≤ 400 ms p95 | B0, B3 |
| S4 (cancellation of a snippet pass, stale query) | `sdc-m` | T1 CPU-only | ≤ 5 ms | B0 |
| Snippet evidence-hit rate and span F1 (heuristic vs bi-encoder vs cross-encoder, frozen inputs) | annotated subset of `sdc-test` (the pairs defined above) | T1 CPU-only | preregistered minimum effect with a CI excluding zero on ≥ 1 metric, no significant regression on the other, S3 met | WP-4.10 report |
| S2 unchanged (until step S5.6 of plan `2026-12-25-search-ranking`, no snippets in Hybrid) | `sdc-m` | T1 CPU-only | ≤ 120 ms p95 | B0 |
| S1 and S2 with the heuristic snippets of the first lists (R30, from step S5.6 on) | `sdc-m` | T1 CPU-only | ≤ 30 ms and ≤ 120 ms p95 | the same build without snippets |

A scorer that wins on quality but misses S3 is ineligible; a scorer that ties
keeps the heuristic (methodology §6, §7).

### 6.3 Inspection

- The snippet engine performs no I/O and calls no store or inference type
  directly; model scorers enter only through `SnippetScorer` (R1, R27).
- The char→byte conversion exists once, in `snippet/offsets`; no other module in
  `seeky-search` slices a document by a passage span (R33).
- No HTML, Markdown, or escape-sequence construction in `snippet/` (R14).
- No locale-dependent API (`to_lowercase` with locale data, `strftime`, OS
  collation) in the snippet path (R13); folding tables come from the active
  analyzer version.
- No snippet or query content in errors, spans, or events (R20).
- The heuristic path loads no model (R23).

## 7. Risks and open questions

| # | Question or risk | Proposed default in this draft | Who decides / when | Blocking acceptance? |
|---|---|---|---|---|
| Q1 | **Snippet metric ownership.** SPEC-0003 §4.4 defines no evidence-hit rate or span F1; this spec defines both in §6.2 so the adoption gate is measurable. Without the definitions in the harness spec, a report cannot compare scorers. | Adopt §6.2's definitions as-is; ask SPEC-0003 (next version) to add them to §4.4 and to the report aggregate. The metric code lives in `seeky-eval`, the report is WP-4.10's. | SPEC-0003 author + WP-4.10 | No (definitions are normative here) |
| Q2 | **Query-priority batch.** `TextEmbedder` exposes batch-1 `embed_query` (query pool) and `embed_passages` (indexing pool); a bi-encoder challenger needs a small batch on the query-latency session. | Ask SPEC-0005 for an additive `embed_query_batch(&self, texts: &[&str], cancel)` (same session pool, same cancellation); until it exists, R25 caps `embed_query` calls at 8 and falls back to the heuristic above that. | SPEC-0005 + WP-4.10 | No (R25 fallback) |
| Q3 | **Read side for spans.** The implemented `PassageView` exposes `id`, `file_id`, `ordinal`, `text`, `page` only — no `start_offset`/`end_offset`/`locator` — so the pipeline cannot build `PassageSpan` from hydration today; `ChunkContext` in `seeky-store` does carry them on the search path. | Read spans from the search path (already available) for v1; ask SPEC-0006 (next version) to expose them in `PassageView` and the evaluator. | SPEC-0006 + WP-4.10 | No |
| Q4 | **The v1 golden excludes the snippet string only by convention.** SPEC-0002 §5.5 lists the compared fields; the snippet string is not asserted today, but the exclusion is not documented, so a future snapshot change could start comparing it. | Ask SPEC-0002 for a one-line note in §5.5 that `SearchHit.snippet` is excluded from the golden comparison; the note does not change any payload. | SPEC-0002 author | No |
| Q5 | **`SearchHit.snippet` content changes** (from collapsed whitespace to exact slices) even though its type does not; and the v1 string has no marker where v1 used to add `…`. | The type and field are unchanged (R31); the v1 string is the bare slice (R5) and the shell renders markers from the v2 flags. The improvement is user-visible and recorded in `CHANGELOG.md` by the implementing WP. | WP-4.10 + orchestrator records | No |
| Q6 | **Segmentation dependency ownership.** `unicode-segmentation` is in the lock transitively but not a direct `seeky-search` dependency; adding it touches the root `Cargo.toml` (orchestrator's shared file, agent-briefs §2). | Use it, licensed MIT/Apache-2.0 (ADR-0022 passes); the WP-4.10 PR proposes the one-line insertion. Fallback if declined: byte-level rules with the committed abbreviation table, which lose grapheme safety for exotic emoji. | Orchestrator + WP-4.10 | No |
| Q7 | **Quoted-phrase snippets.** A result kept only because of an exact phrase (SPEC-0010 R14) may be long, and the phrase may be split by the window. | Prefer a window containing the phrase; if none fits, the phrase match moves the window start to the phrase's first term. | WP-4.10 implementer | No |
| Q8 | **RTL excerpts.** Arabic/Hebrew sentences with mixed digits and Latin tokens need bidi isolation when rendered, which the engine cannot do in plain text. | The engine returns the exact slice; the shell owns bidi isolation (SPEC-0014). Recorded here so the UI spec does not assume engine-side ordering. | SPEC-0014 | No |
| Q9 | **Empty document text** (extraction produced nothing) has no valid window. | Return `MissingOffsets`-class degradation (no snippet) for a zero-length text or span; the result still shows title and locator. | WP-4.10 implementer | No |
| R-a | A model scorer reintroduces the Gety pattern (a model on the query path with no measured gain). The default stays heuristic until a significant, in-budget win (R24, R28). | Keep the heuristic default | WP-4.10 report + ADR | No |
| R-b | Sentence-level scoring can pick a grammatical but irrelevant sentence when no query term occurs (semantic-only); the highlight list is then empty and the user sees no match. | Prefer the passage's first sentence on ties, and never fabricate highlights (R10); the bake-off measures evidence-hit rate for exactly this case. | WP-4.10 report | No |

Cross-spec positions:

- **SPEC-0002 (Implemented v1/v1.1):** `SearchHit`, its JSON shape, and the v1
  golden tests are unchanged; structured snippet data is additively v2 (R31). The
  only asks are the golden exclusion note (Q4) and the v2 payload itself.
- **SPEC-0002 v2 (WP-4.3):** owns progressive payloads, stage emission, and the
  query-embedding LRU the bi-encoder challenger reuses; this spec adds no API.
- **SPEC-0005:** owns `TextEmbedder`, `TaggedVector`, `CrossEncoderReranker`,
  `RerankOptions`, `CancelToken`, and `InferError`; `SnippetScorer` is a
  `seeky-core` trait in the same style (ADR-0019 decision 1 names the snippet
  scorer as one of those roles). Q2's `embed_query_batch` is an additive ask.
- **SPEC-0006:** owns storage and hydration; this spec needs `start_offset`,
  `end_offset`, and `locator` on the read side (Q3) and adds no schema.
- **SPEC-0008:** owns the character-span unit; this spec converts it to bytes
  once (R33) and never reinterprets it.
- **SPEC-0010:** owns the Refined emission and the `Snippets` stage plus the
  `SnippetScorer*` degrade reasons that R26/R30 name; this spec owns segmenting,
  windowing, and highlighting inside a passage (coordination agreed in v0.2 of
  both drafts).
- **SPEC-0014 (WP-7.7):** owns escaping, rendering, bidi, scroll-to-highlight,
  and open-at-locator; the engine ships text and spans only.
- **ADR-0021:** no summary, paraphrase, caption, or generated text; the engine
  selects original text only (R2, R4).
- **ADR-0027:** snippets stay inside S3 and never block Hybrid; reranking is a
  separate progressive step.

Document conflict found while drafting, for the record: the architecture
([retrieval-engine.md](../architecture/retrieval-engine.md) §8) lists snippets in
the **Refined** stage while the plan's Phase 4 row historically grouped reranking
with Refined; ADR-0027 decision 1 resolved this in favour of S3 without
reranking, and both this spec and SPEC-0010 follow the ADR. No further fix is
needed, and §7 Q5 records the user-visible snippet-string change.

## 8. Changelog

| Version | Date | Change |
|---|---|---|
| 0.4 | 2026-12-26 | [ADR-0111](../adr/0111-the-screen-says-what-happened.md), plan `2026-12-25-search-ranking`, step S5.1: R30. From step S5.6 on, every emission carries snippets; the first two use the heuristic scorer |
| 0.3 | 2026-12-26 | R9, R11, and R13 change, since step S3.9, because the words of a query are read once ([ADR-0109](../adr/0109-the-words-of-a-query-are-read-once.md), plan `2026-12-25-search-ranking`): the terms are the concepts of SPEC-0010-R78, and the snippet has no list of stopwords of its own |
| 0.1 | 2026-12-01 | Records only: section 6.1 now names the test that exists for R32 (`highlight_ranges_are_valid_into_the_hit_snippet`), as `tools/spec-tests` reports it; no requirement text changed. |
| 0.1 | 2026-11-29 | Initial Draft for WP-4.10 |
| 0.2 | 2026-11-29 | First-review revision: added the character-span → byte-range rule and its tests (R33, §4.3); defined the two snippet metrics in §6.2 so the adoption gate is measurable (R28); `RankingStage::Snippets` and the `SnippetScorer*` degrade reasons now name a real event (R26, R30); named the query-priority batch method and its cap (R25, §7 Q2); determinism qualified to a fixed scorer outcome (R15); plus the review's non-blocking corrections (bare-slice v1 string, char-based window bounds, evaluation depth cap, tokenizer budgets, S3-headroom precedence, engine enum values, analyzer-version folding tables, golden exclusion note) |
| 0.2 | 2026-11-29 | Delegated acceptance (ADR-0029) after the re-review of v0.2: status set to `Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029)`; the SPEC-0008 reference now links the accepted document (rebase onto `0eea3fa`); no requirement text changed. Decision log D-0029, D-0031, D-0033. |
