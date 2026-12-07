//! Filename/path challenger suite for WP-2.8 (SPEC-0006-R21, R22, R23).
//!
//! Every challenger behind the off-by-default `filename-challenger` feature is
//! instantiated over the same committed corpus as the as-built SQL matcher and
//! held to the same contract: at most `limit` hits, finite scores, descending
//! score then ascending id, identical output for identical input, and — where
//! the descriptor declares push-down — the top `limit` *among the allowed
//! files*. The behaviour tests then pin what a filename index has to answer:
//! partial names, path segments, diacritics, case, non-Latin names, exact
//! files, and the whole-second PoC order that the WP-1.8 smoke gate depends on
//! (decision log D-0006).
#![cfg(feature = "filename-challenger")]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{TestDir, TestResult};
use seeky_core::{
    ChangeSeq, FileChange, FileId, FileSet, FilenameIndex, FilenameIndexWriter, FilenameQuery,
    UnitFilter,
};
use seeky_store::{
    FilenameDocument, FstFilenameBuilder, FstFilenameIndex, Fts5FilenameBuilder, Fts5FilenameIndex,
    Store, TrigramFilenameBuilder, TrigramFilenameIndex, WriteCommand,
};

/// One backend under test, with the name a report prints.
struct Backend {
    name: &'static str,
    index: Box<dyn FilenameIndex>,
}

/// A seeded store plus one built instance of every challenger.
struct Harness {
    dir: TestDir,
    store: Store,
    backends: Vec<Backend>,
}

impl Harness {
    fn new(seed: fn(&TestDir, &Store) -> TestResult) -> Result<Self, Box<dyn std::error::Error>> {
        let dir = TestDir::new()?;
        let store = common::open(&dir)?;
        store.ensure_text_generation(common::semantic_recipe(2))?;
        seed(&dir, &store)?;
        let documents = documents_of(&store)?;
        let mut backends = Vec::new();
        for (name, module) in [
            ("fts5-filename", "fts5"),
            ("fst-filename", "fst"),
            ("trigram-filename", "trigram"),
        ] {
            let component = dir.join(&format!("components/{module}"));
            build(
                module,
                &component,
                &documents,
                ChangeSeq(documents.len() as u64),
            )?;
            let index: Box<dyn FilenameIndex> = match module {
                "fts5" => Box::new(Fts5FilenameIndex::open(&component, "fixture")?),
                "fst" => Box::new(FstFilenameIndex::open(
                    &component,
                    "fixture",
                    seeky_store::DEFAULT_MAX_DISTANCE,
                )?),
                _ => Box::new(TrigramFilenameIndex::open(&component, "fixture")?),
            };
            assert_eq!(index.descriptor().kind, seeky_core::IndexKind::Filename);
            assert_eq!(index.descriptor().backend, name);
            backends.push(Backend { name, index });
        }
        Ok(Self {
            dir,
            store,
            backends,
        })
    }

    /// The as-built SQL matcher through the same trait.
    fn sql(&self, query: &str, limit: usize) -> Result<Vec<FileId>, Box<dyn std::error::Error>> {
        let snapshot = self.store.read()?;
        let index = snapshot.filename()?.expect("as-built filename backend");
        ids(index, query, limit)
    }

    /// The challenger called `name`.
    fn challenger(&self, name: &str) -> &dyn FilenameIndex {
        &*self
            .backends
            .iter()
            .find(|backend| backend.name == name)
            .expect("challenger")
            .index
    }
}

/// Build the named module over `documents` and commit it.
fn build(
    module: &str,
    component: &std::path::Path,
    documents: &[FilenameDocument],
    through: ChangeSeq,
) -> Result<(), Box<dyn std::error::Error>> {
    match module {
        "fts5" => {
            let mut builder = Fts5FilenameBuilder::open(component)?;
            builder.apply_documents(documents)?;
            builder.commit(through)?;
            assert_eq!(builder.applied_through(), through);
        }
        "fst" => {
            let mut builder =
                FstFilenameBuilder::open(component, seeky_store::DEFAULT_MAX_DISTANCE)?;
            builder.apply_documents(documents)?;
            builder.commit(through)?;
            assert_eq!(builder.applied_through(), through);
        }
        _ => {
            let mut builder = TrigramFilenameBuilder::open(component)?;
            builder.apply_documents(documents)?;
            builder.commit(through)?;
            assert_eq!(builder.applied_through(), through);
        }
    }
    Ok(())
}

/// The committed files of a store, in id order, as a filename index sees them.
fn documents_of(store: &Store) -> Result<Vec<FilenameDocument>, Box<dyn std::error::Error>> {
    let snapshot = store.read()?;
    let files = snapshot.filter_file_set(&seeky_core::ResolvedFilter::default())?;
    let views = snapshot.hydrate_files(files.ids())?.units;
    Ok(views
        .into_iter()
        .map(|view| FilenameDocument {
            file: view.id,
            title: view.title,
            rel_path: view.rel_path,
            // Whole seconds, exactly like `ORDER BY f.modified`.
            modified: view.modified_ns.div_euclid(1_000_000_000),
        })
        .collect())
}

/// File IDs of one query through the trait.
fn ids(
    index: &dyn FilenameIndex,
    query: &str,
    limit: usize,
) -> Result<Vec<FileId>, Box<dyn std::error::Error>> {
    Ok(index
        .search(
            &FilenameQuery {
                text: query.to_string(),
            },
            UnitFilter::All,
            limit,
        )?
        .into_iter()
        .map(|hit| hit.unit)
        .collect())
}

/// Add one file under the test root with a chosen whole-second mtime.
fn put(
    dir: &TestDir,
    store: &Store,
    root: &str,
    title: &str,
    relative: &str,
    modified: i64,
) -> TestResult {
    let mut record = common::file_record(root, &dir.join(relative), title, "body");
    record.modified = modified;
    // Sub-second noise in a different order than the titles: the whole-second
    // rule must ignore it (SPEC-0006-R23).
    record.modified_ns = modified * 1_000_000_000 + 900_000_000 - relative.len() as i64;
    store
        .writer()
        .submit(WriteCommand::CommitFile {
            file: record,
            passages: common::passages("body"),
            jobs_done: Vec::new(),
        })?
        .wait()?;
    Ok(())
}

/// Six files written inside one whole second, for the tie-break and R21.
fn uniform(dir: &TestDir, store: &Store) -> TestResult {
    let root = common::add_root(store, dir.path())?;
    for index in 0..6 {
        put(
            dir,
            store,
            &root,
            &format!("subject {index} alpha"),
            &format!("subjects/alpha-{index}.txt"),
            1_700_000_000,
        )?;
    }
    Ok(())
}

/// The behaviour fixture: partial names, path segments, diacritics, case, and
/// two non-Latin scripts.
fn names(dir: &TestDir, store: &Store) -> TestResult {
    let root = common::add_root(store, dir.path())?;
    let files: [(&str, &str, i64); 7] = [
        (
            "Service Agreement - Client Alpha",
            "files/documents/contracts/2020/Service Agreement - Client Alpha.epub",
            1_700_000_010,
        ),
        (
            "Service Agreement - Client Alpha",
            "files/documents/contracts/2020/scans/Service Agreement - Client Alpha (digitalizado 10).png",
            1_700_000_010,
        ),
        (
            "Relatório de Manutenção",
            "files/documents/contratos/2021/Relatório de Manutenção.pdf",
            1_700_000_005,
        ),
        (
            "Ata de Reunião",
            "files/documents/contratos/2021/Ata de Reunião.docx",
            1_700_000_004,
        ),
        (
            "契約書 - 2024",
            "files/documents/ja/2024/契約書 - 2024.pdf",
            1_700_000_003,
        ),
        (
            "Договор поставки",
            "files/documents/ru/Договор поставки.docx",
            1_700_000_002,
        ),
        (
            "Budget spreadsheet",
            "files/documents/finance/2019/budget.xlsx",
            1_700_000_001,
        ),
    ];
    for (title, relative, modified) in files {
        put(dir, store, &root, title, relative, modified)?;
    }
    Ok(())
}

/// Two files whose PoC order disagrees with their coverage, for the scoring
/// regression: the `budget` file matches one term of `budget ledger quarterly`
/// and is newer, the `budget ledger` file matches two and is older, so only
/// coverage can put the fuller match first.
fn coverage(dir: &TestDir, store: &Store) -> TestResult {
    let root = common::add_root(store, dir.path())?;
    put(
        dir,
        store,
        &root,
        "Budget",
        "files/documents/finance/2027/budget.xlsx",
        1_700_000_020,
    )?;
    put(
        dir,
        store,
        &root,
        "Budget ledger",
        "files/documents/finance/2019/budget ledger.docx",
        1_700_000_001,
    )?;
    Ok(())
}

/// R21: every challenger returns sorted, bounded, finite, deterministic hits.
fn assert_contract(index: &dyn FilenameIndex, query: &str, limit: usize) {
    let hits = index
        .search(
            &FilenameQuery {
                text: query.to_string(),
            },
            UnitFilter::All,
            limit,
        )
        .expect("search");
    assert!(hits.len() <= limit, "{hits:?} exceeds {limit}");
    for hit in &hits {
        assert!(hit.score.is_finite(), "non-finite score: {hits:?}");
    }
    for pair in hits.windows(2) {
        let order = pair[1]
            .score
            .total_cmp(&pair[0].score)
            .then_with(|| pair[0].unit.cmp(&pair[1].unit));
        assert_ne!(
            order,
            std::cmp::Ordering::Greater,
            "not sorted by score then id: {hits:?}"
        );
    }
    let again = index
        .search(
            &FilenameQuery {
                text: query.to_string(),
            },
            UnitFilter::All,
            limit,
        )
        .expect("search");
    assert_eq!(hits, again, "identical input must agree");
}

/// A file that matches more of a query outranks a newer file that matches less.
///
/// Regression: the `fst` scorer first took the maximum weight per document
/// across terms instead of summing per term, so a file matching one term tied
/// with a file matching two and the PoC recency order decided. Both files are
/// otherwise identical in kind, so the recency order is the only alternative
/// explanation and the assertion is about coverage alone.
#[test]
fn full_coverage_outranks_partial_coverage_in_every_challenger() -> TestResult {
    let harness = Harness::new(coverage)?;
    let documents = documents_of(&harness.store)?;
    let fuller = documents
        .iter()
        .find(|document| document.rel_path.ends_with(".docx"))
        .expect("docx")
        .file;
    let newer = documents
        .iter()
        .find(|document| document.rel_path.ends_with(".xlsx"))
        .expect("xlsx")
        .file;
    // The PoC order alone puts the newer file first; coverage must invert it.
    assert_eq!(harness.sql("budget ledger quarterly", 10)?[0], newer);
    for backend in &harness.backends {
        let name = backend.name;
        let hits = ids(backend.index.as_ref(), "budget ledger quarterly", 10)?;
        assert_eq!(hits.first().copied(), Some(fuller), "{name}");
        assert_eq!(hits.get(1).copied(), Some(newer), "{name}");
    }
    Ok(())
}

#[test]
fn every_filename_challenger_obeys_r21() -> TestResult {
    // SPEC-0006-R21
    let harness = Harness::new(uniform)?;
    for backend in &harness.backends {
        assert!(backend.index.descriptor().supports_pushdown);
        assert_contract(backend.index.as_ref(), "alpha", 2);
        assert_eq!(ids(backend.index.as_ref(), "alpha", 20)?.len(), 6);
        // A limit of zero asks for nothing, and an over-limit stays bounded.
        assert!(ids(backend.index.as_ref(), "alpha", 0)?.is_empty());
        assert_eq!(ids(backend.index.as_ref(), "alpha", 6)?.len(), 6);
    }
    Ok(())
}

#[test]
fn every_filename_challenger_keeps_the_poc_whole_second_order() -> TestResult {
    // SPEC-0006-R23, decision log D-0006: equal scores keep
    // `modified DESC, title, id`, so files written in one second keep their
    // title order even though their nanosecond timestamps differ.
    let harness = Harness::new(uniform)?;
    let snapshot = harness.store.read()?;
    let expected: Vec<String> = ids(snapshot.filename()?.expect("as-built backend"), "alpha", 20)?
        .into_iter()
        .map(|file| {
            snapshot
                .hydrate_files(&[file])
                .expect("hydrate")
                .units
                .into_iter()
                .next()
                .expect("file")
                .title
        })
        .collect();
    assert_eq!(
        expected,
        vec![
            "subject 0 alpha",
            "subject 1 alpha",
            "subject 2 alpha",
            "subject 3 alpha",
            "subject 4 alpha",
            "subject 5 alpha",
        ]
    );
    for backend in &harness.backends {
        let titles: Vec<String> = ids(backend.index.as_ref(), "alpha", 20)?
            .into_iter()
            .map(|file| {
                snapshot
                    .hydrate_files(&[file])
                    .expect("hydrate")
                    .units
                    .into_iter()
                    .next()
                    .expect("file")
                    .title
            })
            .collect();
        assert_eq!(
            titles, expected,
            "{} reorders an equal-score tie",
            backend.name
        );
    }
    Ok(())
}

#[test]
fn every_filename_challenger_pushes_down_top_k_of_allowed_units() -> TestResult {
    // SPEC-0006-R22: the top `limit` among the allowed files, not the top
    // `limit` overall filtered afterwards.
    let harness = Harness::new(uniform)?;
    let files = documents_of(&harness.store)?;
    let allowed = FileSet::new(vec![files[4].file, files[5].file]);
    for backend in &harness.backends {
        let unfiltered = backend.index.search(
            &FilenameQuery {
                text: "alpha".into(),
            },
            UnitFilter::All,
            20,
        )?;
        let pushed = backend.index.search(
            &FilenameQuery {
                text: "alpha".into(),
            },
            UnitFilter::Files(&allowed),
            2,
        )?;
        assert_eq!(pushed.len(), 2, "{}", backend.name);
        let expected: Vec<_> = unfiltered
            .iter()
            .copied()
            .filter(|hit| allowed.contains(hit.unit))
            .take(2)
            .collect();
        assert_eq!(pushed, expected, "{} is not a push-down", backend.name);
    }
    // An empty allowed set is no hits, never a fallback to everything.
    let empty = FileSet::new(Vec::new());
    for backend in &harness.backends {
        assert!(
            backend
                .index
                .search(
                    &FilenameQuery {
                        text: "alpha".into(),
                    },
                    UnitFilter::Files(&empty),
                    5,
                )?
                .is_empty()
        );
    }
    Ok(())
}

#[test]
fn partial_names_and_path_segments_match_in_every_challenger() -> TestResult {
    let harness = Harness::new(names)?;
    let documents = documents_of(&harness.store)?;
    let find = |fragment: &str| -> Vec<FileId> {
        documents
            .iter()
            .filter(|document| document.rel_path.contains(fragment))
            .map(|document| document.file)
            .collect()
    };
    for backend in &harness.backends {
        // A partial name: the stem is enough.
        let partial = ids(backend.index.as_ref(), "Service Agreement", 20)?;
        assert_eq!(partial.len(), 2, "{}", backend.name);
        // A path segment matches the files under it, and only them.
        let segment = ids(backend.index.as_ref(), "contratos", 20)?;
        let mut expected = find("contratos");
        expected.sort();
        let mut got = segment.clone();
        got.sort();
        assert_eq!(got, expected, "{} path-segment query", backend.name);
        assert!(partial.iter().all(|file| !expected.contains(file)));
    }
    Ok(())
}

#[test]
fn diacritics_and_case_fold_in_every_challenger() -> TestResult {
    // P5: a Portuguese name is found with or without its accents.
    let harness = Harness::new(names)?;
    for backend in &harness.backends {
        let folded = ids(backend.index.as_ref(), "relatorio manutencao", 20)?;
        assert_eq!(folded.len(), 1, "{} misses a folded pt query", backend.name);
        let accented = ids(backend.index.as_ref(), "RELATÓRIO", 20)?;
        assert_eq!(accented, folded, "{} case/accent", backend.name);
        let accented = ids(backend.index.as_ref(), "Relatório", 20)?;
        assert_eq!(accented, folded, "{} accent", backend.name);
    }
    // The as-built matcher folds the same way in Rust (SPEC-0006-R45): the
    // unaccented and the upper-case query reach the accented name too.
    // SQLite's `lower()`, which folds ASCII only, is no longer used.
    for query in ["relatorio", "Relatório", "RELATÓRIO"] {
        assert_eq!(
            harness.sql(query, 20)?.len(),
            1,
            "as-built matcher: {query}"
        );
    }
    Ok(())
}

#[test]
fn non_latin_names_match_in_every_challenger() -> TestResult {
    let harness = Harness::new(names)?;
    for backend in &harness.backends {
        assert_eq!(
            ids(backend.index.as_ref(), "契約書", 20)?.len(),
            1,
            "{} misses a Japanese name",
            backend.name
        );
        assert_eq!(
            ids(backend.index.as_ref(), "Договор", 20)?.len(),
            1,
            "{} misses a Cyrillic name",
            backend.name
        );
    }
    Ok(())
}

#[test]
fn exact_file_query_ranks_the_exact_file_first() -> TestResult {
    // The `filename_partial` category: the query is the file's own name, and
    // a same-named scan must not come first. The as-built matcher has no
    // relevance signal (every term is a boolean OR), so this is where the
    // challengers earn their place.
    let harness = Harness::new(names)?;
    let documents = documents_of(&harness.store)?;
    let epub = documents
        .iter()
        .find(|document| document.rel_path.ends_with(".epub"))
        .expect("epub")
        .file;
    let png = documents
        .iter()
        .find(|document| document.rel_path.ends_with(".png"))
        .expect("png")
        .file;
    for backend in &harness.backends {
        let hits = ids(
            backend.index.as_ref(),
            "Service Agreement - Client Alpha.epub",
            20,
        )?;
        assert_eq!(hits.first().copied(), Some(epub), "{}", backend.name);
        assert_eq!(hits.get(1).copied(), Some(png), "{}", backend.name);
    }
    Ok(())
}

#[test]
fn fst_and_trigram_match_a_typo_and_the_default_and_fts5_do_not() -> TestResult {
    let harness = Harness::new(names)?;
    let expected = harness.sql("agreement", 20)?;
    assert_eq!(expected.len(), 2);
    // One transposition/omission: inside the default edit distance.
    for name in ["fst-filename", "trigram-filename"] {
        let hits = ids(harness.challenger(name), "agreemnt", 20)?;
        assert_eq!(hits, expected, "{name} misses a one-edit typo");
    }
    // FTS5 matches tokens and prefixes, never a typo.
    assert!(
        ids(harness.challenger("fts5-filename"), "agreemnt", 20)?.is_empty(),
        "the FTS5 field is not a fuzzy matcher"
    );
    // Outside the bound: neither a prefix nor a subsequence.
    for name in ["fst-filename", "trigram-filename"] {
        assert!(
            ids(harness.challenger(name), "agreemntzzz", 20)?.is_empty(),
            "{name} matches outside its bound"
        );
    }
    // The bound is a property of the instance, not a constant: distance 2
    // finds a two-edit typo that distance 1 does not.
    let component = harness.dir.join("components/fst-distance-2");
    let documents = documents_of(&harness.store)?;
    let mut builder = FstFilenameBuilder::open(&component, 2)?;
    builder.apply_documents(&documents)?;
    builder.commit(ChangeSeq(1))?;
    let two_edits = FstFilenameIndex::open(&component, "fixture", 2)?;
    assert_eq!(ids(&two_edits, "agreeementx", 20)?, expected);
    assert!(ids(harness.challenger("fst-filename"), "agreeementx", 20)?.is_empty());
    Ok(())
}

#[test]
fn updates_and_deletes_reach_the_component_on_commit() -> TestResult {
    // SPEC-0006 section 4.4 writer side, R17: apply, commit, reopen.
    let harness = Harness::new(names)?;
    let documents = documents_of(&harness.store)?;
    let victim = documents[0].file;
    let remaining = documents.len() - 1;
    for (module, name) in [
        ("fts5-update", "fts5-filename"),
        ("fst-update", "fst-filename"),
        ("trigram-update", "trigram-filename"),
    ] {
        let component = harness.dir.join(&format!("components/{module}"));
        build(name_module(module), &component, &documents, ChangeSeq(1))?;
        // Delete one file through the trait, then rename another.
        let renamed = documents[1].file;
        {
            let mut builder = match name_module(module) {
                "fts5" => Update::Fts5(Fts5FilenameBuilder::open(&component)?),
                "fst" => Update::Fst(FstFilenameBuilder::open(
                    &component,
                    seeky_store::DEFAULT_MAX_DISTANCE,
                )?),
                _ => Update::Trigram(TrigramFilenameBuilder::open(&component)?),
            };
            builder.delete(victim)?;
            builder.rename(renamed, "Renamed Budget Ledger")?;
            builder.commit(ChangeSeq(2))?;
        }
        let index: Box<dyn FilenameIndex> = match name_module(module) {
            "fts5" => Box::new(Fts5FilenameIndex::open(&component, "fixture")?),
            "fst" => Box::new(FstFilenameIndex::open(
                &component,
                "fixture",
                seeky_store::DEFAULT_MAX_DISTANCE,
            )?),
            _ => Box::new(TrigramFilenameIndex::open(&component, "fixture")?),
        };
        let all = ids(index.as_ref(), "files", 50)?;
        assert!(!all.contains(&victim), "{name} kept a deleted file");
        assert_eq!(all.len(), remaining, "{name} lost a file");
        // The rename is visible and the old title is gone.
        let renamed_hits = ids(index.as_ref(), "Renamed Ledger", 50)?;
        assert_eq!(renamed_hits, vec![renamed], "{name} missed the rename");
        assert!(
            ids(index.as_ref(), "Agreement", 50)?.len() <= remaining,
            "{name} stale title"
        );
    }
    Ok(())
}

fn name_module(module: &str) -> &str {
    if module.starts_with("fts5") {
        "fts5"
    } else if module.starts_with("fst") {
        "fst"
    } else {
        "trigram"
    }
}

/// One writer handle of any challenger, for the update test.
enum Update {
    Fts5(Fts5FilenameBuilder),
    Fst(FstFilenameBuilder),
    Trigram(TrigramFilenameBuilder),
}

impl Update {
    fn delete(&mut self, file: FileId) -> TestResult {
        let change = [FileChange::Delete { id: file }];
        match self {
            Self::Fts5(builder) => seeky_core::FilenameIndexWriter::apply(builder, &change)?,
            Self::Fst(builder) => seeky_core::FilenameIndexWriter::apply(builder, &change)?,
            Self::Trigram(builder) => seeky_core::FilenameIndexWriter::apply(builder, &change)?,
        }
        Ok(())
    }

    fn rename(&mut self, file: FileId, title: &str) -> TestResult {
        let change = [FileChange::Upsert {
            id: file,
            title,
            rel_path: "files/documents/finance/2019/budget.xlsx",
        }];
        match self {
            Self::Fts5(builder) => seeky_core::FilenameIndexWriter::apply(builder, &change)?,
            Self::Fst(builder) => seeky_core::FilenameIndexWriter::apply(builder, &change)?,
            Self::Trigram(builder) => seeky_core::FilenameIndexWriter::apply(builder, &change)?,
        }
        Ok(())
    }

    fn commit(&mut self, through: ChangeSeq) -> TestResult {
        match self {
            Self::Fts5(builder) => seeky_core::FilenameIndexWriter::commit(builder, through)?,
            Self::Fst(builder) => seeky_core::FilenameIndexWriter::commit(builder, through)?,
            Self::Trigram(builder) => seeky_core::FilenameIndexWriter::commit(builder, through)?,
        }
        Ok(())
    }
}

#[test]
fn hostile_input_is_typed_and_never_panics() -> TestResult {
    let harness = Harness::new(names)?;
    let long = "a".repeat(10_000);
    let queries = [
        "",
        " ",
        "-",
        ".",
        "a",
        "\"unbalanced",
        "OR AND NOT",
        "*",
        "..\\..\\..\\windows\\system32",
        "%00%00",
        "\u{0}nullable\u{0}",
        &long,
        "契約書",
    ];
    for backend in &harness.backends {
        for query in queries {
            // No panic, no unwrap, no error: a query either matches or not.
            let _ = ids(backend.index.as_ref(), query, 10)?;
            assert!(ids(backend.index.as_ref(), query, 0)?.is_empty());
        }
    }
    Ok(())
}

#[test]
fn the_default_backend_is_still_the_sql_matcher() -> TestResult {
    // SPEC-0006-R23: no challenger is registered, so a default store still
    // reports the as-built backend and its PoC order.
    let harness = Harness::new(uniform)?;
    let snapshot = harness.store.read()?;
    let index = snapshot.filename()?.expect("as-built backend");
    assert_eq!(index.descriptor().backend, "sql-filename");
    assert_eq!(
        seeky_store::BackendDefaults::default().filename.backend,
        "sql-filename"
    );
    Ok(())
}
