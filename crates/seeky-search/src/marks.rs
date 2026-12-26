//! The words to mark in the texts of the results (ADR-0109 decision 10,
//! SPEC-0002-R76).

use seeky_core::{Concept, MAX_MARK_CHARS, MAX_MARKS, Mark};

/// The forms of the concepts, in the order of the query, each once.
///
/// `by_start` says for each concept whether the text index searched the start
/// of its word. That counts for the word itself, the first form, and for every
/// form of a code (SPEC-0010-R82).
#[must_use]
pub(crate) fn marks_of(concepts: &[Concept], by_start: &[bool]) -> Vec<Mark> {
    let mut marks: Vec<Mark> = Vec::new();
    for (place, concept) in concepts.iter().enumerate() {
        let started = by_start.get(place).copied().unwrap_or(false);
        for (number, text) in concept.forms.iter().enumerate() {
            if text.chars().count() > MAX_MARK_CHARS {
                continue;
            }
            let start = started && (number == 0 || concept.kind.is_code());
            if let Some(known) = marks.iter_mut().find(|mark| mark.text == *text) {
                known.start |= start;
            } else if marks.len() < MAX_MARKS {
                marks.push(Mark {
                    text: text.clone(),
                    start,
                });
            }
        }
    }
    marks
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::{ConceptKind, WordStart};

    fn concept(forms: &[&str], kind: ConceptKind) -> Concept {
        Concept {
            word: forms[0].into(),
            forms: forms.iter().map(|form| (*form).to_string()).collect(),
            kind,
            start: WordStart::WhenAlone,
        }
    }

    fn shown(marks: &[Mark]) -> Vec<(&str, bool)> {
        marks
            .iter()
            .map(|mark| (mark.text.as_str(), mark.start))
            .collect()
    }

    #[test]
    fn marks_are_the_forms_in_the_order_of_the_query() {
        // SPEC-0002-R76.
        let concepts = [
            concept(&["contrato", "contratos"], ConceptKind::Word),
            concept(&["xt 6578", "xt6578"], ConceptKind::Code),
            concept(&["foto", "fotos"], ConceptKind::Word),
        ];
        assert_eq!(
            shown(&marks_of(&concepts, &[false, true, true])),
            [
                ("contrato", false),
                ("contratos", false),
                ("xt 6578", true),
                ("xt6578", true),
                ("foto", true),
                ("fotos", false),
            ]
        );
        assert!(marks_of(&[], &[]).is_empty());
    }

    #[test]
    fn marks_are_bounded() {
        // SPEC-0002-R76: at most 64, each of at most 64 characters, each once.
        let long = "é".repeat(MAX_MARK_CHARS + 1);
        let longest = "é".repeat(MAX_MARK_CHARS);
        let mut concepts = vec![
            concept(&["joined", &long, &longest], ConceptKind::Word),
            concept(&["other", "joined"], ConceptKind::Word),
        ];
        concepts.extend((0..MAX_MARKS).map(|n| concept(&[&format!("w{n}")], ConceptKind::Word)));

        let marks = marks_of(&concepts, &[false, true]);
        assert_eq!(marks.len(), MAX_MARKS);
        assert_eq!(
            &shown(&marks)[..4],
            [
                ("joined", false),
                (longest.as_str(), false),
                ("other", true),
                ("w0", false),
            ]
        );
        assert!(marks.iter().all(|mark| mark.text != long));
    }
}
