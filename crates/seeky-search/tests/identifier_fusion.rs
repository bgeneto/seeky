//! Identifier-bearing ordering tests (SPEC-0010-R15, R19; WP-4.2).
//!
//! The post-R58 B1 run on `sdc-v1` dev regressed `exact_identifier`
//! (−7.36 points), `known_item` (−3.85) and the non-Latin slice (−16.0) while
//! recall@100 stayed identical
//! (`docs/benchmarks/results/2026-11-30-b1/report.md` §3.2). Every one of
//! those SDC queries is identifier-bearing (a code such as `FR-2024-1242` or
//! `CT-2019-01291`), so the analyzer assigns the `Identifier` class: the pass
//! stops at Hybrid, never reranks, and never runs MMR
//! (`identifier_class_stops_before_refined_and_never_reranks` in
//! `query_router.rs`). The regression is therefore a **fusion contribution**
//! effect, not MMR: the lexical retriever used to receive every folded key as
//! an optional `OR` prefix term, so the exact identifier matched only one more
//! term than the common ones, and a document with a rank-1 filename hit (the
//! as-built matcher orders by recency) and a rank-1 lexical noise hit
//! accumulated more reciprocal-rank mass than the exact match.
//!
//! These tests pin the repair: an identifier-bearing query requires its
//! identifier tokens, so no document that fails the constraint can outrank the
//! exact match. Retrieval uses fake, text-aware backends (no store, model, or
//! PDFium); every fixture is synthetic.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use seeky_core::{
    BackendDescriptor, ChunkContext, Emission, FileId, FilenameIndex, FilenameQuery, Hydration,
    IdentifierContext, IndexError, IndexKind, LexicalIndex, LexicalQuery, Metric, Modality,
    PassageId, QueryClass, QueryVector, RankingConfig, RankingEvent, RankingStage, Scored,
    StageSwitch, StoreError, UnitFilter, UnitRef, VectorIndex, VectorSpace,
};
use seeky_search::{
    FirstStage, QueryEnvironment, RankingOutcome, SearchParameters, search_with_ranking_in,
};
use std::sync::Mutex;

const NOW: i64 = 1_795_966_200_000_000_000;
const NS_PER_DAY: i64 = 86_400_000_000_000;

/// One synthetic document.
#[derive(Clone)]
struct Doc {
    chunk: i64,
    doc: String,
    title: String,
    ext: String,
    text: String,
    modified_ns: i64,
}

impl Doc {
    fn new(chunk: i64, doc: &str, title: &str, ext: &str, text: &str, modified_ns: i64) -> Self {
        Self {
            chunk,
            doc: doc.into(),
            title: title.into(),
            ext: ext.into(),
            text: text.into(),
            modified_ns,
        }
    }
}

/// A deterministic corpus shared by every test.
struct Corpus {
    docs: Vec<Doc>,
    descriptor: BackendDescriptor,
}

impl Corpus {
    fn new(docs: Vec<Doc>) -> Self {
        Self {
            docs,
            descriptor: BackendDescriptor {
                kind: IndexKind::Lexical,
                backend: "fake-identifier",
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
                doc_id: doc.doc.clone(),
                title: doc.title.clone(),
                path: format!("C:/corpus/{}.{}", doc.doc, doc.ext),
                ext: doc.ext.clone(),
                text: doc.text.clone(),
                page: None,
                start: 0,
                end: doc.text.chars().count() as i64,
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

fn folded_tokens(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// The terms of one `OR` group, as `(token, prefix)` pairs.
fn or_terms(group: &str) -> Vec<(String, bool)> {
    group
        .trim()
        .trim_start_matches('(')
        .trim_end_matches(')')
        .split(" OR ")
        .filter_map(|term| {
            let term = term.trim();
            let prefix = term.ends_with('*');
            let token = term.trim_end_matches('*').trim_matches('"');
            (!token.is_empty()).then(|| (token.to_string(), prefix))
        })
        .collect()
}

/// Split an FTS5-like query into the groups that must all be satisfied.
fn required_groups(text: &str) -> Vec<Vec<(String, bool)>> {
    text.split(" AND ").map(or_terms).collect()
}

fn occurrences(tokens: &[String], term: &str, prefix: bool) -> usize {
    tokens
        .iter()
        .filter(|token| {
            if prefix {
                token.starts_with(term)
            } else {
                token.as_str() == term
            }
        })
        .count()
}

/// A lexical backend that implements the two query shapes the pipeline emits:
/// the as-built `OR` of optional prefix terms and the identifier `AND` of exact
/// terms. It scores by matching occurrences, so a noise document that repeats a
/// common term outranks the exact match under the `OR` form — the diagnosed
/// failure.
struct FakeLexical {
    corpus: Corpus,
    last_query: Mutex<Option<String>>,
}

impl FakeLexical {
    fn new(corpus: Corpus) -> Self {
        Self {
            corpus,
            last_query: Mutex::new(None),
        }
    }

    fn last_query(&self) -> Option<String> {
        self.last_query
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl LexicalIndex for FakeLexical {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.corpus.descriptor
    }

    fn search(
        &self,
        query: &LexicalQuery,
        _filter: UnitFilter<'_>,
        limit: usize,
    ) -> Result<Vec<Scored<PassageId>>, IndexError> {
        *self
            .last_query
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(query.text.clone());
        let groups = required_groups(&query.text);
        let mut hits: Vec<Scored<PassageId>> = self
            .corpus
            .docs
            .iter()
            .filter_map(|doc| {
                let tokens = folded_tokens(&doc.text);
                let mut score = 0;
                for group in &groups {
                    let group_score: usize = group
                        .iter()
                        .map(|(term, prefix)| occurrences(&tokens, term, *prefix))
                        .sum();
                    if group_score == 0 {
                        return None;
                    }
                    score += group_score;
                }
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

/// The as-built filename matcher: a boolean substring `OR` ordered by whole
/// modified seconds descending (an order that carries no name similarity).
struct FakeFilename {
    corpus: Corpus,
}

impl FilenameIndex for FakeFilename {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.corpus.descriptor
    }

    fn search(
        &self,
        query: &FilenameQuery,
        _filter: UnitFilter<'_>,
        limit: usize,
    ) -> Result<Vec<Scored<FileId>>, IndexError> {
        let wanted = folded_tokens(&query.text);
        let mut docs: Vec<&Doc> = self
            .corpus
            .docs
            .iter()
            .filter(|doc| {
                let title = doc.title.to_lowercase();
                wanted
                    .iter()
                    .filter(|term| term.chars().count() >= 2)
                    .any(|term| title.contains(term.as_str()))
            })
            .collect();
        docs.sort_by(|left, right| {
            right
                .modified_ns
                .cmp(&left.modified_ns)
                .then_with(|| left.title.cmp(&right.title))
                .then_with(|| left.chunk.cmp(&right.chunk))
        });
        Ok(docs
            .iter()
            .take(limit)
            .enumerate()
            .map(|(position, doc)| Scored {
                unit: FileId(doc.chunk),
                score: 1.0 / (position as f32 + 1.0),
            })
            .collect())
    }
}

struct FakeHydration {
    corpus: Corpus,
}

/// Deterministic dense ranking returning a fixed ordered list of passage hits.
struct FakeVector {
    descriptor: BackendDescriptor,
    space: VectorSpace,
    hits: Vec<Scored<UnitRef>>,
}

impl FakeVector {
    fn new(hits: Vec<Scored<UnitRef>>) -> Self {
        Self {
            descriptor: BackendDescriptor {
                kind: IndexKind::Vector,
                backend: "fake-vector",
                backend_version: 1,
                build_key: "bk".into(),
                supports_pushdown: false,
            },
            space: VectorSpace {
                space_key: "fake-space".into(),
                parity_group: "pg".into(),
                modality: Modality::Text,
                dimension: 2,
                encoding: "f32le".into(),
                metric: Metric::Dot,
            },
            hits,
        }
    }
}

impl VectorIndex for FakeVector {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.descriptor
    }

    fn space(&self) -> &VectorSpace {
        &self.space
    }

    fn search(
        &self,
        _query: &QueryVector<'_>,
        _filter: UnitFilter<'_>,
        limit: usize,
    ) -> Result<Vec<Scored<UnitRef>>, IndexError> {
        Ok(self.hits.iter().take(limit).copied().collect())
    }
}

impl Hydration for FakeHydration {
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
    lexical: FakeLexical,
    filename: FakeFilename,
    hydration: FakeHydration,
}

impl Fixture {
    fn new(docs: Vec<Doc>) -> Self {
        Self {
            lexical: FakeLexical::new(Corpus::new(docs.clone())),
            filename: FakeFilename {
                corpus: Corpus::new(docs.clone()),
            },
            hydration: FakeHydration {
                corpus: Corpus::new(docs),
            },
        }
    }

    fn run(&self, query: &str, config: &RankingConfig) -> RankingOutcome {
        self.run_with_vector(query, config, None)
    }

    fn run_with_vector(
        &self,
        query: &str,
        config: &RankingConfig,
        vector: Option<&dyn VectorIndex>,
    ) -> RankingOutcome {
        let query_vec = [1.0_f32, 0.0];
        let (query_vector, dense_depth) = if vector.is_some() {
            (Some(query_vec.as_slice()), 200)
        } else {
            (None, 0)
        };
        search_with_ranking_in(
            &SearchParameters {
                query,
                query_vector,
                limit: 10,
                candidate_depths: seeky_core::CandidateDepths {
                    filename: 40,
                    lexical: 80,
                    dense: dense_depth,
                },
                filter: None,
                filter_support: seeky_core::FilterSupport::FULL,
                allowed_files: None,
                first_stage: FirstStage {
                    lexical: Some(&self.lexical),
                    filename: Some(&self.filename),
                    vector,
                },
                hydration: &self.hydration,
                dedupe_hydration: None,
                telemetry: false,
            },
            config,
            None,
            &QueryEnvironment::default(),
        )
        .expect("identifier run")
    }
}

fn top_ids(outcome: &RankingOutcome) -> Vec<i64> {
    outcome.hits.iter().map(|hit| hit.chunk_id).collect()
}

fn today(offset_days: i64) -> i64 {
    NOW / NS_PER_DAY * NS_PER_DAY - offset_days * NS_PER_DAY
}

/// The identifier fixture: the exact document has the identifier in its body,
/// while two newer documents repeat the common tokens and carry filename hits.
fn identifier_corpus() -> Vec<Doc> {
    vec![
        Doc::new(
            1,
            "doc-notes-fr-01242",
            "fr notes de reunion",
            "md",
            "compte rendu reference fr-2024-1242 du service",
            today(1),
        ),
        Doc::new(
            2,
            "doc-notes-fr-06912",
            "fr 2024 notes",
            "md",
            "fr 2024 2024 2024 fr 2024 synthese",
            today(0),
        ),
        Doc::new(
            3,
            "doc-notes-fr-04257",
            "2024 notes",
            "md",
            "fr 2024 resume trimestriel",
            today(2),
        ),
        Doc::new(
            4,
            "doc-notes-el-01590",
            "σημειωσεις",
            "md",
            "αριθμός 2024 σημειώσεις",
            today(3),
        ),
    ]
}

/// The regression the post-R58 B1 run exposed: the exact identifier document is
/// not the fused #1 because the optional `OR` lets the recency-ordered filename
/// channel outvote it. The recorded query text is the failing-first assertion:
/// before the repair it was `"fr"* OR "2024"* OR "1242"*`.
#[test]
fn exact_identifier_orders_the_exact_match_first() {
    // SPEC-0010-R15, R19.
    let fixture = Fixture::new(identifier_corpus());
    let outcome = fixture.run("FR-2024-1242", &RankingConfig::default());
    assert_eq!(outcome.analysis.class, QueryClass::Identifier);
    assert_eq!(
        fixture.lexical.last_query(),
        Some("\"fr\" AND \"2024\" AND \"1242\"".to_string()),
        "the identifier tokens must be required, not optional"
    );
    assert_eq!(
        top_ids(&outcome).first().copied(),
        Some(1),
        "the exact identifier document must rank first: {:?}",
        top_ids(&outcome)
    );
}

/// A known-item title with an embedded code is an `Identifier` query too, so the
/// same fusion dilution moved it from #1 to #3 on `sdc-v1` dev.
#[test]
fn known_item_with_an_identifier_orders_the_item_first() {
    // SPEC-0010-R15, R19.
    let fixture = Fixture::new(vec![
        Doc::new(
            1,
            "doc-contracts-pt-01291",
            "contrato de prestacao de servicos cooperativa delta ct-2019-01291",
            "pdf",
            "documento contrato de prestacao de servicos cooperativa delta ct-2019-01291 assinado",
            today(1),
        ),
        Doc::new(
            2,
            "doc-contracts-pt-00421",
            "contrato de prestacao de servicos cooperativa delta",
            "pdf",
            "documento contrato de prestacao de servicos cooperativa delta documento contrato de prestacao de servicos cooperativa delta",
            today(0),
        ),
    ]);
    let query = "documento Contrato de Prestação de Serviços — Cooperativa Delta CT-2019-01291";
    let mut config = RankingConfig::default();
    config.query.identifier_context = IdentifierContext::Required;
    let outcome = fixture.run(query, &config);
    assert_eq!(outcome.analysis.class, QueryClass::Identifier);
    // Diagnosis guard: an identifier query never reaches MMR, so the regression
    // cannot be the diversity floor (it is the fusion dilution above).
    assert!(
        outcome.events.iter().any(|event| matches!(
            event,
            RankingEvent::Stage(stage)
                if stage.emission == Emission::Refined
                    && stage.stage == RankingStage::Diversify
                    && stage.switch == StageSwitch::SkippedByQueryClass
        )),
        "the identifier budget must skip MMR"
    );
    let recorded = fixture.lexical.last_query().expect("lexical query");
    assert!(
        recorded.ends_with("AND (\"ct\" AND \"2019\" AND \"01291\")"),
        "the code must be a required group: {recorded}"
    );
    assert_eq!(top_ids(&outcome).first().copied(), Some(1));
}

/// The non-Latin slice's largest losses are the Japanese identifier and
/// known-item queries; folding keeps the script intact (R13), so the repair is
/// the same requirement, not a tokenizer change.
#[test]
fn non_latin_identifier_keeps_the_exact_match_first() {
    // SPEC-0010-R15; vision P5 (multilingual-first).
    let fixture = Fixture::new(vec![
        Doc::new(
            1,
            "doc-notes-ja-00869",
            "概要レポート ja-2022-0869",
            "md",
            "概要レポート ja-2022-0869 技術ノート",
            today(1),
        ),
        Doc::new(
            2,
            "doc-notes-ja-03014",
            "概要レポート ja 2022 まとめ",
            "md",
            "概要レポート ja 2022 まとめ 概要レポート ja 2022 まとめ 概要レポート",
            today(0),
        ),
    ]);
    let mut config = RankingConfig::default();
    config.query.identifier_context = IdentifierContext::Required;
    let outcome = fixture.run("概要レポート JA-2022-0869", &config);
    assert_eq!(outcome.analysis.class, QueryClass::Identifier);
    assert_eq!(
        fixture.lexical.last_query(),
        Some("(\"概要レポート\"*) AND (\"ja\" AND \"2022\" AND \"0869\")".to_string())
    );
    assert_eq!(top_ids(&outcome).first().copied(), Some(1));
}

/// Property (R15, §5.7): no document that fails the identifier constraint may
/// outrank the exact match, however deep the noise tail is.
#[test]
fn identifier_ranking_keeps_non_exact_documents_behind() {
    // SPEC-0010-R15.
    let mut docs = identifier_corpus();
    let mut state = 0x05ee_d1de_u64;
    for index in 0..24_i64 {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        let repeats = 1 + (state >> 33) % 4;
        let text = match (state >> 40) % 3 {
            0 => "fr 2024 ".repeat(repeats as usize),
            1 => "fr synthese ".repeat(repeats as usize),
            _ => "2024 resume ".repeat(repeats as usize),
        };
        let title = if (state >> 44).is_multiple_of(2) {
            "fr 2024 notes"
        } else {
            "synthese"
        };
        docs.push(Doc::new(
            100 + index,
            "doc-noise",
            title,
            "md",
            &text,
            today(-index),
        ));
    }
    let fixture = Fixture::new(docs);
    let outcome = fixture.run("FR-2024-1242", &RankingConfig::default());
    let target = outcome
        .hits
        .iter()
        .find(|hit| hit.chunk_id == 1)
        .expect("the exact match is returned");
    assert_eq!(top_ids(&outcome).first().copied(), Some(1));
    for hit in &outcome.hits {
        if hit.chunk_id == 1 {
            continue;
        }
        assert!(
            hit.score <= target.score + 1e-9,
            "a non-exact document (chunk {}) outranked the exact match",
            hit.chunk_id
        );
    }
}

/// The v1 lexical form is unchanged for a query the router does not classify as
/// identifier-bearing, so the goldens and the as-built ordering stand.
#[test]
fn non_identifier_query_keeps_the_v1_or_form() {
    // SPEC-0010-R13.
    let fixture = Fixture::new(identifier_corpus());
    let outcome = fixture.run("synthese 2024", &RankingConfig::default());
    assert_ne!(outcome.analysis.class, QueryClass::Identifier);
    assert_eq!(
        fixture.lexical.last_query(),
        Some("\"synthese\"* OR \"2024\"*".to_string())
    );
}

/// SPEC-0010-R15, R42 (ADR-0083 S2.2): for an identifier query, an exact
/// lexical match at lexical rank r <= 3 must outrank a noise document surfaced
/// only by dense #1 + filename #1 whenever `w_l / (60 + r) > (1 + w_f) / 61`.
#[test]
fn identifier_lexical_match_outranks_dense_plus_filename_noise() {
    // Doc 10 and 11 match FR-2024-1242 with higher term frequency so doc 1
    // lands at lexical rank 3 (worst case of r <= 3), while doc 2 fails the
    // identifier constraint but sits at dense #1 AND filename #1 (newest title
    // matching `2024`).
    let docs = vec![
        Doc::new(
            10,
            "doc-exact-a",
            "archive-a",
            "txt",
            "FR-2024-1242 FR-2024-1242 FR-2024-1242",
            today(20),
        ),
        Doc::new(
            11,
            "doc-exact-b",
            "archive-b",
            "txt",
            "FR-2024-1242 FR-2024-1242",
            today(19),
        ),
        Doc::new(
            1,
            "doc-exact-c",
            "archive-c",
            "txt",
            "FR-2024-1242",
            today(18),
        ),
        Doc::new(
            2,
            "doc-dense-filename-noise",
            "FR-2024 summary",
            "txt",
            "Annual summary report for 2024 without the exact code",
            today(0),
        ),
    ];
    let fixture = Fixture::new(docs);
    let vector = FakeVector::new(vec![Scored {
        unit: UnitRef::Passage(PassageId(2)),
        score: 0.99,
    }]);

    // Under the ADR-0054 weights (lexical 1.0, dense 1.0, filename 0.1), the
    // dense #1 + filename #1 noise document (`1.1 / 61`) beats the exact lexical
    // match (`1.0 / 63` at rank 3 and even `1.0 / 61` at rank 1).
    let mut old_cfg = RankingConfig::default();
    old_cfg.fusion.class_weights.identifier.lexical = 1.0;
    old_cfg.fusion.class_weights.identifier.dense = 1.0;
    old_cfg.fusion.class_weights.identifier.filename = 0.1;
    let old_outcome = fixture.run_with_vector("FR-2024-1242", &old_cfg, Some(&vector));
    assert_eq!(old_outcome.analysis.class, QueryClass::Identifier);
    assert_eq!(
        top_ids(&old_outcome).first().copied(),
        Some(2),
        "baseline 1.0/1.0/0.1 lets dense #1 + filename #1 beat exact lexical"
    );

    // Every S2.2 grid point satisfies `w_l / (60 + r) > (1 + w_f) / 61` for
    // r <= 3, so all three exact lexical matches (ranks 1..=3) must outrank
    // the dense #1 + filename #1 noise document end-to-end.
    for w_l in [2.0_f64, 3.0, 4.0] {
        for w_f in [0.1_f64, 0.25, 0.5] {
            assert!(
                w_l / 63.0 > (1.0 + w_f) / 61.0,
                "grid point ({w_l}, {w_f}) must satisfy the S2.2 invariant at r = 3"
            );
            let mut cfg = RankingConfig::default();
            cfg.fusion.class_weights.identifier.lexical = w_l;
            cfg.fusion.class_weights.identifier.dense = 1.0;
            cfg.fusion.class_weights.identifier.filename = w_f;
            let outcome = fixture.run_with_vector("FR-2024-1242", &cfg, Some(&vector));
            let ids = top_ids(&outcome);
            let pos = |chunk: i64| {
                ids.iter()
                    .position(|id| *id == chunk)
                    .expect("chunk ranked")
            };
            assert!(
                pos(1) < pos(2),
                "lexical={w_l}, filename={w_f}: lexical rank-3 exact match (pos {}) must beat dense+filename noise (pos {})",
                pos(1),
                pos(2)
            );
        }
    }
}
