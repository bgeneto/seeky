//! Ranking pipeline configuration and evaluation diagnostics (SPEC-0010).
//!
//! These types are data only: `seeky-search` computes with them and
//! `seeky-engine` wires them. They name no search, store, or inference type
//! (SPEC-0010-R1), so this module keeps the crate's `serde` + `thiserror`
//! dependency set; the canonical-JSON writer and the SHA-256 digest of R4 are
//! implemented here rather than pulled in as new dependencies.
//!
//! One struct, one version. `RankingConfig::canonical_json` renders the sorted,
//! compact, platform-independent form and `RankingConfig::config_hash` hashes
//! it for the run record (SPEC-0010-R4). A field added, removed, or retyped
//! bumps [`RANKING_CONFIG_VERSION`]; a value change never does (§4.2).

use crate::{DocId, FilenameScoring, PassageId, RetrieverKind, SearchOutcome, SnippetEngineKind};
use serde::{Deserialize, Serialize};

/// Shape version of [`RankingConfig`] at SPEC-0010 v0.2 (R4).
///
/// Version 2 adds the SPEC-0011 snippet keys to [`SnippetConfig`], version 3
/// the section `score` (ADR-0110). A field added, removed, or retyped bumps
/// this value, a value change never does.
pub const RANKING_CONFIG_VERSION: u32 = 3;

/// Floor of the configured rerank depth, in pairs (SPEC-0010-R44; ADR-0027
/// decision 3).
///
/// The floor bounds the *configured* depth: an enabled rerank stage must offer
/// at least this many pairs, so the pair count of one call can never be
/// smaller than the floor when enough candidates exist. It never overruns the
/// S6 budget: a query whose remaining headroom cannot fit the floor is skipped
/// instead (SPEC-0010 5.5).
pub const RERANK_PAIR_FLOOR: usize = 10;

/// Budget of the reranked emission at the default depth, in milliseconds from
/// query submission (S6; ADR-0027 decision 2, amended by ADR-0081).
///
/// The remaining headroom of a pass is this value minus the time already
/// spent; [`RerankConfig::latency_budget_ms`] overrides it when set.
pub const S6_RERANK_BUDGET_MS: u64 = 500;

// ---------------------------------------------------------------------------
// RankingConfig and its sub-configs (§4.2)
// ---------------------------------------------------------------------------

/// Every ranking knob of one pipeline pass (SPEC-0010 §4.2, R2).
///
/// The defaults are the "Initial value" column of SPEC-0010 §4.2 and are owned
/// by the reports named there; no default changes without that report (R57).
/// Every search runs with one of these; there is no ranking without it
/// (SPEC-0010-R1, ADR-0105).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RankingConfig {
    /// JSON shape version; [`RANKING_CONFIG_VERSION`] at this spec version.
    pub version: u32,
    /// Per-retriever candidate depths; `0` disables a retriever (R3).
    pub candidate: RankingCandidateDepths,
    /// Fusion strategy, `k`, and weights.
    pub fusion: FusionConfig,
    /// Document layer switch, passage cap, and signal weights.
    pub document: DocumentConfig,
    /// Near-duplicate and boilerplate controls.
    pub dedupe: DedupeConfig,
    /// BM25, dense, and cross-encoder length correction.
    pub length: LengthConfig,
    /// Progressive reranking depth and budget.
    pub rerank: RerankConfig,
    /// MMR diversity and the final per-document passage limit.
    pub diversity: DiversityConfig,
    /// Snippet stage: scorer, window bounds, work caps (SPEC-0011).
    pub snippets: SnippetConfig,
    /// Query analysis, filters, and class rules (WP-4.2).
    pub query: QueryConfig,
    /// The one relevance score and its switch (SPEC-0010-R85, R93).
    #[serde(default)]
    pub score: ScoreConfig,
    /// Scoring mode of the `sql-filename` backend (SPEC-0006-R23, R57; ADR-0083).
    #[serde(default)]
    pub filename_scoring: FilenameScoring,
}

impl Default for RankingConfig {
    fn default() -> Self {
        Self {
            version: RANKING_CONFIG_VERSION,
            candidate: RankingCandidateDepths::default(),
            fusion: FusionConfig::default(),
            document: DocumentConfig::default(),
            dedupe: DedupeConfig::default(),
            length: LengthConfig::default(),
            rerank: RerankConfig::default(),
            diversity: DiversityConfig::default(),
            snippets: SnippetConfig::default(),
            query: QueryConfig::default(),
            score: ScoreConfig::default(),
            filename_scoring: FilenameScoring::Scored,
        }
    }
}

/// Candidate depth per first-stage retriever; `0` means disabled (R3).
///
/// Distinct from the SPEC-0002 `CandidateDepths`: this type also carries the
/// visual channel, which is off until the optional pack exists (SPEC-0016).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RankingCandidateDepths {
    /// Filename/path candidates.
    pub filename: usize,
    /// Lexical candidates.
    pub lexical: usize,
    /// Dense candidates.
    pub dense: usize,
    /// Visual candidates; `0` when the pack is not deployed.
    pub visual: usize,
}

impl Default for RankingCandidateDepths {
    fn default() -> Self {
        Self {
            filename: 40,
            lexical: 200,
            dense: 200,
            visual: 0,
        }
    }
}

/// Fusion strategy (closed set, R42).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FusionKind {
    /// Reciprocal rank fusion, equal weights, ADR-0003 baseline (default).
    #[default]
    Rrf,
    /// Reciprocal rank fusion with the per-retriever weights below.
    WeightedRrf,
    /// Per-ranking min-max normalized scores, then a weighted sum.
    Convex,
    /// Reciprocal rank fusion with the per-class weight table.
    QueryClassWeighted,
}

/// Fusion configuration: strategy, `k`, and weights.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FusionConfig {
    /// Selected strategy; `rrf` until the WP-4.7 report and an ADR (R42).
    pub kind: FusionKind,
    /// RRF `k`; must be finite and greater than zero (R3).
    pub k: f64,
    /// Per-retriever weights, all `1.0` at the ADR-0003 baseline.
    pub weights: FusionWeights,
    /// Per-query-class weights used by [`FusionKind::QueryClassWeighted`].
    pub class_weights: ClassWeights,
}

impl Default for FusionConfig {
    fn default() -> Self {
        // ADR-0054 (2026-12-01): 1.0 progressive fusion default (`u0b-cand-b`);
        // ADR-0083 (2026-12-07): Identifier class `lexical = 2.0` (D15);
        // ADR-0086 (2026-12-08): Navigational class `filename = 4.0`
        // (Decision 2, the smallest eligible arm of the pre-registered grid).
        Self {
            kind: FusionKind::QueryClassWeighted,
            k: 60.0,
            weights: FusionWeights::default(),
            class_weights: ClassWeights {
                navigational: FusionWeights {
                    filename: 4.0,
                    ..FusionWeights::default()
                },
                conceptual: FusionWeights {
                    dense: 3.0,
                    lexical: 1.0,
                    filename: 0.1,
                    visual: 1.0,
                },
                identifier: FusionWeights {
                    dense: 1.0,
                    lexical: 2.0,
                    filename: 0.1,
                    visual: 1.0,
                },
                ..ClassWeights::default()
            },
        }
    }
}

impl FusionConfig {
    /// The WP-4.7 identifier-emphasis **candidate**, not a default (R42, R57).
    ///
    /// The fusion bake-off measured the filename channel as the only
    /// significant lever: its as-built order is recency plus a boolean
    /// substring match, so an identifier query's rank-1 lexical exact match
    /// competes with a filename rank 1 that carries no name-similarity signal
    /// (`docs/benchmarks/results/2026-11-29-fusion-bakeoff/report.md`).
    /// This table keeps the ADR-0003 `k` and the lexical and dense channels at
    /// their baseline weight and down-weights **only** the filename channel for
    /// the identifier class to the report's measured 0.1 row. Every other class
    /// stays at the equal-weight baseline, so the candidate changes exactly one
    /// thing an ablation can attribute.
    ///
    /// The default stays `rrf` with equal weights until a report and, if this
    /// candidate wins, an ADR superseding ADR-0003 (R42). This constructor only
    /// gives the measurement one reproducible value to run.
    #[must_use]
    pub fn identifier_emphasis_candidate() -> Self {
        Self {
            kind: FusionKind::QueryClassWeighted,
            class_weights: ClassWeights {
                identifier: FusionWeights {
                    filename: 0.1,
                    ..FusionWeights::default()
                },
                ..ClassWeights::default()
            },
            ..Self::default()
        }
    }
}

/// Weights per retriever kind; the visual channel gets its own slot.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FusionWeights {
    /// Filename retriever weight.
    pub filename: f64,
    /// Lexical retriever weight.
    pub lexical: f64,
    /// Dense retriever weight.
    pub dense: f64,
    /// Visual channel weight.
    pub visual: f64,
}

impl Default for FusionWeights {
    fn default() -> Self {
        Self {
            filename: 1.0,
            lexical: 1.0,
            dense: 1.0,
            visual: 1.0,
        }
    }
}

impl FusionWeights {
    /// Weight of one tagged ranking; an image-modality ranking uses `visual`.
    #[must_use]
    pub fn for_retriever(&self, kind: RetrieverKind) -> f64 {
        match kind {
            RetrieverKind::Filename => self.filename,
            RetrieverKind::Lexical => self.lexical,
            RetrieverKind::Dense => self.dense,
        }
    }
}

/// One weight table per query class (WP-4.7 owns the values).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ClassWeights {
    /// Navigational queries.
    pub navigational: FusionWeights,
    /// Identifier-bearing queries.
    pub identifier: FusionWeights,
    /// Conceptual queries.
    pub conceptual: FusionWeights,
    /// Mixed queries.
    pub mixed: FusionWeights,
}

impl ClassWeights {
    /// Weight table of one query class.
    #[must_use]
    pub fn for_class(&self, class: QueryClass) -> &FusionWeights {
        match class {
            QueryClass::Navigational => &self.navigational,
            QueryClass::Identifier => &self.identifier,
            QueryClass::Conceptual => &self.conceptual,
            QueryClass::Mixed => &self.mixed,
        }
    }
}

/// Document layer configuration (§5.4; behavior lands in WP-4.4).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DocumentConfig {
    /// Whether the document layer runs its weighted aggregation.
    pub enabled: bool,
    /// Maximum passages per document kept for later stages (R23).
    pub passages_per_document: usize,
    /// `k` of the `p_topk` signal.
    pub topk_k: usize,
    /// Signal weights; `length` ships at zero until the WP-4.6 report (R38).
    pub weights: DocumentWeights,
    /// When `true`, the `title` signal uses the absolute normalized filename
    /// score clamped to `[0, 1]` instead of min-max normalizing over the
    /// surfaced documents (ADR-0083 S4.5; default `false`).
    #[serde(default)]
    pub absolute_title_signal: bool,
    /// When `true`, non-reranked emissions (Hybrid / Refined) aggregate and
    /// emit `document.score` with the post-rerank `p_max 10 : title 1` weights
    /// instead of raw `best.score` (ADR-0083 S3.4; default `false`).
    #[serde(default)]
    pub order_non_reranked_by_document_score: bool,
}

impl Default for DocumentConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            passages_per_document: 8,
            topk_k: 3,
            weights: DocumentWeights::default(),
            absolute_title_signal: false,
            order_non_reranked_by_document_score: false,
        }
    }
}

/// Weights of the named document signals (§5.4).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DocumentWeights {
    /// Best passage score weight.
    pub p_max: f64,
    /// Top-k mean passage score weight.
    pub p_topk: f64,
    /// Query-term coverage weight.
    pub coverage: f64,
    /// Filename signal weight.
    pub title: f64,
    /// Retriever consensus weight.
    pub consensus: f64,
    /// Length prior weight; zero until WP-4.6 (R38).
    pub length: f64,
}

impl Default for DocumentWeights {
    fn default() -> Self {
        Self {
            p_max: 1.0,
            p_topk: 1.0,
            coverage: 1.0,
            title: 1.0,
            consensus: 1.0,
            length: 0.0,
        }
    }
}

/// Near-duplicate and boilerplate configuration (§5.4; WP-4.5).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DedupeConfig {
    /// Whether dedupe runs at all.
    pub enabled: bool,
    /// SimHash Hamming threshold; `None` means exact-hash collapse only.
    pub simhash_hamming_threshold: Option<u32>,
    /// Maximum size ratio of a collapsible pair; must be at least 1.
    pub max_size_ratio: f64,
    /// Passage cosine threshold; `None` disables the vector rule.
    pub passage_cosine_threshold: Option<f64>,
    /// Document frequency at which a passage counts as boilerplate.
    pub boilerplate_df_threshold: usize,
    /// Multiplier for a boilerplate passage; never removes it (R32).
    pub boilerplate_factor: f64,
}

impl Default for DedupeConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            simhash_hamming_threshold: None,
            max_size_ratio: 1.5,
            passage_cosine_threshold: None,
            boilerplate_df_threshold: 8,
            boilerplate_factor: 0.5,
        }
    }
}

/// Length-bias correction configuration (§5.4; WP-4.6).
///
/// Every correction is off at this spec version: `dense_min_tokens` is unset,
/// the buckets are neutral, and the document `length` weight is zero (R38).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LengthConfig {
    /// BM25 `k1` of the generation's analyzer family.
    ///
    /// R34 delivers it to the lexical backend with the query as
    /// [`crate::Bm25Parameters`]; the as-built pair keeps the stock scorer, and
    /// an explicit pair this backend cannot honor is a typed failure.
    pub bm25_k1: f64,
    /// BM25 `b` of the generation's analyzer family; see [`Self::bm25_k1`].
    pub bm25_b: f64,
    /// Enables the dense length calibration; `None` keeps it off (R35, R38).
    ///
    /// R35 applies the bucket factor to *each* dense candidate once this gate is
    /// set, so the field is the switch, not a per-candidate threshold: with a
    /// value set, every candidate's raw dense score is multiplied by the factor
    /// of its token bucket before the dense ranking is formed. `None` is the
    /// shipped state and the identity.
    pub dense_min_tokens: Option<usize>,
    /// Length buckets with their score factor.
    pub buckets: Vec<LengthBucket>,
    /// Reference token count of the document length prior.
    pub reference_tokens: usize,
    /// Curve parameter of the document length prior.
    pub prior_gamma: f64,
}

impl Default for LengthConfig {
    fn default() -> Self {
        Self {
            bm25_k1: 1.2,
            bm25_b: 0.75,
            dense_min_tokens: None,
            buckets: [32, 64, 128, 256, 512, 1024, 2048]
                .into_iter()
                .map(|tokens| LengthBucket {
                    tokens,
                    factor: 1.0,
                })
                .collect(),
            reference_tokens: 1000,
            prior_gamma: 0.1,
        }
    }
}

/// One length bucket: an upper token bound and its score factor.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LengthBucket {
    /// Upper bound of the bucket in tokens.
    pub tokens: usize,
    /// Multiplier applied inside the bucket; `1.0` is neutral.
    pub factor: f64,
}

/// Reranker configuration (§5.5; ADR-0027; WP-4.8).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RerankConfig {
    /// Whether the reranked emission may run.
    pub enabled: bool,
    /// Number of top documents considered for reranking.
    pub documents: usize,
    /// Passages per document sent to the reranker (1–2, R44).
    pub passages_per_document: usize,
    /// Pair token budget passed to the model.
    pub token_budget: usize,
    /// Hard pair cap of one call.
    pub max_pairs: usize,
    /// Micro-batch size of one reranker call.
    pub micro_batch: usize,
    /// Confidence margin above which a navigational query skips reranking.
    pub skip_margin: Option<f64>,
    /// Capacity of the process-local score cache.
    pub cache_capacity: usize,
    /// Latency budget in milliseconds; `None` uses the S6 remainder.
    pub latency_budget_ms: Option<u64>,
    /// What the probability of the reranker adds to the score of a document
    /// that it read (R91). Used only with `score.enabled`.
    pub weight: f64,
}

impl Default for RerankConfig {
    fn default() -> Self {
        // WP-4.8 / U5 (D-0177): reranking is opt-in (default-off) for 1.0,
        // with the measured 10x1 = 10-pair profile when enabled in Settings.
        Self {
            enabled: false,
            documents: 10,
            passages_per_document: 1,
            token_budget: 512,
            max_pairs: 10,
            micro_batch: 4,
            skip_margin: None,
            cache_capacity: 1024,
            latency_budget_ms: None,
            weight: 0.2,
        }
    }
}

/// MMR diversity configuration (§5.6; WP-4.9).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DiversityConfig {
    /// Whether MMR runs.
    pub enabled: bool,
    /// MMR relevance weight.
    pub lambda: f64,
    /// Relevance floor as a fraction of the best candidate's relevance.
    pub min_rel_ratio: f64,
    /// Maximum passages shown per document in the final result (R53).
    pub passages_per_document: usize,
    /// Similarity used when document vectors are unavailable.
    pub fallback_similarity: SimilarityFallback,
}

impl Default for DiversityConfig {
    fn default() -> Self {
        Self {
            // ADR-0051: MMR is off in the 1.0 progressive default. The Q1
            // re-run on `sdc-v2` dev measured the old 0.25 floor 1.74 points
            // below off (95 % CI [0.82, 2.83]) and 12.63 points below off on
            // the mixed category; floor 0 is identical to off. Keeping the
            // mechanism available behind the config costs nothing and leaves
            // WP-4.9 reversible.
            enabled: false,
            lambda: 0.8,
            min_rel_ratio: 0.25,
            passages_per_document: 3,
            fallback_similarity: SimilarityFallback::JaccardShingles,
        }
    }
}

impl DiversityConfig {
    /// The WP-4.9 **candidate**: λ 0.8 with the relevance floor removed.
    ///
    /// The diversity report measured the initial `min_rel_ratio = 0.25` at a
    /// 1.56-point exploratory cost (above Q7's 1.0-point limit) and the same
    /// arm with the floor at 0.0 at 0.87 points, with distinct relevant@10
    /// moving in the right direction
    /// (`docs/benchmarks/results/2026-11-29-mmr/report.md` §4–§5). This
    /// constructor is the reproducible value the report runs. The Q1 re-run
    /// found floor 0 identical to MMR off (ADR-0051), so the 1.0 default keeps
    /// `enabled = false`; when diversity is enabled, the §4.2 value 0.25 is
    /// still the default floor.
    #[must_use]
    pub fn floor_zero_candidate() -> Self {
        Self {
            enabled: true,
            min_rel_ratio: 0.0,
            ..Self::default()
        }
    }
}

/// Fallback document similarity when the active generation has no vectors.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SimilarityFallback {
    /// Jaccard of passage shingle sets; the default (R51).
    #[default]
    JaccardShingles,
    /// No penalty; the spec's `none` value.
    #[serde(rename = "none")]
    NoPenalty,
}

/// Snippet stage configuration (SPEC-0011 §4.2; WP-4.10).
///
/// Values are the SPEC-0011 "Initial value" column and are owned by the WP-4.10
/// report; no default changes without that report and, where a rule is set, an
/// ADR (ADR-0029). Window bounds are counted in **characters** while every
/// emitted offset is a **byte** offset (SPEC-0011-R6, R33).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetConfig {
    /// Whether snippets are produced.
    pub enabled: bool,
    /// Active scorer; `heuristic` is the default (R24).
    pub engine: SnippetEngineKind,
    /// Lower bound of a snippet window, in characters.
    pub window_min_chars: usize,
    /// Upper bound of a snippet window, in characters.
    pub window_max_chars: usize,
    /// Candidate sentences scored per result (R16).
    pub max_sentences_examined: usize,
    /// Results dressed per query; defaults to the interactive response depth.
    pub max_results: usize,
    /// Hard evaluation-only ceiling of [`Self::max_results`] (R16).
    pub max_results_cap: usize,
    /// Whether diacritic-folded matches are highlighted (R9).
    pub highlight_folded: bool,
    /// Per-result budget of a model scorer; never more than the S3 headroom.
    pub scorer_time_budget_ms: u64,
    /// Call cap while `TextEmbedder::embed_query_batch` is missing (R25).
    pub query_batch_limit: usize,
    /// Capacity of the process-local scorer cache (WP-1.6 value; R29).
    pub cache_capacity: usize,
}

impl Default for SnippetConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            engine: SnippetEngineKind::Heuristic,
            window_min_chars: 200,
            window_max_chars: 320,
            max_sentences_examined: 60,
            max_results: 50,
            max_results_cap: 1000,
            highlight_folded: true,
            scorer_time_budget_ms: 20,
            query_batch_limit: 8,
            cache_capacity: 1024,
        }
    }
}

/// How non-identifier context words enter the FTS5 lexical clause of an
/// identifier-bearing query (SPEC-0010-R70, ADR-0083).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdentifierContext {
    /// The first `({context}) AND ({identifier})` clause: a knob for variants,
    /// no longer the default of any search (ADR-0083, ADR-0105).
    #[default]
    Required,
    /// Only the identifier group(s) enter the FTS5 `MATCH`; context words
    /// never filter or score in BM25.
    Dropped,
    /// `({identifier}) AND ({context} OR {identifier})`: context words add
    /// BM25 mass when present without excluding identifier-bearing documents
    /// whose label differs.
    Scored,
}

impl IdentifierContext {
    /// Whether this mode is the as-built `Required` variant.
    #[must_use]
    pub const fn is_required(&self) -> bool {
        matches!(self, Self::Required)
    }

    /// Canonical lowercase representation used in config hashing.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Required => "required",
            Self::Dropped => "dropped",
            Self::Scored => "scored",
        }
    }
}

/// Query analysis configuration (WP-4.2; §5.2).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QueryConfig {
    /// Whether inline filters are parsed at all.
    pub filters_enabled: bool,
    /// Locales whose relative date words are recognized; a new one needs a
    /// spec change (§4.2).
    pub date_locales: Vec<DateLocale>,
    /// Class assignment thresholds.
    pub class_rules: QueryClassRules,
    /// How non-identifier context words enter the FTS5 clause of an
    /// identifier-bearing query (SPEC-0010-R70, ADR-0083).
    #[serde(default)]
    pub identifier_context: IdentifierContext,
}

impl Default for QueryConfig {
    fn default() -> Self {
        Self {
            filters_enabled: true,
            date_locales: vec![DateLocale::Pt, DateLocale::En],
            class_rules: QueryClassRules::default(),
            identifier_context: IdentifierContext::Scored,
        }
    }
}

/// Relative-date locale of the query analyzer.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DateLocale {
    /// Portuguese.
    Pt,
    /// English.
    En,
}

/// Thresholds of the deterministic query-class table (§5.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryClassRules {
    /// An identifier-bearing query has no quoted phrase constraint.
    pub identifier_requires_no_phrase: bool,
    /// Maximum terms of a single quoted phrase that still reads navigational.
    pub navigational_max_phrase_terms: usize,
    /// Minimum content terms of a conceptual query: the different words of the
    /// person that are concepts, so that function words and repetitions do not
    /// count and the pieces of one word count once (SPEC-0010-R19).
    pub conceptual_min_terms: usize,
}

impl Default for QueryClassRules {
    fn default() -> Self {
        Self {
            identifier_requires_no_phrase: true,
            navigational_max_phrase_terms: 3,
            conceptual_min_terms: 4,
        }
    }
}

/// The values of the one relevance score (SPEC-0010 §4.2 `score.*`, R85;
/// ADR-0110).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScoreConfig {
    /// Whether the score orders the results. False until it is proven.
    pub enabled: bool,
    /// Count at which a word is worth half of what it can be worth.
    pub saturation: f64,
    /// Worth of a word of the file name, in places of a passage.
    pub name_weight: f64,
    /// Worth of a folder, in places of a passage.
    pub folder_weight: f64,
    /// Worth of a place in another passage of the file.
    pub document_weight: f64,
    /// Power of the text part; above 1, one more word outweighs repetition.
    pub text_power: f64,
    /// The highest value of the meaning part.
    pub meaning_height: f64,
    /// Share of meaning when some candidate has all words.
    pub share_min: f64,
    /// How fast the share of meaning grows with the words that all lack.
    pub share_slope: f64,
    /// The largest share of meaning.
    pub share_max: f64,
    /// `saturation` for a word that only other passages of the file have, in
    /// the cover.
    pub cover_saturation: f64,
}

impl Default for ScoreConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            saturation: 0.3,
            name_weight: 40.0,
            folder_weight: 3.0,
            document_weight: 0.1,
            text_power: 2.0,
            meaning_height: 0.5,
            share_min: 0.1,
            share_slope: 3.0,
            share_max: 0.8,
            cover_saturation: 1.2,
        }
    }
}

// ---------------------------------------------------------------------------
// Validation (R3)
// ---------------------------------------------------------------------------

/// Typed config rejection; names a field and nothing else (R3).
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum RankingConfigError {
    /// One field is outside its documented range (§4.2).
    #[error("invalid ranking config: {field}")]
    InvalidField {
        /// Field path, `a.b.c`.
        field: &'static str,
    },
}

impl RankingConfigError {
    /// The rejected field path.
    #[must_use]
    pub fn field(&self) -> &'static str {
        match self {
            Self::InvalidField { field } => field,
        }
    }
}

const fn invalid(field: &'static str) -> RankingConfigError {
    RankingConfigError::InvalidField { field }
}

fn is_finite(value: f64) -> bool {
    value.is_finite()
}

fn is_non_negative(value: f64) -> bool {
    value.is_finite() && value >= 0.0
}

fn is_ratio(value: f64) -> bool {
    value.is_finite() && (0.0..=1.0).contains(&value)
}

fn is_positive_ratio(value: f64) -> bool {
    value.is_finite() && value > 0.0 && value <= 1.0
}

impl RankingConfig {
    /// Validate every documented range before retrieval (R3).
    ///
    /// # Errors
    ///
    /// [`RankingConfigError::InvalidField`] naming the first out-of-range
    /// field. The engine never clamps and never substitutes a default.
    pub fn validate(&self) -> Result<(), RankingConfigError> {
        if self.version == 0 {
            return Err(invalid("version"));
        }
        self.fusion.validate()?;
        self.document.validate()?;
        self.dedupe.validate()?;
        self.length.validate()?;
        self.rerank.validate()?;
        self.diversity.validate()?;
        self.snippets.validate()?;
        self.query.validate()?;
        self.score.validate()?;
        Ok(())
    }
}

impl FusionConfig {
    fn validate(&self) -> Result<(), RankingConfigError> {
        if !self.k.is_finite() || self.k <= 0.0 {
            return Err(invalid("fusion.k"));
        }
        self.weights.validate(&WEIGHTS)?;
        self.class_weights
            .navigational
            .validate(&NAVIGATIONAL_WEIGHTS)?;
        self.class_weights
            .identifier
            .validate(&IDENTIFIER_WEIGHTS)?;
        self.class_weights
            .conceptual
            .validate(&CONCEPTUAL_WEIGHTS)?;
        self.class_weights.mixed.validate(&MIXED_WEIGHTS)?;
        Ok(())
    }
}

/// Field paths of one weight table, for the typed rejection.
type WeightFields = [&'static str; 4];

const WEIGHTS: WeightFields = [
    "fusion.weights.filename",
    "fusion.weights.lexical",
    "fusion.weights.dense",
    "fusion.weights.visual",
];
const NAVIGATIONAL_WEIGHTS: WeightFields = [
    "fusion.class_weights.navigational.filename",
    "fusion.class_weights.navigational.lexical",
    "fusion.class_weights.navigational.dense",
    "fusion.class_weights.navigational.visual",
];
const IDENTIFIER_WEIGHTS: WeightFields = [
    "fusion.class_weights.identifier.filename",
    "fusion.class_weights.identifier.lexical",
    "fusion.class_weights.identifier.dense",
    "fusion.class_weights.identifier.visual",
];
const CONCEPTUAL_WEIGHTS: WeightFields = [
    "fusion.class_weights.conceptual.filename",
    "fusion.class_weights.conceptual.lexical",
    "fusion.class_weights.conceptual.dense",
    "fusion.class_weights.conceptual.visual",
];
const MIXED_WEIGHTS: WeightFields = [
    "fusion.class_weights.mixed.filename",
    "fusion.class_weights.mixed.lexical",
    "fusion.class_weights.mixed.dense",
    "fusion.class_weights.mixed.visual",
];

impl FusionWeights {
    fn validate(&self, fields: &WeightFields) -> Result<(), RankingConfigError> {
        let values = [self.filename, self.lexical, self.dense, self.visual];
        for (value, field) in values.into_iter().zip(fields) {
            if !is_non_negative(value) {
                return Err(invalid(field));
            }
        }
        Ok(())
    }
}

impl DocumentConfig {
    fn validate(&self) -> Result<(), RankingConfigError> {
        if self.passages_per_document == 0 {
            return Err(invalid("document.passages_per_document"));
        }
        if self.topk_k == 0 {
            return Err(invalid("document.topk_k"));
        }
        let weights = self.weights;
        for (value, field) in [
            (weights.p_max, "document.weights.p_max"),
            (weights.p_topk, "document.weights.p_topk"),
            (weights.coverage, "document.weights.coverage"),
            (weights.title, "document.weights.title"),
            (weights.consensus, "document.weights.consensus"),
            (weights.length, "document.weights.length"),
        ] {
            if !is_non_negative(value) {
                return Err(invalid(field));
            }
        }
        Ok(())
    }
}

impl DedupeConfig {
    fn validate(&self) -> Result<(), RankingConfigError> {
        if let Some(threshold) = self.simhash_hamming_threshold
            && threshold > 64
        {
            return Err(invalid("dedupe.simhash_hamming_threshold"));
        }
        if !is_finite(self.max_size_ratio) || self.max_size_ratio < 1.0 {
            return Err(invalid("dedupe.max_size_ratio"));
        }
        if let Some(threshold) = self.passage_cosine_threshold
            && !is_positive_ratio(threshold)
        {
            return Err(invalid("dedupe.passage_cosine_threshold"));
        }
        if self.boilerplate_df_threshold == 0 {
            return Err(invalid("dedupe.boilerplate_df_threshold"));
        }
        if !is_ratio(self.boilerplate_factor) {
            return Err(invalid("dedupe.boilerplate_factor"));
        }
        Ok(())
    }
}

impl LengthConfig {
    fn validate(&self) -> Result<(), RankingConfigError> {
        if !is_finite(self.bm25_k1) || self.bm25_k1 < 0.0 {
            return Err(invalid("length.bm25_k1"));
        }
        if !is_ratio(self.bm25_b) {
            return Err(invalid("length.bm25_b"));
        }
        if let Some(tokens) = self.dense_min_tokens
            && tokens == 0
        {
            return Err(invalid("length.dense_min_tokens"));
        }
        if self.buckets.is_empty() {
            return Err(invalid("length.buckets"));
        }
        for bucket in &self.buckets {
            if bucket.tokens == 0 {
                return Err(invalid("length.buckets.tokens"));
            }
            if !is_non_negative(bucket.factor) {
                return Err(invalid("length.buckets.factor"));
            }
        }
        if self.reference_tokens == 0 {
            return Err(invalid("length.reference_tokens"));
        }
        if !is_ratio(self.prior_gamma) {
            return Err(invalid("length.prior_gamma"));
        }
        Ok(())
    }
}

impl RerankConfig {
    fn validate(&self) -> Result<(), RankingConfigError> {
        if self.documents == 0 {
            return Err(invalid("rerank.documents"));
        }
        if !(1..=2).contains(&self.passages_per_document) {
            return Err(invalid("rerank.passages_per_document"));
        }
        if self.token_budget == 0 {
            return Err(invalid("rerank.token_budget"));
        }
        if self.enabled {
            // R44: an enabled stage keeps the ten-pair floor, so a smaller
            // configured depth is out of range rather than a silently reduced
            // one. A disabled stage is inert and may carry any value.
            if self.max_pairs < RERANK_PAIR_FLOOR {
                return Err(invalid("rerank.max_pairs"));
            }
            if self.documents.saturating_mul(self.passages_per_document) < RERANK_PAIR_FLOOR {
                return Err(invalid("rerank.documents"));
            }
        }
        if self.micro_batch == 0 {
            return Err(invalid("rerank.micro_batch"));
        }
        if let Some(margin) = self.skip_margin
            && !is_ratio(margin)
        {
            return Err(invalid("rerank.skip_margin"));
        }
        if self.cache_capacity == 0 {
            return Err(invalid("rerank.cache_capacity"));
        }
        if self.latency_budget_ms == Some(0) {
            // A zero budget would silently disable the stage; express that
            // with `enabled = false` instead (R3, R57).
            return Err(invalid("rerank.latency_budget_ms"));
        }
        if !is_ratio(self.weight) {
            return Err(invalid("rerank.weight"));
        }
        Ok(())
    }
}

impl DiversityConfig {
    fn validate(&self) -> Result<(), RankingConfigError> {
        if !is_ratio(self.lambda) {
            return Err(invalid("diversity.lambda"));
        }
        if !is_ratio(self.min_rel_ratio) {
            return Err(invalid("diversity.min_rel_ratio"));
        }
        if self.passages_per_document == 0 {
            return Err(invalid("diversity.passages_per_document"));
        }
        Ok(())
    }
}

impl ScoreConfig {
    /// Validate every documented range (R3, R93).
    ///
    /// # Errors
    ///
    /// [`RankingConfigError::InvalidField`] naming the first out-of-range
    /// field.
    pub fn validate(&self) -> Result<(), RankingConfigError> {
        let positive = |value: f64| value.is_finite() && value > 0.0;
        if !positive(self.saturation) {
            return Err(invalid("score.saturation"));
        }
        if !is_non_negative(self.name_weight) {
            return Err(invalid("score.name_weight"));
        }
        if !is_non_negative(self.folder_weight) {
            return Err(invalid("score.folder_weight"));
        }
        if !is_non_negative(self.document_weight) {
            return Err(invalid("score.document_weight"));
        }
        if !positive(self.text_power) {
            return Err(invalid("score.text_power"));
        }
        if !is_ratio(self.meaning_height) {
            return Err(invalid("score.meaning_height"));
        }
        if !is_ratio(self.share_max) {
            return Err(invalid("score.share_max"));
        }
        if !is_ratio(self.share_min) || self.share_min > self.share_max {
            return Err(invalid("score.share_min"));
        }
        if !is_non_negative(self.share_slope) {
            return Err(invalid("score.share_slope"));
        }
        if !positive(self.cover_saturation) {
            return Err(invalid("score.cover_saturation"));
        }
        Ok(())
    }
}

impl SnippetConfig {
    /// SPEC-0011 §4.2 ranges. A window bound of zero can never be met, and a
    /// zero work cap would silently disable work the config asked for, so both
    /// are typed rejections rather than clamped values (R24).
    fn validate(&self) -> Result<(), RankingConfigError> {
        if self.window_min_chars == 0 {
            return Err(invalid("snippets.window_min_chars"));
        }
        if self.window_max_chars < self.window_min_chars {
            return Err(invalid("snippets.window_max_chars"));
        }
        if self.max_sentences_examined == 0 {
            return Err(invalid("snippets.max_sentences_examined"));
        }
        if self.max_results == 0 {
            return Err(invalid("snippets.max_results"));
        }
        if self.max_results_cap == 0 {
            return Err(invalid("snippets.max_results_cap"));
        }
        if self.scorer_time_budget_ms == 0 {
            return Err(invalid("snippets.scorer_time_budget_ms"));
        }
        if self.query_batch_limit == 0 {
            return Err(invalid("snippets.query_batch_limit"));
        }
        if self.cache_capacity == 0 {
            return Err(invalid("snippets.cache_capacity"));
        }
        Ok(())
    }
}

impl QueryConfig {
    fn validate(&self) -> Result<(), RankingConfigError> {
        if self.date_locales.is_empty() {
            return Err(invalid("query.date_locales"));
        }
        if self.class_rules.navigational_max_phrase_terms == 0 {
            return Err(invalid("query.class_rules.navigational_max_phrase_terms"));
        }
        if self.class_rules.conceptual_min_terms == 0 {
            return Err(invalid("query.class_rules.conceptual_min_terms"));
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Canonical JSON and hashing (R4)
// ---------------------------------------------------------------------------

impl RankingConfig {
    /// Canonical JSON: sorted keys, compact separators, shortest
    /// round-trippable numbers, UTF-8, no trailing newline (R4).
    ///
    /// The knobs that joined version 2 later are left out at the value that
    /// older configurations had, so the hash of those stays. The `serde` form
    /// names every knob.
    ///
    /// Validate first: a non-finite number has no JSON form and renders as
    /// `null` so this function never panics.
    #[must_use]
    pub fn canonical_json(&self) -> String {
        let mut fields = vec![
            ("candidate", self.candidate.canonical()),
            ("dedupe", self.dedupe.canonical()),
            ("diversity", self.diversity.canonical()),
            ("document", self.document.canonical()),
            ("fusion", self.fusion.canonical()),
            ("length", self.length.canonical()),
            ("query", self.query.canonical()),
            ("rerank", self.rerank.canonical()),
            ("score", self.score.canonical()),
            ("snippets", self.snippets.canonical()),
            ("version", integer(self.version)),
        ];
        if !self.filename_scoring.is_substring() {
            fields.push(("filename_scoring", enum_name(self.filename_scoring)));
        }
        object(fields)
    }

    /// Lowercase SHA-256 of the UTF-8 canonical JSON (R4).
    ///
    /// Validate first; the hash is stable across platforms and processes.
    #[must_use]
    pub fn config_hash(&self) -> String {
        sha256::hex(self.canonical_json().as_bytes())
    }

    /// Lowercase SHA-256 of the canonical document.
    ///
    /// The SPEC-0002 §10.4.6 name for the same digest [`Self::config_hash`]
    /// returns; `config_hash` stays because the v1.1 outcome already carries it.
    #[must_use]
    pub fn sha256(&self) -> String {
        self.config_hash()
    }
}

/// Lowercase SHA-256 of arbitrary bytes.
///
/// The cache key of SPEC-0010-R47 hashes the NFC query text and the passage
/// text; `seeky-core` keeps its `serde` + `thiserror` dependency set, so the
/// digest that also renders [`RankingConfig::config_hash`] is exposed here
/// instead of pulling a hashing crate into an engine crate.
#[must_use]
pub fn sha256_hex_bytes(data: &[u8]) -> String {
    sha256::hex(data)
}

impl RankingCandidateDepths {
    fn canonical(&self) -> String {
        object(vec![
            ("dense", integer(self.dense)),
            ("filename", integer(self.filename)),
            ("lexical", integer(self.lexical)),
            ("visual", integer(self.visual)),
        ])
    }
}

impl ScoreConfig {
    fn canonical(&self) -> String {
        object(vec![
            ("cover_saturation", number(self.cover_saturation)),
            ("document_weight", number(self.document_weight)),
            ("enabled", self.enabled.to_string()),
            ("folder_weight", number(self.folder_weight)),
            ("meaning_height", number(self.meaning_height)),
            ("name_weight", number(self.name_weight)),
            ("saturation", number(self.saturation)),
            ("share_max", number(self.share_max)),
            ("share_min", number(self.share_min)),
            ("share_slope", number(self.share_slope)),
            ("text_power", number(self.text_power)),
        ])
    }
}

impl FusionConfig {
    fn canonical(&self) -> String {
        object(vec![
            ("class_weights", self.class_weights.canonical()),
            ("k", number(self.k)),
            ("kind", enum_name(self.kind)),
            ("weights", self.weights.canonical()),
        ])
    }
}

impl FusionWeights {
    fn canonical(&self) -> String {
        object(vec![
            ("dense", number(self.dense)),
            ("filename", number(self.filename)),
            ("lexical", number(self.lexical)),
            ("visual", number(self.visual)),
        ])
    }
}

impl ClassWeights {
    fn canonical(&self) -> String {
        object(vec![
            ("conceptual", self.conceptual.canonical()),
            ("identifier", self.identifier.canonical()),
            ("mixed", self.mixed.canonical()),
            ("navigational", self.navigational.canonical()),
        ])
    }
}

impl DocumentConfig {
    fn canonical(&self) -> String {
        let mut fields = Vec::with_capacity(6);
        if self.absolute_title_signal {
            fields.push(("absolute_title_signal", boolean(true)));
        }
        fields.push(("enabled", boolean(self.enabled)));
        if self.order_non_reranked_by_document_score {
            fields.push(("order_non_reranked_by_document_score", boolean(true)));
        }
        fields.push(("passages_per_document", integer(self.passages_per_document)));
        fields.push(("topk_k", integer(self.topk_k)));
        fields.push(("weights", self.weights.canonical()));
        object(fields)
    }
}

impl DocumentWeights {
    fn canonical(&self) -> String {
        object(vec![
            ("consensus", number(self.consensus)),
            ("coverage", number(self.coverage)),
            ("length", number(self.length)),
            ("p_max", number(self.p_max)),
            ("p_topk", number(self.p_topk)),
            ("title", number(self.title)),
        ])
    }
}

impl DedupeConfig {
    fn canonical(&self) -> String {
        object(vec![
            (
                "boilerplate_df_threshold",
                integer(self.boilerplate_df_threshold),
            ),
            ("boilerplate_factor", number(self.boilerplate_factor)),
            ("enabled", boolean(self.enabled)),
            ("max_size_ratio", number(self.max_size_ratio)),
            (
                "passage_cosine_threshold",
                optional_number(self.passage_cosine_threshold),
            ),
            (
                "simhash_hamming_threshold",
                optional_integer(self.simhash_hamming_threshold.map(u64::from)),
            ),
        ])
    }
}

impl LengthConfig {
    fn canonical(&self) -> String {
        object(vec![
            ("bm25_b", number(self.bm25_b)),
            ("bm25_k1", number(self.bm25_k1)),
            ("buckets", array(&self.buckets, LengthBucket::canonical)),
            (
                "dense_min_tokens",
                optional_integer(self.dense_min_tokens.and_then(|v| u64::try_from(v).ok())),
            ),
            ("prior_gamma", number(self.prior_gamma)),
            ("reference_tokens", integer(self.reference_tokens)),
        ])
    }
}

impl LengthBucket {
    fn canonical(&self) -> String {
        object(vec![
            ("factor", number(self.factor)),
            ("tokens", integer(self.tokens)),
        ])
    }
}

impl RerankConfig {
    fn canonical(&self) -> String {
        object(vec![
            ("cache_capacity", integer(self.cache_capacity)),
            ("documents", integer(self.documents)),
            ("enabled", boolean(self.enabled)),
            (
                "latency_budget_ms",
                optional_integer(self.latency_budget_ms),
            ),
            ("max_pairs", integer(self.max_pairs)),
            ("micro_batch", integer(self.micro_batch)),
            ("passages_per_document", integer(self.passages_per_document)),
            ("skip_margin", optional_number(self.skip_margin)),
            ("token_budget", integer(self.token_budget)),
            ("weight", number(self.weight)),
        ])
    }
}

impl DiversityConfig {
    fn canonical(&self) -> String {
        object(vec![
            ("enabled", boolean(self.enabled)),
            ("fallback_similarity", enum_name(self.fallback_similarity)),
            ("lambda", number(self.lambda)),
            ("min_rel_ratio", number(self.min_rel_ratio)),
            ("passages_per_document", integer(self.passages_per_document)),
        ])
    }
}

impl SnippetConfig {
    fn canonical(&self) -> String {
        object(vec![
            ("cache_capacity", integer(self.cache_capacity)),
            ("enabled", boolean(self.enabled)),
            ("engine", enum_name(self.engine)),
            ("highlight_folded", boolean(self.highlight_folded)),
            ("max_results", integer(self.max_results)),
            ("max_results_cap", integer(self.max_results_cap)),
            (
                "max_sentences_examined",
                integer(self.max_sentences_examined),
            ),
            ("query_batch_limit", integer(self.query_batch_limit)),
            ("scorer_time_budget_ms", integer(self.scorer_time_budget_ms)),
            ("window_max_chars", integer(self.window_max_chars)),
            ("window_min_chars", integer(self.window_min_chars)),
        ])
    }
}

impl QueryConfig {
    fn canonical(&self) -> String {
        let mut fields = vec![
            ("class_rules", self.class_rules.canonical()),
            (
                "date_locales",
                array(&self.date_locales, |locale| enum_name(*locale)),
            ),
            ("filters_enabled", boolean(self.filters_enabled)),
        ];
        if !self.identifier_context.is_required() {
            fields.push(("identifier_context", enum_name(self.identifier_context)));
        }
        object(fields)
    }
}

impl QueryClassRules {
    fn canonical(&self) -> String {
        object(vec![
            ("conceptual_min_terms", integer(self.conceptual_min_terms)),
            (
                "identifier_requires_no_phrase",
                boolean(self.identifier_requires_no_phrase),
            ),
            (
                "navigational_max_phrase_terms",
                integer(self.navigational_max_phrase_terms),
            ),
        ])
    }
}

/// A JSON object with its keys in ascending byte order (R4).
fn object(mut fields: Vec<(&'static str, String)>) -> String {
    fields.sort_by_key(|field| field.0);
    let mut out = String::from("{");
    for (index, (key, value)) in fields.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push('"');
        out.push_str(key);
        out.push_str("\":");
        out.push_str(value);
    }
    out.push('}');
    out
}

/// A JSON array of already-rendered members.
fn array<T>(items: &[T], render: impl Fn(&T) -> String) -> String {
    let mut out = String::from("[");
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(&render(item));
    }
    out.push(']');
    out
}

fn integer<T: std::fmt::Display>(value: T) -> String {
    value.to_string()
}

/// Shortest round-trippable decimal form; `-0` is folded to `0` so the hash is
/// stable for values that compare equal.
fn number(value: f64) -> String {
    if !value.is_finite() {
        return "null".to_string();
    }
    if value == 0.0 {
        return "0".to_string();
    }
    format!("{value}")
}

fn optional_number(value: Option<f64>) -> String {
    value.map_or_else(|| "null".to_string(), number)
}

fn optional_integer(value: Option<u64>) -> String {
    value.map_or_else(|| "null".to_string(), |value| value.to_string())
}

fn boolean(value: bool) -> String {
    if value { "true" } else { "false" }.to_string()
}

/// Wire name of a canonical-JSON enum; explicit so the hash never depends on a
/// serializer's configuration.
trait WireName {
    fn wire(self) -> &'static str;
}

impl WireName for FilenameScoring {
    fn wire(self) -> &'static str {
        match self {
            Self::Substring => "substring",
            Self::Scored => "scored",
        }
    }
}

impl WireName for FusionKind {
    fn wire(self) -> &'static str {
        match self {
            Self::Rrf => "rrf",
            Self::WeightedRrf => "weighted_rrf",
            Self::Convex => "convex",
            Self::QueryClassWeighted => "query_class_weighted",
        }
    }
}

impl WireName for SimilarityFallback {
    fn wire(self) -> &'static str {
        match self {
            Self::JaccardShingles => "jaccard_shingles",
            Self::NoPenalty => "none",
        }
    }
}

impl WireName for DateLocale {
    fn wire(self) -> &'static str {
        match self {
            Self::Pt => "pt",
            Self::En => "en",
        }
    }
}

impl WireName for SnippetEngineKind {
    fn wire(self) -> &'static str {
        self.label()
    }
}
impl WireName for IdentifierContext {
    fn wire(self) -> &'static str {
        self.as_str()
    }
}
fn enum_name<T: WireName>(value: T) -> String {
    format!("\"{}\"", value.wire())
}

// ---------------------------------------------------------------------------
// SHA-256 (R4)
// ---------------------------------------------------------------------------

mod sha256 {
    //! Minimal SHA-256 for the config hash (FIPS 180-4).
    //!
    //! `seeky-core` keeps its `serde` + `thiserror` dependency set (R1
    //! inspection), so the digest is implemented here rather than depending on
    //! a hashing crate. It hashes a local configuration, not a secret.

    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    const INITIAL: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    pub(super) fn hex(data: &[u8]) -> String {
        let digest = digest(data);
        let mut out = String::with_capacity(64);
        for byte in digest {
            out.push_str(&format!("{byte:02x}"));
        }
        out
    }

    fn digest(data: &[u8]) -> [u8; 32] {
        let mut state = INITIAL;
        let bit_len = (data.len() as u64).wrapping_mul(8);
        let mut message = Vec::with_capacity(data.len() + 72);
        message.extend_from_slice(data);
        message.push(0x80);
        while message.len() % 64 != 56 {
            message.push(0);
        }
        message.extend_from_slice(&bit_len.to_be_bytes());
        for block in message.as_chunks::<64>().0 {
            let mut words = [0_u32; 64];
            for (index, chunk) in block.as_chunks::<4>().0.iter().enumerate() {
                words[index] = u32::from_be_bytes(*chunk);
            }
            for index in 16..64 {
                let s0 = words[index - 15].rotate_right(7)
                    ^ words[index - 15].rotate_right(18)
                    ^ (words[index - 15] >> 3);
                let s1 = words[index - 2].rotate_right(17)
                    ^ words[index - 2].rotate_right(19)
                    ^ (words[index - 2] >> 10);
                words[index] = words[index - 16]
                    .wrapping_add(s0)
                    .wrapping_add(words[index - 7])
                    .wrapping_add(s1);
            }
            let mut working = state;
            for index in 0..64 {
                let s1 = working[4].rotate_right(6)
                    ^ working[4].rotate_right(11)
                    ^ working[4].rotate_right(25);
                let choose = (working[4] & working[5]) ^ ((!working[4]) & working[6]);
                let temp1 = working[7]
                    .wrapping_add(s1)
                    .wrapping_add(choose)
                    .wrapping_add(K[index])
                    .wrapping_add(words[index]);
                let s0 = working[0].rotate_right(2)
                    ^ working[0].rotate_right(13)
                    ^ working[0].rotate_right(22);
                let majority = (working[0] & working[1])
                    ^ (working[0] & working[2])
                    ^ (working[1] & working[2]);
                let temp2 = s0.wrapping_add(majority);
                working[7] = working[6];
                working[6] = working[5];
                working[5] = working[4];
                working[4] = working[3].wrapping_add(temp1);
                working[3] = working[2];
                working[2] = working[1];
                working[1] = working[0];
                working[0] = temp1.wrapping_add(temp2);
            }
            for (slot, value) in state.iter_mut().zip(working) {
                *slot = slot.wrapping_add(value);
            }
        }
        let mut out = [0_u8; 32];
        for (index, value) in state.iter().enumerate() {
            out[index * 4..index * 4 + 4].copy_from_slice(&value.to_be_bytes());
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Query analysis types (§4.3)
// ---------------------------------------------------------------------------

/// One analyzed query (WP-4.2 fills the fields; the type is shared here).
#[derive(Clone, Debug, PartialEq)]
pub struct QueryAnalysis {
    /// NFC text with filter tokens removed.
    pub normalized: String,
    /// NFC text for semantic embedding and reranking: Boolean operators
    /// (`AND`, `OR`, parentheses), unary `+`, and `-excluded` terms/phrases
    /// removed (ADR-0055, SPEC-0010-R60). Equals `normalized` for plain queries.
    pub semantic_text: String,
    /// The words of the query with their forms, in the order of the query, at
    /// most [`crate::MAX_CONCEPTS`] (SPEC-0010-R78).
    pub concepts: Vec<crate::Concept>,
    /// The function words that are no concept: folded, each once, in the order
    /// of the query (SPEC-0010-R81).
    pub function_words: Vec<String>,
    /// Positive exact-phrase constraints, NFC, original case.
    pub phrases: Vec<String>,
    /// Strict Boolean/phrase predicate when explicit operators or quoted
    /// phrases are present; `None` for unconstrained hybrid queries (ADR-0055).
    pub boolean: Option<crate::BooleanExpr>,
    /// Whether a filename-like token was detected.
    pub filename_like: bool,
    /// Metadata filter built from inline filter syntax.
    pub filters: Option<crate::InlineFilter>,
    /// Removed filter fragments, for diagnostics.
    pub filter_syntax: Vec<FilterFragment>,
    /// The same pieces as a search update names them (SPEC-0002-R77).
    pub typed_filters: Vec<TypedFilter>,
    /// Deterministic query class.
    pub class: QueryClass,
    /// Work the class allows.
    pub stage_budget: StageBudget,
    /// Analyzer rules that fired, in the order they fired (WP-4.2).
    ///
    /// Rule identities only, never query text (R55). The last entry is always
    /// the class row that won.
    pub rules: Vec<QueryRule>,
}

/// One removed inline filter fragment.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FilterFragment {
    /// Predicate kind the fragment produced.
    pub kind: crate::FilterKind,
    /// Character span in the original query.
    pub text_span: (u32, u32),
}

/// One piece of a query that the analyzer read as a filter (SPEC-0002-R77).
///
/// The offsets are bytes of the query that the caller sent, not of the
/// normalized text. `value` and the bounds say what the person typed: `Debug`
/// leaves them out, and they are never logged.
#[derive(Clone, Eq, PartialEq, serde::Serialize)]
pub struct TypedFilter {
    /// `extension`, `folder`, or `modified` on the wire.
    #[serde(serialize_with = "lowercase_kind")]
    pub kind: crate::FilterKind,
    /// The extensions as typed after `ext:`, the folder as typed after `in:`
    /// without quotes, or, for a date, the whole piece.
    pub value: String,
    /// Inclusive byte offset of the whole piece.
    pub start_utf8: u32,
    /// Exclusive byte offset of the whole piece.
    pub end_utf8: u32,
    /// Lower bound of a date piece alone, UTC nanoseconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after_ns: Option<i64>,
    /// Upper bound of a date piece alone, exclusive, UTC nanoseconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before_ns: Option<i64>,
}

impl std::fmt::Debug for TypedFilter {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TypedFilter")
            .field("kind", &self.kind)
            .field("start_utf8", &self.start_utf8)
            .field("end_utf8", &self.end_utf8)
            .finish_non_exhaustive()
    }
}

/// The v1 filter report writes the kinds capitalized; this form is not that.
#[allow(clippy::trivially_copy_pass_by_ref)] // serde passes a reference.
fn lowercase_kind<S: serde::Serializer>(
    kind: &crate::FilterKind,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(match kind {
        crate::FilterKind::Extension => "extension",
        crate::FilterKind::Modified => "modified",
        crate::FilterKind::Folder => "folder",
        crate::FilterKind::Size => "size",
    })
}

/// One analyzer rule that fired for a query (SPEC-0010 §5.2, WP-4.2).
///
/// The set is closed and ordered so a report can print it deterministically:
/// identifier and filename-like detections, inline-filter fragments, the
/// quoted-phrase fact, and the class row that won. It carries a rule identity
/// only, never query text (R55).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueryRule {
    /// A `8-4-4-4-12` hexadecimal UUID token.
    IdentifierUuid,
    /// A 32, 40, or 64 character hexadecimal hash.
    IdentifierHash,
    /// Letters with at least three digits, 4–32 characters (SPEC-0010-R83).
    IdentifierCode,
    /// A `v?<digits>.<digits>(.<digits>)?(-<alnum>)?` version token.
    IdentifierVersion,
    /// A local-part `@` domain with a dot.
    IdentifierEmail,
    /// A path that ends in the name of a file.
    IdentifierPath,
    /// The name of a file with an extension of the index (`report.pdf`).
    FilenameExtension,
    /// A path that ends in the name of a file.
    FilenamePathSeparator,
    /// A snake_case token.
    FilenameSnakeCase,
    /// An `ext:` inline filter.
    FilterExtension,
    /// An `in:` inline filter.
    FilterFolder,
    /// An ISO-8601 date or date range.
    FilterDate,
    /// A Portuguese relative-date expression.
    FilterRelativeDatePt,
    /// An English relative-date expression.
    FilterRelativeDateEn,
    /// A balanced quoted phrase.
    QuotedPhrase,
    /// An explicit Boolean operator (`AND`, `OR`, `+`, `-`, `(...)`) (ADR-0055).
    BooleanOperator,
    /// The `identifier` class row won.
    ClassIdentifier,
    /// The `navigational` class row won.
    ClassNavigational,
    /// The `conceptual` class row won.
    ClassConceptual,
    /// The `mixed` catch-all row won.
    ClassMixed,
}

impl QueryRule {
    /// Stable label for reports and diagnostics.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::IdentifierUuid => "identifier_uuid",
            Self::IdentifierHash => "identifier_hash",
            Self::IdentifierCode => "identifier_code",
            Self::IdentifierVersion => "identifier_version",
            Self::IdentifierEmail => "identifier_email",
            Self::IdentifierPath => "identifier_path",
            Self::FilenameExtension => "filename_extension",
            Self::FilenamePathSeparator => "filename_path_separator",
            Self::FilenameSnakeCase => "filename_snake_case",
            Self::FilterExtension => "filter_extension",
            Self::FilterFolder => "filter_folder",
            Self::FilterDate => "filter_date",
            Self::FilterRelativeDatePt => "filter_relative_date_pt",
            Self::FilterRelativeDateEn => "filter_relative_date_en",
            Self::QuotedPhrase => "quoted_phrase",
            Self::BooleanOperator => "boolean_operator",
            Self::ClassIdentifier => "class_identifier",
            Self::ClassNavigational => "class_navigational",
            Self::ClassConceptual => "class_conceptual",
            Self::ClassMixed => "class_mixed",
        }
    }
}

/// Retriever the analyzer emphasized for a query class (§5.2, R15, R16).
///
/// Emphasis is applied by the fusion stage through
/// [`FusionConfig::class_weights`] when the strategy is
/// [`FusionKind::QueryClassWeighted`]; the router records the decision so a
/// report can attribute an ordering change to it. It never enables a stage the
/// class forbids (R19).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct RetrieverEmphasis {
    /// Filename retrieval is emphasized.
    pub filename: bool,
    /// Lexical retrieval is emphasized.
    pub lexical: bool,
    /// Dense retrieval is emphasized.
    pub dense: bool,
}

impl RetrieverEmphasis {
    /// No retriever is emphasized.
    #[must_use]
    pub const fn none() -> Self {
        Self {
            filename: false,
            lexical: false,
            dense: false,
        }
    }

    /// The §5.2 emphasis of a query class.
    ///
    /// `identifier` emphasizes lexical and filename retrieval (an exact-match
    /// query), `navigational` emphasizes filename retrieval, and the two broad
    /// classes emphasize nothing.
    #[must_use]
    pub const fn for_class(class: QueryClass) -> Self {
        match class {
            QueryClass::Identifier => Self {
                filename: true,
                lexical: true,
                dense: false,
            },
            QueryClass::Navigational => Self {
                filename: true,
                lexical: false,
                dense: false,
            },
            QueryClass::Conceptual | QueryClass::Mixed => Self::none(),
        }
    }
}

/// Deterministic query class (§5.2).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueryClass {
    /// Known-item shape.
    Navigational,
    /// Identifier-bearing query.
    Identifier,
    /// Broad topical query.
    Conceptual,
    /// Anything else.
    Mixed,
}

impl QueryClass {
    /// The stage budget of the §5.2 class table.
    ///
    /// This mapping is the spec's rule table, not a tunable: `identifier`
    /// reaches Hybrid and never reranks, and the other three reach Refined
    /// with reranking allowed. A class may only shorten work, never enable a
    /// stage another class forbids (R19).
    #[must_use]
    pub const fn stage_budget(self) -> StageBudget {
        match self {
            Self::Identifier => StageBudget {
                max_stage: MaxStage::Hybrid,
                rerank_allowed: false,
            },
            Self::Navigational | Self::Conceptual | Self::Mixed => StageBudget::full(),
        }
    }
}

/// Work the query class allows.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct StageBudget {
    /// Furthest emission the pass may reach.
    pub max_stage: MaxStage,
    /// Whether the reranked emission may run.
    pub rerank_allowed: bool,
}

impl Default for StageBudget {
    fn default() -> Self {
        Self::full()
    }
}

impl StageBudget {
    /// Full budget: Refined plus the reranked emission.
    #[must_use]
    pub const fn full() -> Self {
        Self {
            max_stage: MaxStage::Refined,
            rerank_allowed: true,
        }
    }
}

/// Furthest emission of a pass (§5.1).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaxStage {
    /// Analysis, filename, lexical, grouping.
    Instant,
    /// Dense retrieval, fusion, document layer.
    Hybrid,
    /// Diversity and snippets.
    Refined,
}

// ---------------------------------------------------------------------------
// Stage events and diagnostics (§4.3, §4.4)
// ---------------------------------------------------------------------------

/// One emission point of the pipeline (§5.1).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Emission {
    /// Analysis, filename and lexical retrieval, grouping.
    Instant,
    /// Dense retrieval, fusion, document layer.
    Hybrid,
    /// Diversity and snippets.
    Refined,
    /// Rerank, reaggregate, diversify.
    Reranked,
}

impl Emission {
    /// Every emission, in pipeline order.
    pub const ALL: [Self; 4] = [Self::Instant, Self::Hybrid, Self::Refined, Self::Reranked];

    /// Canonical stage order of this emission (§5.1, R5).
    #[must_use]
    pub const fn stages(self) -> &'static [RankingStage] {
        match self {
            Self::Instant => &[
                RankingStage::Analyze,
                RankingStage::Retrieve,
                RankingStage::Document,
                RankingStage::Snippets,
            ],
            Self::Hybrid => &[
                RankingStage::Retrieve,
                RankingStage::Fuse,
                RankingStage::Document,
                RankingStage::Dedupe,
                RankingStage::Length,
                RankingStage::Snippets,
            ],
            Self::Refined => &[RankingStage::Diversify, RankingStage::Snippets],
            Self::Reranked => &[
                RankingStage::Rerank,
                RankingStage::Reaggregate,
                RankingStage::Diversify,
            ],
        }
    }
}

/// Closed enumeration of pipeline stages (R5).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RankingStage {
    /// Query analysis and routing.
    Analyze,
    /// First-stage retrieval.
    Retrieve,
    /// Rank fusion.
    Fuse,
    /// Document layer.
    Document,
    /// Near-duplicate collapsing.
    Dedupe,
    /// Length-bias correction.
    Length,
    /// Cross-encoder reranking.
    Rerank,
    /// Document re-aggregation over reranked evidence.
    Reaggregate,
    /// MMR diversity and final limits.
    Diversify,
    /// Snippet extraction.
    Snippets,
}

impl RankingStage {
    /// Every stage, in declaration order.
    pub const ALL: [Self; 10] = [
        Self::Analyze,
        Self::Retrieve,
        Self::Fuse,
        Self::Document,
        Self::Dedupe,
        Self::Length,
        Self::Rerank,
        Self::Reaggregate,
        Self::Diversify,
        Self::Snippets,
    ];

    /// Stable label for events and reports; exhaustive by construction.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Analyze => "analyze",
            Self::Retrieve => "retrieve",
            Self::Fuse => "fuse",
            Self::Document => "document",
            Self::Dedupe => "dedupe",
            Self::Length => "length",
            Self::Rerank => "rerank",
            Self::Reaggregate => "reaggregate",
            Self::Diversify => "diversify",
            Self::Snippets => "snippets",
        }
    }
}

/// Why a stage produced no new ordering.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageSwitch {
    /// The stage ran.
    Enabled,
    /// Config disabled it; the previous ordering stands.
    DisabledByConfig,
    /// The query class forbade it.
    SkippedByQueryClass,
}

/// One executed stage (R55): counts and timing, never content.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct StageEvent {
    /// Emission the stage belongs to.
    pub emission: Emission,
    /// Stage that ran.
    pub stage: RankingStage,
    /// Why the stage ran or was disabled.
    pub switch: StageSwitch,
    /// Units entering the stage; `None` when the stage has no single input.
    pub items_in: Option<u64>,
    /// Units leaving the stage.
    pub items_out: Option<u64>,
    /// Monotonic duration of the stage.
    pub duration_ns: u64,
}

/// In-crate pipeline signal (R48, R55).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum RankingEvent {
    /// One executed stage.
    Stage(StageEvent),
    /// A stage failed open; the previous ordering stands.
    Degraded {
        /// Emission the degraded stage belongs to.
        emission: Emission,
        /// Stage that degraded.
        stage: RankingStage,
        /// Why it degraded.
        reason: DegradeReason,
    },
}

/// Typed reason a stage failed open (R48, SPEC-0011 R26).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DegradeReason {
    /// No reranker model is provisioned.
    RerankerAbsent,
    /// The reranker returned a typed error.
    RerankerError,
    /// The reranker exceeded its budget.
    RerankerBudget,
    /// The request was cancelled.
    Cancelled,
    /// The vector index did not answer (SPEC-0010-R77).
    NoVectors,
    /// The full-text index did not answer (SPEC-0010-R77).
    NoLexical,
    /// The index of names did not answer (SPEC-0010-R77).
    NoNames,
    /// The index recorded no digest.
    MissingDigest,
    /// No snippet scorer is provisioned.
    SnippetScorerAbsent,
    /// The snippet scorer returned a typed error.
    SnippetScorerError,
    /// The snippet scorer exceeded its budget.
    SnippetScorerBudget,
}

/// Normalized document signals (§5.4; WP-4.4 computes them).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DocumentSignals {
    /// Best passage score.
    pub p_max: f32,
    /// Mean of the top-k passage scores.
    pub p_topk: f32,
    /// Query-term coverage.
    pub coverage: f32,
    /// Filename signal.
    pub title: f32,
    /// Retriever consensus.
    pub consensus: f32,
    /// Document length prior.
    pub length_prior: f32,
}

/// Collapse counters by reason (R33).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct DedupeReport {
    /// Documents collapsed by equal content hash.
    pub exact_collapsed: usize,
    /// Documents collapsed by SimHash.
    pub near_collapsed: usize,
    /// Passages collapsed.
    pub passage_collapsed: usize,
    /// Passages down-weighted as boilerplate.
    pub boilerplate_down_weighted: usize,
    /// Documents without a recorded digest.
    pub missing_digest: usize,
    /// Passages whose cosine rule was skipped for lack of a vector.
    pub passage_vector_unavailable: usize,
}

/// One ranked unit with its per-retriever provenance (R43).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RankedHit {
    /// Document identifier.
    pub doc_id: DocId,
    /// Passage identifier.
    pub passage_id: PassageId,
    /// Final fused score.
    pub score: f32,
    /// Rank and kind of every retriever that surfaced the unit.
    pub ranks: Vec<RetrieverRank>,
}

/// Where one retriever ranked a unit.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
pub struct RetrieverRank {
    /// Retriever that produced the rank.
    pub kind: RetrieverKind,
    /// One-based rank inside that ranking.
    pub rank: u32,
}

/// How the reranked emission ended (R44, R48).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "state")]
pub enum RerankOutcome {
    /// Config disabled reranking or the class forbade it.
    #[default]
    Disabled,
    /// Reranking did not run; the previous ordering stands.
    Skipped {
        /// Why it was skipped.
        reason: SkipReason,
    },
    /// Reranking ran and its scores were integrated.
    Applied {
        /// Pairs scored.
        pairs: usize,
        /// Pairs dropped by the adaptive budget.
        reduced_by_budget: usize,
        /// Set when a call failed open after partial work.
        degraded: Option<DegradeReason>,
    },
}

/// Why a reranked emission was skipped.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
    /// The query class forbids reranking.
    QueryClass,
    /// A confident filename hit made reranking unnecessary.
    ConfidentFilename,
    /// No eligible passage pair existed.
    NoPairs,
    /// No reranker model is provisioned.
    NoModel,
    /// The S6 headroom could not fit one micro-batch.
    Budget,
}

impl RerankOutcome {
    /// Whether the reranked emission replaced the ordering.
    #[must_use]
    pub const fn is_applied(self) -> bool {
        matches!(self, Self::Applied { .. })
    }
}

/// Everything the ablation reports need; no content, titles, names, or paths
/// (R55, R58).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RankingDiagnostics {
    /// Shape version of the config the pass used.
    pub config_version: u32,
    /// SHA-256 of the canonical config.
    pub config_hash: String,
    /// Query class chosen by the analyzer.
    pub query_class: QueryClass,
    /// Work the class allowed.
    pub stage_budget: StageBudget,
    /// Analyzer rules that fired (WP-4.2): rule identities, never query text.
    pub query_rules: Vec<QueryRule>,
    /// Retriever emphasis the class implied (R15, R16).
    pub query_emphasis: RetrieverEmphasis,
    /// Executed stages, one per (emission, stage), in canonical order.
    pub stages: Vec<StageEvent>,
    /// Per-document signals, empty until the document layer computes them.
    pub signals: Vec<(DocId, DocumentSignals)>,
    /// Dedupe counters when the stage ran.
    pub dedupe: Option<DedupeReport>,
    /// Reranked emission outcome.
    pub rerank: RerankOutcome,
    /// Missing results versus the requested depth, when short.
    pub shortfall: Option<usize>,
    /// Ranked units in R8 order.
    pub hits: Vec<RankedHit>,
    /// The parts of the score of each list that it ordered (R92), in the order
    /// of the emissions; empty while `score.enabled` is false.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub score: Vec<ScoreDiagnostics>,
}

/// The values of the score of one list (SPEC-0010-R92). Numbers and ids only
/// (R55).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScoreDiagnostics {
    /// The list that the score ordered.
    pub emission: Emission,
    /// `cover` of §5.9; 0 means that no candidate has a word of the query.
    pub cover: f64,
    /// `a`, the share of meaning.
    pub meaning_share: f64,
    /// The cosines of the list by meaning; absent without a list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meaning_list: Option<CosineRange>,
    /// The usual difference of the model that was used; absent without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usual_difference: Option<f64>,
    /// One entry for each result of the list, in its order.
    pub results: Vec<ResultScore>,
}

/// The lowest and the highest cosine of a list by meaning.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CosineRange {
    /// The lowest cosine.
    pub lowest: f64,
    /// The highest cosine.
    pub highest: f64,
}

/// The parts of the score of one result (SPEC-0010-R92).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResultScore {
    /// The document of the result.
    pub doc_id: DocId,
    /// Its shown passage; 0 for a file without text.
    pub passage_id: PassageId,
    /// The text part.
    pub text: f64,
    /// The meaning part.
    pub meaning: f64,
    /// How many codes of the query the file has (R88).
    pub codes: u32,
}

impl RankingDiagnostics {
    /// Stage events of one emission, in their reported order.
    pub fn stages_of(&self, emission: Emission) -> impl Iterator<Item = &StageEvent> + '_ {
        self.stages
            .iter()
            .filter(move |event| event.emission == emission)
    }
}

/// Evaluation-only engine return: the frozen outcome plus ranking diagnostics
/// (R58; assembled by `seeky-engine`, never a shell command).
#[derive(Clone, Debug)]
pub struct RankedOutcome {
    /// SPEC-0002 §9.4.2 outcome, unchanged.
    pub outcome: SearchOutcome,
    /// Ranking diagnostics for the ablation reports.
    pub ranking: RankingDiagnostics,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SHA-256 of `RankingConfig::default().canonical_json()`.
    ///
    /// A committed constant is the platform-independence check of R4 and the
    /// guard of R57: changing any default changes this hash and fails here.
    const DEFAULT_CONFIG_HASH: &str =
        "a352a891a40912fb19c922ff7291989259fb732069d2b4d3f60dd911b4a217fb";

    fn mutated(apply: impl FnOnce(&mut RankingConfig)) -> RankingConfig {
        let mut config = RankingConfig::default();
        apply(&mut config);
        config
    }

    #[test]
    fn bm25_carrier_default_matches_the_length_config() {
        // SPEC-0010-R34: the carrier's as-built constants cannot desync from
        // the config default.
        let config = LengthConfig::default();
        assert_eq!(crate::Bm25Parameters::FTS5_DEFAULT.k1, config.bm25_k1);
        assert_eq!(crate::Bm25Parameters::FTS5_DEFAULT.b, config.bm25_b);
    }

    #[test]
    fn defaults_match_the_spec_initial_values() {
        // SPEC-0010 §4.2, "Initial value" column.
        let config = RankingConfig::default();
        assert_eq!(config.version, RANKING_CONFIG_VERSION);
        assert_eq!(
            config.candidate,
            RankingCandidateDepths {
                filename: 40,
                lexical: 200,
                dense: 200,
                visual: 0,
            }
        );
        assert_eq!(config.fusion.kind, FusionKind::QueryClassWeighted);
        assert_eq!(config.fusion.k, 60.0);
        assert_eq!(config.fusion.weights, FusionWeights::default());
        assert!(config.document.enabled);
        assert_eq!(config.document.passages_per_document, 8);
        assert_eq!(config.document.topk_k, 3);
        assert_eq!(
            config.document.weights,
            DocumentWeights {
                p_max: 1.0,
                p_topk: 1.0,
                coverage: 1.0,
                title: 1.0,
                consensus: 1.0,
                length: 0.0,
            }
        );
        assert!(config.dedupe.enabled);
        assert_eq!(config.dedupe.simhash_hamming_threshold, None);
        assert_eq!(config.dedupe.max_size_ratio, 1.5);
        assert_eq!(config.dedupe.passage_cosine_threshold, None);
        assert_eq!(config.dedupe.boilerplate_df_threshold, 8);
        assert_eq!(config.dedupe.boilerplate_factor, 0.5);
        assert_eq!(config.length.bm25_k1, 1.2);
        assert_eq!(config.length.bm25_b, 0.75);
        assert_eq!(config.length.dense_min_tokens, None);
        assert_eq!(
            config.length.buckets,
            [32, 64, 128, 256, 512, 1024, 2048]
                .into_iter()
                .map(|tokens| LengthBucket {
                    tokens,
                    factor: 1.0
                })
                .collect::<Vec<_>>()
        );
        assert_eq!(config.length.reference_tokens, 1000);
        assert_eq!(config.length.prior_gamma, 0.1);
        // WP-4.8 / U5 (D-0177): reranking is opt-in (default-off) with the 10x1 profile.
        assert!(!config.rerank.enabled);
        assert_eq!(config.rerank.documents, 10);
        assert_eq!(config.rerank.passages_per_document, 1);
        assert_eq!(config.rerank.token_budget, 512);
        assert_eq!(config.rerank.max_pairs, 10);
        assert_eq!(config.rerank.micro_batch, 4);
        assert_eq!(config.rerank.skip_margin, None);
        assert_eq!(config.rerank.cache_capacity, 1024);
        assert_eq!(config.rerank.latency_budget_ms, None);
        assert!((config.rerank.weight - 0.2).abs() < f64::EPSILON);
        assert_eq!(S6_RERANK_BUDGET_MS, 500);
        // R44: the configured depth keeps the ADR-0027 ten-pair floor.
        assert!(config.rerank.max_pairs >= RERANK_PAIR_FLOOR);
        assert!(config.rerank.documents * config.rerank.passages_per_document >= RERANK_PAIR_FLOOR);
        // ADR-0051: MMR is off in the 1.0 progressive default.
        assert!(!config.diversity.enabled);
        assert_eq!(config.diversity.lambda, 0.8);
        assert_eq!(config.diversity.min_rel_ratio, 0.25);
        assert_eq!(config.diversity.passages_per_document, 3);
        assert_eq!(
            config.diversity.fallback_similarity,
            SimilarityFallback::JaccardShingles
        );
        assert!(config.snippets.enabled);
        assert_eq!(config.snippets.engine, SnippetEngineKind::Heuristic);
        assert_eq!(config.snippets.window_min_chars, 200);
        assert_eq!(config.snippets.window_max_chars, 320);
        assert_eq!(config.snippets.max_sentences_examined, 60);
        assert_eq!(config.snippets.max_results, 50);
        assert_eq!(config.snippets.max_results_cap, 1000);
        assert!(config.snippets.highlight_folded);
        assert_eq!(config.snippets.scorer_time_budget_ms, 20);
        assert_eq!(config.snippets.query_batch_limit, 8);
        assert_eq!(config.snippets.cache_capacity, 1024);
        assert!(!config.snippets.engine.needs_model());
        assert!(config.query.filters_enabled);
        assert_eq!(
            config.query.date_locales,
            vec![DateLocale::Pt, DateLocale::En]
        );
        assert_eq!(config.query.class_rules.navigational_max_phrase_terms, 3);
        assert_eq!(config.query.class_rules.conceptual_min_terms, 4);
        assert!(config.query.class_rules.identifier_requires_no_phrase);
        assert_eq!(config.query.identifier_context, IdentifierContext::Scored);
        assert_eq!(config.filename_scoring, FilenameScoring::Scored);
        assert_eq!(config.fusion.class_weights.identifier.lexical, 2.0);
        assert_eq!(config.fusion.class_weights.identifier.dense, 1.0);
        assert_eq!(config.fusion.class_weights.identifier.filename, 0.1);
        assert!(!config.document.absolute_title_signal);
        assert!(!config.document.order_non_reranked_by_document_score);
        config.validate().expect("defaults are valid");
    }

    #[test]
    fn length_corrections_are_off_by_default() {
        // SPEC-0010-R38 (defaults only; the WP-4.6 report owns enabling them).
        let config = RankingConfig::default();
        assert_eq!(config.document.weights.length, 0.0);
        assert_eq!(config.length.dense_min_tokens, None);
        assert!(
            config
                .length
                .buckets
                .iter()
                .all(|bucket| bucket.factor == 1.0)
        );
    }

    #[test]
    fn mmr_floor_zero_candidate_is_expressed_by_config_not_the_default() {
        // SPEC-0010-R52, R57: the WP-4.9 report's floor-0 arm is a selectable
        // value, and the default keeps the §4.2 initial 0.25.
        let default = DiversityConfig::default();
        assert_eq!(default.min_rel_ratio, 0.25);
        let candidate = DiversityConfig::floor_zero_candidate();
        assert_eq!(candidate.min_rel_ratio, 0.0);
        assert_eq!(candidate.lambda, default.lambda);
        assert_eq!(
            candidate.passages_per_document,
            default.passages_per_document
        );
        assert_eq!(candidate.fallback_similarity, default.fallback_similarity);
        // A zero floor is inside the documented `[0, 1]` range (R3).
        let config = RankingConfig {
            diversity: candidate,
            ..RankingConfig::default()
        };
        config.validate().expect("the floor-0 candidate is valid");
        // The value is observable in the canonical config the run record
        // carries (R4), and the default row still says 0.25 (R57).
        assert!(config.canonical_json().contains("\"min_rel_ratio\":0"));
        assert!(
            RankingConfig::default()
                .canonical_json()
                .contains("\"min_rel_ratio\":0.25")
        );
    }

    #[test]
    fn default_fusion_navigational_row_matches_adr_0086() {
        // SPEC-0010-R42 / ADR-0086 Decision 2: the Navigational row is
        // `filename 4 : lexical 1 : dense 1` (visual unchanged); every other
        // class row keeps its ADR-0054 / ADR-0083 values.
        let default = FusionConfig::default();
        assert_eq!(
            default.class_weights.navigational,
            FusionWeights {
                filename: 4.0,
                lexical: 1.0,
                dense: 1.0,
                visual: 1.0,
            }
        );
        assert_eq!(default.k, 60.0);
        assert_eq!(default.class_weights.mixed, FusionWeights::default());
        assert_eq!(default.class_weights.identifier.lexical, 2.0);
        assert_eq!(default.class_weights.conceptual.dense, 3.0);
        assert_eq!(RankingConfig::default().fusion, default);
    }

    #[test]
    fn identifier_emphasis_candidate_is_selectable_and_not_the_default() {
        // SPEC-0010-R15, R42, R57 / ADR-0054: the progressive default is
        // `QueryClassWeighted` (`u0b-cand-b`, conceptual dense=3.0/filename=0.1,
        // identifier filename=0.1), while `identifier_emphasis_candidate()`
        // keeps conceptual at equal weights for ablation reproducibility.
        let default = FusionConfig::default();
        assert_eq!(default.kind, FusionKind::QueryClassWeighted);
        assert_eq!(default.weights, FusionWeights::default());
        assert_eq!(default.class_weights.conceptual.dense, 3.0);
        assert_eq!(default.class_weights.conceptual.filename, 0.1);
        assert_eq!(default.class_weights.identifier.filename, 0.1);
        let candidate = FusionConfig::identifier_emphasis_candidate();
        assert_eq!(candidate.kind, FusionKind::QueryClassWeighted);
        assert_eq!(candidate.k, default.k);
        assert_eq!(candidate.weights, default.weights);
        assert_eq!(candidate.class_weights.identifier.filename, 0.1);
        assert_eq!(candidate.class_weights.identifier.lexical, 1.0);
        assert_eq!(candidate.class_weights.identifier.dense, 1.0);
        // Every other class keeps the equal-weight baseline.
        assert_eq!(
            candidate.class_weights.navigational,
            FusionWeights::default()
        );
        assert_eq!(candidate.class_weights.conceptual, FusionWeights::default());
        assert_eq!(candidate.class_weights.mixed, FusionWeights::default());
        assert_ne!(candidate, default);
        let config = RankingConfig {
            fusion: candidate,
            ..RankingConfig::default()
        };
        config
            .validate()
            .expect("the identifier candidate is valid");
        assert_eq!(
            RankingConfig::default().fusion.kind,
            FusionKind::QueryClassWeighted
        );
        assert_ne!(config.config_hash(), RankingConfig::default().config_hash());
    }

    #[test]
    fn out_of_range_config_is_rejected() {
        // SPEC-0010-R3: one case per field family, no clamping and no fallback.
        type Mutation = fn(&mut RankingConfig);
        let cases: Vec<(&'static str, Mutation)> = vec![
            ("version", |c| c.version = 0),
            ("fusion.k", |c| c.fusion.k = 0.0),
            ("fusion.k", |c| c.fusion.k = f64::NAN),
            ("fusion.weights.lexical", |c| {
                c.fusion.weights.lexical = -1.0;
            }),
            ("fusion.weights.dense", |c| {
                c.fusion.weights.dense = f64::INFINITY;
            }),
            ("fusion.class_weights.conceptual.visual", |c| {
                c.fusion.class_weights.conceptual.visual = f64::NAN;
            }),
            ("document.passages_per_document", |c| {
                c.document.passages_per_document = 0;
            }),
            ("document.topk_k", |c| c.document.topk_k = 0),
            ("document.weights.length", |c| {
                c.document.weights.length = -0.5;
            }),
            ("dedupe.simhash_hamming_threshold", |c| {
                c.dedupe.simhash_hamming_threshold = Some(65);
            }),
            ("dedupe.max_size_ratio", |c| c.dedupe.max_size_ratio = 0.9),
            ("dedupe.passage_cosine_threshold", |c| {
                c.dedupe.passage_cosine_threshold = Some(0.0);
            }),
            ("dedupe.passage_cosine_threshold", |c| {
                c.dedupe.passage_cosine_threshold = Some(1.5);
            }),
            ("dedupe.boilerplate_df_threshold", |c| {
                c.dedupe.boilerplate_df_threshold = 0;
            }),
            ("dedupe.boilerplate_factor", |c| {
                c.dedupe.boilerplate_factor = 1.5;
            }),
            ("length.bm25_k1", |c| c.length.bm25_k1 = -1.0),
            ("length.bm25_b", |c| c.length.bm25_b = 1.5),
            ("length.dense_min_tokens", |c| {
                c.length.dense_min_tokens = Some(0);
            }),
            ("length.buckets", |c| c.length.buckets.clear()),
            ("length.buckets.tokens", |c| c.length.buckets[0].tokens = 0),
            ("length.buckets.factor", |c| {
                c.length.buckets[3].factor = -1.0;
            }),
            ("length.reference_tokens", |c| c.length.reference_tokens = 0),
            ("length.prior_gamma", |c| c.length.prior_gamma = 2.0),
            ("rerank.documents", |c| c.rerank.documents = 0),
            ("rerank.passages_per_document", |c| {
                c.rerank.passages_per_document = 0;
            }),
            ("rerank.passages_per_document", |c| {
                c.rerank.passages_per_document = 3;
            }),
            ("rerank.token_budget", |c| c.rerank.token_budget = 0),
            ("rerank.max_pairs", |c| {
                c.rerank.enabled = true;
                c.rerank.max_pairs = 0;
            }),
            ("rerank.max_pairs", |c| {
                c.rerank.enabled = true;
                c.rerank.max_pairs = 5;
            }),
            ("rerank.documents", |c| {
                c.rerank.enabled = true;
                c.rerank.documents = 4;
                c.rerank.max_pairs = 10;
            }),
            ("rerank.micro_batch", |c| c.rerank.micro_batch = 0),
            ("rerank.latency_budget_ms", |c| {
                c.rerank.latency_budget_ms = Some(0);
            }),
            ("rerank.skip_margin", |c| c.rerank.skip_margin = Some(1.5)),
            ("rerank.cache_capacity", |c| c.rerank.cache_capacity = 0),
            ("rerank.weight", |c| c.rerank.weight = -0.1),
            ("rerank.weight", |c| c.rerank.weight = 1.5),
            ("rerank.weight", |c| c.rerank.weight = f64::NAN),
            ("diversity.lambda", |c| c.diversity.lambda = 1.5),
            ("diversity.min_rel_ratio", |c| {
                c.diversity.min_rel_ratio = -0.1;
            }),
            ("diversity.passages_per_document", |c| {
                c.diversity.passages_per_document = 0;
            }),
            ("snippets.window_min_chars", |c| {
                c.snippets.window_min_chars = 0;
            }),
            ("snippets.window_max_chars", |c| {
                c.snippets.window_max_chars = 199;
            }),
            ("snippets.max_sentences_examined", |c| {
                c.snippets.max_sentences_examined = 0;
            }),
            ("snippets.max_results", |c| c.snippets.max_results = 0),
            ("snippets.max_results_cap", |c| {
                c.snippets.max_results_cap = 0;
            }),
            ("snippets.scorer_time_budget_ms", |c| {
                c.snippets.scorer_time_budget_ms = 0;
            }),
            ("snippets.query_batch_limit", |c| {
                c.snippets.query_batch_limit = 0;
            }),
            ("snippets.cache_capacity", |c| {
                c.snippets.cache_capacity = 0;
            }),
            ("query.date_locales", |c| c.query.date_locales.clear()),
            ("query.class_rules.navigational_max_phrase_terms", |c| {
                c.query.class_rules.navigational_max_phrase_terms = 0;
            }),
            ("query.class_rules.conceptual_min_terms", |c| {
                c.query.class_rules.conceptual_min_terms = 0;
            }),
        ];
        for (expected, apply) in cases {
            let config = mutated(apply);
            let error = config.validate().expect_err(expected);
            assert_eq!(error.field(), expected, "case {expected}");
        }
    }

    #[test]
    fn zero_depth_is_valid_and_means_disabled() {
        // SPEC-0010-R3: a depth of 0 disables that retriever; it is not a
        // one-item depth and it is not a config error.
        let config = mutated(|c| {
            c.candidate.filename = 0;
            c.candidate.lexical = 0;
            c.candidate.dense = 40;
            c.candidate.visual = 0;
        });
        config
            .validate()
            .expect("a zero depth is the disabled form");
        assert_eq!(config.candidate.lexical, 0);
    }

    #[test]
    fn score_defaults_match_the_spec_initial_values() {
        // SPEC-0010 §4.2, rows `score.*` (R93).
        assert_eq!(
            ScoreConfig::default(),
            ScoreConfig {
                enabled: false,
                saturation: 0.3,
                name_weight: 40.0,
                folder_weight: 3.0,
                document_weight: 0.1,
                text_power: 2.0,
                meaning_height: 0.5,
                share_min: 0.1,
                share_slope: 3.0,
                share_max: 0.8,
                cover_saturation: 1.2,
            }
        );
        assert_eq!(ScoreConfig::default().validate(), Ok(()));
    }

    #[test]
    fn score_validation_names_the_field_that_is_out_of_range() {
        // SPEC-0010-R3 with the ranges of §4.2.
        type Set = fn(&mut ScoreConfig, f64);
        const BAD: [f64; 3] = [f64::NAN, f64::INFINITY, -0.1];
        let positive: [(&str, Set); 3] = [
            ("score.saturation", |c, v| c.saturation = v),
            ("score.text_power", |c, v| c.text_power = v),
            ("score.cover_saturation", |c, v| c.cover_saturation = v),
        ];
        let zero_or_more: [(&str, Set); 4] = [
            ("score.name_weight", |c, v| c.name_weight = v),
            ("score.folder_weight", |c, v| c.folder_weight = v),
            ("score.document_weight", |c, v| c.document_weight = v),
            ("score.share_slope", |c, v| c.share_slope = v),
        ];
        let ratios: [(&str, Set); 3] = [
            ("score.meaning_height", |c, v| c.meaning_height = v),
            ("score.share_min", |c, v| c.share_min = v),
            ("score.share_max", |c, v| c.share_max = v),
        ];
        let check = |field: &'static str, set: Set, value: f64, accepted: bool| {
            let mut config = ScoreConfig {
                share_min: 0.0,
                share_max: 1.0,
                ..ScoreConfig::default()
            };
            set(&mut config, value);
            let expected = if accepted {
                Ok(())
            } else {
                Err(RankingConfigError::InvalidField { field })
            };
            assert_eq!(config.validate(), expected, "{field} = {value}");
        };
        for (field, set) in positive {
            for bad in BAD.into_iter().chain([0.0]) {
                check(field, set, bad, false);
            }
            check(field, set, 100.0, true);
        }
        for (field, set) in zero_or_more {
            for bad in BAD {
                check(field, set, bad, false);
            }
            check(field, set, 0.0, true);
            check(field, set, 100.0, true);
        }
        for (field, set) in ratios {
            for bad in BAD.into_iter().chain([1.1]) {
                check(field, set, bad, false);
            }
            check(field, set, 0.0, true);
            check(field, set, 1.0, true);
        }
        let crossed = ScoreConfig {
            share_min: 0.6,
            share_max: 0.5,
            ..ScoreConfig::default()
        };
        assert_eq!(
            crossed.validate(),
            Err(RankingConfigError::InvalidField {
                field: "score.share_min"
            })
        );
    }

    #[test]
    fn config_validation_names_the_field_and_no_content() {
        // SPEC-0010-R3: the error carries a field path and nothing else.
        let config = mutated(|c| c.fusion.k = 0.0);
        let error = config.validate().expect_err("k = 0");
        assert_eq!(error.field(), "fusion.k");
        assert_eq!(error.to_string(), "invalid ranking config: fusion.k");
        assert_eq!(
            error,
            RankingConfigError::InvalidField { field: "fusion.k" }
        );
        // The only payload is a static field path, so no query text or path
        // can reach a report (R3, R55).
        let sentinel = "sentinel-дир-42";
        assert!(!error.to_string().contains(sentinel));
        assert!(!format!("{error:?}").contains(sentinel));
    }

    #[test]
    fn canonical_json_is_compact_sorted_and_has_no_trailing_newline() {
        // SPEC-0010-R4.
        let json = RankingConfig::default().canonical_json();
        assert!(json.starts_with("{\"candidate\":"));
        assert!(json.ends_with('}'));
        assert!(!json.ends_with('\n'));
        assert!(!json.contains(": "));
        assert!(!json.contains(", "));
        // Each object's keys are sorted; number formatting is the shortest form.
        assert!(json.contains(
            "\"candidate\":{\"dense\":200,\"filename\":40,\"lexical\":200,\"visual\":0}"
        ));
        assert!(json.contains("\"fusion\":{\"class_weights\":{\"conceptual\":"));
        assert!(json.contains("\"k\":60,"));
        assert!(json.contains("\"kind\":\"query_class_weighted\""));
        assert!(json.contains("\"simhash_hamming_threshold\":null"));
        assert!(json.contains("\"date_locales\":[\"pt\",\"en\"]"));
        assert!(json.contains("\"fallback_similarity\":\"jaccard_shingles\""));
        assert!(json.contains("\"buckets\":[{\"factor\":1,\"tokens\":32},"));
        assert!(!json.contains("\r"));
        assert!(!json.contains('\n'));
        // Sorted top-level keys.
        let order: Vec<&str> = [
            "candidate",
            "dedupe",
            "diversity",
            "document",
            "fusion",
            "length",
            "query",
            "rerank",
            "score",
            "snippets",
            "version",
        ]
        .into_iter()
        .collect();
        let mut cursor = 0;
        for key in order {
            let needle = format!("\"{key}\":");
            let found = json[cursor..].find(&needle).map(|offset| cursor + offset);
            let found = found.unwrap_or_else(|| panic!("missing key {key}"));
            assert!(found >= cursor, "keys out of order at {key}");
            cursor = found;
        }
    }

    #[test]
    fn ranking_config_hash_is_stable_and_platform_independent() {
        // SPEC-0010-R4: the same config hashes identically everywhere, and the
        // committed constant fails if a default changes without its report.
        let config = RankingConfig::default();
        let json = config.canonical_json();
        assert_eq!(config.config_hash(), config.config_hash());
        assert_eq!(config.config_hash(), sha256::hex(json.as_bytes()));
        assert_eq!(config.config_hash(), DEFAULT_CONFIG_HASH);
        assert_eq!(config.config_hash().len(), 64);
        assert!(
            config
                .config_hash()
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        );
        assert_eq!(
            RankingConfig::default().canonical_json(),
            RankingConfig::default().canonical_json()
        );
    }

    #[test]
    fn semantic_ranking_change_changes_hash() {
        // SPEC-0010-R4: a value change moves the hash; a clone does not.
        let base = RankingConfig::default();
        let mutations: Vec<fn(&mut RankingConfig)> = vec![
            |c| c.diversity.lambda = 0.79,
            |c| c.fusion.k = 61.0,
            |c| c.fusion.kind = FusionKind::WeightedRrf,
            |c| c.candidate.lexical = 80,
            |c| c.document.enabled = false,
            |c| c.dedupe.passage_cosine_threshold = Some(0.95),
            |c| c.rerank.skip_margin = Some(0.5),
            |c| c.rerank.weight = 0.35,
            |c| c.length.buckets[0].factor = 0.9,
            |c| c.query.date_locales = vec![DateLocale::En],
            |c| c.snippets.enabled = false,
            |c| c.snippets.engine = SnippetEngineKind::BiEncoder,
            |c| c.snippets.window_max_chars = 300,
            |c| c.snippets.highlight_folded = false,
            |c| c.filename_scoring = FilenameScoring::Substring,
            |c| c.query.identifier_context = IdentifierContext::Required,
            |c| c.query.identifier_context = IdentifierContext::Dropped,
            |c| c.document.absolute_title_signal = true,
            |c| c.document.order_non_reranked_by_document_score = true,
        ];
        let mut seen = std::collections::HashSet::new();
        seen.insert(base.config_hash());
        for apply in mutations {
            let changed = mutated(apply).config_hash();
            assert!(seen.insert(changed), "hash collision on a semantic change");
        }
        assert_eq!(base.clone().config_hash(), base.config_hash());
    }

    #[test]
    fn sha256_matches_published_test_vectors() {
        // FIPS 180-4 vectors; the pad and the multi-block path are both used.
        assert_eq!(
            sha256::hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256::hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256::hex(b"The quick brown fox jumps over the lazy dog"),
            "d7a8fbb307d7809469ca9abcb0082e4f8d5651e46d3cdb762d02d0bf37c9e592"
        );
        assert_eq!(
            sha256::hex(&vec![b'a'; 1_000_000]),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    #[test]
    fn stage_enum_is_closed() {
        // SPEC-0010-R5: the closed stage set, the per-emission order, and no
        // stage reported twice inside one emission.
        let mut covered = std::collections::BTreeSet::new();
        for emission in Emission::ALL {
            let stages = emission.stages();
            assert!(!stages.is_empty(), "{emission:?} has no stages");
            let mut seen = std::collections::BTreeSet::new();
            for stage in stages {
                assert!(seen.insert(*stage), "{emission:?} lists {stage:?} twice");
                covered.insert(*stage);
            }
        }
        assert_eq!(
            covered.into_iter().collect::<Vec<_>>(),
            RankingStage::ALL.to_vec(),
            "every stage must belong to an emission"
        );
        let labels: std::collections::BTreeSet<&str> = RankingStage::ALL
            .iter()
            .map(|stage| stage.label())
            .collect();
        assert_eq!(labels.len(), RankingStage::ALL.len());
        // Instant may only reach grouping and its line of text (SPEC-0002-R80);
        // the reranked pass runs the reaggregation instead of a second document
        // stage.
        assert_eq!(
            Emission::Instant.stages(),
            &[
                RankingStage::Analyze,
                RankingStage::Retrieve,
                RankingStage::Document,
                RankingStage::Snippets
            ]
        );
        assert_eq!(
            Emission::Hybrid.stages().last(),
            Some(&RankingStage::Snippets)
        );
        assert_eq!(
            Emission::Reranked.stages(),
            &[
                RankingStage::Rerank,
                RankingStage::Reaggregate,
                RankingStage::Diversify
            ]
        );
    }

    #[test]
    fn old_ranking_config_without_new_fields_deserializes() {
        // ADR-0083: committed schema-2 ranking configs predate `filename_scoring`
        // and `identifier_context` and must continue to load with the as-built
        // `Substring` / `Required` modes so existing serialized configs do not
        // silently change behavior.
        let mut legacy = RankingConfig {
            filename_scoring: FilenameScoring::Substring,
            ..RankingConfig::default()
        };
        legacy.query.identifier_context = IdentifierContext::Required;
        legacy.fusion.class_weights.identifier.lexical = 1.0;
        let legacy_json = legacy.canonical_json();
        assert!(
            !legacy_json.contains("filename_scoring"),
            "legacy canonical JSON omits as-built filename_scoring"
        );
        assert!(
            !legacy_json.contains("identifier_context"),
            "legacy canonical JSON omits as-built identifier_context"
        );
        let parsed: RankingConfig =
            serde_json::from_str(&legacy_json).expect("legacy schema-2 config deserializes");
        assert_eq!(parsed.filename_scoring, FilenameScoring::Substring);
        assert_eq!(parsed.query.identifier_context, IdentifierContext::Required);
        parsed.validate().expect("legacy config is valid");
        assert_ne!(parsed.config_hash(), DEFAULT_CONFIG_HASH);

        // ADR-0083 default (`Scored` filename + `Scored` identifier context;
        // ADR-0086 Navigational row `filename = 4.0`)
        // serializes explicitly, round-trips, and matches DEFAULT_CONFIG_HASH.
        let current = RankingConfig::default();
        let current_json = serde_json::to_string(&current).expect("default config serializes");
        assert!(current_json.contains("\"filename_scoring\":\"scored\""));
        assert!(current_json.contains("\"identifier_context\":\"scored\""));
        let reparsed: RankingConfig =
            serde_json::from_str(&current_json).expect("default config deserializes");
        assert_eq!(reparsed.filename_scoring, FilenameScoring::Scored);
        assert_eq!(reparsed.query.identifier_context, IdentifierContext::Scored);
        assert_eq!(reparsed.config_hash(), DEFAULT_CONFIG_HASH);
    }

    #[test]
    fn s6_rerank_budget_default_is_500ms() {
        assert_eq!(S6_RERANK_BUDGET_MS, 500);
    }
}
