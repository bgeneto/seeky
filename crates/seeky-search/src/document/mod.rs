//! Document layer (SPEC-0010 §5.4; WP-4.5 owns the dedupe behavior).
//!
//! Before the candidates are scored, [`copies`] joins the files with the same
//! text (R76). After the score, [`group`] groups the passage candidates by
//! document and applies the configured per-document cap (R23);
//! [`dedupe_passages`] collapses duplicate passages (R31) and
//! [`down_weight_boilerplate`] lowers the score of a passage repeated across
//! documents (R32); [`collapse_documents`] collapses near-duplicate documents
//! (R28-R33). A document is worth its best candidate (R87).

pub(crate) mod copies;
pub mod dedupe;
pub mod group;
pub mod length;

pub use dedupe::{
    CollapseOutcome, CollapseReason, CollapseReport, DedupeOutcome, DuplicateCluster,
    collapse_documents, dedupe_passages, down_weight_boilerplate,
};
pub use group::{Candidate, DocumentGroup, group};
pub use length::{LengthBiasReport, LengthBucketRow};

use seeky_core::{LengthConfig, UnitRef};

/// What the document layer did in one pass (WP-4.4, WP-4.6).
#[derive(Clone, Debug, PartialEq)]
pub struct DocumentLayerReport {
    /// Documents the layer ordered.
    pub documents: usize,
    /// Passages dropped by the per-document cap over the whole set (R23).
    pub dropped_by_cap: usize,
    /// Per-bucket length-bias profile of the ordered document list, before the
    /// near-duplicate collapse (R38).
    pub length: LengthBiasReport,
}

/// The report of the document layer for `documents` in their order.
///
/// The token count of a document is the sum over its capped candidates; its
/// rank ratio is its place in the list, so a positive bucket bias means that
/// the bucket ranks worse than the pool average.
pub(crate) fn report<'a>(
    documents: &[DocumentGroup],
    text_of: impl Fn(UnitRef) -> Option<&'a str>,
    config: &LengthConfig,
) -> DocumentLayerReport {
    let count = documents.len();
    let samples = documents.iter().enumerate().map(|(index, document)| {
        let tokens: usize = document
            .candidates
            .iter()
            .filter_map(|candidate| text_of(candidate.unit))
            .map(length::tokens)
            .sum();
        let rank_ratio = if count > 1 {
            index as f64 / (count - 1) as f64
        } else {
            0.0
        };
        (tokens, rank_ratio)
    });
    DocumentLayerReport {
        documents: count,
        dropped_by_cap: documents.iter().map(|document| document.dropped).sum(),
        length: length::bias_report(samples, config),
    }
}
