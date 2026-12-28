//! `seeky-bench`: the internal headless benchmark harness (SPEC-0003).
//!
//! This tool never ships (ADR-0008). It is the only bridge between
//! `seeky-engine` and `seeky-eval`; it contains no second metric
//! implementation. All input validation happens before the engine is opened.

#![allow(clippy::print_stdout)]

pub mod artifact;
pub mod bakeoff;
mod blind;
pub mod corpus;
pub mod desk_check;
pub mod desk_corpus;
pub mod desk_questions;
pub mod engine;
pub mod environment;
pub mod gate;
pub mod idle;
mod modes;
pub mod ocr;
pub mod perf;
pub mod private_index;
pub mod ranking;
mod score_fit;
mod score_inputs;
pub mod smoke_gate;
mod stages;

use artifact::ArtifactDir;
use corpus::BenchPaths;
use seeky_engine::GovernorMode;
use seeky_eval::{MetricSelection, Split, StatsOptions};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Default statistics seed (SPEC-0003 section 5.3).
pub const DEFAULT_SEED: &str = "seeky-eval-v1";
/// Default evaluation depth.
pub const DEFAULT_LIMIT: usize = 100;
/// Required macro metrics.
///
/// Duplicate metrics are requested with every quality report so gate Q4's
/// `CollapsibleDuplicateRate@10` and family `Recall@10` (SPEC-0003-R33,
/// ADR-0036) are recorded beside the all-kinds `DuplicateRate@10`; on a
/// dataset without cluster labels they are reported unavailable, never 0.
pub const DEFAULT_METRICS: [&str; 9] = [
    "ndcg_10",
    "condensed_ndcg_10",
    "unjudged_rate_10",
    "mrr_10",
    "recall_100",
    "success_1",
    "duplicate_rate_10",
    "collapsible_duplicate_rate_10",
    "family_recall_10",
];

/// A typed failure carrying the SPEC-0003 exit code.
#[derive(Debug)]
pub struct Failure {
    /// Process exit code.
    pub code: i32,
    /// Human-readable message (never query text, content, or user paths).
    pub message: String,
}

impl Failure {
    /// Usage or configuration error (exit 2).
    pub fn usage(message: impl Into<String>) -> Self {
        Self {
            code: 2,
            message: message.into(),
        }
    }

    /// Dataset or judgment validation error (exit 3).
    pub fn dataset(message: impl Into<String>) -> Self {
        Self {
            code: 3,
            message: message.into(),
        }
    }

    /// Engine or index unavailability (exit 4).
    pub fn engine(message: impl Into<String>) -> Self {
        Self {
            code: 4,
            message: message.into(),
        }
    }

    /// Statistics or report validation error (exit 5).
    pub fn report(message: impl Into<String>) -> Self {
        Self {
            code: 5,
            message: message.into(),
        }
    }

    /// Gate failure (exit 6).
    pub fn gate(message: impl Into<String>) -> Self {
        Self {
            code: 6,
            message: message.into(),
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for Failure {}

/// Result alias for the harness.
pub type Result<T> = std::result::Result<T, Failure>;

/// Parsed command line.
#[derive(Debug, Default)]
pub struct Parsed {
    values: BTreeMap<String, Vec<String>>,
    flags: BTreeSet<String>,
}

impl Parsed {
    pub(crate) fn value(&self, name: &str) -> Option<&str> {
        self.values
            .get(name)
            .and_then(|values| values.first())
            .map(String::as_str)
    }

    pub(crate) fn values(&self, name: &str) -> &[String] {
        self.values.get(name).map(Vec::as_slice).unwrap_or_default()
    }

    pub(crate) fn flag(&self, name: &str) -> bool {
        self.flags.contains(name)
    }

    pub(crate) fn required(&self, name: &str) -> Result<&str> {
        self.value(name)
            .ok_or_else(|| Failure::usage(format!("missing required flag {name}")))
    }
}

const BOOL_FLAGS: [&str; 11] = [
    "--help",
    "--code-enabled",
    "--fresh",
    "--require-clean",
    "--overwrite",
    "--without-pdf",
    "--with-images",
    "--reranker",
    "--cpu-sets",
    "--ocr",
    "--stages",
];

const REPEATABLE: [&str; 4] = ["--candidate", "--pair", "--gate-id", "--leave-out"];

pub(crate) fn parse_flags(args: &[String], allowed: &[&str]) -> Result<Parsed> {
    let mut parsed = Parsed::default();
    let mut index = 0;
    while index < args.len() {
        let token = &args[index];
        if token == "--" {
            index += 1;
            continue;
        }
        if !allowed.contains(&token.as_str()) {
            return Err(Failure::usage(format!("unknown flag {token}")));
        }
        if BOOL_FLAGS.contains(&token.as_str()) {
            parsed.flags.insert(token.clone());
            index += 1;
            continue;
        }
        let value = args
            .get(index + 1)
            .ok_or_else(|| Failure::usage(format!("{token} requires a value")))?;
        if value.starts_with("--") {
            return Err(Failure::usage(format!("{token} requires a value")));
        }
        if parsed.values.contains_key(token) && !REPEATABLE.contains(&token.as_str()) {
            return Err(Failure::usage(format!("duplicate flag {token}")));
        }
        parsed
            .values
            .entry(token.clone())
            .or_default()
            .push(value.clone());
        index += 2;
    }
    Ok(parsed)
}

/// Run one command. Returns `Ok(())` on success.
pub fn run(args: Vec<String>) -> Result<()> {
    let paths = BenchPaths::discover()?;
    run_with_paths(&paths, args)
}

/// Run one command against explicit benchmark roots (used by offline fixtures).
#[allow(clippy::needless_pass_by_value)] // the binary edge owns its argv
pub fn run_with_paths(paths: &BenchPaths, args: Vec<String>) -> Result<()> {
    let Some(command) = args.first().cloned() else {
        print_usage();
        return Err(Failure::usage("missing subcommand"));
    };
    if command == "--help" || command == "-h" || command == "help" {
        print_usage();
        return Ok(());
    }
    let rest = &args[1..];
    if rest.iter().any(|token| token == "--help") {
        print_usage();
        return Ok(());
    }
    match command.as_str() {
        "index" => command_index(paths, rest, None),
        "eval" => command_eval(paths, rest),
        "perf" => command_perf(paths, rest, None),
        "ocr" => command_ocr(paths, rest),
        "compare" => command_compare(paths, rest),
        "bakeoff" => bakeoff::command(paths, rest),
        "blind" => blind::command(paths, rest),
        "idle" => idle::command(rest),
        "modes" => modes::command(rest),
        "desk-check" => desk_check::command(paths, rest),
        "desk-questions" => desk_corpus::command(paths, rest),
        "score-inputs" => score_inputs::command(paths, rest),
        "usual-range" => score_inputs::usual_range(paths, rest),
        "score-fit" => score_fit::command(paths, rest),
        "report" => command_report(rest),
        perf::startup::PROBE_COMMAND => command_startup_probe(rest),
        other => Err(Failure::usage(format!("unknown subcommand {other}"))),
    }
}

fn print_usage() {
    println!(
        "seeky-bench (internal, never shipped)\n\n\
         Usage:\n\
           seeky-bench index   --corpus <id> --data-dir <dir> --config <path> --output <dir> [--code-enabled] [--fresh] [--without-pdf] [--with-images]\n\
           seeky-bench eval    --corpus <id> --split <dev|test> --config <path> --data-dir <dir> --output <dir> [--judgment-set <id>] [--system-id <id>] [--limit <1..=1000>] [--code-enabled] [--purpose <screen|deploy|confirm>] [--confirmation <path>] [--baseline <results.json>] [--require-clean] [--seed <seed>]\n\
           seeky-bench perf    --corpus <id> --config <path> --data-dir <dir> --output <dir> [--suite <s>] [--stage <single|instant|hybrid|refined|reranked>] [--query-cache <cold|warm>] [--interference-corpus <id>] [--indexing-mode <default|full>] [--search-gap <ms>] [--repetitions <n>] [--queries <n>] [--tier <T0|T1|T1-emulated|T2>] [--cpus <list>] [--memory-limit <bytes>] [--code-enabled] [--without-pdf]\n\
           seeky-bench compare --baseline <results.json> --candidate <results.json> [--candidate <results.json> ...] [--repeat-candidate <results.json>] [--gate <wp1.8>] [--baseline-commit <sha>] [--allow-config-change <ADR-NNNN>] --output <dir> [--seed <seed>]\n\
           seeky-bench compare --pair <baseline.json>,<candidate.json> [--pair ...] [--allow-config-change <ADR-NNNN>] --output <dir> [--seed <seed>]\n\
           seeky-bench bakeoff <area> --stage <screen|deploy|confirm> --candidates <file> --corpus <id> --output <dir> [--split <dev|test>] [--judgment-set <id>] [--tier <T0|T1|T1-emulated|T2>] [--config <path>] [--data-dir <dir>] [--confirmation <manifest.json>] [--cpus <list>] [--memory-limit <bytes>]\n\
           seeky-bench blind   --index <dir> --queries <file> --lists <file> [--config <path>] [--depth <1..=50>]\n\
           seeky-bench blind   --baseline <lists> --candidate <lists> --output <dir>\n\
           seeky-bench blind   --score <answers.json> --key <key.json>\n\
           seeky-bench ocr     --pages <dir> --output <dir> [--repetitions <n>] [--no-text <n>] [--backend <cpu|webgpu|auto>] [--corpus <id> --config <path> --data-dir <dir>] [--text-dir <empty dir>]\n\
                               --text-dir writes the recognized text of each page under its number, outside every Git repository; for public test pages only. Without it no text is written.\n\
           seeky-bench idle    --config <path> --data-dir <empty dir> --output <dir> [--seconds <n>] [--samples <n>] [--soak-seconds <n>]\n\
           seeky-bench modes   --work <text|ocr> --backend <cpu|webgpu> --threads <n> [--cores <any|efficient|performance>] [--quality <system|eco|high>] [--cpu-sets] [--seconds <1..=120>] [--pages <dir>] --output <dir>\n\
           seeky-bench modes   --work engine --backend <cpu|webgpu> --mode <default|full> --folder <dir> --data-dir <empty dir> [--ocr] [--stages] --output <dir>\n\
           seeky-bench desk-check --index <dir> --output <dir> [--config <path>] [--per-kind <1..=1000>] [--baseline <desk-check.json>] [--allow-config-change <ADR-NNNN>] [--seed <seed>] [--questions-from <dir>] [--leave-out <folder> ...]\n\
           seeky-bench desk-questions --corpus <id> --per-kind <n> --output <file> [--seed <seed>] [--missing <file.jsonl>] [--changed <n>]\n\
           seeky-bench score-inputs --corpus <id> --split dev --config <path> --data-dir <dir> --output <dir> [--judgment-set <id>] [--limit <1..=1000>] [--seed <seed>] [--code-enabled] [--reranker]\n\
           seeky-bench usual-range  --inputs <dir> --output <dir>\n\
           seeky-bench score-fit    --inputs <dir> --grid <file> --baseline <results.json> --output <dir> [--usual-range <x>]\n\
           seeky-bench report  --results <results.json> --output <summary.md> [--overwrite]\n\n\
         All commands emit exit code 0 only on success."
    );
}

fn parse_split(value: &str) -> Result<Split> {
    match value {
        "dev" => Ok(Split::Dev),
        "test" => Ok(Split::Test),
        other => Err(Failure::usage(format!("unknown split {other}"))),
    }
}

fn parse_limit(value: &str) -> Result<usize> {
    let limit: usize = value
        .parse()
        .map_err(|_| Failure::usage("--limit must be an integer"))?;
    if !(1..=1000).contains(&limit) {
        return Err(Failure::usage("--limit must be in 1..=1000"));
    }
    Ok(limit)
}

fn seed_of(parsed: &Parsed) -> String {
    parsed.value("--seed").unwrap_or(DEFAULT_SEED).to_string()
}

fn metric_ids() -> Vec<String> {
    DEFAULT_METRICS.iter().map(|id| (*id).to_string()).collect()
}

fn selection() -> Result<MetricSelection> {
    MetricSelection::from_ids(&DEFAULT_METRICS).map_err(|error| Failure::report(error.to_string()))
}

fn report_metadata(
    parsed: &Parsed,
    area: &str,
    title: &str,
    work_package: &str,
    spec: &str,
) -> seeky_eval::ReportMetadata {
    seeky_eval::ReportMetadata {
        work_package: parsed
            .value("--work-package")
            .unwrap_or(work_package)
            .to_string(),
        spec: parsed.value("--spec").unwrap_or(spec).to_string(),
        area: parsed.value("--area").unwrap_or(area).to_string(),
        title: parsed.value("--title").unwrap_or(title).to_string(),
        hypothesis: parsed.value("--hypothesis").unwrap_or_default().to_string(),
        gate_ids: parsed.values("--gate-id").to_vec(),
    }
}

fn now_rfc3339() -> String {
    environment::rfc3339_now()
}

fn run_id(prefix: &str) -> String {
    let stamp = now_rfc3339()
        .replace(['-', ':'], "")
        .replace(['T', 'Z'], "");
    let stamp = stamp.split('.').next().unwrap_or(&stamp).to_string();
    format!("{stamp}-{prefix}")
}

const METADATA_FLAGS: [&str; 6] = [
    "--work-package",
    "--spec",
    "--area",
    "--title",
    "--hypothesis",
    "--gate-id",
];

fn common_metadata_allowed(allowed: &mut Vec<&str>) {
    for flag in METADATA_FLAGS {
        allowed.push(flag);
    }
    allowed.push("--seed");
}

// ---------------------------------------------------------------------------
// index
// ---------------------------------------------------------------------------

/// What gives an open engine stand-ins for the models that it does not load.
type StandIn<'a> = &'a dyn Fn(&seeky_engine::Engine) -> seeky_engine::Result<()>;

/// `index` with the models that `stand_in` installs, for the tests of the
/// harness: no test has the files of a model, and recognition needs a text
/// model and one that reads pictures.
///
/// # Errors
///
/// As the command.
#[doc(hidden)]
pub fn run_index_with(paths: &BenchPaths, args: &[String], stand_in: StandIn<'_>) -> Result<()> {
    command_index(paths, args, Some(stand_in))
}

/// `perf` with the models that `stand_in` installs, as [`run_index_with`].
///
/// # Errors
///
/// Those of `seeky-bench perf`.
#[doc(hidden)]
pub fn run_perf_with(paths: &BenchPaths, args: &[String], stand_in: StandIn<'_>) -> Result<()> {
    command_perf(paths, args, Some(stand_in))
}

fn command_index(paths: &BenchPaths, args: &[String], stand_in: Option<StandIn<'_>>) -> Result<()> {
    let mut allowed = vec![
        "--corpus",
        "--data-dir",
        "--config",
        "--output",
        "--fresh",
        "--code-enabled",
        "--without-pdf",
        "--with-images",
    ];
    common_metadata_allowed(&mut allowed);
    let parsed = parse_flags(args, &allowed)?;
    let corpus_id = parsed.required("--corpus")?.to_string();
    let data_dir = PathBuf::from(parsed.required("--data-dir")?);
    let config_path = PathBuf::from(parsed.required("--config")?);
    let output = PathBuf::from(parsed.required("--output")?);
    let code_enabled = parsed.flag("--code-enabled");
    let fresh = parsed.flag("--fresh");
    let without_pdf = parsed.flag("--without-pdf");
    let with_images = parsed.flag("--with-images");

    let config = environment::load_run_config(&config_path)?;
    let corpus = corpus::resolve(paths, &corpus_id, code_enabled)?;

    // The corpus must validate before the engine is opened.
    let corpus_hash = corpus::corpus_hash_for_index(&corpus)?;
    // SPEC-0003-R40: an SDC tree must carry its declared dates.
    corpus::check_sdc_declared_mtimes(&corpus)?;

    // Refuse to reuse an incompatible data directory before creating anything.
    let sidecar_path = engine::sidecar_path(&data_dir);
    let nonempty = engine::is_nonempty(&data_dir)?;
    if nonempty && !fresh {
        return Err(Failure::usage(
            "--fresh is required to reuse a nonempty data directory",
        ));
    }
    if nonempty && !sidecar_path.is_file() {
        return Err(Failure::engine(
            "INDEX_INCOMPATIBLE: the data directory has no index metadata",
        ));
    }

    engine::require_pdf_reader(
        &corpus.roots,
        engine::finds_pdf_reader(&data_dir)?,
        without_pdf,
    )?;
    if with_images {
        engine::require_recognizer(Some(&data_dir), &config, stand_in.is_some())?;
    }

    let started = std::time::Instant::now();
    let adapter = engine::EngineAdapter::open_choosing_pdf(&data_dir, &config, without_pdf)?;
    let snapshot = adapter
        .engine()
        .config_snapshot()
        .map_err(|error| Failure::engine(error.to_string()))?;
    let existing = nonempty
        .then(|| {
            engine::verify_index(
                adapter.engine(),
                &sidecar_path,
                &corpus,
                &corpus_hash,
                code_enabled,
            )
        })
        .transpose()?;
    // After the configuration is read: a later run of the tests has no
    // stand-in, and the configuration of their index has to be one that it can
    // match.
    if let Some(install) = stand_in {
        install(adapter.engine()).map_err(engine::engine_failure)?;
    }
    let run = seeky_eval::IndexReaders {
        images: with_images,
        ..adapter.readers()
    };
    if let Some(existing) = existing {
        engine::require_same_readers(&existing.readers, run.clone())?;
    }
    if !with_images {
        engine::note_left_out_pictures(&corpus.roots)?;
    }
    let root_labels = adapter.index_roots(&corpus, with_images)?;
    let status = adapter
        .engine()
        .status()
        .map_err(|error| Failure::engine(error.to_string()))?;
    let snapshot_json = snapshot.canonical_json();
    let elapsed_ms = started.elapsed().as_millis() as u64;
    // Only the index says which model recognized its text.
    let readers = seeky_eval::IndexReaders {
        recognizer: private_index::readers(adapter.engine())?.recognizer,
        ..run
    };
    adapter
        .shutdown()
        .map_err(|error| Failure::engine(error.to_string()))?;

    let metadata = engine::IndexMetadata {
        schema_version: engine::SIDECAR_SCHEMA,
        corpus_id: corpus.id.clone(),
        corpus_hash: corpus_hash.clone(),
        code_enabled,
        config_hash: environment::index_config_hash(&snapshot_json)?,
        models: environment::snapshot_models(&snapshot_json),
        counts: engine::IndexCounts {
            documents: status.counts.documents,
            chunks: status.counts.chunks,
        },
        timings: engine::IndexTimings { elapsed_ms },
        roots: root_labels,
        readers,
    };
    engine::write_sidecar(&sidecar_path, &metadata)?;

    let artifacts = ArtifactDir::new(&output)?;
    artifacts.write_json("index.json", &metadata)?;
    artifacts.commit()?;

    println!(
        "indexed {} documents / {} chunks into <data-dir> ({} ms)",
        metadata.counts.documents, metadata.counts.chunks, elapsed_ms
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// eval
// ---------------------------------------------------------------------------

struct EvalInput {
    split: Split,
    config_path: PathBuf,
    data_dir: PathBuf,
    output: PathBuf,
    system_id: String,
    limit: usize,
    code_enabled: bool,
    confirmation: Option<PathBuf>,
    baseline: Option<PathBuf>,
    seed: String,
    metadata: seeky_eval::ReportMetadata,
    command: Vec<String>,
}

fn command_eval(paths: &BenchPaths, args: &[String]) -> Result<()> {
    let mut allowed = vec![
        "--corpus",
        "--split",
        "--config",
        "--data-dir",
        "--output",
        "--judgment-set",
        "--system-id",
        "--limit",
        "--purpose",
        "--confirmation",
        "--baseline",
        "--candidate",
        "--repeat-candidate",
        "--gate",
        "--baseline-commit",
        "--tier",
        "--cpus",
        "--memory-limit",
        "--suite",
        "--stage",
        "--repetitions",
        "--queries",
        "--code-enabled",
        "--require-clean",
    ];
    common_metadata_allowed(&mut allowed);
    let parsed = parse_flags(args, &allowed)?;

    let split = parse_split(parsed.required("--split")?)?;
    let corpus_id = parsed.required("--corpus")?.to_string();
    let config_path = PathBuf::from(parsed.required("--config")?);
    let data_dir = PathBuf::from(parsed.required("--data-dir")?);
    let output = PathBuf::from(parsed.required("--output")?);
    let limit = match parsed.value("--limit") {
        Some(value) => parse_limit(value)?,
        None => DEFAULT_LIMIT,
    };
    let code_enabled = parsed.flag("--code-enabled");
    let purpose = parsed
        .value("--purpose")
        .unwrap_or(if split == Split::Test {
            "confirm"
        } else {
            "screen"
        })
        .to_string();
    let confirmation = parsed.value("--confirmation").map(PathBuf::from);
    let baseline = parsed.value("--baseline").map(PathBuf::from);
    let require_clean = parsed.flag("--require-clean");
    let judgment_set = parsed.value("--judgment-set").map(str::to_string);
    let system_id = parsed.value("--system-id").map(str::to_string);
    let seed = seed_of(&parsed);

    if selection()?.max_cutoff() as usize > limit {
        return Err(Failure::report(format!(
            "INSUFFICIENT_DEPTH: --limit {limit} is below the largest metric cutoff"
        )));
    }
    match (split, purpose.as_str()) {
        (Split::Dev, "screen" | "deploy" | "confirm") => {}
        (Split::Test, "confirm") => {}
        (Split::Test, other) => {
            return Err(Failure::usage(format!(
                "test split requires --purpose confirm (got {other})"
            )));
        }
        (Split::Dev, other) => {
            return Err(Failure::usage(format!("unknown --purpose {other}")));
        }
    }
    if split == Split::Test {
        if confirmation.is_none() {
            return Err(Failure::usage("test split requires --confirmation"));
        }
        if baseline.is_some() {
            return Err(Failure::usage("--baseline is rejected for test runs"));
        }
        if judgment_set.is_some() {
            return Err(Failure::usage("--judgment-set is rejected for test runs"));
        }
        if code_enabled {
            return Err(Failure::usage("--code-enabled is rejected for test runs"));
        }
    }
    if split == Split::Dev && purpose == "confirm" {
        // Dry validation of confirmation metadata only; never touches test.
        return gate::dry_validate_confirmation(paths, confirmation.as_deref());
    }

    let config = environment::load_run_config(&config_path)?;
    let corpus = corpus::resolve(paths, &corpus_id, code_enabled)?;
    let evaluation_configuration = corpus.evaluation_configuration(code_enabled);
    let dataset = corpus::load_dataset(
        &corpus,
        split,
        evaluation_configuration,
        judgment_set.as_deref(),
    )
    .map_err(|error| Failure::dataset(error.to_string()))?;
    if dataset.split != split {
        return Err(Failure::dataset("dataset split does not match the request"));
    }

    let input = EvalInput {
        split,
        config_path,
        data_dir,
        output,
        system_id: system_id.unwrap_or_default(),
        limit,
        code_enabled,
        confirmation,
        baseline,
        seed,
        metadata: report_metadata(
            &parsed,
            &corpus.id,
            &format!("eval {} {:?}", corpus.id, split),
            "WP-1.2",
            "SPEC-0003",
        ),
        command: args.to_vec(),
    };

    if split == Split::Test || require_clean {
        gate::require_clean_tree(&paths.root)?;
    }

    eval::execute(paths, &corpus, &dataset, &config, &input)
}

mod eval;

// ---------------------------------------------------------------------------
// perf
// ---------------------------------------------------------------------------

fn command_perf(paths: &BenchPaths, args: &[String], stand_in: Option<StandIn<'_>>) -> Result<()> {
    let mut allowed = vec![
        "--corpus",
        "--config",
        "--data-dir",
        "--output",
        "--suite",
        "--stage",
        "--query-cache",
        "--repetitions",
        "--queries",
        "--queries-file",
        "--interference-corpus",
        "--indexing-mode",
        "--search-gap",
        "--tier",
        "--cpus",
        "--memory-limit",
        "--code-enabled",
        "--without-pdf",
    ];
    common_metadata_allowed(&mut allowed);
    let parsed = parse_flags(args, &allowed)?;
    // `--split` is not an allowed value flag for perf, so parsing rejects it
    // before any engine work; keep an explicit conflict check for clarity.
    if parsed.value("--split").is_some() {
        return Err(Failure::usage("perf never runs the test split"));
    }
    let corpus_id = parsed.required("--corpus")?.to_string();
    let config_path = PathBuf::from(parsed.required("--config")?);
    let data_dir = PathBuf::from(parsed.required("--data-dir")?);
    let output = PathBuf::from(parsed.required("--output")?);
    let code_enabled = parsed.flag("--code-enabled");
    let queries_file = parsed.value("--queries-file").map(PathBuf::from);

    // Every flag is validated before any dataset or engine work.
    let suites = perf::Suites::parse(parsed.value("--suite").unwrap_or("all"))?;
    let interference_id = parsed.value("--interference-corpus");
    if interference_id.is_some_and(|id| !suites.interference || id == corpus_id) {
        return Err(Failure::usage(
            "--interference-corpus requires the interference suite and a different corpus ID",
        ));
    }
    let indexing_mode = match parsed.value("--indexing-mode") {
        Some(_) if !suites.interference => {
            return Err(Failure::usage(
                "--indexing-mode requires the interference suite",
            ));
        }
        None | Some("default") => GovernorMode::Default,
        Some("full") => GovernorMode::FullSpeed,
        Some(_) => return Err(Failure::usage("--indexing-mode must be default or full")),
    };
    let search_gap_ms = match parsed.value("--search-gap") {
        Some(_) if !suites.interference => {
            return Err(Failure::usage(
                "--search-gap requires the interference suite",
            ));
        }
        None => 0,
        Some(value) => value
            .parse::<u64>()
            .ok()
            .filter(|gap| *gap <= perf::MAX_SEARCH_GAP_MS)
            .ok_or_else(|| {
                Failure::usage(
                    "--search-gap must be a whole number of milliseconds from 0 to 10000",
                )
            })?,
    };
    let stage = perf::parse_stage(parsed.value("--stage").unwrap_or("single"))?;
    let query_cache =
        perf::suites::QueryCacheMode::parse(parsed.value("--query-cache").unwrap_or("warm"))?;
    let repetitions = match parsed.value("--repetitions") {
        Some(value) => perf::parse_positive("--repetitions", value, 1_000_000)?,
        None => perf::DEFAULT_REPETITIONS,
    };
    let queries = parsed
        .value("--queries")
        .map(|value| perf::parse_positive("--queries", value, perf::MAX_QUERIES as u64))
        .transpose()?
        .map(|value| value as usize);
    let tier = perf::budget::Tier::parse(parsed.value("--tier").unwrap_or("T2"))?;
    let cpus = parsed
        .value("--cpus")
        .map(|value| {
            perf::platform::parse_cpu_list(value)
                .map_err(|error| Failure::usage(format!("--cpus: {error}")))
        })
        .transpose()?;
    let memory_limit_bytes = parsed
        .value("--memory-limit")
        .map(|value| perf::parse_positive("--memory-limit", value, u64::MAX))
        .transpose()?;
    let declaration = perf::budget::TierDeclaration {
        tier,
        cpus,
        memory_limit_bytes,
    };
    let host = perf::capture_host();
    perf::budget::validate_tier(&declaration, &host)?;

    let config = environment::load_run_config(&config_path)?;
    let corpus = corpus::resolve(paths, &corpus_id, code_enabled)?;
    let interference_corpus = interference_id
        .map(|id| -> Result<_> {
            let background = corpus::resolve(paths, id, code_enabled)?;
            let hash = corpus::corpus_hash_for_interference(&background)?;
            Ok((background, hash))
        })
        .transpose()?;
    let evaluation_configuration = corpus.evaluation_configuration(code_enabled);
    let dataset = match queries_file.as_deref() {
        Some(path) => corpus::load_perf_queries_file(&corpus, path, evaluation_configuration)?,
        None => {
            let loaded = corpus::load_dataset(&corpus, Split::Dev, evaluation_configuration, None)
                .map_err(|error| Failure::dataset(error.to_string()))?;
            corpus::PerfDataset::from_dataset(&loaded, &corpus.visibility)?
        }
    };
    let options = perf::PerfOptions {
        suites,
        stage,
        query_cache,
        without_pdf: parsed.flag("--without-pdf"),
        interference_corpus,
        indexing_mode,
        search_gap: Duration::from_millis(search_gap_ms),
        repetitions,
        queries,
        declaration,
        host,
        config_path,
        seed: seed_of(&parsed),
        metadata: report_metadata(
            &parsed,
            &corpus.id,
            &format!("perf {} {}", corpus.id, tier.as_str()),
            "WP-1.6",
            "SPEC-0003",
        ),
    };
    perf::run(
        paths, &corpus, &dataset, &config, &data_dir, &output, &options, args, stand_in,
    )
}

// ---------------------------------------------------------------------------
// ocr
// ---------------------------------------------------------------------------

/// `seeky-bench ocr`: OCR Stage B (WP-3.8 slice 5). With `--corpus`,
/// `--config`, and `--data-dir` it also measures S2/S5 while OCR runs.
fn command_ocr(paths: &BenchPaths, args: &[String]) -> Result<()> {
    let mut allowed = vec![
        "--pages",
        "--output",
        "--repetitions",
        "--no-text",
        "--corpus",
        "--config",
        "--data-dir",
        "--queries",
        "--search-repetitions",
        "--backend",
        "--text-dir",
    ];
    common_metadata_allowed(&mut allowed);
    let parsed = parse_flags(args, &allowed)?;
    let options = ocr::OcrOptions {
        pages: PathBuf::from(parsed.required("--pages")?),
        output: PathBuf::from(parsed.required("--output")?),
        text_dir: parsed.value("--text-dir").map(PathBuf::from),
        repetitions: match parsed.value("--repetitions") {
            Some(value) => perf::parse_positive("--repetitions", value, 1_000)?,
            None => 5,
        },
        no_text: match parsed.value("--no-text") {
            Some(value) => perf::parse_positive("--no-text", value, 100_000)? as usize,
            None => 200,
        },
        seed: seed_of(&parsed),
        backend: ocr::OcrBackend::parse(parsed.value("--backend").unwrap_or("auto"))?,
    };
    let search = match parsed.value("--data-dir") {
        None => None,
        Some(data_dir) => {
            let config = environment::load_run_config(Path::new(parsed.required("--config")?))?;
            let corpus = corpus::resolve(paths, parsed.required("--corpus")?, false)?;
            let configuration = corpus.evaluation_configuration(false);
            let loaded = corpus::load_dataset(&corpus, Split::Dev, configuration, None)
                .map_err(|error| Failure::dataset(error.to_string()))?;
            let dataset = corpus::PerfDataset::from_dataset(&loaded, &corpus.visibility)?;
            let limit = match parsed.value("--queries") {
                Some(value) => perf::parse_positive("--queries", value, 10_000)? as usize,
                None => 100,
            };
            Some(ocr::SearchSide::open(
                Path::new(data_dir),
                &config,
                dataset.queries.iter().take(limit).cloned().collect(),
                match parsed.value("--search-repetitions") {
                    Some(value) => perf::parse_positive("--search-repetitions", value, 1_000)?,
                    None => 3,
                },
            )?)
        }
    };
    let result = ocr::run(&options, search)?;
    println!(
        "ocr: {} pages, O1 p95 {:.1} ms, O2 added {} bytes, O4b {}/{}",
        result["pages"]["count"],
        result["O1"]["p95_ms"].as_f64().unwrap_or(f64::NAN),
        result["O2"]["added_rss_bytes"],
        result["O4b"]["images_with_text"],
        result["O4b"]["images"],
    );
    Ok(())
}

/// Hidden child process for the cold-start suite (never documented).
fn command_startup_probe(args: &[String]) -> Result<()> {
    let parsed = parse_flags(args, &["--data-dir", "--config"])?;
    let data_dir = PathBuf::from(parsed.required("--data-dir")?);
    let config = environment::load_run_config(Path::new(parsed.required("--config")?))?;
    perf::startup::run_probe(&data_dir, &config)
}

// ---------------------------------------------------------------------------
// compare
// ---------------------------------------------------------------------------

fn command_compare(paths: &BenchPaths, args: &[String]) -> Result<()> {
    let mut allowed = vec![
        "--baseline",
        "--candidate",
        "--pair",
        "--repeat-candidate",
        "--gate",
        "--baseline-commit",
        "--allow-config-change",
        "--output",
    ];
    common_metadata_allowed(&mut allowed);
    let parsed = parse_flags(args, &allowed)?;
    let mut pairs = compared_pairs(&parsed)?;
    let allow_config_change = parsed.value("--allow-config-change").map(str::to_string);
    if let Some(adr) = allow_config_change.as_deref()
        && !smoke_gate::is_valid_adr_id(adr)
    {
        return Err(Failure::usage(
            "--allow-config-change must name an ADR identifier (for example ADR-0027)",
        ));
    }
    let seed = seed_of(&parsed);
    let metadata = report_metadata(
        &parsed,
        "comparison",
        "paired comparison",
        "WP-1.2",
        "SPEC-0003",
    );
    if pairs.len() > 1 {
        return gate::compare_pairs(
            paths,
            &pairs,
            allow_config_change.as_deref(),
            Path::new(parsed.required("--output")?),
            &seed,
            metadata,
            args,
        );
    }
    // One pair is an ordinary comparison.
    let (baseline_path, candidates) = match pairs.pop() {
        Some((baseline, candidate)) => (baseline, vec![candidate]),
        None => {
            let candidates = parsed.values("--candidate").iter().map(PathBuf::from);
            (
                PathBuf::from(parsed.required("--baseline")?),
                candidates.collect(),
            )
        }
    };
    if candidates.is_empty() {
        return Err(Failure::usage("compare requires at least one --candidate"));
    }
    let repeat = parsed.value("--repeat-candidate").map(PathBuf::from);
    gate::compare(
        paths,
        &baseline_path,
        &candidates,
        repeat.as_deref(),
        parsed.value("--gate"),
        parsed.value("--baseline-commit"),
        allow_config_change.as_deref(),
        Path::new(parsed.required("--output")?),
        &seed,
        metadata,
        args,
    )
}

/// The records of each `--pair <baseline>,<candidate>` (SPEC-0003-R44).
fn compared_pairs(parsed: &Parsed) -> Result<Vec<(PathBuf, PathBuf)>> {
    let pairs = parsed.values("--pair");
    let other_flag = [
        "--baseline",
        "--candidate",
        "--repeat-candidate",
        "--gate",
        "--baseline-commit",
    ]
    .into_iter()
    .find(|flag| parsed.value(flag).is_some());
    if let (false, Some(flag)) = (pairs.is_empty(), other_flag) {
        return Err(Failure::usage(format!("--pair does not go with {flag}")));
    }
    pairs
        .iter()
        .map(|pair| match pair.split(',').collect::<Vec<_>>()[..] {
            [baseline, candidate] if !baseline.is_empty() && !candidate.is_empty() => {
                Ok((PathBuf::from(baseline), PathBuf::from(candidate)))
            }
            _ => Err(Failure::usage(
                "--pair takes <baseline results.json>,<candidate results.json>",
            )),
        })
        .collect()
}

// ---------------------------------------------------------------------------
// report
// ---------------------------------------------------------------------------

fn command_report(args: &[String]) -> Result<()> {
    let parsed = parse_flags(args, &["--results", "--output", "--overwrite"])?;
    let results_path = PathBuf::from(parsed.required("--results")?);
    let output = PathBuf::from(parsed.required("--output")?);
    let overwrite = parsed.flag("--overwrite");
    gate::report(&results_path, &output, overwrite)
}

// ---------------------------------------------------------------------------
// shared helpers used by eval and perf
// ---------------------------------------------------------------------------

pub(crate) fn commit_info(root: &Path) -> Result<seeky_eval::CommitInfo> {
    if !root.join(".git").exists() {
        return Err(Failure::dataset(
            "repository state unavailable: no .git directory under the bench root",
        ));
    }
    let sha = run_git(root, &["rev-parse", "HEAD"])?;
    let status = run_git(root, &["status", "--porcelain"])?;
    Ok(seeky_eval::CommitInfo {
        sha,
        dirty: !status.trim().is_empty(),
    })
}

pub(crate) fn run_git(root: &Path, args: &[&str]) -> Result<String> {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .map_err(|error| Failure::dataset(format!("git unavailable: {error}")))?;
    if !output.status.success() {
        return Err(Failure::dataset("git command failed"));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

pub(crate) fn command_display(
    paths: &BenchPaths,
    substitutions: &[(&Path, &str)],
    args: &[String],
) -> Vec<String> {
    let repo = paths.root.to_string_lossy().replace('\\', "/");
    let repo = repo.trim_end_matches('/').to_string();
    let mut command = vec!["seeky-bench".to_string()];
    for argument in args {
        let normalized = argument.replace('\\', "/");
        if let Some(rest) = normalized.strip_prefix(&format!("{repo}/")) {
            command.push(rest.to_string());
            continue;
        }
        let mut replaced = None;
        for (path, token) in substitutions {
            let path = path.to_string_lossy().replace('\\', "/");
            let path = path.trim_end_matches('/');
            if normalized == path {
                replaced = Some((*token).to_string());
                break;
            }
            if let Some(rest) = normalized.strip_prefix(&format!("{path}/")) {
                replaced = Some(format!("{token}/{rest}"));
                break;
            }
        }
        if let Some(replaced) = replaced {
            command.push(replaced);
        } else if Path::new(argument).is_absolute() {
            command.push("<path>".to_string());
        } else {
            command.push(argument.clone());
        }
    }
    command
}

pub(crate) fn stats_options(seed: &str) -> StatsOptions {
    StatsOptions {
        seed: seed.to_string(),
        ..StatsOptions::default()
    }
}
