//! Document layer (SPEC-0010 §5.4; WP-4.4 owns the aggregation behavior).
//!
//! WP-4.1 owns the stage seam: grouping by document with the configured passage
//! cap (R23), exact-hash passage dedupe (R31, behavior completed in WP-4.5), the
//! document ordering, and the disabled-by-default length corrections (R38). The
//! weighted signal aggregation of §5.4 and MMR are later work packages; this
//! module keeps the previous ordering so enabling them cannot change the ranking
//! silently (R12).

pub mod aggregate;
pub mod dedupe;
pub mod group;

pub use aggregate::order_documents;
pub use dedupe::dedupe_passages;
pub use group::{Candidate, DocumentGroup, group};
