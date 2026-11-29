//! Document layer (SPEC-0010 §5.4; WP-4.4 owns the aggregation behavior).
//!
//! The layer first classes document retrieval: [`group`] groups fused passage
//! candidates by document and applies the configured per-document cap (R23);
//! [`dedupe_passages`] collapses passages by recorded content hash (R31, the
//! near-duplicate rules are WP-4.5's); [`aggregate`] computes the named signals
//! of §5.4, the configured weighted document score, and the document order
//! (R24–R27). With the document layer disabled the pipeline keeps the as-built
//! v1 view: no cap and a score equal to the best fused passage score (R12).

pub mod aggregate;
pub mod dedupe;
pub mod group;

pub use aggregate::{
    AggregateInput, DocumentLayerReport, DocumentSignal, PassageEvidence, RankingEvidence,
    SignalMask, aggregate, order_by_best_passage,
};
pub use dedupe::dedupe_passages;
pub use group::{Candidate, DocumentGroup, Grouping, group};
