//! Filename Stage A screen driver for WP-2.8.
//!
//! This example indexes the committed SDC `dev` documents' titles and relative
//! paths with one filename backend and writes a TREC run over the *documents*
//! the filename channel would surface, so `seeky-bench`/`seeky-eval` scores it
//! — the only metric implementation in the workspace. It contains no metric:
//! it retrieves through the SPEC-0006 `FilenameIndex` trait, times the run, and
//! reports what it indexed.
//!
//! Frozen inputs keep the comparison about the index: every candidate sees the
//! same documents (title, root-relative path, whole-second mtime) and the same
//! queries of the fixed `dev` split. The store build is a shared cost that the
//! deployment pays for either way and is reported once; the per-candidate
//! figure is the component build of the challenger.
//!
//! ```text
//! cargo run -p seeky-store --release --features filename-challenger \
//!   --example filename-screen -- \
//!   --variant fst --corpus-root bench/corpora/sdc/sdc-smoke \
//!   --judgments bench/qrels/sdc/sdc-smoke-v1 \
//!   --data-dir <scratch>/fst --run <out>/fst.trec --stats <out>/fst.json
//! ```
#![allow(clippy::print_stdout, clippy::print_stderr)]

#[cfg(feature = "filename-challenger")]
fn main() {
    if let Err(error) = screen::run() {
        eprintln!("filename-screen: {error}");
        std::process::exit(1);
    }
}

/// Without the feature the driver has no backend to exercise; it says so
/// instead of pretending to run (the `lexical-screen` example does the same).
#[cfg(not(feature = "filename-challenger"))]
fn main() {
    eprintln!("filename-screen: this build has no filename-challenger feature; rebuild with it");
    std::process::exit(1);
}

/// The screen itself, compiled only with the feature that supplies the
/// challengers.
#[cfg(feature = "filename-challenger")]
mod screen {

    use seeky_core::{
        FilenameIndex, FilenameIndexWriter, FilenameQuery, FilenameScoring, IndexError, IndexKind,
        UnitFilter,
    };
    use seeky_store::{
        BackendDefaults, DiskSpace, FileRecord, FstFilenameBuilder, FstFilenameIndex,
        Fts5FilenameBuilder, Fts5FilenameIndex, GenerationRecipe, PassageRecord, Store,
        StoreConfig, TrigramFilenameBuilder, TrigramFilenameIndex, WriteCommand,
    };
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Instant;

    /// Deepest ranking the evaluation reads.
    const DEPTH: usize = 100;

    const USAGE: &str = "\
filename-screen --variant <id> [--corpus-root <dir> | --synthetic-files <N>] \
[--judgments <dir>] --data-dir <dir> [--run <file.trec>] --stats <file.json> \
[--slice all|<category>|<language_slice>] [--depth 100] [--max-distance 1] [--repeat 5]

variants:
  sql | sql-substring  R45-folded SQL substring scan, modified DESC (as built)
  sql-scored           R57 token-boundary IDF-weighted SQL filename scorer
  fts5                 FTS5 field over title and rel_path, BM25
  fst                  fst term dictionary, prefix + Levenshtein
  trigram              in-memory trigram table + subsequence fallback
";

    /// One corpus document of the default (non-code) configuration.
    struct Document {
        doc_id: String,
        title: String,
        rel_path: String,
        modified: i64,
    }

    pub fn run() -> Result<(), Box<dyn std::error::Error>> {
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
        let synthetic_files: Option<usize> = values
            .get("--synthetic-files")
            .map(|value| value.parse())
            .transpose()?;
        let corpus_root = values.get("--corpus-root").map(PathBuf::from);
        if synthetic_files.is_none() && corpus_root.is_none() {
            return Err("missing --corpus-root or --synthetic-files".into());
        }
        let judgments = values.get("--judgments").map(PathBuf::from);
        if synthetic_files.is_none() && judgments.is_none() {
            return Err("missing --judgments".into());
        }
        let data_dir = PathBuf::from(values.get("--data-dir").ok_or("missing --data-dir")?);
        let run_path = values.get("--run").map(PathBuf::from);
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
        let max_distance: u8 = values
            .get("--max-distance")
            .map(|value| value.parse())
            .transpose()?
            .unwrap_or(seeky_store::DEFAULT_MAX_DISTANCE);
        // Timing passes over the same fixed query set; the first pass writes the
        // run, so a repetition never changes the ranking.
        let repeat: usize = values
            .get("--repeat")
            .map(|value| value.parse())
            .transpose()?
            .unwrap_or(5)
            .max(1);

        let (documents, corpus_label) = if let Some(count) = synthetic_files {
            (
                generate_synthetic_documents(count),
                format!("synthetic-{count}"),
            )
        } else {
            let root = corpus_root.as_ref().ok_or("missing --corpus-root")?;
            let label = root
                .file_name()
                .map_or_else(|| "corpus".to_string(), |n| n.to_string_lossy().to_string());
            (load_corpus(root)?, label)
        };
        let queries = if let Some(dir) = judgments.as_ref() {
            load_queries(dir, &slice)?
        } else {
            default_synthetic_queries()
        };
        println!(
            "{variant}: {} documents ({corpus_label}), {} {slice} queries, depth {depth}, repeat {repeat}",
            documents.len(),
            queries.len()
        );

        let scoring = match variant.as_str() {
            "sql" | "sql-substring" => Some(FilenameScoring::Substring),
            "sql-scored" => Some(FilenameScoring::Scored),
            _ => None,
        };

        // The store is the same shared input for every candidate: it fixes the file
        // ids, the metadata the source of truth owns, and the SQL baseline.
        let (store, store_ms) = if synthetic_files.is_some() || documents.len() > 500 {
            open_synthetic_store(&data_dir, &documents)?
        } else {
            open_store(&data_dir, &documents)?
        };
        let mut built = Built {
            store: Some(store),
            index: None,
            component_ms: 0.0,
            directory: data_dir.join("component"),
            depth,
            scoring: scoring.unwrap_or(FilenameScoring::Substring),
        };
        if scoring.is_none() {
            let rows = filename_documents(built.store.as_ref().ok_or("store")?)?;
            built.component_ms = build_component(&variant, &built.directory, &rows, max_distance)?;
            built.index = Some(open_component(&variant, &built.directory, max_distance)?);
        }

        let mut latencies = Vec::with_capacity(queries.len() * repeat);
        let mut run_file = String::new();
        for pass in 0..repeat {
            for (query_id, text) in &queries {
                let started = Instant::now();
                let hits = built.search(text)?;
                latencies.push(started.elapsed().as_secs_f64() * 1000.0);
                if pass > 0 || run_path.is_none() {
                    continue;
                }
                for (rank, (file, score)) in hits.iter().enumerate() {
                    // File ids are the corpus order plus one, so the mapping to the
                    // evaluated document id needs no query.
                    let Some(target) = usize::try_from(*file)
                        .ok()
                        .and_then(|file| file.checked_sub(1))
                        .and_then(|index| documents.get(index))
                    else {
                        continue;
                    };
                    run_file.push_str(&format!(
                        "{query_id} Q0 {} {} {score:.6} {variant}\n",
                        target.doc_id,
                        rank + 1
                    ));
                }
            }
        }
        if let Some(run_path) = run_path.as_ref() {
            if let Some(parent) = run_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(run_path, &run_file)?;
        }

        latencies.sort_by(f64::total_cmp);
        let derived_bytes = built.close_and_measure();
        let stats = serde_json::json!({
            "schema_version": 1,
            "variant": variant,
            "backend": built.backend_name(),
            "slice": slice,
            "corpus": corpus_label,
            "split": "dev",
            "documents": documents.len(),
            "queries": queries.len(),
            "depth": depth,
            "passes": repeat,
            "samples": latencies.len(),
            "max_distance": if variant == "fst" { max_distance } else { 0 },
            "store_ms": store_ms,
            "component_ms": built.component_ms,
            "derived_index_bytes": derived_bytes,
            "query_p50_ms": percentile(&latencies, 0.50),
            "query_p95_ms": percentile(&latencies, 0.95),
            "query_p99_ms": percentile(&latencies, 0.99),
            "run": run_path.as_ref().and_then(|p| p.file_name()).map(|name| name.to_string_lossy().to_string()),
        });
        if let Some(parent) = stats_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&stats_path, serde_json::to_vec_pretty(&stats)?)?;
        println!(
            "{variant}: p50 {:.3} ms, p95 {:.3} ms, p99 {:.3} ms, component {:.2} ms, index {} bytes",
            stats["query_p50_ms"].as_f64().unwrap_or(0.0),
            stats["query_p95_ms"].as_f64().unwrap_or(0.0),
            stats["query_p99_ms"].as_f64().unwrap_or(0.0),
            stats["component_ms"].as_f64().unwrap_or(0.0),
            stats["derived_index_bytes"].as_u64().unwrap_or(0)
        );
        Ok(())
    }

    /// A store plus, for a challenger, its component inside the data directory.
    struct Built {
        store: Option<Store>,
        index: Option<Box<dyn FilenameIndex>>,
        component_ms: f64,
        directory: PathBuf,
        depth: usize,
        scoring: FilenameScoring,
    }

    impl Built {
        fn backend_name(&self) -> &'static str {
            self.index
                .as_ref()
                .map_or("sql-filename", |index| index.descriptor().backend)
        }

        /// Retrieve one query as `(file id, score)` pairs.
        fn search(&self, text: &str) -> Result<Vec<(i64, f32)>, IndexError> {
            let unavailable = || IndexError::Unavailable {
                kind: IndexKind::Filename,
            };
            let query = FilenameQuery {
                scoring: self.scoring,
                ..FilenameQuery::scored(text)
            };
            let hits = if let Some(index) = &self.index {
                index.search(&query, UnitFilter::All, self.depth)?
            } else {
                let store = self.store.as_ref().ok_or_else(unavailable)?;
                let snapshot = store.read().map_err(|_| unavailable())?;
                let index = snapshot
                    .filename()
                    .map_err(|_| unavailable())?
                    .ok_or_else(unavailable)?;
                index.search(&query, UnitFilter::All, self.depth)?
            };
            Ok(hits
                .files
                .into_iter()
                .map(|hit| (hit.file.0, hit.score))
                .collect())
        }

        /// Shut the engine down and measure the bytes the candidate owns.
        ///
        /// The as-built baseline owns no separate component (the store file
        /// already carries the rows it scans), so its figure is the component
        /// directory it never creates.
        fn close_and_measure(&mut self) -> u64 {
            self.index = None;
            if let Some(store) = self.store.take() {
                let _ = store.shutdown();
            }
            directory_bytes(&self.directory)
        }
    }

    /// One file record plus one ordinal-0 passage; the filename channel reads only
    /// the former, the as-built query joins the latter.
    fn open_store(
        data_dir: &Path,
        documents: &[Document],
    ) -> Result<(Store, f64), Box<dyn std::error::Error>> {
        let started = Instant::now();
        let store = Store::open(StoreConfig::new(data_dir), Arc::new(UnlimitedDisk))?;
        let defaults = BackendDefaults::default();
        store.ensure_text_generation(GenerationRecipe {
            format: GenerationRecipe::FORMAT,
            channel: seeky_core::ChannelId::text(),
            space: None,
            chunking_key: Some(seeky_store::TEXT_CHUNKING_KEY.to_string()),
            lexical: Some(seeky_core::BackendChoice {
                backend: "fts5".to_string(),
                backend_version: 1,
                config: seeky_store::DEFAULT_ANALYZER_CONFIG.to_string(),
            }),
            filename: Some(defaults.filename),
            vectors: Vec::new(),
        })?;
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
        for document in documents {
            let path = root_path.join(&document.rel_path);
            let record = FileRecord {
                root_id: root.clone(),
                path,
                title: document.title.clone(),
                ext: Path::new(&document.rel_path)
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .unwrap_or("txt")
                    .to_ascii_lowercase(),
                size: 0,
                modified: document.modified,
                modified_ns: document.modified * 1_000_000_000,
                file_key: None,
                language: None,
                doc_context: None,
                lossy_replacements: 0,
                extract_recipe: None,
                content: String::new(),
            };
            let passage = PassageRecord {
                ordinal: 0,
                text: "body".to_string(),
                page: None,
                start: 0,
                end: 4,
                token_len: None,
                locator: None,
                heading_path: None,
            };
            store
                .writer()
                .submit(WriteCommand::CommitFile {
                    file: record,
                    passages: vec![passage],
                    jobs_done: Vec::new(),
                })?
                .wait()?;
        }
        Ok((store, started.elapsed().as_secs_f64() * 1000.0))
    }

    /// Deterministic synthetic filenames covering Portuguese diacritics,
    /// punctuation, directory depth, extensions, and recency spread (S4.4).
    fn generate_synthetic_documents(count: usize) -> Vec<Document> {
        const WORDS: [&str; 20] = [
            "Relatório",
            "PRESTAÇÃO",
            "contas",
            "Acordo",
            "Fornecimento",
            "manutenção",
            "predial",
            "cópia",
            "idêntica",
            "invoice",
            "budget",
            "annual",
            "Contrato",
            "notas",
            "reunião",
            "Edital",
            "licitação",
            "projeto",
            "final",
            "draft",
        ];
        const DIRS: [&str; 8] = [
            "contracts/2024",
            "contracts/2025/arquivo",
            "finance/budget",
            "finance/invoices",
            "legal/edital",
            "operations/manutencao",
            "projects/notas",
            "reports/annual",
        ];
        const EXTS: [&str; 5] = ["pdf", "docx", "txt", "xlsx", "md"];

        let mut documents = Vec::with_capacity(count);
        for index in 0..count {
            let title = format!(
                "{} {} — {} ({} {})",
                WORDS[index % WORDS.len()],
                WORDS[(index / 7) % WORDS.len()],
                WORDS[(index / 49) % WORDS.len()],
                WORDS[(index / 3) % WORDS.len()],
                index % 1_000
            );
            let ext = EXTS[index % EXTS.len()];
            let rel_path = format!("{}/{title}.{ext}", DIRS[index % DIRS.len()]);
            documents.push(Document {
                doc_id: format!("syn-{index:06}"),
                title,
                rel_path,
                modified: 1_700_000_000 + (index as i64 % 10_000),
            });
        }
        documents
    }

    fn default_synthetic_queries() -> Vec<(String, String)> {
        [
            "relatório anual",
            "prestação de contas",
            "Acordo de Fornecimento — manutenção predial (cópia idêntica 31).pdf",
            "invoice 471",
            "zzqx nonexistent",
            "contrato final",
            "edital licitacao 12",
            "finance budget 2025",
            "reuniao notas projeto.docx",
            "manutencao predial 999",
        ]
        .into_iter()
        .enumerate()
        .map(|(i, q)| (format!("syn-q-{i:02}"), q.to_string()))
        .collect()
    }

    /// Seed a real on-disk `Store` for synthetic scale tests (10k–100k rows)
    /// in one SQLite transaction, then reopen it through `Store::open` so
    /// `SqlFilenameIndex::search` runs the exact production read path.
    fn open_synthetic_store(
        data_dir: &Path,
        documents: &[Document],
    ) -> Result<(Store, f64), Box<dyn std::error::Error>> {
        let started = Instant::now();
        if data_dir.exists() {
            std::fs::remove_dir_all(data_dir)?;
        }
        std::fs::create_dir_all(data_dir)?;
        let store = Store::open(StoreConfig::new(data_dir), Arc::new(UnlimitedDisk))?;
        let defaults = BackendDefaults::default();
        store.ensure_text_generation(GenerationRecipe {
            format: GenerationRecipe::FORMAT,
            channel: seeky_core::ChannelId::text(),
            space: None,
            chunking_key: Some(seeky_store::TEXT_CHUNKING_KEY.to_string()),
            lexical: Some(seeky_core::BackendChoice {
                backend: "fts5".to_string(),
                backend_version: 1,
                config: seeky_store::DEFAULT_ANALYZER_CONFIG.to_string(),
            }),
            filename: Some(defaults.filename),
            vectors: Vec::new(),
        })?;
        let root_path = data_dir.join("corpus");
        store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: root_path.to_string_lossy().to_string(),
            })?
            .wait()?;
        let root_id = store
            .read()?
            .get_root_by_path(&root_path.to_string_lossy())?
            .ok_or("root")?
            .id;
        store.shutdown()?;

        let db_path = data_dir.join("seeky.db");
        let mut conn = rusqlite::Connection::open(&db_path)?;
        let chunking_id: i64 = conn.query_row(
            "SELECT id FROM chunkings WHERE chunking_key = ?1",
            [seeky_store::TEXT_CHUNKING_KEY],
            |row| row.get(0),
        )?;
        let compressed_body = zstd::bulk::compress(b"body", 1)?;
        {
            let tx = conn.transaction()?;
            let mut insert_file = tx.prepare(
                "INSERT INTO files (
                     id, doc_id, root_id, rel_path, path, title, ext,
                     file_class, size, modified, modified_ns, indexed_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'document', 4, ?8, ?9, 1700000000)",
            )?;
            let mut insert_passage = tx.prepare(
                "INSERT INTO passages (
                     id, file_id, chunking_id, ordinal, text_zstd, start_offset, end_offset
                 ) VALUES (?1, ?1, ?2, 0, ?3, 0, 4)",
            )?;
            for (index, document) in documents.iter().enumerate() {
                let id = (index + 1) as i64;
                let path = root_path.join(&document.rel_path);
                let ext = Path::new(&document.rel_path)
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("txt")
                    .to_ascii_lowercase();
                insert_file.execute(rusqlite::params![
                    id,
                    document.doc_id,
                    root_id,
                    document.rel_path,
                    path.to_string_lossy().as_ref(),
                    document.title,
                    ext,
                    document.modified,
                    document.modified * 1_000_000_000,
                ])?;
                insert_passage.execute(rusqlite::params![id, chunking_id, compressed_body])?;
            }
            drop(insert_file);
            drop(insert_passage);
            tx.commit()?;
        }
        drop(conn);

        let reopened = Store::open(StoreConfig::new(data_dir), Arc::new(UnlimitedDisk))?;
        Ok((reopened, started.elapsed().as_secs_f64() * 1000.0))
    }

    /// The committed files as a filename index sees them.
    fn filename_documents(
        store: &Store,
    ) -> Result<Vec<seeky_store::FilenameDocument>, Box<dyn std::error::Error>> {
        let snapshot = store.read()?;
        let files = snapshot.filter_file_set(&seeky_core::ResolvedFilter::default())?;
        Ok(snapshot
            .hydrate_files(files.ids())?
            .units
            .into_iter()
            .map(|view| seeky_store::FilenameDocument {
                file: view.id,
                title: view.title,
                rel_path: view.rel_path,
                modified: view.modified_ns.div_euclid(1_000_000_000),
            })
            .collect())
    }

    fn build_component(
        variant: &str,
        directory: &Path,
        rows: &[seeky_store::FilenameDocument],
        max_distance: u8,
    ) -> Result<f64, Box<dyn std::error::Error>> {
        let started = Instant::now();
        let through = seeky_core::ChangeSeq(rows.len() as u64);
        match variant {
            "fts5" => {
                let mut builder = Fts5FilenameBuilder::open(directory)?;
                builder.apply_documents(rows)?;
                builder.commit(through)?;
            }
            "fst" => {
                let mut builder = FstFilenameBuilder::open(directory, max_distance)?;
                builder.apply_documents(rows)?;
                builder.commit(through)?;
            }
            "trigram" => {
                let mut builder = TrigramFilenameBuilder::open(directory)?;
                builder.apply_documents(rows)?;
                builder.commit(through)?;
            }
            other => return Err(format!("unknown variant {other} (see --help)").into()),
        }
        Ok(started.elapsed().as_secs_f64() * 1000.0)
    }

    fn open_component(
        variant: &str,
        directory: &Path,
        max_distance: u8,
    ) -> Result<Box<dyn FilenameIndex>, Box<dyn std::error::Error>> {
        Ok(match variant {
            "fts5" => Box::new(Fts5FilenameIndex::open(directory, "filename-screen")?),
            "fst" => Box::new(FstFilenameIndex::open(
                directory,
                "filename-screen",
                max_distance,
            )?),
            "trigram" => Box::new(TrigramFilenameIndex::open(directory, "filename-screen")?),
            other => return Err(format!("unknown variant {other} (see --help)").into()),
        })
    }

    /// Read the committed corpus sidecars: the default (non-code) configuration.
    ///
    /// `filename_partial` queries name files, so the source-code root is excluded
    /// exactly as the lexical screen and the official evaluation exclude it.
    fn load_corpus(root: &Path) -> Result<Vec<Document>, Box<dyn std::error::Error>> {
        let corpus = std::fs::read_to_string(root.join("corpus.jsonl"))?;
        let mut documents = Vec::new();
        for line in corpus.lines().filter(|line| !line.trim().is_empty()) {
            let value: serde_json::Value = serde_json::from_str(line)?;
            let metadata = &value["metadata"];
            let file_class = metadata["file_class"].as_str().unwrap_or_default();
            let rel_path = metadata["relative_path"].as_str().unwrap_or_default();
            if file_class == "source_code" || !rel_path.starts_with("files/documents/") {
                continue;
            }
            documents.push(Document {
                doc_id: value["_id"].as_str().unwrap_or_default().to_string(),
                title: value["title"].as_str().unwrap_or_default().to_string(),
                rel_path: rel_path.to_string(),
                modified: modified_seconds(metadata["modified_at"].as_str().unwrap_or_default()),
            });
        }
        Ok(documents)
    }

    /// Whole UTC seconds of an RFC 3339 timestamp.
    ///
    /// The corpus ships ISO-8601 strings; only the ordering and the whole-second
    /// truncation matter here, so this parses the fields it needs instead of
    /// adding a date library to the workspace.
    fn modified_seconds(timestamp: &str) -> i64 {
        let mut parts = timestamp.split(['-', 'T', ':', 'Z']);
        let year: i64 = parts
            .next()
            .and_then(|value| value.parse().ok())
            .unwrap_or(1970);
        let month: i64 = parts
            .next()
            .and_then(|value| value.parse().ok())
            .unwrap_or(1);
        let day: i64 = parts
            .next()
            .and_then(|value| value.parse().ok())
            .unwrap_or(1);
        let hour: i64 = parts
            .next()
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        let minute: i64 = parts
            .next()
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        let second: i64 = parts
            .next()
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        // Days since the Unix epoch by the civil-from-days algorithm, inverted.
        let days = days_from_civil(year, month, day);
        days * 86_400 + hour * 3600 + minute * 60 + second
    }

    /// Days since 1970-01-01 of a proleptic Gregorian date (Hinnant's algorithm).
    fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
        let year = if month <= 2 { year - 1 } else { year };
        let era = if year >= 0 { year } else { year - 399 } / 400;
        let year_of_era = year - era * 400;
        let shifted_month = (month + 9) % 12;
        let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
        let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
        era * 146_097 + day_of_era - 719_468
    }

    /// Read the fixed `dev` queries of one slice.
    ///
    /// `--slice` accepts a category (`filename_partial`), a language slice (`en`,
    /// `pt`, `cross_lingual`), or `all`. `code_search` queries belong to the
    /// `code_enabled` configuration and are never part of this screen.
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
            if slice != "all"
                && value["category"].as_str() != Some(slice)
                && value["language_slice"].as_str() != Some(slice)
            {
                continue;
            }
            queries.push((
                value["_id"].as_str().unwrap_or_default().to_string(),
                value["text"].as_str().unwrap_or_default().to_string(),
            ));
        }
        Ok(queries)
    }

    /// A disk probe that never refuses a build (the scratch volume is known).
    struct UnlimitedDisk;

    impl DiskSpace for UnlimitedDisk {
        fn free_bytes(&self) -> std::io::Result<u64> {
            Ok(u64::MAX)
        }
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

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn corpus_timestamps_become_whole_seconds() {
            // The evaluation corpus ships ISO-8601; the PoC order uses seconds.
            assert_eq!(modified_seconds("1970-01-01T00:00:00Z"), 0);
            assert_eq!(modified_seconds("2023-11-14T22:13:20Z"), 1_700_000_000);
            assert_eq!(modified_seconds("2024-02-29T12:00:00Z"), 1_709_208_000);
        }
    }
}
