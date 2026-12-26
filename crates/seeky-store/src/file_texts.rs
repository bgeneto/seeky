//! Every file of the index with the text of its passages, for a measurement
//! (SPEC-0003-R46, R47). The application does not use it.

use crate::error::sqlite_to_store_error;
use crate::{ReadSnapshot, Result, codec, writer};
use rusqlite::{Connection, params};
use std::ops::ControlFlow;

/// One file and the text of its passages.
#[derive(Clone, Debug)]
pub struct FileText {
    /// `files.id`.
    pub file_id: i64,
    /// Public document identifier.
    pub doc_id: String,
    /// The folder that holds the file.
    pub root_id: String,
    /// Path below the folder, with `/` separators.
    pub rel_path: String,
    /// Lowercase extension.
    pub ext: String,
    /// Size in bytes.
    pub size: i64,
    /// `blake3` of the text, in hexadecimal; `None` when none is recorded or
    /// the text is empty.
    pub content_hash: Option<String>,
    /// Language tag, when the extractor identified one.
    pub language: Option<String>,
    /// A passage of the file comes from text recognition.
    pub recognized: bool,
    /// The model that recognized that text, as
    /// `<engine id>@<engine revision>/<preprocessing version>`.
    pub recognizer: Option<String>,
    /// The passages of the active chunking, in the order of the file.
    pub passages: Vec<String>,
}

/// One row for each passage, and one for a file without passages. The order is
/// that of the two indexes that the join walks, so SQLite sorts nothing and
/// the rows of one file arrive together.
const FILE_TEXTS_SQL: &str = "SELECT f.id, f.doc_id, f.root_id, f.rel_path, f.ext, f.size,
            f.content_hash, f.language, p.text_zstd, p.source,
            o.engine_id || '@' || o.engine_revision || '/' || o.preprocessing_version
       FROM files f
       LEFT JOIN ocr_files o ON o.file_id = f.id
       LEFT JOIN passages p ON p.file_id = f.id AND p.chunking_id = ?1
      ORDER BY f.id, p.ordinal";

impl ReadSnapshot {
    /// Give each file to `each`, in the order of `file_id`, until it breaks.
    /// Only one file is in memory at a time.
    ///
    /// # Errors
    ///
    /// Typed store errors; a passage that does not decompress is `Corrupt`.
    pub fn visit_file_texts(
        &self,
        each: &mut dyn FnMut(FileText) -> ControlFlow<()>,
    ) -> Result<()> {
        self.with(|connection| visit(connection, each))
    }
}

fn visit(conn: &Connection, each: &mut dyn FnMut(FileText) -> ControlFlow<()>) -> Result<()> {
    let chunking = writer::active_text_chunking(conn)?;
    let empty_text = blake3::hash(b"");
    let mut statement = conn
        .prepare(FILE_TEXTS_SQL)
        .map_err(sqlite_to_store_error)?;
    let mut rows = statement
        .query(params![chunking])
        .map_err(sqlite_to_store_error)?;
    let mut current: Option<FileText> = None;
    while let Some(row) = rows.next().map_err(sqlite_to_store_error)? {
        let file_id: i64 = row.get(0).map_err(sqlite_to_store_error)?;
        if current.as_ref().is_none_or(|file| file.file_id != file_id) {
            let hash: Option<Vec<u8>> = row.get(6).map_err(sqlite_to_store_error)?;
            let next = FileText {
                file_id,
                doc_id: row.get(1).map_err(sqlite_to_store_error)?,
                root_id: row.get(2).map_err(sqlite_to_store_error)?,
                rel_path: row.get(3).map_err(sqlite_to_store_error)?,
                ext: row.get(4).map_err(sqlite_to_store_error)?,
                size: row.get(5).map_err(sqlite_to_store_error)?,
                content_hash: hash
                    .and_then(|hash| <[u8; 32]>::try_from(hash).ok())
                    .map(blake3::Hash::from)
                    .filter(|hash| *hash != empty_text)
                    .map(|hash| hash.to_hex().to_string()),
                language: row.get(7).map_err(sqlite_to_store_error)?,
                recognized: false,
                recognizer: None,
                passages: Vec::new(),
            };
            if let Some(done) = current.replace(next)
                && each(done).is_break()
            {
                return Ok(());
            }
        }
        let text: Option<Vec<u8>> = row.get(8).map_err(sqlite_to_store_error)?;
        let (Some(file), Some(text)) = (current.as_mut(), text) else {
            continue;
        };
        let source: String = row.get(9).map_err(sqlite_to_store_error)?;
        if source == "ocr" {
            file.recognized = true;
            file.recognizer = row.get(10).map_err(sqlite_to_store_error)?;
        }
        file.passages.push(codec::decompress_passage(&text)?);
    }
    if let Some(last) = current {
        // The last file: there is nothing left to stop.
        let _ = each(last);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_walk_over_every_file_sorts_nothing() {
        // A sort would hold the text of the whole index in memory.
        let mut conn = Connection::open_in_memory().unwrap();
        crate::schema::create_latest_schema(&mut conn, &crate::BackendDefaults::default()).unwrap();

        let plan: Vec<String> = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {FILE_TEXTS_SQL}"))
            .unwrap()
            .query_map(params![1], |row| row.get(3))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();

        assert!(
            !plan.iter().any(|step| step.contains("TEMP B-TREE")),
            "{plan:?}"
        );
    }
}
