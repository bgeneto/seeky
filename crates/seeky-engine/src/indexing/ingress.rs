//! The change-ingress gate (SPEC-0007-R40, §5.2).
//!
//! A change is *accepted* only when the path's extension is a supported
//! extraction input and its file class is enabled: `Document` always, and
//! `Code` only while `index.code_indexing` is on (ADR-0024). A rejected change
//! creates no job, no file row, and no filename entry.
//!
//! SPEC-0008 owns the versioned extension list (Appendix A); until it is
//! accepted, this module uses the as-built extraction set plus ADR-0024's
//! source-code classes, and WP-3.4 replaces the table without touching its
//! callers.

/// The two file classes of ADR-0024.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileClass {
    /// Documents and data formats: indexed by default.
    Document,
    /// Programming, scripting, shell, and query-language source: opt-in.
    Code,
}

/// Source-code extensions of ADR-0024 that the as-built extractor can read.
const CODE_EXTENSIONS: &[&str] = &[
    "c", "h", "cpp", "hpp", "cs", "java", "go", "rs", "py", "js", "jsx", "ts", "tsx", "rb", "php",
    "sh", "ps1", "sql",
];

/// The class of one lowercase extension, or `None` when it is not accepted at
/// all (SPEC-0007-R40).
#[must_use]
pub fn class_of_ext(ext: &str) -> Option<FileClass> {
    if !seeky_extract::supported_ext(ext) {
        return None;
    }
    if CODE_EXTENSIONS.contains(&ext) {
        Some(FileClass::Code)
    } else {
        Some(FileClass::Document)
    }
}

/// The class of one root-relative path.
#[must_use]
pub fn class_of_rel_path(rel_path: &str) -> Option<FileClass> {
    let name = rel_path.rsplit('/').next().unwrap_or(rel_path);
    let ext = name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    if ext.is_empty() {
        return None;
    }
    class_of_ext(&ext)
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0007-R40: documents are accepted, everything else is not.
    #[test]
    fn document_change_is_accepted_with_code_indexing_off() {
        assert_eq!(
            class_of_rel_path("notes/renewal.txt"),
            Some(FileClass::Document)
        );
        assert_eq!(class_of_rel_path("budget.MD"), Some(FileClass::Document));
        assert_eq!(
            class_of_rel_path("data/report.csv"),
            Some(FileClass::Document)
        );
        assert_eq!(
            class_of_rel_path("archive/scan.pdf"),
            Some(FileClass::Document)
        );
        assert_eq!(class_of_rel_path("image.png"), None);
        assert_eq!(class_of_rel_path("no-extension"), None);
        assert_eq!(class_of_rel_path("script.exe"), None);
    }

    // SPEC-0007-R40: a source file is classified `Code`, so the caller can gate
    // it on `index.code_indexing`.
    #[test]
    fn code_file_change_is_classified_code() {
        assert_eq!(class_of_rel_path("src/main.rs"), Some(FileClass::Code));
        assert_eq!(
            class_of_rel_path("scripts/deploy.PS1"),
            Some(FileClass::Code)
        );
        assert_eq!(
            class_of_rel_path("queries/report.sql"),
            Some(FileClass::Code)
        );
        assert_eq!(class_of_rel_path("README.md"), Some(FileClass::Document));
    }
}
