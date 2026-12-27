//! Identifier-bearing ordering tests (SPEC-0010-R15, R19, R88; WP-4.2).
//!
//! The post-R58 B1 run on `sdc-v1` dev regressed `exact_identifier`
//! (−7.36 points), `known_item` (−3.85) and the non-Latin slice (−16.0) while
//! recall@100 stayed identical
//! (`docs/benchmarks/results/2026-11-30-b1/report.md` §3.2): documents with the
//! common parts of a code, or with a name match, stood before the document that
//! has the code. These tests keep that repaired: the files with the code come
//! first (R88). Retrieval uses fake, text-aware backends (no store, model, or
//! PDFium); every fixture is synthetic.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use seeky_core::{
    BackendDescriptor, ChunkContext, Concept, Emission, FileId, FilenameIndex, FilenameQuery,
    Hydration, IndexError, IndexKind, LexicalAnswer, LexicalIndex, LexicalQuery, Metric, Modality,
    NameAnswer, NameHit, PassageId, QueryClass, QueryVector, RankingConfig, RankingEvent,
    RankingStage, Scored, StageSwitch, StoreError, TextCounts, TextEvidence, UnitFilter, UnitPlace,
    UnitRef, VectorIndex, VectorSpace,
};
use seeky_search::{
    FirstStage, IndexState, QueryEnvironment, RankingOutcome, SearchParameters,
    search_with_ranking_in,
};
use std::sync::{Arc, Mutex};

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
                unit: UnitRef::Passage(PassageId(doc.chunk)),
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

/// A lexical backend that reads a query as the full text does (ADR-0109): every
/// word is an optional prefix, and a query with a code needs one of its codes,
/// and with `Required` one of the other words too. It scores by matching
/// occurrences, so a noise document that repeats a common term outranks the
/// exact match when nothing is required — the diagnosed failure.
struct FakeLexical {
    corpus: Corpus,
    last_query: Mutex<Option<LexicalQuery>>,
}

impl FakeLexical {
    fn new(corpus: Corpus) -> Self {
        Self {
            corpus,
            last_query: Mutex::new(None),
        }
    }

    fn last_query(&self) -> Option<LexicalQuery> {
        self.last_query
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

/// How often a text has a concept: a code as all of its parts, another word
/// also by its start.
fn count(concept: &Concept, tokens: &[String]) -> u32 {
    let first = &concept.forms[0];
    let found = if concept.kind.is_code() {
        let counts: Vec<usize> = folded_tokens(first)
            .iter()
            .map(|part| occurrences(tokens, part, false))
            .collect();
        if counts.contains(&0) {
            0
        } else {
            counts.iter().sum()
        }
    } else {
        occurrences(tokens, first, true)
    };
    u32::try_from(found).unwrap_or(u32::MAX)
}

/// The counts of the words of one query, for the score (SPEC-0006-R76). Each
/// document is one file with one passage.
struct FakeEvidence {
    docs: Vec<Doc>,
    concepts: Vec<Concept>,
}

impl TextEvidence for FakeEvidence {
    fn counts(
        &self,
        passages: &[PassageId],
        files: &[FileId],
        _reader: &dyn Hydration,
    ) -> Result<TextCounts, IndexError> {
        let texts: Vec<Vec<String>> = self
            .docs
            .iter()
            .map(|doc| folded_tokens(&doc.text))
            .collect();
        let tokens_of = |id: i64| {
            let at = self.docs.iter().position(|doc| doc.chunk == id);
            at.map_or(&[][..], |at| texts[at].as_slice())
        };
        let row = |id: i64| {
            let tokens = tokens_of(id);
            self.concepts
                .iter()
                .map(move |concept| count(concept, tokens))
        };
        Ok(TextCounts {
            passages: self.docs.len() as u64,
            average_tokens: texts.iter().map(Vec::len).sum::<usize>() as f64 / texts.len() as f64,
            with: self
                .concepts
                .iter()
                .map(|concept| {
                    let with = texts.iter().filter(|text| count(concept, text) > 0);
                    Some(with.count() as u64)
                })
                .collect(),
            tokens: passages
                .iter()
                .map(|id| u32::try_from(tokens_of(id.0).len()).ok())
                .collect(),
            in_passages: passages.iter().flat_map(|id| row(id.0)).collect(),
            file_passages: files.iter().map(|_| 1).collect(),
            in_files: files.iter().flat_map(|file| row(file.0)).collect(),
        })
    }
}

/// The word of each concept as typed, folded.
fn asked(query: &LexicalQuery) -> Vec<&str> {
    query
        .concepts
        .iter()
        .map(|concept| concept.forms[0].as_str())
        .collect()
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
    ) -> Result<LexicalAnswer, IndexError> {
        *self
            .last_query
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(query.clone());
        let mut hits: Vec<Scored<PassageId>> = self
            .corpus
            .docs
            .iter()
            .filter_map(|doc| {
                let tokens = folded_tokens(&doc.text);
                let score: u32 = query
                    .concepts
                    .iter()
                    .map(|concept| count(concept, &tokens))
                    .sum();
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
            evidence: Some(Arc::new(FakeEvidence {
                docs: self.corpus.docs.clone(),
                concepts: query.concepts.clone(),
            })),
        })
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
    ) -> Result<NameAnswer, IndexError> {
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
            .map(|(position, doc)| NameHit {
                file: FileId(doc.chunk),
                unit: UnitRef::Passage(PassageId(doc.chunk)),
                score: 1.0 / (position as f32 + 1.0),
            })
            .collect::<Vec<_>>()
            .into())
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
            .filter(|context| ids.iter().any(|id| id.0 == context.unit.id()))
            .collect())
    }

    fn hydrate_files(&self, _files: &[FileId]) -> Result<Vec<ChunkContext>, StoreError> {
        Ok(Vec::new())
    }

    fn places(&self, units: &[UnitRef]) -> Result<Vec<UnitPlace>, StoreError> {
        Ok(units
            .iter()
            .map(|&unit| UnitPlace {
                unit,
                file: FileId(unit.id()),
                ordinal: 0,
                rel_path: format!("{}.txt", unit.id()),
                text_hash: None,
            })
            .collect())
    }

    fn matching_files(
        &self,
        _filter: &seeky_core::ResolvedFilter,
    ) -> Result<seeky_core::FileSet, StoreError> {
        Ok(seeky_core::FileSet::default())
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
        let query_vector = vector.is_some().then_some(query_vec.as_slice());
        search_with_ranking_in(
            &SearchParameters {
                query,
                typing: false,
                query_vector,
                usual_difference: None,
                limit: 10,
                filter: None,
                filter_support: seeky_core::FilterSupport::FULL,
                allowed_files: None,
                first_stage: FirstStage {
                    lexical: IndexState::Ready(&self.lexical),
                    filename: IndexState::Ready(&self.filename),
                    vector: vector.map_or(IndexState::Off, IndexState::Ready),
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

/// The regression the post-R58 B1 run exposed. Before the repair every part of
/// the code was an optional word of its own.
#[test]
fn exact_identifier_orders_the_exact_match_first() {
    // SPEC-0010-R15, R19.
    let fixture = Fixture::new(identifier_corpus());
    let outcome = fixture.run("FR-2024-1242", &RankingConfig::default());
    assert_eq!(outcome.analysis.class, QueryClass::Identifier);
    let recorded = fixture.lexical.last_query().expect("lexical query");
    assert_eq!(asked(&recorded), ["fr 2024 1242"]);
    assert!(
        recorded.concepts[0].kind.is_code(),
        "the identifier is one code"
    );
    assert_eq!(
        top_ids(&outcome).first().copied(),
        Some(1),
        "the exact identifier document must rank first: {:?}",
        top_ids(&outcome)
    );
}

/// A known-item title with an embedded code is an `Identifier` query too.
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
    let outcome = fixture.run(query, &RankingConfig::default());
    assert_eq!(outcome.analysis.class, QueryClass::Identifier);
    // An identifier query skips the Refined stages.
    assert!(
        outcome.events.iter().any(|event| matches!(
            event,
            RankingEvent::Stage(stage)
                if stage.emission == Emission::Refined
                    && stage.stage == RankingStage::Snippets
                    && stage.switch == StageSwitch::SkippedByQueryClass
        )),
        "the identifier budget must skip the Refined snippets"
    );
    let recorded = fixture.lexical.last_query().expect("lexical query");
    assert!(
        recorded
            .concepts
            .iter()
            .any(|concept| concept.kind.is_code() && concept.forms[0] == "ct 2019 01291"),
        "the code must be one concept: {recorded:?}"
    );
    assert_eq!(top_ids(&outcome).first().copied(), Some(1));
}

/// The non-Latin slice's largest losses were the Japanese identifier and
/// known-item queries; folding keeps the script intact (R13).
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
    let outcome = fixture.run("概要レポート JA-2022-0869", &RankingConfig::default());
    assert_eq!(outcome.analysis.class, QueryClass::Identifier);
    let recorded = fixture.lexical.last_query().expect("lexical query");
    assert_eq!(asked(&recorded), ["概要レポート", "ja 2022 0869"]);
    assert_eq!(top_ids(&outcome).first().copied(), Some(1));
}

/// Property (R15, R88): no document without the code may stand before the exact
/// match, however deep the noise tail is.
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
    assert_eq!(top_ids(&outcome).first().copied(), Some(1));
}

/// A query that the router does not classify as identifier-bearing has no
/// code.
#[test]
fn non_identifier_query_keeps_the_v1_or_form() {
    // SPEC-0010-R13.
    let fixture = Fixture::new(identifier_corpus());
    let outcome = fixture.run("synthese 2024", &RankingConfig::default());
    assert_ne!(outcome.analysis.class, QueryClass::Identifier);
    let recorded = fixture.lexical.last_query().expect("lexical query");
    assert_eq!(asked(&recorded), ["synthese", "2024"]);
    assert!(
        recorded
            .concepts
            .iter()
            .all(|concept| !concept.kind.is_code())
    );
}

/// SPEC-0010-R15, R88: files that have the code stand before a file without it,
/// also when that file has the higher score.
#[test]
fn identifier_lexical_match_outranks_dense_plus_filename_noise() {
    // Doc 2 has no code, is first by meaning, and its name matches `2024`.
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
    let vector = FakeVector::new(vec![
        Scored {
            unit: UnitRef::Passage(PassageId(2)),
            score: 0.99,
        },
        Scored {
            unit: UnitRef::Passage(PassageId(10)),
            score: 0.5,
        },
    ]);
    // Meaning is the whole score, so that the file without the code has the
    // highest one.
    let mut config = RankingConfig::default();
    config.score.share_min = 1.0;
    config.score.share_max = 1.0;

    let outcome = fixture.run_with_vector("FR-2024-1242", &config, Some(&vector));
    assert_eq!(outcome.analysis.class, QueryClass::Identifier);
    let ids = top_ids(&outcome);
    let mut first: Vec<i64> = ids.iter().take(3).copied().collect();
    first.sort_unstable();
    assert_eq!(first, [1, 10, 11], "{ids:?}");
    assert_eq!(ids.get(3), Some(&2), "{ids:?}");
}
