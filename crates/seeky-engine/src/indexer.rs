//! File walking and preparation shared by the scheduler and the lanes.
//!
//! The pipeline's decisions live in [`crate::indexing`]; this module only knows
//! how to walk a root, decide whether a path is worth opening, and turn one file
//! into a title, a size, a signature, and its chunks (SPEC-0007 §5.3).

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;

use crate::exclusions::RootExclusions;
use seeky_core::{
    CancelToken, Coverage, DocumentFormat, ExtractError, ExtractInput, ExtractLimits,
    ExtractionService, JobErrorKind,
};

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
    /// BCP-47 language tag when the extractor or identifier produced one
    /// (SPEC-0008-R14, SPEC-0007-R16).
    pub language: Option<String>,
    /// Hidden deterministic document context (bilingual normalized dates,
    /// ADR-0077, SPEC-0007-R60). `None` for `FileClass::Code`.
    pub doc_context: Option<String>,
    /// Count of replacement characters (`U+FFFD`) emitted during text decoding
    /// (SPEC-0008-R7, ADR-0087, SPEC-0006-R58).
    pub lossy_replacements: u32,
    /// The extraction recipe that produced `content` (ADR-0091,
    /// SPEC-0007-R62); `None` before extraction.
    pub extract_recipe: Option<seeky_core::ExtractRecipe>,
    /// Extracted document text.
    pub content: String,
    /// Chunks as `(text, start, end)`.
    pub chunks: Vec<(String, usize, usize)>,
    /// In-document heading path per chunk, aligned 1-to-1 with `chunks`
    /// (SPEC-0008-R18).
    pub chunk_headings: Vec<Option<String>>,
    /// Optional locator per chunk, aligned 1-to-1 with `chunks` (SPEC-0008, SPEC-0011-R21).
    pub chunk_locators: Vec<Option<seeky_core::Locator>>,
    /// How much of the source this pass covered (ADR-0058).
    pub coverage: Coverage,
}

/// Why one file could not be prepared, typed and free of user text
/// (SPEC-0008-R10, SPEC-0007-R36).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PrepareError {
    /// The extension is not in Appendix A.
    Unsupported,
    /// The file is over the pipeline's own size cap.
    TooLarge,
    /// The extracted text has no alphanumeric character (SPEC-0008-R35).
    TooShort,
    /// The chunker produced nothing. The deployed chunker always keeps text
    /// with an alphanumeric character (ADR-0090), so this is a benchmark
    /// profile's outcome.
    NoChunks,
    /// The extraction seam's typed failure (SPEC-0008 §4.2).
    Extraction(ExtractError),
}

impl PrepareError {
    /// The job outcome a lane records for this failure (SPEC-0008 §5.9).
    #[must_use]
    pub fn job_error_kind(self) -> JobErrorKind {
        match self {
            Self::Unsupported => JobErrorKind::Unsupported,
            Self::TooLarge => JobErrorKind::TooLarge,
            Self::TooShort => JobErrorKind::Empty,
            // A file empty of chunks is empty, not malformed. `Corrupt` stays
            // the extraction `Malformed` mapping.
            Self::NoChunks => JobErrorKind::Empty,
            Self::Extraction(error) => crate::extraction::job_error_kind(error),
        }
    }
}

/// Every supported file under `start`, in walk order. `start` is `root_path` or
/// a folder in it that is not excluded; `exclusions` are those of the root.
pub(crate) fn scan_root(
    root_path: &Path,
    start: &Path,
    exclusions: &RootExclusions,
) -> Vec<PathBuf> {
    let span = tracing::info_span!("index.scan", files = tracing::field::Empty);
    let _entered = span.enter();
    let mut files = Vec::new();
    for entry in WalkDir::new(start)
        .follow_links(false)
        .follow_root_links(false)
        .into_iter()
        .filter_entry(|entry| {
            entry.depth() == 0
                || (!exclusions.excludes_found(
                    relative_rel_path(root_path, entry.path()).as_str(),
                    entry.file_type().is_dir(),
                ) && !entry
                    .metadata()
                    .is_ok_and(|metadata| is_hidden_metadata(&metadata)))
        })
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

/// Stat a path below a registered root without following a symlink or
/// junction in any component from the root down.
pub(crate) fn local_metadata(root: &Path, path: &Path) -> std::io::Result<std::fs::Metadata> {
    use std::io::{Error, ErrorKind};

    let relative = path
        .strip_prefix(root)
        .map_err(|_| Error::from(ErrorKind::NotFound))?;
    let mut current = root.to_path_buf();
    let mut metadata = std::fs::symlink_metadata(&current)?;
    for component in relative.components() {
        if metadata.file_type().is_symlink() {
            return Err(Error::from(ErrorKind::NotFound));
        }
        let std::path::Component::Normal(name) = component else {
            return Err(Error::from(ErrorKind::NotFound));
        };
        current.push(name);
        metadata = std::fs::symlink_metadata(&current)?;
    }
    if metadata.file_type().is_symlink() {
        return Err(Error::from(ErrorKind::NotFound));
    }
    Ok(metadata)
}

/// Whether an error of [`local_metadata`] says that no file is there. Any other
/// error says nothing about the file (SPEC-0007-R36).
pub(crate) fn is_gone(error: &std::io::Error) -> bool {
    use std::io::ErrorKind;
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

/// Stat, extract, and chunk one file for the fast lane.
///
/// Extraction goes through the hardened seam, so one file is bounded by its
/// deadline, its memory cap, and the panic boundary, and every failure is a
/// typed skip rather than a panic (SPEC-0007-R36, SPEC-0008-R10).
///
/// `plan` selects a non-default chunking strategy. `None` is the deployed
/// character window, unchanged; `Some` is a WP-2.10 benchmark profile, which
/// chunks the extraction's blocks and spans (SPEC-0008-R17-R22).
pub fn prepare_file(
    path: &Path,
    metadata: &std::fs::Metadata,
    extraction: &dyn ExtractionService,
    limits: &ExtractLimits,
    cancel: &CancelToken,
    plan: Option<&seeky_extract::ChunkPlan>,
) -> std::result::Result<PreparedFile, PrepareError> {
    if is_ignored(path) {
        return Err(PrepareError::Unsupported);
    }
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let Some((format, class)) = seeky_core::classify_extension(&extension) else {
        return Err(PrepareError::Unsupported);
    };
    // ADR-0058: the per-format cap from SPEC-0008 §4.5 is the only input-size
    // guard. The old global 25 MiB cap lived here and overrode every format.
    if metadata.len() > limits.max_input_bytes {
        return Err(PrepareError::TooLarge);
    }
    let document = {
        let _span = tracing::info_span!("index.extract", extension = %extension).entered();
        let input = ExtractInput {
            path,
            format,
            class,
        };
        extraction
            .extract(&input, limits, cancel)
            .map_err(PrepareError::Extraction)?
    };
    // SPEC-0008-R35, ADR-0090: `Empty` means no alphanumeric text. Any text
    // with one is indexed, however short.
    if !document.text.chars().any(char::is_alphanumeric) {
        return Err(PrepareError::TooShort);
    }
    let (content, chunks, chunk_locators, chunk_headings) = match plan {
        None => {
            // ADR-0069: the deployed default stays the as-built 1,200/200
            // character window until the chunking bake-off and the smoke gate
            // authorize a switch. The structure-aware plan is the benchmark
            // profile selected by `SEEKY_CHUNK_PROFILE`.
            let trimmed_start = document.text.trim_start();
            let leading_bytes = document.text.len() - trimmed_start.len();
            let leading_chars = document.text[..leading_bytes].chars().count();
            let text = trimmed_start.trim_end().to_string();
            let chunks = {
                let _span =
                    tracing::info_span!("index.chunk", characters = text.chars().count()).entered();
                seeky_extract::chunk_text(&text)
            };
            let locators = chunks
                .iter()
                .map(|(_, start, end)| {
                    locator_for_char_span(
                        &document.blocks,
                        leading_chars + *start,
                        leading_chars + *end,
                    )
                })
                .collect();
            // ADR-0075: a code file's declarations are `Heading` blocks. The
            // deployed character window has no structured chunk, so derive the
            // heading path of each chunk from the extracted blocks; document
            // files keep the historical `None` (SPEC-0008-R18).
            let headings = if class == seeky_core::FileClass::Code {
                let starts: Vec<u32> = chunks
                    .iter()
                    .map(|(_, start, _)| u32::try_from(leading_chars + *start).unwrap_or(u32::MAX))
                    .collect();
                seeky_extract::heading_path_texts(&document, &starts)
            } else {
                vec![None; chunks.len()]
            };
            (text, chunks, locators, headings)
        }
        Some(plan) => {
            let planned = {
                let _span =
                    tracing::info_span!("index.chunk", characters = document.text.chars().count())
                        .entered();
                seeky_extract::chunk_with_plan(&document, plan, cancel).0
            };
            let locators: Vec<Option<seeky_core::Locator>> =
                planned.iter().map(|chunk| chunk.locator).collect();
            let headings: Vec<Option<String>> = planned
                .iter()
                .map(|chunk| seeky_extract::heading_path_text(&chunk.heading_path))
                .collect();
            let chunks: Vec<(String, usize, usize)> = planned
                .iter()
                .map(|chunk| {
                    (
                        seeky_extract::chunk_text_of(&document, chunk),
                        usize::try_from(chunk.span.start).unwrap_or(0),
                        usize::try_from(chunk.span.end).unwrap_or(0),
                    )
                })
                .collect();
            (document.text.clone(), chunks, locators, headings)
        }
    };
    if chunks.is_empty() {
        return Err(PrepareError::NoChunks);
    }
    let mut prepared = file_row(path, metadata);
    // The document's language is the extractor's when it produced one;
    // otherwise the native identifier decides (SPEC-0008-R14). It is persisted
    // by the fast-lane commit (SPEC-0007-R16) and never enters the embedding
    // input.
    prepared.language = document
        .language
        .as_ref()
        .filter(|guess| !guess.unknown)
        .map(|guess| guess.tag.clone())
        .or_else(|| {
            use seeky_core::LanguageIdentifier;
            let guess = seeky_extract::HeuristicLanguageIdentifier::new().identify(&document.text);
            (!guess.unknown).then_some(guess.tag)
        });
    prepared.doc_context = if crate::indexing::class_of_rel_path(
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(""),
    ) == Some(crate::indexing::FileClass::Code)
    {
        None
    } else {
        seeky_extract::extract_bilingual_date_context(&content, prepared.language.as_deref())
    };
    prepared.lossy_replacements = document.stats.lossy_replacements;
    // SPEC-0007-R62, ADR-0091: the stamp names the content-detected format.
    prepared.extract_recipe = extraction
        .recipe_versions(document.format, &prepared.ext)
        .map(|versions| seeky_core::ExtractRecipe {
            format: document.format,
            version: versions.without_text,
        });
    prepared.content = content;
    prepared.chunks = chunks;
    prepared.chunk_headings = chunk_headings;
    prepared.chunk_locators = chunk_locators;
    prepared.coverage = document.partial.coverage.clone();
    Ok(prepared)
}

/// The locator of the first block a character span overlaps.
///
/// The as-built character window has no structured chunk to carry a locator,
/// so the legacy path maps its spans back to the extracted blocks.
fn locator_for_char_span(
    blocks: &[seeky_core::Block],
    start: usize,
    end: usize,
) -> Option<seeky_core::Locator> {
    let start_u32 = u32::try_from(start).unwrap_or(u32::MAX);
    let end_u32 = u32::try_from(end).unwrap_or(u32::MAX);
    // Blocks are ordered by span; skip directly to the first block that can
    // overlap `[start_u32, end_u32)`.
    let first = blocks.partition_point(|block| block.span.end <= start_u32);
    blocks[first..]
        .iter()
        .take_while(|block| block.span.start < end_u32)
        .find(|block| block.locator.is_some())
        .and_then(|block| block.locator)
}

/// The file-row fields of one path, with no extracted text or chunks.
///
/// The fast lane commits this row for a file whose extraction is a permanent
/// `Empty` or `ImageOnly` skip, so the path keeps a file row and a filename
/// entry instead of vanishing from the index (SPEC-0008-R8). The caller leaves
/// `content`/`chunks` empty; the job row carries the typed reason.
#[must_use]
pub fn file_row(path: &Path, metadata: &std::fs::Metadata) -> PreparedFile {
    let extension = extension_of(path);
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
    let file_key =
        crate::indexing::FileKey::of_metadata(metadata).map(crate::indexing::FileKey::to_hex);
    PreparedFile {
        path: path.to_path_buf(),
        title,
        ext: extension,
        size: metadata.len() as i64,
        modified,
        modified_ns,
        file_key,
        language: None,
        doc_context: None,
        lossy_replacements: 0,
        extract_recipe: None,
        content: String::new(),
        chunks: Vec::new(),
        chunk_headings: Vec::new(),
        chunk_locators: Vec::new(),
        coverage: Coverage::complete(),
    }
}

/// Whether Appendix A accepts one path's extension.
///
/// The table lives in `seeky-core` (`SUPPORTED_EXTENSIONS`) and is the only
/// extension list in the workspace (SPEC-0008-R6, §6.3); the class gate is the
/// scheduler's (SPEC-0007-R40). Both documents and code files are *scanned*, so
/// enabling `index.code_indexing` can enqueue the source files a previous scan
/// already found.
pub fn is_supported_file(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    seeky_core::classify_extension(&ext).is_some()
}

/// The Appendix A format of one path, or `None` when its extension is not in the
/// table (SPEC-0008-R3, §5.1).
#[must_use]
pub fn format_of(path: &Path) -> Option<DocumentFormat> {
    seeky_core::classify_extension(&extension_of(path)).map(|(format, _class)| format)
}

/// The extension of `path` as the file row stores it: lowercase, without a
/// dot, and empty when there is none.
pub(crate) fn extension_of(path: &Path) -> String {
    path.extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// Single-segment defense-in-depth exclusion predicate (ADR-0079, SPEC-0007-R61).
///
/// Applied strictly to file and directory names **below** a registered root,
/// never to the root itself or ancestors above it. Matching is ASCII
/// case-insensitive.
#[must_use]
pub fn is_ignored_name(name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let lower = name.to_ascii_lowercase();

    // 1. Dot-prefixed files and directories (`.git`, `.github`, `.vscode`,
    // `.codex`, `.clinerules`, `.pytest_cache`, `.env*`, `.gitignore`,
    // `.dockerignore`, `.eslintrc.json`, macOS `._*`, etc.).
    if lower.starts_with('.') {
        return true;
    }

    // 2. `.env`, secret, encrypted, vault, and key files (defense-in-depth,
    // including compound filenames whose final extension is in Appendix A).
    if lower.ends_with(".env")
        || lower.contains(".env.")
        || lower.contains(".sops.")
        || lower.contains(".vault.")
        || lower.contains(".enc.")
        || lower.contains(".encrypted.")
        || lower.contains(".age.")
        || lower.contains(".gpg.")
        || lower.contains(".pgp.")
    {
        return true;
    }

    if matches!(
        lower.as_str(),
        "id_rsa"
            | "id_ed25519"
            | "id_ecdsa"
            | "id_dsa"
            | "credentials.json"
            | "secrets.yaml"
            | "secrets.yml"
            | "secrets.json"
            | "secrets.toml"
    ) || (lower.starts_with("service-account") && lower.ends_with(".json"))
    {
        return true;
    }

    // 3. Office/editor temp, lock, backup, and OS metadata files.
    if lower.starts_with("~$")
        || lower.ends_with('~')
        || (lower.starts_with('#') && lower.ends_with('#') && lower.len() > 1)
    {
        return true;
    }

    if matches!(lower.as_str(), "thumbs.db" | "ehthumbs.db" | "desktop.ini") {
        return true;
    }

    // 4. Machine-generated lockfiles and minified/bundled assets.
    if matches!(
        lower.as_str(),
        "package-lock.json"
            | "pnpm-lock.yaml"
            | "npm-shrinkwrap.json"
            | "packages.lock.json"
            | "composer.lock"
            | "yarn.lock"
            | "cargo.lock"
            | "poetry.lock"
            | "uv.lock"
            | "gemfile.lock"
            | "pipfile.lock"
            | "flake.lock"
            | "bun.lock"
    ) || lower.ends_with(".min.js")
        || lower.ends_with(".min.css")
        || lower.ends_with(".min.html")
        || lower.ends_with(".bundle.js")
        || lower.ends_with(".chunk.js")
    {
        return true;
    }

    // 5. Non-dot dependency, build, output, cache, and OS/NAS folders.
    if matches!(
        lower.as_str(),
        "node_modules"
            | "target"
            | "__pycache__"
            | "venv"
            | "$recycle.bin"
            | "system volume information"
            | "bower_components"
            | "jspm_packages"
            | "site-packages"
            | "htmlcov"
            | "pods"
            | "deriveddata"
            | "zig-out"
            | "storybook-static"
            | "lost+found"
            | "@eadir"
            | "#recycle"
            | "msocache"
            | "perflogs"
            | "recovery"
            | "dist"
            | "build"
            | "out"
            | "coverage"
            | "vendor"
            | "bin"
            | "obj"
    ) || lower.ends_with(".egg-info")
        || lower.starts_with("cmake-build-")
        || lower.starts_with("bazel-")
    {
        return true;
    }

    // 6. Single-extension encrypted/vault/key/cert files, disk images, and
    // temp/backup extensions (defense-in-depth).
    if let Some((_, ext)) = lower.rsplit_once('.')
        && matches!(
            ext,
            // Encrypted & vault files
            "age"
                | "gpg"
                | "pgp"
                | "asc"
                | "enc"
                | "encrypted"
                | "crypt"
                | "crypted"
                | "aes"
                | "sealed"
                | "sops"
                | "vault"
                | "kdbx"
                | "kdb"
                | "1pif"
                | "opvault"
                | "hc"
                | "tc"
                // Keys & certificates
                | "pem"
                | "key"
                | "p12"
                | "pfx"
                | "jks"
                | "keystore"
                | "ppk"
                | "der"
                // Virtual disk images (`.vhd` also retired from Appendix A)
                | "vhd"
                | "vhdx"
                | "vmdk"
                | "vdi"
                | "qcow2"
                | "iso"
                | "img"
                | "dmg"
                // Temp / partial / backup files
                | "swp"
                | "swo"
                | "tmp"
                | "bak"
                | "orig"
                | "part"
                | "crdownload"
                | "download"
        )
    {
        return true;
    }

    false
}

/// File or directory names the indexer excludes by default (ADR-0079,
/// SPEC-0007-R61).
#[must_use]
pub fn is_ignored(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(is_ignored_name)
}

/// Whether filesystem metadata marks an entry as OS-hidden or system
/// (ADR-0079, SPEC-0007-R61).
///
/// - Windows: `FILE_ATTRIBUTE_HIDDEN` (`0x2`) or `FILE_ATTRIBUTE_SYSTEM` (`0x4`).
/// - macOS: `UF_HIDDEN` (`0x8000`) via `st_flags`.
/// - Other Unix: dot-prefixed entries are already covered by [`is_ignored_name`].
#[must_use]
pub fn is_hidden_metadata(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
        const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
        (metadata.file_attributes() & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM)) != 0
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt;
        const UF_HIDDEN: u32 = 0x8000;
        (metadata.st_flags() & UF_HIDDEN) != 0
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = metadata;
        false
    }
}

/// Whether any existing path component strictly **below** `root` carries an OS
/// hidden or system attribute (ADR-0079, SPEC-0007-R61).
///
/// Never inspects `root` itself or ancestors above `root`, and never follows
/// symlinks. Returns `false` if a component has already vanished.
#[must_use]
pub fn is_hidden_under(root: &Path, path: &Path) -> bool {
    let Some(segments) = relative_segments(root, path) else {
        return false;
    };
    let mut current = root.to_path_buf();
    for segment in segments {
        current.push(&segment);
        let Ok(metadata) = std::fs::symlink_metadata(&current) else {
            return false;
        };
        if metadata.file_type().is_symlink() {
            return false;
        }
        if is_hidden_metadata(&metadata) {
            return true;
        }
    }
    false
}

/// Strip a Windows verbatim disk prefix (`//?/C:/...` -> `C:/...`) after
/// normalizing backslashes to forward slashes. UNC and device prefixes are
/// never stripped (ADR-0052).
fn strip_verbatim_disk(normalized: &str) -> &str {
    if let Some(rest) = normalized.strip_prefix("//?/") {
        let bytes = rest.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            return rest;
        }
    }
    normalized
}

/// Extract root-relative path segments when `path` is inside `root`, handling
/// Windows verbatim disk prefixes (`\\?\C:\...` vs `C:\...`), mixed slashes,
/// and case-insensitive root matching on Windows.
pub(crate) fn relative_segments(root: &Path, path: &Path) -> Option<Vec<String>> {
    if let Ok(relative) = path.strip_prefix(root) {
        return Some(
            relative
                .components()
                .map(|component| component.as_os_str().to_string_lossy().to_string())
                .collect(),
        );
    }
    let norm_root = root.to_string_lossy().replace('\\', "/");
    let norm_path = path.to_string_lossy().replace('\\', "/");
    let root_trimmed = strip_verbatim_disk(&norm_root);
    let path_trimmed = strip_verbatim_disk(&norm_path);
    let root_parts: Vec<&str> = root_trimmed
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    let path_parts: Vec<&str> = path_trimmed
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    if root_parts.is_empty() || path_parts.len() < root_parts.len() {
        return None;
    }
    let prefix_matches = root_parts
        .iter()
        .zip(path_parts.iter())
        .all(|(root_seg, path_seg)| {
            if cfg!(windows) {
                root_seg.eq_ignore_ascii_case(path_seg)
                    || root_seg.to_lowercase() == path_seg.to_lowercase()
            } else {
                root_seg == path_seg
            }
        });
    if !prefix_matches {
        return None;
    }
    Some(
        path_parts[root_parts.len()..]
            .iter()
            .map(|part| (*part).to_string())
            .collect(),
    )
}

/// One absolute path as a root-relative path with `/` separators
/// (SPEC-0002 §9.5.5).
#[must_use]
pub fn relative_rel_path(root: &Path, path: &Path) -> seeky_core::RelPath {
    if let Some(segments) = relative_segments(root, path) {
        return seeky_core::RelPath(segments.join("/"));
    }
    seeky_core::RelPath(
        path.components()
            .map(|component| component.as_os_str().to_string_lossy().to_string())
            .collect::<Vec<_>>()
            .join("/"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_ignored_under(root: &Path, path: &Path) -> bool {
        RootExclusions::default().excludes_path(root, path, false)
    }

    // SPEC-0007-R36: only these errors say that no file is there.
    #[test]
    fn a_file_is_gone_with_its_name_or_its_folder() {
        let root = std::env::temp_dir().join(format!("seeky-gone-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        // This file has taken the name of the folder.
        std::fs::write(root.join("folder"), "text").unwrap();
        let look = |name: &str| local_metadata(&root, &root.join(name)).unwrap_err();
        assert!(is_gone(&look("gone.txt")));
        assert!(is_gone(&look("folder/file.txt")));
        // No system takes a name of this length.
        assert!(!is_gone(&look(&"a".repeat(300))));
        std::fs::remove_dir_all(root).unwrap();
    }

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
    fn relative_path_strips_windows_verbatim_disk_prefix_mismatch() {
        // Canonicalized Windows roots carry `\\?\C:\...` while watcher events
        // often deliver plain `C:\...` paths; stripping must still produce a
        // safe root-relative path instead of falling back to an absolute path.
        let verbatim_root = Path::new(r"\\?\C:\Users\example\Work");
        let plain_event = Path::new(r"C:\Users\example\Work\sub\report.pdf");
        let rel = relative_rel_path(verbatim_root, plain_event);
        assert_eq!(rel.as_str(), "sub/report.pdf");
        assert!(rel.is_safe_root_relative());

        // Reverse direction: plain root with verbatim event path.
        let plain_root = Path::new(r"C:\Users\example\Work");
        let verbatim_event = Path::new(r"\\?\C:\Users\example\Work\sub\report.pdf");
        let rel_rev = relative_rel_path(plain_root, verbatim_event);
        assert_eq!(rel_rev.as_str(), "sub/report.pdf");
        assert!(rel_rev.is_safe_root_relative());

        // Sibling directory sharing a string prefix must not match.
        let sibling = Path::new(r"C:\Users\example\Work2\other.pdf");
        assert!(!relative_rel_path(verbatim_root, sibling).is_safe_root_relative());

        // `excludes_path` handles the same verbatim/plain mismatch.
        assert!(is_ignored_under(
            verbatim_root,
            Path::new(r"C:\Users\example\Work\node_modules\a.txt")
        ));
        assert!(!is_ignored_under(
            verbatim_root,
            Path::new(r"C:\Users\example\Work\notes\a.txt")
        ));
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

    // SPEC-0007-R61 (ADR-0079): any dot-prefixed file or directory is ignored.
    #[test]
    fn dotfiles_and_dotfolders_are_ignored() {
        let root = Path::new("C:/work");
        for rel in [
            ".env",
            ".env.example",
            ".env.age",
            ".env.json",
            ".codex",
            ".codex/instructions.md",
            ".gitignore",
            ".dockerignore",
            ".clinerules",
            ".clinerules/rules.md",
            ".github/workflows/ci.yml",
            ".vscode/settings.json",
            ".pytest_cache/README.md",
            ".claude/settings.json",
            ".agents/skills/demo.md",
            ".eslintrc.json",
            ".prettierrc.yaml",
            ".mcp.json",
            "docs/._report.pdf",
            "sub/.hidden_dir/notes.txt",
        ] {
            let full = root.join(rel);
            assert!(
                is_ignored_under(root, &full),
                "expected dot-prefixed path to be ignored: {rel}"
            );
        }
    }

    // SPEC-0007-R61 (ADR-0079): `.env`, secret, encrypted, vault, and key files
    // are excluded, including compound extensions ending in Appendix A types.
    #[test]
    fn env_secret_encrypted_vault_and_key_files_are_ignored() {
        for name in [
            "dev.env",
            "prod.env",
            "PROD.ENV",
            "staging.env.local",
            "prod.env.json",
            "dev.env.yaml",
            "app.env.txt",
            "secrets.age",
            "backup.AGE",
            "archive.gpg",
            "letter.pgp",
            "key.asc",
            "payload.enc",
            "data.encrypted",
            "blob.crypt",
            "blob.crypted",
            "secret.aes",
            "token.sealed",
            "config.sops",
            "secrets.sops.yaml",
            "prod.sops.json",
            "db.vault.yml",
            "vars.vault.json",
            "notes.age.txt",
            "payload.enc.json",
            "backup.gpg.txt",
            "passwords.kdbx",
            "legacy.kdb",
            "vault.1pif",
            "vault.opvault",
            "disk.hc",
            "disk.tc",
            "server.pem",
            "private.key",
            "cert.p12",
            "cert.pfx",
            "store.jks",
            "app.keystore",
            "ssh.ppk",
            "cert.der",
            "id_rsa",
            "id_ed25519",
            "id_ecdsa",
            "id_dsa",
            "credentials.json",
            "secrets.yaml",
            "secrets.yml",
            "secrets.json",
            "secrets.toml",
            "service-account-prod.json",
        ] {
            assert!(
                is_ignored_name(name),
                "expected secret/encrypted/key file to be ignored: {name}"
            );
        }
    }

    // SPEC-0007-R61 (ADR-0079): disk images, Office/editor temp files,
    // lockfiles, and minified/bundled assets are excluded.
    #[test]
    fn disk_images_temp_files_lockfiles_and_minified_assets_are_ignored() {
        for name in [
            "windows.vhd",
            "WINDOWS.VHD",
            "vm.vhdx",
            "disk.vmdk",
            "disk.vdi",
            "disk.qcow2",
            "installer.iso",
            "sdcard.img",
            "app.dmg",
            "~$Report.docx",
            "~$Budget.xlsx",
            "notes.swp",
            "notes.swo",
            "draft.tmp",
            "old.bak",
            "merge.orig",
            "file.part",
            "download.crdownload",
            "file.download",
            "notes.txt~",
            "#autosave.md#",
            "Thumbs.db",
            "ehthumbs.db",
            "desktop.ini",
            "package-lock.json",
            "pnpm-lock.yaml",
            "npm-shrinkwrap.json",
            "packages.lock.json",
            "composer.lock",
            "yarn.lock",
            "Cargo.lock",
            "poetry.lock",
            "uv.lock",
            "Gemfile.lock",
            "Pipfile.lock",
            "flake.lock",
            "bun.lock",
            "app.min.js",
            "styles.min.css",
            "index.min.html",
            "vendor.bundle.js",
            "main.chunk.js",
        ] {
            assert!(
                is_ignored_name(name),
                "expected disk image/temp/lockfile/minified file to be ignored: {name}"
            );
        }
    }

    // SPEC-0007-R61 (ADR-0079): non-dot build, dependency, output, cache, and
    // OS/NAS folders are excluded.
    #[test]
    fn build_dependency_and_os_folders_are_ignored() {
        for folder in [
            "node_modules",
            "target",
            "__pycache__",
            "venv",
            "$RECYCLE.BIN",
            "System Volume Information",
            "bower_components",
            "jspm_packages",
            "site-packages",
            "pkg.egg-info",
            "htmlcov",
            "Pods",
            "DerivedData",
            "cmake-build-debug",
            "bazel-out",
            "zig-out",
            "storybook-static",
            "lost+found",
            "@eaDir",
            "#recycle",
            "MSOCache",
            "PerfLogs",
            "Recovery",
            "dist",
            "build",
            "out",
            "coverage",
            "vendor",
            "bin",
            "obj",
        ] {
            assert!(
                is_ignored_name(folder),
                "expected folder to be ignored: {folder}"
            );
        }
    }

    // SPEC-0007-R61 (ADR-0079): ordinary documents and source files (including
    // `.vhdl` and words containing `env`/`age`/`out` without dot boundaries)
    // remain indexable.
    #[test]
    fn normal_documents_and_source_files_are_not_ignored() {
        for name in [
            "report.pdf",
            "contract.docx",
            "notes.md",
            "budget.xlsx",
            "environment.txt",
            "envelopes.pdf",
            "package.json",
            "README.md",
            "main.rs",
            "alu.vhdl",
            "config.yaml",
            "schema.json",
            "app.js",
            "styles.css",
            "service-notes.json",
            "storage_report.txt",
            "outcomes.docx",
            "building_plan.pdf",
            "my_secrets_guide.md",
            "#",
        ] {
            assert!(
                !is_ignored_name(name),
                "normal file must not be ignored: {name}"
            );
        }
    }

    // SPEC-0007-R61 (ADR-0079): dot-prefixed or ignored ancestors above `root`
    // (such as `AppData/Local/Temp/.tmp123` or `/home/user/.local/docs`) must
    // never cause files inside `root` to be ignored.
    #[test]
    fn root_ancestors_do_not_trigger_is_ignored_under() {
        let root = Path::new(r"C:\Users\example\AppData\Local\Temp\.tmp123\build\root");
        let allowed = root.join("notes").join("report.txt");
        let ignored = root.join(".github").join("ci.yml");
        assert!(!is_ignored_under(root, &allowed));
        assert!(is_ignored_under(root, &ignored));
    }

    // SPEC-0007-R61 (ADR-0079): OS hidden/system attributes are detected on
    // Windows (`FILE_ATTRIBUTE_HIDDEN`) and macOS (`UF_HIDDEN`), and never
    // trigger on ancestors above `root`.
    #[test]
    fn os_hidden_attribute_is_detected_on_supported_platforms() {
        let unique = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("seeky_hidden_attr_test_{unique}"));
        let visible_file = root.join("visible.txt");
        let hidden_file = root.join("secret_note.txt");
        let hidden_dir = root.join("concealed");
        let nested_in_hidden = hidden_dir.join("doc.txt");
        std::fs::create_dir_all(&hidden_dir).expect("create test dirs");
        std::fs::write(&visible_file, "ordinary visible file").expect("write visible");
        std::fs::write(&hidden_file, "hidden attribute file").expect("write hidden");
        std::fs::write(&nested_in_hidden, "file inside hidden dir").expect("write nested");

        assert!(!is_hidden_under(&root, &visible_file));

        #[cfg(windows)]
        {
            let status_file = std::process::Command::new("attrib")
                .arg("+H")
                .arg(&hidden_file)
                .status()
                .expect("run attrib +H on file");
            assert!(status_file.success());
            let status_dir = std::process::Command::new("attrib")
                .arg("+H")
                .arg(&hidden_dir)
                .status()
                .expect("run attrib +H on dir");
            assert!(status_dir.success());

            assert!(is_hidden_metadata(
                &std::fs::symlink_metadata(&hidden_file).expect("meta")
            ));
            assert!(is_hidden_under(&root, &hidden_file));
            assert!(is_hidden_under(&root, &nested_in_hidden));
            assert!(!is_hidden_under(&root, &visible_file));

            // Clear hidden attributes before cleanup.
            let _ = std::process::Command::new("attrib")
                .arg("-H")
                .arg(&hidden_file)
                .status();
            let _ = std::process::Command::new("attrib")
                .arg("-H")
                .arg(&hidden_dir)
                .status();
        }

        #[cfg(target_os = "macos")]
        {
            let status_file = std::process::Command::new("chflags")
                .arg("hidden")
                .arg(&hidden_file)
                .status()
                .expect("run chflags hidden on file");
            assert!(status_file.success());
            let status_dir = std::process::Command::new("chflags")
                .arg("hidden")
                .arg(&hidden_dir)
                .status()
                .expect("run chflags hidden on dir");
            assert!(status_dir.success());

            assert!(is_hidden_metadata(
                &std::fs::symlink_metadata(&hidden_file).expect("meta")
            ));
            assert!(is_hidden_under(&root, &hidden_file));
            assert!(is_hidden_under(&root, &nested_in_hidden));
            assert!(!is_hidden_under(&root, &visible_file));
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    proptest::proptest! {
        #[test]
        fn is_ignored_name_is_ascii_case_insensitive(name in "[A-Za-z0-9._~#-]{1,32}") {
            let lower = name.to_ascii_lowercase();
            let upper = name.to_ascii_uppercase();
            proptest::prop_assert_eq!(is_ignored_name(&name), is_ignored_name(&lower));
            proptest::prop_assert_eq!(is_ignored_name(&lower), is_ignored_name(&upper));
        }
    }

    struct FakeExtraction;

    impl ExtractionService for FakeExtraction {
        fn recipe_versions(
            &self,
            _format: seeky_core::DocumentFormat,
            _extension: &str,
        ) -> Option<seeky_core::RecipeVersions> {
            Some(seeky_core::RecipeVersions::same(1))
        }

        fn extract(
            &self,
            _input: &ExtractInput<'_>,
            _limits: &ExtractLimits,
            _cancel: &CancelToken,
        ) -> Result<seeky_core::ExtractedDocument, ExtractError> {
            let text = "A well formed document with enough text to chunk.".repeat(3);
            let chars = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
            let mut document = seeky_core::ExtractedDocument::empty(DocumentFormat::PlainText);
            document.text = text;
            document.blocks = vec![seeky_core::Block {
                kind: seeky_core::BlockKind::Paragraph,
                span: seeky_core::TextSpan::new(0, chars),
                locator: None,
                language: None,
            }];
            Ok(document)
        }
    }

    struct HeadingExtraction;

    impl ExtractionService for HeadingExtraction {
        fn recipe_versions(
            &self,
            _format: seeky_core::DocumentFormat,
            _extension: &str,
        ) -> Option<seeky_core::RecipeVersions> {
            Some(seeky_core::RecipeVersions::same(1))
        }

        fn extract(
            &self,
            _input: &ExtractInput<'_>,
            _limits: &ExtractLimits,
            _cancel: &CancelToken,
        ) -> Result<seeky_core::ExtractedDocument, ExtractError> {
            let heading = "Contract Terms";
            let body = "The renewal term is twelve months and renews automatically. ".repeat(60);
            let body = body.trim_end();
            let text = format!("{heading}\n\n{body}");
            let heading_end = u32::try_from(heading.chars().count()).unwrap_or(u32::MAX);
            let body_start = heading_end + 2;
            let body_end = body_start + u32::try_from(body.chars().count()).unwrap_or(u32::MAX);
            let mut document = seeky_core::ExtractedDocument::empty(DocumentFormat::PlainText);
            document.text = text;
            document.blocks = vec![
                seeky_core::Block {
                    kind: seeky_core::BlockKind::Heading { level: 1 },
                    span: seeky_core::TextSpan::new(0, heading_end),
                    locator: None,
                    language: None,
                },
                seeky_core::Block {
                    kind: seeky_core::BlockKind::Paragraph,
                    span: seeky_core::TextSpan::new(body_start, body_end),
                    locator: None,
                    language: None,
                },
            ];
            Ok(document)
        }
    }

    #[test]
    fn structure_chunking_is_available_but_poc_v1_remains_default() {
        // ADR-0069: the deployed key stays `poc-v1` until the chunking
        // bake-off and smoke gate authorize the switch; the structure-aware
        // target recipe is still available through `SEEKY_CHUNK_PROFILE`.
        assert_eq!(seeky_store::TEXT_CHUNKING_KEY, "poc-v1");
        let recipe = seeky_core::ChunkRecipe::DEFAULT;
        assert_eq!(recipe.target_tokens, 384);
        assert_eq!(recipe.overlap_tokens, 48);
        assert_eq!(recipe.min_tokens, 24);
        assert_eq!(recipe.heading_path_format, 1);
        assert_eq!(
            seeky_extract::ChunkPlan::STRUCTURE_DEFAULT.strategy,
            seeky_extract::ChunkStrategy::Structure(recipe)
        );
    }

    #[test]
    fn heading_path_enters_embedding_input_without_filename_or_path() {
        // SPEC-0008-R18: the in-document heading is in the embedding input; the
        // file name, folder, and extension never are.
        let root = std::env::temp_dir().join(format!(
            "seeky-private-folder-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&root).expect("temp dir");
        let path = root.join("secret-contract.txt");
        std::fs::write(&path, "placeholder").expect("write");
        let metadata = std::fs::metadata(&path).expect("metadata");
        let prepared = prepare_file(
            &path,
            &metadata,
            &HeadingExtraction,
            &ExtractLimits::for_format(DocumentFormat::PlainText),
            &CancelToken::new(),
            Some(&seeky_extract::ChunkPlan::STRUCTURE_DEFAULT),
        )
        .expect("prepared");
        let position = prepared
            .chunk_headings
            .iter()
            .position(Option::is_some)
            .expect("a later chunk carries the heading path");
        let heading = prepared.chunk_headings[position].clone().expect("heading");
        assert_eq!(heading, "# Contract Terms");
        let input = crate::indexing::embedding_input(Some(&heading), &prepared.chunks[position].0);
        assert!(input.starts_with("# Contract Terms\n"));
        for forbidden in ["secret-contract", "private-folder", ".txt"] {
            assert!(!input.contains(forbidden), "{forbidden} in {input:?}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    // SPEC-0008-R7, ADR-0058: a 30 MiB text file is over the retired 25 MiB
    // global guard but under the per-format 32 MiB cap, so it must reach the
    // extractor. The fake avoids reading the sparse file's zeros.
    #[test]
    fn per_format_cap_replaces_the_global_guard() {
        let root = std::env::temp_dir().join(format!(
            "seeky-format-cap-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&root).expect("temp dir");
        let path = root.join("large.txt");
        let file = std::fs::File::create(&path).expect("create");
        file.set_len(30 * 1024 * 1024).expect("sparse size");
        drop(file);
        let metadata = std::fs::metadata(&path).expect("metadata");
        let limits = ExtractLimits {
            max_input_bytes: 32 * 1024 * 1024,
            ..ExtractLimits::for_format(DocumentFormat::PlainText)
        };
        let prepared = prepare_file(
            &path,
            &metadata,
            &FakeExtraction,
            &limits,
            &CancelToken::new(),
            None,
        )
        .expect("30 MiB is under the 32 MiB per-format cap");
        assert!(!prepared.chunks.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    // SPEC-0008-R25, ADR-0058: a text pass stops at the character budget and
    // reports the next offset; the next pass starts there.
    #[test]
    fn over_budget_text_is_partial_with_a_counted_reason() {
        let root = std::env::temp_dir().join(format!(
            "seeky-text-range-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&root).expect("temp dir");
        let path = root.join("long.txt");
        let line = "The renewal term is twelve months and renews automatically.\n";
        std::fs::write(&path, line.repeat(20)).expect("write");
        let metadata = std::fs::metadata(&path).expect("metadata");
        let service = seeky_extract::InProcessExtraction::new();
        let mut limits = ExtractLimits::for_format(DocumentFormat::PlainText);
        limits.max_chars = 100;
        let first = prepare_file(
            &path,
            &metadata,
            &service,
            &limits,
            &CancelToken::new(),
            None,
        )
        .expect("first range");
        assert!(!first.coverage.complete, "the first range is partial");
        let next = first.coverage.next_char.expect("next character offset");
        assert!(next > 0);

        limits.start_char = next;
        let second = prepare_file(
            &path,
            &metadata,
            &service,
            &limits,
            &CancelToken::new(),
            None,
        )
        .expect("second range");
        assert!(
            second.coverage.chars_indexed.saturating_add(next) > first.coverage.chars_indexed,
            "the second range advances the coverage"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    // SPEC-0008-R25, ADR-0058: the next range starts at the committed end;
    // the two ranges do not overlap in the source coverage.
    #[test]
    fn partial_extraction_resumes_without_gaps_or_duplicates() {
        let root = std::env::temp_dir().join(format!(
            "seeky-text-resume-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&root).expect("temp dir");
        let path = root.join("long.txt");
        let line = "The renewal term is twelve months and renews automatically.\n";
        std::fs::write(&path, line.repeat(20)).expect("write");
        let metadata = std::fs::metadata(&path).expect("metadata");
        let service = seeky_extract::InProcessExtraction::new();
        let mut limits = ExtractLimits::for_format(DocumentFormat::PlainText);
        limits.max_chars = 100;
        let first = prepare_file(
            &path,
            &metadata,
            &service,
            &limits,
            &CancelToken::new(),
            None,
        )
        .expect("first range");
        let next = first.coverage.next_char.expect("next offset");
        assert_eq!(next, first.coverage.chars_indexed);
        limits.start_char = next;
        let second = prepare_file(
            &path,
            &metadata,
            &service,
            &limits,
            &CancelToken::new(),
            None,
        )
        .expect("second range");
        assert!(second.coverage.chars_indexed > 0);
        assert!(
            second.coverage.next_char.unwrap_or(u64::MAX) > next,
            "the second range advances"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn supported_files_follow_appendix_a() {
        assert!(is_supported_file(Path::new("a.txt")));
        assert!(is_supported_file(Path::new("a.PDF")));
        // Formats the as-built list skipped are now scanned: their extractor
        // exists and Appendix A is the single table (SPEC-0008-R2, R6).
        for extension in ["text", "odt", "rtf", "epub", "eml", "mbox"] {
            assert!(is_supported_file(Path::new(&format!("a.{extension}"))));
        }
        assert!(!is_supported_file(Path::new("a.exe")));
        assert!(!is_supported_file(Path::new("a.doc")));
    }

    // SPEC-0008-R35 (ADR-0090): a well-formed document with any alphanumeric
    // text is indexed as one passage however short; text with no alphanumeric
    // character is `Empty`; malformed input stays `Corrupt`.
    #[test]
    fn short_well_formed_document_is_indexed_and_textless_is_empty() {
        assert_eq!(
            PrepareError::Extraction(ExtractError::Malformed {
                format: DocumentFormat::PlainText,
                stage: seeky_core::ParseStage::Parse,
            })
            .job_error_kind(),
            JobErrorKind::Corrupt,
            "malformed input stays Corrupt"
        );

        let root = std::env::temp_dir().join(format!(
            "seeky-short-label-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&root).expect("the per-test directory is created");
        let _cleanup = RemoveOnDrop(root.clone());
        let extraction = seeky_extract::InProcessExtraction::new();
        let limits = ExtractLimits::for_format(DocumentFormat::PlainText);
        let prepare = |name: &str, text: &str| {
            let path = root.join(name);
            std::fs::write(&path, text).expect("the fixture is written");
            let metadata = std::fs::metadata(&path).expect("the fixture is readable");
            prepare_file(
                &path,
                &metadata,
                &extraction,
                &limits,
                &CancelToken::new(),
                None,
            )
        };

        for chars in [1_usize, 20, 39, 40] {
            let text: String = ('a'..='z').cycle().take(chars).collect();
            let prepared = prepare(&format!("note-{chars}.txt"), &text)
                .unwrap_or_else(|error| panic!("{chars} characters: {error:?}"));
            assert_eq!(prepared.chunks.len(), 1, "{chars} characters");
        }

        for (name, text) in [("blank.txt", "   \n\t  \n"), ("bullets.txt", "- • … —\n")] {
            let error = prepare(name, text).expect_err("no alphanumeric text");
            assert_eq!(error.job_error_kind(), JobErrorKind::Empty, "{name}");
        }
        assert_eq!(
            prepare("bullets-only.txt", "- • … —\n").expect_err("no alphanumeric text"),
            PrepareError::TooShort
        );
    }

    #[test]
    fn code_chunk_headings_carry_extracted_declarations() {
        let root = std::env::temp_dir().join(format!(
            "seeky-code-headings-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&root).expect("temp dir");
        let _guard = RemoveOnDrop(root.clone());
        let path = root.join("report.rs");
        let body = "    let line_total = invoice_count * 7;\n".repeat(80);
        let source = format!(
            "// Invoice report builder\npub fn buildInvoiceReport() {{\n{body}}}\n\n// Tax ledger\npub fn reconcileTaxLedger() {{\n{body}}}\n"
        );
        std::fs::write(&path, source).expect("write");
        let metadata = std::fs::metadata(&path).expect("metadata");
        let extraction = seeky_extract::InProcessExtraction::new();
        let prepared = prepare_file(
            &path,
            &metadata,
            &extraction,
            &ExtractLimits::for_format(DocumentFormat::CodeText),
            &CancelToken::new(),
            None,
        )
        .expect("prepared");
        assert!(prepared.chunks.len() > 1, "the fixture spans windows");
        let headings: Vec<&str> = prepared
            .chunk_headings
            .iter()
            .filter_map(Option::as_deref)
            .collect();
        assert!(
            headings
                .iter()
                .any(|heading| heading.contains("buildInvoiceReport")),
            "a later code chunk carries its declaration: {headings:?}"
        );
    }

    struct RemoveOnDrop(PathBuf);

    impl Drop for RemoveOnDrop {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}
