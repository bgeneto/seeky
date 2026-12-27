//! Removing rows does not make a commit merge the full-text index
//! (ADR-0098, SPEC-0006-R66), and steps of `MergeLexical` do it later (R67). The
//! unit tests in `lexical_merge.rs` show that FTS5 alone would.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{TestDir, raw};
use seeky_core::{FileId, RootId};
use seeky_store::{OcrCommit, OcrPassageRecord, Store, WriteCommand};
use std::path::PathBuf;

/// Passages of each file.
const LINES: usize = 1_500;

struct Corpus {
    dir: TestDir,
    store: Store,
    root: RootId,
}

fn body(seed: usize) -> String {
    (0..LINES)
        .map(|line| {
            let words: Vec<String> = (3..15)
                .map(|n| format!("w{}", (seed * LINES + line) * 31 * n % 99_991))
                .collect();
            format!("common {}\n", words.join(" "))
        })
        .collect()
}

impl Corpus {
    fn path(&self, file: usize) -> PathBuf {
        self.dir.join("corpus").join(format!("{file}.txt"))
    }

    fn write(&self, file: usize, body: &str) {
        common::write_file(&self.store, &self.root, &self.path(file), "doc", body).unwrap();
    }

    fn file(&self, file: usize) -> i64 {
        self.store
            .read()
            .unwrap()
            .file_ids_under_path(&self.root, &self.path(file))
            .unwrap()[0]
            .0
    }

    fn submit(&self, command: WriteCommand) {
        self.store.writer().submit(command).unwrap().wait().unwrap();
    }

    fn ocr(&self, file: usize, lines: Vec<String>) {
        self.submit(WriteCommand::CommitOcr(OcrCommit {
            file_id: self.file(file),
            engine_id: "test".into(),
            engine_revision: "1".into(),
            preprocessing_version: 1,
            outcome: "ocred".into(),
            pages_total: 1,
            pages_ocred: 1,
            pages: Vec::new(),
            passages: lines
                .into_iter()
                .map(|text| OcrPassageRecord { page: 1, text })
                .collect(),
            version: seeky_core::FileSignature {
                size: 0,
                modified_ns: 0,
            },
            confirmed_pages: Vec::new(),
            expected_row: None,
            replaced_pages: vec![1],
            doc_context: None,
        }));
    }

    fn table(&self) -> String {
        raw(&self.dir)
            .query_row(
                "SELECT name FROM sqlite_master WHERE sql LIKE '%USING fts5%text%'
                 AND name LIKE 'lexical_fts_%'",
                [],
                |row| row.get(0),
            )
            .unwrap()
    }

    fn pages(&self) -> i64 {
        raw(&self.dir)
            .query_row(
                &format!("SELECT COUNT(*) FROM {}_data", self.table()),
                [],
                |row| row.get(0),
            )
            .unwrap()
    }

    fn automerge(&self) -> i64 {
        raw(&self.dir)
            .query_row(
                &format!(
                    "SELECT COALESCE((SELECT v FROM {}_config WHERE k = 'automerge'), 4)",
                    self.table()
                ),
                [],
                |row| row.get(0),
            )
            .unwrap()
    }
}

fn corpus() -> Corpus {
    let dir = TestDir::new().unwrap();
    let store = common::open(&dir).unwrap();
    let root = common::add_root(&store, &dir.join("corpus")).unwrap();
    let corpus = Corpus { dir, store, root };
    // Small pages make an index of thousands of pages from little text.
    raw(&corpus.dir)
        .execute_batch(&format!(
            "INSERT INTO {0}({0}, rank) VALUES ('pgsz', 128)",
            corpus.table()
        ))
        .unwrap();
    for file in 0..3 {
        corpus.write(file, &body(file));
    }
    corpus
}

#[test]
fn no_command_that_removes_rows_merges_the_index() {
    // SPEC-0006-R66: every place that deletes rows, each after the other. The
    // pages of deleted rows stay until something merges them. A commit may still
    // merge a unit or two, a few hundred pages here.
    let corpus = corpus();
    corpus.ocr(2, body(3).lines().map(str::to_owned).collect());
    let mut pages = corpus.pages();
    assert!(
        pages > 4_000,
        "the index is too small to tell: {pages} pages"
    );

    type Removal<'a> = (&'a str, &'a dyn Fn(&Corpus));
    let removals: [Removal; 4] = [
        ("a file", &|corpus| {
            corpus.submit(WriteCommand::DeleteFile(FileId(corpus.file(0))));
        }),
        ("a new version of a file", &|corpus| {
            corpus.write(1, "one line");
        }),
        ("a new version of a scanned page", &|corpus| {
            corpus.ocr(2, vec!["one line".into()]);
        }),
        ("a folder", &|corpus| {
            let id = corpus.root.clone();
            corpus.submit(WriteCommand::RemoveRoot { id });
        }),
    ];
    for (what, remove) in removals {
        remove(&corpus);
        let left = corpus.pages();
        assert!(
            left > pages - pages / 5,
            "{what}: {pages} pages before, {left} after"
        );
        assert_eq!(corpus.automerge(), 4, "{what}");
        pages = left;
    }
}

#[test]
fn merge_step_changes_no_result_and_no_commit_seq() {
    // SPEC-0006-R67.
    let corpus = corpus();
    let hits = || {
        let snapshot = corpus.store.read().unwrap();
        ["common", "w31", "w62 w93 w4000", "w99"]
            .map(|query| common::lexical_ids(&snapshot, query, 5_000).unwrap())
    };
    let step = || corpus.submit(WriteCommand::MergeLexical { pages: 256 });
    while corpus.store.lexical_merge_due() {
        step();
    }

    corpus.submit(WriteCommand::DeleteFile(FileId(corpus.file(0))));
    assert!(corpus.store.lexical_merge_due(), "rows were deleted");
    let (before, pages) = (hits(), corpus.pages());
    let commit_seq = corpus.store.read().unwrap().commit_seq();
    let mut steps = 0;
    while corpus.store.lexical_merge_due() {
        step();
        steps += 1;
        assert!(hits() == before, "after step {steps}");
        assert!(steps < 1_000, "the steps must come to an end");
    }
    assert!(steps > 2, "one step does not do it all: {steps}");
    assert!(corpus.pages() < pages * 4 / 5, "the deleted rows are gone");
    assert_eq!(corpus.store.read().unwrap().commit_seq(), commit_seq);
    assert_eq!(corpus.automerge(), 4);
}
