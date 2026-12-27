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

pub use dedupe::{
    CollapseOutcome, CollapseReason, CollapseReport, DedupeOutcome, DuplicateCluster,
    collapse_documents, dedupe_passages, down_weight_boilerplate,
};
pub use group::{Candidate, DocumentGroup, group};

/// What the document layer did in one pass (WP-4.4).
#[derive(Clone, Debug, PartialEq)]
pub struct DocumentLayerReport {
    /// Documents the layer ordered.
    pub documents: usize,
    /// Passages dropped by the per-document cap over the whole set (R23).
    pub dropped_by_cap: usize,
}

/// The report of the document layer for `documents`.
pub(crate) fn report(documents: &[DocumentGroup]) -> DocumentLayerReport {
    DocumentLayerReport {
        documents: documents.len(),
        dropped_by_cap: documents.iter().map(|document| document.dropped).sum(),
    }
}
