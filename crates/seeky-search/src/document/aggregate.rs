//! Document aggregation and ordering (SPEC-0010 §5.4).
//!
//! WP-4.1 owns the ordering seam only. The weighted signal aggregation of
//! §5.4 (R24–R26) lands in WP-4.4; until then the document score is the best
//! fused passage score of the group, which is exactly the order the as-built
//! pipeline already has, so enabling the document layer cannot reorder results
//! before that work package implements the signals (R12).

use super::group::DocumentGroup;

/// Order the document list by score descending, then document ID (R8).
///
/// The group score is the score of its best candidate (candidates arrive in
/// fused order). Replacing it with the weighted signals of §5.4 is WP-4.4's
/// change and keeps this function's ordering contract.
pub fn order_documents(documents: &mut [DocumentGroup]) {
    for document in documents.iter_mut() {
        document.score = document
            .candidates
            .first()
            .map_or(0.0, |candidate| candidate.score);
    }
    documents.sort_by(|left, right| {
        right
            .score
            .total_cmp(&left.score)
            .then_with(|| left.doc_id.cmp(&right.doc_id))
    });
}
