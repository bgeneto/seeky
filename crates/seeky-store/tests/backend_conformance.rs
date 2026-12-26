//! Backend conformance suite (SPEC-0006-R21, R22, §6.1).
//!
//! `backend_conformance::*` runs the same contract over every as-built backend:
//! at most `limit` hits, finite scores with higher better, descending score then
//! ascending unit id, only units of the snapshot's committed state, identical
//! output for identical snapshot and input, and — where the backend declares
//! `supports_pushdown` — the top `limit` *among the allowed units* (R22).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::TestDir;
use seeky_core::{
    FileId, FileSet, FilenameQuery, IndexKind, LexicalQuery, Modality, NameHit, PassageId,
    QueryVector, Scored, UnitFilter, UnitRef, WordStart,
};
use seeky_store::{ReadSnapshot, Store, WriteCommand};

/// Synthetic corpus: six files in one whole-second batch.
fn seeded() -> Result<(TestDir, Store), Box<dyn std::error::Error>> {
    let test_dir = TestDir::new()?;
    let store = common::open(&test_dir)?;
    store.ensure_text_generation(common::semantic_recipe(4))?;
    let root = common::add_root(&store, test_dir.path())?;
    for index in 0..6 {
        let path = test_dir.join(&format!("subjects/alpha-{index}.txt"));
        let name = format!("subject {index} alpha");
        let mut values = vec![0.0_f32; 4];
        values[0] = 1.0 / (index as f32 + 1.0);
        values[1] = 0.5;
        common::write_file_with_vector(
            &store,
            &root,
            &path,
            &name,
            "alpha body\nsecond line",
            values,
        )?;
    }
    Ok((test_dir, store))
}

/// R21 invariants for any backend.
fn assert_contract<U: Ord + std::fmt::Debug>(hits: &[Scored<U>], limit: usize) {
    assert!(hits.len() <= limit, "more than {limit} hits: {hits:?}");
    for hit in hits {
        assert!(hit.score.is_finite(), "non-finite score: {hits:?}");
    }
    for pair in hits.windows(2) {
        let order = pair[1]
            .score
            .total_cmp(&pair[0].score)
            .then_with(|| pair[0].unit.cmp(&pair[1].unit));
        assert!(
            order != std::cmp::Ordering::Greater,
            "not sorted by score desc then unit asc: {hits:?}"
        );
    }
}

/// R21 invariants for the filename backend.
fn assert_name_contract(hits: &[NameHit], limit: usize) {
    let scored: Vec<Scored<FileId>> = hits
        .iter()
        .map(|hit| Scored {
            unit: hit.file,
            score: hit.score,
        })
        .collect();
    assert_contract(&scored, limit);
}

/// The first passages of the files that have one.
fn first_passages(snapshot: &ReadSnapshot, files: &[FileId]) -> Vec<PassageId> {
    files
        .iter()
        .filter_map(|&file| common::first_passage(snapshot, file).expect("first passage"))
        .collect()
}

/// The title of a file.
fn title_of(snapshot: &ReadSnapshot, file: FileId) -> String {
    snapshot
        .hydrate_files(&[file])
        .expect("hydrate")
        .units
        .into_iter()
        .next()
        .expect("file")
        .title
}

fn all_files(store: &Store) -> Vec<FileId> {
    store
        .read()
        .expect("snapshot")
        .filter_file_set(&seeky_core::ResolvedFilter::default())
        .expect("files")
        .ids()
        .to_vec()
}

mod backend_conformance {
    use super::*;

    #[test]
    fn lexical_backend_obeys_r21() -> Result<(), Box<dyn std::error::Error>> {
        // SPEC-0006-R21
        let (_dir, store) = seeded()?;
        let snapshot = store.read()?;
        let index = snapshot.lexical()?.expect("lexical backend");
        assert_eq!(index.descriptor().kind, IndexKind::Lexical);
        assert!(index.descriptor().supports_pushdown);
        let query = LexicalQuery::of_words("alpha", WordStart::Typing);
        let first = index.search(&query, UnitFilter::All, 2)?.passages;
        assert_contract(&first, 2);
        assert_eq!(first.len(), 2);
        let second = index.search(&query, UnitFilter::All, 2)?.passages;
        assert_eq!(first, second, "identical snapshot and input must agree");
        // Every returned passage is committed in this snapshot.
        let hydrated = seeky_core::Hydration::hydrate(
            &snapshot,
            &first.iter().map(|hit| hit.unit).collect::<Vec<_>>(),
        )?;
        assert_eq!(hydrated.len(), first.len());
        Ok(())
    }

    #[test]
    fn lexical_backend_omits_units_deleted_after_its_snapshot()
    -> Result<(), Box<dyn std::error::Error>> {
        // SPEC-0006-R21: only units committed at or before the snapshot.
        let (_dir, store) = seeded()?;
        let before = store.read()?;
        let query = LexicalQuery::of_words("alpha", WordStart::Typing);
        let old_hits = before
            .lexical()?
            .expect("lexical")
            .search(&query, UnitFilter::All, 20)?
            .passages;
        assert_eq!(old_hits.len(), 6);
        let victim = all_files(&store)[0];
        store
            .writer()
            .submit(WriteCommand::DeleteFile(victim))?
            .wait()?;
        let after = store.read()?;
        let new_hits = after
            .lexical()?
            .expect("lexical")
            .search(&query, UnitFilter::All, 20)?
            .passages;
        assert_eq!(new_hits.len(), 5);
        // The pinned snapshot still serves the deleted unit.
        let pinned = before
            .lexical()?
            .expect("lexical")
            .search(&query, UnitFilter::All, 20)?
            .passages;
        assert_eq!(pinned, old_hits);
        Ok(())
    }

    #[test]
    fn filename_backend_obeys_r21_and_the_poc_order() -> Result<(), Box<dyn std::error::Error>> {
        // SPEC-0006-R21, R23: whole-second modified, then title.
        let (_dir, store) = seeded()?;
        let snapshot = store.read()?;
        let index = snapshot.filename()?.expect("filename backend");
        assert_eq!(index.descriptor().kind, IndexKind::Filename);
        let query = FilenameQuery::substring("alpha");
        let hits = index.search(&query, UnitFilter::All, 20)?.files;
        assert_name_contract(&hits, 20);
        assert_eq!(hits.len(), 6);
        let title_order: Vec<String> = hits
            .iter()
            .map(|hit| title_of(&snapshot, hit.file))
            .collect();
        let mut expected = title_order.clone();
        expected.sort();
        assert_eq!(title_order, expected, "same second: title ascending");
        let again = index.search(&query, UnitFilter::All, 20)?.files;
        assert_eq!(hits, again);
        Ok(())
    }

    #[test]
    fn vector_backend_obeys_r21() -> Result<(), Box<dyn std::error::Error>> {
        // SPEC-0006-R21
        let (_dir, store) = seeded()?;
        let snapshot = store.read()?;
        let index = snapshot.vector(Modality::Text)?.expect("vector backend");
        assert_eq!(index.descriptor().kind, IndexKind::Vector);
        assert_eq!(index.space().dimension, 4);
        assert_eq!(index.space().modality, Modality::Text);
        let values = [1.0_f32, 0.0, 0.0, 0.0];
        let query = QueryVector {
            space_key: &index.space().space_key,
            values: &values,
        };
        let hits = index.search(&query, UnitFilter::All, 3)?;
        assert_contract(&hits, 3);
        assert_eq!(hits.len(), 3);
        assert!(matches!(hits[0].unit, UnitRef::Passage(_)));
        let again = index.search(&query, UnitFilter::All, 3)?;
        assert_eq!(hits, again);
        Ok(())
    }

    /// R22: a push-down backend returns the top `limit` among allowed units,
    /// not the top `limit` overall filtered afterwards.
    #[test]
    fn pushdown_returns_top_k_of_allowed_units() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, store) = seeded()?;
        let snapshot = store.read()?;
        let files = all_files(&store);
        // The lowest-scoring pair for the vector backend and the filename order.
        let allowed = FileSet::new(vec![files[4], files[5]]);

        let lexical = snapshot.lexical()?.expect("lexical");
        let lexical_query = LexicalQuery::of_words("alpha", WordStart::Typing);
        let unfiltered = lexical
            .search(&lexical_query, UnitFilter::All, 20)?
            .passages;
        let pushed = lexical
            .search(&lexical_query, UnitFilter::Files(&allowed), 2)?
            .passages;
        assert_eq!(pushed.len(), 2);
        let allowed_passages = first_passages(&snapshot, &[files[4], files[5]]);
        assert!(
            pushed
                .iter()
                .all(|hit| allowed_passages.contains(&hit.unit)),
            "pushed hits must all be allowed: {pushed:?}"
        );
        assert_eq!(
            pushed,
            unfiltered
                .iter()
                .copied()
                .filter(|hit| allowed_passages.contains(&hit.unit))
                .take(2)
                .collect::<Vec<_>>()
        );

        let filename = snapshot.filename()?.expect("filename");
        let filename_query = FilenameQuery::substring("alpha");
        let pushed = filename
            .search(&filename_query, UnitFilter::Files(&allowed), 2)?
            .files;
        assert_eq!(pushed.len(), 2);
        assert_eq!(pushed[0].file, files[4], "poc order, no post-filter");
        assert_eq!(pushed[1].file, files[5]);

        let vector = snapshot.vector(Modality::Text)?.expect("vector");
        let values = [1.0_f32, 0.0, 0.0, 0.0];
        let query = QueryVector {
            space_key: &vector.space().space_key,
            values: &values,
        };
        let all = vector.search(&query, UnitFilter::All, 20)?;
        let pushed = vector.search(&query, UnitFilter::Files(&allowed), 2)?;
        assert_eq!(pushed.len(), 2);
        let allowed_units: Vec<UnitRef> = first_passages(&snapshot, &[files[4], files[5]])
            .into_iter()
            .map(UnitRef::Passage)
            .collect();
        assert_eq!(
            pushed,
            all.iter()
                .copied()
                .filter(|hit| allowed_units.contains(&hit.unit))
                .take(2)
                .collect::<Vec<_>>()
        );
        Ok(())
    }

    /// Property (SPEC-0006-R21): for any limit and allowed set, every as-built
    /// backend returns sorted, bounded, finite, deterministic hits.
    ///
    /// The "generator" is a fixed xorshift sequence, so the test is deterministic
    /// and needs no extra dependency.
    #[test]
    fn results_sorted_bounded_finite_deterministic() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, store) = seeded()?;
        let snapshot = store.read()?;
        let files = all_files(&store);
        let lexical = snapshot.lexical()?.expect("lexical");
        let filename = snapshot.filename()?.expect("filename");
        let vector = snapshot.vector(Modality::Text)?.expect("vector");
        let lexical_query = LexicalQuery::of_words("alpha", WordStart::Typing);
        let filename_query = FilenameQuery::substring("alpha");
        let values = [1.0_f32, 0.25, 0.0, 0.0];
        let vector_query = QueryVector {
            space_key: &vector.space().space_key,
            values: &values,
        };
        let mut state = 0x2545_f491_4f6c_dd1du64;
        for _ in 0..32 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let limit = (state % 9) as usize;
            let keep = (state >> 8) as usize % (files.len() + 1);
            let allowed = FileSet::new(files.iter().copied().take(keep).collect());
            let filter = UnitFilter::Files(&allowed);
            let lexical_hits = lexical.search(&lexical_query, filter, limit)?.passages;
            assert_contract(&lexical_hits, limit);
            assert_eq!(
                lexical_hits,
                lexical.search(&lexical_query, filter, limit)?.passages
            );
            let filename_hits = filename.search(&filename_query, filter, limit)?.files;
            assert_name_contract(&filename_hits, limit);
            assert_eq!(
                filename_hits,
                filename.search(&filename_query, filter, limit)?.files
            );
            let vector_hits = vector.search(&vector_query, filter, limit)?;
            assert_contract(&vector_hits, limit);
            assert_eq!(vector_hits, vector.search(&vector_query, filter, limit)?);
            if limit == 0 {
                assert!(
                    lexical_hits.is_empty() && filename_hits.is_empty() && vector_hits.is_empty()
                );
            }
        }
        Ok(())
    }
}

/// R21 and R22 for the WP-2.7 FTS5 trigram variant: the conformance suite runs
/// over every backend, not only the as-built one.
mod lexical_variant_conformance {
    use super::*;

    /// A trigram store with six files, seeded before any write.
    fn seeded_trigram() -> Result<(TestDir, Store), Box<dyn std::error::Error>> {
        let test_dir = TestDir::new()?;
        let store = common::open(&test_dir)?;
        store.ensure_text_generation(common::lexical_recipe(
            seeky_store::LexicalAnalyzer::Fts5Trigram {
                remove_diacritics: 1,
                case_sensitive: false,
            },
        ))?;
        let root = common::add_root(&store, test_dir.path())?;
        for index in 0..6 {
            let path = test_dir.join(&format!("subjects/alpha-{index}.txt"));
            let name = format!("subject {index} alpha");
            common::write_file(&store, &root, &path, &name, "alpha body\nsecond line")?;
        }
        Ok((test_dir, store))
    }

    #[test]
    fn trigram_variant_obeys_r21() -> Result<(), Box<dyn std::error::Error>> {
        // SPEC-0006-R21
        let (_dir, store) = seeded_trigram()?;
        let snapshot = store.read()?;
        let index = snapshot.lexical()?.expect("lexical backend");
        assert_eq!(index.descriptor().backend, "fts5-trigram");
        assert!(index.descriptor().supports_pushdown);
        let query = LexicalQuery::of_words("alpha", WordStart::Typing);
        let first = index.search(&query, UnitFilter::All, 2)?.passages;
        assert_contract(&first, 2);
        assert_eq!(first.len(), 2);
        assert_eq!(first, index.search(&query, UnitFilter::All, 2)?.passages);
        let hydrated = seeky_core::Hydration::hydrate(
            &snapshot,
            &first.iter().map(|hit| hit.unit).collect::<Vec<_>>(),
        )?;
        assert_eq!(hydrated.len(), first.len());
        // A limit of zero and an off-by-one limit keep the contract.
        assert!(
            index
                .search(&query, UnitFilter::All, 0)?
                .passages
                .is_empty()
        );
        assert_eq!(index.search(&query, UnitFilter::All, 6)?.passages.len(), 6);
        Ok(())
    }

    #[test]
    fn trigram_variant_pushes_down_top_k_of_allowed_units() -> Result<(), Box<dyn std::error::Error>>
    {
        // SPEC-0006-R22
        let (_dir, store) = seeded_trigram()?;
        let snapshot = store.read()?;
        let files = all_files(&store);
        let allowed = FileSet::new(vec![files[4], files[5]]);
        let index = snapshot.lexical()?.expect("lexical");
        let query = LexicalQuery::of_words("alpha", WordStart::Typing);
        let unfiltered = index.search(&query, UnitFilter::All, 20)?.passages;
        let pushed = index
            .search(&query, UnitFilter::Files(&allowed), 2)?
            .passages;
        assert_eq!(pushed.len(), 2);
        let allowed_passages = first_passages(&snapshot, &[files[4], files[5]]);
        assert_eq!(
            pushed,
            unfiltered
                .iter()
                .copied()
                .filter(|hit| allowed_passages.contains(&hit.unit))
                .take(2)
                .collect::<Vec<_>>()
        );
        Ok(())
    }
}

/// R22: a backend without push-down reports `Post` — proven in `seeky-search`
/// (`non_pushdown_backend_reports_post`); this test keeps the descriptor honest.
#[test]
fn as_built_backends_declare_pushdown() -> Result<(), Box<dyn std::error::Error>> {
    let (_dir, store) = seeded()?;
    let snapshot = store.read()?;
    assert!(
        snapshot
            .lexical()?
            .expect("lexical")
            .descriptor()
            .supports_pushdown
    );
    assert!(
        snapshot
            .filename()?
            .expect("filename")
            .descriptor()
            .supports_pushdown
    );
    assert!(
        snapshot
            .vector(Modality::Text)?
            .expect("vector")
            .descriptor()
            .supports_pushdown
    );
    assert_eq!(
        snapshot.lexical()?.expect("lexical").descriptor().backend,
        "fts5"
    );
    Ok(())
}

/// The filename channel feeds the same unit space as the other channels: a hit
/// carries the ordinal-0 passage of its file (SPEC-0006-R23, R72).
#[test]
fn filename_hits_map_to_ordinal_zero_passages() -> Result<(), Box<dyn std::error::Error>> {
    let (_dir, store) = seeded()?;
    let snapshot = store.read()?;
    let filename = snapshot.filename()?.expect("filename");
    let hits = filename
        .search(&FilenameQuery::substring("alpha"), UnitFilter::All, 20)?
        .files;
    assert_eq!(hits.len(), all_files(&store).len());
    for hit in hits {
        let passage = hit.unit.passage().expect("ordinal-0 passage");
        assert_eq!(first_passages(&snapshot, &[hit.file]), [passage]);
        assert!(snapshot.hydrate_passages(&[passage])?.units[0].ordinal == 0);
    }
    Ok(())
}

/// A candidate depth of zero asks each backend for nothing (the empty-store
/// path of the pipeline).
#[test]
fn zero_depth_returns_no_hits() -> Result<(), Box<dyn std::error::Error>> {
    let (_dir, store) = seeded()?;
    let snapshot = store.read()?;
    let lexical = snapshot.lexical()?.expect("lexical");
    let lexical_query = LexicalQuery::of_words("alpha", WordStart::Typing);
    assert!(
        lexical
            .search(&lexical_query, UnitFilter::All, 0)?
            .passages
            .is_empty()
    );
    let filename = snapshot.filename()?.expect("filename");
    let filename_query = FilenameQuery::substring("alpha");
    assert!(
        filename
            .search(&filename_query, UnitFilter::All, 0)?
            .files
            .is_empty()
    );
    Ok(())
}

#[test]
fn filename_substring_mode_keeps_the_as_built_order() -> Result<(), Box<dyn std::error::Error>> {
    // SPEC-0006-R23 / ADR-0083: `FilenameScoring::Substring` runs the as-built
    // matcher: R45-folded substring match ordered by `modified DESC, title, id`,
    // even when an older file matches more query terms than a newer file.
    let dir = TestDir::new()?;
    let store = common::open(&dir)?;
    store.ensure_text_generation(common::semantic_recipe(4))?;
    let root = common::add_root(&store, dir.path())?;
    // The matcher also reads the full path, and the name of the temporary
    // directory ends in six random letters and digits: a shorter number can be
    // part of it, and then every file matches.
    for (rel, title, modified) in [
        ("a.txt", "relatorio manutencao 2026031", 1_700_000_001_i64),
        ("b.txt", "outro relatorio", 1_700_000_002_i64),
        ("c.txt", "cópia 12026031", 1_700_000_003_i64),
        ("d.txt", "PRESTAÇÃO", 1_700_000_004_i64),
    ] {
        let mut file = common::file_record(&root, &dir.join(rel), title, "body");
        file.modified = modified;
        file.modified_ns = modified * 1_000_000_000;
        let passages = common::passages("body");
        store
            .writer()
            .submit(WriteCommand::CommitFile {
                file,
                passages,
                jobs_done: Vec::new(),
            })?
            .wait()?;
    }

    let snapshot = store.read()?;
    let filename = snapshot.filename()?.expect("filename backend");

    // Newer partial/substring match (`cópia 12026031` matches `2026031`) ranks
    // ahead of older full-coverage match (`relatorio manutencao 2026031`),
    // preserving the as-built `modified DESC, title, id` order.
    let hits = filename
        .search(
            &FilenameQuery::substring("relatorio manutencao 2026031"),
            UnitFilter::All,
            10,
        )?
        .files;
    let titles: Vec<String> = hits
        .iter()
        .map(|hit| title_of(&snapshot, hit.file))
        .collect();
    assert_eq!(
        titles,
        vec![
            "cópia 12026031",
            "outro relatorio",
            "relatorio manutencao 2026031"
        ]
    );

    // SPEC-0006-R45: `Substring` still folds Unicode case and diacritics in Rust.
    let folded = filename
        .search(&FilenameQuery::substring("prestacao"), UnitFilter::All, 10)?
        .files;
    assert_eq!(folded.len(), 1);
    assert_eq!(title_of(&snapshot, folded[0].file), "PRESTAÇÃO");
    Ok(())
}

/// The names answer for any file of the index, with or without text, from the
/// state that the search read (SPEC-0006-R75).
#[test]
fn a_file_without_text_gives_the_counts_of_its_name() -> Result<(), Box<dyn std::error::Error>> {
    // SPEC-0006-R75
    let dir = TestDir::new()?;
    let store = common::open(&dir)?;
    let root = common::add_root(&store, dir.path())?;
    let picture = dir.join("ferias na praia.png");
    let contract = dir.join("contrato.txt");
    common::write_file(&store, &root, &picture, "ferias na praia", "")?;
    common::write_file(&store, &root, &contract, "contrato", "ferias ferias")?;

    let snapshot = store.read()?;
    let picture = snapshot.file_ids_under_path(&root, &picture)?[0];
    let contract = snapshot.file_ids_under_path(&root, &contract)?[0];
    let index = snapshot.filename()?.expect("filename backend");
    let answer = index.search(&FilenameQuery::scored("ferias"), UnitFilter::All, 20)?;
    drop(snapshot);
    let evidence = answer.evidence.clone().expect("evidence");

    // A later commit changes nothing of what the evidence says.
    let later = dir.join("ferias.txt");
    common::write_file(&store, &root, &later, "ferias", "")?;

    // A file without text has its counts, and one without the word too.
    let counts = evidence.counts(&[picture, contract, FileId(i64::MAX)])?;
    assert_eq!((counts.files, counts.average_words), (2, 2.0));
    assert_eq!(counts.with, [1]);
    assert_eq!(counts.words, [3, 1, 0]);
    assert_eq!(counts.in_names, [1, 0, 0]);
    assert_eq!(counts.in_folders, [0, 0, 0]);
    // Only how much there is reaches a log (SPEC-0017).
    let logged = format!("{answer:?} {counts:?}");
    assert!(!logged.contains("ferias"), "{logged}");

    // The next search reads the new state.
    let snapshot = store.read()?;
    let index = snapshot.filename()?.expect("filename backend");
    let answer = index.search(&FilenameQuery::scored("ferias"), UnitFilter::All, 20)?;
    let counts = answer.evidence.expect("evidence").counts(&[])?;
    assert_eq!((counts.files, counts.with.as_slice()), (3, &[2][..]));
    // The substring mode reads no table.
    let answer = index.search(&FilenameQuery::substring("ferias"), UnitFilter::All, 20)?;
    assert!(answer.evidence.is_none());
    Ok(())
}

/// Every file has its name in the table, with or without a passage, and each
/// file is there once (SPEC-0006-R72).
#[test]
fn a_file_without_text_is_in_the_table_of_names() -> Result<(), Box<dyn std::error::Error>> {
    // SPEC-0006-R72
    let dir = TestDir::new()?;
    let store = common::open(&dir)?;
    let root = common::add_root(&store, dir.path())?;
    let picture = dir.join("ferias praia.png");
    let contract = dir.join("ferias contrato.txt");
    common::write_file(&store, &root, &picture, "ferias praia", "")?;
    let content = "primeira linha\nsegunda linha";
    common::write_file(&store, &root, &contract, "ferias contrato", content)?;

    let snapshot = store.read()?;
    let picture = snapshot.file_ids_under_path(&root, &picture)?[0];
    let contract_file = snapshot.file_ids_under_path(&root, &contract)?[0];
    let first = common::first_passage(&snapshot, contract_file)?.expect("a passage");
    drop(snapshot);
    // A second chunking gives the file another passage with the ordinal 0.
    common::raw(&dir).execute_batch(
        "INSERT INTO chunkings (id, chunking_key, recipe) VALUES (99, 'other', '{}');
         INSERT INTO passages (file_id, chunking_id, ordinal, text_zstd,
                               start_offset, end_offset)
         SELECT file_id, 99, 0, text_zstd, start_offset, end_offset
         FROM passages WHERE ordinal = 0;",
    )?;

    let names = |store: &Store| -> Result<Vec<(FileId, UnitRef)>, Box<dyn std::error::Error>> {
        let snapshot = store.read()?;
        let index = snapshot.filename()?.expect("filename backend");
        let hits = index
            .search(&FilenameQuery::scored("ferias"), UnitFilter::All, 20)?
            .files;
        let mut names: Vec<(FileId, UnitRef)> =
            hits.iter().map(|hit| (hit.file, hit.unit)).collect();
        names.sort();
        Ok(names)
    };
    assert_eq!(
        names(&store)?,
        [
            (picture, UnitRef::File(picture)),
            (contract_file, UnitRef::Passage(first)),
        ]
    );

    // The context of the file as a unit: its record, and no text.
    let snapshot = store.read()?;
    let contexts = seeky_core::Hydration::hydrate_files(&snapshot, &[contract_file, picture])?;
    assert_eq!(
        contexts
            .iter()
            .map(|context| (context.unit, context.title.as_str(), context.text.as_str()))
            .collect::<Vec<_>>(),
        [
            (UnitRef::File(contract_file), "ferias contrato", ""),
            (UnitRef::File(picture), "ferias praia", ""),
        ]
    );
    assert_eq!(contexts[1].ext, "png");
    assert_eq!(
        contexts[1].path,
        dir.join("ferias praia.png").to_string_lossy()
    );
    drop(snapshot);

    // A file that loses its passages keeps its name.
    common::write_file(&store, &root, &contract, "ferias contrato", "")?;
    assert_eq!(
        names(&store)?,
        [
            (picture, UnitRef::File(picture)),
            (contract_file, UnitRef::File(contract_file)),
        ]
    );
    Ok(())
}
