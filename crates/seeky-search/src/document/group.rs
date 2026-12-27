//! Grouping of the scored passage candidates by document (SPEC-0010 §5.4, R23).

use seeky_core::{DocId, DocumentConfig, RetrieverRank, UnitRef};
use std::collections::HashMap;

/// One candidate of the document layer.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    /// Retrieval unit.
    pub unit: UnitRef,
    /// Owning document.
    pub doc_id: DocId,
    /// Passage score of R85; the document layer's input evidence.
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
    /// Candidate passages, best first (R87, R89).
    pub candidates: Vec<Candidate>,
    /// The score of its best passage.
    pub score: f64,
    /// Passages dropped by the per-document cap.
    pub dropped: usize,
}

/// Grouping output.
#[derive(Clone, Debug, PartialEq)]
pub struct Grouping {
    /// Documents in first-appearance order.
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

/// Group candidates by document and apply the configured passage cap.
///
/// The candidates come in their order (SPEC-0010-R87, R89), and each document
/// keeps it. Only the first `document.passages_per_document` passages of a
/// document survive for later stages (R23); the dropped count is recorded per
/// document and for the whole set.
#[must_use]
pub fn group(candidates: Vec<Candidate>, config: &DocumentConfig) -> Grouping {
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
                    dropped: 0,
                });
                documents.len() - 1
            }
        };
        documents[position].candidates.push(candidate);
    }
    documents
}

/// Apply the passage cap of each document.
fn capped(mut documents: Vec<DocumentGroup>, config: &DocumentConfig) -> Grouping {
    let mut dropped_by_cap = 0;
    for document in &mut documents {
        if document.candidates.len() > config.passages_per_document {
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
            passages_per_document: 2,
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
            passages_per_document: 1,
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
    fn grouping_has_one_group_per_document_and_is_deterministic() {
        // SPEC-0010-R9, R23, R27: no duplicate document, and a fixed input
        // groups identically on every run.
        let config = DocumentConfig {
            passages_per_document: 2,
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
