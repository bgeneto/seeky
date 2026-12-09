//! Vector Stage A/B driver for WP-2.9.
//!
//! This example loads one model's dev-split vectors (dumped by the report's
//! `dump_vectors.py`, never committed), builds one dense-vector component over
//! them, answers the fixed query set, and writes a TREC run plus the build,
//! latency, disk, and update statistics. It contains no metric: `seeky-bench
//! bakeoff vector --stage screen` scores the run with `seeky-eval`, the only
//! metric implementation in the workspace.
//!
//! Frozen inputs keep the comparison about the index: every variant sees the
//! same document and query matrices and the same depth. The as-built
//! `exact-f32` variant is the real backend — a store, one file per document, one
//! ordinal-0 passage, its f32 vector in the embedding cache — so its figure
//! includes the store round trip; `flat-f32` is the same scan over one buffer
//! and isolates the algorithm.
//!
//! ```text
//! cargo run -p seeky-store --release \
//!   --features vector-challenger,vector-challenger-usearch \
//!   --example vector-screen -- \
//!   --variant int8-rescore --dir <vectors>/bekko-a25m/mldr-pt \
//!   --model bekko-a25m --slice mldr-pt --depth 100 --repeat 5 \
//!   --component-dir <scratch>/int8 --run <out>/int8.trec --stats <out>/int8.json
//! ```
#![allow(clippy::print_stdout, clippy::print_stderr)]

#[cfg(feature = "vector-challenger")]
fn main() {
    if let Err(error) = screen::run() {
        eprintln!("vector-screen: {error}");
        std::process::exit(1);
    }
}

/// Without the feature the driver has no challenger to exercise.
#[cfg(not(feature = "vector-challenger"))]
fn main() {
    eprintln!("vector-screen: this build has no vector-challenger feature; rebuild with it");
    std::process::exit(1);
}

#[cfg(feature = "vector-challenger")]
mod screen {
    use seeky_core::{
        BackendChoice, ChangeSeq, ChannelId, FileId, GenerationRecipe, IndexError, Metric,
        Modality, PassageId, QueryVector, SpaceRecipe, UnitFilter, UnitRef, VectorChange,
        VectorIndex, VectorIndexWriter, VectorSpace,
    };
    use seeky_store::{
        BackendDefaults, DiskSpace, EmbeddedUnit, FileRecord, FlatConfig, FlatVectorIndex,
        FlatVectorWriter, GenerationId, PassageRecord, Precision, Rescore, Store, StoreConfig,
        WriteCommand, matryoshka_truncate,
    };
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Instant;

    /// Deepest ranking the evaluation reads.
    const DEPTH: usize = 100;
    /// Upserts and deletes the update-cost probe applies.
    const UPDATE_BATCH: usize = 1000;

    const USAGE: &str = "\
vector-screen --variant <id> --dir <model/slice> --model <id> --slice <id> \
--run <file.trec> --stats <file.json> [--depth 100] [--repeat 5] [--probe 4] \
[--truncate <dims>] [--data-dir <dir>] [--component-dir <dir>] \
[--scale-docs <n>] [--update-batch 1000] [--queries <n>] \
[--expansion-search <n>] [--connectivity <n>]

variants:
  exact-f32        as-built exact f32 scan over SQLite (the store backend)
  flat-f32         exact f32 scan over one contiguous buffer (control)
  int8             flat int8 first pass, no rescoring
  int8-rescore     flat int8 first pass + exact f32 rescoring
  binary           flat 1-bit sign first pass, no rescoring
  binary-rescore   flat 1-bit sign first pass + exact f32 rescoring
  usearch-f32      HNSW graph, f32 (needs vector-challenger-usearch)
  usearch-i8       HNSW graph, int8 (needs vector-challenger-usearch)
";

    pub fn run() -> Result<(), Box<dyn std::error::Error>> {
        let values = parse_args()?;
        let variant = values
            .get("--variant")
            .ok_or("missing --variant (see --help)")?
            .clone();
        if variant == "help" {
            println!("{USAGE}");
            return Ok(());
        }
        let directory = PathBuf::from(values.get("--dir").ok_or("missing --dir")?);
        let model = values.get("--model").cloned().unwrap_or_default();
        let slice = values.get("--slice").cloned().unwrap_or_default();
        let run_path = PathBuf::from(values.get("--run").ok_or("missing --run")?);
        let stats_path = PathBuf::from(values.get("--stats").ok_or("missing --stats")?);
        let depth = number(&values, "--depth", DEPTH)?;
        let repeat = number(&values, "--repeat", 5)?.max(1);
        let probe = number(&values, "--probe", 4)?;
        let scale_docs: Option<usize> = values
            .get("--scale-docs")
            .map(|value| value.parse())
            .transpose()?;
        let update_batch = number(&values, "--update-batch", UPDATE_BATCH)?;
        // HNSW's quality/latency dial. A graph that misses Q5 at the default
        // expansion is not a rejected graph; it is a graph measured at the
        // wrong setting, which is what the report's recall curve shows.
        let expansion_search = number(
            &values,
            "--expansion-search",
            seeky_store::DEFAULT_EXPANSION_SEARCH,
        )?;
        let connectivity = number(&values, "--connectivity", seeky_store::DEFAULT_CONNECTIVITY)?;
        let truncate: Option<u32> = values
            .get("--truncate")
            .map(|value| value.parse())
            .transpose()?;

        let mut documents = load_matrix(&directory, "docs")?;
        let mut queries = load_matrix(&directory, "queries")?;
        if let Some(limit) = values
            .get("--queries")
            .map(|value| value.parse::<usize>())
            .transpose()?
            && limit < queries.ids.len()
        {
            // A latency sample does not need every query; a quality run always
            // uses the whole fixed set, which is why the cap is opt-in.
            queries.ids.truncate(limit);
            queries.values.truncate(limit * queries.dimension);
        }
        let dimension = documents.dimension;
        let mut truncated_dimension = dimension;
        if let Some(target) = truncate {
            if target == 0 || target as usize > dimension {
                return Err(format!("--truncate {target} is not within 1..={dimension}").into());
            }
            // Truncation is a property of the space, so the query matrix is
            // truncated with the document matrix: a 256-dimensional index
            // cannot answer a 384-dimensional query.
            truncate_matrix(&mut documents, target)?;
            truncate_matrix(&mut queries, target)?;
            truncated_dimension = target as usize;
        }
        if let Some(scale) = scale_docs
            && scale > documents.ids.len()
        {
            let original = documents.ids.len();
            let mut state = 0x243f_6a88_85a3_08d3_u64;
            let mut next = || {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 11) as f32 / (1_u64 << 53) as f32 * 2.0 - 1.0
            };
            while documents.ids.len() < scale {
                let source = documents.ids.len() % original;
                let start = source * documents.dimension;
                let mut vector = documents.values[start..start + documents.dimension].to_vec();
                // A deterministic perturbation keeps the replicas from being
                // exact duplicates (an HNSW graph full of identical vectors is
                // not a latency measurement of anything real).
                for value in &mut vector {
                    *value += next() * 0.01;
                }
                let norm = vector.iter().map(|value| value * value).sum::<f32>().sqrt();
                for value in &mut vector {
                    *value /= norm;
                }
                documents.values.extend_from_slice(&vector);
                documents
                    .ids
                    .push(format!("{}-r{}", documents.ids[source], source));
            }
        }
        let count = documents.ids.len();
        println!(
            "{variant}: {count} documents x {truncated_dimension} dims, {} queries",
            queries.ids.len()
        );

        let config = configuration(&variant, probe)?;
        let mut built = Built {
            variant: variant.clone(),
            store: None,
            data_dir: None,
            flat: None,
            #[cfg(feature = "vector-challenger-usearch")]
            usearch: None,
            space: space_for(&model, &slice, truncated_dimension as u32, &config, None),
            depth,
            store_ms: 0.0,
            component_ms: 0.0,
            component_bytes: 0,
            connectivity,
            expansion_search,
        };
        let data_dir = values
            .get("--data-dir")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("seeky-wp29-store"));
        let component_dir = values
            .get("--component-dir")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("seeky-wp29-component"));
        if variant == "exact-f32" {
            built.open_store(&data_dir, &documents, &model, &slice)?;
        } else {
            built.open_component(&component_dir, &documents, &model, &slice, &config)?;
        }

        let mut latencies = Vec::with_capacity(queries.ids.len() * repeat);
        let mut run_file = String::new();
        for pass in 0..repeat {
            for (row, query_id) in queries
                .values
                .chunks_exact(queries.dimension)
                .zip(&queries.ids)
            {
                let started = Instant::now();
                let hits = built.search(row)?;
                latencies.push(started.elapsed().as_secs_f64() * 1000.0);
                if pass > 0 {
                    continue;
                }
                for (rank, (unit, score)) in hits.iter().enumerate() {
                    let Some(document) = usize::try_from(*unit)
                        .ok()
                        .and_then(|unit| unit.checked_sub(1))
                        .and_then(|position| documents.ids.get(position))
                    else {
                        continue;
                    };
                    run_file.push_str(&format!(
                        "{query_id} Q0 {document} {} {score:.6} {variant}\n",
                        rank + 1
                    ));
                }
            }
        }
        if let Some(parent) = run_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&run_path, &run_file)?;

        latencies.sort_by(f64::total_cmp);
        // The update probe runs after the query passes: it tombstones units,
        // which would change the run if it ran first.
        let updates = built.measure_updates(&documents, update_batch)?;
        let derived_bytes = built.close_and_measure();
        let stats = serde_json::json!({
            "schema_version": 1,
            "variant": variant,
            "backend": built.backend_name(),
            "model": model,
            "slice": slice,
            "split": "dev",
            "documents": count,
            "queries": queries.ids.len(),
            "dimension": truncated_dimension,
            "depth": depth,
            "passes": repeat,
            "samples": latencies.len(),
            "probe_multiplier": config.probe_multiplier,
            "rescore": if config.rescore == Rescore::F32 { "f32" } else { "none" },
            "precision": match config.precision {
                Precision::F32 => "f32",
                Precision::Int8 => "int8",
                Precision::Binary => "b1",
            },
            "encoding_bytes_per_dimension": built.bytes_per_dimension(&config),
            "store_ms": built.store_ms,
            "component_ms": built.component_ms,
            "derived_index_bytes": derived_bytes.max(built.component_bytes),
            "measured_bytes_per_million_passages": (derived_bytes.max(built.component_bytes) as f64)
                / (count.max(1) as f64)
                * 1e6,
            "query_p50_ms": percentile(&latencies, 0.50),
            "query_p95_ms": percentile(&latencies, 0.95),
            "query_p99_ms": percentile(&latencies, 0.99),
            "updates": updates,
            "run": run_path.file_name().map(|name| name.to_string_lossy().to_string()),
        });
        if let Some(parent) = stats_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&stats_path, serde_json::to_vec_pretty(&stats)?)?;
        println!(
            "{variant}: build {:.1} ms (store {:.1}), p95 {:.3} ms, index {} bytes",
            built.component_ms,
            built.store_ms,
            stats["query_p95_ms"].as_f64().unwrap_or(0.0),
            stats["derived_index_bytes"].as_u64().unwrap_or(0)
        );
        Ok(())
    }

    fn parse_args() -> Result<BTreeMap<String, String>, Box<dyn std::error::Error>> {
        let mut args = std::env::args().skip(1);
        let mut values: BTreeMap<String, String> = BTreeMap::new();
        while let Some(flag) = args.next() {
            if flag == "--help" || flag == "-h" {
                values.insert("--variant".to_string(), "help".to_string());
                return Ok(values);
            }
            let value = args
                .next()
                .ok_or_else(|| format!("{flag} requires a value"))?;
            values.insert(flag, value);
        }
        Ok(values)
    }

    fn number(
        values: &BTreeMap<String, String>,
        flag: &str,
        default: usize,
    ) -> Result<usize, Box<dyn std::error::Error>> {
        Ok(values
            .get(flag)
            .map(|value| value.parse())
            .transpose()?
            .unwrap_or(default))
    }

    /// One dense matrix plus the ids of its rows.
    struct Matrix {
        ids: Vec<String>,
        dimension: usize,
        values: Vec<f32>,
    }

    /// Read `<name>.f32` and `<name>.ids.json` from `directory`.
    ///
    /// The geometry comes from the files themselves: rows are the ids, and the
    /// dimension is the byte length divided by four and by the rows, so a
    /// truncated or mismatched pair is an error instead of a silent reshape.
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

    /// Truncate every row of `matrix` to `target` dimensions, renormalized.
    fn truncate_matrix(matrix: &mut Matrix, target: u32) -> Result<(), Box<dyn std::error::Error>> {
        let dimension = matrix.dimension;
        let mut reflowed = Vec::with_capacity(matrix.ids.len() * target as usize);
        for row in matrix.values.chunks_exact(dimension) {
            reflowed.extend_from_slice(&matryoshka_truncate(row, target)?);
        }
        matrix.values = reflowed;
        matrix.dimension = target as usize;
        Ok(())
    }

    /// The component configuration one variant name selects.
    fn configuration(
        variant: &str,
        probe: usize,
    ) -> Result<FlatConfig, Box<dyn std::error::Error>> {
        let config = match variant {
            "exact-f32" | "flat-f32" => FlatConfig::exact(),
            "int8" => FlatConfig::int8(),
            "int8-rescore" => FlatConfig::int8_rescored(),
            "binary" => FlatConfig::binary(),
            "binary-rescore" => FlatConfig::binary_rescored(),
            "usearch-f32" | "usearch-i8" => FlatConfig::exact(),
            other => return Err(format!("unknown variant {other} (see --help)").into()),
        };
        Ok(if variant.starts_with("usearch") {
            config
        } else {
            config.with_probe(probe as u32)
        })
    }

    /// The recorded space of one component.
    fn space_for(
        model: &str,
        slice: &str,
        dimension: u32,
        config: &FlatConfig,
        backend: Option<&str>,
    ) -> VectorSpace {
        let base = VectorSpace {
            space_key: format!("{model}/{slice}"),
            parity_group: format!("{model}@stage-a"),
            modality: Modality::Text,
            dimension,
            encoding: "f32le".to_string(),
            // The vectors are L2-normalized by the embedder, so a dot product
            // is a cosine; every candidate index is priced on that metric.
            metric: Metric::Dot,
        };
        match backend {
            Some("usearch") => base,
            _ => seeky_store::component_space(&base, *config),
        }
    }

    /// One built component of any kind.
    struct Built {
        variant: String,
        store: Option<Store>,
        data_dir: Option<PathBuf>,
        flat: Option<FlatVectorIndex>,
        #[cfg(feature = "vector-challenger-usearch")]
        usearch: Option<seeky_store::UsearchVectorIndex>,
        space: VectorSpace,
        depth: usize,
        store_ms: f64,
        component_ms: f64,
        component_bytes: u64,
        connectivity: usize,
        expansion_search: usize,
    }

    impl Built {
        fn backend_name(&self) -> &'static str {
            #[cfg(feature = "vector-challenger-usearch")]
            if let Some(index) = &self.usearch {
                return index.descriptor().backend;
            }
            if let Some(index) = &self.flat {
                return index.descriptor().backend;
            }
            "exact-f32"
        }

        fn bytes_per_dimension(&self, config: &FlatConfig) -> f64 {
            #[cfg(feature = "vector-challenger-usearch")]
            if let Some(index) = &self.usearch {
                return index.bytes_per_dimension();
            }
            let _ = index_free(config);
            config.bytes_per_dimension()
        }

        /// Build the as-built store backend: one file, one passage, one vector.
        fn open_store(
            &mut self,
            data_dir: &Path,
            documents: &Matrix,
            model: &str,
            slice: &str,
        ) -> Result<(), Box<dyn std::error::Error>> {
            let started = Instant::now();
            if data_dir.exists() {
                std::fs::remove_dir_all(data_dir)?;
            }
            let store = Store::open(StoreConfig::new(data_dir), Arc::new(UnlimitedDisk))?;
            // The space's parity group, shared by the recipe and every vector
            // commit below so the two can never drift.
            let parity_group = format!("{model}@stage-a");
            let recipe = GenerationRecipe {
                format: GenerationRecipe::FORMAT,
                channel: ChannelId::text(),
                space: Some(SpaceRecipe {
                    space_id: format!("{model}/{slice}"),
                    model_id: model.to_string(),
                    revision: "stage-a".to_string(),
                    dimension: documents.dimension as u32,
                    tokenizer_revision: "wp26-stage-a".to_string(),
                    input_recipe_version: seeky_store::TEXT_INPUT_RECIPE_VERSION,
                    parity_group: parity_group.clone(),
                    image_preprocessing: None,
                }),
                chunking_key: Some(seeky_store::TEXT_CHUNKING_KEY.to_string()),
                // A text generation requires its lexical companion
                // (SPEC-0006-R26). It is the shared cost the deployment pays
                // whether or not the dense channel is quantized, so it is
                // reported once, as the WP-2.8 driver does.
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
                .ok_or("root")?
                .id;
            let writer = store.writer();
            for (index, id) in documents.ids.iter().enumerate() {
                let start = index * documents.dimension;
                let vector = documents.values[start..start + documents.dimension].to_vec();
                let path = format!("documents/{index:07}.txt");
                // SPEC-0007 §4.6: the file commit never embeds, and the vector
                // arrives in the semantic-lane commit below, keyed by its own
                // preimage. The document id is that preimage here: the driver
                // supplies the values, so the text is never tokenised, but the
                // key must stay distinct per document or every unit would share
                // one cache row.
                writer
                    .submit(WriteCommand::CommitFile {
                        file: FileRecord {
                            root_id: root.clone(),
                            path: root_path.join(&path),
                            title: id.clone(),
                            ext: "txt".to_string(),
                            size: 0,
                            modified: 1_700_000_000,
                            modified_ns: 1_700_000_000_000_000_000,
                            file_key: None,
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
                writer
                    .submit(WriteCommand::CommitEmbeddings {
                        generation: GenerationId(generation.0),
                        entries: vec![EmbeddedUnit {
                            unit: UnitRef::Passage(PassageId(index as i64 + 1)),
                            parity_group: parity_group.clone(),
                            input: id.clone(),
                            values: vector,
                        }],
                        jobs_done: Vec::new(),
                    })?
                    .wait()?;
            }
            self.store_ms = started.elapsed().as_secs_f64() * 1000.0;
            self.component_ms = self.store_ms;
            // The store derives the space key from the recipe; a query must
            // carry that key, never a name the driver made up (SPEC-0006-R24).
            let snapshot = store.read()?;
            let index = snapshot
                .vector(Modality::Text)?
                .ok_or("the generation has no text vector instance")?;
            self.space = index.space().clone();
            self.data_dir = Some(data_dir.to_path_buf());
            self.store = Some(store);
            Ok(())
        }

        /// Build one challenger component over the loaded vectors.
        fn open_component(
            &mut self,
            directory: &Path,
            documents: &Matrix,
            model: &str,
            slice: &str,
            config: &FlatConfig,
        ) -> Result<(), Box<dyn std::error::Error>> {
            if directory.exists() {
                std::fs::remove_dir_all(directory)?;
            }
            std::fs::create_dir_all(directory)?;
            let rows: Vec<seeky_store::VectorRow> = documents
                .ids
                .iter()
                .enumerate()
                .map(|(index, _)| {
                    let start = index * documents.dimension;
                    let unit = index as i64 + 1;
                    seeky_store::VectorRow {
                        unit: UnitRef::Passage(PassageId(unit)),
                        file: Some(FileId(unit)),
                        values: documents.values[start..start + documents.dimension].to_vec(),
                    }
                })
                .collect();
            let started = Instant::now();
            #[cfg(feature = "vector-challenger-usearch")]
            if self.variant == "usearch-f32" || self.variant == "usearch-i8" {
                let scalar = if self.variant == "usearch-i8" {
                    seeky_store::UsearchScalar::I8
                } else {
                    seeky_store::UsearchScalar::F32
                };
                let mut usearch_config = match scalar {
                    seeky_store::UsearchScalar::F32 => seeky_store::UsearchConfig::f32(),
                    seeky_store::UsearchScalar::I8 => seeky_store::UsearchConfig::i8(),
                };
                usearch_config.connectivity = self.connectivity.max(1);
                usearch_config.expansion_search = self.expansion_search.max(1);
                self.space = space_for(
                    model,
                    slice,
                    documents.dimension as u32,
                    config,
                    Some("usearch"),
                );
                self.space.encoding = scalar.encoding().to_string();
                let index = seeky_store::UsearchVectorIndex::build(
                    self.space.clone(),
                    &rows,
                    usearch_config,
                )?;
                self.component_ms = started.elapsed().as_secs_f64() * 1000.0;
                self.component_bytes = index.save(directory)?;
                self.usearch = Some(index);
                return Ok(());
            }
            let index = FlatVectorIndex::build(self.space.clone(), rows, *config)?;
            self.component_ms = started.elapsed().as_secs_f64() * 1000.0;
            self.component_bytes = index.save(directory)?;
            self.flat = Some(index);
            Ok(())
        }

        /// Time one batch of upserts and deletes against the built component.
        fn measure_updates(
            &mut self,
            documents: &Matrix,
            batch: usize,
        ) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
            if batch == 0 || documents.ids.is_empty() {
                return Ok(serde_json::Value::Null);
            }
            let take = batch.min(documents.ids.len());
            let width = documents.dimension;
            let values: Vec<Vec<f32>> = (0..take)
                .map(|index| {
                    let start = index * width;
                    documents.values[start..start + width].to_vec()
                })
                .collect();
            let space_key = self.space.space_key.clone();
            let parity_group = self.space.parity_group.clone();
            let started = Instant::now();
            if let Some(index) = self.flat.take() {
                let mut writer = FlatVectorWriter::from_index(index, None);
                let mut changes: Vec<VectorChange<'_>> = Vec::with_capacity(take * 2);
                for (index, vector) in values.iter().enumerate() {
                    changes.push(VectorChange::Upsert {
                        unit: UnitRef::Passage(PassageId(999_000_000 + index as i64)),
                        file: seeky_core::FileId(1),
                        space_key: &space_key,
                        parity_group: &parity_group,
                        values: vector,
                    });
                }
                for unit in 0..take {
                    changes.push(VectorChange::Delete {
                        unit: UnitRef::Passage(PassageId(unit as i64 + 1)),
                    });
                }
                writer.apply(&changes)?;
                writer.commit(ChangeSeq(take as u64))?;
                let elapsed = started.elapsed().as_secs_f64() * 1000.0;
                return Ok(serde_json::json!({
                    "upserts": take,
                    "deletes": take,
                    "total_ms": elapsed,
                    "per_change_us": elapsed * 1000.0 / (2 * take) as f64,
                }));
            }
            #[cfg(feature = "vector-challenger-usearch")]
            if let Some(index) = self.usearch.take() {
                let mut writer = seeky_store::UsearchVectorWriter::from_index(index, None);
                let mut changes: Vec<VectorChange<'_>> = Vec::with_capacity(take * 2);
                for (index, vector) in values.iter().enumerate() {
                    changes.push(VectorChange::Upsert {
                        unit: UnitRef::Passage(PassageId(999_000_000 + index as i64)),
                        file: seeky_core::FileId(1),
                        space_key: &space_key,
                        parity_group: &parity_group,
                        values: vector,
                    });
                }
                for unit in 0..take {
                    changes.push(VectorChange::Delete {
                        unit: UnitRef::Passage(PassageId(unit as i64 + 1)),
                    });
                }
                writer.apply(&changes)?;
                writer.commit(ChangeSeq(take as u64))?;
                let elapsed = started.elapsed().as_secs_f64() * 1000.0;
                return Ok(serde_json::json!({
                    "upserts": take,
                    "deletes": take,
                    "total_ms": elapsed,
                    "per_change_us": elapsed * 1000.0 / (2 * take) as f64,
                }));
            }
            // The as-built store writes vectors through the writer transaction;
            // time a batch of the same size. The entries keep the build-time
            // preimage, so the cache write is the same no-op the old content
            // hash produced and only the vector entries are replaced.
            if let Some(store) = &self.store {
                let snapshot = store.read()?;
                let generation = snapshot
                    .text()
                    .map(|generation| generation.generation)
                    .ok_or("no text generation")?;
                let entries: Vec<EmbeddedUnit> = (0..take)
                    .map(|index| EmbeddedUnit {
                        unit: UnitRef::Passage(PassageId(index as i64 + 1)),
                        parity_group: parity_group.clone(),
                        input: documents.ids[index].clone(),
                        values: values[index].clone(),
                    })
                    .collect();
                store
                    .writer()
                    .submit(WriteCommand::CommitEmbeddings {
                        generation,
                        entries,
                        jobs_done: Vec::new(),
                    })?
                    .wait()?;
                let elapsed = started.elapsed().as_secs_f64() * 1000.0;
                return Ok(serde_json::json!({
                    "upserts": take,
                    "deletes": 0,
                    "total_ms": elapsed,
                    "per_change_us": elapsed * 1000.0 / take as f64,
                }));
            }
            Ok(serde_json::Value::Null)
        }

        /// Retrieve one query as `(unit id, score)` pairs.
        fn search(&self, values: &[f32]) -> Result<Vec<(i64, f32)>, IndexError> {
            let query = QueryVector {
                space_key: self.space.space_key.as_str(),
                values,
            };
            #[cfg(feature = "vector-challenger-usearch")]
            if let Some(index) = &self.usearch {
                return unit_hits(index.search(&query, UnitFilter::All, self.depth)?);
            }
            if let Some(index) = &self.flat {
                return unit_hits(index.search(&query, UnitFilter::All, self.depth)?);
            }
            let unavailable = || IndexError::Unavailable {
                kind: seeky_core::IndexKind::Vector,
            };
            let store = self.store.as_ref().ok_or_else(unavailable)?;
            let snapshot = store.read().map_err(|_| unavailable())?;
            let index = snapshot
                .vector(Modality::Text)
                .map_err(|_| unavailable())?
                .ok_or_else(unavailable)?;
            unit_hits(index.search(&query, UnitFilter::All, self.depth)?)
        }

        /// Shut the component down and measure the bytes it owns.
        fn close_and_measure(&mut self) -> u64 {
            self.flat = None;
            #[cfg(feature = "vector-challenger-usearch")]
            {
                self.usearch = None;
            }
            if let Some(store) = self.store.take() {
                let _ = store.shutdown();
            }
            if let Some(directory) = &self.data_dir {
                // The as-built vectors live in the store file beside the
                // lexical component the deployment pays anyway; the report
                // says so where it prints this figure.
                self.component_bytes = directory_bytes(directory);
            }
            self.component_bytes
        }
    }

    /// Hits as `(unit id, score)`, in the backend's order.
    fn unit_hits(hits: Vec<seeky_core::Scored<UnitRef>>) -> Result<Vec<(i64, f32)>, IndexError> {
        Ok(hits
            .into_iter()
            .map(|hit| match hit.unit {
                UnitRef::Passage(id) => (id.0, hit.score),
                UnitRef::Visual(id) => (id.0, hit.score),
            })
            .collect())
    }

    fn index_free(config: &FlatConfig) -> f64 {
        config.bytes_per_dimension()
    }

    struct UnlimitedDisk;

    impl DiskSpace for UnlimitedDisk {
        fn free_bytes(&self) -> std::io::Result<u64> {
            Ok(u64::MAX)
        }
    }

    /// Bytes of every file under `directory`.
    fn directory_bytes(directory: &Path) -> u64 {
        let Ok(entries) = std::fs::read_dir(directory) else {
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
}
