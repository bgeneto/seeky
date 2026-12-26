//! Read-side near-duplicate fields (SPEC-0010 R28–R32, WP-4.5).
//!
//! The digests are written by the WP-3.2 fast lane; these tests prove the
//! additive read seam returns exactly what the index recorded, including a
//! missing value, without a schema change.

mod common;

use common::{TestDir, add_root, open, write_file};
use seeky_core::{DedupeHydration, PassageId};
use seeky_store::document_simhash;

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn recorded_document_and_passage_digests_are_readable() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root_id = add_root(&store, &corpus)?;
    let shared = "the annual maintenance contract for the lisbon office";
    write_file(&store, &root_id, &corpus.join("a.md"), "a", shared)?;
    write_file(&store, &root_id, &corpus.join("b.md"), "b", shared)?;

    let snapshot = store.read()?;
    let files = snapshot.file_ids_under_path(&root_id, &corpus)?;
    assert_eq!(files.len(), 2);
    let mut passages = Vec::new();
    for file in &files {
        passages.extend(snapshot.passages_for_file(*file)?);
    }
    assert_eq!(passages.len(), 2);

    // R30/R31: both recorded digests come back as fixed-width blake3 keys.
    let ids: Vec<PassageId> = passages.iter().map(|row| PassageId(row.id)).collect();
    let digests = DedupeHydration::passage_digests(&snapshot, &ids)?;
    assert_eq!(digests.len(), 2);
    let hashes: Vec<[u8; 32]> = digests
        .iter()
        .map(|digest| digest.text_hash.expect("the fast lane records a hash"))
        .collect();
    assert_eq!(hashes[0], hashes[1], "the same text has the same hash");

    // R32: the grouped document frequency counts copies once.
    let frequencies = DedupeHydration::passage_document_frequencies(&snapshot, &hashes[..1])?;
    assert_eq!(frequencies, vec![(hashes[0], 1)]);

    // R28/R29: the document identity carries the guards and tie-breaks.
    let views = snapshot.hydrate_files(&files)?;
    let doc_ids: Vec<String> = views.units.iter().map(|view| view.doc_id.clone()).collect();
    let documents = DedupeHydration::document_digests(&snapshot, &doc_ids)?;
    assert_eq!(documents.len(), 2);
    for document in &documents {
        assert_eq!(document.ext, "md");
        assert_eq!(document.size, shared.len() as i64);
        assert_eq!(document.modified_ns, 1_700_000_000_000_000_000);
        assert!(
            document.rel_path.ends_with(".md"),
            "root-relative POSIX path"
        );
        assert!(
            document.content_hash.is_some(),
            "the content hash is recorded"
        );
        assert_eq!(
            document.simhash,
            Some(document_simhash(shared)),
            "the recorded SimHash is the index-time key"
        );
        assert_eq!(document.version_group, None);
        assert_eq!(document.duplicate_cluster, None);
    }
    assert_eq!(
        documents[0].content_hash, documents[1].content_hash,
        "identical text has one content hash"
    );

    // A document the snapshot does not contain is simply absent, never a panic.
    let absent = DedupeHydration::document_digests(&snapshot, &["no-such-doc".to_string()])?;
    assert!(absent.is_empty());

    // A different document with the same passage is a second one.
    let longer = format!("{shared}\na closing line of its own");
    write_file(&store, &root_id, &corpus.join("c.md"), "c", &longer)?;
    let frequencies = DedupeHydration::passage_document_frequencies(&store.read()?, &hashes[..1])?;
    assert_eq!(frequencies, vec![(hashes[0], 2)]);
    Ok(())
}
