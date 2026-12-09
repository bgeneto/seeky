//! XLSX and legacy XLS rows (SPEC-0008 §5.2, Appendix B).
//!
//! One `SheetRow` block per non-empty row, the sheet name as a level-1 heading,
//! and cached values only (a formula's source text is never indexed). Row 0 is
//! treated as the table header and emitted as `TableCell` blocks.

use crate::blocks::Builder;
use calamine::{Reader, open_workbook_auto};
use seeky_core::{
    BlockKind, CancelToken, DocumentFormat, ExtractError, ExtractInput, ExtractLimits,
    ExtractedDocument, Extractor, Locator, ParseStage,
};
use std::time::Instant;

/// The spreadsheet extractor; it serves both `.xlsx` and `.xls`.
pub(crate) struct SheetExtractor {
    /// Format this instance was registered under.
    pub format: DocumentFormat,
}

impl Extractor for SheetExtractor {
    fn format(&self) -> DocumentFormat {
        self.format
    }

    fn supports(&self, format: DocumentFormat) -> bool {
        matches!(format, DocumentFormat::Xlsx | DocumentFormat::Xls)
    }

    fn extract(
        &self,
        input: &ExtractInput<'_>,
        limits: &ExtractLimits,
        cancel: &CancelToken,
    ) -> Result<ExtractedDocument, ExtractError> {
        let bytes = std::fs::metadata(input.path)
            .map(|metadata| metadata.len())
            .unwrap_or(0);
        if bytes > limits.max_input_bytes {
            return Err(ExtractError::TooLarge {
                limit_bytes: limits.max_input_bytes,
            });
        }
        let mut builder = Builder::new(input.format, limits.max_chars);
        builder.set_deadline(Instant::now() + limits.deadline.mul_f64(0.85));
        builder.set_bytes_read(bytes);
        let mut workbook = open_workbook_auto(input.path).map_err(|_| ExtractError::Malformed {
            format: input.format,
            stage: ParseStage::Open,
        })?;
        let names: Vec<String> = workbook.sheet_names().clone();
        for (index, name) in names.iter().enumerate() {
            if cancel.is_cancelled() {
                return Err(ExtractError::Cancelled);
            }
            // A spent deadline or character budget ends the pass here: no
            // further sheet is loaded for a builder that writes nothing.
            if builder.is_truncated() {
                break;
            }
            let sheet = i64::try_from(index).unwrap_or(0) + 1;
            let range = workbook
                .worksheet_range(name)
                .map_err(|_| ExtractError::Malformed {
                    format: input.format,
                    stage: ParseStage::Parse,
                })?;
            builder.block(
                BlockKind::Heading { level: 1 },
                Some(Locator::SheetCell {
                    sheet,
                    row: 0,
                    col: 0,
                }),
                None,
                name,
            )?;
            for (row_index, row) in range.rows().enumerate() {
                if builder.is_truncated() {
                    break;
                }
                let row_number = i64::try_from(row_index).unwrap_or(0);
                let values: Vec<String> = row
                    .iter()
                    .map(std::string::ToString::to_string)
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty())
                    .collect();
                if values.is_empty() {
                    continue;
                }
                let locator = Some(Locator::SheetCell {
                    sheet,
                    row: row_number,
                    col: 0,
                });
                if row_index == 0 {
                    for value in &values {
                        builder.block(BlockKind::TableCell, locator, None, value)?;
                    }
                } else {
                    builder.block(BlockKind::SheetRow, locator, None, &values.join(" | "))?;
                }
            }
        }
        crate::registry::finish(builder, limits, cancel)
    }
}
