//! The rows against a full count (SPEC-0006-R64).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;

mod full_count;
use crate::{
    CountingPace, EmbeddedUnit, FileRecord, OcrCommit, OcrPageRecord, OcrPassageRecord,
    PassageRecord, Store, StoreConfig, TestHooks, WriteCommand,
};
use proptest::prelude::*;
use proptest::test_runner::{Config, TestRunner};
use seeky_core::{
    BackendChoice, Coverage, FileId, GenerationRecipe, JobId, JobOutcome, JobTrigger, Lane, Metric,
    Modality, NewJob, PassageId, RelPath, SpaceRecipe, UnitRef, VectorChoice,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;

struct FreeDisk;

impl crate::DiskSpace for FreeDisk {
    fn free_bytes(&self) -> std::io::Result<u64> {
        Ok(u64::MAX)
    }
}

const NAMES: [&str; 5] = ["a.txt", "b.rs", "c.pdf", "d.rs", "e.json"];
const REASONS: [Option<PartialReason>; 3] = [
    None,
    Some(PartialReason::CharBudget),
    Some(PartialReason::PageBudget),
];
const ERRORS: [JobErrorKind; 3] = [
    JobErrorKind::ImageOnly,
    JobErrorKind::Empty,
    JobErrorKind::Vanished,
];

/// Two generations with the same space share the vector instance; the second
/// one of the third recipe makes two instances of one generation.
fn recipe(kind: usize) -> GenerationRecipe {
    let defaults = crate::BackendDefaults::default();
    let analyzer = |analyzer: crate::LexicalAnalyzer| BackendChoice {
        backend: analyzer.backend_name().to_string(),
        backend_version: 1,
        config: analyzer.config_json(),
    };
    let vector = |metric| VectorChoice {
        modality: Modality::Text,
        backend: BackendChoice {
            backend: "exact-f32".into(),
            backend_version: 1,
            config: "{}".into(),
        },
        encoding: "f32le".into(),
        metric,
    };
    let (dimension, lexical, vectors) = match kind {
        0 => (4, defaults.lexical, vec![vector(Metric::Dot)]),
        1 => (
            4,
            analyzer(crate::LexicalAnalyzer::Fts5Porter),
            vec![vector(Metric::Dot)],
        ),
        2 => (
            4,
            defaults.lexical,
            vec![vector(Metric::Dot), vector(Metric::Cosine)],
        ),
        3 => (8, defaults.lexical, vec![vector(Metric::Dot)]),
        _ => (0, analyzer(crate::LexicalAnalyzer::Fts5Porter), Vec::new()),
    };
    GenerationRecipe {
        format: GenerationRecipe::FORMAT,
        channel: ChannelId::text(),
        space: (dimension > 0).then(|| SpaceRecipe {
            space_id: "test/space".into(),
            model_id: "test/model".into(),
            revision: "r1".into(),
            dimension,
            tokenizer_revision: "t1".into(),
            input_recipe_version: crate::TEXT_INPUT_RECIPE_VERSION,
            parity_group: "pg-test".into(),
            image_preprocessing: None,
        }),
        chunking_key: Some(crate::TEXT_CHUNKING_KEY.to_string()),
        lexical: Some(lexical),
        filename: Some(defaults.filename),
        vectors,
    }
}

/// One thing that happens to an index. A `usize` picks among what exists.
#[derive(Clone, Copy, Debug)]
enum Op {
    Write {
        root: usize,
        name: usize,
        lines: usize,
        coverage: Option<(bool, usize)>,
        job: bool,
    },
    Append {
        file: usize,
        lines: usize,
    },
    Embed {
        building: bool,
        file: usize,
        passages: usize,
        gone: bool,
        jobs: bool,
    },
    Ocr {
        file: usize,
        outcome: usize,
        pages: usize,
        texts: usize,
    },
    Enqueue {
        file: usize,
        semantic: bool,
        generation: usize,
    },
    Finish {
        job: usize,
        outcome: usize,
    },
    Rename {
        file: usize,
        name: usize,
    },
    Move {
        file: usize,
        root: usize,
        name: usize,
    },
    RenameFolder {
        root: usize,
    },
    Delete {
        file: usize,
    },
    RemovePath {
        root: usize,
        name: usize,
    },
    RemovePaths {
        root: usize,
        names: usize,
    },
    PruneJobs {
        root: usize,
    },
    PruneDeadRows,
    Begin {
        recipe: usize,
    },
    Switch,
    Abandon,
    Collect,
    ReplaceRoot {
        root: usize,
    },
    Reopen {
        clean: bool,
    },
    Count,
}

fn op() -> impl Strategy<Value = Op> {
    let pick = 0_usize..64;
    let root = 0_usize..2;
    let name = 0..NAMES.len();
    prop_oneof![
        8 => (root.clone(), name.clone(), 0_usize..4, prop::option::of((any::<bool>(), 0_usize..3)), any::<bool>())
            .prop_map(|(root, name, lines, coverage, job)| Op::Write { root, name, lines, coverage, job }),
        2 => (pick.clone(), 1_usize..3).prop_map(|(file, lines)| Op::Append { file, lines }),
        12 => (any::<bool>(), pick.clone(), 1_usize..5, prop::bool::weighted(0.1), any::<bool>())
            .prop_map(|(building, file, passages, gone, jobs)| Op::Embed { building, file, passages, gone, jobs }),
        5 => (pick.clone(), 0_usize..4, 1_usize..3, 0_usize..3)
            .prop_map(|(file, outcome, pages, texts)| Op::Ocr { file, outcome, pages, texts }),
        10 => (pick.clone(), any::<bool>(), 0_usize..3)
            .prop_map(|(file, semantic, generation)| Op::Enqueue { file, semantic, generation }),
        12 => (pick.clone(), 0_usize..6).prop_map(|(job, outcome)| Op::Finish { job, outcome }),
        2 => (pick.clone(), name.clone()).prop_map(|(file, name)| Op::Rename { file, name }),
        2 => (pick.clone(), root.clone(), name.clone())
            .prop_map(|(file, root, name)| Op::Move { file, root, name }),
        1 => root.clone().prop_map(|root| Op::RenameFolder { root }),
        1 => pick.clone().prop_map(|file| Op::Delete { file }),
        1 => (root.clone(), name.clone()).prop_map(|(root, name)| Op::RemovePath { root, name }),
        1 => (root.clone(), pick).prop_map(|(root, names)| Op::RemovePaths { root, names }),
        3 => root.clone().prop_map(|root| Op::PruneJobs { root }),
        1 => Just(Op::PruneDeadRows),
        5 => (0_usize..5).prop_map(|recipe| Op::Begin { recipe }),
        5 => Just(Op::Switch),
        1 => Just(Op::Abandon),
        2 => Just(Op::Collect),
        1 => root.prop_map(|root| Op::ReplaceRoot { root }),
        3 => any::<bool>().prop_map(|clean| Op::Reopen { clean }),
        6 => Just(Op::Count),
    ]
}

struct World {
    directory: tempfile::TempDir,
    store: Option<Store>,
    conn: Connection,
}

impl World {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let store = open(directory.path());
        let conn = Connection::open(directory.path().join("data").join("seeky.db")).unwrap();
        let world = Self {
            directory,
            store: Some(store),
            conn,
        };
        for root in 0..2 {
            let path = world.root_path(root).to_string_lossy().to_string();
            assert!(world.submit(WriteCommand::AddRoot { path }));
        }
        world
            .store
            .as_ref()
            .unwrap()
            .ensure_text_generation(recipe(0))
            .unwrap();
        world
    }

    fn root_path(&self, root: usize) -> PathBuf {
        self.directory.path().join(format!("corpus-{root}"))
    }

    fn root_id(&self, root: usize) -> String {
        let path = self.root_path(root).to_string_lossy().to_string();
        self.conn
            .query_row("SELECT id FROM roots WHERE path = ?1", [path], |row| {
                row.get(0)
            })
            .unwrap()
    }

    /// Whether the store took the command. A refusal is part of the test: it
    /// must leave no trace.
    fn submit(&self, command: WriteCommand) -> bool {
        let writer = self.store.as_ref().unwrap().writer();
        writer.submit(command).unwrap().wait().is_ok()
    }

    fn list<T: rusqlite::types::FromSql>(&self, sql: &str) -> Vec<T> {
        let mut statement = self.conn.prepare(sql).unwrap();
        let rows = statement.query_map([], |row| row.get(0)).unwrap();
        rows.collect::<rusqlite::Result<_>>().unwrap()
    }

    fn pick<T: rusqlite::types::FromSql + Clone>(&self, sql: &str, index: usize) -> Option<T> {
        let rows: Vec<T> = self.list(sql);
        (!rows.is_empty()).then(|| rows[index % rows.len()].clone())
    }

    fn file(&self, index: usize) -> Option<i64> {
        self.pick("SELECT id FROM files ORDER BY id", index)
    }

    /// Root id and relative path of a file.
    fn key(&self, file: i64) -> (String, String) {
        self.conn
            .query_row(
                "SELECT root_id, rel_path FROM files WHERE id = ?1",
                [file],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap()
    }

    fn generation(&self, state: &str) -> Option<GenerationId> {
        self.pick::<i64>(
            &format!("SELECT id FROM generations WHERE channel_id = 'text' AND state = '{state}'"),
            0,
        )
        .map(GenerationId)
    }

    fn apply(&mut self, op: Op) {
        match op {
            Op::Write {
                root,
                name,
                lines,
                coverage,
                job,
            } => self.write(root, name, lines, coverage, job),
            Op::Append { file, lines } => {
                let Some(file) = self.file(file) else { return };
                let (root_id, path): (String, String) = self
                    .conn
                    .query_row(
                        "SELECT root_id, path FROM files WHERE id = ?1",
                        [file],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .unwrap();
                self.submit(WriteCommand::CommitFileSegment {
                    file: record(&root_id, Path::new(&path), &content(lines)),
                    passages: passages(lines),
                    coverage: Coverage::complete(),
                    pending_job: None,
                    jobs_done: Vec::new(),
                });
            }
            Op::Embed {
                building,
                file,
                passages,
                gone,
                jobs,
            } => {
                let state = if building { "building" } else { "active" };
                if let (Some(generation), Some(file)) = (self.generation(state), self.file(file)) {
                    self.embed(generation, file, passages, gone, jobs);
                }
            }
            Op::Ocr {
                file,
                outcome,
                pages,
                texts,
            } => {
                if let Some(file_id) = self.file(file) {
                    self.submit(WriteCommand::CommitOcr(ocr(file_id, outcome, pages, texts)));
                }
            }
            Op::Enqueue {
                file,
                semantic,
                generation,
            } => {
                let Some(file) = self.file(file) else { return };
                let (root_id, rel_path) = self.key(file);
                let generation = match generation {
                    1 => self.generation("active"),
                    2 => self.generation("building"),
                    _ => None,
                };
                let lane = if semantic { Lane::Semantic } else { Lane::Fast };
                let generation = generation.filter(|_| semantic);
                self.enqueue(&root_id, &rel_path, lane, generation);
            }
            Op::Finish { job, outcome } => {
                let Some(id) = self.pick("SELECT id FROM jobs ORDER BY id", job).map(JobId) else {
                    return;
                };
                self.submit(match outcome {
                    0 | 1 => WriteCommand::FinishJob {
                        id,
                        outcome: done(),
                    },
                    2 | 3 => WriteCommand::FinishJob {
                        id,
                        outcome: JobOutcome::Skipped {
                            reason: ERRORS[job % ERRORS.len()],
                        },
                    },
                    4 => WriteCommand::FinishJob {
                        id,
                        outcome: JobOutcome::Failed {
                            reason: JobErrorKind::Io,
                            attempts: 3,
                        },
                    },
                    _ => WriteCommand::DeferJob {
                        id,
                        attempts: 1,
                        not_before_ms: 10,
                        reason: JobErrorKind::Busy,
                    },
                });
            }
            Op::Rename { file, name } => {
                let Some(id) = self.file(file) else { return };
                let (root_id, _) = self.key(id);
                let root = usize::from(root_id != self.root_id(0));
                let (rel_path, path) = self.place(root, name);
                self.submit(WriteCommand::RenameFile {
                    id: FileId(id),
                    rel_path,
                    path,
                });
            }
            Op::Move { file, root, name } => {
                let Some(id) = self.file(file) else { return };
                let (rel_path, path) = self.place(root, name);
                self.submit(WriteCommand::MoveFile {
                    id: FileId(id),
                    root_id: self.root_id(root),
                    rel_path,
                    path,
                });
            }
            Op::RenameFolder { root } => {
                self.submit(WriteCommand::RenamePrefix {
                    root_id: self.root_id(root),
                    from: "d0".into(),
                    to: "d1".into(),
                });
            }
            Op::Delete { file } => {
                if let Some(id) = self.file(file) {
                    self.submit(WriteCommand::DeleteFile(FileId(id)));
                }
            }
            Op::RemovePath { root, name } => {
                let (rel_path, _) = self.place(root, name);
                self.submit(WriteCommand::RemovePath {
                    root_id: self.root_id(root),
                    rel_path,
                });
            }
            Op::RemovePaths { root, names } => {
                let rel_paths = (0..NAMES.len())
                    .filter(|name| names & (1 << name) != 0)
                    .map(|name| self.place(root, name).0)
                    .collect();
                self.submit(WriteCommand::RemovePaths {
                    root_id: self.root_id(root),
                    rel_paths,
                });
            }
            Op::PruneJobs { root } => {
                self.submit(WriteCommand::PruneJobs {
                    root_id: self.root_id(root),
                });
            }
            Op::PruneDeadRows => {
                // What an older build could leave behind.
                self.conn
                    .execute(
                        "INSERT INTO vector_entries(instance_id, unit_kind, unit_id, embed_key)
                         SELECT id, 'passage', 900000000, x'00' FROM index_instances
                         WHERE kind = 'vector'",
                        [],
                    )
                    .unwrap();
                assert!(self.submit(WriteCommand::PruneDeadRows));
            }
            Op::Begin { recipe: kind } => {
                self.submit(WriteCommand::BeginGeneration(recipe(kind)));
            }
            Op::Switch => {
                let Some(generation) = self.generation("building") else {
                    return;
                };
                for file in self.list("SELECT id FROM files ORDER BY id") {
                    self.embed(generation, file, usize::MAX, false, false);
                }
                self.submit(WriteCommand::Promote(generation));
            }
            Op::Abandon => {
                if let Some(generation) = self.generation("building") {
                    self.submit(WriteCommand::Abandon(generation));
                }
            }
            Op::Collect => {
                assert!(self.submit(WriteCommand::CollectGarbage));
            }
            Op::ReplaceRoot { root } => {
                let id = self.root_id(root);
                assert!(self.submit(WriteCommand::RemoveRoot { id }));
                let path = self.root_path(root).to_string_lossy().to_string();
                assert!(self.submit(WriteCommand::AddRoot { path }));
            }
            Op::Reopen { clean } => {
                let store = self.store.take().unwrap();
                if clean {
                    store.shutdown().unwrap();
                } else {
                    drop(store);
                }
                self.store = Some(open(self.directory.path()));
            }
            Op::Count => {
                let budget = Budget {
                    files: 1,
                    time: Duration::MAX,
                };
                transaction(&self.conn, || count_files(&self.conn, budget)).unwrap();
            }
        }
    }

    /// Relative and absolute path of one name; half of them in each folder.
    fn place(&self, root: usize, name: usize) -> (String, String) {
        let folder = format!("d{}", name % 2);
        let path = self.root_path(root).join(&folder).join(NAMES[name]);
        (
            format!("{folder}/{}", NAMES[name]),
            path.to_string_lossy().to_string(),
        )
    }

    fn write(
        &self,
        root: usize,
        name: usize,
        lines: usize,
        coverage: Option<(bool, usize)>,
        job: bool,
    ) {
        let (rel_path, path) = self.place(root, name);
        let root_id = self.root_id(root);
        let file = record(&root_id, Path::new(&path), &content(lines));
        let jobs_done = if job {
            vec![self.enqueue(&root_id, &rel_path, Lane::Fast, None)]
        } else {
            Vec::new()
        };
        self.submit(match coverage {
            None => WriteCommand::CommitFile {
                file,
                passages: passages(lines),
                jobs_done,
            },
            Some((complete, reason)) => WriteCommand::CommitFileWithCoverage {
                file,
                passages: passages(lines),
                coverage: Coverage {
                    complete,
                    reason: REASONS[reason],
                    ..Coverage::complete()
                },
                pending_job: None,
                jobs_done,
            },
        });
    }

    fn enqueue(
        &self,
        root_id: &str,
        rel_path: &str,
        lane: Lane,
        generation: Option<GenerationId>,
    ) -> JobId {
        let generation = generation.unwrap_or(GenerationId(0));
        assert!(self.submit(WriteCommand::EnqueueJobs(vec![NewJob {
            root_id: root_id.into(),
            rel_path: RelPath(rel_path.into()),
            lane,
            trigger: JobTrigger::Watcher,
            priority: 1,
            generation,
            enqueued_at_ms: 1,
        }])));
        self.conn
            .query_row(
                "SELECT id FROM jobs
                 WHERE root_id = ?1 AND rel_path = ?2 AND lane = ?3 AND generation_id = ?4",
                params![root_id, rel_path, lane.as_str(), generation.0],
                |row| row.get(0).map(JobId),
            )
            .unwrap()
    }

    fn embed(&self, generation: GenerationId, file: i64, passages: usize, gone: bool, jobs: bool) {
        let dimension: Option<i64> = self
            .conn
            .query_row(
                "SELECT MAX(i.dimension) FROM index_instances i
                 JOIN generation_components gc ON gc.instance_id = i.id
                 WHERE gc.generation_id = ?1",
                [generation.0],
                |row| row.get(0),
            )
            .unwrap();
        let values = vec![1.0; usize::try_from(dimension.unwrap_or(4)).unwrap()];
        let ids = self.list::<i64>(&format!(
            "SELECT id FROM passages WHERE file_id = {file} ORDER BY ordinal"
        ));
        let units = gone
            .then_some(800_000_000)
            .into_iter()
            .chain(ids.into_iter().take(passages));
        let entries: Vec<EmbeddedUnit> = units
            .map(|id| EmbeddedUnit {
                unit: UnitRef::Passage(PassageId(id)),
                parity_group: "pg-test".into(),
                input: "input".into(),
                values: values.clone(),
            })
            .collect();
        let jobs_done = if jobs {
            self.list(&format!(
                "SELECT j.id FROM jobs j
                 JOIN files f ON f.root_id = j.root_id AND f.rel_path = j.rel_path
                 WHERE f.id = {file} AND j.lane = 'semantic' AND j.state = 'pending'"
            ))
            .into_iter()
            .map(JobId)
            .collect()
        } else {
            Vec::new()
        };
        self.submit(WriteCommand::CommitEmbeddings {
            generation,
            entries,
            jobs_done,
        });
    }

    /// Everything that the rows say, against the counts they replace.
    fn check(&self) {
        assert!(kept(&self.conn).unwrap());
        let wrong_sums: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM (
                   SELECT generation_id, root_id, SUM(files), SUM(passages), SUM(embedded),
                          SUM(complete)
                   FROM (
                     SELECT generation_id, root_id, passages > 0 AS files,
                            CASE WHEN complete THEN embedded ELSE passages END AS passages,
                            embedded, complete FROM file_semantic
                     UNION ALL
                     SELECT generation_id, root_id, -files, -passages, -embedded, -complete
                     FROM root_semantic)
                   GROUP BY generation_id, root_id
                   HAVING SUM(files) OR SUM(passages) OR SUM(embedded) OR SUM(complete))",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(wrong_sums, 0, "a sum differs from its rows");
        if let Some(totals) = Totals::stored(&self.conn).unwrap() {
            assert_eq!(totals, Totals::count(&self.conn).unwrap());
        }
        let backlog = crate::jobs::backlog(&self.conn).unwrap();
        let of_all =
            crate::jobs::counts(&self.conn)
                .unwrap()
                .map(|counts| seeky_core::JobBacklog {
                    pending: counts.pending,
                    in_backoff: counts.in_backoff,
                    failed: counts.failed,
                });
        assert_eq!(backlog, of_all);
        let counted = live_generations(&self.conn)
            .unwrap()
            .iter()
            .all(|generation| generation.counted_through.is_none());
        let text = ChannelId::text();
        for entry in coverage(&self.conn).unwrap() {
            if entry.counting {
                let numbers = [
                    entry.files_total,
                    entry.files_complete,
                    entry.files_partial,
                    entry.files_truncated,
                    entry.files_skipped,
                    entry.passages_total,
                    entry.passages_embedded,
                ];
                assert_eq!(numbers, [0; 7], "a part is never shown");
            }
            for root in root_coverage(&self.conn, &text).unwrap() {
                if root.generation_id == Some(entry.generation.0) {
                    assert_eq!(root.counting, entry.counting);
                }
            }
        }
        if counted {
            assert_eq!(
                coverage(&self.conn).unwrap(),
                full_count::coverage(&self.conn).unwrap()
            );
            assert_eq!(
                root_coverage(&self.conn, &text).unwrap(),
                full_count::root_coverage(&self.conn, &text).unwrap()
            );
        }
        assert_eq!(
            format!("{:?}", counts(&self.conn).unwrap()),
            format!("{:?}", full_count::counts(&self.conn).unwrap())
        );
    }
}

fn open(directory: &Path) -> Store {
    let hooks = TestHooks {
        // A new generation starts with uncounted files.
        counting: CountingPace {
            files: 1,
            // Only this test decides when files are counted.
            pause: Duration::from_secs(3600),
            at_least_every: Duration::from_secs(3600),
            ..CountingPace::default()
        },
        ..TestHooks::default()
    };
    let config = StoreConfig::new(directory.join("data"));
    Store::open_with(config, Arc::new(FreeDisk), hooks).unwrap()
}

fn done() -> JobOutcome {
    JobOutcome::Done {
        passages: 1,
        embedded: 1,
        cached: 0,
    }
}

fn content(lines: usize) -> String {
    "text\n".repeat(lines)
}

fn record(root_id: &str, path: &Path, content: &str) -> FileRecord {
    FileRecord {
        root_id: root_id.into(),
        path: path.into(),
        title: "title".into(),
        ext: path.extension().unwrap().to_string_lossy().to_string(),
        size: 1,
        modified: 1,
        modified_ns: 1,
        file_key: None,
        language: None,
        doc_context: None,
        lossy_replacements: 0,
        extract_recipe: None,
        content: content.into(),
    }
}

fn passages(lines: usize) -> Vec<PassageRecord> {
    (0..lines)
        .map(|ordinal| PassageRecord {
            ordinal: ordinal as i64,
            text: "text".into(),
            page: None,
            start: 0,
            end: 4,
            token_len: None,
            locator: None,
            heading_path: None,
        })
        .collect()
}

fn ocr(file_id: i64, outcome: usize, pages: usize, texts: usize) -> OcrCommit {
    let pages = u32::try_from(pages).unwrap();
    OcrCommit {
        file_id,
        engine_id: "fake".into(),
        engine_revision: "r1".into(),
        preprocessing_version: 1,
        outcome: ["ocred", "partial_ocred", "image_only", "unavailable"][outcome].into(),
        pages_total: pages,
        pages_ocred: pages,
        pages: (1..=pages)
            .map(|page| OcrPageRecord {
                page,
                mean_confidence: None,
                raster_sha256: [0; 32],
                text_sha256: [0; 32],
                characters: 4,
            })
            .collect(),
        passages: (0..texts)
            .map(|text| OcrPassageRecord {
                page: 1 + u32::try_from(text).unwrap() % pages,
                text: "scan".into(),
            })
            .collect(),
        version: seeky_core::FileSignature {
            size: 0,
            modified_ns: 0,
        },
        confirmed_pages: Vec::new(),
        expected_row: None,
        replaced_pages: vec![1],
        doc_context: None,
    }
}

// SPEC-0006-R64 (property): after any sequence of commands, reopens, and
// counting steps, the rows, the sums, and the totals hold what a full count of
// the stored data gives.
#[test]
fn file_semantic_matches_a_full_recount() {
    let mut runner = TestRunner::new(Config {
        cases: 64,
        ..Config::default()
    });
    runner
        .run(&prop::collection::vec(op(), 1..60), |ops| {
            let mut world = World::new();
            for op in ops {
                world.apply(op);
                world.check();
            }
            transaction(&world.conn, || count_files(&world.conn, Budget::UNLIMITED)).unwrap();
            world.check();
            Ok(())
        })
        .unwrap();
}

/// Run `ops` with a check after each one.
fn run(ops: impl IntoIterator<Item = Op>) -> World {
    let mut world = World::new();
    for op in ops {
        world.apply(op);
        world.check();
    }
    world
}

/// `b.rs` with three passages, the first one embedded, and a semantic job.
fn code_file_with_a_job() -> Vec<Op> {
    vec![
        Op::Write {
            root: 0,
            name: 1,
            lines: 3,
            coverage: None,
            job: false,
        },
        embed(false, false),
        Op::Enqueue {
            file: 0,
            semantic: true,
            generation: 1,
        },
    ]
}

/// Embed the first passage of the first file.
fn embed(building: bool, jobs: bool) -> Op {
    Op::Embed {
        building,
        file: 0,
        passages: 1,
        gone: false,
        jobs,
    }
}

fn files_complete(world: &World) -> u64 {
    coverage(&world.conn).unwrap()[0].files_complete
}

// ADR-0075, SPEC-0008-R31: the end of the job completes a source file, also when
// the batch that ends it brings no new vector.
#[test]
fn a_finished_job_completes_a_code_file() {
    let mut ops = code_file_with_a_job();
    assert_eq!(files_complete(&run(ops.clone())), 0);
    ops.push(embed(false, true));
    assert_eq!(files_complete(&run(ops.clone())), 1);
    ops.push(Op::PruneJobs { root: 0 });
    assert_eq!(files_complete(&run(ops)), 0);
}

// SPEC-0013-R19, ADR-0075: what a finished source file leaves without a vector
// is not owed, so its folder reaches 100 %; until the job is done it counts.
#[test]
fn a_folder_of_finished_code_is_fully_covered() {
    let read = |world: &World| {
        let root = root_coverage(&world.conn, &ChannelId::text())
            .unwrap()
            .into_iter()
            .find(|root| root.passages_embedded > 0)
            .unwrap();
        (root.passages_embedded, root.passages_total, root.coverage)
    };
    let mut ops = code_file_with_a_job();
    let (embedded, total, _) = read(&run(ops.clone()));
    assert_eq!((embedded, total), (1, 3));
    ops.push(embed(false, true));
    assert_eq!(read(&run(ops.clone())), (1, 1, 1.0));
    // A change of the file makes it owe its vectors again.
    ops.push(Op::PruneJobs { root: 0 });
    let (embedded, total, _) = read(&run(ops));
    assert_eq!((embedded, total), (1, 3));
}

// SPEC-0006-R64: the totals lose the vectors of a collected generation.
#[test]
fn totals_follow_a_collection() {
    let mut ops = code_file_with_a_job();
    ops.extend([Op::Begin { recipe: 3 }, Op::Count, Op::Switch]);
    let world = run(ops);
    assert_eq!(Totals::stored(&world.conn).unwrap().unwrap().vectors, 4);
    world.submit(WriteCommand::CollectGarbage);
    world.check();
    assert_eq!(Totals::stored(&world.conn).unwrap().unwrap().vectors, 3);
}

// SPEC-0006-R64: rows that other rules made are not trusted.
#[test]
fn rows_of_other_rules_are_counted_again() {
    let mut world = run(code_file_with_a_job());
    let expected = coverage(&world.conn).unwrap();
    world.store.take().unwrap().shutdown().unwrap();
    world
        .conn
        .execute_batch(
            "UPDATE file_semantic SET passages = 70;
             UPDATE root_semantic SET passages = 70;
             UPDATE store_meta SET value = '99' WHERE key LIKE 'total_%';
             UPDATE store_meta SET value = '0' WHERE key = 'status_rows_version';",
        )
        .unwrap();
    assert!(!kept(&world.conn).unwrap());
    prepare_and_count(&world.conn, None).unwrap();
    world.check();
    assert_eq!(coverage(&world.conn).unwrap(), expected);
}

/// The virtual-machine steps of everything that one status read asks for.
fn status_steps(conn: &mut Connection) -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    let read = |conn: &Connection| {
        coverage(conn).unwrap();
        root_coverage(conn, &ChannelId::text()).unwrap();
        counts(conn).unwrap();
        crate::jobs::backlog(conn).unwrap();
        crate::jobs::queued_since(conn).unwrap();
    };
    // Reads the schema and prepares the statements.
    read(conn);
    let steps = Arc::new(AtomicU64::new(0));
    let counter = steps.clone();
    conn.progress_handler(
        1,
        Some(move || {
            counter.fetch_add(1, Ordering::Relaxed);
            false
        }),
    )
    .unwrap();
    read(conn);
    conn.progress_handler(0, None::<fn() -> bool>).unwrap();
    steps.load(Ordering::Relaxed)
}

// SPEC-0006-R64, budget R7: the hardware-free half of the budget. Forty times
// the passages and vectors cost a status read nothing.
#[test]
fn status_steps_do_not_grow_with_passages() {
    let steps = [1, 40].map(|lines| {
        let mut world = run((0..2 * NAMES.len()).flat_map(|file| {
            [
                Op::Write {
                    root: file / NAMES.len(),
                    name: file % NAMES.len(),
                    lines,
                    coverage: Some((false, 1)),
                    job: false,
                },
                Op::Embed {
                    building: false,
                    file,
                    passages: lines,
                    gone: false,
                    jobs: false,
                },
            ]
        }));
        let coverage = coverage(&world.conn).unwrap();
        let expected = (2 * NAMES.len() * lines) as u64;
        assert_eq!(coverage[0].passages_embedded, expected);
        status_steps(&mut world.conn)
    });
    assert!(steps[0] > 0, "the counter works");
    assert_eq!(steps[0], steps[1]);
}

// SPEC-0006-R64: SQLite counts a table in one step of its virtual machine, so
// the test above cannot see `counts` go back to the tables.
#[test]
fn counts_come_from_the_stored_totals() {
    let world = run(code_file_with_a_job());
    let stored = Totals {
        files: 11,
        passages: 12,
        vectors: 13,
    };
    stored.store(&world.conn).unwrap();
    let counts = counts(&world.conn).unwrap();
    assert_eq!(
        (counts.documents, counts.chunks, counts.embeddings),
        (11, 12, 13)
    );
}

// SPEC-0006-R64: a row of `jobs` holds paths and spreads over many pages; the
// status needs only what the indexes hold.
#[test]
fn job_counts_read_no_job_row() {
    let world = run(code_file_with_a_job());
    let table: i64 = world
        .conn
        .query_row(
            "SELECT rootpage FROM sqlite_master WHERE name = 'jobs'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    for sql in [
        crate::jobs::COUNTS_SQL,
        crate::jobs::BACKLOG_SQL,
        crate::jobs::BACKOFF_SQL,
        crate::jobs::QUEUED_SINCE_SQL,
    ] {
        let mut statement = world.conn.prepare(&format!("EXPLAIN {sql}")).unwrap();
        let parameters = statement.parameter_count();
        let opened: Vec<(String, i64)> = statement
            .query_map(
                rusqlite::params_from_iter(std::iter::repeat_n(0_i64, parameters)),
                |row| Ok((row.get(1)?, row.get(3)?)),
            )
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let reads: Vec<i64> = opened
            .into_iter()
            .filter(|(opcode, _)| opcode == "OpenRead")
            .map(|(_, page)| page)
            .collect();
        assert!(!reads.is_empty(), "{sql}");
        assert!(!reads.contains(&table), "{sql} opens the table");
    }
}
