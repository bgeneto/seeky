//! What a measurement reads from an index besides its search (SPEC-0003-R46,
//! R47). No Tauri command calls it.

use crate::Result;
use crate::engine::Engine;
use std::collections::HashMap;
use std::ops::ControlFlow;
use std::path::Path;

/// One file of the index and its text, for a measurement.
#[derive(Clone, Debug)]
pub struct IndexedFile {
    /// Number of the file in this index.
    pub file_id: i64,
    /// The `doc_id` with which a search names the file. `None` when the file
    /// has no passage: no search can give it.
    pub document_id: Option<String>,
    /// Path of the indexed folder.
    pub root: String,
    /// Path below that folder, with `/` separators.
    pub relative_path: String,
    /// Last folder of `root`; empty for a drive.
    pub root_name: String,
    /// Lowercase, without the dot.
    pub extension: String,
    /// Size of the file.
    pub bytes: i64,
    /// Hash of its text. `None` also for the empty text, which makes no copy.
    pub content_hash: Option<String>,
    /// Language tag, when one was identified.
    pub language: Option<String>,
    /// Its text comes from text recognition, wholly or in part.
    pub recognized: bool,
    /// The text of its passages, in the order of the file.
    pub passages: Vec<String>,
}

impl Engine {
    /// Give each file of the index to `each`, in the order of `file_id`, until
    /// it breaks: the files that a search can give, and the files without
    /// text. All of them are of one state of the index, and one file at a time
    /// is in memory. Files of a folder whose removal is not finished are left
    /// out, as a search leaves them out.
    ///
    /// For a measurement. Never a Tauri command: it gives paths and text.
    ///
    /// # Errors
    ///
    /// A typed read failure.
    pub fn visit_indexed_files(
        &self,
        each: &mut dyn FnMut(IndexedFile) -> ControlFlow<()>,
    ) -> Result<()> {
        let snapshot = self.store().read()?;
        let roots: HashMap<String, (String, String)> = snapshot
            .list_roots()?
            .into_iter()
            .map(|root| {
                let name = Path::new(&root.path)
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                (root.id, (root.path, name))
            })
            .collect();
        snapshot.visit_file_texts(&mut |file| {
            let Some((root, root_name)) = roots.get(&file.root_id) else {
                return ControlFlow::Continue(());
            };
            each(IndexedFile {
                file_id: file.file_id,
                document_id: (!file.passages.is_empty()).then_some(file.doc_id),
                root: root.clone(),
                relative_path: file.rel_path,
                root_name: root_name.clone(),
                extension: file.ext,
                bytes: file.size,
                content_hash: file.content_hash,
                language: file.language,
                recognized: file.recognized,
                passages: file.passages,
            })
        })?;
        Ok(())
    }
}
