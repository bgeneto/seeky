//! The ADR-0022 licence gate for assets and compiled-in dependencies
//! (SPEC-0013-R25, R26).
//!
//! One implementation answers the question ADR-0022 asks — may this be shipped?
//! — for both halves of a third-party notices document:
//!
//! * an **asset** carries its own classification in the signed manifest
//!   (`LicenseStatus`), so the gate checks that the declaration is truthful
//!   against the SPDX identifier and refuses anything forbidden;
//! * a **dependency** carries only a licence expression (for example from
//!   `cargo metadata`), so the gate classifies the expression.
//!
//! A `review_required` licence passes only through [`LicenseGate::allow_review_required`],
//! the same explicit flag SPEC-0005's `SessionConfig.allow_review_required_license`
//! and the publisher's `--allow-review-required` use. A forbidden licence never
//! passes, whatever the flag says.
//!
//! Nothing here renders a filesystem path: a refusal names an SPDX identifier
//! and, at the caller, an asset ID or crate name.

use seeky_core::{AssetEntry, LicenseStatus};
use thiserror::Error;

/// SPDX identifiers ADR-0022 allows in a shipped artifact.
///
/// `deny.toml`'s `[licenses] allow` list is the same set; a change to either
/// belongs in one commit (ADR-0022).
pub const ALLOWED_SPDX: &[&str] = &[
    "MIT",
    "Apache-2.0",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "ISC",
    "Zlib",
    "Unicode-3.0",
    "MPL-2.0",
    "CC0-1.0",
    "CC-BY-4.0",
];

/// Permissive identifiers the maintainer approved as per-crate exceptions in
/// `deny.toml`, plus the reviewed LLVM exception form (ADR-0022).
///
/// This is not a general allow list: a new `deny.toml` exception adds its
/// identifier here in the same change, and any other unlisted permissive
/// identifier stays `review_required` so it can never pass silently.
pub const REVIEWED_LICENCE_EXCEPTIONS: &[&str] = &[
    "BSL-1.0",
    "bzip2-1.0.6",
    "Apache-2.0 WITH LLVM-exception",
    "LLVM-exception",
];

/// Identifier families ADR-0022 forbids in shipped artifacts.
pub const FORBIDDEN_LICENCE_PREFIXES: &[&str] = &[
    "GPL",
    "AGPL",
    "LGPL",
    "CC-BY-NC",
    "CC-BY-ND",
    "CC-BY-SA",
    "SSPL",
    "BUSL",
    "JSON",
    "COMMONS-CLAUSE",
    "RESEARCH-ONLY",
];

/// Identifier families that need the explicit review flag (ADR-0022's
/// "review required" row: model use policies and non-commercial training).
pub const REVIEW_REQUIRED_LICENCE_PREFIXES: &[&str] =
    &["OPENRAIL", "GEMMA", "LLAMA", "PROPRIETARY", "COMMERCIAL"];

/// What ADR-0022 says about one licence or licence expression.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum LicenseVerdict {
    /// Permissive and listed (or a reviewed exception).
    Allowed,
    /// Needs the explicit review flag before it may ship.
    ReviewRequired,
    /// Forbidden in a shipped artifact; no flag overrides it.
    Forbidden,
}

impl LicenseVerdict {
    /// Stable label used by diagnostics.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Allowed => "allowed",
            Self::ReviewRequired => "review_required",
            Self::Forbidden => "forbidden",
        }
    }
}

/// Why the gate refused an asset or a dependency (SPEC-0013-R25).
#[derive(Clone, Debug, Eq, PartialEq, Error)]
pub enum LicenseRefusal {
    /// The SPDX identifier, licence file, or notice file is absent.
    #[error("the licence metadata is missing an SPDX identifier, licence file, or notice file")]
    MissingMetadata,
    /// The licence is forbidden in a shipped artifact.
    #[error("licence `{spdx}` is forbidden in shipped artifacts by ADR-0022")]
    ForbiddenSpdx {
        /// The refused SPDX identifier or expression.
        spdx: String,
    },
    /// The licence is not on ADR-0022's allowed list.
    #[error("licence `{spdx}` is not allowed by ADR-0022")]
    NotAllowed {
        /// The refused SPDX identifier or expression.
        spdx: String,
    },
    /// A review-required licence was refused without the explicit flag.
    #[error("licence `{spdx}` needs the explicit review-required licence flag")]
    ReviewRequired {
        /// The refused SPDX identifier or expression.
        spdx: String,
    },
}

/// The ADR-0022 gate, with the explicit review flag (SPEC-0013-R25).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LicenseGate {
    /// Whether a `review_required` licence may pass (never a forbidden one).
    pub allow_review_required: bool,
}

impl LicenseGate {
    /// A gate that refuses every `review_required` licence.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            allow_review_required: false,
        }
    }

    /// A gate with the review flag set explicitly.
    #[must_use]
    pub const fn allowing_review_required() -> Self {
        Self {
            allow_review_required: true,
        }
    }

    /// Check one manifest asset (SPEC-0013-R25).
    ///
    /// The returned status is the classification the notices document records.
    ///
    /// # Errors
    ///
    /// [`LicenseRefusal::MissingMetadata`] for an empty SPDX identifier,
    /// licence file, or notice file; [`LicenseRefusal::ForbiddenSpdx`] for a
    /// forbidden family; [`LicenseRefusal::NotAllowed`] when the manifest
    /// declares `allowed` but the identifier is not; and
    /// [`LicenseRefusal::ReviewRequired`] for a `review_required` asset without
    /// the explicit flag.
    pub fn check_asset(&self, asset: &AssetEntry) -> Result<LicenseStatus, LicenseRefusal> {
        let license = &asset.license;
        if license.spdx.trim().is_empty()
            || license.license_file.trim().is_empty()
            || license.notice_file.trim().is_empty()
        {
            return Err(LicenseRefusal::MissingMetadata);
        }
        let spdx = license.spdx.trim().to_owned();
        let verdict = classify_expression(&spdx);
        match verdict {
            LicenseVerdict::Forbidden => Err(LicenseRefusal::ForbiddenSpdx { spdx }),
            LicenseVerdict::Allowed => match license.status {
                LicenseStatus::Allowed => Ok(LicenseStatus::Allowed),
                LicenseStatus::ReviewRequired if self.allow_review_required => {
                    Ok(LicenseStatus::ReviewRequired)
                }
                LicenseStatus::ReviewRequired => Err(LicenseRefusal::ReviewRequired { spdx }),
            },
            LicenseVerdict::ReviewRequired => match license.status {
                // A manifest may not certify an unlisted licence as allowed.
                LicenseStatus::Allowed => Err(LicenseRefusal::NotAllowed { spdx }),
                LicenseStatus::ReviewRequired if self.allow_review_required => {
                    Ok(LicenseStatus::ReviewRequired)
                }
                LicenseStatus::ReviewRequired => Err(LicenseRefusal::ReviewRequired { spdx }),
            },
        }
    }

    /// Check one compiled-in dependency's licence expression (SPEC-0013-R26).
    ///
    /// # Errors
    ///
    /// [`LicenseRefusal::MissingMetadata`] when no licence is recorded,
    /// [`LicenseRefusal::ForbiddenSpdx`] for a forbidden family, and
    /// [`LicenseRefusal::ReviewRequired`] without the explicit flag.
    pub fn check_dependency(&self, spdx: Option<&str>) -> Result<LicenseStatus, LicenseRefusal> {
        let Some(spdx) = spdx.map(str::trim).filter(|text| !text.is_empty()) else {
            return Err(LicenseRefusal::MissingMetadata);
        };
        match classify_expression(spdx) {
            LicenseVerdict::Allowed => Ok(LicenseStatus::Allowed),
            LicenseVerdict::ReviewRequired if self.allow_review_required => {
                Ok(LicenseStatus::ReviewRequired)
            }
            LicenseVerdict::ReviewRequired => Err(LicenseRefusal::ReviewRequired {
                spdx: spdx.to_owned(),
            }),
            LicenseVerdict::Forbidden => Err(LicenseRefusal::ForbiddenSpdx {
                spdx: spdx.to_owned(),
            }),
        }
    }
}

/// Classify an SPDX licence expression under ADR-0022.
///
/// The expression is parsed with SPDX operator precedence: `AND` binds tighter
/// than `OR`, parentheses group, cargo's legacy `A/B` means `A OR B`, and
/// `A WITH exception` keeps A's classification (an exception cannot rescue a
/// forbidden base identifier). A malformed expression, a trailing token, or an
/// empty, `NOASSERTION`, `NONE`, or `UNKNOWN` expression is forbidden, because
/// ADR-0022 forbids an unclear or missing licence.
#[must_use]
pub fn classify_expression(expression: &str) -> LicenseVerdict {
    let tokens = tokenise(expression);
    if tokens.is_empty() {
        return LicenseVerdict::Forbidden;
    }
    let mut parser = Parser {
        tokens: &tokens,
        index: 0,
    };
    let verdict = parser.or_expression();
    if parser.index == tokens.len() {
        verdict
    } else {
        // Trailing or unbalanced tokens are not a licence this gate understands.
        LicenseVerdict::Forbidden
    }
}

/// One lexical token of an SPDX expression.
enum Token {
    /// An identifier (a licence, exception, or keyword).
    Name(String),
    /// `(`.
    Open,
    /// `)`.
    Close,
}

/// Split an expression into tokens, expanding `(`, `)`, and cargo's legacy `/`.
fn tokenise(expression: &str) -> Vec<Token> {
    let normalised = expression
        .replace('(', " ( ")
        .replace(')', " ) ")
        .replace('/', " OR ");
    normalised
        .split_whitespace()
        .map(|word| match word {
            "(" => Token::Open,
            ")" => Token::Close,
            other => Token::Name(other.to_owned()),
        })
        .collect()
}

/// A recursive-descent parser over the token list.
struct Parser<'a> {
    tokens: &'a [Token],
    index: usize,
}

impl Parser<'_> {
    fn is_keyword(&self, keyword: &str) -> bool {
        matches!(
            self.tokens.get(self.index),
            Some(Token::Name(name)) if name.eq_ignore_ascii_case(keyword)
        )
    }

    /// `or_expression := and_expression (OR and_expression)*`
    fn or_expression(&mut self) -> LicenseVerdict {
        let mut verdict = self.and_expression();
        while self.is_keyword("OR") {
            self.index += 1;
            let right = self.and_expression();
            // `Allowed < ReviewRequired < Forbidden`, so `min` is the better
            // alternative: one acceptable branch satisfies a disjunction.
            verdict = verdict.min(right);
        }
        verdict
    }

    /// `and_expression := primary (AND primary)*`
    fn and_expression(&mut self) -> LicenseVerdict {
        let mut verdict = self.primary();
        while self.is_keyword("AND") {
            self.index += 1;
            let right = self.primary();
            // Every branch of a conjunction must be acceptable.
            verdict = verdict.max(right);
        }
        verdict
    }

    /// `primary := '(' or_expression ')' | NAME (WITH NAME)?`
    fn primary(&mut self) -> LicenseVerdict {
        match self.tokens.get(self.index) {
            Some(Token::Open) => {
                self.index += 1;
                let inner = self.or_expression();
                if matches!(self.tokens.get(self.index), Some(Token::Close)) {
                    self.index += 1;
                    inner
                } else {
                    LicenseVerdict::Forbidden
                }
            }
            Some(Token::Name(name)) => {
                let verdict = classify_term(name);
                self.index += 1;
                if self.is_keyword("WITH") {
                    self.index += 1;
                    // The exception is part of the same grant; the base
                    // identifier already decided the classification.
                    if matches!(self.tokens.get(self.index), Some(Token::Name(_))) {
                        self.index += 1;
                    } else {
                        return LicenseVerdict::Forbidden;
                    }
                }
                verdict
            }
            _ => LicenseVerdict::Forbidden,
        }
    }
}

/// Classify one licence identifier (never an operator or a parenthesised
/// expression).
fn classify_term(identifier: &str) -> LicenseVerdict {
    let text = identifier.trim();
    if text.is_empty() {
        return LicenseVerdict::Forbidden;
    }
    let upper = text.to_ascii_uppercase();
    if matches!(
        upper.as_str(),
        "NOASSERTION" | "NONE" | "UNKNOWN" | "AND" | "OR" | "WITH"
    ) {
        return LicenseVerdict::Forbidden;
    }
    if REVIEWED_LICENCE_EXCEPTIONS
        .iter()
        .any(|candidate| candidate.eq_ignore_ascii_case(text))
        || ALLOWED_SPDX
            .iter()
            .any(|candidate| candidate.eq_ignore_ascii_case(text))
    {
        return LicenseVerdict::Allowed;
    }
    if FORBIDDEN_LICENCE_PREFIXES
        .iter()
        .any(|prefix| upper.starts_with(prefix))
    {
        return LicenseVerdict::Forbidden;
    }
    if REVIEW_REQUIRED_LICENCE_PREFIXES
        .iter()
        .any(|prefix| upper.starts_with(prefix))
    {
        return LicenseVerdict::ReviewRequired;
    }
    // An unlisted identifier is not forbidden, but it must never pass silently.
    LicenseVerdict::ReviewRequired
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{asset, license};
    use seeky_core::{AssetClass, FileRole, PlatformArch, PlatformOs};

    fn sample_asset() -> AssetEntry {
        asset(
            "embed/example-multilingual/2026.12",
            AssetClass::EmbeddingModel,
            "cpu",
            PlatformOs::Any,
            PlatformArch::Any,
            None,
            vec![crate::fixture::file(
                FileRole::ModelJson,
                "models/example/model.json",
                10,
                0x01,
            )],
        )
    }

    #[test]
    fn adr_0022_allowed_identifiers_classify_as_allowed() {
        for spdx in ALLOWED_SPDX {
            assert_eq!(
                classify_expression(spdx),
                LicenseVerdict::Allowed,
                "{spdx} is allowed"
            );
        }
        for spdx in REVIEWED_LICENCE_EXCEPTIONS {
            assert_eq!(classify_expression(spdx), LicenseVerdict::Allowed, "{spdx}");
        }
        assert_eq!(classify_expression("mit"), LicenseVerdict::Allowed);
    }

    #[test]
    fn disjunction_needs_one_acceptable_alternative() {
        assert_eq!(
            classify_expression("MIT OR Apache-2.0"),
            LicenseVerdict::Allowed
        );
        assert_eq!(
            classify_expression("MIT/Apache-2.0"),
            LicenseVerdict::Allowed
        );
        assert_eq!(
            classify_expression("Apache-2.0 OR GPL-3.0-only"),
            LicenseVerdict::Allowed
        );
        assert_eq!(
            classify_expression("GPL-3.0-only OR AGPL-3.0"),
            LicenseVerdict::Forbidden
        );
        assert_eq!(
            classify_expression("OpenRAIL-M OR MIT"),
            LicenseVerdict::Allowed
        );
    }

    #[test]
    fn conjunction_needs_every_term_acceptable() {
        assert_eq!(
            classify_expression("MIT AND Apache-2.0"),
            LicenseVerdict::Allowed
        );
        assert_eq!(
            classify_expression("MIT AND GPL-3.0-only"),
            LicenseVerdict::Forbidden
        );
        assert_eq!(
            classify_expression("MIT AND OpenRAIL-M"),
            LicenseVerdict::ReviewRequired
        );
    }

    #[test]
    fn grouped_expressions_follow_operator_precedence() {
        // `cargo metadata` reports `encoding_rs` exactly like this.
        assert_eq!(
            classify_expression("(Apache-2.0 OR MIT) AND BSD-3-Clause"),
            LicenseVerdict::Allowed
        );
        assert_eq!(
            classify_expression("MIT AND (Apache-2.0 OR GPL-3.0-only)"),
            LicenseVerdict::Allowed,
            "an OR inside an AND may pick the acceptable branch"
        );
        assert_eq!(
            classify_expression("(GPL-3.0-only OR AGPL-3.0) AND MIT"),
            LicenseVerdict::Forbidden
        );
        assert_eq!(
            classify_expression("(OpenRAIL-M OR Apache-2.0)"),
            LicenseVerdict::Allowed
        );
        assert_eq!(
            classify_expression("MIT AND OpenRAIL-M"),
            LicenseVerdict::ReviewRequired
        );
        // Malformed expressions never pass.
        assert_eq!(
            classify_expression("(MIT OR Apache-2.0"),
            LicenseVerdict::Forbidden
        );
        assert_eq!(
            classify_expression("MIT Apache-2.0"),
            LicenseVerdict::Forbidden
        );
        assert_eq!(classify_expression("MIT AND"), LicenseVerdict::Forbidden);
        assert_eq!(classify_expression("AND"), LicenseVerdict::Forbidden);
        assert_eq!(classify_expression("MIT WITH"), LicenseVerdict::Forbidden);
    }

    #[test]
    fn forbidden_families_are_refused_and_unknown_ones_need_review() {
        for spdx in [
            "GPL-3.0-only",
            "AGPL-3.0-or-later",
            "LGPL-2.1-only",
            "CC-BY-NC-4.0",
            "CC-BY-ND-4.0",
            "CC-BY-SA-4.0",
            "SSPL-1.0",
            "BUSL-1.1",
        ] {
            assert_eq!(
                classify_expression(spdx),
                LicenseVerdict::Forbidden,
                "{spdx} is forbidden"
            );
        }
        assert_eq!(classify_expression(""), LicenseVerdict::Forbidden);
        assert_eq!(
            classify_expression("NOASSERTION"),
            LicenseVerdict::Forbidden
        );
        assert_eq!(classify_expression("UNKNOWN"), LicenseVerdict::Forbidden);
        assert_eq!(
            classify_expression("OpenRAIL-M"),
            LicenseVerdict::ReviewRequired
        );
        assert_eq!(
            classify_expression("LicenseRef-seeky-internal"),
            LicenseVerdict::ReviewRequired
        );
        assert_eq!(
            classify_expression("Some-New-Permissive-1.0"),
            LicenseVerdict::ReviewRequired
        );
    }

    // SPEC-0013-R25: a forbidden SPDX identifier is refused even with the flag.
    #[test]
    fn forbidden_spdx_is_refused() {
        let mut entry = sample_asset();
        entry.license = license("GPL-3.0-only");
        let error = LicenseGate::new()
            .check_asset(&entry)
            .expect_err("GPL is forbidden");
        assert_eq!(
            error,
            LicenseRefusal::ForbiddenSpdx {
                spdx: "GPL-3.0-only".to_owned()
            }
        );
        assert!(
            LicenseGate::allowing_review_required()
                .check_asset(&entry)
                .is_err(),
            "the review flag never permits a forbidden licence"
        );

        // A dependency is refused the same way.
        assert_eq!(
            LicenseGate::allowing_review_required()
                .check_dependency(Some("AGPL-3.0-only"))
                .expect_err("AGPL is forbidden"),
            LicenseRefusal::ForbiddenSpdx {
                spdx: "AGPL-3.0-only".to_owned()
            }
        );
        assert_eq!(
            LicenseGate::new()
                .check_dependency(None)
                .expect_err("no licence"),
            LicenseRefusal::MissingMetadata
        );
    }

    // SPEC-0013-R25: missing licence or notice metadata is refused.
    #[test]
    fn asset_without_licence_or_notice_is_refused() {
        let mut entry = sample_asset();
        entry.license.spdx.clear();
        assert_eq!(
            LicenseGate::allowing_review_required()
                .check_asset(&entry)
                .expect_err("no SPDX"),
            LicenseRefusal::MissingMetadata
        );

        let mut entry = sample_asset();
        entry.license.license_file.clear();
        assert_eq!(
            LicenseGate::new()
                .check_asset(&entry)
                .expect_err("no licence file"),
            LicenseRefusal::MissingMetadata
        );

        let mut entry = sample_asset();
        entry.license.notice_file.clear();
        assert_eq!(
            LicenseGate::new()
                .check_asset(&entry)
                .expect_err("no notice file"),
            LicenseRefusal::MissingMetadata
        );

        // An "allowed" declaration cannot certify an unlisted licence.
        let mut entry = sample_asset();
        entry.license = license("Some-New-Permissive-1.0");
        assert_eq!(
            LicenseGate::new()
                .check_asset(&entry)
                .expect_err("unlisted cannot be allowed"),
            LicenseRefusal::NotAllowed {
                spdx: "Some-New-Permissive-1.0".to_owned()
            }
        );
    }

    // SPEC-0013-R25: review_required passes only through the explicit flag.
    #[test]
    fn review_required_asset_needs_explicit_flag() {
        let mut entry = sample_asset();
        entry.license = license("CC-BY-4.0");
        entry.license.status = LicenseStatus::ReviewRequired;

        let error = LicenseGate::new()
            .check_asset(&entry)
            .expect_err("review required needs the flag");
        assert!(matches!(error, LicenseRefusal::ReviewRequired { .. }));
        assert_eq!(
            LicenseGate::allowing_review_required()
                .check_asset(&entry)
                .expect("the flag permits it"),
            LicenseStatus::ReviewRequired
        );

        // A dependency follows the same rule.
        assert_eq!(
            LicenseGate::new()
                .check_dependency(Some("OpenRAIL-M"))
                .expect_err("review required"),
            LicenseRefusal::ReviewRequired {
                spdx: "OpenRAIL-M".to_owned()
            }
        );
        assert_eq!(
            LicenseGate::allowing_review_required()
                .check_dependency(Some("OpenRAIL-M"))
                .expect("the flag permits it"),
            LicenseStatus::ReviewRequired
        );
    }

    #[test]
    fn allowed_asset_and_allowed_dependency_pass_without_the_flag() {
        let entry = sample_asset();
        assert_eq!(
            LicenseGate::new()
                .check_asset(&entry)
                .expect("Apache-2.0 is allowed"),
            LicenseStatus::Allowed
        );
        assert_eq!(
            LicenseGate::new()
                .check_dependency(Some("MIT OR Apache-2.0"))
                .expect("dual licensed"),
            LicenseStatus::Allowed
        );
    }

    #[test]
    fn refusals_never_render_a_path_or_user_data() {
        for refusal in [
            LicenseRefusal::MissingMetadata,
            LicenseRefusal::ForbiddenSpdx {
                spdx: "GPL-3.0-only".to_owned(),
            },
            LicenseRefusal::NotAllowed {
                spdx: "Custom".to_owned(),
            },
            LicenseRefusal::ReviewRequired {
                spdx: "OpenRAIL-M".to_owned(),
            },
        ] {
            let text = refusal.to_string();
            assert!(!text.contains("C:\\"));
            assert!(!text.contains('/'));
            assert!(!text.contains("Users"));
        }
    }
}
