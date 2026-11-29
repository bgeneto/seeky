//! File walking and preparation shared by the scheduler and the lanes.
//!
//! The pipeline's decisions live in [`crate::indexing`]; this module only knows
//! how to walk a root, decide whether a path is worth opening, and turn one file
//! into a title, a size, a signature, and its chunks (SPEC-0007 §5.3).

use crate::Result;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;

/// One file prepared for the fast lane's commit.
#[derive(Clone, Debug)]
pub struct PreparedFile {
    /// Absolute path.
    pub path: PathBuf,
    /// Display title (the file stem).
    pub title: String,
    /// Lowercase extension without a dot.
    pub ext: String,
    /// Size in bytes.
    pub size: i64,
    /// Modified time in whole seconds.
    pub modified: i64,
    /// Modified time in UTC nanoseconds.
    pub modified_ns: i64,
    /// OS file identity, when the platform exposes one (SPEC-0007-R28).
    pub file_key: Option<String>,
    /// Extracted document text.
    pub content: String,
    /// Chunks as `(text, start, end)`.
    pub chunks: Vec<(String, usize, usize)>,
}

const MAX_FILE_BYTES: u64 = 25 * 1024 * 1024;

/// Every supported file under `root_path`, in walk order.
pub fn scan_root(root_path: &Path) -> Vec<PathBuf> {
    let span = tracing::info_span!("index.scan", files = tracing::field::Empty);
    let _entered = span.enter();
    let mut files = Vec::new();
    for entry in WalkDir::new(root_path)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| entry.depth() == 0 || !is_ignored(entry.path()))
    {
        let Ok(entry) = entry else {
            continue;
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        if is_supported_file(path) {
            files.push(path.to_path_buf());
        }
    }
    span.record("files", files.len());
    files
}

/// Stat, extract, and chunk one file for the fast lane.
///
/// A file that is too large, unreadable, or empty is a typed skip, never a
/// panic (SPEC-0007-R36).
pub fn prepare_file(
    path: &Path,
    pdfium: &Path,
    metadata: &std::fs::Metadata,
) -> Result<PreparedFile> {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if metadata.len() > MAX_FILE_BYTES {
        return Err(crate::EngineError::InvalidInput(
            "file exceeds 25 MB limit".into(),
        ));
    }
    let text = {
        let _span = tracing::info_span!("index.extract", extension = %extension).entered();
        seeky_extract::extract(path, pdfium)?
    };
    let text = text.trim().to_string();
    if text.chars().count() < 20 {
        return Err(crate::EngineError::InvalidInput(
            "extracted text too short".into(),
        ));
    }
    let chunks = {
        let _span = tracing::info_span!("index.chunk", characters = text.chars().count()).entered();
        seeky_extract::chunk_text(&text)
    };
    if chunks.is_empty() {
        return Err(crate::EngineError::InvalidInput(
            "no chunks produced".into(),
        ));
    }
    let duration = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok());
    let modified = duration.map(|value| value.as_secs() as i64).unwrap_or(0);
    let modified_ns = duration
        .map(|value| value.as_nanos().min(i64::MAX as u128) as i64)
        .unwrap_or(0);
    let title = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("Untitled")
        .to_string();
    let ext = extension;
    let file_key =
        crate::indexing::FileKey::of_metadata(metadata).map(crate::indexing::FileKey::to_hex);
    Ok(PreparedFile {
        path: path.to_path_buf(),
        title,
        ext,
        size: metadata.len() as i64,
        modified,
        modified_ns,
        file_key,
        content: text,
        chunks,
    })
}

/// Whether the extractor can read one path's format.
pub fn is_supported_file(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    seeky_extract::supported_ext(&ext)
}

/// Directory names the walker never descends into.
pub fn is_ignored(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        name.as_str(),
        ".git"
            | ".hg"
            | ".svn"
            | ".idea"
            | ".vscode"
            | "node_modules"
            | "target"
            | "__pycache__"
            | ".venv"
            | "venv"
            | ".tox"
            | ".next"
            | ".nuxt"
            | "$recycle.bin"
            | "system volume information"
    ) || name.starts_with(".cache")
}

/// Whether an absolute path lives under an ignored directory of its root.
pub fn is_ignored_under(root: &Path, path: &Path) -> bool {
    let relative = path.strip_prefix(root).unwrap_or(path);
    relative
        .components()
        .any(|component| is_ignored(Path::new(component.as_os_str())))
}

/// One absolute path as a root-relative path with `/` separators
/// (SPEC-0002 §9.5.5).
#[must_use]
pub fn relative_rel_path(root: &Path, path: &Path) -> seeky_core::RelPath {
    let relative = path.strip_prefix(root).unwrap_or(path);
    seeky_core::RelPath(
        relative
            .components()
            .map(|component| component.as_os_str().to_string_lossy().to_string())
            .collect::<Vec<_>>()
            .join("/"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_paths_use_forward_slashes() {
        let root = Path::new("C:/docs");
        let path = Path::new("C:/docs/notes/renewal.txt");
        assert_eq!(relative_rel_path(root, path).as_str(), "notes/renewal.txt");
        // A path outside the root keeps its absolute form rather than panicking.
        assert!(
            !relative_rel_path(root, Path::new("D:/other/a.txt"))
                .as_str()
                .is_empty()
        );
    }

    #[test]
    fn ignored_directories_are_pruned() {
        let root = Path::new("C:/docs");
        assert!(is_ignored_under(
            root,
            Path::new("C:/docs/node_modules/a.txt")
        ));
        assert!(!is_ignored_under(root, Path::new("C:/docs/notes/a.txt")));
    }

    #[test]
    fn supported_files_follow_the_extractor() {
        assert!(is_supported_file(Path::new("a.txt")));
        assert!(is_supported_file(Path::new("a.PDF")));
        assert!(!is_supported_file(Path::new("a.exe")));
    }
}
