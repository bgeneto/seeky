//! Large-index harness: write a synthetic store and time the reads the desktop
//! waits for (plan `2026-12-22-large-index-responsiveness`).
//!
//! ```text
//! cargo run --release -p seeky-store --example large_store -- build <data-dir> [--passages 4588446]
//! cargo run --release -p seeky-store --example large_store -- measure <data-dir> [--unclean]
//! ```
//!
//! `build` creates the schema and the generation through [`Store`], then fills
//! the tables directly, because the writer would take hours at this size. The
//! shape is five roots of very different sizes, one of them mostly unembedded.
//! Text is random words from a fixed seed; no user data is involved.
//!
//! `measure` opens the store, times each status read, and shuts down.
//! `--unclean` first deletes the clean-shutdown stamp, as a kill would leave
//! it. The `seeky::startup` lines name each phase of the open.
//!
//! What the store does not represent: a real vocabulary, fragmentation left by
//! months of edits, or a slow disk.
#![allow(clippy::print_stdout, clippy::print_stderr)]

use rusqlite::{Connection, params};
use seeky_core::{
    ChangeSeq, ChannelId, FileId, GenerationRecipe, Metric, Modality, PassageId, SpaceRecipe,
    UnitRef, VectorChange, VectorChoice, VectorIndexWriter, VectorSpace,
};
use seeky_store::{BackendDefaults, FlatInt8MmapVectorWriter, Store, StoreConfig, VolumeDiskSpace};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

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
        _ => Err("usage: large_store build|measure <data-dir> [options]".into()),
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
                // Log-uniform ranks approximate a Zipf vocabulary.
                let rank = (random.unit() * VOCABULARY.ln()).exp() as u64;
                plain.push_str(&format!("w{rank:x} "));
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

fn insert_file(
    connection: &Connection,
    target: &Target,
    file_id: i64,
    root_id: &str,
    root_path: &Path,
    position: usize,
    has_vectors: bool,
) -> AnyResult<()> {
    let rel_path = format!(
        "folder-{:04}/sub-{:03}/{:0>52}-{position}.pdf",
        position % 997,
        position % 89,
        "document"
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
            format!("document title {position}"),
            "x".repeat(51),
        ])?;
    let mut job = connection.prepare_cached(
        "INSERT INTO jobs(root_id, rel_path, lane, generation_id, state, trigger, priority,
           enqueued_at) VALUES (?1, ?2, ?3, ?4, ?5, 'BulkScan', 3, 0)",
    )?;
    job.execute(params![root_id, rel_path, "fast", 0, "done"])?;
    let state = if has_vectors { "done" } else { "pending" };
    job.execute(params![
        root_id,
        rel_path,
        "semantic",
        target.generation,
        state
    ])?;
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
               created_at) VALUES (?1, ?2, 'f16', ?3, ?4, 0)",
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
    let mut samples = Vec::with_capacity(3);
    let mut result = 0;
    for _ in 0..3 {
        let started = Instant::now();
        result = run()?;
        samples.push(format!("{:.1}", started.elapsed().as_secs_f64() * 1_000.0));
    }
    println!("{name}: {} ms (result {result})", samples.join(", "));
    Ok(())
}
