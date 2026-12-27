//! What the outcomes of the pages say about a file, and which languages a pass
//! tries (SPEC-0009-R13, R15, R18).

// The typed outcome enums live in `seeky-core` (SPEC-0009 §4.2): `OcrJobSummary`
// rides `IndexerEvent::JobFinished` (SPEC-0007 v0.5 A-3), and `seeky-core` cannot
// depend on this crate. They are re-exported here so the extractor's own API and
// its tests keep one path.
pub use seeky_core::{OcrFailure, OcrFileOutcome, OcrPageOutcome, OcrUnavailableReason};

/// What the active engine's declared language set says about one document
/// (SPEC-0009-R15).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LanguageDecision<'a> {
    /// Attempt the candidate pages: the language is unknown or declared.
    Attempt,
    /// Skip them as a typed, counted, non-failure outcome.
    Unsupported { language: &'a str },
}

/// Decide whether a document's identified language may be transcribed
/// (SPEC-0009-R15).
///
/// An empty declared set means "not declared" — the `supported_languages()`
/// trait default — so the page is attempted and O4 judges quality. An unknown
/// document language is attempted too, and the document keeps `Unknown`: this
/// decision reads the language that extraction already recorded and runs no
/// identifier of its own. Matching is case-insensitive on the primary subtag,
/// so a declared `pt` accepts `pt-BR`.
#[must_use]
pub fn decide_language<'a>(declared: &[String], language: Option<&'a str>) -> LanguageDecision<'a> {
    let Some(language) = language.filter(|tag| !tag.is_empty() && *tag != "und") else {
        return LanguageDecision::Attempt;
    };
    if declared.is_empty() {
        return LanguageDecision::Attempt;
    }
    let primary = language.split(['-', '_']).next().unwrap_or(language);
    let supported = declared.iter().any(|entry| {
        let entry_primary = entry.split(['-', '_']).next().unwrap_or(entry);
        entry.eq_ignore_ascii_case(language) || entry_primary.eq_ignore_ascii_case(primary)
    });
    if supported {
        LanguageDecision::Attempt
    } else {
        LanguageDecision::Unsupported { language }
    }
}

/// Fold candidate page outcomes into the file outcome (SPEC-0009-R18).
///
/// A `Failed` page beside a `Transcribed` page is `PartialOcred`. A file whose
/// candidate pages all fail is `Failed`. `NoText` is not a failure and does
/// not make a file partial on its own.
#[must_use]
pub fn fold_page_outcomes(pages: &[OcrPageOutcome]) -> OcrFileOutcome {
    if pages.is_empty()
        || pages
            .iter()
            .all(|page| matches!(page, OcrPageOutcome::TextLayer))
    {
        return OcrFileOutcome::TextOnly;
    }
    let mut transcribed = 0_u32;
    let mut failed = 0_u32;
    let mut other = 0_u32;
    let mut first_failure = None;
    for page in pages {
        match page {
            OcrPageOutcome::Transcribed { .. } => transcribed = transcribed.saturating_add(1),
            OcrPageOutcome::Failed { reason } => {
                if first_failure.is_none() {
                    first_failure = Some(*reason);
                }
                failed = failed.saturating_add(1);
            }
            OcrPageOutcome::TextLayer => {}
            OcrPageOutcome::NoText
            | OcrPageOutcome::UnsupportedLanguage { .. }
            | OcrPageOutcome::ImageOnly => other = other.saturating_add(1),
        }
    }
    let candidates = transcribed.saturating_add(failed).saturating_add(other);
    if candidates > 0 && failed == candidates {
        let reason = match first_failure {
            Some(reason) => reason,
            None => OcrFailure::Render,
        };
        return OcrFileOutcome::Failed { reason };
    }
    if failed > 0 {
        return OcrFileOutcome::PartialOcred {
            pages: transcribed,
            pages_skipped: failed,
        };
    }
    OcrFileOutcome::Ocred { pages: transcribed }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0009-R18: page failures fold, and NoText never makes a file partial
    // on its own.
    #[test]
    fn partial_page_failures_yield_partial_ocred_and_all_page_failures_fail_the_file() {
        assert_eq!(
            fold_page_outcomes(&[
                OcrPageOutcome::Transcribed { chars: 12 },
                OcrPageOutcome::Failed {
                    reason: OcrFailure::Render
                },
            ]),
            OcrFileOutcome::PartialOcred {
                pages: 1,
                pages_skipped: 1
            }
        );
        assert_eq!(
            fold_page_outcomes(&[
                OcrPageOutcome::Failed {
                    reason: OcrFailure::Decode
                },
                OcrPageOutcome::Failed {
                    reason: OcrFailure::Decode
                },
            ]),
            OcrFileOutcome::Failed {
                reason: OcrFailure::Decode
            }
        );
        assert_eq!(
            fold_page_outcomes(&[OcrPageOutcome::NoText]),
            OcrFileOutcome::Ocred { pages: 0 }
        );
        assert_eq!(
            fold_page_outcomes(&[OcrPageOutcome::NoText, OcrPageOutcome::NoText]),
            OcrFileOutcome::Ocred { pages: 0 }
        );
        assert_eq!(
            fold_page_outcomes(&[
                OcrPageOutcome::Transcribed { chars: 4 },
                OcrPageOutcome::NoText,
            ]),
            OcrFileOutcome::Ocred { pages: 1 }
        );
        assert_eq!(
            fold_page_outcomes(&[
                OcrPageOutcome::Failed {
                    reason: OcrFailure::Render
                },
                OcrPageOutcome::NoText,
            ]),
            OcrFileOutcome::PartialOcred {
                pages: 0,
                pages_skipped: 1
            }
        );
    }

    // SPEC-0009-R13: both outcome enums are typed, exhaustive, and carry no
    // free-text or catch-all variant. Every arm is matched explicitly here, so
    // adding a variant breaks this match instead of silently falling through,
    // and no variant carries a `String` other than a declared language tag.
    #[test]
    fn page_and_file_outcomes_are_typed_and_exhaustive() {
        fn page_label(outcome: &OcrPageOutcome) -> &'static str {
            match outcome {
                OcrPageOutcome::TextLayer => "text_layer",
                OcrPageOutcome::Transcribed { .. } => "transcribed",
                OcrPageOutcome::NoText => "no_text",
                OcrPageOutcome::UnsupportedLanguage { .. } => "unsupported_language",
                OcrPageOutcome::ImageOnly => "image_only",
                OcrPageOutcome::Failed { .. } => "failed",
            }
        }
        fn file_label(outcome: OcrFileOutcome) -> &'static str {
            match outcome {
                OcrFileOutcome::TextOnly => "text_only",
                OcrFileOutcome::Ocred { .. } => "ocred",
                OcrFileOutcome::PartialOcred { .. } => "partial_ocred",
                OcrFileOutcome::ImageOnly => "image_only",
                OcrFileOutcome::Unavailable { .. } => "unavailable",
                OcrFileOutcome::Failed { .. } => "failed",
            }
        }
        let pages = [
            OcrPageOutcome::TextLayer,
            OcrPageOutcome::Transcribed { chars: 7 },
            OcrPageOutcome::NoText,
            OcrPageOutcome::UnsupportedLanguage {
                language: "de".into(),
            },
            OcrPageOutcome::ImageOnly,
            OcrPageOutcome::Failed {
                reason: OcrFailure::Decode,
            },
        ];
        assert_eq!(pages.len(), 6);
        for page in &pages {
            assert!(!page_label(page).is_empty());
        }
        let files = [
            OcrFileOutcome::TextOnly,
            OcrFileOutcome::Ocred { pages: 2 },
            OcrFileOutcome::PartialOcred {
                pages: 1,
                pages_skipped: 1,
            },
            OcrFileOutcome::ImageOnly,
            OcrFileOutcome::Unavailable {
                reason: OcrUnavailableReason::PackAbsent,
            },
            OcrFileOutcome::Failed {
                reason: OcrFailure::EngineLoad,
            },
        ];
        assert_eq!(files.len(), 6);
        for file in files {
            assert!(!file_label(file).is_empty());
        }
    }

    // SPEC-0009-R14: `ImageOnly` is the permanent skip and never retried;
    // `Unavailable` is a recoverable state that defers the OCR step without
    // making the file's job a skip or a failure.
    #[test]
    fn image_only_is_a_permanent_skip_and_unavailable_is_not() {
        assert!(OcrFileOutcome::ImageOnly.is_permanent_skip());
        assert!(
            !OcrFileOutcome::Unavailable {
                reason: OcrUnavailableReason::PackAbsent
            }
            .is_permanent_skip()
        );
        for reason in [
            OcrUnavailableReason::PackAbsent,
            OcrUnavailableReason::Disabled,
            OcrUnavailableReason::LanguagePackMissing,
            OcrUnavailableReason::OsApiAbsent,
            OcrUnavailableReason::UnsupportedPlatform,
        ] {
            let outcome = OcrFileOutcome::Unavailable { reason };
            assert!(outcome.defers_only());
            assert_eq!(outcome.transcribed_pages(), 0);
        }
        assert!(OcrFileOutcome::ImageOnly.defers_only());
        assert!(
            !OcrFileOutcome::Failed {
                reason: OcrFailure::EngineRuntime
            }
            .defers_only()
        );
        assert_eq!(OcrFileOutcome::Ocred { pages: 3 }.transcribed_pages(), 3);
    }

    // SPEC-0009-R15: an undeclared language set means "not declared", so the
    // page is attempted and O4 judges the quality instead of every language
    // being marked unsupported.
    #[test]
    fn undeclared_languages_means_attempt_not_unsupported() {
        assert_eq!(
            decide_language(&[], Some("pt-BR")),
            LanguageDecision::Attempt
        );
        assert_eq!(decide_language(&[], Some("ja")), LanguageDecision::Attempt);
        // A declared set accepts the tag or its primary subtag, any casing.
        let declared = vec!["pt".to_string(), "en".to_string()];
        assert_eq!(
            decide_language(&declared, Some("pt-BR")),
            LanguageDecision::Attempt
        );
        assert_eq!(
            decide_language(&declared, Some("EN")),
            LanguageDecision::Attempt
        );
        assert_eq!(
            decide_language(&declared, Some("ja-JP")),
            LanguageDecision::Unsupported { language: "ja-JP" }
        );
    }

    // SPEC-0009-R15: an unknown document language is attempted and stays
    // unknown — this decision reads the recorded language and identifies
    // nothing itself, so no second identifier runs.
    #[test]
    fn unknown_language_is_attempted_and_left_unknown_without_a_second_identifier() {
        let declared = vec!["pt".to_string(), "en".to_string()];
        assert_eq!(decide_language(&declared, None), LanguageDecision::Attempt);
        assert_eq!(
            decide_language(&declared, Some("")),
            LanguageDecision::Attempt
        );
        assert_eq!(
            decide_language(&declared, Some("und")),
            LanguageDecision::Attempt
        );
    }
}
