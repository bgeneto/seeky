//! Grouping of fused passage candidates by document (SPEC-0010 §5.4, R23).

use seeky_core::{DocId, DocumentConfig, DocumentSignals, RetrieverRank, UnitRef};
use std::collections::HashMap;

/// One candidate of the document layer.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    /// Retrieval unit.
    pub unit: UnitRef,
    /// Owning document.
    pub doc_id: DocId,
    /// Fused passage score; the document layer's input evidence.
    pub score: f64,
    /// Per-retriever provenance carried through the stages (R43).
    pub ranks: Vec<RetrieverRank>,
    /// Recorded passage content hash; `None` when the index has none (R30, R31).
    pub content_hash: Option<[u8; 32]>,
}

/// One document with its capped candidate passages.
#[derive(Clone, Debug, PartialEq)]
pub struct DocumentGroup {
    /// Document identifier.
    pub doc_id: DocId,
    /// Candidate passages, ordered by fused score with the R8 tie-break.
    pub candidates: Vec<Candidate>,
    /// Ordering key of the document.
    pub score: f64,
    /// Normalized signals; zero until the WP-4.4 aggregation fills them.
    pub signals: DocumentSignals,
    /// Passages dropped by the per-document cap.
    pub dropped: usize,
}

/// Grouping output.
#[derive(Clone, Debug, PartialEq)]
pub struct Grouping {
    /// Documents in first-appearance order; call
    /// [`crate::document::order_documents`] after dedupe to order them.
    pub documents: Vec<DocumentGroup>,
    /// Passages dropped by the per-document cap over the whole set.
    pub dropped_by_cap: usize,
}

impl Grouping {
    /// Drop candidates that a later stage removed, and documents left empty.
    ///
    /// Used by passage dedupe, which runs over the capped candidate set (R31).
    pub fn retain(&mut self, kept: &std::collections::HashSet<UnitRef>) {
        for document in &mut self.documents {
            document
                .candidates
                .retain(|candidate| kept.contains(&candidate.unit));
        }
        self.documents
            .retain(|document| !document.candidates.is_empty());
    }

    /// Every candidate of the grouped set, in document order.
    #[must_use]
    pub fn candidates(&self) -> Vec<Candidate> {
        self.documents
            .iter()
            .flat_map(|document| document.candidates.iter().cloned())
            .collect()
    }
}

/// Group fused candidates by document and apply the configured passage cap.
///
/// R23: within a document the candidates are ordered by fused score descending
/// with the R8 tie-break (unit ascending: the passage ID), and only the best
/// `document.passages_per_document` survive for later stages; the dropped count
/// is recorded per document and for the whole set. The grouping therefore
/// sorts each document's candidates itself instead of trusting the caller's
/// order. With the document layer disabled the cap is not applied and every
/// candidate is kept, which is the as-built v1 view of a document (several hits
/// per file). The document list is ordered separately by
/// [`crate::document::order_documents`] once aggregation or dedupe has run
/// (§5.4).
#[must_use]
pub fn group(candidates: Vec<Candidate>, config: &DocumentConfig) -> Grouping {
    let mut documents = gathered(candidates);
    for document in &mut documents {
        // R23: fused score descending, then the R8 unit tie-break.
        document.candidates.sort_by(|left, right| {
            right
                .score
                .total_cmp(&left.score)
                .then_with(|| left.unit.cmp(&right.unit))
        });
    }
    capped(documents, config)
}

/// [`group`] for candidates that are in their order already (SPEC-0010-R87):
/// each document keeps the order in which they are given.
pub(crate) fn group_in_order(candidates: Vec<Candidate>, config: &DocumentConfig) -> Grouping {
    capped(gathered(candidates), config)
}

/// The candidates of each document, the documents by their first one.
fn gathered(candidates: Vec<Candidate>) -> Vec<DocumentGroup> {
    let mut documents: Vec<DocumentGroup> = Vec::new();
    let mut index_of: HashMap<DocId, usize> = HashMap::new();
    for candidate in candidates {
        let position = match index_of.get(&candidate.doc_id) {
            Some(position) => *position,
            None => {
                index_of.insert(candidate.doc_id.clone(), documents.len());
                documents.push(DocumentGroup {
                    doc_id: candidate.doc_id.clone(),
                    candidates: Vec::new(),
                    score: 0.0,
                    signals: DocumentSignals::default(),
                    dropped: 0,
                });
                documents.len() - 1
            }
        };
        documents[position].candidates.push(candidate);
    }
    documents
}

/// Apply the passage cap of each document, when the layer is on.
fn capped(mut documents: Vec<DocumentGroup>, config: &DocumentConfig) -> Grouping {
    let mut dropped_by_cap = 0;
    for document in &mut documents {
        if config.enabled && document.candidates.len() > config.passages_per_document {
            let dropped = document.candidates.len() - config.passages_per_document;
            document.candidates.truncate(config.passages_per_document);
            document.dropped = dropped;
            dropped_by_cap += dropped;
        }
    }
    documents.retain(|document| !document.candidates.is_empty());
    Grouping {
        documents,
        dropped_by_cap,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::PassageId;

    fn candidate(passage: i64, doc: &str, score: f64) -> Candidate {
        Candidate {
            unit: UnitRef::Passage(PassageId(passage)),
            doc_id: doc.to_string(),
            score,
            ranks: Vec::new(),
            content_hash: None,
        }
    }

    #[test]
    fn document_cap_keeps_top_passages() {
        // SPEC-0010-R23.
        let config = DocumentConfig {
            enabled: true,
            passages_per_document: 2,
            ..DocumentConfig::default()
        };
        let grouping = group(
            vec![
                candidate(1, "a", 0.9),
                candidate(2, "a", 0.8),
                candidate(3, "a", 0.7),
                candidate(4, "b", 0.6),
            ],
            &config,
        );
        assert_eq!(grouping.documents.len(), 2);
        assert_eq!(grouping.documents[0].doc_id, "a");
        assert_eq!(
            grouping.documents[0]
                .candidates
                .iter()
                .map(|candidate| candidate.unit.id())
                .collect::<Vec<_>>(),
            vec![1, 2]
        );
        assert_eq!(grouping.documents[1].doc_id, "b");
        assert_eq!(grouping.dropped_by_cap, 1);
    }

    #[test]
    fn cap_drops_are_counted() {
        // SPEC-0010-R23: one drop counter per group and for the whole set.
        let config = DocumentConfig {
            enabled: true,
            passages_per_document: 1,
            ..DocumentConfig::default()
        };
        let grouping = group(
            vec![
                candidate(1, "a", 0.9),
                candidate(2, "a", 0.8),
                candidate(3, "b", 0.7),
                candidate(4, "b", 0.6),
                candidate(5, "b", 0.5),
            ],
            &config,
        );
        assert_eq!(grouping.dropped_by_cap, 3);
        assert_eq!(grouping.documents[0].dropped, 1);
        assert_eq!(grouping.documents[1].dropped, 2);
    }

    #[test]
    fn disabled_document_layer_keeps_every_passage() {
        // SPEC-0010-R12: disabling the layer restores the passage view.
        let config = DocumentConfig {
            enabled: false,
            passages_per_document: 1,
            ..DocumentConfig::default()
        };
        let grouping = group(
            vec![candidate(1, "a", 0.9), candidate(2, "a", 0.8)],
            &config,
        );
        assert_eq!(grouping.documents[0].candidates.len(), 2);
        assert_eq!(grouping.dropped_by_cap, 0);
    }

    #[test]
    fn document_order_is_score_then_id() {
        // SPEC-0010-R8: total order of the document list.
        let config = DocumentConfig::default();
        let mut grouping = group(
            vec![
                candidate(1, "b", 0.5),
                candidate(2, "a", 0.5),
                candidate(3, "c", 0.9),
            ],
            &config,
        );
        super::super::aggregate::order_by_best_passage_scoped(&mut grouping.documents, None);
        let order: Vec<&str> = grouping
            .documents
            .iter()
            .map(|document| document.doc_id.as_str())
            .collect();
        assert_eq!(order, vec!["c", "a", "b"]);
        assert_eq!(grouping.documents[0].score, 0.9);
    }

    #[test]
    fn cap_keeps_the_best_passages_regardless_of_input_order() {
        // SPEC-0010-R23: the cap ranks by fused score, not by arrival order.
        let config = DocumentConfig {
            enabled: true,
            passages_per_document: 2,
            ..DocumentConfig::default()
        };
        let grouping = group(
            vec![
                candidate(9, "a", 0.1),
                candidate(4, "a", 0.9),
                candidate(7, "a", 0.5),
                candidate(2, "a", 0.5),
            ],
            &config,
        );
        assert_eq!(
            grouping.documents[0]
                .candidates
                .iter()
                .map(|candidate| candidate.unit.id())
                .collect::<Vec<_>>(),
            vec![4, 2],
            "score descending, then passage ID ascending"
        );
        assert_eq!(grouping.documents[0].dropped, 2);
        assert_eq!(grouping.dropped_by_cap, 2);
    }

    #[test]
    fn candidates_sorted_by_unit_come_in_passage_number_order() {
        // SPEC-0010-R8: with every score equal, only the tie-break orders the
        // candidates. It is the document ID, then the passage number.
        let config = DocumentConfig {
            enabled: false,
            ..DocumentConfig::default()
        };
        let mut seed = 11_u64;
        let mut next = move || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            seed >> 33
        };
        for _ in 0..64 {
            // Distinct passage numbers in a random order, spread over three
            // documents. Both signs and both ends of the range occur.
            let mut numbers = vec![i64::MIN, -1, 0, i64::MAX];
            numbers.extend((0..12).map(|_| i64::try_from(next()).unwrap_or(0)));
            numbers.sort_unstable();
            numbers.dedup();
            let mut input: Vec<(u64, i64, &str)> = numbers
                .iter()
                .map(|number| {
                    let doc = ["a", "b", "c"][(next() % 3) as usize];
                    (next(), *number, doc)
                })
                .collect();
            input.sort_unstable();

            let mut grouping = group(
                input
                    .iter()
                    .map(|(_, number, doc)| candidate(*number, doc, 0.5))
                    .collect(),
                &config,
            );
            super::super::aggregate::order_documents(&mut grouping.documents);

            let got: Vec<(String, i64)> = grouping
                .candidates()
                .iter()
                .map(|candidate| (candidate.doc_id.clone(), candidate.unit.id()))
                .collect();
            let mut expected: Vec<(String, i64)> = input
                .iter()
                .map(|(_, number, doc)| ((*doc).to_string(), *number))
                .collect();
            expected.sort();
            assert_eq!(got, expected);
        }
    }

    #[test]
    fn grouping_has_one_group_per_document_and_is_deterministic() {
        // SPEC-0010-R9, R23, R27: no duplicate document, and a fixed input
        // groups identically on every run.
        let config = DocumentConfig {
            enabled: true,
            passages_per_document: 2,
            ..DocumentConfig::default()
        };
        let input = vec![
            candidate(1, "b", 0.9),
            candidate(2, "a", 0.8),
            candidate(3, "b", 0.7),
            candidate(4, "c", 0.6),
            candidate(5, "b", 0.5),
            candidate(6, "a", 0.4),
        ];
        let first = group(input.clone(), &config);
        let second = group(input, &config);
        assert_eq!(first, second);
        let mut seen = std::collections::BTreeSet::new();
        for document in &first.documents {
            assert!(seen.insert(document.doc_id.clone()), "duplicate document");
            assert!(document.candidates.len() <= 2);
        }
    }
}
