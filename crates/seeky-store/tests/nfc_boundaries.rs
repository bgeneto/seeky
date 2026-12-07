//! Unicode NFC at the filename boundary (SPEC-0006-R45, ADR-0070).

mod common;

use common::{TestDir, TestResult};

#[test]
fn nfd_parent_folder_matches_nfc_filename_query() -> TestResult {
    let dir = TestDir::new()?;
    let store = common::open(&dir)?;
    let root_path = dir.join("corpus");
    let nfd_folder = "Relato\u{301}rio";
    let folder = root_path.join(nfd_folder);
    std::fs::create_dir_all(&folder)?;
    let root = common::add_root(&store, &root_path)?;
    let path = folder.join("budget.txt");
    common::write_file(&store, &root, &path, "budget", "Conteudo anual.")?;

    let snapshot = store.read()?;
    let id = snapshot
        .file_id_by_rel_path(&root, &format!("{nfd_folder}/budget.txt"))?
        .expect("the file row");
    let nfc_hits = common::filename_file_ids(&snapshot, "Relatório", 10)?;
    assert_eq!(
        nfc_hits,
        vec![id.0],
        "the NFC query finds the NFD parent folder through files.path"
    );
    let nfd_hits = common::filename_file_ids(&snapshot, "Relato\u{301}rio", 10)?;
    assert_eq!(nfd_hits, vec![id.0]);

    store.shutdown()?;
    Ok(())
}

#[test]
fn nfd_filename_matches_nfc_query_and_preserves_os_path() -> TestResult {
    let dir = TestDir::new()?;
    let store = common::open(&dir)?;
    let root_path = dir.join("corpus");
    std::fs::create_dir_all(&root_path)?;
    let root = common::add_root(&store, &root_path)?;

    // macOS and some copy tools deliver decomposed file names. The display
    // title becomes NFC; the absolute path keeps the exact NFD bytes.
    let nfd_title = "Relato\u{301}rio de Bordo";
    let path = root_path.join(format!("{nfd_title}.txt"));
    common::write_file(
        &store,
        &root,
        &path,
        nfd_title,
        "Conteudo anual do relatorio de bordo.",
    )?;

    let snapshot = store.read()?;
    let id = snapshot
        .file_id_by_rel_path(&root, &format!("{nfd_title}.txt"))?
        .expect("the file row");
    let file = snapshot
        .hydrate_files(&[id])?
        .units
        .into_iter()
        .next()
        .expect("hydrated file");
    assert_eq!(file.title, "Relatório de Bordo", "title is NFC");
    assert_eq!(
        std::path::Path::new(&file.path),
        path.as_path(),
        "the OS path keeps the exact NFD bytes"
    );

    let nfc_hits = common::filename_file_ids(&snapshot, "Relatório", 10)?;
    assert_eq!(nfc_hits, vec![id.0], "NFC query finds the NFD name");

    let nfd_hits = common::filename_file_ids(&snapshot, "Relato\u{301}rio", 10)?;
    assert_eq!(nfd_hits, vec![id.0], "NFD query normalizes before matching");

    // A generated rename recomputes the display title in NFC while keeping the
    // path untouched.
    let renamed = root_path.join("Relato\u{301}rio Anual.txt");
    store
        .writer()
        .submit(seeky_store::WriteCommand::RenameFile {
            id,
            rel_path: "Relato\u{301}rio Anual.txt".to_string(),
            path: renamed.to_string_lossy().to_string(),
        })?
        .wait()?;
    let snapshot = store.read()?;
    let file = snapshot.hydrate_files(&[id])?.units.remove(0);
    assert_eq!(file.title, "Relatório Anual");
    assert_eq!(std::path::Path::new(&file.path), renamed.as_path());
    let renamed_hits = common::filename_file_ids(&snapshot, "anual", 10)?;
    assert_eq!(renamed_hits, vec![id.0]);

    store.shutdown()?;
    Ok(())
}

#[test]
fn filename_match_folds_unicode_case_and_diacritics() -> TestResult {
    // SPEC-0006-R45: SQLite's built-in `lower()` folds ASCII only, so
    // `lower('PRESTAÇÃO')` is `prestaÇÃo` and an upper-case accented name
    // never matched a lower-case query. The filename channel folds case and
    // Latin diacritics in Rust on both sides, like FTS5 `remove_diacritics 2`.
    let dir = TestDir::new()?;
    let store = common::open(&dir)?;
    let root_path = dir.join("corpus");
    let nfd_folder = "CONTRATAC\u{327}O\u{303}ES";
    std::fs::create_dir_all(root_path.join(nfd_folder))?;
    let root = common::add_root(&store, &root_path)?;
    let upper = root_path.join("PRESTAÇÃO DE CONTAS.txt");
    common::write_file(&store, &root, &upper, "PRESTAÇÃO DE CONTAS", "Saldo final.")?;
    let accented = root_path.join("Relatório Técnico.txt");
    common::write_file(&store, &root, &accented, "Relatório Técnico", "Resumo.")?;
    let nested = root_path.join(nfd_folder).join("edital.txt");
    common::write_file(&store, &root, &nested, "edital", "Edital de licitação.")?;
    let ascii = root_path.join("notes.txt");
    common::write_file(&store, &root, &ascii, "notes", "Unrelated.")?;

    let snapshot = store.read()?;
    let id_of = |rel: &str| -> Result<i64, Box<dyn std::error::Error>> {
        Ok(snapshot
            .file_id_by_rel_path(&root, rel)?
            .ok_or("missing file row")?
            .0)
    };
    let upper_id = id_of("PRESTAÇÃO DE CONTAS.txt")?;
    let accented_id = id_of("Relatório Técnico.txt")?;
    let nested_id = id_of(&format!("{nfd_folder}/edital.txt"))?;

    for query in ["prestação", "PRESTAÇÃO", "prestacao", "Prestação"] {
        let hits = common::filename_file_ids(&snapshot, query, 10)?;
        assert_eq!(hits, vec![upper_id], "{query} finds the upper-case name");
    }
    for query in ["relatório", "RELATÓRIO", "relatorio", "tecnico"] {
        let hits = common::filename_file_ids(&snapshot, query, 10)?;
        assert_eq!(hits, vec![accented_id], "{query} finds the accented name");
    }
    for query in ["contratações", "contratacoes", "CONTRATAÇÕES"] {
        let hits = common::filename_file_ids(&snapshot, query, 10)?;
        assert_eq!(
            hits,
            vec![nested_id],
            "{query} finds the NFD upper-case folder"
        );
    }

    store.shutdown()?;
    Ok(())
}
