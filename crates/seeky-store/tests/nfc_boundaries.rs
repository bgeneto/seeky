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
