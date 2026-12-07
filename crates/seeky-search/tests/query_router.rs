//! WP-4.2 query-router integration tests and the per-category report.
//!
//! Retrieval uses fake, *text-aware* backends: the lexical ranking counts the
//! query's folded terms in the passage text and the filename ranking counts them
//! in the file title. That makes the router's observable effects real — removing
//! `ext:`/date tokens changes what the retrievers see, and a quoted phrase can be
//! ranked last yet still returned. No store, model, or PDFium is involved, and
//! every input is fixed (a supplied `now`, a fixed extension registry).
//!
//! Run the report with:
//! `cargo test -p seeky-search --test query_router query_router_report -- --nocapture`
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

use seeky_core::{
    BackendDescriptor, ChunkContext, Emission, FileId, FilenameIndex, FilenameQuery, Hydration,
    IndexError, IndexKind, LexicalIndex, LexicalQuery, MaxStage, Modality, PassageId, QueryClass,
    QueryRule, RankingConfig, RankingEvent, RankingStage, RerankOutcome, ResolvedFilter, Scored,
    SkipReason, StageSwitch, StoreError, UnitFilter,
};
use seeky_search::{
    FirstStage, QueryEnvironment, QueryRoot, RankingOutcome, SearchParameters, analyze,
    search_with_ranking_in,
};

/// 2026-11-29T15:30:00Z, the reference instant of the WP-4.2 table.
const NOW: i64 = 1_795_966_200_000_000_000;
const NS_PER_DAY: i64 = 86_400_000_000_000;

/// One synthetic document.
#[derive(Clone, Copy)]
struct Doc {
    chunk: i64,
    doc: &'static str,
    title: &'static str,
    ext: &'static str,
    text: &'static str,
    modified_ns: i64,
}

struct Corpus {
    docs: Vec<Doc>,
    descriptor: BackendDescriptor,
}

impl Corpus {
    fn new() -> Self {
        let today = NOW / NS_PER_DAY * NS_PER_DAY + 3_600 * 1_000_000_000;
        Self {
            docs: vec![
                Doc {
                    chunk: 1,
                    doc: "annual-report",
                    title: "annual report 2024",
                    ext: "pdf",
                    text: "the annual report covers the fiscal year",
                    modified_ns: today,
                },
                Doc {
                    chunk: 2,
                    doc: "budget-draft",
                    title: "budget draft INV20240017",
                    ext: "docx",
                    text: "budget draft for the next quarter",
                    modified_ns: today - 9 * NS_PER_DAY,
                },
                Doc {
                    chunk: 3,
                    doc: "invoice-bundle",
                    title: "invoice bundle",
                    ext: "txt",
                    text: "needle phrase appears exactly here invoice INV20240017",
                    modified_ns: today - 59 * NS_PER_DAY,
                },
                Doc {
                    chunk: 4,
                    doc: "meeting-notes",
                    title: "meeting notes",
                    ext: "md",
                    text: "alpha beta gamma delta",
                    modified_ns: today - NS_PER_DAY,
                },
                Doc {
                    chunk: 5,
                    doc: "annual-budget",
                    title: "annual budget",
                    ext: "pdf",
                    text: "annual budget summary and report",
                    modified_ns: today - 40 * NS_PER_DAY,
                },
                Doc {
                    chunk: 6,
                    doc: "photos",
                    title: "photos",
                    ext: "jpg",
                    text: "random content about budgets",
                    modified_ns: today - 200 * NS_PER_DAY,
                },
                Doc {
                    chunk: 7,
                    doc: "annual-leave",
                    title: "annual leave",
                    ext: "pdf",
                    text: "annual leave policy for staff",
                    modified_ns: today - 5 * NS_PER_DAY,
                },
                Doc {
                    chunk: 8,
                    doc: "budget-template",
                    title: "budget template",
                    ext: "docx",
                    text: "budget template and report layout",
                    modified_ns: today - 12 * NS_PER_DAY,
                },
                Doc {
                    chunk: 9,
                    doc: "fiscal-report",
                    title: "fiscal report",
                    ext: "pdf",
                    text: "fiscal report of the year",
                    modified_ns: today - 70 * NS_PER_DAY,
                },
            ],
            descriptor: BackendDescriptor {
                kind: IndexKind::Lexical,
                backend: "fake-text",
                backend_version: 1,
                build_key: "bk".into(),
                supports_pushdown: false,
            },
        }
    }

    fn contexts(&self) -> Vec<ChunkContext> {
        self.docs
            .iter()
            .map(|doc| ChunkContext {
                chunk_id: doc.chunk,
                doc_id: doc.doc.into(),
                title: doc.title.into(),
                path: format!("C:/corpus/{}.{}", doc.doc, doc.ext),
                ext: doc.ext.into(),
                text: doc.text.into(),
                page: None,
                start: 0,
                end: doc.text.len() as i64,
                size: 100,
                modified_ns: doc.modified_ns,
                modality: Modality::Text,
                partial: false,
                partial_reason: None,
                locator: None,
                doc_context: None,
            })
            .collect()
    }
}

fn terms(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|term| term.chars().count() >= 2)
        .map(str::to_lowercase)
        .collect()
}

struct FakeLexical<'a> {
    corpus: &'a Corpus,
}

impl LexicalIndex for FakeLexical<'_> {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.corpus.descriptor
    }

    fn search(
        &self,
        query: &LexicalQuery,
        _filter: UnitFilter<'_>,
        limit: usize,
    ) -> Result<Vec<Scored<PassageId>>, IndexError> {
        let wanted = terms(&query.text);
        let mut hits: Vec<Scored<PassageId>> = self
            .corpus
            .docs
            .iter()
            .filter_map(|doc| {
                let haystack = doc.text.to_lowercase();
                let score = wanted
                    .iter()
                    .filter(|term| haystack.contains(term.as_str()))
                    .count();
                (score > 0).then_some(Scored {
                    unit: PassageId(doc.chunk),
                    score: score as f32,
                })
            })
            .collect();
        hits.sort_by(|left, right| {
            right
                .score
                .total_cmp(&left.score)
                .then_with(|| left.unit.cmp(&right.unit))
        });
        hits.truncate(limit);
        Ok(hits)
    }
}

struct FakeFilename<'a> {
    corpus: &'a Corpus,
}

impl FilenameIndex for FakeFilename<'_> {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.corpus.descriptor
    }

    fn search(
        &self,
        query: &FilenameQuery,
        _filter: UnitFilter<'_>,
        limit: usize,
    ) -> Result<Vec<Scored<FileId>>, IndexError> {
        let wanted = terms(&query.text);
        let mut hits: Vec<Scored<FileId>> = self
            .corpus
            .docs
            .iter()
            .filter_map(|doc| {
                let haystack = doc.title.to_lowercase();
                let score = wanted
                    .iter()
                    .filter(|term| haystack.contains(term.as_str()))
                    .count();
                (score > 0).then_some(Scored {
                    unit: FileId(doc.chunk),
                    score: score as f32,
                })
            })
            .collect();
        hits.sort_by(|left, right| {
            right
                .score
                .total_cmp(&left.score)
                .then_with(|| left.unit.cmp(&right.unit))
        });
        hits.truncate(limit);
        Ok(hits)
    }
}

struct FakeHydration<'a> {
    corpus: &'a Corpus,
}

impl Hydration for FakeHydration<'_> {
    fn hydrate(&self, ids: &[PassageId]) -> Result<Vec<ChunkContext>, StoreError> {
        Ok(self
            .corpus
            .contexts()
            .into_iter()
            .filter(|context| ids.iter().any(|id| id.0 == context.chunk_id))
            .collect())
    }

    fn ordinal_zero_passages(
        &self,
        files: &[FileId],
    ) -> Result<Vec<Option<PassageId>>, StoreError> {
        Ok(files
            .iter()
            .map(|file| {
                self.corpus
                    .docs
                    .iter()
                    .find(|doc| doc.chunk == file.0)
                    .map(|doc| PassageId(doc.chunk))
            })
            .collect())
    }
}

struct Fixture {
    corpus: Corpus,
    extensions: Vec<String>,
    roots: Vec<QueryRoot<'static>>,
}

impl Fixture {
    fn new() -> Self {
        Self {
            corpus: Corpus::new(),
            extensions: vec!["pdf".into(), "docx".into()],
            roots: Vec::new(),
        }
    }

    fn environment(&self) -> QueryEnvironment<'_> {
        QueryEnvironment {
            now_ns: Some(NOW),
            extensions: &self.extensions,
            roots: &self.roots,
        }
    }

    fn run(
        &self,
        query: &str,
        config: &RankingConfig,
        environment: &QueryEnvironment<'_>,
    ) -> RankingOutcome {
        self.run_with_limit(query, config, environment, 10)
    }

    fn run_with_limit(
        &self,
        query: &str,
        config: &RankingConfig,
        environment: &QueryEnvironment<'_>,
        limit: usize,
    ) -> RankingOutcome {
        let lexical = FakeLexical {
            corpus: &self.corpus,
        };
        let filename = FakeFilename {
            corpus: &self.corpus,
        };
        let hydration = FakeHydration {
            corpus: &self.corpus,
        };
        search_with_ranking_in(
            &SearchParameters {
                query,
                query_vector: None,
                limit,
                candidate_depths: seeky_core::CandidateDepths {
                    filename: 40,
                    lexical: 80,
                    dense: 0,
                },
                filter: None,
                filter_support: seeky_core::FilterSupport::FULL,
                allowed_files: None,
                first_stage: FirstStage {
                    lexical: Some(&lexical),
                    filename: Some(&filename),
                    vector: None,
                },
                hydration: &hydration,
                dedupe_hydration: None,
                telemetry: false,
            },
            config,
            None,
            environment,
        )
        .expect("router run")
    }
}

fn outcomes(outcome: &RankingOutcome) -> Vec<(&'static str, RankingStage, StageSwitch)> {
    outcome
        .events
        .iter()
        .filter_map(|event| match event {
            RankingEvent::Stage(stage) => {
                Some((stage_label(stage.emission), stage.stage, stage.switch))
            }
            RankingEvent::Degraded { .. } => None,
        })
        .collect()
}

fn stage_label(emission: Emission) -> &'static str {
    match emission {
        Emission::Instant => "instant",
        Emission::Hybrid => "hybrid",
        Emission::Refined => "refined",
        Emission::Reranked => "reranked",
    }
}

fn top_ids(outcome: &RankingOutcome) -> Vec<i64> {
    outcome.hits.iter().map(|hit| hit.chunk_id).collect()
}

#[test]
fn quoted_phrase_result_is_never_dropped() {
    // SPEC-0010-R14: the phrase match is third by fusion and the request asks
    // for two hits; it still comes back.
    let fixture = Fixture::new();
    let config = RankingConfig::default();
    let query = "\"needle phrase\" annual budget report";
    let outcome = fixture.run_with_limit(query, &config, &fixture.environment(), 2);
    assert_eq!(outcome.analysis.phrases, vec!["needle phrase".to_string()]);
    let ids = top_ids(&outcome);
    assert!(ids.contains(&3), "the phrase match was dropped: {ids:?}");
    // Without the phrase the same term set ranks the budget summary first and
    // the invoice bundle third, so the survival above is the phrase rule.
    let without_phrase = fixture.run_with_limit(
        "needle phrase annual budget report",
        &config,
        &fixture.environment(),
        2,
    );
    assert_ne!(top_ids(&outcome), top_ids(&without_phrase));
}

#[test]
fn quoted_phrase_matches_survive_every_ranking_stage() {
    // SPEC-0010-R14: dedupe and diversity toggles cannot remove the match.
    let fixture = Fixture::new();
    let query = "\"needle phrase\" annual budget report";
    for dedupe in [false, true] {
        for diversity in [false, true] {
            let mut config = RankingConfig::default();
            config.dedupe.enabled = dedupe;
            config.diversity.enabled = diversity;
            let outcome = fixture.run(query, &config, &fixture.environment());
            assert!(
                outcome.hits.iter().any(|hit| hit.chunk_id == 3),
                "dedupe={dedupe} diversity={diversity}"
            );
        }
    }
}

#[test]
fn quoted_phrase_outside_filter_is_not_resurrected() {
    // SPEC-0010-R14: the filter is applied before ranking; a phrase match
    // outside it is not brought back.
    let fixture = Fixture::new();
    let config = RankingConfig::default();
    let outcome = fixture.run("\"needle phrase\" ext:pdf", &config, &fixture.environment());
    assert_eq!(outcome.analysis.class, QueryClass::Navigational);
    assert!(
        !outcome.hits.iter().any(|hit| hit.chunk_id == 3),
        "a filtered-out phrase match was resurrected"
    );
    // Every returned hit satisfies the inline extension filter.
    for hit in &outcome.hits {
        assert_eq!(hit.ext, "pdf");
    }
}

#[test]
fn inline_filter_is_applied_before_the_first_ranking_stage() {
    // SPEC-0010-R17: the filter tokens leave the retriever text, the filter
    // reaches the pipeline, and a filtered-out document appears in no stage.
    let fixture = Fixture::new();
    let config = RankingConfig::default();
    let outcome = fixture.run("budget ext:pdf", &config, &fixture.environment());
    assert_eq!(outcome.analysis.normalized, "budget");
    assert!(!outcome.analysis.lexical_keys.contains(&"ext".to_string()));
    let report = outcome.filter.expect("filter report");
    assert_eq!(report.mode, seeky_core::FilterMode::Post);
    assert_eq!(
        report.applications,
        vec![seeky_core::FilterApplication {
            kind: seeky_core::FilterKind::Extension,
            mode: seeky_core::FilterMode::Post,
        }]
    );
    for hit in &outcome.hits {
        assert_eq!(hit.ext, "pdf");
    }
    // The .docx budget draft is absent from every stage output.
    assert!(
        !outcome
            .documents
            .iter()
            .any(|document| document.doc_id.as_str() == "budget-draft")
    );
}

#[test]
fn relative_date_filter_uses_the_supplied_now() {
    // SPEC-0010-R18: "hoje" is today in UTC, and only the document indexed
    // today survives.
    let fixture = Fixture::new();
    let config = RankingConfig::default();
    let with_now = fixture.run("annual hoje", &config, &fixture.environment());
    assert_eq!(with_now.analysis.normalized, "annual");
    assert!(
        with_now
            .analysis
            .rules
            .contains(&QueryRule::FilterRelativeDatePt)
    );
    let returned: Vec<i64> = top_ids(&with_now);
    assert!(returned.contains(&1), "today's annual report is missing");
    assert!(
        !returned.contains(&5),
        "a 40-day-old report survived 'hoje'"
    );
    // Without a supplied now the same query is literal text and returns both.
    let literal_environment = QueryEnvironment {
        now_ns: None,
        extensions: &fixture.extensions,
        roots: &fixture.roots,
    };
    let literal = fixture.run("annual hoje", &config, &literal_environment);
    assert_eq!(literal.analysis.normalized, "annual hoje");
    assert!(literal.analysis.filters.is_none());
}

#[test]
fn identifier_class_stops_before_refined_and_never_reranks() {
    // SPEC-0010-R19: identifier keeps Instant + Hybrid and forbids reranking.
    let fixture = Fixture::new();
    let config = RankingConfig::default();
    let outcome = fixture.run("INV20240017", &config, &fixture.environment());
    assert_eq!(outcome.analysis.class, QueryClass::Identifier);
    assert_eq!(outcome.analysis.stage_budget.max_stage, MaxStage::Hybrid);
    assert!(!outcome.analysis.stage_budget.rerank_allowed);
    assert_eq!(
        outcome.rerank,
        RerankOutcome::Skipped {
            reason: SkipReason::QueryClass
        }
    );
    let events = outcomes(&outcome);
    assert!(events.contains(&(
        "refined",
        RankingStage::Diversify,
        StageSwitch::SkippedByQueryClass
    )));
    assert!(events.contains(&(
        "refined",
        RankingStage::Snippets,
        StageSwitch::SkippedByQueryClass
    )));
    assert!(events.contains(&(
        "reranked",
        RankingStage::Rerank,
        StageSwitch::SkippedByQueryClass
    )));
    // No reranked stage past the budget ever ran.
    assert!(
        !events
            .iter()
            .any(|(emission, stage, _)| *emission == "reranked"
                && matches!(stage, RankingStage::Reaggregate | RankingStage::Diversify))
    );
    // The Hybrid budget stops before snippets, so no hit carries one.
    assert!(outcome.hits.iter().all(|hit| hit.snippet.is_empty()));
}

#[test]
fn navigational_class_may_stop_after_instant() {
    // SPEC-0010-R19: the navigational budget is the full one, and the R46
    // Instant stop is gated by the reranker's `skip_margin` (WP-4.8), so this
    // class never stops before Hybrid by itself.
    let fixture = Fixture::new();
    let config = RankingConfig::default();
    let outcome = fixture.run("annual report.pdf", &config, &fixture.environment());
    assert_eq!(outcome.analysis.class, QueryClass::Navigational);
    assert_eq!(outcome.analysis.stage_budget.max_stage, MaxStage::Refined);
    assert!(outcome.analysis.stage_budget.rerank_allowed);
    assert!(
        outcome
            .analysis
            .rules
            .contains(&QueryRule::FilenameExtension)
    );
}

#[test]
fn query_class_and_rules_reach_the_diagnostics() {
    // SPEC-0010-R19, R58: the evaluation view names the class and the rules.
    let fixture = Fixture::new();
    let config = RankingConfig::default();
    let outcome = fixture.run(
        "da39a3ee5e6b4b0d3255bfef95601890afd80709",
        &config,
        &fixture.environment(),
    );
    let diagnostics = outcome.diagnostics();
    assert_eq!(diagnostics.query_class, QueryClass::Identifier);
    assert!(diagnostics.query_rules.contains(&QueryRule::IdentifierHash));
    assert!(diagnostics.query_emphasis.filename);
    assert!(diagnostics.query_emphasis.lexical);
    // No content or path leaves the internal view (R55).
    let rendered = format!("{diagnostics:?}");
    assert!(!rendered.contains("da39a3ee5e6b4b0d3255bfef95601890afd80709"));
    assert!(!rendered.contains("C:/corpus"));
}

#[test]
fn identifier_weights_reach_the_fusion_stage() {
    // SPEC-0010-R15: emphasis is data (`fusion.class_weights`), applied by the
    // class-aware fusion strategy, and it flips an exact-tie order.
    let fixture = Fixture::new();
    let mut config = RankingConfig::default();
    config.fusion.kind = seeky_core::FusionKind::QueryClassWeighted;
    config.fusion.class_weights = seeky_core::ClassWeights::default();
    let query = "INV20240017";
    let equal = fixture.run(query, &config, &fixture.environment());
    config.fusion.class_weights.identifier.lexical = 5.0;
    let emphasized = fixture.run(query, &config, &fixture.environment());
    assert!(equal.hits.len() >= 2);
    assert_ne!(
        top_ids(&equal),
        top_ids(&emphasized),
        "the class weight did not reach fusion"
    );
    let analysis = analyze(query, &config.query, &fixture.environment());
    assert_eq!(analysis.class, QueryClass::Identifier);
    let located = seeky_search::route(analysis.class, &analysis.rules);
    assert!(located.emphasis.filename && located.emphasis.lexical);
}

#[test]
fn filters_are_honored_by_every_stage() {
    // SPEC-0010-R20: a manually supplied request filter removes the document
    // from the hits and from the document layer, whichever extension it has.
    let fixture = Fixture::new();
    let filter = ResolvedFilter {
        extensions: vec!["md".into()],
        ..ResolvedFilter::default()
    };
    let allowed = seeky_core::FileSet::new(vec![FileId(4)]);
    let lexical = FakeLexical {
        corpus: &fixture.corpus,
    };
    let filename = FakeFilename {
        corpus: &fixture.corpus,
    };
    let hydration = FakeHydration {
        corpus: &fixture.corpus,
    };
    let outcome = search_with_ranking_in(
        &SearchParameters {
            query: "alpha beta",
            query_vector: None,
            limit: 10,
            candidate_depths: seeky_core::CandidateDepths {
                filename: 40,
                lexical: 80,
                dense: 0,
            },
            filter: Some(&filter),
            filter_support: seeky_core::FilterSupport::FULL,
            allowed_files: Some(&allowed),
            first_stage: FirstStage {
                lexical: Some(&lexical),
                filename: Some(&filename),
                vector: None,
            },
            hydration: &hydration,
            dedupe_hydration: None,
            telemetry: false,
        },
        &RankingConfig::default(),
        None,
        &fixture.environment(),
    )
    .expect("filtered run");
    assert!(outcome.hits.iter().all(|hit| hit.ext == "md"));
    assert!(
        outcome
            .documents
            .iter()
            .all(|document| document.doc_id.as_str() == "meeting-notes")
    );
}

// ---------------------------------------------------------------------------
// Per-category report (R22)
// ---------------------------------------------------------------------------

/// One fixture query with the category a report row attributes it to.
struct Case {
    query: &'static str,
    language: &'static str,
    category: &'static str,
    class: QueryClass,
}

/// One report row.
#[derive(Default)]
struct Row {
    queries: usize,
    classes: std::collections::BTreeMap<QueryClass, usize>,
    filters: usize,
    phrases: usize,
    changed_top10: usize,
    changed_top3: usize,
}

fn cases() -> Vec<Case> {
    vec![
        Case {
            query: "123e4567-e89b-12d3-a456-426614174000",
            language: "en",
            category: "identifier",
            class: QueryClass::Identifier,
        },
        Case {
            query: "da39a3ee5e6b4b0d3255bfef95601890afd80709",
            language: "en",
            category: "identifier",
            class: QueryClass::Identifier,
        },
        Case {
            query: "INV20240017",
            language: "en",
            category: "identifier",
            class: QueryClass::Identifier,
        },
        Case {
            query: "v2.0.1",
            language: "en",
            category: "identifier",
            class: QueryClass::Identifier,
        },
        Case {
            query: "ana.silva@example.pt",
            language: "pt",
            category: "identifier",
            class: QueryClass::Identifier,
        },
        Case {
            query: "Contracts/2024/annual.pdf",
            language: "en",
            category: "identifier",
            class: QueryClass::Identifier,
        },
        Case {
            query: "annual report.pdf",
            language: "en",
            category: "navigational",
            class: QueryClass::Navigational,
        },
        Case {
            query: "budget_draft",
            language: "en",
            category: "navigational",
            class: QueryClass::Navigational,
        },
        Case {
            query: "relatório anual",
            language: "pt",
            category: "navigational",
            class: QueryClass::Mixed,
        },
        Case {
            query: "annual budget report summary",
            language: "en",
            category: "conceptual",
            class: QueryClass::Conceptual,
        },
        Case {
            query: "alpha beta gamma delta",
            language: "en",
            category: "conceptual",
            class: QueryClass::Conceptual,
        },
        Case {
            query: "relatório anual orçamento resumo",
            language: "pt",
            category: "conceptual",
            class: QueryClass::Conceptual,
        },
        Case {
            query: "budget",
            language: "en",
            category: "mixed",
            class: QueryClass::Mixed,
        },
        Case {
            query: "orçamento",
            language: "pt",
            category: "mixed",
            class: QueryClass::Mixed,
        },
        Case {
            query: "annual report fiscal year review",
            language: "en",
            category: "mixed",
            class: QueryClass::Conceptual,
        },
        Case {
            query: "\"needle phrase\"",
            language: "en",
            category: "quoted",
            class: QueryClass::Navigational,
        },
        Case {
            query: "\"annual report\" budget",
            language: "en",
            category: "quoted",
            class: QueryClass::Navigational,
        },
        Case {
            query: "\"needle phrase\" annual budget report",
            language: "en",
            category: "quoted",
            class: QueryClass::Navigational,
        },
        Case {
            query: "budget ext:pdf",
            language: "en",
            category: "filter",
            class: QueryClass::Navigational,
        },
        Case {
            query: "report ext:docx",
            language: "en",
            category: "filter",
            class: QueryClass::Navigational,
        },
        Case {
            query: "budget 2026-11-01..2026-12-01",
            language: "en",
            category: "filter",
            class: QueryClass::Mixed,
        },
        Case {
            query: "annual hoje",
            language: "pt",
            category: "filter",
            class: QueryClass::Mixed,
        },
        Case {
            query: "annual today",
            language: "en",
            category: "filter",
            class: QueryClass::Mixed,
        },
        Case {
            query: "annual report last week",
            language: "en",
            category: "filter",
            class: QueryClass::Mixed,
        },
        Case {
            query: "relatório semana passada",
            language: "pt",
            category: "filter",
            class: QueryClass::Mixed,
        },
    ]
}

#[test]
fn query_class_assignment_table_through_the_fixture_set() {
    // SPEC-0010-R19: the fixture set's expected class, one row per query.
    let fixture = Fixture::new();
    for case in cases() {
        let analysis = analyze(
            case.query,
            &RankingConfig::default().query,
            &fixture.environment(),
        );
        assert_eq!(analysis.class, case.class, "{}", case.query);
        assert_eq!(
            analysis.stage_budget,
            case.class.stage_budget(),
            "{}",
            case.query
        );
    }
}

#[test]
fn query_router_report() {
    // SPEC-0010-R22: every category and language slice gets its own row, and
    // the row says whether routing changed the top-10.
    let fixture = Fixture::new();
    let config = RankingConfig::default();
    let environment = fixture.environment();
    // The baseline is the same pipeline with the router's inputs switched off:
    // no inline filters, no extension registry, no supplied now. The class is
    // still assigned (it is not a knob); this isolates what the filter, phrase,
    // and budget rules change in this fixture set.
    let mut baseline_config = config.clone();
    baseline_config.query.filters_enabled = false;
    let baseline_environment = QueryEnvironment::default();

    println!(
        "| category | language | queries | classes | filters | phrases | top-10 changed | top-3 changed |"
    );
    println!("|---|---|---|---|---|---|---|---|");
    let mut rows: std::collections::BTreeMap<(&str, &str), Row> = std::collections::BTreeMap::new();
    for case in cases() {
        let routed = fixture.run_with_limit(case.query, &config, &environment, 10);
        let baseline =
            fixture.run_with_limit(case.query, &baseline_config, &baseline_environment, 10);
        let routed_short = fixture.run_with_limit(case.query, &config, &environment, 3);
        let baseline_short =
            fixture.run_with_limit(case.query, &baseline_config, &baseline_environment, 3);
        let entry = rows.entry((case.category, case.language)).or_default();
        entry.queries += 1;
        *entry.classes.entry(case.class).or_insert(0) += 1;
        if !routed.analysis.filter_syntax.is_empty() {
            entry.filters += 1;
        }
        if !routed.analysis.phrases.is_empty() {
            entry.phrases += 1;
        }
        if top_ids(&routed) != top_ids(&baseline) {
            entry.changed_top10 += 1;
        }
        if top_ids(&routed_short) != top_ids(&baseline_short) {
            entry.changed_top3 += 1;
        }
        assert_eq!(routed.analysis.class, case.class);
    }
    let mut totals = Row::default();
    for ((category, language), row) in &rows {
        let classes = row
            .classes
            .iter()
            .map(|(class, count)| format!("{class:?} {count}"))
            .collect::<Vec<_>>()
            .join(", ");
        println!(
            "| {category} | {language} | {} | {classes} | {} | {} | {}/{} | {}/{} |",
            row.queries,
            row.filters,
            row.phrases,
            row.changed_top10,
            row.queries,
            row.changed_top3,
            row.queries
        );
        totals.queries += row.queries;
        totals.filters += row.filters;
        totals.phrases += row.phrases;
        totals.changed_top10 += row.changed_top10;
        totals.changed_top3 += row.changed_top3;
    }
    println!(
        "| **total** | — | {} | — | {} | {} | {}/{} | {}/{} |",
        totals.queries,
        totals.filters,
        totals.phrases,
        totals.changed_top10,
        totals.queries,
        totals.changed_top3,
        totals.queries
    );
    assert!(totals.queries > 0);
}
