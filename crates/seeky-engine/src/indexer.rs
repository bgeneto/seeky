use crate::{EngineError, Result};
use seeky_core::{FileSignature, IndexProgress, IndexSummary, Root};
use seeky_store::ChunkInput;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;

#[derive(Clone, Debug)]
pub struct PreparedFile {
    pub path: PathBuf,
    pub title: String,
    pub ext: String,
    pub size: i64,
    pub modified: i64,
    pub modified_ns: i64,
    pub content: String,
    pub chunks: Vec<(String, usize, usize)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileOutcome {
    Updated { chunks: usize },
    Unchanged,
    Skipped { reason: String },
    Missing,
}

pub trait IndexContext {
    fn signature(&mut self, root_id: &str, path: &Path) -> Result<Option<FileSignature>>;
    fn embed(&mut self, texts: &[String]) -> Result<Vec<Vec<f32>>>;
    fn store(
        &mut self,
        root_id: &str,
        prepared: &PreparedFile,
        chunks: &[ChunkInput],
    ) -> Result<usize>;
    fn prune_missing(&mut self, root_id: &str, keep: &[PathBuf]) -> Result<usize>;
    fn cancelled(&self) -> bool {
        false
    }
}

const MAX_FILE_BYTES: u64 = 25 * 1024 * 1024;
const MAX_DETAILS: usize = 50;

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

pub fn index_root(
    context: &mut dyn IndexContext,
    root: &Root,
    pdfium: &Path,
    progress: &mut dyn FnMut(IndexProgress),
) -> Result<IndexSummary> {
    let files = scan_root(Path::new(&root.path));
    let total = files.len();
    let mut summary = IndexSummary {
        scanned: total,
        ..IndexSummary::default()
    };

    for (index, path) in files.iter().enumerate() {
        if context.cancelled() {
            summary.cancelled = true;
            break;
        }
        progress(IndexProgress {
            phase: "extract".into(),
            current: index + 1,
            total,
            file: path.to_string_lossy().to_string(),
            message: format!(
                "Indexing {}",
                path.file_name().unwrap_or_default().to_string_lossy()
            ),
        });
        match index_file(context, root, path, pdfium) {
            Ok(FileOutcome::Updated { chunks }) => {
                summary.files += 1;
                summary.chunks += chunks;
            }
            Ok(FileOutcome::Unchanged) => summary.unchanged += 1,
            Ok(FileOutcome::Skipped { reason }) => {
                summary.skipped += 1;
                push_detail(
                    &mut summary.details,
                    format!("{}: {reason}", path.display()),
                );
            }
            Ok(FileOutcome::Missing) => {
                summary.skipped += 1;
                push_detail(
                    &mut summary.details,
                    format!("{}: disappeared during scan", path.display()),
                );
            }
            Err(err) => {
                summary.errors += 1;
                push_detail(&mut summary.details, format!("{}: {err:#}", path.display()));
            }
        }
    }

    let removed = if summary.cancelled {
        0
    } else {
        context.prune_missing(&root.id, &files)?
    };
    summary.removed = removed;
    progress(IndexProgress {
        phase: "done".into(),
        current: total,
        total,
        file: String::new(),
        message: if summary.cancelled {
            format!(
                "Index cancelled after {} files / {} chunks",
                summary.files, summary.chunks
            )
        } else {
            format!(
                "Indexed {} files / {} unchanged / {} chunks / {} skipped / {} removed",
                summary.files, summary.unchanged, summary.chunks, summary.skipped, summary.removed
            )
        },
    });
    Ok(summary)
}

pub fn index_file(
    context: &mut dyn IndexContext,
    root: &Root,
    path: &Path,
    pdfium: &Path,
) -> Result<FileOutcome> {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let _span = tracing::info_span!("index.file", extension = %extension).entered();
    if is_ignored(path) || !is_supported_file(path) {
        return Ok(FileOutcome::Skipped {
            reason: "unsupported file".into(),
        });
    }
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) if metadata.is_file() => metadata,
        Ok(_) => return Ok(FileOutcome::Missing),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(FileOutcome::Missing),
        Err(err) => return Err(err.into()),
    };
    if metadata.len() > MAX_FILE_BYTES {
        return Ok(FileOutcome::Skipped {
            reason: "file exceeds 25 MB limit".into(),
        });
    }

    let signature = FileSignature::from_metadata(&metadata);
    if context.signature(&root.id, path)? == Some(signature) {
        return Ok(FileOutcome::Unchanged);
    }

    let prepared = match prepare_file(path, pdfium, &metadata) {
        Ok(prepared) => prepared,
        Err(err) => {
            return Ok(FileOutcome::Skipped {
                reason: format!("{err:#}"),
            });
        }
    };
    let texts: Vec<String> = prepared
        .chunks
        .iter()
        .map(|(text, _, _)| text.clone())
        .collect();
    let vectors = {
        let _span = tracing::info_span!("index.embed", chunks = texts.len()).entered();
        context.embed(&texts)?
    };
    if vectors.len() != prepared.chunks.len() {
        return Err(EngineError::Internal(format!(
            "embedding count mismatch for {}: {} vectors for {} chunks",
            path.display(),
            vectors.len(),
            prepared.chunks.len()
        )));
    }
    let chunks: Vec<ChunkInput> = prepared
        .chunks
        .iter()
        .cloned()
        .zip(vectors)
        .map(|((text, start, end), embedding)| ChunkInput {
            text,
            page: None,
            start: start as i64,
            end: end as i64,
            embedding: Some(embedding),
        })
        .collect();
    let stored = {
        let _span = tracing::info_span!("index.store", chunks = chunks.len()).entered();
        context.store(&root.id, &prepared, &chunks)?
    };
    Ok(FileOutcome::Updated { chunks: stored })
}

fn prepare_file(path: &Path, pdfium: &Path, metadata: &std::fs::Metadata) -> Result<PreparedFile> {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let text = {
        let _span = tracing::info_span!("index.extract", extension = %extension).entered();
        seeky_extract::extract(path, pdfium)?
    };
    let text = text.trim().to_string();
    if text.chars().count() < 20 {
        return Err(EngineError::InvalidInput("extracted text too short".into()));
    }
    let chunks = {
        let _span = tracing::info_span!("index.chunk", characters = text.chars().count()).entered();
        seeky_extract::chunk_text(&text)
    };
    if chunks.is_empty() {
        return Err(EngineError::InvalidInput("no chunks produced".into()));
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
    let ext = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    Ok(PreparedFile {
        path: path.to_path_buf(),
        title,
        ext,
        size: metadata.len() as i64,
        modified,
        modified_ns,
        content: text,
        chunks,
    })
}

fn push_detail(details: &mut Vec<String>, detail: String) {
    if details.len() < MAX_DETAILS {
        details.push(detail);
    }
}

pub fn is_supported_file(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    seeky_extract::supported_ext(&ext)
}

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

pub fn is_ignored_under(root: &Path, path: &Path) -> bool {
    let relative = path.strip_prefix(root).unwrap_or(path);
    relative
        .components()
        .any(|component| is_ignored(Path::new(component.as_os_str())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::{CancelToken, SessionConfig, TextEmbedder};
    use seeky_infer::{ModelRegistry, OrtRuntimeConfig};
    use seeky_store::{
        FileRecord, PassageRecord, ReadSnapshot, Store, StoreConfig, VolumeDiskSpace, WriteCommand,
    };
    use std::sync::Arc;

    struct DirectContext<'a> {
        store: &'a Store,
        embedder: &'a Arc<dyn TextEmbedder>,
    }

    impl IndexContext for DirectContext<'_> {
        fn signature(&mut self, _root_id: &str, path: &Path) -> Result<Option<FileSignature>> {
            let snapshot = self.store.read()?;
            Ok(snapshot.document_signature(path)?)
        }

        fn embed(&mut self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
            let passages: Vec<&str> = texts.iter().map(String::as_str).collect();
            Ok(self
                .embedder
                .embed_passages(&passages, &CancelToken::new())?
                .into_iter()
                .map(|vector| vector.values)
                .collect())
        }

        fn store(
            &mut self,
            root_id: &str,
            prepared: &PreparedFile,
            chunks: &[ChunkInput],
        ) -> Result<usize> {
            let file = FileRecord {
                root_id: root_id.to_string(),
                path: prepared.path.clone(),
                title: prepared.title.clone(),
                ext: prepared.ext.clone(),
                size: prepared.size,
                modified: prepared.modified,
                modified_ns: prepared.modified_ns,
                content: prepared.content.clone(),
            };
            let passages: Vec<PassageRecord> = chunks
                .iter()
                .enumerate()
                .map(|(ordinal, chunk)| PassageRecord {
                    ordinal: ordinal as i64,
                    text: chunk.text.clone(),
                    page: chunk.page,
                    start: chunk.start,
                    end: chunk.end,
                    embedding: chunk.embedding.clone(),
                })
                .collect();
            let count = passages.len();
            self.store
                .writer()
                .submit(WriteCommand::UpsertFile(file, passages))?
                .wait()?;
            Ok(count)
        }

        fn prune_missing(&mut self, root_id: &str, keep: &[PathBuf]) -> Result<usize> {
            let before = {
                let snapshot = self.store.read()?;
                snapshot.file_paths_under_root(root_id)?
            };
            let keep_set: std::collections::HashSet<String> = keep
                .iter()
                .map(|path| path.to_string_lossy().to_string())
                .collect();
            let removed = before
                .iter()
                .filter(|path| !keep_set.contains(*path))
                .count();
            self.store
                .writer()
                .submit(WriteCommand::PruneMissing {
                    root_id: root_id.to_string(),
                    keep: keep.to_vec(),
                })?
                .wait()?;
            Ok(removed)
        }
    }

    fn counts(store: &Store) -> seeky_core::Counts {
        store.read().expect("snapshot").counts().expect("counts")
    }

    fn snapshot(store: &Store) -> ReadSnapshot {
        store.read().expect("snapshot")
    }

    #[test]
    #[cfg_attr(
        not(feature = "hw-tests"),
        ignore = "needs local gety-embed-v0, ONNX Runtime, and PDFium; run with --features hw-tests"
    )]
    fn index_and_search_roundtrip() {
        // A unique directory per run: nothing from an earlier run can leak in,
        // and the store's `data/` is a sibling of the corpus, never inside it.
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("seeky-test-{}-{unique}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let corpus = dir.join("corpus");
        std::fs::create_dir_all(&corpus).unwrap();
        std::fs::write(
            corpus.join("renewal.txt"),
            "The contract renewal term is twelve months. Either party may give written notice at least thirty days before the anniversary date.",
        )
        .unwrap();
        std::fs::write(
            corpus.join("budget.md"),
            "# Budget\n\nThe finance team approved the annual budget for local search infrastructure.",
        )
        .unwrap();
        std::fs::write(
            corpus.join("atlas-notes.txt"),
            "Unrelated meeting minutes about coffee, parking, and the next team lunch.",
        )
        .unwrap();
        std::fs::copy(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../seeky-extract/tests/fixtures/renewal.pdf"),
            corpus.join("renewal.pdf"),
        )
        .unwrap();
        std::fs::copy(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../seeky-extract/tests/fixtures/sample.docx"),
            corpus.join("sample.docx"),
        )
        .unwrap();

        let manifest_dir = crate::test_model::manifest_dir().expect("manifest");
        let ort_lib = crate::test_model::ort_library().expect("ort");
        let registry = ModelRegistry::init(
            OrtRuntimeConfig {
                ort_library_path: ort_lib,
                cache_dir: dir.join("cache"),
            },
            Arc::new(seeky_core::NoopEventSink),
        )
        .expect("registry");
        let manifest = registry
            .inspect_manifest(&manifest_dir, false)
            .expect("manifest");
        let embedder = registry
            .load_text_embedder(&manifest, &SessionConfig::default())
            .expect("embedder");
        let store = Store::open(
            StoreConfig::new(dir.join("data")),
            Arc::new(VolumeDiskSpace::new(dir.join("data"))),
        )
        .expect("store");
        store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: corpus.to_str().unwrap().to_string(),
            })
            .expect("submit")
            .wait()
            .expect("root");
        let root = snapshot(&store)
            .get_root_by_path(corpus.to_str().unwrap())
            .expect("read")
            .expect("root");
        let pdfium = PathBuf::from(std::env::var("LOCALAPPDATA").unwrap())
            .join("Gety")
            .join("lib")
            .join("pdfium.dll");
        let mut progress = |_| {};

        let summary = {
            let mut context = DirectContext {
                store: &store,
                embedder: &embedder,
            };
            index_root(&mut context, &root, &pdfium, &mut progress).expect("index")
        };
        assert_eq!(summary.files, 5, "summary={summary:?}");
        assert!(summary.chunks >= 5, "summary={summary:?}");
        assert_eq!(counts(&store).documents, 5);

        // A second scan skips every unchanged file.
        let summary2 = {
            let mut context = DirectContext {
                store: &store,
                embedder: &embedder,
            };
            index_root(&mut context, &root, &pdfium, &mut progress).expect("reindex")
        };
        assert_eq!(summary2.files, 0, "summary2={summary2:?}");
        assert!(summary2.unchanged >= 5, "summary2={summary2:?}");

        // Changed content is picked up by size/mtime and replaces the old document.
        std::fs::write(
            corpus.join("budget.md"),
            "# Budget\n\nThe quarterly forecast was revised after the planning meeting.",
        )
        .unwrap();
        let summary3 = {
            let mut context = DirectContext {
                store: &store,
                embedder: &embedder,
            };
            index_root(&mut context, &root, &pdfium, &mut progress).expect("reindex after edit")
        };
        assert_eq!(summary3.files, 1, "summary3={summary3:?}");
        assert!(summary3.unchanged >= 4, "summary3={summary3:?}");

        // Filename/path matching is part of hybrid retrieval.
        let query_vector = embedder.embed_query("atlas").expect("embed query").values;
        let hits = {
            let snapshot = snapshot(&store);
            let lexical = snapshot.lexical().expect("lexical");
            let filename = snapshot.filename().expect("filename");
            let vector = snapshot.vector(seeky_core::Modality::Text).expect("vector");
            seeky_search::search(
                &seeky_search::FirstStage {
                    lexical,
                    filename,
                    vector,
                },
                &snapshot,
                "atlas",
                Some(&query_vector),
                10,
            )
            .expect("search")
        };
        assert!(
            hits.iter().any(
                |hit| hit.title == "atlas-notes" && hit.matched.iter().any(|m| m == "filename")
            ),
            "hits={hits:?}"
        );

        // Rename: remove the old path and index the new one.
        std::fs::rename(
            corpus.join("atlas-notes.txt"),
            corpus.join("atlas-renamed.txt"),
        )
        .unwrap();
        let ids = snapshot(&store)
            .file_ids_under_path(&root.id, &corpus.join("atlas-notes.txt"))
            .expect("ids");
        for id in ids {
            store
                .writer()
                .submit(WriteCommand::DeleteFile(id))
                .expect("submit")
                .wait()
                .expect("delete");
        }
        let summary4 = {
            let mut context = DirectContext {
                store: &store,
                embedder: &embedder,
            };
            index_root(&mut context, &root, &pdfium, &mut progress).expect("reindex after rename")
        };
        assert_eq!(summary4.files, 1, "summary4={summary4:?}");
        assert_eq!(counts(&store).documents, 5);

        // Delete: a full reindex prunes the missing document.
        std::fs::remove_file(corpus.join("atlas-renamed.txt")).unwrap();
        let summary5 = {
            let mut context = DirectContext {
                store: &store,
                embedder: &embedder,
            };
            index_root(&mut context, &root, &pdfium, &mut progress).expect("reindex after delete")
        };
        assert_eq!(summary5.removed, 1, "summary5={summary5:?}");
        assert_eq!(counts(&store).documents, 4);

        // Join the writer before cleanup so the directory is not locked.
        store.shutdown().expect("store shutdown");
        std::fs::remove_dir_all(&dir).expect("remove the per-test directory");
    }
}
