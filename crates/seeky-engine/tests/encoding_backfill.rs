//! End-to-end integration tests for ADR-0087 / SPEC-0006-R58:
//! one-time async startup backfill of previously corrupted legacy text files.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{NoopEvents, TestDir, config, lexical_engine};
use seeky_core::FileSignature;
use seeky_engine::SearchRequest;
use seeky_store::{FileRecord, PassageRecord, Store, StoreConfig, VolumeDiskSpace, WriteCommand};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn wait_until(mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        std::thread::yield_now();
    }
    condition()
}

fn commit_seeded_file(
    store: &Store,
    root_id: &str,
    path: &Path,
    ext: &str,
    text: &str,
    sig: FileSignature,
) {
    let title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("doc")
        .to_string();
    let record = FileRecord {
        root_id: root_id.to_string(),
        path: path.to_path_buf(),
        title,
        ext: ext.to_string(),
        size: sig.size,
        modified: sig.modified_ns / 1_000_000_000,
        modified_ns: sig.modified_ns,
        file_key: None,
        language: Some("pt".to_string()),
        doc_context: None,
        lossy_replacements: 0,
        extract_recipe: None,
        content: text.to_string(),
    };
    let passage = PassageRecord {
        ordinal: 0,
        text: text.to_string(),
        page: None,
        start: 0,
        end: text.chars().count() as i64,
        token_len: Some(12),
        locator: None,
        heading_path: None,
    };
    store
        .writer()
        .submit(WriteCommand::CommitFile {
            file: record,
            passages: vec![passage],
            jobs_done: Vec::new(),
        })
        .unwrap()
        .wait()
        .unwrap();
}

// SPEC-0006-R58
#[test]
fn encoding_backfill_reenqueues_only_text_files_with_replacement_chars_once() {
    let test_dir = TestDir::new("enc-backfill-selective").unwrap();
    let corpus = test_dir.0.join("corpus");
    std::fs::create_dir_all(&corpus).unwrap();
    let root_path = std::fs::canonicalize(&corpus).unwrap();

    // Write 4 files on disk:
    // - clean.txt (UTF-8; seeded clean in store -> MUST NOT be re-enqueued)
    // - corrupted.tex (valid Windows-1252 LaTeX on disk; seeded with U+FFFD -> MUST be re-enqueued)
    // - report.pdf (dummy bytes on disk; seeded with U+FFFD -> MUST NOT be re-enqueued)
    // - slides.pptx (dummy bytes on disk; seeded with U+FFFD -> MUST NOT be re-enqueued)
    let clean_path = root_path.join("clean.txt");
    std::fs::write(
        &clean_path,
        "Texto limpo em UTF-8 sem nenhum caractere corrompido.",
    )
    .unwrap();
    let tex_path = root_path.join("corrupted.tex");
    std::fs::write(
        &tex_path,
        b"\\usepackage[latin1]{inputenc}\nF\xedsica em Bras\xedlia: Aprova\xe7\xe3o.\n",
    )
    .unwrap();
    let pdf_path = root_path.join("report.pdf");
    std::fs::write(&pdf_path, b"%PDF-1.4\nnot-a-real-pdf-body\n").unwrap();
    let pptx_path = root_path.join("slides.pptx");
    std::fs::write(&pptx_path, b"PK\x03\x04not-a-real-pptx").unwrap();

    // Seed the store directly (so `encoding_backfill_v1` is unset, matching an
    // existing database upgraded to v13).
    let cfg = config(&test_dir);
    let root_id = {
        let store = Store::open(
            StoreConfig::new(cfg.data_dir.clone()),
            Arc::new(VolumeDiskSpace::new(cfg.data_dir.clone())),
        )
        .unwrap();
        store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: root_path.to_string_lossy().into_owned(),
            })
            .unwrap()
            .wait()
            .unwrap();
        let root_id = store.read().unwrap().list_roots().unwrap()[0].id.clone();

        commit_seeded_file(
            &store,
            &root_id,
            &clean_path,
            "txt",
            "Texto limpo em UTF-8 sem nenhum caractere corrompido.",
            FileSignature::from_metadata(&std::fs::metadata(&clean_path).unwrap()),
        );
        commit_seeded_file(
            &store,
            &root_id,
            &tex_path,
            "tex",
            "F\u{FFFD}sica em Bras\u{FFFD}lia: Aprova\u{FFFD}\u{FFFD}o.",
            FileSignature::from_metadata(&std::fs::metadata(&tex_path).unwrap()),
        );
        commit_seeded_file(
            &store,
            &root_id,
            &pdf_path,
            "pdf",
            "Seeded PDF passage with \u{FFFD} glyph that must remain untouched.",
            FileSignature::from_metadata(&std::fs::metadata(&pdf_path).unwrap()),
        );
        commit_seeded_file(
            &store,
            &root_id,
            &pptx_path,
            "pptx",
            "Seeded PPTX passage with \u{FFFD} glyph that must remain untouched.",
            FileSignature::from_metadata(&std::fs::metadata(&pptx_path).unwrap()),
        );
        assert!(store.read().unwrap().encoding_backfill_needed().unwrap());
        store.shutdown().unwrap();
        root_id
    };

    // Open the engine: async backfill must repair ONLY corrupted.tex and mark done.
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents)).unwrap();
    let repaired = wait_until(|| {
        let Ok(resp) = engine.search(&SearchRequest {
            query: "Física".to_string(),
            limit: Some(10),
            utc_offset_minutes: None,
            typing: false,
        }) else {
            return false;
        };
        resp.hits.iter().any(|hit| hit.title == "corrupted")
    });
    assert!(repaired, "corrupted.tex must be repaired by backfill");
    assert!(wait_until(|| {
        let s = engine.index_control().status();
        s.queued_since_ms.is_none() && s.lanes.iter().all(|l| l.pending == 0 && l.in_flight == 0)
    }));
    engine.shutdown().unwrap();

    // Verify store state: marker is set, corrupted.tex is clean (lossy_replacements == 0),
    // and report.pdf / slides.pptx were never re-extracted (seeded passages intact).
    let store = Store::open(
        StoreConfig::new(cfg.data_dir.clone()),
        Arc::new(VolumeDiskSpace::new(cfg.data_dir)),
    )
    .unwrap();
    let snapshot = store.read().unwrap();
    assert!(!snapshot.encoding_backfill_needed().unwrap());

    let tex_id = snapshot
        .file_id_by_rel_path(&root_id, "corrupted.tex")
        .unwrap()
        .expect("corrupted.tex row");
    assert_eq!(snapshot.file_lossy_replacements(tex_id).unwrap(), Some(0));

    let pdf_id = snapshot
        .file_id_by_rel_path(&root_id, "report.pdf")
        .unwrap()
        .expect("report.pdf row");
    let pdf_passages = snapshot.passages_for_file(pdf_id).unwrap();
    assert!(
        pdf_passages[0].text.contains("must remain untouched"),
        "report.pdf must not be re-extracted by encoding backfill"
    );

    let pptx_id = snapshot
        .file_id_by_rel_path(&root_id, "slides.pptx")
        .unwrap()
        .expect("slides.pptx row");
    let pptx_passages = snapshot.passages_for_file(pptx_id).unwrap();
    assert!(
        pptx_passages[0].text.contains("must remain untouched"),
        "slides.pptx must not be re-extracted by encoding backfill"
    );
    drop(snapshot);
    store.shutdown().unwrap();
}

// SPEC-0006-R58
#[test]
fn upgraded_engine_repairs_previously_corrupted_latin1_tex_file_for_search() {
    let test_dir = TestDir::new("enc-backfill-upgrade").unwrap();
    let corpus = test_dir.0.join("corpus");
    std::fs::create_dir_all(&corpus).unwrap();
    let root_path = std::fs::canonicalize(&corpus).unwrap();

    // Write a genuine Windows-1252 Portuguese .tex file on disk.
    let tex_path = root_path.join("tese.tex");
    let win1252_tex: &[u8] = b"\\documentclass{article}\n\
        \\usepackage[latin1]{inputenc}\n\
        \\begin{document}\n\
        F\xedsica em Bras\xedlia: Aprova\xe7\xe3o do Cap\xedtulo Qu\xe2ntico e Ap\xeandice El\xe9trico.\n\
        \\end{document}\n";
    std::fs::write(&tex_path, win1252_tex).unwrap();
    let on_disk_sig = FileSignature::from_metadata(&std::fs::metadata(&tex_path).unwrap());

    // Seed an upgraded database containing `tese.tex` previously indexed with
    // U+FFFD corruption, matching on-disk signature, and unset backfill marker.
    let cfg = config(&test_dir);
    {
        let store = Store::open(
            StoreConfig::new(cfg.data_dir.clone()),
            Arc::new(VolumeDiskSpace::new(cfg.data_dir.clone())),
        )
        .unwrap();
        store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: root_path.to_string_lossy().into_owned(),
            })
            .unwrap()
            .wait()
            .unwrap();
        let root_id = store.read().unwrap().list_roots().unwrap()[0].id.clone();
        commit_seeded_file(
            &store,
            &root_id,
            &tex_path,
            "tex",
            "F\u{FFFD}sica em Bras\u{FFFD}lia: Aprova\u{FFFD}\u{FFFD}o do Cap\u{FFFD}tulo Qu\u{FFFD}ntico e Ap\u{FFFD}ndice El\u{FFFD}trico.",
            on_disk_sig,
        );
        assert!(store.read().unwrap().encoding_backfill_needed().unwrap());
        store.shutdown().unwrap();
    }

    // Open a full Engine: async startup backfill re-extracts `tese.tex` cleanly.
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents)).unwrap();

    let repaired = wait_until(|| {
        let Ok(resp) = engine.search(&SearchRequest {
            query: "Física".to_string(),
            limit: Some(10),
            utc_offset_minutes: None,
            typing: false,
        }) else {
            return false;
        };
        resp.hits.iter().any(|hit| hit.title == "tese")
    });
    assert!(
        repaired,
        "searching for 'Física' must find the repaired Windows-1252 .tex file"
    );

    let brasilia = engine
        .search(&SearchRequest {
            query: "Brasília".to_string(),
            limit: Some(10),
            utc_offset_minutes: None,
            typing: false,
        })
        .unwrap();
    let hit = brasilia
        .hits
        .iter()
        .find(|hit| hit.title == "tese")
        .expect("searching for 'Brasília' must find tese.tex");
    assert!(
        !hit.snippet.contains('\u{FFFD}'),
        "repaired snippet must not contain U+FFFD: {:?}",
        hit.snippet
    );

    engine.shutdown().unwrap();

    // Restarting a second time performs zero backfill work (marker remains set).
    let store = Store::open(
        StoreConfig::new(cfg.data_dir.clone()),
        Arc::new(VolumeDiskSpace::new(cfg.data_dir)),
    )
    .unwrap();
    assert!(!store.read().unwrap().encoding_backfill_needed().unwrap());
    store.shutdown().unwrap();
}
