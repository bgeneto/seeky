//! Query routing: the class budget and the retriever emphasis (SPEC-0010 §5.2, R15, R16, R19).
//!
//! The budget is the spec's class table; the emphasis follows the detected
//! rules, not only the class, because an identifier inside a quoted phrase still
//! asks for exact matching even when the phrase keeps the class `mixed`.
//! Emphasis is applied by the fusion stage through
//! [`seeky_core::FusionConfig::class_weights`] when the configured strategy is
//! `query_class_weighted`; the router records the decision so an ablation can
//! attribute an ordering change to it (R22).

use seeky_core::{QueryClass, QueryRule, RetrieverEmphasis, StageBudget};

/// The routing decision of one analyzed query.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Route {
    /// Work the class allows.
    pub budget: StageBudget,
    /// Retrievers the analysis emphasized.
    pub emphasis: RetrieverEmphasis,
}

/// Derive the route from the class and the rules that fired.
#[must_use]
pub fn route(class: QueryClass, rules: &[QueryRule]) -> Route {
    let identifier = rules.iter().any(|rule| is_identifier(*rule));
    let filename = rules.iter().any(|rule| is_filename(*rule));
    let from_class = RetrieverEmphasis::for_class(class);
    Route {
        budget: class.stage_budget(),
        emphasis: RetrieverEmphasis {
            filename: from_class.filename || filename || identifier,
            lexical: from_class.lexical || identifier,
            dense: false,
        },
    }
}

/// Whether a rule is one of the identifier table's rows.
#[must_use]
pub const fn is_identifier(rule: QueryRule) -> bool {
    matches!(
        rule,
        QueryRule::IdentifierUuid
            | QueryRule::IdentifierHash
            | QueryRule::IdentifierCode
            | QueryRule::IdentifierVersion
            | QueryRule::IdentifierEmail
            | QueryRule::IdentifierPath
    )
}

/// Whether a rule is one of the filename-like table's rows.
#[must_use]
pub const fn is_filename(rule: QueryRule) -> bool {
    matches!(
        rule,
        QueryRule::FilenameExtension
            | QueryRule::FilenamePathSeparator
            | QueryRule::FilenameCamelCase
            | QueryRule::FilenameSnakeCase
            | QueryRule::FilenameKnownItemShape
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::MaxStage;

    #[test]
    fn identifier_query_emphasizes_lexical_and_filename() {
        // SPEC-0010-R15.
        let route = route(QueryClass::Identifier, &[QueryRule::IdentifierUuid]);
        assert!(route.emphasis.filename);
        assert!(route.emphasis.lexical);
        assert!(!route.emphasis.dense);
        assert!(!route.budget.rerank_allowed);
        assert_eq!(route.budget.max_stage, MaxStage::Hybrid);
    }

    #[test]
    fn filename_query_keeps_filename_retriever() {
        // SPEC-0010-R16: a filename-like query never loses the filename channel.
        let routed = route(QueryClass::Navigational, &[QueryRule::FilenameExtension]);
        assert!(routed.emphasis.filename);
        // Even as a mixed query, a filename-like token keeps the channel.
        let mixed = route(QueryClass::Mixed, &[QueryRule::FilenameSnakeCase]);
        assert!(mixed.emphasis.filename);
        assert_ne!(mixed.budget.max_stage, MaxStage::Instant);
    }

    #[test]
    fn class_never_enables_a_forbidden_stage() {
        // SPEC-0010-R19: identifier forbids reranking; no class reaches past
        // the furthest emission.
        assert!(!QueryClass::Identifier.stage_budget().rerank_allowed);
        for class in [
            QueryClass::Navigational,
            QueryClass::Conceptual,
            QueryClass::Mixed,
        ] {
            assert_eq!(class.stage_budget(), StageBudget::full(), "{class:?}");
        }
        // Every budget's furthest emission is inside the closed emission set.
        for class in [
            QueryClass::Navigational,
            QueryClass::Identifier,
            QueryClass::Conceptual,
            QueryClass::Mixed,
        ] {
            let budget = class.stage_budget();
            assert!(matches!(
                budget.max_stage,
                MaxStage::Instant | MaxStage::Hybrid | MaxStage::Refined
            ));
        }
    }

    #[test]
    fn broad_classes_emphasize_nothing() {
        for class in [QueryClass::Conceptual, QueryClass::Mixed] {
            let route = route(class, &[]);
            assert_eq!(route.emphasis, RetrieverEmphasis::none(), "{class:?}");
        }
    }
}
