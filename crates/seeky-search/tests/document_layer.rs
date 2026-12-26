//! WP-4.4 document-layer tests: the passage cap and a stable document order.
//!
//! The corpus is synthetic and the backends are fake but text-aware: the
//! lexical ranking counts the query's folded terms per passage, the filename
//! ranking counts them in the file title, and the dense ranking scales a fixed
//! per-passage affinity by the term overlap. No store, model, or PDFium is
//! involved, and every input is fixed.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use seeky_core::{
    BackendDescriptor, ChunkContext, FileId, FilenameIndex, FilenameQuery, Hydration, IndexError,
    IndexKind, LexicalAnswer, LexicalIndex, LexicalQuery, Metric, Modality, NameAnswer, NameHit,
    PassageId, QueryVector, RankingConfig, Scored, StoreError, UnitFilter, UnitRef, VectorIndex,
    VectorSpace,
};
use seeky_search::{
    FirstStage, IndexState, RankingOutcome, SearchParameters, search_with_ranking_in,
};

/// Embedding dimension of the synthetic vectors.
const DIM: usize = 4;

/// One synthetic passage.
struct Passage {
    chunk: i64,
    doc: &'static str,
    title: &'static str,
    text: &'static str,
    /// Fixed dense affinity of the passage; scaled by the query-term overlap.
    affinity: f32,
}

struct Corpus {
    passages: Vec<Passage>,
    descriptor: BackendDescriptor,
    space: VectorSpace,
}

impl Corpus {
    fn new() -> Self {
        Self {
            passages: vec![
                Passage {
                    chunk: 1,
                    doc: "d1",
                    title: "alpha beta gamma plan",
                    text: "alpha beta gamma",
                    affinity: 3.0,
                },
                Passage {
                    chunk: 2,
                    doc: "d1",
                    title: "alpha beta gamma plan",
                    text: "alpha beta",
                    affinity: 1.2,
                },
                Passage {
                    chunk: 3,
                    doc: "d2",
                    title: "beta notes",
                    text: "beta",
                    affinity: 1.0,
                },
                Passage {
                    chunk: 4,
                    doc: "d2",
                    title: "beta notes",
                    text: "beta",
                    affinity: 1.0,
                },
                Passage {
                    chunk: 5,
                    doc: "d3",
                    title: "gamma summary",
                    text: "gamma alpha",
                    affinity: 2.0,
                },
                Passage {
                    chunk: 6,
                    doc: "d3",
                    title: "gamma summary",
                    text: "gamma",
                    affinity: 1.0,
                },
                Passage {
                    chunk: 7,
                    doc: "d4",
                    title: "alpha overview",
                    text: "alpha",
                    affinity: 0.5,
                },
                Passage {
                    chunk: 8,
                    doc: "d5",
                    title: "misc",
                    text: "alpha beta gamma",
                    affinity: 2.1,
                },
                Passage {
                    chunk: 9,
                    doc: "d5",
                    title: "misc",
                    text: "gamma",
                    affinity: 1.0,
                },
                Passage {
                    chunk: 10,
                    doc: "d6",
                    title: "delta",
                    text: "delta",
                    affinity: 1.0,
                },
            ],
            descriptor: BackendDescriptor {
                kind: IndexKind::Lexical,
                backend: "fake-text",
                backend_version: 1,
                build_key: "bk".into(),
                supports_pushdown: false,
            },
            space: VectorSpace {
                space_key: "fake-space".into(),
                parity_group: "pg".into(),
                modality: Modality::Text,
                dimension: DIM as u32,
                encoding: "f32le".into(),
                metric: Metric::Dot,
            },
        }
    }

    fn contexts(&self) -> Vec<ChunkContext> {
        self.passages
            .iter()
            .map(|passage| ChunkContext {
                unit: UnitRef::Passage(PassageId(passage.chunk)),
                doc_id: passage.doc.into(),
                title: passage.title.into(),
                path: format!("C:/corpus/{}.txt", passage.doc),
                ext: "txt".into(),
                text: passage.text.into(),
                page: None,
                start: 0,
                end: passage.text.len() as i64,
                size: 100,
                modified_ns: 1_000,
                modality: Modality::Text,
                partial: false,
                partial_reason: None,
                locator: None,
                doc_context: None,
            })
            .collect()
    }

    /// The ordinal-0 passage of each file: the first passage of its document.
    fn ordinal_zero(&self) -> Vec<(FileId, PassageId)> {
        let mut ordinal: Vec<(String, PassageId)> = Vec::new();
        for passage in &self.passages {
            match ordinal.iter_mut().find(|(doc, _)| doc == passage.doc) {
                Some((_, slot)) => {
                    if passage.chunk < slot.0 {
                        *slot = PassageId(passage.chunk);
                    }
                }
                None => ordinal.push((passage.doc.to_string(), PassageId(passage.chunk))),
            }
        }
        ordinal
            .into_iter()
            .map(|(_, passage)| (FileId(passage.0), passage))
            .collect()
    }
}

fn terms(text: &str) -> Vec<String> {
    text.split(|character: char| !character.is_alphanumeric())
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
            .passages
            .iter()
            .filter_map(|passage| {
                let haystack = passage.text.to_lowercase();
                let score = wanted
                    .iter()
                    .filter(|term| haystack.contains(term.as_str()))
                    .count();
                (score > 0).then_some(Scored {
                    unit: PassageId(passage.chunk),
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
        let ordinal = self.corpus.ordinal_zero();
        let mut seen: Vec<FileId> = Vec::new();
        let mut hits: Vec<NameHit> = Vec::new();
        for passage in &self.corpus.passages {
            let file = FileId(passage.chunk);
            if seen.contains(&file) {
                continue;
            }
            seen.push(file);
            let haystack = passage.title.to_lowercase();
            let score = wanted
                .iter()
                .filter(|term| haystack.contains(term.as_str()))
                .count();
            let first = ordinal.iter().find(|(id, _)| *id == file);
            if let Some((_, passage)) = first
                && score > 0
            {
                hits.push(NameHit {
                    file,
                    unit: UnitRef::Passage(*passage),
                    score: score as f32,
                });
            }
        }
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

struct FakeVector<'a> {
    corpus: &'a Corpus,
}

impl VectorIndex for FakeVector<'_> {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.corpus.descriptor
    }

    fn space(&self) -> &VectorSpace {
        &self.corpus.space
    }

    fn search(
        &self,
        query: &QueryVector<'_>,
        _filter: UnitFilter<'_>,
        limit: usize,
    ) -> Result<Vec<Scored<UnitRef>>, IndexError> {
        if query.space_key != self.corpus.space.space_key {
            return Err(IndexError::SpaceMismatch);
        }
        if query.values.len() != DIM {
            return Err(IndexError::DimensionMismatch {
                expected: DIM as u32,
                got: u32::try_from(query.values.len()).unwrap_or(u32::MAX),
            });
        }
        let mut hits: Vec<Scored<UnitRef>> = self
            .corpus
            .passages
            .iter()
            .filter_map(|passage| {
                let score = passage.affinity
                    * passage
                        .text
                        .split_whitespace()
                        .filter(|term| axis(term).is_some_and(|axis| query.values[axis] > 0.0))
                        .count() as f32;
                (score > 0.0).then_some(Scored {
                    unit: UnitRef::Passage(PassageId(passage.chunk)),
                    score,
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

/// Axis of one indexed term in the synthetic vector space.
fn axis(term: &str) -> Option<usize> {
    match term {
        "alpha" => Some(0),
        "beta" => Some(1),
        "gamma" => Some(2),
        "delta" => Some(3),
        _ => None,
    }
}

/// The query vector: one axis per recognized query term.
fn query_vector(query: &str) -> Vec<f32> {
    let mut values = vec![0.0_f32; DIM];
    for term in terms(query) {
        if let Some(axis) = axis(&term) {
            values[axis] = 1.0;
        }
    }
    values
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

    fn hydrate_files(&self, _files: &[FileId]) -> Result<Vec<ChunkContext>, StoreError> {
        Ok(Vec::new())
    }

    fn matching_files(
        &self,
        _filter: &seeky_core::ResolvedFilter,
    ) -> Result<seeky_core::FileSet, StoreError> {
        Ok(seeky_core::FileSet::default())
    }
}

/// Run one document-layer pass over the fixture corpus.
fn run(corpus: &Corpus, query: &str, config: &RankingConfig) -> RankingOutcome {
    let lexical = FakeLexical { corpus };
    let filename = FakeFilename { corpus };
    let vector = FakeVector { corpus };
    let hydration = FakeHydration { corpus };
    let query_vector = query_vector(query);
    search_with_ranking_in(
        &SearchParameters {
            query,
            typing: false,
            query_vector: Some(&query_vector),
            usual_difference: None,
            limit: 50,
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
        config,
        None,
        &seeky_search::QueryEnvironment::default(),
    )
    .expect("document-layer run")
}

/// The base config: only the document layer is on.
fn base() -> RankingConfig {
    let mut config = RankingConfig::default();
    config.dedupe.enabled = false;
    config.rerank.enabled = false;
    config.diversity.enabled = false;
    config.snippets.enabled = false;
    config
}

fn document_order(outcome: &RankingOutcome) -> Vec<String> {
    outcome
        .documents
        .iter()
        .map(|document| document.doc_id.clone())
        .collect()
}

#[test]
fn truncation_sets_candidate_cap_reached() {
    // SPEC-0010-R23, R27: the cap drops passages and the depth report says so
    // through the SPEC-0002 §9.4.1 flag, not a new one.
    let corpus = Corpus::new();
    let mut config = base();
    config.document.passages_per_document = 1;
    let outcome = run(&corpus, "alpha beta gamma", &config);
    let report = outcome.document.expect("document layer report");
    assert!(report.dropped_by_cap > 0);
    assert!(report.documents > 0);
    assert!(outcome.depth.candidate_cap_reached);
    for document in &outcome.documents {
        assert!(
            document.candidates.len() <= 1,
            "cap exceeded for {}",
            document.doc_id
        );
    }
    // Without a truncation the flag is the retrieval's own.
    let generous = run(&corpus, "alpha beta gamma", &base());
    let report = generous.document.expect("document layer report");
    assert_eq!(report.dropped_by_cap, 0);
}

#[test]
fn document_order_is_deterministic_and_unique() {
    // SPEC-0010-R9, R27: a fixed candidate set orders identically and repeats no
    // document, including across a corpus insertion order change.
    let corpus = Corpus::new();
    let query = "alpha beta gamma";
    let first = run(&corpus, query, &base());
    let second = run(&corpus, query, &base());
    let order = |outcome: &RankingOutcome| {
        outcome
            .documents
            .iter()
            .map(|document| (document.doc_id.clone(), document.score))
            .collect::<Vec<_>>()
    };
    assert_eq!(order(&first), order(&second));
    let mut reversed = Corpus::new();
    reversed.passages.reverse();
    let third = run(&reversed, query, &base());
    assert_eq!(
        document_order(&first),
        document_order(&third),
        "corpus insertion order must not change the document order"
    );
    let unique: std::collections::BTreeSet<&String> = first
        .documents
        .iter()
        .map(|document| &document.doc_id)
        .collect();
    assert_eq!(unique.len(), first.documents.len());
    for pair in first.documents.windows(2) {
        assert!(pair[0].score >= pair[1].score);
    }
}
