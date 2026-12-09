//! Exact f32 scan probe: one dev slice, one store, one fixed query set.
//!
//! The WP-2.9 bake-off measured the as-built `exact-f32` backend at 454–628 ms
//! p95 on 5–6.5k passages and attributed it to the per-row materialisation of
//! the scan, not to the dot products. This driver reproduces that measurement
//! and prints a fingerprint of every hit's unit id and score bits, so a change
//! to the scan's access shape can be shown to keep the scores and their order
//! instead of merely looking faster.
//!
//! It is a measurement harness, not a metric: no recall or nDCG is computed
//! here (`seeky-bench` owns the metrics), and the vectors are the WP-2.9 frozen
//! inputs, which are not committed.
//!
//! ```text
//! cargo run -p seeky-store --release --example vector-scan-probe -- \
//!   --dir <vectors>/bekko-a25m/mldr-pt --data-dir <scratch>/scan \
//!   --repeat 5 --depth 100
//! ```
//!
//! Run it once to build the store (it prints `built`), then again with
//! `--reuse` to measure the same store without paying the build again.
#![allow(clippy::print_stdout, clippy::print_stderr)]

use seeky_core::{
    BackendChoice, ChannelId, GenerationRecipe, Metric, Modality, QueryVector, SpaceRecipe,
    UnitFilter,
};
use seeky_store::{
    BackendDefaults, DiskSpace, EmbeddedUnit, FileRecord, PassageRecord, Store, StoreConfig,
    TEXT_CHUNKING_KEY, TEXT_INPUT_RECIPE_VERSION, WriteCommand,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

const DEPTH: usize = 100;

const USAGE: &str = "\
vector-scan-probe --dir <model/slice> --data-dir <dir> [--repeat 5] [--depth 100] \
[--queries <n>] [--reuse]

  --dir        directory with docs.f32, docs.ids.json, queries.f32, queries.ids.json
  --data-dir   store directory; built from --dir when it has no seeky.db
  --reuse      require an existing store instead of rebuilding it
  --repeat     passes over the query set (latency samples = queries x passes)
  --queries    cap the query set (a latency sample does not need all of it)
";

fn main() {
    if let Err(error) = probe::run() {
        eprintln!("vector-scan-probe: {error}");
        std::process::exit(1);
    }
}

mod probe {
    use super::*;

    /// Never refuse a build: the probe writes to a scratch directory.
    struct UnlimitedDisk;

    impl DiskSpace for UnlimitedDisk {
        fn free_bytes(&self) -> std::io::Result<u64> {
            Ok(u64::MAX)
        }
    }

    /// One dense matrix plus the ids of its rows.
    struct Matrix {
        ids: Vec<String>,
        dimension: usize,
        values: Vec<f32>,
    }

    pub fn run() -> Result<(), Box<dyn std::error::Error>> {
        let values = parse_args()?;
        let Some(directory) = values.get("--dir") else {
            println!("{USAGE}");
            return Ok(());
        };
        let directory = PathBuf::from(directory);
        let data_dir = PathBuf::from(values.get("--data-dir").ok_or("missing --data-dir")?);
        let repeat = values
            .get("--repeat")
            .map(|value| value.parse::<usize>())
            .transpose()?
            .unwrap_or(5)
            .max(1);
        let depth = values
            .get("--depth")
            .map(|value| value.parse::<usize>())
            .transpose()?
            .unwrap_or(DEPTH);
        let reuse = values.contains_key("--reuse");

        let documents = load_matrix(&directory, "docs")?;
        let mut queries = load_matrix(&directory, "queries")?;
        if let Some(limit) = values
            .get("--queries")
            .map(|value| value.parse::<usize>())
            .transpose()?
            && limit < queries.ids.len()
        {
            queries.ids.truncate(limit);
            queries.values.truncate(limit * queries.dimension);
        }
        if queries.dimension != documents.dimension {
            return Err(format!(
                "queries are {}d but documents are {}d",
                queries.dimension, documents.dimension
            )
            .into());
        }
        println!(
            "{} documents x {} dims, {} queries, depth {depth}, {repeat} passes",
            documents.ids.len(),
            documents.dimension,
            queries.ids.len()
        );

        let store = Store::open(StoreConfig::new(&data_dir), Arc::new(UnlimitedDisk))?;
        if !reuse {
            let started = Instant::now();
            build(&store, &data_dir, &documents)?;
            println!("built in {:.0} ms", millis(started.elapsed()));
        }
        let (space_key, dimension) = space_of(&store)?;
        println!("space {space_key} ({dimension}d)");
        if usize::try_from(dimension).unwrap_or(0) != documents.dimension {
            return Err(format!(
                "store space is {dimension}d but the vectors are {}d",
                documents.dimension
            )
            .into());
        }

        // The snapshot open is measured on its own: it is part of every query's
        // round trip, so a scan figure cannot be read without it.
        let mut opens = Vec::with_capacity(queries.ids.len());
        for _ in 0..queries.ids.len() {
            let started = Instant::now();
            let snapshot = store.read()?;
            opens.push(millis(started.elapsed()));
            drop(snapshot);
        }

        let mut latencies = Vec::with_capacity(queries.ids.len() * repeat);
        let mut per_pass: Vec<Vec<f64>> = Vec::with_capacity(repeat);
        let mut fingerprint = String::new();
        for pass in 0..repeat {
            let mut pass_latencies = Vec::with_capacity(queries.ids.len());
            for row in queries.values.chunks_exact(queries.dimension) {
                let started = Instant::now();
                let snapshot = store.read()?;
                let index = snapshot
                    .vector(Modality::Text)?
                    .ok_or("the generation has no text vector instance")?;
                let query = QueryVector {
                    space_key: space_key.as_str(),
                    values: row,
                };
                let hits = index.search(&query, UnitFilter::All, depth)?;
                let elapsed = millis(started.elapsed());
                latencies.push(elapsed);
                pass_latencies.push(elapsed);
                if pass > 0 {
                    continue;
                }
                let mut hasher = blake3::Hasher::new();
                for hit in &hits {
                    hasher.update(&hit.unit.id().to_le_bytes());
                    hasher.update(&hit.score.to_bits().to_le_bytes());
                }
                if fingerprint.is_empty() {
                    fingerprint = hasher.finalize().to_hex().to_string();
                } else {
                    // One digest over every query's hits, in query order.
                    let mut combined = blake3::Hasher::new();
                    combined.update(fingerprint.as_bytes());
                    combined.update(hasher.finalize().as_bytes());
                    fingerprint = combined.finalize().to_hex().to_string();
                }
            }
            pass_latencies.sort_by(f64::total_cmp);
            per_pass.push(pass_latencies);
        }

        latencies.sort_by(f64::total_cmp);
        opens.sort_by(f64::total_cmp);
        for (pass, pass_latencies) in per_pass.iter().enumerate() {
            println!(
                "pass {pass}: p50 {:.3} ms, p95 {:.3} ms",
                percentile(pass_latencies, 0.50),
                percentile(pass_latencies, 0.95)
            );
        }
        println!(
            "scan p50 {:.3} ms, p95 {:.3} ms, p99 {:.3} ms, max {:.3} ms ({:.1} us/passage)",
            percentile(&latencies, 0.50),
            percentile(&latencies, 0.95),
            percentile(&latencies, 0.99),
            latencies.last().copied().unwrap_or(0.0),
            percentile(&latencies, 0.95) * 1000.0 / documents.ids.len() as f64
        );
        println!(
            "snapshot open p50 {:.3} ms, p95 {:.3} ms",
            percentile(&opens, 0.50),
            percentile(&opens, 0.95)
        );
        println!("ranking fingerprint {fingerprint}");
        Ok(())
    }

    /// The active text vector space: its key and its recorded dimension.
    fn space_of(store: &Store) -> Result<(String, u32), Box<dyn std::error::Error>> {
        let snapshot = store.read()?;
        let index = snapshot
            .vector(Modality::Text)?
            .ok_or("the generation has no text vector instance")?;
        let space = index.space();
        Ok((space.space_key.clone(), space.dimension))
    }

    /// Build one store over `documents`: one file, one ordinal-0 passage, and
    /// one f32 vector per document (the shape WP-2.9 measured).
    fn build(
        store: &Store,
        data_dir: &Path,
        documents: &Matrix,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let recipe = GenerationRecipe {
            format: GenerationRecipe::FORMAT,
            channel: ChannelId::text(),
            space: Some(SpaceRecipe {
                space_id: "probe/space".to_string(),
                model_id: "probe/model".to_string(),
                revision: "probe-r1".to_string(),
                dimension: documents.dimension as u32,
                tokenizer_revision: "probe-t1".to_string(),
                input_recipe_version: TEXT_INPUT_RECIPE_VERSION,
                parity_group: "probe@scan".to_string(),
                image_preprocessing: None,
            }),
            chunking_key: Some(TEXT_CHUNKING_KEY.to_string()),
            lexical: Some(BackendDefaults::default().lexical),
            filename: Some(BackendDefaults::default().filename),
            vectors: vec![seeky_core::VectorChoice {
                modality: Modality::Text,
                backend: BackendChoice {
                    backend: "exact-f32".to_string(),
                    backend_version: 1,
                    config: "{}".to_string(),
                },
                encoding: "f32le".to_string(),
                metric: Metric::Dot,
            }],
        };
        let generation = store.ensure_text_generation(recipe)?;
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
            .ok_or("the root was not recorded")?
            .id;
        let writer = store.writer();
        for (index, id) in documents.ids.iter().enumerate() {
            let start = index * documents.dimension;
            let values = documents.values[start..start + documents.dimension].to_vec();
            let path = root_path.join(format!("documents/{index:07}.txt"));
            writer
                .submit(WriteCommand::CommitFile {
                    file: FileRecord {
                        root_id: root.clone(),
                        path: path.clone(),
                        title: id.clone(),
                        ext: "txt".to_string(),
                        size: 0,
                        modified: 1_700_000_000,
                        modified_ns: 1_700_000_000_000_000_000,
                        file_key: None,
                        language: None,
                        doc_context: None,
                        lossy_replacements: 0,
                        extract_recipe: None,
                        content: String::new(),
                    },
                    passages: vec![PassageRecord {
                        ordinal: 0,
                        text: "body".to_string(),
                        page: None,
                        start: 0,
                        end: 4,
                        token_len: None,
                        locator: None,
                        heading_path: None,
                    }],
                    jobs_done: Vec::new(),
                })?
                .wait()?;
            let passage = ordinal_zero_passage(store, &root, &path)?;
            // The cache key is the embedding input, so it must be unique per
            // document: the id is this fixture's preimage, the text is not.
            writer
                .submit(WriteCommand::CommitEmbeddings {
                    generation,
                    entries: vec![EmbeddedUnit {
                        unit: seeky_core::UnitRef::Passage(passage),
                        parity_group: "probe@scan".to_string(),
                        input: id.clone(),
                        values,
                    }],
                    jobs_done: Vec::new(),
                })?
                .wait()?;
        }
        Ok(())
    }

    /// The ordinal-0 passage of the file just committed under `root`.
    fn ordinal_zero_passage(
        store: &Store,
        root: &str,
        path: &Path,
    ) -> Result<seeky_core::PassageId, Box<dyn std::error::Error>> {
        let snapshot = store.read()?;
        let file = snapshot
            .file_ids_under_path(root, path)?
            .into_iter()
            .next()
            .ok_or("the file was not recorded")?;
        seeky_core::Hydration::ordinal_zero_passages(&snapshot, &[file])?
            .into_iter()
            .flatten()
            .next()
            .ok_or_else(|| "the file has no ordinal-0 passage".into())
    }

    fn load_matrix(directory: &Path, name: &str) -> Result<Matrix, Box<dyn std::error::Error>> {
        let raw = std::fs::read(directory.join(format!("{name}.f32")))?;
        let ids: Vec<String> =
            serde_json::from_slice(&std::fs::read(directory.join(format!("{name}.ids.json")))?)?;
        if ids.is_empty() || raw.len() % (ids.len() * 4) != 0 {
            return Err(format!(
                "{name}: {} bytes do not match {} rows",
                raw.len(),
                ids.len()
            )
            .into());
        }
        let dimension = raw.len() / (ids.len() * 4);
        let values = raw
            .as_chunks::<4>()
            .0
            .iter()
            .map(|bytes| f32::from_le_bytes(*bytes))
            .collect();
        Ok(Matrix {
            ids,
            dimension,
            values,
        })
    }

    fn parse_args() -> Result<BTreeMap<String, String>, Box<dyn std::error::Error>> {
        let mut args = std::env::args().skip(1);
        let mut values = BTreeMap::new();
        while let Some(flag) = args.next() {
            if flag == "--help" || flag == "-h" {
                values.insert("--help".to_string(), String::new());
                return Ok(values);
            }
            if flag == "--reuse" {
                values.insert(flag, String::new());
                continue;
            }
            let value = args
                .next()
                .ok_or_else(|| format!("{flag} requires a value"))?;
            values.insert(flag, value);
        }
        Ok(values)
    }

    fn millis(elapsed: std::time::Duration) -> f64 {
        elapsed.as_secs_f64() * 1000.0
    }

    fn percentile(sorted: &[f64], fraction: f64) -> f64 {
        if sorted.is_empty() {
            return 0.0;
        }
        let index = ((sorted.len() as f64 - 1.0) * fraction).round() as usize;
        sorted[index.min(sorted.len() - 1)]
    }
}
