//! EPUB in spine order (SPEC-0008 §5.2, §7 Q9, Appendix B).
//!
//! The spine is the reading order. The navigation document and the NCX are
//! navigation, not content, so they are excluded; each spine item's headings
//! extend the heading path.

use crate::blocks::Builder;
use crate::formats::html::build_html;
use crate::xml::{Event, Events, attribute, local_name};
use crate::zip_support::{self, malformed};
use seeky_core::{
    CancelToken, DocumentFormat, ExtractError, ExtractInput, ExtractLimits, ExtractedDocument,
    Extractor, ParseStage,
};
use std::collections::HashMap;

/// The EPUB extractor.
pub(crate) struct EpubExtractor;

impl Extractor for EpubExtractor {
    fn format(&self) -> DocumentFormat {
        DocumentFormat::Epub
    }

    fn extract(
        &self,
        input: &ExtractInput<'_>,
        limits: &ExtractLimits,
        cancel: &CancelToken,
    ) -> Result<ExtractedDocument, ExtractError> {
        let mut builder = Builder::new(DocumentFormat::Epub, limits.max_chars);
        builder.set_bytes_read(
            std::fs::metadata(input.path)
                .map(|metadata| metadata.len())
                .unwrap_or(0),
        );
        let mut archive = zip_support::open(input.path, DocumentFormat::Epub, limits)?;
        let container = zip_support::read_entry(
            &mut archive,
            "META-INF/container.xml",
            DocumentFormat::Epub,
            limits,
        )?;
        let package_path = rootfile(&container)
            .ok_or_else(|| malformed(DocumentFormat::Epub, ParseStage::Open))?;
        let package =
            zip_support::read_entry(&mut archive, &package_path, DocumentFormat::Epub, limits)?;
        let base = directory_of(&package_path);
        let (items, spine) = package_document(&package);
        let navigation: Vec<String> = items
            .values()
            .filter(|item| item.is_navigation)
            .map(|item| item.href.clone())
            .collect();

        let mut order: Vec<String> = Vec::new();
        for itemref in spine {
            if let Some(item) = items.get(&itemref) {
                let path = resolve(&base, &item.href);
                if navigation.iter().any(|nav| resolve(&base, nav) == path) {
                    continue;
                }
                order.push(path);
            }
        }
        if order.is_empty() {
            // No usable spine: fall back to the archive's own document order.
            order = zip_support::entry_names(&archive)
                .into_iter()
                .filter(|name| {
                    let lowered = name.to_ascii_lowercase();
                    (lowered.ends_with(".xhtml") || lowered.ends_with(".html"))
                        && !navigation.iter().any(|nav| resolve(&base, nav) == *name)
                })
                .collect();
        }

        for path in order {
            if cancel.is_cancelled() {
                return Err(ExtractError::Cancelled);
            }
            let part = zip_support::read_entry(&mut archive, &path, DocumentFormat::Epub, limits)?;
            let _ = build_html(&mut builder, &part)?;
        }
        crate::registry::finish(builder, limits, cancel)
    }
}

fn rootfile(container: &str) -> Option<String> {
    for event in Events::new(container) {
        if let Event::Start { name, attrs, .. } = event
            && local_name(name) == "rootfile"
            && let Some(path) = attribute(attrs, "full-path")
        {
            return Some(path.to_string());
        }
    }
    None
}

#[derive(Clone, Debug, Default)]
struct ManifestItem {
    href: String,
    is_navigation: bool,
}

fn package_document(package: &str) -> (HashMap<String, ManifestItem>, Vec<String>) {
    let mut items: HashMap<String, ManifestItem> = HashMap::new();
    let mut spine: Vec<String> = Vec::new();
    for event in Events::new(package) {
        let Event::Start { name, attrs, .. } = event else {
            continue;
        };
        match local_name(name) {
            "item" => {
                if let (Some(id), Some(href)) = (attribute(attrs, "id"), attribute(attrs, "href")) {
                    let properties = attribute(attrs, "properties").unwrap_or("");
                    let media = attribute(attrs, "media-type").unwrap_or("");
                    items.insert(
                        id.to_string(),
                        ManifestItem {
                            href: href.to_string(),
                            is_navigation: properties
                                .split_whitespace()
                                .any(|value| value == "nav")
                                || media.contains("dtbncx"),
                        },
                    );
                }
            }
            "itemref" => {
                if let Some(idref) = attribute(attrs, "idref") {
                    spine.push(idref.to_string());
                }
            }
            _ => {}
        }
    }
    (items, spine)
}

fn directory_of(path: &str) -> String {
    match path.rsplit_once('/') {
        Some((directory, _)) => directory.to_string(),
        None => String::new(),
    }
}

/// Resolve `href` against a container-internal directory, collapsing `.` and
/// `..` segments.
fn resolve(base: &str, href: &str) -> String {
    let mut segments: Vec<&str> = Vec::new();
    let combined = if href.starts_with('/') {
        href.trim_start_matches('/').to_string()
    } else if base.is_empty() {
        href.to_string()
    } else {
        format!("{base}/{href}")
    };
    for segment in combined.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                let _ = segments.pop();
            }
            other => segments.push(other),
        }
    }
    segments.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0008-R2: the package document yields the spine and the navigation
    // item.
    #[test]
    fn spine_and_navigation_are_read() {
        let package = r#"<package><manifest>
            <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
            <item id="toc" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
            <item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/>
            </manifest><spine><itemref idref="c1"/></spine></package>"#;
        let (items, spine) = package_document(package);
        assert_eq!(spine, vec!["c1"]);
        assert!(items.get("nav").is_some_and(|item| item.is_navigation));
        assert!(items.get("toc").is_some_and(|item| item.is_navigation));
        assert!(!items.get("c1").is_some_and(|item| item.is_navigation));
    }

    #[test]
    fn container_rootfile_is_found() {
        let container = r#"<container><rootfiles><rootfile full-path="OEBPS/content.opf"/></rootfiles></container>"#;
        assert_eq!(rootfile(container).as_deref(), Some("OEBPS/content.opf"));
    }

    #[test]
    fn hrefs_resolve_against_the_package_directory() {
        assert_eq!(resolve("OEBPS", "c1.xhtml"), "OEBPS/c1.xhtml");
        assert_eq!(resolve("OEBPS/text", "../c1.xhtml"), "OEBPS/c1.xhtml");
        assert_eq!(resolve("", "./c1.xhtml"), "c1.xhtml");
    }
}
