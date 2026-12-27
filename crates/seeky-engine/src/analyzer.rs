//! Corpus-language analyzer selection (WP-3.9, SPEC-0008-R15/R16).
//!
//! The text generation keeps exactly one lexical analyzer configuration
//! (SPEC-0006 §4.3, ADR-0030 decision 1), so the choice is a build-time decision
//! over the corpus languages the store records per document. The store owns the
//! routing rule ([`seeky_store::AnalyzerPolicy`]); this module is the engine half:
//! it reads the corpus tags through the store API (never SQLite directly, never a
//! path), passes them to the policy, and asks the store to serve the selected
//! analyzer.
//!
//! A different route is a different lexical component with its own FTS5 table,
//! while the embedding space is unchanged, so the analyzer change rebuilds the
//! lexical member only and re-embeds no passage (SPEC-0008-R16, SPEC-0006-R31).
//!
//! The deployed default stays [`AnalyzerPolicy::Uniform`] (D-0131): the routed
//! policy is selected only by an explicit benchmark override, exactly like the
//! chunking profile, so the shipped behavior and every golden are byte-identical.

use crate::{EngineError, Result};
use seeky_store::{AnalyzerPolicy, AnalyzerRouting, Store};

/// Variable of a measurement that selects a non-default analyzer policy.
///
/// `uniform` (the default) and `by-document-language` are the only values;
/// anything else fails the open so a mistyped benchmark never silently measures
/// the default.
pub const ANALYZER_POLICY_ENV: &str = "SEEKY_ANALYZER_POLICY";

/// Parse the analyzer-policy override.
///
/// `None`, an empty value, or `uniform` is the as-built neutral analyzer;
/// `by-document-language` routes a unanimous supported corpus to its language
/// analyzer and keeps a mixed, empty, or unsupported corpus neutral.
///
/// # Errors
///
/// [`EngineError::InvalidInput`] for any other value.
pub fn resolve_policy(spec: Option<&str>) -> Result<AnalyzerPolicy> {
    match spec.map(str::trim).filter(|spec| !spec.is_empty()) {
        None | Some("uniform") => Ok(AnalyzerPolicy::Uniform),
        Some("by-document-language") => Ok(AnalyzerPolicy::ByDocumentLanguage),
        Some(other) => Err(EngineError::InvalidInput(format!(
            "{ANALYZER_POLICY_ENV}: unknown policy {other:?}"
        ))),
    }
}

/// The policy of this process: the default, unless a measurement asks for another.
pub(crate) fn selected_policy() -> Result<AnalyzerPolicy> {
    let asked = seeky_core::measurement_variable(ANALYZER_POLICY_ENV);
    asked.map_or(Ok(AnalyzerPolicy::Uniform), |spec| {
        resolve_policy(Some(&spec))
    })
}

/// Route the corpus language tags the store records to one analyzer.
///
/// # Errors
///
/// Typed store errors only.
pub(crate) fn select_routing(store: &Store, policy: AnalyzerPolicy) -> Result<AnalyzerRouting> {
    let languages = store.read()?.document_languages()?;
    let tags: Vec<&str> = languages.iter().map(String::as_str).collect();
    Ok(policy.route(&tags))
}

/// Apply `policy` to the text channel, returning the routing that now serves.
///
/// The uniform route on a neutral generation starts no build (the recipe is
/// unchanged), so the default open is a no-op.
///
/// # Errors
///
/// Typed store errors only.
pub(crate) fn apply(store: &Store, policy: AnalyzerPolicy) -> Result<AnalyzerRouting> {
    let routing = select_routing(store, policy)?;
    store.ensure_text_analyzer(routing)?;
    Ok(routing)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analyzer_policy_defaults_to_uniform() {
        // D-0131: absent or empty input never routes; the shipped config is the
        // neutral analyzer.
        assert_eq!(
            resolve_policy(None).expect("default"),
            AnalyzerPolicy::Uniform
        );
        assert_eq!(
            resolve_policy(Some("")).expect("empty"),
            AnalyzerPolicy::Uniform
        );
        assert_eq!(
            resolve_policy(Some("  uniform ")).expect("uniform"),
            AnalyzerPolicy::Uniform
        );
    }

    #[test]
    fn analyzer_policy_selects_the_documented_routes() {
        // SPEC-0008-R16: the routed policy is available behind the override.
        assert_eq!(
            resolve_policy(Some("by-document-language")).expect("routed"),
            AnalyzerPolicy::ByDocumentLanguage
        );
    }

    #[test]
    fn unknown_analyzer_policy_is_a_typed_error() {
        // A mistyped benchmark never silently measures the default.
        let error = resolve_policy(Some("by-language")).expect_err("unknown policy");
        assert!(matches!(error, EngineError::InvalidInput(_)));
    }
}
