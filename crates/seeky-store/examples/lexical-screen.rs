//! Lexical Stage A screen driver for WP-2.7.
//!
//! This example indexes the committed SDC `dev` passages with one lexical
//! analyzer variant and writes a TREC run, so the ranked output is scored by
//! `seeky-bench`/`seeky-eval` — the only metric implementation in the
//! workspace. It contains no metric: it retrieves through the SPEC-0006
//! `LexicalIndex` trait, times the run, and reports what it indexed.
//!
//! Frozen inputs keep the comparison about the engine: every variant sees the
//! same passages of the same documents and the same queries of the fixed `dev`
//! split, and only the analyzer or the backend differs. Latency here is the
//! Stage A figure; the T1 Stage B run is a separate `seeky-bench perf` step.
//!
//! ```text
//! cargo run -p seeky-store --release --features lexical-challenger \
//!   --example lexical-screen -- \
//!   --variant fts5-trigram \
//!   --corpus-root bench/corpora/sdc/sdc-smoke \
//!   --judgments bench/qrels/sdc/sdc-smoke-v1 \
//!   --data-dir <scratch>/fts5-trigram --run <out>/fts5-trigram.trec \
//!   --stats <out>/fts5-trigram.json
//! ```
#![allow(clippy::print_stdout, clippy::print_stderr)]

use seeky_core::{IndexError, IndexKind, LexicalQuery, UnitFilter};
use seeky_store::{
    AnalyzerLanguage, BackendDefaults, DiskSpace, FileRecord, GenerationRecipe, LexicalAnalyzer,
    PassageRecord, Store, StoreConfig, WriteCommand,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

/// Deepest ranking the evaluation reads.
const DEPTH: usize = 100;
/// Files per writer command; the store's own batch bound is 512 units.
const FILE_BATCH: usize = 32;
/// Changes per Tantivy apply+commit step.
#[cfg(feature = "lexical-challenger")]
const CHANGES_BATCH: usize = 512;

const USAGE: &str = "\
lexical-screen --variant <id> --corpus-root <dir> --judgments <dir> \
--data-dir <dir> --run <file.trec> --stats <file.json> [--slice all|en|pt|cross_lingual] [--depth 100]

variants:
  fts5                 FTS5 unicode61 remove_diacritics 2 (as built)
  fts5-nofold          FTS5 unicode61 remove_diacritics 0
  fts5-porter          FTS5 porter (English stemming)
  fts5-trigram         FTS5 trigram
  tantivy-plain        Tantivy, ASCII folding, no stemming, no stopwords
  tantivy-pt-stem-stop Tantivy, Portuguese stemming + stopwords
  tantivy-en-stem-stop Tantivy, English stemming + stopwords
  tantivy-pt-plain     Tantivy, Portuguese stopwords, no stemming
";

fn main() {
    if let Err(error) = run() {
        eprintln!("lexical-screen: {error}");
        std::process::exit(1);
    }
}

/// One corpus document of the default (non-code) configuration.
struct Document {
    rel_path: String,
    title: String,
    passages: Vec<String>,
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let mut values: BTreeMap<String, String> = BTreeMap::new();
    while let Some(flag) = args.next() {
        if flag == "--help" || flag == "-h" {
            println!("{USAGE}");
            return Ok(());
        }
        let value = args
            .next()
            .ok_or_else(|| format!("{flag} requires a value"))?;
        values.insert(flag, value);
    }
    let variant = values
        .get("--variant")
        .ok_or("missing --variant (see --help)")?
        .clone();
    let corpus_root = PathBuf::from(values.get("--corpus-root").ok_or("missing --corpus-root")?);
    let judgments = PathBuf::from(values.get("--judgments").ok_or("missing --judgments")?);
    let data_dir = PathBuf::from(values.get("--data-dir").ok_or("missing --data-dir")?);
    let run_path = PathBuf::from(values.get("--run").ok_or("missing --run")?);
    let stats_path = PathBuf::from(values.get("--stats").ok_or("missing --stats")?);
    let slice = values
        .get("--slice")
        .cloned()
        .unwrap_or_else(|| "all".to_string());
    let depth: usize = values
        .get("--depth")
        .map(|value| value.parse())
        .transpose()?
        .unwrap_or(DEPTH);

    let analyzer = analyzer_of(&variant)?;
    let (documents, documents_of) = load_corpus(&corpus_root)?;
    let queries = load_queries(&judgments, &slice)?;
    let passages: usize = documents
        .iter()
        .map(|document| document.passages.len())
        .sum();
    println!(
        "{variant}: {} documents, {passages} passages, {} {slice} queries",
        documents.len(),
        queries.len()
    );

    let mut indexed = if analyzer.is_external() {
        index_tantivy(&data_dir, analyzer, &documents, depth)?
    } else {
        index_store(&data_dir, analyzer, &documents, depth)?
    };

    let mut latencies = Vec::with_capacity(queries.len());
    let mut run_file = String::new();
    for (query_id, text) in &queries {
        let Some(expression) = fts_expression(text) else {
            continue;
        };
        let started = Instant::now();
        let hits = indexed.search(&expression)?;
        latencies.push(started.elapsed().as_secs_f64() * 1000.0);
        // The evaluation is document-level: a passage hit maps to its document
        // and the best-ranked passage sets the document's rank, exactly as the
        // engine's result layer does (SPEC-0002 section 9.5).
        let mut seen: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
        for (passage, score) in &hits {
            let index = usize::try_from(*passage).unwrap_or(usize::MAX);
            let Some(target) = index
                .checked_sub(1)
                .and_then(|index| documents_of.get(index))
                .map(String::as_str)
            else {
                continue;
            };
            if !seen.insert(target) {
                continue;
            }
            if seen.len() > depth {
                break;
            }
            run_file.push_str(&format!(
                "{query_id} Q0 {target} {} {score:.6} {variant}\n",
                seen.len()
            ));
        }
    }
    if let Some(parent) = run_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&run_path, &run_file)?;

    latencies.sort_by(f64::total_cmp);
    let store_bytes = indexed.store_bytes;
    let derived_bytes = indexed.close_and_measure();
    let stats = serde_json::json!({
        "schema_version": 1,
        "variant": variant,
        "analyzer": analyzer.config_json(),
        "backend": analyzer.backend_name(),
        "slice": slice,
        "corpus": "sdc-smoke",
        "split": "dev",
        "documents": documents.len(),
        "passages": passages,
        "queries": latencies.len(),
        "indexing_ms": indexed.indexing_ms,
        "commit_ms": indexed.commit_ms,
        "passages_per_second": indexed.passages_per_second,
        "store_bytes": store_bytes,
        "derived_index_bytes": derived_bytes,
        "query_p50_ms": percentile(&latencies, 0.50),
        "query_p95_ms": percentile(&latencies, 0.95),
        "query_p99_ms": percentile(&latencies, 0.99),
        "run": run_path.file_name().map(|name| name.to_string_lossy().to_string()),
    });
    if let Some(parent) = stats_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&stats_path, serde_json::to_vec_pretty(&stats)?)?;
    println!(
        "{variant}: p95 {:.2} ms, {:.0} passages/s, derived index {} bytes",
        stats["query_p95_ms"].as_f64().unwrap_or(0.0),
        stats["passages_per_second"].as_f64().unwrap_or(0.0),
        stats["derived_index_bytes"].as_u64().unwrap_or(0)
    );
    Ok(())
}

/// The analyzer of one candidate identifier.
fn analyzer_of(variant: &str) -> Result<LexicalAnalyzer, Box<dyn std::error::Error>> {
    Ok(match variant {
        "fts5" => LexicalAnalyzer::DEFAULT,
        "fts5-nofold" => LexicalAnalyzer::Fts5Unicode61 {
            remove_diacritics: 0,
        },
        "fts5-porter" => LexicalAnalyzer::Fts5Porter,
        "fts5-trigram" => LexicalAnalyzer::Fts5Trigram {
            remove_diacritics: 1,
            case_sensitive: false,
        },
        "tantivy-plain" => tantivy(AnalyzerLanguage::En, false, false),
        "tantivy-pt-stem-stop" => tantivy(AnalyzerLanguage::Pt, true, true),
        "tantivy-en-stem-stop" => tantivy(AnalyzerLanguage::En, true, true),
        "tantivy-pt-plain" => tantivy(AnalyzerLanguage::Pt, false, true),
        _ => return Err(format!("unknown variant {variant} (see --help)").into()),
    })
}

fn tantivy(language: AnalyzerLanguage, stemming: bool, stopwords: bool) -> LexicalAnalyzer {
    LexicalAnalyzer::Tantivy {
        language,
        stemming,
        stopwords,
    }
}

/// Read the committed corpus sidecars: documents first, then their passages.
///
/// The default configuration excludes the source-code root, so its documents
/// and passages never enter this screen (the official evaluation filters them
/// out the same way).
fn load_corpus(root: &Path) -> Result<(Vec<Document>, Vec<String>), Box<dyn std::error::Error>> {
    let corpus = std::fs::read_to_string(root.join("corpus.jsonl"))?;
    let mut documents: Vec<Document> = Vec::new();
    let mut position: BTreeMap<String, usize> = BTreeMap::new();
    for line in corpus.lines().filter(|line| !line.trim().is_empty()) {
        let value: serde_json::Value = serde_json::from_str(line)?;
        let metadata = &value["metadata"];
        let file_class = metadata["file_class"].as_str().unwrap_or_default();
        let rel_path = metadata["relative_path"].as_str().unwrap_or_default();
        if file_class == "source_code" || !rel_path.starts_with("files/documents/") {
            continue;
        }
        let document_id = value["_id"].as_str().unwrap_or_default().to_string();
        position.insert(document_id, documents.len());
        documents.push(Document {
            rel_path: rel_path.to_string(),
            title: value["title"].as_str().unwrap_or_default().to_string(),
            passages: Vec::new(),
        });
    }

    let passages_text = std::fs::read_to_string(root.join("passages.jsonl"))?;
    let mut documents_of: Vec<String> = Vec::new();
    for line in passages_text.lines().filter(|line| !line.trim().is_empty()) {
        let value: serde_json::Value = serde_json::from_str(line)?;
        let document = value["document_id"].as_str().unwrap_or_default();
        let Some(index) = position.get(document) else {
            continue;
        };
        documents[*index]
            .passages
            .push(value["text"].as_str().unwrap_or_default().to_string());
        documents_of.push(document.to_string());
    }
    Ok((documents, documents_of))
}

/// Read the fixed `dev` queries of one slice.
///
/// `code_search` queries belong to the `code_enabled` configuration, which this
/// screen does not index.
fn load_queries(
    judgments: &Path,
    slice: &str,
) -> Result<Vec<(String, String)>, Box<dyn std::error::Error>> {
    let text = std::fs::read_to_string(judgments.join("queries.dev.jsonl"))?;
    let mut queries = Vec::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let value: serde_json::Value = serde_json::from_str(line)?;
        if value["split"].as_str() != Some("dev") {
            continue;
        }
        if value["configuration"].as_str() != Some("default") {
            continue;
        }
        if slice != "all" && value["language_slice"].as_str() != Some(slice) {
            continue;
        }
        queries.push((
            value["_id"].as_str().unwrap_or_default().to_string(),
            value["text"].as_str().unwrap_or_default().to_string(),
        ));
    }
    Ok(queries)
}

/// The deployed lexical expression of a query.
///
/// Mirrors `seeky_search::fts_query`: every token of at least two characters
/// becomes a quoted prefix term, joined with `OR`. The production function is
/// pinned by the golden tests; passing the same shape keeps the comparison
/// about the engine instead of the query builder.
fn fts_expression(query: &str) -> Option<String> {
    let mut terms: Vec<String> = Vec::new();
    for token in query.split(|character: char| !character.is_alphanumeric()) {
        let token = token.trim();
        if token.chars().count() >= 2 {
            let term = format!("\"{}\"*", token.replace('"', ""));
            if !terms.contains(&term) {
                terms.push(term);
            }
        }
    }
    (!terms.is_empty()).then(|| terms.join(" OR "))
}

fn recipe(analyzer: LexicalAnalyzer) -> GenerationRecipe {
    let defaults = BackendDefaults::default();
    GenerationRecipe {
        format: GenerationRecipe::FORMAT,
        channel: seeky_core::ChannelId::text(),
        space: None,
        chunking_key: Some(seeky_store::TEXT_CHUNKING_KEY.to_string()),
        lexical: Some(seeky_core::BackendChoice {
            backend: analyzer.backend_name().to_string(),
            backend_version: 1,
            config: analyzer.config_json(),
        }),
        filename: Some(defaults.filename),
        vectors: Vec::new(),
    }
}

/// A disk probe that never refuses a build (the scratch volume is known).
struct UnlimitedDisk;

impl DiskSpace for UnlimitedDisk {
    fn free_bytes(&self) -> std::io::Result<u64> {
        Ok(u64::MAX)
    }
}

/// What one variant cost to build and serve.
struct Indexed {
    data_dir: PathBuf,
    store: Option<Store>,
    #[cfg(feature = "lexical-challenger")]
    tantivy: Option<(
        seeky_store::TantivyLexicalIndex,
        seeky_store::TantivyLexicalBuilder,
    )>,
    indexing_ms: f64,
    commit_ms: f64,
    passages_per_second: f64,
    store_bytes: u64,
    depth: usize,
}

impl Indexed {
    /// Retrieve one expression as passage numbers in corpus order.
    fn search(&self, expression: &str) -> Result<Vec<(i64, f64)>, IndexError> {
        let query = LexicalQuery {
            text: expression.to_string(),
        };
        let unavailable = IndexError::Unavailable {
            kind: IndexKind::Lexical,
        };
        let hits = if let Some(store) = &self.store {
            let snapshot = store.read().map_err(|_| IndexError::Unavailable {
                kind: IndexKind::Lexical,
            })?;
            let index = snapshot
                .lexical()
                .map_err(|_| IndexError::Unavailable {
                    kind: IndexKind::Lexical,
                })?
                .ok_or(unavailable)?;
            index.search(&query, UnitFilter::All, self.depth)?
        } else {
            #[cfg(feature = "lexical-challenger")]
            {
                use seeky_core::LexicalIndex;
                let (index, _) = self.tantivy.as_ref().ok_or(unavailable)?;
                index.search(&query, UnitFilter::All, self.depth)?
            }
            #[cfg(not(feature = "lexical-challenger"))]
            {
                return Err(unavailable);
            }
        };
        Ok(hits
            .into_iter()
            .map(|hit| (hit.unit.0, f64::from(hit.score)))
            .collect())
    }

    /// Shut the engine down and measure the bytes this variant's index owns.
    ///
    /// For FTS5 the index lives in the source-of-truth database, so the figure
    /// is the file size after dropping the instance's FTS5 tables and
    /// vacuuming, subtracted from the file size before: the marginal index
    /// cost, not the metadata the deployment pays for either way. For Tantivy
    /// it is the component directory.
    fn close_and_measure(&mut self) -> u64 {
        if let Some(store) = self.store.take() {
            let _ = store.shutdown();
            return fts_index_bytes(&self.data_dir);
        }
        directory_bytes(&self.data_dir)
    }
}

/// Bytes the FTS5 tables of one store file occupy.
fn fts_index_bytes(data_dir: &Path) -> u64 {
    let source = data_dir.join("seeky.db");
    let copy = data_dir.join("index-bytes.db");
    let _ = std::fs::remove_file(&copy);
    if std::fs::copy(&source, &copy).is_err() {
        return 0;
    }
    let before = std::fs::metadata(&source)
        .map(|meta| meta.len())
        .unwrap_or(0);
    if let Ok(connection) = rusqlite::Connection::open(&copy) {
        let tables: Vec<String> = connection
            .prepare("SELECT name FROM sqlite_master WHERE sql LIKE 'CREATE VIRTUAL TABLE%'")
            .and_then(|mut statement| {
                statement
                    .query_map([], |row| row.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()
            })
            .unwrap_or_default();
        for table in tables {
            let _ = connection.execute_batch(&format!("DROP TABLE {table}"));
        }
        let _ = connection.execute_batch("VACUUM");
    }
    let after = std::fs::metadata(&copy).map(|meta| meta.len()).unwrap_or(0);
    let _ = std::fs::remove_file(&copy);
    before.saturating_sub(after)
}

fn index_store(
    data_dir: &Path,
    analyzer: LexicalAnalyzer,
    documents: &[Document],
    depth: usize,
) -> Result<Indexed, Box<dyn std::error::Error>> {
    let store = Store::open(StoreConfig::new(data_dir), Arc::new(UnlimitedDisk))?;
    store.ensure_text_generation(recipe(analyzer))?;
    let root_path = data_dir.join("corpus");
    store
        .writer()
        .submit(WriteCommand::AddRoot {
            path: root_path.to_string_lossy().to_string(),
        })?
        .wait()?;
    let root = store
        .read()?
        .get_root_by_path(&root_path.to_string_lossy())?
        .ok_or("root")?
        .id;

    let started = Instant::now();
    let mut indexed = 0_usize;
    for batch_start in (0..documents.len()).step_by(FILE_BATCH) {
        let batch = &documents[batch_start..(batch_start + FILE_BATCH).min(documents.len())];
        for (offset, document) in batch.iter().enumerate() {
            let position = batch_start + offset;
            let records: Vec<PassageRecord> = document
                .passages
                .iter()
                .enumerate()
                .map(|(ordinal, text)| PassageRecord {
                    ordinal: ordinal as i64,
                    text: text.clone(),
                    page: None,
                    start: 0,
                    end: text.len() as i64,
                    token_len: None,
                    locator: None,
                    heading_path: None,
                })
                .collect();
            indexed += records.len();
            let command = WriteCommand::CommitFile {
                file: FileRecord {
                    root_id: root.clone(),
                    path: root_path.join(&document.rel_path),
                    title: document.title.clone(),
                    ext: std::path::Path::new(&document.rel_path)
                        .extension()
                        .and_then(|extension| extension.to_str())
                        .unwrap_or("txt")
                        .to_ascii_lowercase(),
                    size: 0,
                    modified: 1_700_000_000 + position as i64,
                    modified_ns: 1_700_000_000_000_000_000 + position as i64,
                    file_key: None,
                    language: None,
                    doc_context: None,
                    lossy_replacements: 0,
                    extract_recipe: None,
                    content: String::new(),
                },
                passages: records,
                jobs_done: Vec::new(),
            };
            store.writer().submit(command)?.wait()?;
        }
    }
    let elapsed = started.elapsed().as_secs_f64();
    Ok(Indexed {
        data_dir: data_dir.to_path_buf(),
        store: Some(store),
        #[cfg(feature = "lexical-challenger")]
        tantivy: None,
        indexing_ms: elapsed * 1000.0,
        // The in-SQLite writer commits each command; the split is not separable.
        commit_ms: 0.0,
        passages_per_second: indexed as f64 / elapsed.max(f64::MIN_POSITIVE),
        depth,
        store_bytes: directory_bytes(data_dir),
    })
}

#[cfg(feature = "lexical-challenger")]
fn index_tantivy(
    data_dir: &Path,
    analyzer: LexicalAnalyzer,
    documents: &[Document],
    depth: usize,
) -> Result<Indexed, Box<dyn std::error::Error>> {
    let component = data_dir.join("tantivy");
    let mut builder = seeky_store::TantivyLexicalBuilder::open(&component, analyzer)?;
    let started = Instant::now();
    let mut commit_ms = 0.0;
    let mut indexed = 0_usize;
    let mut next = 1_i64;
    let mut pending: Vec<(i64, i64, String)> = Vec::with_capacity(CHANGES_BATCH);
    for (position, document) in documents.iter().enumerate() {
        let file = position as i64 + 1;
        for text in &document.passages {
            pending.push((next, file, text.clone()));
            next += 1;
            indexed += 1;
            if pending.len() >= CHANGES_BATCH {
                flush(&mut builder, &mut pending, next as u64, &mut commit_ms)?;
            }
        }
    }
    flush(&mut builder, &mut pending, next as u64, &mut commit_ms)?;
    let indexing_ms = started.elapsed().as_secs_f64() * 1000.0;
    let index = seeky_store::TantivyLexicalIndex::open(&component, analyzer, "lexical-screen")?;
    index.reload()?;
    Ok(Indexed {
        data_dir: data_dir.to_path_buf(),
        store: None,
        tantivy: Some((index, builder)),
        indexing_ms,
        commit_ms,
        passages_per_second: indexed as f64 / (indexing_ms / 1000.0).max(f64::MIN_POSITIVE),
        depth,
        store_bytes: 0,
    })
}

#[cfg(feature = "lexical-challenger")]
fn flush(
    builder: &mut seeky_store::TantivyLexicalBuilder,
    pending: &mut Vec<(i64, i64, String)>,
    through: u64,
    commit_ms: &mut f64,
) -> Result<(), Box<dyn std::error::Error>> {
    use seeky_core::{ChangeSeq, FileId, LexicalIndexWriter, PassageChange, PassageId};

    if pending.is_empty() {
        return Ok(());
    }
    let changes: Vec<PassageChange<'_>> = pending
        .iter()
        .map(|(passage, file, text)| PassageChange::Upsert {
            id: PassageId(*passage),
            file: FileId(*file),
            text: text.as_str(),
        })
        .collect();
    builder.apply(&changes)?;
    let started = Instant::now();
    builder.commit(ChangeSeq(through))?;
    *commit_ms += started.elapsed().as_secs_f64() * 1000.0;
    pending.clear();
    Ok(())
}

#[cfg(not(feature = "lexical-challenger"))]
fn index_tantivy(
    _data_dir: &Path,
    _analyzer: LexicalAnalyzer,
    _documents: &[Document],
    _depth: usize,
) -> Result<Indexed, Box<dyn std::error::Error>> {
    Err("this build has no lexical-challenger feature: rebuild with it for Tantivy variants".into())
}

fn directory_bytes(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0;
    for entry in entries.flatten() {
        match entry.metadata() {
            Ok(metadata) if metadata.is_dir() => total += directory_bytes(&entry.path()),
            Ok(metadata) => total += metadata.len(),
            Err(_) => {}
        }
    }
    total
}

fn percentile(sorted: &[f64], fraction: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let index = ((sorted.len() - 1) as f64 * fraction).round() as usize;
    sorted[index.min(sorted.len() - 1)]
}
