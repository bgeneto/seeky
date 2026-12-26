//! A table that follows the commits answers as one that is loaded in full
//! (SPEC-0006-R77).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;
use crate::{
    BackendDefaults, EmbeddedUnit, FileRecord, OcrCommit, OcrPassageRecord, PassageRecord,
    ReadSnapshot, Store, StoreConfig, VolumeDiskSpace, WriteCommand,
};
use proptest::prelude::*;
use seeky_core::{
    BackendChoice, ChannelId, Concept, ConceptKind, Coverage, FileId, FileSet, FilenameQuery,
    FilenameScoring, GenerationId, GenerationRecipe, Metric, Modality, NameCounts, NameHit,
    PassageId, SpaceRecipe, UnitRef, VectorChoice, WordStart,
};
use std::path::PathBuf;

const FOLDERS: [&str; 5] = ["", "projetos", "Projetos Antigos/2024", "rel2024", "a/b"];
const NAMES: [&str; 8] = [
    "relatorio anual.pdf",
    "RelatorioFinal.docx",
    "nota fiscal 31.pdf",
    "leia-me",
    "foto.JPG",
    "a.pdf.pdf",
    "zebra.xyz",
    // Whole words that others only begin with.
    "rel ze pro.txt",
];
/// Equal texts give copies; no text gives a file without a passage.
const TEXTS: [&str; 4] = ["", "um texto", "um texto\ncom duas partes", "outro texto"];

fn semantic_recipe() -> GenerationRecipe {
    let defaults = BackendDefaults::default();
    GenerationRecipe {
        format: GenerationRecipe::FORMAT,
        channel: ChannelId::text(),
        space: Some(SpaceRecipe {
            space_id: "test/space".into(),
            model_id: "test/model".into(),
            revision: "r1".into(),
            dimension: 2,
            tokenizer_revision: "t1".into(),
            input_recipe_version: crate::TEXT_INPUT_RECIPE_VERSION,
            parity_group: "pg-test".into(),
            image_preprocessing: None,
        }),
        chunking_key: Some(crate::TEXT_CHUNKING_KEY.to_string()),
        lexical: Some(defaults.lexical),
        filename: Some(defaults.filename),
        vectors: vec![VectorChoice {
            modality: Modality::Text,
            backend: BackendChoice {
                backend: "exact-f32".into(),
                backend_version: 1,
                config: "{}".into(),
            },
            encoding: "f32le".into(),
            metric: Metric::Dot,
        }],
    }
}

struct World {
    store: Store,
    generation: GenerationId,
    folder: tempfile::TempDir,
}

impl World {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::open(
            StoreConfig::new(folder.path().join("data")),
            std::sync::Arc::new(VolumeDiskSpace::new(folder.path())),
        )
        .unwrap();
        let generation = store.ensure_text_generation(semantic_recipe()).unwrap();
        let world = Self {
            store,
            generation,
            folder,
        };
        world.run(WriteCommand::AddRoot {
            path: world.root_path(0),
        });
        world.run(WriteCommand::AddRoot {
            path: world.root_path(1),
        });
        world
    }

    /// Submit a command. Some of the random ones fail, and change nothing.
    fn run(&self, command: WriteCommand) -> bool {
        self.store.writer().submit(command).unwrap().wait().is_ok()
    }

    fn root_path(&self, root: usize) -> String {
        let name = ["docs", "arquivo", "extra"][root];
        self.folder.path().join(name).to_string_lossy().into_owned()
    }

    /// The ID of a root, which is the hash of its path.
    fn root_id(&self, root: usize) -> String {
        crate::hash_key(self.root_path(root).as_bytes())
    }

    fn path(&self, root: usize, rel_path: &str) -> PathBuf {
        let mut path = PathBuf::from(self.root_path(root));
        path.extend(rel_path.split('/'));
        path
    }

    fn files(&self) -> Vec<FileId> {
        self.store
            .read()
            .unwrap()
            .with(|connection| {
                Ok(connection
                    .prepare("SELECT id FROM files ORDER BY id")
                    .unwrap()
                    .query_map([], |row| row.get(0).map(FileId))
                    .unwrap()
                    .map(|id| id.unwrap())
                    .collect())
            })
            .unwrap()
    }

    fn record(&self, root: usize, rel_path: &str, text: usize) -> (FileRecord, Vec<PassageRecord>) {
        let path = self.path(root, rel_path);
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let (title, ext) = name.rsplit_once('.').unwrap_or((&name, ""));
        let content = TEXTS[text];
        let file = FileRecord {
            root_id: self.root_id(root),
            title: title.to_owned(),
            ext: ext.to_ascii_lowercase(),
            size: content.len() as i64,
            modified: 1_700_000_000 + text as i64,
            modified_ns: 1_700_000_000_000_000_000 + text as i64,
            file_key: None,
            language: None,
            doc_context: None,
            lossy_replacements: 0,
            extract_recipe: None,
            content: content.to_owned(),
            path,
        };
        let passages = content
            .lines()
            .enumerate()
            .map(|(ordinal, line)| PassageRecord {
                ordinal: ordinal as i64,
                text: line.to_owned(),
                page: None,
                start: 0,
                end: line.len() as i64,
                token_len: None,
                locator: None,
                heading_path: None,
            })
            .collect();
        (file, passages)
    }

    fn write(&self, root: usize, rel_path: &str, text: usize) -> bool {
        let (file, passages) = self.record(root, rel_path, text);
        self.run(WriteCommand::CommitFile {
            file,
            passages,
            jobs_done: Vec::new(),
        })
    }

    /// The vector of the first passage of a file that has one.
    fn embed(&self) -> bool {
        let passage: Option<i64> = self
            .store
            .read()
            .unwrap()
            .with(|connection| {
                Ok(connection
                    .query_row("SELECT MIN(id) FROM passages", [], |row| row.get(0))
                    .unwrap())
            })
            .unwrap();
        let Some(passage) = passage else {
            return false;
        };
        self.run(WriteCommand::CommitEmbeddings {
            generation: self.generation,
            entries: vec![EmbeddedUnit {
                unit: UnitRef::Passage(PassageId(passage)),
                parity_group: "pg-test".to_owned(),
                input: "um texto".to_owned(),
                values: vec![1.0, 0.0],
            }],
            jobs_done: Vec::new(),
        })
    }

    fn table(&self) -> Arc<NameTable> {
        self.store.read().unwrap().name_table().unwrap()
    }
}

fn queries() -> Vec<FilenameQuery> {
    let mut queries: Vec<FilenameQuery> = [
        "relatorio anual",
        "projetos 31",
        "pdf",
        "xyz final",
        "rel",
        "docs foto",
        "arquivo leia",
        "a.pdf",
    ]
    .map(FilenameQuery::scored)
    .into();
    // Words that are searched by their start unless the names have them and
    // their other form (SPEC-0010-R82).
    for (word, other) in [("relat", "foto"), ("ze", "leia"), ("pro", "antigos")] {
        queries.push(with_another_form(word, other));
    }
    queries
}

fn with_another_form(word: &str, other: &str) -> FilenameQuery {
    FilenameQuery {
        text: word.to_owned(),
        concepts: vec![Concept {
            word: word.to_owned(),
            forms: vec![word.to_owned(), other.to_owned()],
            kind: ConceptKind::Word,
            start: WordStart::WhenAlone,
        }],
        scoring: FilenameScoring::Scored,
    }
}

/// The hits and the counts of one search.
fn answers(
    table: &Arc<NameTable>,
    query: &FilenameQuery,
    filter: Option<&FileSet>,
    counted: &[FileId],
) -> (Vec<NameHit>, Option<NameCounts>) {
    let answer = table.search(query, 40, filter);
    let counts = answer
        .evidence
        .map(|evidence| evidence.counts(counted).unwrap());
    (answer.files, counts)
}

/// The asked files and the members of each identity with copies.
type Groups = Vec<(Vec<FileId>, Vec<(FileId, f32, i64)>)>;

fn copies(table: &NameTable, files: &[FileId], filter: Option<&FileSet>) -> Groups {
    table
        .copies_of(&FilenameQuery::scored("relatorio"), files, filter)
        .into_iter()
        .map(|copies| {
            let members = copies
                .members
                .iter()
                .map(|member| (member.file, member.score, member.modified))
                .collect();
            (copies.asked, members)
        })
        .collect()
}

fn extensions_of_the_database(snapshot: &ReadSnapshot) -> Vec<String> {
    snapshot
        .with(|connection| {
            Ok(connection
                .prepare("SELECT DISTINCT ext FROM files WHERE ext != '' ORDER BY ext")
                .unwrap()
                .query_map([], |row| row.get(0))
                .unwrap()
                .map(|ext| ext.unwrap())
                .collect())
        })
        .unwrap()
}

/// Every answer of `followed` is the answer of `full`.
fn assert_same(followed: &Arc<NameTable>, full: &Arc<NameTable>, files: &[FileId]) {
    // Also an ID that no file has, and those of removed files.
    let counted: Vec<FileId> = (0..=files.last().map_or(0, |file| file.0) + 1)
        .map(FileId)
        .collect();
    let half = FileSet::new(files.iter().copied().step_by(2).collect());
    for filter in [None, Some(&half)] {
        for query in queries() {
            assert_eq!(
                answers(followed, &query, filter, &counted),
                answers(full, &query, filter, &counted),
                "{:?} with filter {}",
                query.text,
                filter.is_some()
            );
        }
        assert_eq!(
            copies(followed, files, filter),
            copies(full, files, filter),
            "copies"
        );
    }
    assert_eq!(followed.has_copies(), full.has_copies());
    assert_eq!(followed.extensions(), full.extensions());
    for words in [
        &["projetos"][..],
        &["relatorio"],
        &["xyz"],
        &["antigos"],
        &["nota", "fiscal"],
        &["pdf"],
    ] {
        let words: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
        assert_eq!(
            followed.files_with(&words),
            full.files_with(&words),
            "{words:?}"
        );
        assert_eq!(
            followed.has_folder(&words),
            full.has_folder(&words),
            "{words:?}"
        );
        let chains = [words];
        assert_eq!(followed.files_below(&chains), full.files_below(&chains));
    }
    for chain in [
        &["docs"][..],
        &["arquivo", "projetos"],
        &["extra"],
        &["a", "b"],
    ] {
        let chain: Vec<String> = chain.iter().map(|word| (*word).to_owned()).collect();
        assert_eq!(
            followed.has_folder(&chain),
            full.has_folder(&chain),
            "{chain:?}"
        );
        let chains = [chain];
        assert_eq!(followed.files_below(&chains), full.files_below(&chains));
    }
}

/// One write command. The numbers pick among the files, folders, and roots
/// that there are.
#[derive(Clone, Debug)]
enum Op {
    Write(usize, usize, usize, usize),
    Segment(usize, usize, usize, usize),
    Ocr(usize, usize),
    Rename(usize, usize, usize),
    Move(usize, usize, usize, usize),
    RenamePrefix(usize, usize, usize),
    Delete(usize),
    RemovePath(usize, usize),
    RemovePaths(usize, usize, usize),
    PruneMissing(usize, usize),
    Embed,
    AddRoot(usize),
    RemoveRoot(usize),
    RecordRootRemoval(usize),
    FinishRootRemovals,
}

fn op() -> impl Strategy<Value = Op> {
    let root = 0..3_usize;
    let folder = 0..FOLDERS.len();
    let name = 0..NAMES.len();
    let text = 0..TEXTS.len();
    prop_oneof![
        10 => (root.clone(), folder.clone(), name.clone(), text.clone())
            .prop_map(|(a, b, c, d)| Op::Write(a, b, c, d)),
        2 => (root.clone(), folder.clone(), name.clone(), text.clone())
            .prop_map(|(a, b, c, d)| Op::Segment(a, b, c, d)),
        2 => (0..20_usize, text).prop_map(|(a, b)| Op::Ocr(a, b)),
        3 => (0..20_usize, folder.clone(), name.clone()).prop_map(|(a, b, c)| Op::Rename(a, b, c)),
        2 => (0..20_usize, root.clone(), folder.clone(), name.clone())
            .prop_map(|(a, b, c, d)| Op::Move(a, b, c, d)),
        2 => (root.clone(), folder.clone(), folder.clone())
            .prop_map(|(a, b, c)| Op::RenamePrefix(a, b, c)),
        2 => (0..20_usize).prop_map(Op::Delete),
        1 => (root.clone(), folder.clone()).prop_map(|(a, b)| Op::RemovePath(a, b)),
        1 => (root.clone(), folder.clone(), name).prop_map(|(a, b, c)| Op::RemovePaths(a, b, c)),
        1 => (root.clone(), folder).prop_map(|(a, b)| Op::PruneMissing(a, b)),
        1 => Just(Op::Embed),
        1 => root.clone().prop_map(Op::AddRoot),
        1 => root.clone().prop_map(Op::RemoveRoot),
        1 => root.prop_map(Op::RecordRootRemoval),
        1 => Just(Op::FinishRootRemovals),
    ]
}

fn rel_path(folder: usize, name: usize) -> String {
    match FOLDERS[folder] {
        "" => NAMES[name].to_owned(),
        folder => format!("{folder}/{}", NAMES[name]),
    }
}

fn apply(world: &World, op: &Op) {
    let files = world.files();
    let file = |pick: usize| (!files.is_empty()).then(|| files[pick % files.len()]);
    let folder = |folder: usize| match FOLDERS[folder] {
        "" => "projetos".to_owned(),
        folder => folder.to_owned(),
    };
    match *op {
        Op::Write(root, dir, name, text) => {
            world.write(root, &rel_path(dir, name), text);
        }
        Op::Segment(root, dir, name, text) => {
            let (file, passages) = world.record(root, &rel_path(dir, name), text);
            world.run(WriteCommand::CommitFileSegment {
                file,
                passages,
                coverage: Coverage {
                    complete: false,
                    ..Coverage::complete()
                },
                pending_job: None,
                jobs_done: Vec::new(),
            });
        }
        Op::Ocr(pick, text) => {
            if let Some(file) = file(pick) {
                let passages: Vec<OcrPassageRecord> = TEXTS[text]
                    .lines()
                    .zip(1..)
                    .map(|(line, page)| OcrPassageRecord {
                        page,
                        text: line.to_owned(),
                    })
                    .collect();
                world.run(WriteCommand::CommitOcr(OcrCommit {
                    file_id: file.0,
                    engine_id: "test/ocr".to_owned(),
                    engine_revision: "1".to_owned(),
                    preprocessing_version: 1,
                    outcome: "ocred".to_owned(),
                    pages_total: 2,
                    pages_ocred: passages.len() as u32,
                    pages: Vec::new(),
                    passages,
                    replaced_pages: vec![1],
                    doc_context: None,
                }));
            }
        }
        Op::Rename(pick, dir, name) => {
            if let Some(id) = file(pick) {
                let rel_path = rel_path(dir, name);
                let path = world.path(0, &rel_path).to_string_lossy().into_owned();
                world.run(WriteCommand::RenameFile { id, rel_path, path });
            }
        }
        Op::Move(pick, root, dir, name) => {
            if let Some(id) = file(pick) {
                let rel_path = rel_path(dir, name);
                let path = world.path(root, &rel_path).to_string_lossy().into_owned();
                world.run(WriteCommand::MoveFile {
                    id,
                    root_id: world.root_id(root),
                    rel_path,
                    path,
                });
            }
        }
        Op::RenamePrefix(root, from, to) => {
            world.run(WriteCommand::RenamePrefix {
                root_id: world.root_id(root),
                from: folder(from),
                to: folder(to),
            });
        }
        Op::Delete(pick) => {
            if let Some(id) = file(pick) {
                world.run(WriteCommand::DeleteFile(id));
            }
        }
        Op::RemovePath(root, dir) => {
            world.run(WriteCommand::RemovePath {
                root_id: world.root_id(root),
                rel_path: folder(dir),
            });
        }
        Op::RemovePaths(root, dir, name) => {
            world.run(WriteCommand::RemovePaths {
                root_id: world.root_id(root),
                rel_paths: vec![rel_path(dir, name), rel_path(0, name)],
            });
        }
        Op::PruneMissing(root, dir) => {
            let keep = (0..NAMES.len())
                .map(|name| world.path(root, &rel_path(dir, name)))
                .collect();
            world.run(WriteCommand::PruneMissing {
                root_id: world.root_id(root),
                keep,
            });
        }
        Op::Embed => {
            world.embed();
        }
        Op::AddRoot(root) => {
            world.run(WriteCommand::AddRoot {
                path: world.root_path(root),
            });
        }
        Op::RemoveRoot(root) => {
            world.run(WriteCommand::RemoveRoot {
                id: world.root_id(root),
            });
        }
        Op::RecordRootRemoval(root) => {
            world.run(WriteCommand::RecordRootRemoval {
                id: world.root_id(root),
            });
        }
        Op::FinishRootRemovals => {
            world.run(WriteCommand::FinishRootRemovals { max_passages: 3 });
        }
    }
}

/// The table of the cache, and one that follows with a small limit, so that the
/// two parts are joined too.
struct Followers {
    joined: Arc<NameTable>,
    commit: u64,
}

impl Followers {
    fn check(&mut self, world: &World, join_above: usize) {
        let snapshot = world.store.read().unwrap();
        let cached = snapshot.name_table().unwrap();
        let commit = snapshot.commit_seq().0;
        let full = Arc::new(snapshot.with(NameTable::load).unwrap());
        let files = world.files();
        assert_same(&cached, &full, &files);

        let known = {
            let cache = world.store.inner.folded_filenames.inner.lock().unwrap();
            cache
                .log
                .covers(self.commit, commit)
                .then(|| cache.log.between(self.commit, commit).0)
        };
        self.joined = match known {
            Some(changed) => Arc::new(
                snapshot
                    .with(|connection| self.joined.follow(connection, &changed, join_above))
                    .unwrap(),
            ),
            None => Arc::clone(&full),
        };
        self.commit = commit;
        assert_same(&self.joined, &full, &files);
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 24,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    // SPEC-0006-R77
    #[test]
    fn names_after_a_commit_equal_a_full_reload(
        first in proptest::collection::vec(op(), 0..12),
        then in proptest::collection::vec(proptest::collection::vec(op(), 1..4), 1..10),
        join_above in 0..6_usize,
    ) {
        let world = World::new();
        for (at, name) in (0..6).zip(0..) {
            world.write(at % 2, &rel_path(at % FOLDERS.len(), name), at % TEXTS.len());
        }
        for op in &first {
            apply(&world, op);
        }
        let mut followers = Followers {
            joined: world.table(),
            commit: world.store.commit_seq().0,
        };
        for ops in &then {
            for op in ops {
                apply(&world, op);
            }
            followers.check(&world, join_above);
        }
    }
}

// SPEC-0006-R77
#[test]
fn a_repaired_identity_is_followed() {
    let world = World::new();
    assert!(world.write(0, "um.txt", 2));
    assert!(world.write(1, "dois.txt", 2));
    // As an older version left them.
    let database = rusqlite::Connection::open(world.folder.path().join("data/seeky.db")).unwrap();
    database
        .execute(
            "UPDATE files SET content_hash = ?1",
            [blake3::hash(b"").as_bytes().as_slice()],
        )
        .unwrap();
    database
        .execute(
            "DELETE FROM store_meta WHERE key LIKE 'file_identity_v1%'",
            [],
        )
        .unwrap();
    world.store.relieve_memory_pressure();
    let before = world.table();
    assert!(!before.has_copies());

    assert!(world.run(WriteCommand::RepairFileIdentities { max_files: 10 }));
    let after = world.table();
    assert!(Arc::ptr_eq(&before.large, &after.large), "it follows");
    assert!(after.has_copies());
}

// SPEC-0006-R77: the update that keeps the recognized text of a touched file
// writes its row only.
#[test]
fn a_touched_recognized_file_is_followed() {
    let world = World::new();
    assert!(world.write(0, "foto.JPG", 0));
    let file = world.files()[0];
    apply(&world, &Op::Ocr(0, 1));
    let before = world.table();

    let (mut record, passages) = world.record(0, "foto.JPG", 0);
    record.modified += 60;
    assert!(world.run(WriteCommand::CommitFile {
        file: record,
        passages,
        jobs_done: Vec::new(),
    }));
    let after = world.table();
    assert_eq!(world.files(), [file], "the row stays");
    assert!(Arc::ptr_eq(&before.large, &after.large), "it follows");
    let full = world.store.read().unwrap().with(NameTable::load).unwrap();
    assert_eq!(
        after.entry(after.find(file.0).unwrap()).modified,
        full.entry(0).modified
    );
}

// SPEC-0006-R77
#[test]
fn a_change_of_the_roots_loads_the_table_again() {
    let world = World::new();
    assert!(world.write(0, "um.txt", 1));
    let mut before = world.table();
    for command in [
        WriteCommand::AddRoot {
            path: world.root_path(2),
        },
        WriteCommand::RemoveRoot {
            id: world.root_id(2),
        },
        WriteCommand::RecordRootRemoval {
            id: world.root_id(1),
        },
        WriteCommand::FinishRootRemovals { max_passages: 10 },
    ] {
        assert!(world.run(command));
        let after = world.table();
        assert!(!Arc::ptr_eq(&before.large, &after.large));
        before = after;
    }
}

// SPEC-0006-R77
#[test]
fn a_vector_commit_does_not_reload_names() {
    let world = World::new();
    assert!(world.write(0, "relatorio.txt", 1));
    let before = world.table();

    assert!(world.embed());
    assert!(world.run(WriteCommand::Settings(vec![(
        "key".to_owned(),
        "1".to_owned()
    )])));
    assert!(Arc::ptr_eq(&before, &world.table()), "no row is read");

    // A file that changes is read, and only it.
    assert!(world.write(0, "outro.txt", 3));
    let after = world.table();
    assert!(Arc::ptr_eq(&before.large, &after.large));
    assert_eq!(after.small.entries.len(), 1);
}

// SPEC-0006-R77
#[test]
fn an_older_snapshot_does_not_see_newer_names() {
    let world = World::new();
    assert!(world.write(0, "relatorio um.txt", 1));
    let _first = world.table();
    assert!(world.write(0, "relatorio dois.txt", 1));
    let older = world.store.read().unwrap();
    assert!(world.embed());
    let between = world.store.read().unwrap();
    assert!(world.write(0, "relatorio tres.txt", 3));
    let newer = world.store.read().unwrap();
    // It follows while the older snapshots are open.
    let newest = newer.name_table().unwrap();

    let found = |snapshot: &ReadSnapshot| {
        let table = snapshot.name_table().unwrap();
        let mut ids: Vec<i64> = table
            .search(&FilenameQuery::scored("relatorio"), 10, None)
            .files
            .iter()
            .map(|hit| hit.file.0)
            .collect();
        ids.sort_unstable();
        ids
    };
    assert_eq!(found(&newer).len(), 3);
    assert_eq!(found(&older).len(), 2);
    assert_eq!(found(&between).len(), 2);
    // What an older snapshot loads is not kept.
    assert!(Arc::ptr_eq(&newest, &world.table()));
}

// SPEC-0006-R77: a vector commit between two states changes no name, so both
// have one table, also the older one.
#[test]
fn a_snapshot_before_a_vector_commit_takes_the_newer_table() {
    let world = World::new();
    assert!(world.write(0, "relatorio.txt", 1));
    let older = world.store.read().unwrap();
    assert!(world.embed());
    let newer = world.table();
    assert!(Arc::ptr_eq(&newer, &older.name_table().unwrap()));
}

// SPEC-0006-R77: a removed name does not count, also not for whether a word
// is matched by its start (SPEC-0010-R82).
#[test]
fn a_removed_name_does_not_stop_the_start_of_a_word() {
    let world = World::new();
    assert!(world.write(0, "rel.txt", 1));
    assert!(world.write(0, "relatorio.txt", 3));
    assert!(world.write(0, "rels.txt", 2));
    let files = world.files();
    let found = |table: &Arc<NameTable>| -> Vec<FileId> {
        let answer = table.search(&with_another_form("rel", "rels"), 10, None);
        let mut found: Vec<FileId> = answer.files.iter().map(|hit| hit.file).collect();
        found.sort_unstable();
        found
    };
    // Both are there as whole words.
    let before = world.table();
    assert_eq!(found(&before), [files[0], files[2]]);
    assert!(world.run(WriteCommand::DeleteFile(files[0])));
    let after = world.table();
    assert!(Arc::ptr_eq(&before.large, &after.large), "it follows");
    assert_eq!(found(&after), [files[1], files[2]]);
}

// SPEC-0006-R77
#[test]
fn the_extension_list_after_a_commit_equals_the_query() {
    let world = World::new();
    let check = |expected: &[&str]| {
        let snapshot = world.store.read().unwrap();
        let listed = snapshot.file_extensions().unwrap();
        assert_eq!(listed, extensions_of_the_database(&snapshot));
        assert_eq!(listed, expected);
    };
    check(&[]);
    assert!(world.write(0, "um.pdf", 1));
    assert!(world.write(0, "dois.pdf", 1));
    assert!(world.write(0, "sem", 1));
    check(&["pdf"]);
    assert!(world.write(1, "tres.docx", 1));
    check(&["docx", "pdf"]);
    let files = world.files();
    assert!(world.run(WriteCommand::DeleteFile(files[0])));
    check(&["docx", "pdf"]);
    let path = world.path(0, "dois.md").to_string_lossy().into_owned();
    assert!(world.run(WriteCommand::RenameFile {
        id: files[1],
        rel_path: "dois.md".to_owned(),
        path,
    }));
    check(&["docx", "md"]);
    assert!(world.run(WriteCommand::DeleteFile(files[3])));
    check(&["md"]);
}

// SPEC-0006-R77
#[test]
fn the_small_part_is_joined_at_its_limit() {
    assert_eq!(join_limit(0), 1_000);
    assert_eq!(join_limit(50_000), 1_000);
    assert_eq!(join_limit(100_000), 2_000);

    let world = World::new();
    for name in 0..6 {
        assert!(world.write(name % 2, &rel_path(name % FOLDERS.len(), name), name % 4));
    }
    let start = world.table();
    let files = world.files();
    let mut commit = world.store.commit_seq().0;
    let mut table = Arc::clone(&start);
    let mut follow = |table: &Arc<NameTable>| {
        let snapshot = world.store.read().unwrap();
        let now = snapshot.commit_seq().0;
        let changed = {
            let cache = world.store.inner.folded_filenames.inner.lock().unwrap();
            cache.log.between(commit, now).0
        };
        commit = now;
        let followed = Arc::new(
            snapshot
                .with(|connection| table.follow(connection, &changed, 3))
                .unwrap(),
        );
        let full = Arc::new(snapshot.with(NameTable::load).unwrap());
        assert_same(&followed, &full, &world.files());
        followed
    };

    // Two files that differ: one is new, one is removed.
    assert!(world.write(0, "novo.pdf", 1));
    assert!(world.run(WriteCommand::DeleteFile(files[0])));
    table = follow(&table);
    assert!(Arc::ptr_eq(&table.large, &start.large));
    assert_eq!((table.changed.len(), table.small.entries.len()), (2, 1));
    // A file that comes and goes does not differ.
    assert!(world.write(1, "vai.pdf", 1));
    table = follow(&table);
    let passing = *world.files().last().unwrap();
    assert!(world.run(WriteCommand::DeleteFile(passing)));
    table = follow(&table);
    assert_eq!((table.changed.len(), table.small.entries.len()), (2, 1));
    // The third one is the limit.
    assert!(world.write(1, "mais.pdf", 1));
    table = follow(&table);
    assert!(Arc::ptr_eq(&table.large, &start.large));
    assert_eq!((table.changed.len(), table.small.entries.len()), (3, 2));
    // The fourth joins the parts.
    assert!(world.write(1, "resto.pdf", 2));
    table = follow(&table);
    assert!(!Arc::ptr_eq(&table.large, &start.large));
    assert_eq!((table.changed.len(), table.small.entries.len()), (0, 0));
    assert_eq!(table.large.entries.len(), 8);
}

#[test]
fn the_log_keeps_no_more_files_than_it_may() {
    let changed = |files: std::ops::Range<i64>| NameChanges {
        files: files.collect(),
        roots: false,
    };
    let mut log = Log::default();
    log.note(5, &changed(0..2), 3);
    log.note(6, &changed(2..3), 3);
    assert!(log.covers(4, 6));
    assert_eq!(log.between(4, 6), (vec![0, 1, 2], 6));
    // The oldest are dropped, and with them their commit.
    log.note(7, &changed(3..4), 3);
    assert!(!log.covers(4, 7));
    assert!(log.covers(5, 7));
    log.note(8, &changed(0..4), 3);
    assert!(!log.covers(7, 8));
    assert!(log.covers(8, 8));
    // A change of the roots leaves nothing to follow.
    log.note(
        9,
        &NameChanges {
            roots: true,
            ..changed(0..1)
        },
        3,
    );
    assert!(!log.covers(8, 9));
    assert_eq!(log.unchanged_since(9), 9);
    // Neither does a commit that was not told.
    log.note(11, &changed(1..2), 3);
    assert!(!log.covers(9, 11));
    assert!(log.covers(10, 11));
}
