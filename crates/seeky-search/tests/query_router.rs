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
    BackendDescriptor, ChunkContext, DocumentMetadata, Emission, FileId, FileSet, FilenameIndex,
    FilenameQuery, FilterReport, Hydration, IndexError, IndexKind, LexicalAnswer, LexicalIndex,
    LexicalQuery, MaxStage, Metric, Modality, NameAnswer, NameHit, PassageId, QueryClass,
    QueryRule, QueryVector, RankingConfig, RankingEvent, RankingStage, RerankOutcome,
    ResolvedFilter, Scored, SkipReason, StageSwitch, StoreError, UnitFilter, UnitRef, VectorIndex,
    VectorSpace, document_matches,
};
use seeky_search::{
    DenseQuery, DenseQuerySource, EmissionObserver, EmissionPayload, FirstStage, FolderNames,
    IndexState, ProgressiveOptions, QueryEnvironment, RankingOutcome, RerankWiring,
    SearchParameters, SnippetWiring, analyze, search_with_ranking_in,
    search_with_ranking_progressive_in,
};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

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
                unit: UnitRef::Passage(PassageId(doc.chunk)),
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

/// The words the fake looks for: the word of each concept as typed, folded, and
/// the function words.
fn wanted_of(query: &LexicalQuery) -> Vec<String> {
    let words: Vec<&str> = query
        .concepts
        .iter()
        .filter_map(|concept| concept.forms.first())
        .chain(&query.function_words)
        .map(String::as_str)
        .collect();
    terms(&words.join(" "))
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
    ) -> Result<LexicalAnswer, IndexError> {
        let wanted = wanted_of(query);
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
        Ok(LexicalAnswer {
            passages: hits,
            by_start: Vec::new(),
            evidence: None,
        })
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
    ) -> Result<NameAnswer, IndexError> {
        let wanted = terms(&query.text);
        let mut hits: Vec<NameHit> = self
            .corpus
            .docs
            .iter()
            .filter_map(|doc| {
                let haystack = doc.title.to_lowercase();
                let score = wanted
                    .iter()
                    .filter(|term| haystack.contains(term.as_str()))
                    .count();
                (score > 0).then_some(NameHit {
                    file: FileId(doc.chunk),
                    unit: UnitRef::Passage(PassageId(doc.chunk)),
                    score: score as f32,
                    every_word: false,
                })
            })
            .collect();
        hits.sort_by(|left, right| {
            right
                .score
                .total_cmp(&left.score)
                .then_with(|| left.file.cmp(&right.file))
        });
        hits.truncate(limit);
        Ok(hits.into())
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
            .filter(|context| ids.iter().any(|id| id.0 == context.unit.id()))
            .collect())
    }

    fn hydrate_files(&self, files: &[FileId]) -> Result<Vec<ChunkContext>, StoreError> {
        Ok(self
            .corpus
            .contexts()
            .into_iter()
            .filter(|context| files.contains(&FileId(context.unit.id())))
            .collect())
    }

    fn matching_files(&self, filter: &ResolvedFilter) -> Result<FileSet, StoreError> {
        Ok(FileSet::new(
            self.corpus
                .contexts()
                .iter()
                .filter(|context| {
                    let other = ResolvedFilter {
                        folder_chains: Vec::new(),
                        ..filter.clone()
                    };
                    below_folders(&context.path, &filter.folder_chains)
                        && document_matches(
                            &other,
                            &DocumentMetadata {
                                ext: &context.ext,
                                size: context.size,
                                modified_ns: context.modified_ns,
                                path: &context.path,
                            },
                        )
                })
                .map(|context| FileId(context.unit.id()))
                .collect(),
        ))
    }
}

/// The folders of the fake corpus, all directly below its root.
#[derive(Debug, Default)]
struct KnownFolders(Vec<&'static str>);

impl FolderNames for KnownFolders {
    fn find_folder(&self, names: &[&str]) -> Option<Vec<String>> {
        match names {
            [name] if self.0.contains(name) => Some(vec![(*name).to_string()]),
            _ => None,
        }
    }
}

/// Whether the path holds every chain below the root of the fake corpus.
fn below_folders(path: &str, chains: &[Vec<String>]) -> bool {
    let relative = path.trim_start_matches("C:/corpus/");
    let folders: Vec<&str> = relative.split('/').rev().skip(1).collect();
    chains
        .iter()
        .all(|chain| chain.iter().all(|name| folders.contains(&name.as_str())))
}

struct Fixture {
    corpus: Corpus,
    extensions: Vec<String>,
    folders: KnownFolders,
}

impl Fixture {
    fn new() -> Self {
        Self {
            corpus: Corpus::new(),
            extensions: vec!["pdf".into(), "docx".into()],
            folders: KnownFolders::default(),
        }
    }

    fn environment(&self) -> QueryEnvironment<'_> {
        QueryEnvironment {
            now_ns: Some(NOW),
            utc_offset_minutes: 0,
            extensions: &self.extensions,
            folders: Some(&self.folders),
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
                typing: false,
                query_vector: None,
                usual_difference: None,
                limit,
                filter: None,
                filter_support: seeky_core::FilterSupport::FULL,
                allowed_files: None,
                first_stage: FirstStage {
                    lexical: IndexState::Ready(&lexical),
                    filename: IndexState::Ready(&filename),
                    vector: IndexState::Off,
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

/// Keeps the queries that the names were asked for.
struct AskedNames<'a> {
    inner: FakeFilename<'a>,
    asked: Mutex<Vec<FilenameQuery>>,
}

impl FilenameIndex for AskedNames<'_> {
    fn descriptor(&self) -> &BackendDescriptor {
        self.inner.descriptor()
    }

    fn search(
        &self,
        query: &FilenameQuery,
        filter: UnitFilter<'_>,
        limit: usize,
    ) -> Result<NameAnswer, IndexError> {
        self.asked.lock().unwrap().push(query.clone());
        self.inner.search(query, filter, limit)
    }
}

#[test]
fn an_extension_word_is_evidence_for_files_of_that_type() {
    // SPEC-0010-R78: a typed extension is a word of the query, not a filter,
    // and the names get it as a concept. How a name has it is tested with the
    // table of names in `seeky-store`.
    let fixture = Fixture::new();
    let filename = AskedNames {
        inner: FakeFilename {
            corpus: &fixture.corpus,
        },
        asked: Mutex::new(Vec::new()),
    };
    let hydration = FakeHydration {
        corpus: &fixture.corpus,
    };
    let outcome = search_with_ranking_in(
        &SearchParameters {
            query: "contrato pdf",
            typing: false,
            query_vector: None,
            usual_difference: None,
            limit: 10,
            filter: None,
            filter_support: seeky_core::FilterSupport::FULL,
            allowed_files: None,
            first_stage: FirstStage {
                lexical: IndexState::Off,
                filename: IndexState::Ready(&filename),
                vector: IndexState::Off,
            },
            hydration: &hydration,
            dedupe_hydration: None,
            telemetry: false,
        },
        &RankingConfig::default(),
        None,
        &fixture.environment(),
    )
    .expect("router run");

    assert!(outcome.analysis.filters.is_none());
    assert!(!outcome.analysis.filename_like);
    let asked = filename.asked.lock().unwrap();
    let words: Vec<&str> = asked[0]
        .concepts
        .iter()
        .map(|concept| concept.word.as_str())
        .collect();
    assert_eq!(words, ["contrato", "pdf"]);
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
    let forms = outcome.analysis.concepts.iter().flat_map(|c| &c.forms);
    assert!(forms.into_iter().all(|form| form != "ext"));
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
        utc_offset_minutes: 0,
        extensions: &fixture.extensions,
        folders: Some(&fixture.folders),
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
    // SPEC-0002-R80: the list of this class has its line of text, made as the
    // Hybrid list makes it.
    assert!(events.contains(&("hybrid", RankingStage::Snippets, StageSwitch::Enabled)));
    assert!(outcome.hits.iter().all(|hit| !hit.snippet.is_empty()));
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
            typing: false,
            query_vector: None,
            usual_difference: None,
            limit: 10,
            filter: Some(&filter),
            filter_support: seeky_core::FilterSupport::FULL,
            allowed_files: Some(&allowed),
            first_stage: FirstStage {
                lexical: IndexState::Ready(&lexical),
                filename: IndexState::Ready(&filename),
                vector: IndexState::Off,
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
// R17: the inline filter acts before each retriever cuts its list
// ---------------------------------------------------------------------------

/// What one retriever was asked for: the files it may return, and its depth.
#[derive(Debug, PartialEq)]
struct Asked {
    retriever: &'static str,
    files: Option<Vec<FileId>>,
    limit: usize,
}

/// A fake backend that records each request and obeys its file set before the
/// depth cut, as a backend with pushdown does.
struct Recording<'a, I> {
    inner: I,
    log: &'a Mutex<Vec<Asked>>,
}

impl<I> Recording<'_, I> {
    fn take<H>(
        &self,
        retriever: &'static str,
        filter: UnitFilter<'_>,
        limit: usize,
        all: Vec<H>,
        file: impl Fn(&H) -> FileId,
    ) -> Vec<H> {
        let files = match filter {
            UnitFilter::All => None,
            UnitFilter::Files(files) => Some(files),
        };
        self.log.lock().expect("log").push(Asked {
            retriever,
            files: files.map(|files| files.ids().to_vec()),
            limit,
        });
        all.into_iter()
            .filter(|hit| files.is_none_or(|files| files.contains(file(hit))))
            .take(limit)
            .collect()
    }
}

impl LexicalIndex for Recording<'_, FakeLexical<'_>> {
    fn descriptor(&self) -> &BackendDescriptor {
        self.inner.descriptor()
    }

    fn search(
        &self,
        query: &LexicalQuery,
        filter: UnitFilter<'_>,
        limit: usize,
    ) -> Result<LexicalAnswer, IndexError> {
        let all = self
            .inner
            .search(query, UnitFilter::All, usize::MAX)?
            .passages;
        Ok(LexicalAnswer {
            passages: self.take("lexical", filter, limit, all, |hit| FileId(hit.unit.0)),
            by_start: Vec::new(),
            evidence: None,
        })
    }
}

impl FilenameIndex for Recording<'_, FakeFilename<'_>> {
    fn descriptor(&self) -> &BackendDescriptor {
        self.inner.descriptor()
    }

    fn search(
        &self,
        query: &FilenameQuery,
        filter: UnitFilter<'_>,
        limit: usize,
    ) -> Result<NameAnswer, IndexError> {
        let all = self.inner.search(query, UnitFilter::All, usize::MAX)?.files;
        Ok(self
            .take("filename", filter, limit, all, |hit| hit.file)
            .into())
    }
}

/// Ranks every passage in corpus order, whatever the query vector is.
struct OrderVector<'a> {
    corpus: &'a Corpus,
    space: VectorSpace,
}

impl VectorIndex for Recording<'_, OrderVector<'_>> {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.inner.corpus.descriptor
    }

    fn space(&self) -> &VectorSpace {
        &self.inner.space
    }

    fn search(
        &self,
        _query: &QueryVector<'_>,
        filter: UnitFilter<'_>,
        limit: usize,
    ) -> Result<Vec<Scored<UnitRef>>, IndexError> {
        let all = self
            .inner
            .corpus
            .docs
            .iter()
            .map(|doc| Scored {
                unit: UnitRef::Passage(PassageId(doc.chunk)),
                score: 1.0 / doc.chunk as f32,
            })
            .collect();
        Ok(
            self.take("dense", filter, limit, all, |hit: &Scored<UnitRef>| {
                FileId(hit.unit.id())
            }),
        )
    }
}

/// Four drafts that every retriever ranks above the one file that the filters
/// keep: a PDF of today in the folder `archive`.
fn filtered_fixture() -> Fixture {
    let today = NOW / NS_PER_DAY * NS_PER_DAY + 3_600 * 1_000_000_000;
    let draft = |chunk, doc| Doc {
        chunk,
        doc,
        title: "budget draft",
        ext: "docx",
        text: "budget draft",
        modified_ns: today - 40 * NS_PER_DAY,
    };
    let mut fixture = Fixture::new();
    fixture.corpus.docs = vec![
        draft(1, "drafts/one"),
        draft(2, "drafts/two"),
        draft(3, "drafts/three"),
        draft(4, "drafts/four"),
        Doc {
            chunk: 5,
            doc: "archive/target",
            title: "budget",
            ext: "pdf",
            text: "budget",
            modified_ns: today,
        },
    ];
    fixture.corpus.descriptor.supports_pushdown = true;
    fixture.folders = KnownFolders(vec!["archive", "drafts"]);
    fixture
}

/// The three recording backends over one corpus, writing to one log.
fn recorders<'a>(
    corpus: &'a Corpus,
    log: &'a Mutex<Vec<Asked>>,
) -> (
    Recording<'a, FakeLexical<'a>>,
    Recording<'a, FakeFilename<'a>>,
    Recording<'a, OrderVector<'a>>,
) {
    let space = VectorSpace {
        space_key: "order".into(),
        parity_group: "order".into(),
        modality: Modality::Text,
        dimension: 1,
        encoding: "f32le".into(),
        metric: Metric::Dot,
    };
    (
        Recording {
            inner: FakeLexical { corpus },
            log,
        },
        Recording {
            inner: FakeFilename { corpus },
            log,
        },
        Recording {
            inner: OrderVector { corpus, space },
            log,
        },
    )
}

#[test]
fn inline_filter_reaches_every_retriever_before_cap() {
    // SPEC-0010-R17: an inline filter reaches each retriever before its depth
    // cap, so the cap never fills with files that the filter then removes.
    const DEPTH: usize = 3;
    let fixture = filtered_fixture();
    let mut config = RankingConfig::default();
    config.candidate.filename = DEPTH;
    config.candidate.lexical = DEPTH;
    config.candidate.dense = DEPTH;
    let queries = ["budget ext:pdf", "budget in:archive", "budget hoje"];
    let mut seen = Vec::new();
    for query in queries {
        let log = Mutex::new(Vec::new());
        let (lexical, filename, vector) = recorders(&fixture.corpus, &log);
        let hydration = FakeHydration {
            corpus: &fixture.corpus,
        };
        let outcome = search_with_ranking_in(
            &SearchParameters {
                query,
                typing: false,
                query_vector: Some(&[1.0]),
                usual_difference: None,
                limit: 10,
                filter: None,
                filter_support: seeky_core::FilterSupport::FULL,
                allowed_files: None,
                first_stage: FirstStage {
                    lexical: IndexState::Ready(&lexical),
                    filename: IndexState::Ready(&filename),
                    vector: IndexState::Ready(&vector),
                },
                hydration: &hydration,
                dedupe_hydration: None,
                telemetry: false,
            },
            &config,
            None,
            &fixture.environment(),
        )
        .expect("filtered run");
        let mut asked = log.into_inner().expect("log");
        asked.sort_by_key(|request| request.retriever);
        seen.push((query, asked, top_ids(&outcome)));
    }
    let expected: Vec<_> = queries
        .iter()
        .map(|query| {
            let asked = ["dense", "filename", "lexical"]
                .map(|retriever| Asked {
                    retriever,
                    files: Some(vec![FileId(5)]),
                    limit: DEPTH,
                })
                .into_iter()
                .collect::<Vec<_>>();
            (*query, asked, vec![5])
        })
        .collect();
    assert_eq!(seen, expected);
}

/// Keeps what each emission of a progressive pass showed.
#[derive(Default)]
struct Shown(Vec<(usize, Option<FilterReport>)>);

impl EmissionObserver for Shown {
    fn emit(&mut self, payload: EmissionPayload) -> bool {
        self.0.push((payload.hits.len(), payload.filter));
        true
    }
}

#[test]
fn a_folder_behind_a_backend_without_file_sets_filters_after_the_cut() {
    // SPEC-0010-R17, R74, SPEC-0006-R22: one candidate cannot say which folder
    // holds it below its root, so the set of files of the store decides.
    let mut fixture = filtered_fixture();
    fixture.corpus.descriptor.supports_pushdown = false;
    let outcome = fixture.run(
        "budget in:archive",
        &RankingConfig::default(),
        &fixture.environment(),
    );
    assert_eq!(top_ids(&outcome), vec![5]);
    let report = outcome.filter.expect("filter report");
    assert_eq!(report.mode, seeky_core::FilterMode::Post);
    assert_eq!((report.matched, report.returned), (1, 1));
}

/// Counts how often the pass asked for the vector of the query.
struct AskedForVector(usize);

impl DenseQuerySource for AskedForVector {
    fn dense_query(&mut self) -> Option<DenseQuery> {
        self.0 += 1;
        Some(DenseQuery {
            vector: vec![1.0],
            timing: None,
            usual_difference: None,
        })
    }
}

#[test]
fn a_typed_filter_that_no_file_passes_searches_nothing() {
    // SPEC-0010-R17: the set of files is made before the first list. When it
    // is empty, no index and no model is asked, and the list is empty.
    let fixture = filtered_fixture();
    let docx_only = ResolvedFilter {
        extensions: vec!["docx".into()],
        ..ResolvedFilter::default()
    };
    let drafts = FileSet::new((1..=4).map(FileId).collect());
    // No file passes the typed filter; none passes both the typed filter and
    // the filter of the screen.
    let cases = [
        ("budget ext:pdf in:drafts", None),
        ("+budget ext:pdf in:drafts", None),
        ("budget ext:pdf", Some((&docx_only, &drafts))),
    ];
    for (query, screen) in cases {
        let log = Mutex::new(Vec::new());
        let (lexical, filename, vector) = recorders(&fixture.corpus, &log);
        let hydration = FakeHydration {
            corpus: &fixture.corpus,
        };
        let mut shown = Shown::default();
        let mut model = AskedForVector(0);
        search_with_ranking_progressive_in(
            &SearchParameters {
                query,
                typing: false,
                query_vector: None,
                usual_difference: None,
                limit: 10,
                filter: screen.map(|(filter, _)| filter),
                filter_support: seeky_core::FilterSupport::FULL,
                allowed_files: screen.map(|(_, files)| files),
                first_stage: FirstStage {
                    lexical: IndexState::Ready(&lexical),
                    filename: IndexState::Ready(&filename),
                    vector: IndexState::Ready(&vector),
                },
                hydration: &hydration,
                dedupe_hydration: None,
                telemetry: false,
            },
            &RankingConfig::default(),
            None,
            &fixture.environment(),
            &RerankWiring::none(),
            &SnippetWiring::none(),
            &mut ProgressiveOptions {
                observer: &mut shown,
                dense: &mut model,
                stop_after: None,
                started: Instant::now(),
                handoff: None,
            },
        )
        .expect("filtered run");
        assert_eq!(log.into_inner().expect("log"), Vec::new(), "{query}");
        assert_eq!(model.0, 0, "{query}");
        assert!(!shown.0.is_empty(), "{query}");
        for (hits, report) in shown.0 {
            assert_eq!(hits, 0, "{query}");
            let report = report.expect("filter report");
            assert_eq!(report.mode, seeky_core::FilterMode::Pushdown, "{query}");
            assert_eq!(
                (report.examined, report.matched, report.returned),
                (0, 0, 0),
                "{query}"
            );
            assert!(!report.possibly_incomplete, "{query}");
        }
    }
}

/// The hydration of a corpus whose typed filter lets `passing` files pass, with
/// a count of what the pass asked.
struct LargeSet<'a> {
    inner: FakeHydration<'a>,
    passing: i64,
    sets_made: AtomicUsize,
    passages_read: AtomicUsize,
}

impl Hydration for LargeSet<'_> {
    fn hydrate(&self, ids: &[PassageId]) -> Result<Vec<ChunkContext>, StoreError> {
        self.passages_read.fetch_add(ids.len(), Ordering::Relaxed);
        self.inner.hydrate(ids)
    }

    fn hydrate_files(&self, files: &[FileId]) -> Result<Vec<ChunkContext>, StoreError> {
        self.inner.hydrate_files(files)
    }

    fn matching_files(&self, _filter: &ResolvedFilter) -> Result<FileSet, StoreError> {
        self.sets_made.fetch_add(1, Ordering::Relaxed);
        Ok(FileSet::new((1..=self.passing).map(FileId).collect()))
    }
}

#[test]
fn a_typed_filter_costs_what_a_filter_of_the_screen_costs() {
    // SPEC-0010-R17: 40,000 of 50,000 files pass. Typed or from the screen,
    // each index is asked once with the same set and the same depth, the same
    // passages are read, and the set is made once.
    const PASSING: i64 = 40_000;
    let fixture = filtered_fixture();
    let pdf = ResolvedFilter {
        extensions: vec!["pdf".into()],
        ..ResolvedFilter::default()
    };
    let screen_set = FileSet::new((1..=PASSING).map(FileId).collect());
    let run = |query: &str, screen: Option<&ResolvedFilter>| {
        let log = Mutex::new(Vec::new());
        let (lexical, filename, vector) = recorders(&fixture.corpus, &log);
        let hydration = LargeSet {
            inner: FakeHydration {
                corpus: &fixture.corpus,
            },
            passing: PASSING,
            sets_made: AtomicUsize::new(0),
            passages_read: AtomicUsize::new(0),
        };
        let outcome = search_with_ranking_in(
            &SearchParameters {
                query,
                typing: false,
                query_vector: Some(&[1.0]),
                usual_difference: None,
                limit: 10,
                filter: screen,
                filter_support: seeky_core::FilterSupport::FULL,
                allowed_files: screen.map(|_| &screen_set),
                first_stage: FirstStage {
                    lexical: IndexState::Ready(&lexical),
                    filename: IndexState::Ready(&filename),
                    vector: IndexState::Ready(&vector),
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
        let mut asked = log.into_inner().expect("log");
        asked.sort_by_key(|request| request.retriever);
        (
            asked,
            hydration.sets_made.into_inner(),
            hydration.passages_read.into_inner(),
            top_ids(&outcome),
        )
    };
    let (typed_asked, typed_sets, typed_read, typed_ids) = run("budget ext:pdf", None);
    let (screen_asked, screen_sets, screen_read, screen_ids) = run("budget", Some(&pdf));

    assert_eq!(typed_asked, screen_asked);
    assert_eq!(typed_asked.len(), 3);
    for asked in &typed_asked {
        assert_eq!(asked.files.as_ref().map(Vec::len), Some(40_000));
    }
    // The engine makes the set of a screen filter before the pass, once too.
    assert_eq!((typed_sets, screen_sets), (1, 0));
    assert_eq!(typed_read, screen_read);
    assert_eq!(typed_ids, screen_ids);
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
            // `ext:` narrows the files; it makes no search for names (R16).
            query: "budget ext:pdf",
            language: "en",
            category: "filter",
            class: QueryClass::Mixed,
        },
        Case {
            query: "report ext:docx",
            language: "en",
            category: "filter",
            class: QueryClass::Mixed,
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
