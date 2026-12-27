//! Shared helpers for the `seeky-store` integration tests (SPEC-0006 section
//! 6.1). Every test gets its own temporary directory; no network, no user
//! paths, no sleeps.
#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]

use seeky_core::ChangeSeq;
use seeky_store::{
    EmbeddedUnit, ExternalIndexApplier, FileRecord, OutboxEntry, PassageRecord, Store, StoreConfig,
    StoreError, TestHooks, UnitKind, WriteCommand,
};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub type TestResult = Result<(), Box<dyn std::error::Error>>;

/// One per-test temporary directory.
pub struct TestDir(pub tempfile::TempDir);

impl TestDir {
    pub fn new() -> Result<Self, Box<dyn std::error::Error>> {
        Ok(Self(
            tempfile::Builder::new().prefix("seeky-store-").tempdir()?,
        ))
    }

    pub fn path(&self) -> &Path {
        self.0.path()
    }

    pub fn join(&self, relative: &str) -> PathBuf {
        self.0.path().join(relative)
    }

    pub fn data_dir(&self) -> PathBuf {
        self.0.path().join("data")
    }
}

/// Fixed free space so disk tests never depend on the machine.
pub struct FixedDisk {
    pub free: u64,
}

impl seeky_store::DiskSpace for FixedDisk {
    fn free_bytes(&self) -> std::io::Result<u64> {
        Ok(self.free)
    }
}

pub fn disk() -> Arc<dyn seeky_store::DiskSpace> {
    Arc::new(FixedDisk { free: u64::MAX })
}

pub fn config(test_dir: &TestDir) -> StoreConfig {
    StoreConfig::new(test_dir.data_dir())
}

pub fn open(test_dir: &TestDir) -> Result<Store, StoreError> {
    Store::open(config(test_dir), disk())
}

/// Open with an explicit free-space value (SPEC-0006-R39 tests).
pub fn open_with_free(test_dir: &TestDir, free: u64) -> Result<Store, StoreError> {
    Store::open(config(test_dir), Arc::new(FixedDisk { free }))
}

/// Open with an explicit disk probe, so a test can change free space mid-run.
pub fn open_with_probe(
    test_dir: &TestDir,
    probe: Arc<dyn seeky_store::DiskSpace>,
) -> Result<Store, StoreError> {
    Store::open(config(test_dir), probe)
}

pub fn open_with(test_dir: &TestDir, hooks: TestHooks) -> Result<Store, StoreError> {
    Store::open_with(config(test_dir), disk(), hooks)
}

/// One synthetic file record.
pub fn file_record(root_id: &str, path: &Path, title: &str, content: &str) -> FileRecord {
    FileRecord {
        root_id: root_id.to_string(),
        path: path.to_path_buf(),
        title: title.to_string(),
        ext: path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or("txt")
            .to_ascii_lowercase(),
        size: content.len() as i64,
        modified: 1_700_000_000,
        modified_ns: 1_700_000_000_000_000_000,
        file_key: None,
        language: None,
        doc_context: None,
        lossy_replacements: 0,
        extract_recipe: None,
        content: content.to_string(),
    }
}

/// One passage per non-empty line of `content`.
pub fn passages(content: &str) -> Vec<PassageRecord> {
    content
        .lines()
        .filter(|line| !line.trim().is_empty())
        .enumerate()
        .map(|(ordinal, line)| PassageRecord {
            ordinal: ordinal as i64,
            text: line.trim().to_string(),
            page: None,
            start: 0,
            end: line.len() as i64,
            token_len: None,
            locator: None,
            heading_path: None,
        })
        .collect()
}

/// One embedded unit: the cache preimage plus the vector.
pub fn embedded(unit: seeky_core::UnitRef, input: &str, values: Vec<f32>) -> EmbeddedUnit {
    EmbeddedUnit {
        unit,
        parity_group: "pg-test".to_string(),
        input: input.to_string(),
        values,
    }
}

/// The first non-empty line of `content`, which is what an embedding input
/// derives from in these fixtures.
fn first_line(content: &str) -> String {
    content
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("")
        .to_string()
}

pub fn add_root(store: &Store, path: &Path) -> Result<String, StoreError> {
    store
        .writer()
        .submit(WriteCommand::AddRoot {
            path: path.to_string_lossy().to_string(),
        })?
        .wait()?;
    let snapshot = store.read()?;
    let root = snapshot
        .get_root_by_path(&path.to_string_lossy())?
        .ok_or(StoreError::NotFound(seeky_core::EntityKind::Root))?;
    Ok(root.id)
}

pub fn write_file(
    store: &Store,
    root_id: &str,
    path: &Path,
    title: &str,
    content: &str,
) -> Result<ChangeSeq, StoreError> {
    store
        .writer()
        .submit(WriteCommand::CommitFile {
            file: file_record(root_id, path, title, content),
            passages: passages(content),
            jobs_done: Vec::new(),
        })?
        .wait()
}

pub fn write_file_with_vector(
    store: &Store,
    root_id: &str,
    path: &Path,
    title: &str,
    content: &str,
    embedding: Vec<f32>,
) -> Result<ChangeSeq, StoreError> {
    // SPEC-0007 §4.6: the file commit never embeds; the vector arrives through
    // CommitEmbeddings for the active generation, keyed by its cache preimage.
    let seq = write_file(store, root_id, path, title, content)?;
    write_first_passage_vector(store, root_id, path, &first_line(content), embedding)?;
    Ok(seq)
}

/// The first passage of a file, or `None` when it has no passage.
pub fn first_passage(
    snapshot: &seeky_store::ReadSnapshot,
    file: seeky_core::FileId,
) -> Result<Option<seeky_core::PassageId>, StoreError> {
    Ok(snapshot
        .passages_for_file(file)?
        .first()
        .map(|passage| seeky_core::PassageId(passage.id)))
}

/// Commit the embedding of one file's first passage into the active text
/// generation (the semantic-lane commit of SPEC-0007 §4.6).
pub fn write_first_passage_vector(
    store: &Store,
    root_id: &str,
    path: &Path,
    input: &str,
    embedding: Vec<f32>,
) -> Result<ChangeSeq, StoreError> {
    let (generation, passage) = {
        let snapshot = store.read()?;
        let generation = snapshot
            .text()
            .map(|text| text.generation)
            .ok_or(StoreError::NotFound(seeky_core::EntityKind::Generation))?;
        let file = snapshot
            .file_ids_under_path(root_id, path)?
            .into_iter()
            .next()
            .ok_or(StoreError::NotFound(seeky_core::EntityKind::File))?;
        let passage = first_passage(&snapshot, file)?;
        (generation, passage)
    };
    let Some(passage) = passage else {
        return Err(StoreError::NotFound(seeky_core::EntityKind::Passage));
    };
    store
        .writer()
        .submit(WriteCommand::CommitEmbeddings {
            generation,
            entries: vec![embedded(
                seeky_core::UnitRef::Passage(passage),
                input,
                embedding,
            )],
            jobs_done: Vec::new(),
        })?
        .wait()
}

/// A fake external backend persisted to a file so a killed child process
/// leaves state the parent can inspect (SPEC-0006-R16, R17).
pub struct FakeExternal {
    path: PathBuf,
    applies: Mutex<usize>,
    /// Opens the database read-only at apply time to prove SQLite committed.
    db_path: PathBuf,
    observed_committed: Mutex<bool>,
}

impl FakeExternal {
    pub fn new(path: impl Into<PathBuf>, db_path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            applies: Mutex::new(0),
            db_path: db_path.into(),
            observed_committed: Mutex::new(false),
        }
    }

    pub fn applied_keys(&self) -> Vec<String> {
        read_keys(&self.path)
    }

    pub fn apply_count(&self) -> usize {
        self.applies.lock().map(|count| *count).unwrap_or(0)
    }

    pub fn observed_committed(&self) -> bool {
        self.observed_committed
            .lock()
            .map(|value| *value)
            .unwrap_or(false)
    }

    /// Idempotent set of applied keys on disk.
    fn persist(&self, entries: &[OutboxEntry]) -> Result<(), seeky_core::IndexError> {
        let mut keys = read_keys(&self.path);
        for entry in entries {
            keys.push(format!(
                "{}:{}/{}",
                unit_kind_name(entry.unit_kind),
                entry.unit_id,
                if entry.upsert { "upsert" } else { "delete" }
            ));
        }
        keys.sort();
        keys.dedup();
        std::fs::write(&self.path, keys.join("\n"))
            .map_err(|_| seeky_core::IndexError::Io(std::io::ErrorKind::Other))
    }
}

impl ExternalIndexApplier for FakeExternal {
    fn apply(
        &self,
        _instance_id: i64,
        entries: &[OutboxEntry],
    ) -> Result<(), seeky_core::IndexError> {
        if let Ok(mut count) = self.applies.lock() {
            *count += 1;
        }
        // A file row committed by the same batch must already be visible.
        let visible: i64 = rusqlite::Connection::open_with_flags(
            &self.db_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .and_then(|connection| {
            connection.query_row("SELECT COUNT(*) FROM files", [], |row| row.get(0))
        })
        .map_err(|_| seeky_core::IndexError::Io(std::io::ErrorKind::Other))?;
        if visible > 0
            && let Ok(mut observed) = self.observed_committed.lock()
        {
            *observed = true;
        }
        self.persist(entries)
    }
}

fn unit_kind_name(kind: UnitKind) -> &'static str {
    match kind {
        UnitKind::Passage => "passage",
        UnitKind::Visual => "visual",
    }
}

pub fn read_keys(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .map(|text| {
            text.lines()
                .filter(|line| !line.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Raw connection to the store database for fault injection.
pub fn raw(test_dir: &TestDir) -> rusqlite::Connection {
    rusqlite::Connection::open(test_dir.data_dir().join("seeky.db")).expect("raw sqlite")
}

/// The text channel recipe with an embedding space of `dimension`.
/// Count the status rows anew, for a test that wrote files, vectors, or jobs
/// without the writer (SPEC-0006-R64).
#[allow(dead_code)]
pub fn recount(test_dir: &TestDir, store: Store) -> Result<Store, Box<dyn std::error::Error>> {
    store.shutdown()?;
    raw(test_dir).execute(
        "DELETE FROM store_meta WHERE key = 'status_rows_version'",
        [],
    )?;
    Ok(open(test_dir)?)
}

pub fn semantic_recipe(dimension: u32) -> seeky_core::GenerationRecipe {
    use seeky_core::{
        BackendChoice, ChannelId, GenerationRecipe, Metric, Modality, SpaceRecipe, VectorChoice,
    };
    let defaults = seeky_store::BackendDefaults::default();
    GenerationRecipe {
        format: GenerationRecipe::FORMAT,
        channel: ChannelId::text(),
        space: Some(SpaceRecipe {
            space_id: "test/space".into(),
            model_id: "test/model".into(),
            revision: "r1".into(),
            dimension,
            tokenizer_revision: "t1".into(),
            input_recipe_version: seeky_store::TEXT_INPUT_RECIPE_VERSION,
            parity_group: "pg-test".into(),
            image_preprocessing: None,
        }),
        chunking_key: Some(seeky_store::TEXT_CHUNKING_KEY.to_string()),
        lexical: Some(defaults.lexical),
        filename: Some(defaults.filename),
        vectors: vec![VectorChoice {
            modality: Modality::Text,
            backend: BackendChoice {
                backend: "exact-f32".into(),
                backend_version: 1,
                config: "{}".into(),
            },
            encoding: "f32le".into(),
            metric: Metric::Dot,
        }],
    }
}

/// A lexical-only text recipe with one analyzer variant.
///
/// No embedding space is declared, so the generation is a distinct one even
/// when the as-built generation already serves text: an analyzer change is a
/// new component with its own `build_key` and FTS5 table (SPEC-0006-R23).
pub fn lexical_recipe(analyzer: seeky_store::LexicalAnalyzer) -> seeky_core::GenerationRecipe {
    use seeky_core::{BackendChoice, ChannelId, GenerationRecipe};
    let defaults = seeky_store::BackendDefaults::default();
    GenerationRecipe {
        format: GenerationRecipe::FORMAT,
        channel: ChannelId::text(),
        space: None,
        chunking_key: Some(seeky_store::TEXT_CHUNKING_KEY.to_string()),
        lexical: Some(BackendChoice {
            backend: analyzer.backend_name().to_string(),
            backend_version: 1,
            config: analyzer.config_json(),
        }),
        filename: Some(defaults.filename),
        vectors: Vec::new(),
    }
}

/// An embedded unit for one passage id, keyed by a fixed test preimage.
pub fn vector(unit_id: i64, values: Vec<f32>) -> EmbeddedUnit {
    embedded(
        seeky_core::UnitRef::Passage(seeky_core::PassageId(unit_id)),
        "vector input",
        values,
    )
}

/// Bytes of the first line of a hash for a stable external component name.
pub fn component_location(build_key: &str) -> String {
    format!("components/{build_key}")
}

/// A PoC-shaped database (frozen DDL) with a root, four documents, one chunk
/// each, PoC embedding vectors, and a setting.
pub fn seed_poc(test_dir: &TestDir) -> PathBuf {
    std::fs::create_dir_all(test_dir.data_dir()).unwrap();
    let db_path = test_dir.data_dir().join("seeky.db");
    let ddl = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/poc-v1.sql"
    ))
    .unwrap();
    let connection = rusqlite::Connection::open(&db_path).unwrap();
    connection.execute_batch(&ddl).unwrap();
    connection
        .execute(
            "INSERT INTO roots(id, path, created_at, watch_enabled) VALUES ('root-1', ?1, 1, 1)",
            [test_dir.join("corpus").to_string_lossy().to_string()],
        )
        .unwrap();
    for (index, (name, title, text)) in [
        (
            "renewal.txt",
            "renewal",
            "The contract renewal term is twelve months.",
        ),
        (
            "budget.md",
            "budget",
            "The annual budget covers local search.",
        ),
        (
            "atlas.txt",
            "atlas-notes",
            "Atlas meeting minutes about coffee.",
        ),
        (
            "notice.txt",
            "notice",
            "Either party may give written notice.",
        ),
    ]
    .iter()
    .enumerate()
    {
        let path = test_dir
            .join("corpus")
            .join(name)
            .to_string_lossy()
            .to_string();
        let extension = name.rsplit('.').next().unwrap();
        connection
            .execute(
                "INSERT INTO documents(
                   id, root_id, path, title, ext, size, modified, modified_ns, content, indexed_at
                 ) VALUES (?1, 'root-1', ?2, ?3, ?4, ?5, 1700000000, 1700000000000000000, ?6, 1700000000)",
                rusqlite::params![
                    format!("doc-{index}"),
                    path,
                    title,
                    extension,
                    text.len() as i64,
                    text
                ],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO chunks(doc_id, ord, text, page, start_offset, end_offset)
                 VALUES (?1, 0, ?2, NULL, 0, ?3)",
                rusqlite::params![format!("doc-{index}"), text, text.len() as i64],
            )
            .unwrap();
    }
    connection
        .execute(
            "INSERT INTO embeddings(chunk_id, dim, vector)
             SELECT id, 2, x'0000803f00000040' FROM chunks",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO settings(key, value) VALUES ('backend', 'cpu')",
            [],
        )
        .unwrap();
    db_path
}

/// The PoC lexical query (BM25 over `chunks_fts`).
pub fn poc_bm25(db_path: &Path, query: &str, limit: usize) -> Vec<(i64, f64)> {
    let connection = rusqlite::Connection::open(db_path).unwrap();
    let mut statement = connection
        .prepare(
            "SELECT c.id, bm25(chunks_fts) FROM chunks_fts
             JOIN chunks c ON c.id = chunks_fts.rowid
             WHERE chunks_fts MATCH ? ORDER BY bm25(chunks_fts), c.id LIMIT ?",
        )
        .unwrap();
    statement
        .query_map(rusqlite::params![query, limit as i64], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
}

/// The PoC filename/path query.
pub fn poc_filename(db_path: &Path, query: &str, limit: usize) -> Vec<i64> {
    let mut terms: Vec<String> = Vec::new();
    for token in query.split(|character: char| !character.is_alphanumeric()) {
        let term = token.trim().to_lowercase();
        if term.chars().count() >= 2 && !terms.contains(&term) {
            terms.push(term);
        }
    }
    if terms.is_empty() {
        return Vec::new();
    }
    let connection = rusqlite::Connection::open(db_path).unwrap();
    let mut sql = String::from(
        "SELECT c.id FROM chunks c JOIN documents d ON d.id = c.doc_id
         WHERE c.ord = 0 AND (",
    );
    for (index, _) in terms.iter().enumerate() {
        if index > 0 {
            sql.push_str(" OR ");
        }
        sql.push_str("(instr(lower(d.title), ?) > 0 OR instr(lower(d.path), ?) > 0)");
    }
    sql.push_str(") ORDER BY d.modified DESC, d.title, c.id LIMIT ?");
    let mut values: Vec<String> = Vec::new();
    for term in &terms {
        values.push(term.clone());
        values.push(term.clone());
    }
    let mut statement = connection.prepare(&sql).unwrap();
    let mut parameters: Vec<&dyn rusqlite::ToSql> = values
        .iter()
        .map(|value| value as &dyn rusqlite::ToSql)
        .collect();
    let limit = limit as i64;
    parameters.push(&limit);
    statement
        .query_map(parameters.as_slice(), |row| row.get::<_, i64>(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
}

/// Add an external vector instance to the active text generation, with its
/// component directory and a refreshed manifest. Returns the instance id.
pub fn install_external_vector_instance(
    test_dir: &TestDir,
    store: &Store,
) -> Result<i64, Box<dyn std::error::Error>> {
    let build_key = "a".repeat(64);
    let (generation, space_key) = {
        let connection = raw(test_dir);
        let generation: i64 = connection.query_row(
            "SELECT id FROM generations WHERE channel_id = 'text' AND state = 'active'",
            [],
            |row| row.get(0),
        )?;
        let space_key: String = connection.query_row(
            "SELECT space_key FROM index_instances WHERE kind = 'vector' LIMIT 1",
            [],
            |row| row.get(0),
        )?;
        (generation, space_key)
    };
    let location = component_location(&build_key);
    std::fs::create_dir_all(test_dir.data_dir().join("index").join(&location))?;
    let instance = {
        let connection = raw(test_dir);
        connection.execute(
            "INSERT INTO index_instances(
               kind, modality, backend, backend_version, build_key, space_key, parity_group,
               dimension, encoding, metric, location, state, applied_through, units
             ) VALUES ('vector', 'text', 'fake-external', 1, ?1, ?2, 'pg-test', 4, 'f32le',
                       'dot', ?3, 'ready', 0, 0)",
            rusqlite::params![build_key, space_key, location],
        )?;
        let id = connection.last_insert_rowid();
        connection.execute(
            "INSERT INTO generation_components(generation_id, instance_id) VALUES (?1, ?2)",
            rusqlite::params![generation, id],
        )?;
        id
    };
    // The component file the manifest will checksum.
    std::fs::write(
        test_dir
            .data_dir()
            .join("index")
            .join(&location)
            .join("data.bin"),
        b"external-bytes",
    )?;
    store.refresh_manifests()?;
    Ok(instance)
}

/// Rewrite the manifest file of one generation with an explicit component list.
pub fn write_manifest(
    test_dir: &TestDir,
    generation: i64,
    sections: &[(String, Vec<u8>)],
) -> Result<(), Box<dyn std::error::Error>> {
    let directory = test_dir
        .data_dir()
        .join("index")
        .join(format!("gen-{generation}"));
    std::fs::create_dir_all(&directory)?;
    let components: Vec<serde_json::Value> = sections
        .iter()
        .map(|(build_key, bytes)| {
            serde_json::json!({
                "kind": "vector",
                "modality": "text",
                "backend": "fake-external",
                "backend_version": 1,
                "build_key": build_key,
                "location": format!("components/{build_key}"),
                "applied_through": 0,
                "files": [{
                    "name": "data.bin",
                    "bytes": bytes.len(),
                    "blake3": blake3_hex(bytes),
                }]
            })
        })
        .collect();
    let manifest = serde_json::json!({
        "format": 1,
        "generation_id": generation,
        "channel": "text",
        "recipe_key": "rk",
        "space_key": null,
        "components": components,
    });
    std::fs::write(
        directory.join("GENERATION.json"),
        serde_json::to_vec_pretty(&manifest)?,
    )?;
    Ok(())
}

/// Lowercase hex blake3 of `bytes`, exactly as the store computes it.
pub fn blake3_hex(bytes: &[u8]) -> String {
    seeky_store::blake3_hex(bytes)
}

/// Lexical hits through the trait for the words of `words`, the start of each
/// one searched, with the PoC's `bm25()` sign (smaller is better).
pub fn lexical_bm25(
    snapshot: &seeky_store::ReadSnapshot,
    words: &str,
    limit: usize,
) -> Result<Vec<(i64, f64)>, StoreError> {
    let Some(index) = snapshot.lexical()? else {
        return Ok(Vec::new());
    };
    let query = seeky_core::LexicalQuery::of_words(words, seeky_core::WordStart::Typing);
    let answer = index
        .search(&query, seeky_core::UnitFilter::All, limit)
        .map_err(StoreError::Index)?;
    Ok(answer
        .passages
        .into_iter()
        .map(|hit| (hit.unit.0, -(hit.score as f64)))
        .collect())
}

/// Lexical passage IDs through the trait.
pub fn lexical_ids(
    snapshot: &seeky_store::ReadSnapshot,
    words: &str,
    limit: usize,
) -> Result<Vec<i64>, StoreError> {
    Ok(lexical_bm25(snapshot, words, limit)?
        .into_iter()
        .map(|(id, _)| id)
        .collect())
}

/// Filename hits through the trait, in the backend's order.
pub fn filename_hits(
    snapshot: &seeky_store::ReadSnapshot,
    query: &str,
    limit: usize,
) -> Result<Vec<seeky_core::NameHit>, StoreError> {
    let Some(index) = snapshot.filename()? else {
        return Ok(Vec::new());
    };
    index
        .search(
            &seeky_core::FilenameQuery::substring(query),
            seeky_core::UnitFilter::All,
            limit,
        )
        .map(|answer| answer.files)
        .map_err(StoreError::Index)
}

/// Filename hits as file IDs.
pub fn filename_file_ids(
    snapshot: &seeky_store::ReadSnapshot,
    query: &str,
    limit: usize,
) -> Result<Vec<i64>, StoreError> {
    Ok(filename_hits(snapshot, query, limit)?
        .into_iter()
        .map(|hit| hit.file.0)
        .collect())
}

/// The first passages of the filename hits; a file without one is left out.
pub fn filename_passage_ids(
    snapshot: &seeky_store::ReadSnapshot,
    query: &str,
    limit: usize,
) -> Result<Vec<i64>, StoreError> {
    Ok(filename_hits(snapshot, query, limit)?
        .into_iter()
        .filter_map(|hit| hit.unit.passage())
        .map(|passage| passage.0)
        .collect())
}

/// Dense hits of the text instance through the trait.
pub fn vector_hits(
    snapshot: &seeky_store::ReadSnapshot,
    values: &[f32],
    limit: usize,
) -> Result<Vec<(i64, f32)>, StoreError> {
    let Some(index) = snapshot.vector(seeky_core::Modality::Text)? else {
        return Ok(Vec::new());
    };
    let query = seeky_core::QueryVector {
        space_key: index.space().space_key.as_str(),
        values,
    };
    let hits = index
        .search(&query, seeky_core::UnitFilter::All, limit)
        .map_err(StoreError::Index)?;
    Ok(hits
        .into_iter()
        .map(|hit| (hit.unit.id(), hit.score))
        .collect())
}

/// Overwrite the root page of `table`, as a bad sector would.
pub fn damage_table(dir: &TestDir, table: &str) -> TestResult {
    let (page, size): (u64, u64) = {
        let connection = raw(dir);
        connection.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        let page: i64 = connection.query_row(
            "SELECT rootpage FROM sqlite_master WHERE name = ?1",
            [table],
            |row| row.get(0),
        )?;
        let size: i64 = connection.query_row("PRAGMA page_size", [], |row| row.get(0))?;
        (page.try_into()?, size.try_into()?)
    };
    let path = dir.data_dir().join("seeky.db");
    let mut bytes = std::fs::read(&path)?;
    let start = usize::try_from((page - 1) * size)?;
    bytes[start..start + usize::try_from(size)?].fill(0xFF);
    std::fs::write(&path, &bytes)?;
    Ok(())
}
