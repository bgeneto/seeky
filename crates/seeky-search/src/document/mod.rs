//! Document layer (SPEC-0010 §5.4; WP-4.4 owns the aggregation behavior,
//! WP-4.5 the dedupe behavior).
//!
//! Before the lists are fused, [`copies`] joins the files with the same text
//! (R76). The layer first classes document retrieval: [`group`] groups fused passage
//! candidates by document and applies the configured per-document cap (R23);
//! [`dedupe_passages`] collapses duplicate passages (R31) and
//! [`down_weight_boilerplate`] lowers the score of a passage repeated across
//! documents (R32); [`collapse_documents`] collapses exact and near-duplicate
//! documents after aggregation (R28-R33); [`aggregate`] computes the named
//! signals of §5.4, the configured weighted document score, and the document
//! order (R24-R27). With the document layer disabled the pipeline keeps the
//! as-built v1 view: no cap and a score equal to the best fused passage score
//! (R12).

pub mod aggregate;
pub(crate) mod copies;
pub mod dedupe;
pub mod group;
pub mod length;

pub(crate) use aggregate::report_without_signals;
pub use aggregate::{
    AggregateInput, DocumentLayerReport, DocumentSignal, PassageEvidence, RankingEvidence,
    SignalMask, aggregate, order_by_best_passage_scoped,
};
pub use dedupe::{
    CollapseOutcome, CollapseReason, CollapseReport, DedupeOutcome, DuplicateCluster,
    ScoredDocument, collapse_documents, dedupe_passages, down_weight_boilerplate,
};
pub(crate) use dedupe::{collapse_documents_in_order, dedupe_passages_in_order};
pub(crate) use group::group_in_order;
pub use group::{Candidate, DocumentGroup, Grouping, group};
pub use length::{LengthBiasReport, LengthBucketRow};
