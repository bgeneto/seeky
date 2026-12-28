//! The OCR provenance port over the SQL store (SPEC-0009-R19-R21).
//!
//! Reads go through a read snapshot, writes through the single writer
//! transaction, so a lane never holds a store lock across a page transcription
//! (SPEC-0009-R23) and the file's passages and provenance commit together or
//! not at all (R25).

use super::ocr::{
    OcrProvenanceStore, OcrReadError, OcrWrite, OcrWriteError, RawOcrFileRow, RawOcrPageRow,
    outcome_label,
};
use seeky_core::{FileId, FileSignature};
use seeky_extract::OcrFileOutcome;
use seeky_store::{
    OcrCommit, OcrFileRow, OcrPageRecord, OcrPageRow, OcrPassageRecord, Pending, Store, StoreError,
    WriteCommand,
};

/// One store, adapted to the OCR pass's persistence port.
#[derive(Clone)]
pub struct StoreOcrProvenance {
    store: Store,
    /// The version of the file that the pass reads (SPEC-0009-R40).
    version: FileSignature,
    /// What the row of the file said when the pass started.
    expected_row: Option<FileSignature>,
}

impl StoreOcrProvenance {
    /// Adapt one store for a pass over one file: `version` is the file on the
    /// disk before the pass opens it, `expected_row` what its row says then.
    #[must_use]
    pub fn new(store: Store, version: FileSignature, expected_row: Option<FileSignature>) -> Self {
        Self {
            store,
            version,
            expected_row,
        }
    }
}

impl StoreOcrProvenance {
    fn provenance(
        &self,
        file_id: i64,
    ) -> Result<(Option<OcrFileRow>, Vec<OcrPageRow>), OcrReadError> {
        self.store
            .read()
            .and_then(|snapshot| snapshot.ocr_provenance(FileId(file_id)))
            .map_err(|error| {
                tracing::warn!(error = %error, "the stored recognition of a file was not read");
                OcrReadError
            })
    }
}

impl OcrProvenanceStore for StoreOcrProvenance {
    fn file_version(&self) -> FileSignature {
        self.version
    }

    fn read_file_row(&self, file_id: i64) -> Result<Option<RawOcrFileRow>, OcrReadError> {
        let (file, _) = self.provenance(file_id)?;
        Ok(file.map(|row| RawOcrFileRow {
            engine_id: row.engine_id,
            engine_revision: row.engine_revision,
            preprocessing_version: row.preprocessing_version,
            outcome: row.outcome,
            pages_total: row.pages_total,
            pages_ocred: row.pages_ocred,
        }))
    }

    fn read_page_rows(&self, file_id: i64) -> Result<Vec<RawOcrPageRow>, OcrReadError> {
        let (_, pages) = self.provenance(file_id)?;
        Ok(pages
            .into_iter()
            .map(|row| RawOcrPageRow {
                page: row.page,
                mean_confidence: row.mean_confidence,
                raster_sha256: row.raster_sha256,
                text_sha256: row.text_sha256,
                characters: row.characters,
                stored_text: row.stored_text,
                engine_id: row.engine_id,
                engine_revision: row.engine_revision,
                preprocessing_version: row.preprocessing_version,
                source: row.source,
            })
            .collect())
    }

    fn commit_ocr(&self, write: OcrWrite) -> Result<(), OcrWriteError> {
        let _span = tracing::debug_span!("index.ocr.commit").entered();
        let commit = OcrCommit {
            file_id: write.file_id,
            engine_id: write.file.engine_id,
            engine_revision: write.file.engine_revision,
            preprocessing_version: write.file.preprocessing_version,
            // The reason of a `failed` or `unavailable` outcome is health
            // state, not provenance, so only the 1:1 label is stored.
            outcome: outcome_label(write.file.outcome.unwrap_or(OcrFileOutcome::TextOnly))
                .to_string(),
            pages_total: write.file.pages_total,
            pages_ocred: write.file.pages_ocred,
            pages: write
                .pages
                .into_iter()
                .map(|page| OcrPageRecord {
                    page: page.page,
                    mean_confidence: page.mean_confidence,
                    raster_sha256: page.raster_sha256,
                    text_sha256: page.text_sha256,
                    characters: page.characters,
                })
                .collect(),
            passages: write
                .passages
                .into_iter()
                .map(|passage| OcrPassageRecord {
                    page: passage.page,
                    text: passage.text,
                })
                .collect(),
            version: self.version,
            confirmed_pages: write.confirmed_pages,
            expected_row: self.expected_row,
            replaced_pages: write.replaced_pages,
            doc_context: write.doc_context,
        };
        self.store
            .writer()
            .submit(WriteCommand::CommitOcr(commit))
            .and_then(Pending::wait)
            .map(|_| ())
            .map_err(|error| match error {
                StoreError::StaleJob => OcrWriteError::Stale,
                _ => OcrWriteError::Store,
            })
    }
}
