//! The change-ingress gate (SPEC-0007-R40, §5.2).
//!
//! A change is *accepted* only when the path's extension is a supported
//! extraction input and its file class is enabled: `Document` always, and
//! `Code` only while `index.code_indexing` is on (ADR-0024). A rejected change
//! creates no job, no file row, and no filename entry.
//!
//! The extension and class table is SPEC-0008 Appendix A, held once in
//! `seeky_core::SUPPORTED_EXTENSIONS`; this module never keeps a second list
//! (SPEC-0008-R6, §6.3). WP-3.4's engine wiring removed the as-built duplicate.

/// The three file classes of ADR-0024 and ADR-0079.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileClass {
    /// Documents and data formats: indexed by default.
    Document,
    /// Programming, scripting, shell, and query-language source: opt-in.
    Code,
    /// Standalone raster images: opt-in OCR (ADR-0079).
    Image,
}

/// The class of one lowercase extension, or `None` when it is not accepted at
/// all (SPEC-0007-R40).
#[must_use]
pub fn class_of_ext(ext: &str) -> Option<FileClass> {
    seeky_core::classify_extension(ext).map(|(_format, class)| match class {
        seeky_core::FileClass::Document => FileClass::Document,
        seeky_core::FileClass::Code => FileClass::Code,
        seeky_core::FileClass::Image => FileClass::Image,
    })
}

/// The class of one root-relative path.
///
/// Rejects any path containing an excluded segment (ADR-0079, SPEC-0007-R61)
/// before consulting Appendix A, so dotfiles, `.env` variants, encrypted/vault
/// files, lockfiles, temp files, and excluded folders are never accepted even
/// when their final extension is supported.
#[must_use]
pub fn class_of_rel_path(rel_path: &str) -> Option<FileClass> {
    if rel_path.split('/').any(crate::indexer::is_ignored_name) {
        return None;
    }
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

/// Whether the file at this path gets no vector (SPEC-0008-R39).
#[must_use]
pub(crate) fn is_data_path(rel_path: &str) -> bool {
    let name = rel_path.rsplit('/').next().unwrap_or(rel_path);
    name.rsplit_once('.')
        .is_some_and(|(_, extension)| seeky_core::is_data_extension(extension))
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
        assert_eq!(class_of_rel_path("image.png"), Some(FileClass::Image));
        assert_eq!(class_of_rel_path("photo.avif"), None);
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

    // SPEC-0007-R61 (ADR-0079): defense-in-depth ingress rejects ignored
    // segments, dotfiles (including dot-only names like `.json`), `.env`
    // variants, compound encrypted files, lockfiles, Office temp files, and
    // excluded folders even when the final extension is supported.
    #[test]
    fn ingress_rejects_ignored_segments_and_dot_only_names() {
        for rel in [
            ".json",
            ".txt",
            ".yaml",
            ".env",
            ".env.example",
            ".env.age",
            ".env.json",
            "dev.env",
            "prod.env",
            "prod.env.json",
            "staging.env.yaml",
            "secrets.sops.yaml",
            "db.vault.yml",
            "notes.age.txt",
            "payload.enc.json",
            ".github/workflows/ci.yml",
            ".vscode/settings.json",
            ".codex/instructions.md",
            ".clinerules/rules.md",
            ".pytest_cache/README.md",
            "dist/bundle.js",
            "build/output.txt",
            "vendor/lib.rs",
            "docs/~$Report.docx",
            "package-lock.json",
            "pnpm-lock.yaml",
            "assets/app.min.js",
            "images/disk.vhd",
        ] {
            assert_eq!(
                class_of_rel_path(rel),
                None,
                "ingress must reject excluded path: {rel}"
            );
        }
        assert_eq!(class_of_rel_path("rtl/alu.vhdl"), Some(FileClass::Code));
        assert_eq!(
            class_of_rel_path("docs/report.pdf"),
            Some(FileClass::Document)
        );
    }
}
