//! Large-index harness: write a synthetic store and time the reads the desktop
//! waits for (plan `2026-12-22-large-index-responsiveness`).
//!
//! ```text
//! cargo run --release -p seeky-store --example large_store -- build <data-dir> [--passages 4588446]
//! cargo run --release -p seeky-store --example large_store -- measure <data-dir> [--unclean]
//! cargo run --release -p seeky-store --example large_store -- write <data-dir>
//! cargo run --release -p seeky-store --example large_store -- lanes <data-dir>
//! cargo run --release -p seeky-store --example large_store -- search <data-dir>
//! ```
//!
//! `build` creates the schema and the generation through [`Store`], then fills
//! the tables directly, because the writer would take hours at this size. The
//! shape is five roots of very different sizes, one of them mostly unembedded.
//! Text is random words from a fixed seed; no user data is involved. Every file
//! also has the coverage row and the jobs a real one has, one in twelve is
//! partial, and [`skipped_files`] more were skipped with nothing to index.
//!
//! `measure` opens the store, times each status read, and shuts down.
//! `--unclean` first deletes the clean-shutdown stamp, as a kill would leave
//! it. The `seeky::startup` lines name each phase of the open.
//!
//! `write` indexes and embeds small files as the lanes do: first alone, for the
//! throughput of the writer, then while the status is read over and over. It
//! removes its files at the end.
//!
//! `lanes` times each read that the lanes make to choose a job and to prepare a
//! batch, with the backlog of the store.
//!
//! `search` times the reads of one search, with the depths of the application.
//! First, once: the vector index is opened and read, and the table of names is
//! loaded. Then 5 rounds to warm up and 50 that are timed, each with other
//! words of the vocabulary and another unit vector from a fixed seed, and each
//! read on a snapshot of its own, whose opening is not timed:
//!
//! - the vectors, with the files and text hashes of the passages, which the
//!   join of equal passages reads;
//! - the full text for two, three, and four words, with the same: once for any
//!   words of the vocabulary, once for words that are in few passages, as the
//!   words are that a person types. No word has a plural here, so the words are
//!   searched whole: a real word is searched by its start only without one;
//! - one query of the table of names, with the words of the last one;
//! - what the score reads of the candidates of these lists: their places, and
//!   the counts of the four words in passages, files, and names;
//! - the texts of the candidates.
//!
//! The cut of a list itself is in `seeky-search` and is not run: the candidates
//! are the first of each list.
//!
//! What the store does not represent: a real vocabulary, fragmentation left by
//! months of edits, or a slow disk.
#![allow(clippy::print_stdout, clippy::print_stderr)]

use rusqlite::{Connection, params};
use seeky_core::{
    Bm25Parameters, ChangeSeq, ChannelId, Coverage, FileId, FilenameQuery, GenerationId,
    GenerationRecipe, Hydration, JobTrigger, Lane, LexicalQuery, Metric, Modality, NewJob,
    PassageId, QueryVector, RankingConfig, RelPath, SpaceRecipe, UnitFilter, UnitRef, VectorChange,
    VectorChoice, VectorIndexWriter, VectorSpace, WordStart,
};
use seeky_store::{
    BackendDefaults, EmbedRequest, EmbeddedUnit, FileRecord, FlatInt8MmapVectorWriter,
    PassageRecord, ReadSnapshot, Store, StoreConfig, VolumeDiskSpace, WriteCommand,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

type AnyResult<T> = Result<T, Box<dyn std::error::Error>>;

const DIMENSION: u32 = 384;
const DEFAULT_PASSAGES: u64 = 4_588_446;
/// `(files, embedded, passages)` per root, for [`DEFAULT_PASSAGES`].
const SHAPE: [(u64, u64, u64); 5] = [
    (137, 20_875, 20_899),
    (5_053, 211_655, 211_745),
    (7_452, 388_387, 393_377),
    (11_289, 6_466, 90_817),
    (109_239, 3_543_911, 3_871_608),
];
/// Distinct passage texts; compressed once and reused.
const TEXTS: usize = 20_000;
const WORDS_PER_TEXT: usize = 200;
const VOCABULARY: f64 = 400_000.0;
/// Rows buffered before one SQLite commit and one vector segment.
const BATCH: usize = 16_384;

fn main() {
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .init();
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let result = match arguments.first().map(String::as_str) {
        Some("build") => build_command(&arguments[1..]),
        Some("measure") => measure_command(&arguments[1..]),
        Some("write") => write_command(&arguments[1..]),
        Some("lanes") => lanes_command(&arguments[1..]),
        Some("search") => search_command(&arguments[1..]),
        _ => Err("usage: large_store build|measure|write|lanes|search <data-dir> [options]".into()),
    };
    if let Err(error) = result {
        eprintln!("large_store: {error}");
        std::process::exit(1);
    }
}

/// xorshift64*: deterministic, and good enough for filler data.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1_u64 << 53) as f64
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.unit() * bound as f64) as usize
    }
}

/// A word of the vocabulary. Log-uniform ranks approximate a Zipf vocabulary.
fn word(random: &mut Random) -> String {
    word_from(random, 1.0)
}

/// A word of the vocabulary of at least the rank `first`.
fn word_from(random: &mut Random, first: f64) -> String {
    let rank = (first.ln() + random.unit() * (VOCABULARY / first).ln()).exp() as u64;
    format!("w{rank:x}")
}

struct Texts {
    plain: Vec<String>,
    compressed: Vec<Vec<u8>>,
    vectors: Vec<Vec<f32>>,
    encoded: Vec<Vec<u8>>,
}

impl Texts {
    fn new(random: &mut Random) -> AnyResult<Self> {
        let mut texts = Self {
            plain: Vec::with_capacity(TEXTS),
            compressed: Vec::with_capacity(TEXTS),
            vectors: Vec::with_capacity(TEXTS),
            encoded: Vec::with_capacity(TEXTS),
        };
        for _ in 0..TEXTS {
            let mut plain = String::new();
            for _ in 0..WORDS_PER_TEXT {
                plain.push_str(&word(random));
                plain.push(' ');
            }
            let (vector, encoded) = random_vector(random);
            texts
                .compressed
                .push(zstd::bulk::compress(plain.as_bytes(), 3)?);
            texts.encoded.push(encoded);
            texts.plain.push(plain);
            texts.vectors.push(vector);
        }
        Ok(texts)
    }
}

/// One vector and its `f16` cache encoding, drawn as small normal half floats.
fn random_vector(random: &mut Random) -> (Vec<f32>, Vec<u8>) {
    let mut values = Vec::with_capacity(DIMENSION as usize);
    let mut encoded = Vec::with_capacity(DIMENSION as usize * 2);
    for _ in 0..DIMENSION {
        let bits = random.next();
        let sign = (bits & 1) as u16;
        let exponent = 6 + (bits >> 1 & 3) as u16;
        let mantissa = (bits >> 3 & 0x3FF) as u16;
        encoded.extend_from_slice(&(sign << 15 | exponent << 10 | mantissa).to_le_bytes());
        let magnitude = (1.0 + f32::from(mantissa) / 1024.0) * 2_f32.powi(i32::from(exponent) - 15);
        values.push(if sign == 1 { -magnitude } else { magnitude });
    }
    (values, encoded)
}

fn recipe() -> GenerationRecipe {
    let defaults = BackendDefaults::default();
    GenerationRecipe {
        format: GenerationRecipe::FORMAT,
        channel: ChannelId::text(),
        space: Some(SpaceRecipe {
            space_id: "synthetic/space".into(),
            model_id: "synthetic/model".into(),
            revision: "r1".into(),
            dimension: DIMENSION,
            tokenizer_revision: "t1".into(),
            input_recipe_version: seeky_store::TEXT_INPUT_RECIPE_VERSION,
            parity_group: "pg-synthetic".into(),
            image_preprocessing: None,
        }),
        chunking_key: Some(seeky_store::TEXT_CHUNKING_KEY.to_string()),
        lexical: Some(defaults.lexical),
        filename: Some(defaults.filename),
        vectors: vec![VectorChoice {
            modality: Modality::Text,
            backend: defaults.vector,
            encoding: "int8".into(),
            metric: Metric::Dot,
        }],
    }
}

/// Files per root with a long-tailed passage count that sums to `passages`.
fn passages_per_file(random: &mut Random, files: u64, passages: u64) -> Vec<u64> {
    let weights: Vec<f64> = (0..files)
        .map(|_| (-(1.0 - random.unit()).ln()).powi(3))
        .collect();
    let total: f64 = weights.iter().sum();
    let mut counts: Vec<u64> = weights
        .iter()
        .map(|weight| ((weight / total * passages as f64) as u64).max(1))
        .collect();
    let mut sum: u64 = counts.iter().sum();
    let mut index = 0;
    while sum != passages {
        if sum < passages {
            counts[index] += 1;
            sum += 1;
        } else if counts[index] > 1 {
            counts[index] -= 1;
            sum -= 1;
        }
        index = (index + 1) % counts.len();
    }
    counts
}

fn option(arguments: &[String], name: &str) -> Option<String> {
    let index = arguments.iter().position(|value| value == name)?;
    arguments.get(index + 1).cloned()
}

struct Target {
    generation: i64,
    chunking: i64,
    lexical: i64,
    vector: i64,
    location: String,
    space: VectorSpace,
}

fn target(connection: &Connection) -> AnyResult<Target> {
    let (generation, chunking, space_key) = connection.query_row(
        "SELECT id, chunking_id, space_key FROM generations
         WHERE channel_id = 'text' AND state = 'active'",
        [],
        |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
            ))
        },
    )?;
    let instance = |kind: &str| -> AnyResult<(i64, String)> {
        Ok(connection.query_row(
            "SELECT i.id, i.location FROM index_instances i
             JOIN generation_components gc ON gc.instance_id = i.id
             WHERE gc.generation_id = ?1 AND i.kind = ?2",
            params![generation, kind],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?)
    };
    let (lexical, _) = instance("lexical")?;
    let (vector, location) = instance("vector")?;
    Ok(Target {
        generation,
        chunking,
        lexical,
        vector,
        location,
        space: VectorSpace {
            space_key,
            parity_group: "pg-synthetic".into(),
            modality: Modality::Text,
            dimension: DIMENSION,
            encoding: "int8".into(),
            metric: Metric::Dot,
        },
    })
}

fn build_command(arguments: &[String]) -> AnyResult<()> {
    let data_dir = Path::new(arguments.first().ok_or("missing <data-dir>")?);
    if data_dir.exists() {
        return Err("the data directory already exists".into());
    }
    let passages: u64 = option(arguments, "--passages").map_or(Ok(DEFAULT_PASSAGES), |value| {
        value.parse().map_err(|_| "bad --passages")
    })?;
    let ratio = passages as f64 / DEFAULT_PASSAGES as f64;
    let scale = |value: u64| ((value as f64 * ratio).round() as u64).max(1);

    let store = Store::open(
        StoreConfig::new(data_dir),
        Arc::new(VolumeDiskSpace::new(data_dir)),
    )?;
    store.ensure_text_generation(recipe())?;
    store.shutdown()?;

    let started = Instant::now();
    let mut random = Random(0x5EEC_4A11_0000_0001);
    let texts = Texts::new(&mut random)?;
    let connection = Connection::open(data_dir.join("seeky.db"))?;
    connection.execute_batch(
        "PRAGMA synchronous=OFF; PRAGMA journal_mode=OFF; PRAGMA cache_size=-6000000;
         PRAGMA foreign_keys=OFF; PRAGMA locking_mode=EXCLUSIVE;",
    )?;
    let target = target(&connection)?;
    let component = data_dir.join("index").join(&target.location);
    let mut vectors = FlatInt8MmapVectorWriter::open(&component, &target.space)?;
    let commit_seq: i64 = connection.query_row(
        "SELECT CAST(value AS INTEGER) FROM store_meta WHERE key = 'commit_seq'",
        [],
        |row| row.get(0),
    )?;
    let applied = ChangeSeq(u64::try_from(commit_seq)?);

    let (mut file_id, mut passage_id, mut embedded_total) = (0_i64, 0_i64, 0_i64);
    for (index, (files, embedded, total)) in SHAPE.into_iter().enumerate() {
        let root_id = format!("{index:064x}");
        let root_path = data_dir.with_extension("missing").join(format!("r{index}"));
        connection.execute(
            "INSERT INTO roots(id, path, created_at, watch_enabled) VALUES (?1, ?2, 0, 0)",
            params![root_id, root_path.to_string_lossy()],
        )?;
        let counts = passages_per_file(&mut random, scale(files), scale(total).max(scale(files)));
        let mut remaining = scale(embedded);
        let mut pending: Vec<(i64, i64, usize)> = Vec::with_capacity(BATCH);
        connection.execute_batch("BEGIN")?;
        for (position, count) in counts.into_iter().enumerate() {
            file_id += 1;
            let has_vectors = count <= remaining;
            if has_vectors {
                remaining -= count;
            }
            insert_file(
                &connection,
                &target,
                file_id,
                &root_id,
                &root_path,
                position,
                has_vectors,
            )?;
            for ordinal in 0..i64::try_from(count)? {
                passage_id += 1;
                let text = random.below(TEXTS);
                insert_passage(
                    &connection,
                    &target,
                    &texts,
                    passage_id,
                    file_id,
                    ordinal,
                    text,
                )?;
                if has_vectors {
                    insert_vector(&connection, &target, &texts, passage_id, text)?;
                    embedded_total += 1;
                    pending.push((passage_id, file_id, text));
                }
            }
            if pending.len() >= BATCH {
                flush(&mut vectors, &target, &texts, &mut pending, applied)?;
                connection.execute_batch("COMMIT; BEGIN")?;
            }
        }
        flush(&mut vectors, &target, &texts, &mut pending, applied)?;
        for position in 0..skipped_files(scale(files)) {
            file_id += 1;
            insert_skipped_file(&connection, file_id, &root_id, &root_path, position)?;
        }
        connection.execute_batch("COMMIT")?;
        println!(
            "{:>5}s root {index}: files={file_id} passages={passage_id} embedded={embedded_total}",
            started.elapsed().as_secs()
        );
    }
    connection.execute(
        "UPDATE index_instances SET units = CASE kind WHEN 'vector' THEN ?1
           WHEN 'lexical' THEN ?2 ELSE ?3 END,
           applied_through = CASE kind WHEN 'vector' THEN ?4 ELSE applied_through END",
        params![embedded_total, passage_id, file_id, commit_seq],
    )?;
    connection.execute(
        "INSERT OR REPLACE INTO store_meta(key, value) VALUES ('passage_id_high', ?1)",
        [passage_id.to_string()],
    )?;
    // The harness measures reads; the lanes must not chase files that do not exist.
    connection.execute(
        "INSERT OR REPLACE INTO settings(key, value) VALUES ('index.paused', '1')",
        [],
    )?;
    connection.execute_batch("PRAGMA locking_mode=NORMAL; PRAGMA journal_mode=WAL;")?;
    drop(connection);
    drop(vectors);
    // `applied_through` moved, so the manifest an open verifies is rewritten.
    let store = Store::open(
        StoreConfig::new(data_dir),
        Arc::new(VolumeDiskSpace::new(data_dir)),
    )?;
    store.rebuild_invalid_instances()?;
    store.refresh_manifests()?;
    store.warm_high_df();
    store.shutdown()?;
    println!(
        "built files={file_id} passages={passage_id} embedded={embedded_total} database_mb={} in {}s",
        std::fs::metadata(data_dir.join("seeky.db"))?.len() >> 20,
        started.elapsed().as_secs()
    );
    Ok(())
}

/// Files without a passage per root: one for every five with some, the share of
/// a real index of 24,000 files.
fn skipped_files(files: u64) -> usize {
    usize::try_from(files / 5).unwrap_or(0)
}

fn insert_file(
    connection: &Connection,
    target: &Target,
    file_id: i64,
    root_id: &str,
    root_path: &Path,
    position: usize,
    has_vectors: bool,
) -> AnyResult<()> {
    let rel_path = insert_file_row(
        connection, file_id, root_id, root_path, position, "document",
    )?;
    let partial = position.is_multiple_of(12);
    insert_coverage(connection, file_id, partial.then_some("char_budget"))?;
    if position % 10 == 1 {
        connection
            .prepare_cached(
                "INSERT INTO ocr_files(file_id, engine_id, engine_revision, preprocessing_version,
                   outcome, pages_total, pages_ocred, updated_at)
                 VALUES (?1, 'synthetic', 'r1', 1, 'ocred', 1, 1, 0)",
            )?
            .execute([file_id])?;
    }
    insert_job(connection, root_id, &rel_path, "fast", 0, "done", None)?;
    let state = if has_vectors { "done" } else { "pending" };
    insert_job(
        connection,
        root_id,
        &rel_path,
        "semantic",
        target.generation,
        state,
        None,
    )
}

/// A file the fast lane skipped: it has a name and no passage.
fn insert_skipped_file(
    connection: &Connection,
    file_id: i64,
    root_id: &str,
    root_path: &Path,
    position: usize,
) -> AnyResult<()> {
    let rel_path = insert_file_row(connection, file_id, root_id, root_path, position, "skipped")?;
    insert_coverage(connection, file_id, Some("hard_skip"))?;
    let reason = ["image_only", "corrupt", "empty", "encrypted"][position % 4];
    insert_job(
        connection,
        root_id,
        &rel_path,
        "fast",
        0,
        "skipped",
        Some(reason),
    )
}

fn insert_file_row(
    connection: &Connection,
    file_id: i64,
    root_id: &str,
    root_path: &Path,
    position: usize,
    stem: &str,
) -> AnyResult<String> {
    let rel_path = format!(
        "folder-{:04}/sub-{:03}/{stem:0>52}-{position}.pdf",
        position % 997,
        position % 89,
    );
    connection
        .prepare_cached(
            "INSERT INTO files(id, doc_id, root_id, rel_path, path, title, ext, size, modified,
               modified_ns, indexed_at, doc_context)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pdf', 4096, 0, 0, 0, ?7)",
        )?
        .execute(params![
            file_id,
            format!("{file_id:064x}"),
            root_id,
            rel_path,
            root_path.join(&rel_path).to_string_lossy(),
            format!("{stem} title {position}"),
            "x".repeat(51),
        ])?;
    Ok(rel_path)
}

/// The extraction coverage row; `partial` names why it is incomplete.
fn insert_coverage(connection: &Connection, file_id: i64, partial: Option<&str>) -> AnyResult<()> {
    connection
        .prepare_cached(
            "INSERT INTO file_coverage(file_id, complete, reason, updated_at)
             VALUES (?1, ?2, ?3, 0)",
        )?
        .execute(params![file_id, partial.is_none(), partial])?;
    Ok(())
}

fn insert_job(
    connection: &Connection,
    root_id: &str,
    rel_path: &str,
    lane: &str,
    generation: i64,
    state: &str,
    reason: Option<&str>,
) -> AnyResult<()> {
    connection
        .prepare_cached(
            "INSERT INTO jobs(root_id, rel_path, lane, generation_id, state, trigger, priority,
               last_error_kind, enqueued_at) VALUES (?1, ?2, ?3, ?4, ?5, 'BulkScan', 3, ?6, 0)",
        )?
        .execute(params![root_id, rel_path, lane, generation, state, reason])?;
    Ok(())
}

fn insert_passage(
    connection: &Connection,
    target: &Target,
    texts: &Texts,
    passage_id: i64,
    file_id: i64,
    ordinal: i64,
    text: usize,
) -> AnyResult<()> {
    connection
        .prepare_cached(
            "INSERT INTO passages(id, file_id, chunking_id, ordinal, text_zstd, start_offset,
               end_offset, page, locator, text_hash)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        )?
        .execute(params![
            passage_id,
            file_id,
            target.chunking,
            ordinal,
            texts.compressed[text],
            ordinal * 900,
            ordinal * 900 + 1_000,
            ordinal / 3,
            r#"{"kind":"page","page":1}"#,
            embed_key(passage_id),
        ])?;
    connection
        .prepare_cached(&format!(
            "INSERT INTO lexical_fts_{}(rowid, text) VALUES (?1, ?2)",
            target.lexical
        ))?
        .execute(params![passage_id, texts.plain[text]])?;
    Ok(())
}

fn embed_key(passage_id: i64) -> Vec<u8> {
    let mut random = Random(passage_id as u64 ^ 0x9E37_79B9_7F4A_7C15);
    (0..4).flat_map(|_| random.next().to_le_bytes()).collect()
}

fn insert_vector(
    connection: &Connection,
    target: &Target,
    texts: &Texts,
    passage_id: i64,
    text: usize,
) -> AnyResult<()> {
    let key = embed_key(passage_id);
    connection
        .prepare_cached(
            "INSERT INTO vector_entries(instance_id, unit_kind, unit_id, embed_key)
             VALUES (?1, 'passage', ?2, ?3)",
        )?
        .execute(params![target.vector, passage_id, key])?;
    connection
        .prepare_cached(
            "INSERT INTO embedding_cache(space_key, embed_key, encoding, dimension, vector,
               created_at) VALUES (?1, ?2, 'f16le', ?3, ?4, 0)",
        )?
        .execute(params![
            target.space.space_key,
            key,
            DIMENSION,
            texts.encoded[text]
        ])?;
    Ok(())
}

fn flush(
    writer: &mut FlatInt8MmapVectorWriter,
    target: &Target,
    texts: &Texts,
    pending: &mut Vec<(i64, i64, usize)>,
    applied: ChangeSeq,
) -> AnyResult<()> {
    if pending.is_empty() {
        return Ok(());
    }
    let changes: Vec<VectorChange<'_>> = pending
        .iter()
        .map(|(passage, file, text)| VectorChange::Upsert {
            unit: UnitRef::Passage(PassageId(*passage)),
            file: FileId(*file),
            space_key: &target.space.space_key,
            values: &texts.vectors[*text],
            parity_group: &target.space.parity_group,
        })
        .collect();
    writer.apply(&changes)?;
    writer.commit(applied)?;
    pending.clear();
    Ok(())
}

fn measure_command(arguments: &[String]) -> AnyResult<()> {
    let data_dir = Path::new(arguments.first().ok_or("missing <data-dir>")?);
    let unclean = arguments.iter().any(|value| value == "--unclean");
    if unclean {
        let _ = std::fs::remove_file(data_dir.join(".clean-shutdown"));
    }
    let started = Instant::now();
    let store = Store::open(
        StoreConfig::new(data_dir),
        Arc::new(VolumeDiskSpace::new(data_dir)),
    )?;
    println!(
        "open ({}): {:.0} ms",
        if unclean { "unclean" } else { "clean" },
        started.elapsed().as_secs_f64() * 1_000.0
    );
    time("list_roots", || Ok(store.read()?.list_roots()?.len()))?;
    time("counts", || Ok(store.read()?.counts()?.chunks as usize))?;
    time("job_counts", || Ok(store.read()?.job_counts()?.len()))?;
    time("job_backlog", || Ok(store.read()?.job_backlog()?.len()))?;
    time("queued_since", || {
        Ok(store.read()?.queued_since_ms()?.map_or(0, |_| 1))
    })?;
    time("coverage", || Ok(store.read()?.coverage()?.len()))?;
    time("root_coverage", || Ok(store.root_coverage()?.len()))?;
    let started = Instant::now();
    store.shutdown()?;
    println!(
        "shutdown: {:.0} ms",
        started.elapsed().as_secs_f64() * 1_000.0
    );
    Ok(())
}

fn time(name: &str, mut run: impl FnMut() -> AnyResult<usize>) -> AnyResult<()> {
    let mut samples = Vec::with_capacity(5);
    let mut result = 0;
    for _ in 0..5 {
        let started = Instant::now();
        result = run()?;
        samples.push(format!("{:.1}", started.elapsed().as_secs_f64() * 1_000.0));
    }
    println!("{name}: {} ms (result {result})", samples.join(", "));
    Ok(())
}

/// Passages of each file that `write` indexes: the mean of the store.
const WRITTEN_PASSAGES: usize = 34;
const WRITTEN_CHUNKS: usize = 10;
const FILES_PER_CHUNK: usize = 100;
const STATUS_READS: usize = 100;
const STATUS_TIME: Duration = Duration::from_secs(60);

/// Indexes files one after the other, as the two lanes do.
struct Load<'a> {
    store: &'a Store,
    texts: &'a Texts,
    root_id: String,
    root_path: PathBuf,
    generation: GenerationId,
    written: usize,
}

impl<'a> Load<'a> {
    fn new(store: &'a Store, texts: &'a Texts, root_path: PathBuf) -> AnyResult<Self> {
        store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: root_path.to_string_lossy().into_owned(),
            })?
            .wait()?;
        let snapshot = store.read()?;
        Ok(Self {
            store,
            texts,
            root_id: snapshot
                .get_root_by_path(&root_path.to_string_lossy())?
                .ok_or("the root was not added")?
                .id,
            root_path,
            generation: snapshot.text().ok_or("no text generation")?.generation,
            written: 0,
        })
    }

    fn write_file(&mut self) -> AnyResult<()> {
        let position = self.written;
        self.written += 1;
        let rel_path = format!("folder-{:03}/written-{position}.txt", position % 100);
        let text = |ordinal: usize| (position * WRITTEN_PASSAGES + ordinal) % TEXTS;
        let job = |lane, generation| NewJob {
            root_id: self.root_id.clone(),
            rel_path: RelPath::from(rel_path.as_str()),
            lane,
            trigger: JobTrigger::BulkScan,
            priority: 3,
            generation,
            enqueued_at_ms: 1,
        };
        let writer = self.store.writer();
        writer
            .submit(WriteCommand::EnqueueJobs(vec![
                job(Lane::Fast, GenerationId(0)),
                job(Lane::Semantic, self.generation),
            ]))?
            .wait()?;
        let snapshot = self.store.read()?;
        let job_id = |lane, generation| -> AnyResult<_> {
            Ok(snapshot
                .job_row(&self.root_id, &rel_path, lane, generation)?
                .ok_or("the job was not queued")?
                .id)
        };
        let fast = job_id(Lane::Fast, GenerationId(0))?;
        let semantic = job_id(Lane::Semantic, self.generation)?;
        drop(snapshot);
        writer
            .submit(WriteCommand::CommitFileWithCoverage {
                file: self.file(&rel_path),
                passages: (0..WRITTEN_PASSAGES)
                    .map(|ordinal| passage(ordinal, &self.texts.plain[text(ordinal)]))
                    .collect(),
                coverage: Coverage::complete(),
                pending_job: Some(fast),
                jobs_done: vec![fast],
            })?
            .wait()?;
        let snapshot = self.store.read()?;
        let file = snapshot
            .file_id_by_rel_path(&self.root_id, &rel_path)?
            .ok_or("the file was not committed")?;
        let stored = snapshot.passages_for_file(file)?;
        drop(snapshot);
        writer
            .submit(WriteCommand::CommitEmbeddings {
                generation: self.generation,
                entries: stored
                    .into_iter()
                    .enumerate()
                    .map(|(ordinal, passage)| EmbeddedUnit {
                        unit: UnitRef::Passage(PassageId(passage.id)),
                        parity_group: "pg-synthetic".into(),
                        // Unlike any text of the store, so that the cache misses.
                        input: format!("{position} {ordinal} {}", passage.text),
                        values: self.texts.vectors[text(ordinal)].clone(),
                    })
                    .collect(),
                jobs_done: vec![semantic],
            })?
            .wait()?;
        Ok(())
    }

    fn file(&self, rel_path: &str) -> FileRecord {
        FileRecord {
            root_id: self.root_id.clone(),
            path: self.root_path.join(rel_path),
            title: rel_path.into(),
            ext: "txt".into(),
            size: 4_096,
            modified: 0,
            modified_ns: 0,
            file_key: None,
            language: None,
            doc_context: None,
            lossy_replacements: 0,
            extract_recipe: None,
            content: rel_path.into(),
        }
    }
}

fn passage(ordinal: usize, text: &str) -> PassageRecord {
    PassageRecord {
        ordinal: ordinal as i64,
        text: text.into(),
        page: None,
        start: ordinal as i64 * 900,
        end: ordinal as i64 * 900 + 1_000,
        token_len: None,
        locator: None,
        heading_path: None,
    }
}

/// What the desktop asks for every two seconds, and the totals of Settings.
fn status_read(store: &Store) -> AnyResult<()> {
    let snapshot = store.read()?;
    snapshot.job_backlog()?;
    snapshot.queued_since_ms()?;
    snapshot.coverage()?;
    snapshot.counts()?;
    drop(snapshot);
    store.root_coverage()?;
    Ok(())
}

fn write_command(arguments: &[String]) -> AnyResult<()> {
    let data_dir = Path::new(arguments.first().ok_or("missing <data-dir>")?);
    let texts = Texts::new(&mut Random(0x5EEC_4A11_0000_0002))?;
    let store = Store::open(
        StoreConfig::new(data_dir),
        Arc::new(VolumeDiskSpace::new(data_dir)),
    )?;
    let root_path = data_dir.with_extension("missing").join("written");
    let mut load = Load::new(&store, &texts, root_path)?;
    for _ in 0..FILES_PER_CHUNK {
        load.write_file()?;
    }
    let mut rates = Vec::with_capacity(WRITTEN_CHUNKS);
    for _ in 0..WRITTEN_CHUNKS {
        let started = Instant::now();
        for _ in 0..FILES_PER_CHUNK {
            load.write_file()?;
        }
        rates.push(FILES_PER_CHUNK as f64 / started.elapsed().as_secs_f64());
    }
    print_rate("files per second, alone", &rates);

    let stop = AtomicBool::new(false);
    let mut reads = std::thread::scope(|scope| -> AnyResult<Vec<f64>> {
        let reader = scope.spawn(|| {
            let started = Instant::now();
            let mut reads = Vec::with_capacity(STATUS_READS);
            while reads.len() < STATUS_READS && started.elapsed() < STATUS_TIME {
                let read = Instant::now();
                if let Err(error) = status_read(&store) {
                    eprintln!("status read: {error}");
                    break;
                }
                reads.push(read.elapsed().as_secs_f64() * 1_000.0);
                std::thread::sleep(Duration::from_millis(50));
            }
            stop.store(true, Ordering::SeqCst);
            reads
        });
        let (first, started) = (load.written, Instant::now());
        while !stop.load(Ordering::SeqCst) {
            load.write_file()?;
        }
        print_rate(
            "files per second, with status reads",
            &[(load.written - first) as f64 / started.elapsed().as_secs_f64()],
        );
        reader.join().map_err(|_| "the reader panicked".into())
    })?;
    reads.sort_by(f64::total_cmp);
    if let Some(last) = reads.len().checked_sub(1) {
        println!(
            "status read while writing: p50 {:.1} ms, p95 {:.1} ms, max {:.1} ms ({} reads)",
            reads[last / 2],
            reads[last * 95 / 100],
            reads[last],
            reads.len()
        );
    }
    let root_id = load.root_id.clone();
    store
        .writer()
        .submit(WriteCommand::RemoveRoot { id: root_id })?
        .wait()?;
    store.shutdown()?;
    Ok(())
}

/// Mean with its 95 % confidence interval (Student's t for ten samples).
/// The reads of one pass of the lanes, as `seeky-engine` makes them: the window
/// of its scheduler, and the most companions that one batch asks for.
fn lanes_command(arguments: &[String]) -> AnyResult<()> {
    const WINDOW: usize = 64;
    const COMPANIONS: usize = 256;
    const AGING_MS: i64 = 60_000;
    let data_dir = Path::new(arguments.first().ok_or("missing <data-dir>")?);
    let store = Store::open(
        StoreConfig::new(data_dir),
        Arc::new(VolumeDiskSpace::new(data_dir)),
    )?;
    let snapshot = store.read()?;
    let now = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_millis(),
    )?;
    let generation = snapshot.text().ok_or("no text generation")?.generation;
    let space = snapshot
        .generation_space(generation)?
        .and_then(|space| space.space_key)
        .ok_or("no embedding space")?;
    println!("jobs: {:?}", snapshot.job_counts()?);
    time("next fast job", || {
        Ok(snapshot
            .ready_jobs_aged(Lane::Fast, None, now, AGING_MS, WINDOW)?
            .len())
    })?;
    time("next semantic job", || {
        Ok(snapshot
            .ready_semantic_jobs_aged(Some(generation), now, AGING_MS, WINDOW)?
            .len())
    })?;
    time("jobs that fill the batch", || {
        Ok(snapshot
            .ready_semantic_companions(Some(generation), i32::MAX, COMPANIONS)?
            .len())
    })?;
    let candidates = snapshot.ready_semantic_companions(Some(generation), i32::MAX, 5)?;
    let mut files = candidates.iter().cycle();
    time("passages of one file", || {
        let (_, file) = files.next().ok_or("no semantic job")?;
        let passages = snapshot.passages_for_file(*file)?;
        let indexed = snapshot.indexed_passage_ids_for_file(generation, *file)?;
        let requests: Vec<_> = passages
            .into_iter()
            .filter(|passage| !indexed.contains(&passage.id))
            .map(|passage| EmbedRequest {
                unit: UnitRef::Passage(PassageId(passage.id)),
                input: passage.text,
            })
            .collect();
        Ok(snapshot.lookup_embeddings(&space, &requests)?.len())
    })?;
    time("files without a job, once a minute when idle", || {
        Ok(snapshot.backfill_targets(generation)?.len())
    })?;
    drop(snapshot);
    store.shutdown()?;
    Ok(())
}

fn print_rate(name: &str, rates: &[f64]) {
    let count = rates.len() as f64;
    let mean = rates.iter().sum::<f64>() / count;
    if rates.len() < 2 {
        println!("{name}: {mean:.1}");
        return;
    }
    let variance = rates.iter().map(|rate| (rate - mean).powi(2)).sum::<f64>() / (count - 1.0);
    let interval = 2.262 * (variance / count).sqrt();
    println!(
        "{name}: {mean:.1} ± {interval:.1} ({} samples)",
        rates.len()
    );
}

const WARM_UP_ROUNDS: usize = 5;
/// The first rank of a word that is in less than about 10 % of the passages.
/// In a real index the words above it are nearly all function words, which a
/// search leaves out at that share (ADR-0104).
const FIRST_CONTENT_RANK: f64 = 155.0;
/// The number of words of each timed query of the full text, and their first
/// rank.
const LEXICAL_QUERIES: [(usize, f64); 6] = [
    (2, 1.0),
    (3, 1.0),
    (4, 1.0),
    (2, FIRST_CONTENT_RANK),
    (3, FIRST_CONTENT_RANK),
    (4, FIRST_CONTENT_RANK),
];
const TIMED_ROUNDS: usize = 50;

/// The times of one read over the rounds, and how much the last one gave.
#[derive(Default)]
struct Timed {
    ms: Vec<f64>,
    found: usize,
}

impl Timed {
    fn run<T>(
        &mut self,
        store: &Store,
        read: impl FnOnce(&ReadSnapshot) -> AnyResult<T>,
    ) -> AnyResult<T> {
        let (value, ms) = on_snapshot(store, read)?;
        self.ms.push(ms);
        Ok(value)
    }

    fn print(mut self, name: &str) {
        self.ms.drain(..WARM_UP_ROUNDS);
        self.ms.sort_by(f64::total_cmp);
        let at = |share: f64| self.ms[((self.ms.len() - 1) as f64 * share).round() as usize];
        println!(
            "{name}: median {:.1}, p95 {:.1}, max {:.1} ms (result {})",
            at(0.50),
            at(0.95),
            at(1.0),
            self.found
        );
    }
}

/// Run one read on a snapshot of its own, and say how long the read took.
fn on_snapshot<T>(
    store: &Store,
    read: impl FnOnce(&ReadSnapshot) -> AnyResult<T>,
) -> AnyResult<(T, f64)> {
    let snapshot = store.read()?;
    let started = Instant::now();
    let value = read(&snapshot)?;
    Ok((value, started.elapsed().as_secs_f64() * 1_000.0))
}

/// The list by meaning: the passages nearest to `values`, and their files and
/// text hashes.
fn vector_list(snapshot: &ReadSnapshot, values: &[f32], limit: usize) -> AnyResult<Vec<UnitRef>> {
    let index = snapshot.vector(Modality::Text)?.ok_or("no vector index")?;
    let query = QueryVector {
        space_key: &index.space().space_key,
        values,
    };
    let hits = index.search(&query, UnitFilter::All, limit)?;
    let units: Vec<UnitRef> = hits.into_iter().map(|hit| hit.unit).collect();
    snapshot.places(&units)?;
    Ok(units)
}

fn unit_vector(random: &mut Random) -> Vec<f32> {
    let mut values = random_vector(random).0;
    let norm = values.iter().map(|value| value * value).sum::<f32>().sqrt();
    values.iter_mut().for_each(|value| *value /= norm);
    values
}

fn search_command(arguments: &[String]) -> AnyResult<()> {
    let data_dir = Path::new(arguments.first().ok_or("missing <data-dir>")?);
    let store = Store::open(
        StoreConfig::new(data_dir),
        Arc::new(VolumeDiskSpace::new(data_dir)),
    )?;
    // The application does this after it opens. Without it, a search reads
    // the common words too.
    store
        .writer()
        .submit(WriteCommand::WarmHighDf { exact: false })?
        .wait()?;

    let ranking = RankingConfig::default();
    let depths = ranking.candidate;
    // Equal passages share a place, so a list is asked for twice its places.
    let (dense_asked, lexical_asked) = (depths.dense * 2, depths.lexical * 2);
    let mut random = Random(0x5EEC_4A11_0000_0003);

    let first = unit_vector(&mut random);
    let (units, ms) = on_snapshot(&store, |snapshot| {
        vector_list(snapshot, &first, dense_asked)
    })?;
    println!(
        "vector index, open and first read: {ms:.1} ms (result {})",
        units.len()
    );
    let (found, ms) = on_snapshot(&store, |snapshot| {
        Ok(snapshot.find_folder(&["folder-0000"])?.is_some())
    })?;
    println!("table of names, load: {ms:.1} ms (folder found: {found})");

    let mut dense = Timed::default();
    let mut lexical: [Timed; 6] = Default::default();
    let mut names = Timed::default();
    let mut counts = Timed::default();
    let mut texts = Timed::default();
    for _ in 0..WARM_UP_ROUNDS + TIMED_ROUNDS {
        let vector = unit_vector(&mut random);
        let mut candidates = dense.run(&store, |snapshot| {
            vector_list(snapshot, &vector, dense_asked)
        })?;
        dense.found = candidates.len();
        candidates.truncate(depths.dense);

        let queries = LEXICAL_QUERIES.map(|(count, first)| {
            let words: Vec<String> = (0..count).map(|_| word_from(&mut random, first)).collect();
            LexicalQuery {
                bm25: Bm25Parameters {
                    k1: ranking.length.bm25_k1,
                    b: ranking.length.bm25_b,
                },
                ..LexicalQuery::of_words(&words.join(" "), WordStart::Never)
            }
        });
        let mut by_text = None;
        for (query, timed) in queries.iter().zip(&mut lexical) {
            let (units, evidence) = timed.run(&store, |snapshot| {
                let index = snapshot.lexical()?.ok_or("no full text")?;
                let answer = index.search(query, UnitFilter::All, lexical_asked)?;
                let units: Vec<UnitRef> = answer
                    .passages
                    .iter()
                    .map(|hit| UnitRef::Passage(hit.unit))
                    .collect();
                snapshot.places(&units)?;
                Ok((units, answer.evidence))
            })?;
            timed.found = units.len();
            by_text = Some((units, evidence.ok_or("no counts of the full text")?));
        }
        let (mut by_words, text_evidence) = by_text.ok_or("no full text search")?;
        by_words.truncate(depths.lexical);

        let [.., longest] = queries;
        let words: Vec<&str> = longest
            .concepts
            .iter()
            .map(|concept| concept.word.as_str())
            .collect();
        let name_query = FilenameQuery {
            text: words.join(" "),
            concepts: longest.concepts,
            scoring: ranking.filename_scoring,
        };
        let by_name = names.run(&store, |snapshot| {
            let index = snapshot.filename()?.ok_or("no table of names")?;
            Ok(index.search(&name_query, UnitFilter::All, depths.filename)?)
        })?;
        names.found = by_name.files.len();
        let name_evidence = by_name.evidence.ok_or("no counts of the names")?;

        candidates.extend(by_words);
        candidates.extend(by_name.files.iter().map(|hit| hit.unit));
        candidates.sort_unstable();
        candidates.dedup();
        let passages: Vec<PassageId> = candidates
            .iter()
            .filter_map(|unit| unit.passage())
            .collect();
        counts.run(&store, |snapshot| {
            let mut files: Vec<FileId> = snapshot
                .places(&candidates)?
                .into_iter()
                .map(|place| place.file)
                .collect();
            files.sort_unstable();
            files.dedup();
            text_evidence.counts(&passages, &files, snapshot)?;
            name_evidence.counts(&files)?;
            Ok(())
        })?;
        counts.found = candidates.len();

        // The score reads every candidate, not only what is shown.
        texts.found = texts.run(&store, |snapshot| Ok(snapshot.hydrate(&passages)?.len()))?;
    }
    dense.print("vectors");
    for ((count, first), timed) in LEXICAL_QUERIES.into_iter().zip(lexical) {
        let kind = if first > 1.0 { "content" } else { "any" };
        timed.print(&format!("full text, {count} {kind} words"));
    }
    names.print("names, one query");
    counts.print("counts of the candidates");
    texts.print("texts of the candidates");
    store.shutdown()?;
    Ok(())
}
