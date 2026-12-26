//! What the score of SPEC-0010-R85 asks of the store and of the indexes
//! (R84, R86), and what it does when one of them fails (R77). The counts and
//! the orders over a real store are tested in `seeky-engine`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use seeky_core::{
    BackendDescriptor, BooleanExpr, ChunkContext, DegradeReason, Emission, FileId, FileSet,
    FilenameIndex, FilenameQuery, FilterSupport, Hydration, IndexError, IndexKind, LexicalAnswer,
    LexicalIndex, LexicalQuery, Metric, Modality, NameAnswer, NameCounts, NameEvidence, NameHit,
    PassageId, QueryVector, RankingConfig, RankingEvent, ResolvedFilter, Scored, StoreError,
    TextCounts, TextEvidence, UnitFilter, UnitPlace, UnitRef, VectorIndex, VectorSpace,
};
use seeky_search::{
    DenseQuery, DenseQuerySource, EmissionObserver, EmissionPayload, FirstStage, IndexState,
    ProgressiveOptions, QueryEnvironment, RankingOutcome, RerankWiring, SearchParameters,
    SnippetWiring, search_progressive, search_with_ranking,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

/// How often each read was asked for.
#[derive(Default)]
struct Reads {
    text: AtomicUsize,
    names: AtomicUsize,
    hydrate: AtomicUsize,
    places: AtomicUsize,
    vectors: AtomicUsize,
    /// How many passages the counts of the text were asked for.
    counted: AtomicUsize,
}

impl Reads {
    fn all(&self) -> [usize; 5] {
        [
            &self.text,
            &self.names,
            &self.hydrate,
            &self.places,
            &self.vectors,
        ]
        .map(|count| count.load(Ordering::Relaxed))
    }
}

/// `passages` passages, one for each file, that the text finds; the names find
/// those of the first quarter and the vectors those of the first half.
struct Fake {
    passages: i64,
    reads: Arc<Reads>,
    text_fails: bool,
    descriptor: BackendDescriptor,
    space: VectorSpace,
}

impl Fake {
    fn new(passages: i64) -> Self {
        Self {
            passages,
            reads: Arc::default(),
            text_fails: false,
            descriptor: BackendDescriptor {
                kind: IndexKind::Lexical,
                backend: "fake",
                backend_version: 1,
                build_key: "bk".into(),
                supports_pushdown: true,
            },
            space: VectorSpace {
                space_key: "fake-space".into(),
                parity_group: "pg".into(),
                modality: Modality::Text,
                dimension: 2,
                encoding: "f32le".into(),
                metric: Metric::Dot,
            },
        }
    }

    fn params<'a>(&'a self, vector: Option<&'a [f32]>) -> SearchParameters<'a> {
        SearchParameters {
            query: "alpha beta",
            typing: false,
            query_vector: vector,
            limit: 10,
            filter: None,
            filter_support: FilterSupport::FULL,
            allowed_files: None,
            first_stage: FirstStage {
                lexical: IndexState::Ready(self),
                filename: IndexState::Ready(self),
                vector: IndexState::Ready(self),
            },
            hydration: self,
            dedupe_hydration: None,
            telemetry: false,
        }
    }

    /// One blocking search with a query vector.
    fn search(&self, config: &RankingConfig) -> RankingOutcome {
        search_with_ranking(&self.params(Some(&[1.0, 0.0])), config, None).expect("search")
    }

    /// One search with all its lists: what it returns, and the lists.
    fn progressive(&self, config: &RankingConfig) -> (RankingOutcome, Vec<EmissionPayload>) {
        let mut observer = Payloads(Vec::new());
        let outcome = search_progressive(
            &self.params(None),
            config,
            None,
            &QueryEnvironment::default(),
            &RerankWiring {
                reranker: None,
                cache: None,
                per_pair_ms: None,
                clock: None,
                cost_sink: None,
            },
            &SnippetWiring::none(),
            &mut ProgressiveOptions {
                observer: &mut observer,
                dense: &mut Embeds,
                stop_after: None,
                started: Instant::now(),
                handoff: None,
            },
        )
        .expect("search");
        (outcome, observer.0)
    }
}

struct Payloads(Vec<EmissionPayload>);

impl EmissionObserver for Payloads {
    fn emit(&mut self, payload: EmissionPayload) -> bool {
        self.0.push(payload);
        true
    }
}

struct Embeds;

impl DenseQuerySource for Embeds {
    fn dense_query(&mut self) -> Option<DenseQuery> {
        Some(DenseQuery {
            vector: vec![1.0, 0.0],
            timing: None,
        })
    }
}

/// Counts of one word in each asked passage and file.
struct Counts(Arc<Reads>, bool);

impl TextEvidence for Counts {
    fn counts(&self, passages: &[PassageId], files: &[FileId]) -> Result<TextCounts, IndexError> {
        self.0.text.fetch_add(1, Ordering::Relaxed);
        self.0.counted.fetch_add(passages.len(), Ordering::Relaxed);
        if self.1 {
            return Err(IndexError::Backend {
                backend: "fake",
                code: 1,
            });
        }
        Ok(TextCounts {
            passages: 1_000,
            average_tokens: 10.0,
            with: vec![Some(100), Some(100)],
            tokens: vec![Some(10); passages.len()],
            in_passages: passages.iter().flat_map(|_| [1, 0]).collect(),
            file_passages: vec![1; files.len()],
            in_files: files.iter().flat_map(|_| [1, 0]).collect(),
        })
    }
}

impl NameEvidence for Counts {
    fn counts(&self, files: &[FileId]) -> Result<NameCounts, IndexError> {
        self.0.names.fetch_add(1, Ordering::Relaxed);
        Ok(NameCounts {
            files: 1_000,
            average_words: 2.0,
            files_with_text: 1_000,
            with: vec![0, 0],
            words: vec![2; files.len()],
            in_names: vec![0; files.len() * 2],
            in_folders: vec![0; files.len() * 2],
        })
    }
}

impl LexicalIndex for Fake {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.descriptor
    }

    fn search(
        &self,
        _query: &LexicalQuery,
        _filter: UnitFilter<'_>,
        limit: usize,
    ) -> Result<LexicalAnswer, IndexError> {
        Ok(LexicalAnswer {
            passages: (1..=self.passages)
                .take(limit)
                .map(|id| Scored {
                    unit: PassageId(id),
                    score: 1.0 / id as f32,
                })
                .collect(),
            by_start: Vec::new(),
            evidence: Some(Arc::new(Counts(Arc::clone(&self.reads), self.text_fails))),
        })
    }

    fn matching_files(
        &self,
        _expr: &BooleanExpr,
        _filter: UnitFilter<'_>,
    ) -> Result<Option<FileSet>, IndexError> {
        Ok(None)
    }
}

impl FilenameIndex for Fake {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.descriptor
    }

    fn search(
        &self,
        _query: &FilenameQuery,
        _filter: UnitFilter<'_>,
        limit: usize,
    ) -> Result<NameAnswer, IndexError> {
        Ok(NameAnswer {
            files: (1..=self.passages / 4)
                .take(limit)
                .map(|id| NameHit {
                    file: FileId(id),
                    unit: UnitRef::Passage(PassageId(id)),
                    score: 1.0,
                    every_word: false,
                })
                .collect(),
            evidence: Some(Arc::new(Counts(Arc::clone(&self.reads), false))),
        })
    }
}

impl VectorIndex for Fake {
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
        Ok((1..=self.passages / 2)
            .take(limit)
            .map(|id| Scored {
                unit: UnitRef::Passage(PassageId(id)),
                score: 1.0 - id as f32 / 1_000.0,
            })
            .collect())
    }

    fn has_vectors(&self, units: &[UnitRef]) -> Result<Option<Vec<bool>>, IndexError> {
        self.reads.vectors.fetch_add(1, Ordering::Relaxed);
        Ok(Some(vec![true; units.len()]))
    }
}

impl Hydration for Fake {
    fn hydrate(&self, ids: &[PassageId]) -> Result<Vec<ChunkContext>, StoreError> {
        self.reads.hydrate.fetch_add(1, Ordering::Relaxed);
        Ok(ids
            .iter()
            .map(|id| ChunkContext {
                unit: UnitRef::Passage(*id),
                doc_id: format!("d{:04}", id.0),
                title: format!("title {}", id.0),
                path: format!("corpus/{:04}.txt", id.0),
                ext: "txt".into(),
                text: "alpha passage".into(),
                page: None,
                start: 0,
                end: 0,
                size: 10,
                modified_ns: 1,
                modality: Modality::Text,
                partial: false,
                partial_reason: None,
                locator: None,
                doc_context: None,
            })
            .collect())
    }

    fn hydrate_files(&self, _files: &[FileId]) -> Result<Vec<ChunkContext>, StoreError> {
        unreachable!("each file has a passage")
    }

    fn matching_files(&self, _filter: &ResolvedFilter) -> Result<FileSet, StoreError> {
        Ok(FileSet::default())
    }

    fn places(&self, units: &[UnitRef]) -> Result<Vec<UnitPlace>, StoreError> {
        self.reads.places.fetch_add(1, Ordering::Relaxed);
        Ok(units
            .iter()
            .map(|&unit| {
                let id = unit.id();
                UnitPlace {
                    unit,
                    file: FileId(id),
                    ordinal: 0,
                    rel_path: format!("{id:04}.txt"),
                }
            })
            .collect())
    }
}

fn switched_on() -> RankingConfig {
    let mut config = RankingConfig::default();
    config.score.enabled = true;
    config
}

/// SPEC-0010-R84: what the score reads is asked once for all candidates, never
/// once for each.
#[test]
fn the_reads_of_the_score_do_not_grow_with_the_candidates() {
    let reads: Vec<[usize; 5]> = [20, 200]
        .into_iter()
        .map(|passages| {
            let fake = Fake::new(passages);
            let outcome = fake.search(&switched_on());
            assert_eq!(outcome.hits.len(), 10);
            assert_eq!(outcome.score[0].results.len(), 10);
            fake.reads.all()
        })
        .collect();
    assert_eq!(reads[0], reads[1]);
    assert_eq!(reads[0], [1, 1, 1, 1, 1]);
}

/// SPEC-0010-R77: counts that cannot be read take away only themselves.
#[test]
fn counts_that_fail_are_said_and_the_search_answers() {
    let mut fake = Fake::new(20);
    fake.text_fails = true;
    let outcome = fake.search(&switched_on());
    assert_eq!(outcome.hits.len(), 10);
    let missing = outcome
        .events
        .iter()
        .filter(|event| {
            matches!(
                event,
                RankingEvent::Degraded {
                    emission: Emission::Hybrid,
                    reason: DegradeReason::NoLexical,
                    ..
                }
            )
        })
        .count();
    assert_eq!(missing, 1);
    // No passage has a count, so the text part is 0 and meaning orders.
    assert!(
        outcome.score[0]
            .results
            .iter()
            .all(|result| result.text == 0.0)
    );
}

/// SPEC-0010-R90, R84: what the quick list read is not read again for the list
/// with meaning, which asks only for the candidates that it adds.
#[test]
fn nothing_is_counted_twice() {
    let fake = Fake::new(20);
    let (outcome, lists) = fake.progressive(&switched_on());
    // R92: each list that the score ordered has its parts.
    let noted: Vec<Emission> = outcome.score.iter().map(|list| list.emission).collect();
    let shown: Vec<Emission> = lists.iter().map(|list| list.emission).collect();
    assert_eq!(noted, shown);
    assert_eq!(lists[0].emission, Emission::Instant);
    // The quick list has the 20 passages of the text, and those of the names
    // and of meaning are among them.
    assert!(lists.len() > 1);
    assert_eq!(fake.reads.counted.load(Ordering::Relaxed), 20);
    assert_eq!(fake.reads.text.load(Ordering::Relaxed), 1);
}
