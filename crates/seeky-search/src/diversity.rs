//! MMR diversity and the final per-document limit (SPEC-0010 §5.6; WP-4.9).
//!
//! This is the stage seam. WP-4.9 implements the selection loop and the
//! per-document passage limit (R51–R53); until then the seam returns the
//! previous ordering unchanged, which is the fail-open behavior R12 requires and
//! keeps `diversity.enabled` observable without changing the ranking.

use crate::document::DocumentGroup;
use seeky_core::DiversityConfig;

/// Select the diverse document set for the current ordering.
///
/// WP-4.1 seam: identity. MMR's relevance normalization, similarity fallback,
/// relevance floor, and the per-document passage limit land in WP-4.9. The
/// caller reports the shortfall between the requested depth and the returned
/// hits, so a disabled or inert diversity stage never pads the list (R52).
#[must_use]
pub fn diversify(documents: Vec<DocumentGroup>, _config: &DiversityConfig) -> Vec<DocumentGroup> {
    documents
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::{DocId, DocumentSignals, PassageId};

    fn document(doc_id: &str, score: f64) -> DocumentGroup {
        DocumentGroup {
            doc_id: DocId::from(doc_id),
            candidates: vec![crate::document::Candidate {
                passage: PassageId(1),
                doc_id: DocId::from(doc_id),
                score,
                ranks: Vec::new(),
                content_hash: None,
            }],
            score,
            signals: DocumentSignals::default(),
            dropped: 0,
        }
    }

    #[test]
    fn disabled_diversity_preserves_previous_order() {
        // SPEC-0010-R54: disabling diversity keeps the previous ordering.
        let input = vec![document("a", 0.9), document("b", 0.8)];
        let config = DiversityConfig {
            enabled: false,
            ..DiversityConfig::default()
        };
        let output = diversify(input.clone(), &config);
        assert_eq!(
            output
                .iter()
                .map(|document| document.doc_id.clone())
                .collect::<Vec<_>>(),
            vec![DocId::from("a"), DocId::from("b")]
        );
    }
}
