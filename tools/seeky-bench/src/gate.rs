//! Test confirmation, append-only exposure, comparison gates, and report
//! rendering (SPEC-0003 R19-R21; the WP-1.8 gate rules live in `smoke_gate`).

use crate::corpus::{BenchPaths, Corpus};
use crate::engine;
use crate::environment::{EvaluationSettings, RERANKER_TASK, sha256_hex};
use crate::{Failure, Result};
use seeky_eval::{
    Artifacts, CommitInfo, ComparedCommits, ComparisonReport, Dataset, DatasetInfo, Decision,
    DecisionStatus, EvaluationConfiguration, EvaluationResult, GateResult, GateStatus,
    JoinedComparison, JoinedSet, KnobValues, PipelineInfo, QueryCategory, Report, ReportKind,
    ReportMetadata, SCHEMA_VERSION, SetPair, SystemInfo, ToolInfo,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct Confirmation {
    schema_version: u32,
    confirmation_id: String,
    created_at: String,
    selected_on: String,
    dev_comparison_sha256: String,
    dataset: ConfirmationDataset,
    split: String,
    systems: Vec<ConfirmationSystem>,
    gates: Vec<String>,
    evaluation: ConfirmationEvaluation,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfirmationDataset {
    id: String,
    corpus_hash: String,
    judgment_set_id: String,
    judgment_set_hash: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfirmationSystem {
    system_id: String,
    config_path: String,
    config_hash: String,
    role: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfirmationEvaluation {
    limit: usize,
    metrics: Vec<String>,
    seed: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LedgerRow {
    schema_version: u32,
    dataset_id: String,
    confirmation_id: String,
    confirmation_sha256: String,
    system_id: String,
    config_hash: String,
    state: String,
    at: String,
    /// The IDs of all systems that the confirmation declares. A row of before
    /// this field has none.
    #[serde(default)]
    systems: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct StartedExposure {
    dataset_id: String,
    confirmation_id: String,
    confirmation_sha256: String,
    system_id: String,
    systems: Vec<(String, String)>,
    output: PathBuf,
    /// Held while the system runs.
    _run: Arc<std::fs::File>,
}

impl StartedExposure {
    /// The system ID declared by the confirmation for this invocation.
    #[must_use]
    pub fn system_id(&self) -> &str {
        &self.system_id
    }
}

fn load_confirmation(path: &Path) -> Result<(Confirmation, String)> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| Failure::usage(format!("cannot read --confirmation: {error}")))?;
    let confirmation: Confirmation = serde_json::from_str(&text)
        .map_err(|error| Failure::usage(format!("invalid confirmation JSON: {error}")))?;
    let sha = sha256_hex(text.as_bytes());
    validate_confirmation_shape(&confirmation)?;
    Ok((confirmation, sha))
}

fn validate_confirmation_shape(confirmation: &Confirmation) -> Result<()> {
    if confirmation.schema_version != 1 {
        return Err(Failure::usage("confirmation schema_version must be 1"));
    }
    if confirmation.confirmation_id.trim().is_empty() {
        return Err(Failure::usage("confirmation_id must be nonempty"));
    }
    if confirmation.split != "test" || confirmation.selected_on != "dev" {
        return Err(Failure::usage(
            "confirmation must select on dev and target the test split",
        ));
    }
    if confirmation.dev_comparison_sha256.len() != 64
        || !confirmation
            .dev_comparison_sha256
            .chars()
            .all(|c| c.is_ascii_hexdigit())
    {
        return Err(Failure::usage(
            "dev_comparison_sha256 must be 64 hexadecimal characters",
        ));
    }
    let mut baseline = 0;
    let mut candidates = 0;
    let mut ids = BTreeSet::new();
    for system in &confirmation.systems {
        if !ids.insert(system.system_id.clone()) {
            return Err(Failure::usage("confirmation system IDs must be unique"));
        }
        match system.role.as_str() {
            "baseline" => baseline += 1,
            "candidate" => candidates += 1,
            other => {
                return Err(Failure::usage(format!("unknown confirmation role {other}")));
            }
        }
        if system.config_hash.len() != 64 {
            return Err(Failure::usage("confirmation config hashes must be SHA-256"));
        }
    }
    if baseline != 1 || candidates > 2 {
        return Err(Failure::usage(
            "confirmation needs exactly one baseline and at most two candidates",
        ));
    }
    if confirmation.evaluation.limit == 0 {
        return Err(Failure::usage("confirmation limit must be positive"));
    }
    Ok(())
}

fn config_relative_path(paths: &BenchPaths, config_path: &Path) -> String {
    let normalized = config_path.to_string_lossy().replace('\\', "/");
    let root = paths.root.to_string_lossy().replace('\\', "/");
    let root = root.trim_end_matches('/');
    if let Some(rest) = normalized.strip_prefix(&format!("{root}/")) {
        return rest.to_string();
    }
    normalized
}

fn validate_confirmation_against(
    paths: &BenchPaths,
    confirmation: &Confirmation,
    dataset: &Dataset,
    config_path: &Path,
    config_hash: &str,
    settings: &EvaluationSettings,
) -> Result<ConfirmationSystem> {
    let declared = &confirmation.dataset;
    let wrong: Vec<String> = [
        ("id", &dataset.id, &declared.id),
        ("corpus_hash", &dataset.corpus_hash, &declared.corpus_hash),
        (
            "judgment_set_id",
            &dataset.judgment_set_id,
            &declared.judgment_set_id,
        ),
        (
            "judgment_set_hash",
            &dataset.judgment_set_hash,
            &declared.judgment_set_hash,
        ),
    ]
    .into_iter()
    .filter(|(_, loaded, declared)| loaded != declared)
    .map(|(field, loaded, declared)| {
        format!("{field}: expected {loaded}, the confirmation has {declared}")
    })
    .collect();
    if !wrong.is_empty() {
        return Err(Failure::dataset(format!(
            "TEST_NOT_ALLOWED: the confirmation does not fit the dataset; {}",
            wrong.join("; ")
        )));
    }
    if confirmation.evaluation.limit != settings.limit
        || confirmation.evaluation.seed != settings.seed
        || confirmation.evaluation.metrics != settings.metrics
    {
        return Err(Failure::usage(
            "TEST_NOT_ALLOWED: confirmation evaluation settings differ from the invocation",
        ));
    }
    let relative = config_relative_path(paths, config_path);
    confirmation
        .systems
        .iter()
        .find(|system| system.config_hash == config_hash && system.config_path == relative)
        .cloned()
        .ok_or_else(|| {
            Failure::dataset(
                "TEST_NOT_ALLOWED: this configuration is not declared by the confirmation",
            )
        })
}

/// Dry validation of confirmation metadata (dev `--purpose confirm`).
pub fn dry_validate_confirmation(paths: &BenchPaths, path: Option<&Path>) -> Result<()> {
    let Some(path) = path else {
        return Err(Failure::usage("--purpose confirm requires --confirmation"));
    };
    let (confirmation, _sha) = load_confirmation(path)?;
    let _ = paths;
    println!(
        "confirmation {} is structurally valid ({} systems)",
        confirmation.confirmation_id,
        confirmation.systems.len()
    );
    Ok(())
}

/// Clean-tree precondition for test runs.
pub fn require_clean_tree(root: &Path) -> Result<()> {
    let inside = crate::run_git(root, &["rev-parse", "--is-inside-work-tree"])
        .map_err(|_| Failure::dataset("TEST_NOT_ALLOWED: not inside a git work tree"))?;
    if inside != "true" {
        return Err(Failure::dataset(
            "TEST_NOT_ALLOWED: not inside a git work tree",
        ));
    }
    let status = crate::run_git(root, &["status", "--porcelain"])?;
    if !status.trim().is_empty() {
        return Err(Failure::dataset(
            "TEST_NOT_ALLOWED: the working tree is dirty",
        ));
    }
    Ok(())
}

fn lock_path(paths: &BenchPaths, dataset_id: &str) -> PathBuf {
    paths.exposures().join(format!("{dataset_id}.lock"))
}

fn ledger_path(paths: &BenchPaths, dataset_id: &str) -> PathBuf {
    paths.exposures().join(format!("{dataset_id}.jsonl"))
}

struct LedgerLock {
    path: PathBuf,
}

impl LedgerLock {
    fn acquire(paths: &BenchPaths, dataset_id: &str) -> Result<Self> {
        std::fs::create_dir_all(paths.exposures()).map_err(|error| {
            Failure::dataset(format!(
                "TEST_NOT_ALLOWED: cannot create the exposure ledger: {error}"
            ))
        })?;
        let path = lock_path(paths, dataset_id);
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|_| {
                Failure::dataset("TEST_NOT_ALLOWED: the exposure ledger is locked by another run")
            })?;
        Ok(Self { path })
    }
}

impl Drop for LedgerLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// A lock of the operating system, held while this process runs `system_id`.
/// It ends with the process, however that ends, so that a failed run can be
/// resumed. It stands in the git directory, where it makes no tree dirty.
fn lock_run(paths: &BenchPaths, dataset_id: &str, system_id: &str) -> Result<std::fs::File> {
    let system = sha256_hex(system_id.as_bytes());
    let name = format!("seeky-exposure-{dataset_id}-{}.lock", &system[..16]);
    let path = crate::run_git(&paths.root, &["rev-parse", "--git-path", &name])?;
    let cannot = |error: std::io::Error| {
        Failure::dataset(format!("TEST_NOT_ALLOWED: cannot lock the run: {error}"))
    };
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(paths.root.join(path))
        .map_err(cannot)?;
    file.try_lock().map_err(|error| match error {
        std::fs::TryLockError::WouldBlock => Failure::dataset(
            "TEST_NOT_ALLOWED: this system already started under the confirmation \
             and another process still runs it",
        ),
        std::fs::TryLockError::Error(error) => cannot(error),
    })?;
    Ok(file)
}

/// The first confirmation other than `id` with a declared system that has no
/// `completed` row. A row without `systems` declares its own system only.
fn unfinished_confirmation<'a>(rows: &'a [LedgerRow], id: &str) -> Option<&'a str> {
    let completed: BTreeSet<(&str, &str)> = rows
        .iter()
        .filter(|row| row.state == "completed")
        .map(|row| (row.confirmation_id.as_str(), row.system_id.as_str()))
        .collect();
    rows.iter()
        .filter(|row| row.confirmation_id != id)
        .find(|row| {
            std::iter::once(&row.system_id)
                .chain(&row.systems)
                .any(|system| !completed.contains(&(&*row.confirmation_id, system.as_str())))
        })
        .map(|row| row.confirmation_id.as_str())
}

fn read_ledger(path: &Path) -> Result<Vec<LedgerRow>> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(Failure::dataset(format!(
                "TEST_NOT_ALLOWED: cannot read the exposure ledger: {error}"
            )));
        }
    };
    let mut rows = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            return Err(Failure::dataset(format!(
                "TEST_NOT_ALLOWED: blank exposure ledger line {}",
                index + 1
            )));
        }
        let row: LedgerRow = serde_json::from_str(line).map_err(|error| {
            Failure::dataset(format!(
                "TEST_NOT_ALLOWED: malformed exposure ledger line {}: {error}",
                index + 1
            ))
        })?;
        if row.schema_version != 1 {
            return Err(Failure::dataset(
                "TEST_NOT_ALLOWED: unsupported exposure ledger schema",
            ));
        }
        rows.push(row);
    }
    Ok(rows)
}

fn append_ledger(path: &Path, row: &LedgerRow) -> Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|error| {
            Failure::dataset(format!(
                "TEST_NOT_ALLOWED: cannot append to the exposure ledger: {error}"
            ))
        })?;
    let line = serde_json::to_string(row)
        .map_err(|error| Failure::dataset(format!("cannot serialize the ledger row: {error}")))?;
    writeln!(file, "{line}")
        .map_err(|error| Failure::dataset(format!("cannot append the ledger row: {error}")))?;
    file.sync_all()
        .map_err(|error| Failure::dataset(format!("cannot flush the ledger row: {error}")))
}

fn write_exposure(output: &Path, value: &Value) -> Result<()> {
    std::fs::create_dir_all(output).map_err(|error| {
        Failure::dataset(format!("cannot create the output directory: {error}"))
    })?;
    let mut text = serde_json::to_string_pretty(value)
        .map_err(|error| Failure::dataset(format!("cannot serialize exposure: {error}")))?;
    text.push('\n');
    let temporary = output.join(".exposure.json.tmp");
    std::fs::write(&temporary, text)
        .map_err(|error| Failure::dataset(format!("cannot write exposure metadata: {error}")))?;
    std::fs::rename(&temporary, output.join("exposure.json"))
        .map_err(|error| Failure::dataset(format!("cannot publish exposure metadata: {error}")))
}

fn exposure_value(
    dataset_id: &str,
    confirmation_id: &str,
    confirmation_sha256: &str,
    systems: &[(String, String)],
    state: &str,
) -> Value {
    json!({
        "schema_version": 1,
        "dataset_id": dataset_id,
        "state": state,
        "confirmation_id": confirmation_id,
        "confirmation_sha256": confirmation_sha256,
        "systems": systems
            .iter()
            .map(|(system_id, config_hash)| json!({
                "system_id": system_id,
                "config_hash": config_hash,
            }))
            .collect::<Vec<_>>(),
        "at": crate::environment::rfc3339_now(),
    })
}

/// Validate the confirmation, append the started ledger row, write the started
/// exposure, and update the first-ever `test_exposure` marker.
#[allow(clippy::too_many_arguments)]
pub fn begin_test_run(
    paths: &BenchPaths,
    corpus: &Corpus,
    dataset: &Dataset,
    confirmation_path: &Path,
    config_path: &Path,
    config_hash: &str,
    settings: &EvaluationSettings,
    output: &Path,
) -> Result<StartedExposure> {
    let (confirmation, sha) = load_confirmation(confirmation_path)?;
    let declared = validate_confirmation_against(
        paths,
        &confirmation,
        dataset,
        config_path,
        config_hash,
        settings,
    )?;
    let _lock = LedgerLock::acquire(paths, &dataset.id)?;
    let ledger = ledger_path(paths, &dataset.id);
    let rows = read_ledger(&ledger)?;

    let own: Vec<&LedgerRow> = rows
        .iter()
        .filter(|row| row.confirmation_id == confirmation.confirmation_id)
        .collect();
    // Otherwise a configuration that was not declared before the first run
    // could see the test split.
    if own.iter().any(|row| {
        row.confirmation_sha256 != sha
            || !confirmation.systems.iter().any(|system| {
                system.system_id == row.system_id && system.config_hash == row.config_hash
            })
    }) {
        return Err(Failure::dataset(
            "TEST_NOT_ALLOWED: the confirmation was changed after its first run",
        ));
    }
    if own
        .iter()
        .any(|row| row.system_id == declared.system_id && row.state == "completed")
    {
        return Err(Failure::dataset(
            "TEST_NOT_ALLOWED: a completed confirmation cannot be rerun",
        ));
    }
    if let Some(other) = unfinished_confirmation(&rows, &confirmation.confirmation_id) {
        return Err(Failure::dataset(format!(
            "TEST_NOT_ALLOWED: the confirmation {other} is not complete"
        )));
    }
    // A system that started and did not complete starts again, and the ledger
    // gets a second `started` row. Only a run that still goes on refuses it.
    let run = lock_run(paths, &dataset.id, &declared.system_id)?;

    append_ledger(
        &ledger,
        &LedgerRow {
            schema_version: 1,
            dataset_id: dataset.id.clone(),
            confirmation_id: confirmation.confirmation_id.clone(),
            confirmation_sha256: sha.clone(),
            system_id: declared.system_id.clone(),
            config_hash: config_hash.to_string(),
            state: "started".to_string(),
            at: crate::environment::rfc3339_now(),
            systems: confirmation
                .systems
                .iter()
                .map(|system| system.system_id.clone())
                .collect(),
        },
    )?;

    let systems: Vec<(String, String)> = confirmation
        .systems
        .iter()
        .map(|system| (system.system_id.clone(), system.config_hash.clone()))
        .collect();
    write_exposure(
        output,
        &exposure_value(
            &dataset.id,
            &confirmation.confirmation_id,
            &sha,
            &systems,
            "started",
        ),
    )?;

    // Also when it is not the first run: the first one may have ended before this.
    mark_test_exposure(corpus)?;

    Ok(StartedExposure {
        dataset_id: dataset.id.clone(),
        confirmation_id: confirmation.confirmation_id,
        confirmation_sha256: sha,
        system_id: declared.system_id,
        systems,
        output: output.to_path_buf(),
        _run: Arc::new(run),
    })
}

/// Record this system's completion and return the updated exposure record.
pub fn complete_test_run(
    paths: &BenchPaths,
    started: &StartedExposure,
    config_hash: &str,
) -> Result<Value> {
    let _lock = LedgerLock::acquire(paths, &started.dataset_id)?;
    let ledger = ledger_path(paths, &started.dataset_id);
    append_ledger(
        &ledger,
        &LedgerRow {
            schema_version: 1,
            dataset_id: started.dataset_id.clone(),
            confirmation_id: started.confirmation_id.clone(),
            confirmation_sha256: started.confirmation_sha256.clone(),
            system_id: started.system_id.clone(),
            config_hash: config_hash.to_string(),
            state: "completed".to_string(),
            at: crate::environment::rfc3339_now(),
            systems: started.systems.iter().map(|(id, _)| id.clone()).collect(),
        },
    )?;
    let rows = read_ledger(&ledger)?;
    let completed: BTreeSet<&str> = rows
        .iter()
        .filter(|row| row.confirmation_id == started.confirmation_id && row.state == "completed")
        .map(|row| row.system_id.as_str())
        .collect();
    let all_done = started
        .systems
        .iter()
        .all(|(system, _)| completed.contains(system.as_str()));
    let state = if all_done { "completed" } else { "started" };
    let value = exposure_value(
        &started.dataset_id,
        &started.confirmation_id,
        &started.confirmation_sha256,
        &started.systems,
        state,
    );
    write_exposure(&started.output, &value)?;
    Ok(value)
}

/// Change only the SDC `test_exposure` field, and only on the first exposure.
pub fn mark_test_exposure(corpus: &Corpus) -> Result<()> {
    let Some(dir) = corpus.judgment_dir.as_ref() else {
        return Ok(());
    };
    let path = dir.join("judgment-set.json");
    let text = std::fs::read_to_string(&path).map_err(|error| {
        Failure::dataset(format!(
            "TEST_NOT_ALLOWED: cannot read the judgment set: {error}"
        ))
    })?;
    // The other bytes stay: the judgment-set hash is made of them.
    let updated = seeky_eval::with_test_exposure(&text, "exposed").ok_or_else(|| {
        Failure::dataset("TEST_NOT_ALLOWED: the judgment set has no readable test_exposure")
    })?;
    if updated == text {
        return Ok(());
    }
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, updated)
        .map_err(|error| Failure::dataset(format!("cannot write the judgment set: {error}")))?;
    std::fs::rename(&temporary, &path)
        .map_err(|error| Failure::dataset(format!("cannot publish the judgment set: {error}")))
}

// ---------------------------------------------------------------------------
// compare
// ---------------------------------------------------------------------------

/// Read and validate a results report.
pub fn read_report(path: &Path) -> Result<Report> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| Failure::report(format!("cannot read results: {error}")))?;
    let report: Report = serde_json::from_str(&text)
        .map_err(|error| Failure::report(format!("invalid results JSON: {error}")))?;
    report
        .validate()
        .map_err(|error| Failure::report(error.to_string()))?;
    Ok(report)
}

/// Reconstruct the evaluator result carried by a quality report. A row does not
/// say the configuration of its question, but only a `code_search` question is
/// `code_enabled` (SPEC-0004 §4.5).
pub fn result_from_report(report: &Report) -> Result<EvaluationResult> {
    let quality = report
        .quality
        .as_ref()
        .ok_or_else(|| Failure::report("REPORT_INVALID: comparison needs a quality payload"))?;
    let per_query = quality
        .per_query
        .iter()
        .map(|row| (row.query_id.clone(), row.metrics.clone()))
        .collect();
    let query_contexts = quality
        .per_query
        .iter()
        .map(|row| {
            (
                row.query_id.clone(),
                seeky_eval::QueryContext {
                    category: row.category,
                    language_slice: row.language_slice,
                    configuration: if row.category == QueryCategory::CodeSearch {
                        EvaluationConfiguration::CodeEnabled
                    } else {
                        EvaluationConfiguration::Default
                    },
                    kind: row.kind,
                },
            )
        })
        .collect();
    let macro_metrics = quality
        .macro_metrics
        .iter()
        .filter_map(|(metric, value)| value.map(|value| (metric.clone(), value)))
        .collect();
    let unavailable_metrics = quality
        .macro_metrics
        .iter()
        .filter(|(_, value)| value.is_none())
        .map(|(metric, _)| metric.clone())
        .collect();
    Ok(EvaluationResult {
        dataset_fingerprint: report.dataset.fingerprint.clone(),
        query_set_sha256: report.dataset.query_set_sha256.clone(),
        split: report.dataset.split,
        configuration: report.dataset.configuration,
        per_query,
        query_contexts,
        macro_metrics,
        category_metrics: BTreeMap::new(),
        language_metrics: BTreeMap::new(),
        kind_metrics: BTreeMap::new(),
        weighted_primary: quality.weighted_primary,
        queries_without_positive: quality.queries_without_positive as usize,
        unavailable_metrics,
    })
}

/// Refuse two records of different questions or answers.
pub fn same_questions(left: &DatasetInfo, right: &DatasetInfo) -> Result<()> {
    if left.id != right.id
        || left.split != right.split
        || left.configuration != right.configuration
        || left.corpus_hash != right.corpus_hash
        || left.fingerprint != right.fingerprint
        || left.judgment_set_id != right.judgment_set_id
        || left.judgment_set_hash != right.judgment_set_hash
        || left.query_set_sha256 != right.query_set_sha256
    {
        return Err(Failure::report(
            "STATS_INPUT_MISMATCH: dataset, split, judgment set, or query membership differs",
        ));
    }
    Ok(())
}

/// Refuse two records whose searches differ in more than knobs of the ranking
/// (SPEC-0003-R43), unless a decision allows it.
pub fn same_search(
    baseline: &SystemInfo,
    candidate: &SystemInfo,
    allow_config_change: Option<&str>,
) -> Result<()> {
    let Some(difference) = search_difference(baseline, candidate) else {
        return Ok(());
    };
    match allow_config_change {
        Some(adr) if crate::smoke_gate::is_valid_adr_id(adr) => Ok(()),
        Some(_) => Err(Failure::usage(
            "--allow-config-change must name an ADR identifier (for example ADR-0027)",
        )),
        None => Err(Failure::report(format!(
            "STATS_INPUT_MISMATCH: {difference}; `compare` accepts it only with \
             --allow-config-change ADR-NNNN, for an intentional re-baseline"
        ))),
    }
}

/// What makes two systems two searches, and not two rankings of one search.
fn search_difference(baseline: &SystemInfo, candidate: &SystemInfo) -> Option<String> {
    let (Some(left), Some(right)) = (&baseline.pipeline, &candidate.pipeline) else {
        let side = if baseline.pipeline.is_none() {
            "baseline"
        } else {
            "candidate"
        };
        return Some(format!(
            "the {side} names no pipeline, so nobody knows which search it measured"
        ));
    };
    let versions = |pipeline: &PipelineInfo| {
        format!(
            "`{}` version {} with ranking version {}",
            pipeline.name, pipeline.version, pipeline.ranking_version
        )
    };
    if versions(left) != versions(right) {
        return Some(format!(
            "the pipelines differ (baseline {}, candidate {})",
            versions(left),
            versions(right)
        ));
    }
    if let Some(difference) = engine::reader_difference(
        ("the baseline", &left.readers),
        ("the candidate", &right.readers),
    ) {
        return Some(format!(
            "the indexes have read different files: {difference}"
        ));
    }
    if left.derived_sets != right.derived_sets {
        let changed: Vec<_> = (left.derived_sets.iter())
            .filter(|set| !right.derived_sets.contains(set))
            .chain((right.derived_sets.iter()).filter(|set| !left.derived_sets.contains(set)))
            .map(|set| format!("`{}` {}", set.name, set.version))
            .collect();
        return Some(format!(
            "the rules of a derived set differ ({})",
            changed.join(", ")
        ));
    }
    if left.base_config_hash != right.base_config_hash {
        return Some(format!(
            "the configurations differ outside the ranking (baseline {}, candidate {})",
            left.base_config_hash, right.base_config_hash
        ));
    }
    // The base hash leaves the reranker out, because a knob switches it on.
    let switched =
        left.ranking_config["rerank"]["enabled"] != right.ranking_config["rerank"]["enabled"];
    let (left, right) = (rerankers(baseline), rerankers(candidate));
    (!switched && left != right)
        .then(|| format!("the reranker differs (baseline {left:?}, candidate {right:?})"))
}

fn rerankers(system: &SystemInfo) -> Vec<[&str; 4]> {
    (system.models.iter())
        .filter(|model| model.task == RERANKER_TASK)
        .map(|model| {
            [&model.id, &model.variant, &model.sha256, &model.provider].map(String::as_str)
        })
        .collect()
}

/// Write into a comparison what changed between its two runs: the commits, and
/// each knob of the ranking (SPEC-0003-R43).
pub fn name_the_change(
    comparison: &mut ComparisonReport,
    baseline: (&CommitInfo, &SystemInfo),
    candidate: (&CommitInfo, &SystemInfo),
) {
    comparison.commits = Some(ComparedCommits {
        baseline: baseline.0.clone(),
        candidate: candidate.0.clone(),
    });
    comparison.ranking_knobs = ranking_knobs(baseline.1, candidate.1);
}

fn ranking_knobs(
    baseline: &SystemInfo,
    candidate: &SystemInfo,
) -> Option<BTreeMap<String, KnobValues>> {
    let (left, right) = (baseline.pipeline.as_ref()?, candidate.pipeline.as_ref()?);
    Some(crate::ranking::differences(
        &left.ranking_config,
        &right.ranking_config,
    ))
}

fn compatible(
    baseline: &Report,
    candidate: &Report,
    allow_config_change: Option<&str>,
) -> Result<()> {
    if baseline.schema_version != candidate.schema_version {
        return Err(Failure::report(
            "STATS_INPUT_MISMATCH: report schema versions differ",
        ));
    }
    if baseline.kind != ReportKind::Quality || candidate.kind != ReportKind::Quality {
        return Err(Failure::report(
            "STATS_INPUT_MISMATCH: comparisons require quality reports",
        ));
    }
    same_questions(&baseline.dataset, &candidate.dataset)?;
    same_search(&baseline.system, &candidate.system, allow_config_change)?;
    let left_queries: BTreeSet<&str> = baseline
        .quality
        .as_ref()
        .map(|quality| {
            quality
                .per_query
                .iter()
                .map(|row| row.query_id.as_str())
                .collect()
        })
        .unwrap_or_default();
    let right_queries: BTreeSet<&str> = candidate
        .quality
        .as_ref()
        .map(|quality| {
            quality
                .per_query
                .iter()
                .map(|row| row.query_id.as_str())
                .collect()
        })
        .unwrap_or_default();
    if left_queries != right_queries || left_queries.is_empty() {
        return Err(Failure::report(
            "STATS_INPUT_MISMATCH: paired query membership differs",
        ));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub fn compare(
    paths: &BenchPaths,
    baseline_path: &Path,
    candidate_paths: &[PathBuf],
    repeat: Option<&Path>,
    gate: Option<&str>,
    baseline_commit: Option<&str>,
    allow_config_change: Option<&str>,
    output: &Path,
    seed: &str,
    metadata: ReportMetadata,
    command: &[String],
) -> Result<()> {
    if let Some(gate) = gate {
        if gate != "wp1.8" {
            return Err(Failure::usage(format!("unknown gate {gate}")));
        }
        return compare_wp18(
            paths,
            baseline_path,
            candidate_paths,
            repeat,
            baseline_commit,
            allow_config_change,
            output,
            metadata,
            command,
        );
    }
    if allow_config_change.is_some_and(|adr| !crate::smoke_gate::is_valid_adr_id(adr)) {
        return Err(Failure::usage(
            "--allow-config-change must name an ADR identifier (for example ADR-0027)",
        ));
    }
    let baseline = read_report(baseline_path)?;
    let mut candidates = Vec::with_capacity(candidate_paths.len());
    for path in candidate_paths {
        let report = read_report(path)?;
        compatible(&baseline, &report, allow_config_change)?;
        candidates.push(report);
    }
    let mut comparisons = paired_comparisons(&baseline, &candidates, seed)?;
    for (comparison, candidate) in comparisons.iter_mut().zip(&candidates) {
        comparison.show_without_answer(
            &baseline.dataset.judgment_set_id,
            baseline.quality.as_ref(),
            candidate.quality.as_ref(),
        );
        name_the_change(
            comparison,
            (&baseline.commit, &baseline.system),
            (&candidate.commit, &candidate.system),
        );
    }
    write_comparison(paths, &baseline, comparisons, metadata, output, command)?;
    println!(
        "compared {} candidate(s) against {}",
        candidates.len(),
        baseline.system.system_id
    );
    Ok(())
}

/// One comparison of two systems over several judgment sets, where a question
/// counts once, with its values in the newest set that holds it
/// (SPEC-0003-R44).
pub fn compare_pairs(
    paths: &BenchPaths,
    pairs: &[(PathBuf, PathBuf)],
    allow_config_change: Option<&str>,
    output: &Path,
    seed: &str,
    metadata: ReportMetadata,
    command: &[String],
) -> Result<()> {
    let mut records = Vec::with_capacity(pairs.len());
    for (baseline, candidate) in pairs {
        let (baseline, candidate) = (read_report(baseline)?, read_report(candidate)?);
        compatible(&baseline, &candidate, allow_config_change)?;
        records.push((baseline, candidate));
    }
    let Some((baseline, candidate)) = records.first() else {
        return Err(Failure::usage("compare requires at least one --pair"));
    };
    for (left, right) in &records {
        one_system("baselines", baseline, left)?;
        one_system("candidates", candidate, right)?;
    }
    let results = records
        .iter()
        .map(|(left, right)| Ok((result_from_report(left)?, result_from_report(right)?)))
        .collect::<Result<Vec<_>>>()?;
    let sets: Vec<_> = records
        .iter()
        .zip(&results)
        .map(|((record, _), (baseline, candidate))| SetPair {
            judgment_set_id: &record.dataset.judgment_set_id,
            supersedes: &record.dataset.supersedes,
            baseline,
            candidate,
        })
        .collect();
    let joined = seeky_eval::compare_sets(
        &sets,
        &crate::stats_options(seed),
        &baseline.system.system_id,
        &candidate.system.system_id,
    )
    .map_err(|error| Failure::report(error.to_string()))?;
    let mut comparison = ComparisonReport::from_comparison(&joined.comparison);
    comparison.ranking_knobs = ranking_knobs(&baseline.system, &candidate.system);
    for (left, right) in &records {
        comparison.show_without_answer(
            &left.dataset.judgment_set_id,
            left.quality.as_ref(),
            right.quality.as_ref(),
        );
    }
    comparison.sets = records
        .iter()
        .zip(&joined.counted)
        .map(|((left, right), counted)| JoinedSet {
            judgment_set_id: left.dataset.judgment_set_id.clone(),
            fingerprint: left.dataset.fingerprint.clone(),
            questions: left.dataset.query_count,
            counted: *counted as u64,
            commits: ComparedCommits {
                baseline: left.commit.clone(),
                candidate: right.commit.clone(),
            },
        })
        .collect();
    let questions = joined.counted.iter().sum::<usize>();
    let source = Report {
        dataset: joined_dataset(&records, &joined),
        ..baseline.clone()
    };
    write_comparison(paths, &source, vec![comparison], metadata, output, command)?;
    println!(
        "compared {} against {} over {questions} distinct questions of {} sets",
        candidate.system.system_id,
        baseline.system.system_id,
        records.len()
    );
    Ok(())
}

/// Refuse records of one side that are not of one system: their questions could
/// not be read as one set. The hash also holds the split, the configuration of
/// the evaluation, and its metrics.
fn one_system(side: &str, first: &Report, other: &Report) -> Result<()> {
    if first.system.config_hash == other.system.config_hash {
        return Ok(());
    }
    // The hash also holds what an index has read, which the corpus decides too.
    let pipelines = first
        .system
        .pipeline
        .as_ref()
        .zip(other.system.pipeline.as_ref());
    let read = pipelines.and_then(|(left, right)| {
        engine::reader_difference(
            (&first.dataset.judgment_set_id, &left.readers),
            (&other.dataset.judgment_set_id, &right.readers),
        )
    });
    let read = read.map_or_else(String::new, |difference| {
        format!("; their indexes have read different files: {difference}")
    });
    Err(Failure::report(format!(
        "STATS_INPUT_MISMATCH: the {side} of the pairs are two systems: configuration {} for {}, \
         and {} for {}{read}",
        first.system.config_hash,
        first.dataset.judgment_set_id,
        other.system.config_hash,
        other.dataset.judgment_set_id
    )))
}

/// The questions of several sets as one dataset. The names are joined with a
/// plus sign; a hash that differs is the hash of all of them, in order.
fn joined_dataset(records: &[(Report, Report)], joined: &JoinedComparison) -> DatasetInfo {
    let sets = || records.iter().map(|(baseline, _)| &baseline.dataset);
    let names = |name: fn(&DatasetInfo) -> &str| {
        let mut names: Vec<&str> = Vec::new();
        for name in sets().map(name) {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        names
    };
    let hash = |hash: fn(&DatasetInfo) -> &str| match names(hash)[..] {
        [only] => only.to_owned(),
        _ => sha256_hex(sets().map(hash).collect::<Vec<_>>().join("\n").as_bytes()),
    };
    let first = &records[0].0.dataset;
    DatasetInfo {
        id: names(|set| &set.id).join("+"),
        split: first.split,
        configuration: first.configuration,
        corpus_hash: hash(|set| &set.corpus_hash),
        fingerprint: hash(|set| &set.fingerprint),
        judgment_set_id: names(|set| &set.judgment_set_id).join("+"),
        judgment_set_hash: hash(|set| &set.judgment_set_hash),
        supersedes: Vec::new(),
        query_count: sets().map(|set| set.query_count).sum(),
        distinct_questions: Some(joined.counted.iter().sum::<usize>() as u64),
        kinds: (joined.kinds.iter())
            .map(|(kind, count)| (*kind, *count as u64))
            .collect(),
        query_set_sha256: hash(|set| &set.query_set_sha256),
        visibility: if sets().all(|set| set.visibility == "public") {
            "public".to_owned()
        } else {
            "private".to_owned()
        },
    }
}

/// Write a comparison, with the reading of gate Q2 for each candidate
/// (SPEC-0003-R45). The gate is evidence for a decision: it does not change the
/// exit code.
fn write_comparison(
    paths: &BenchPaths,
    source: &Report,
    comparisons: Vec<ComparisonReport>,
    metadata: ReportMetadata,
    output: &Path,
    command: &[String],
) -> Result<()> {
    let gates = comparisons.iter().map(ComparisonReport::gate_q2).collect();
    let report = comparison_report(
        paths,
        ReportKind::Comparison,
        source,
        comparisons,
        gates,
        None,
        metadata,
        output,
        command,
    )?;
    report
        .validate()
        .map_err(|error| Failure::report(error.to_string()))?;

    let artifacts = crate::artifact::ArtifactDir::new(output)?;
    artifacts.write_report("results.json", &report)?;
    artifacts.write_text("summary.md", &seeky_eval::render_markdown(&report))?;
    artifacts.write_json("environment.json", &report.environment)?;
    artifacts.commit()
}

fn paired_comparisons(
    baseline: &Report,
    candidates: &[Report],
    seed: &str,
) -> Result<Vec<ComparisonReport>> {
    let baseline_result = result_from_report(baseline)?;
    let mut candidate_results = Vec::new();
    for report in candidates {
        candidate_results.push((report.system.system_id.clone(), result_from_report(report)?));
    }
    let pair: Vec<(&str, &EvaluationResult)> = candidate_results
        .iter()
        .map(|(id, result)| (id.as_str(), result))
        .collect();
    let comparisons = seeky_eval::compare_many(
        &baseline_result,
        &pair,
        &crate::stats_options(seed),
        &baseline.system.system_id,
    )
    .map_err(|error| Failure::report(error.to_string()))?;
    Ok(comparisons
        .iter()
        .map(ComparisonReport::from_comparison)
        .collect())
}

/// Assemble a `comparison` or WP-1.8 `smoke_gate` report.
#[allow(clippy::too_many_arguments)]
fn comparison_report(
    paths: &BenchPaths,
    kind: ReportKind,
    source: &Report,
    comparisons: Vec<ComparisonReport>,
    gates: Vec<GateResult>,
    quality: Option<seeky_eval::QualityReport>,
    metadata: ReportMetadata,
    output: &Path,
    command: &[String],
) -> Result<Report> {
    let commit = crate::commit_info(&paths.root)?;
    let environment = crate::environment::capture("T2", None, None);
    let smoke = kind == ReportKind::SmokeGate;
    Ok(Report {
        schema_version: SCHEMA_VERSION,
        run_id: crate::run_id(if smoke { "gate" } else { "cmp" }),
        kind,
        generated_at: crate::environment::rfc3339_now(),
        report: metadata,
        tool: ToolInfo {
            name: "seeky-bench".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            eval_version: env!("CARGO_PKG_VERSION").to_string(),
        },
        commit,
        environment,
        dataset: source.dataset.clone(),
        system: source.system.clone(),
        command: {
            let mut rendered = vec!["seeky-bench".to_string()];
            rendered.extend(crate::command_display(
                paths,
                &[(output, "<output>")],
                command,
            ));
            rendered
        },
        quality,
        performance: None,
        comparisons,
        gates,
        decision: Decision {
            status: DecisionStatus::NotApplicable,
            text: if smoke {
                "WP-1.8 smoke gate evidence".to_string()
            } else {
                "Comparison evidence only".to_string()
            },
        },
        artifacts: Artifacts {
            run: smoke.then(|| "run.trec".to_string()),
            passage_run: None,
            config_snapshot: smoke.then(|| "config.snapshot.json".to_string()),
            environment: Some("environment.json".to_string()),
            checksums: Some("checksums.sha256".to_string()),
            index: None,
            exposure: None,
            pareto: None,
        },
    })
}

/// `compare --gate wp1.8` (SPEC-0003 R29-R31, section 5.6).
///
/// Writes a `smoke_gate` report whose primary payload is the candidate's
/// quality plus exactly one typed `WP-1.8` gate row. The gate is a plain
/// threshold on the macro drop, so it carries no paired statistics (run
/// `compare` without `--gate` for those). A failed gate still writes the
/// report and exits with code 6.
#[allow(clippy::too_many_arguments)]
fn compare_wp18(
    paths: &BenchPaths,
    baseline_path: &Path,
    candidate_paths: &[PathBuf],
    repeat: Option<&Path>,
    baseline_commit: Option<&str>,
    allow_config_change: Option<&str>,
    output: &Path,
    metadata: ReportMetadata,
    command: &[String],
) -> Result<()> {
    use crate::smoke_gate::{self, GateInputs, GateRun, Reason};

    let baseline = read_report(baseline_path)?;
    let mut candidates = Vec::with_capacity(candidate_paths.len());
    for path in candidate_paths {
        candidates.push(read_report(path)?);
    }
    let missing = if candidates.len() != 1 {
        Some("wp1.8 requires exactly one candidate")
    } else if repeat.is_none() {
        Some("wp1.8 requires --repeat-candidate")
    } else if baseline_commit.is_none() {
        Some("wp1.8 requires --baseline-commit")
    } else {
        None
    };
    let result = match (missing, repeat, baseline_commit) {
        (None, Some(repeat), Some(commit)) => {
            let baseline_run = GateRun::load(baseline_path, baseline.clone())?;
            let candidate_run = GateRun::load(&candidate_paths[0], candidates[0].clone())?;
            let repeat_run = GateRun::load(repeat, read_report(repeat)?)?;
            let smoke_set = smoke_gate::load_smoke_set(paths);
            smoke_gate::evaluate(&GateInputs {
                baseline: &baseline_run,
                candidate: &candidate_run,
                repeat: &repeat_run,
                baseline_commit: commit,
                smoke_set: &smoke_set,
                allow_config_change,
            })
        }
        (message, _, _) => smoke_gate::gate_result(
            Reason::MissingInput,
            message.unwrap_or("wp1.8 is missing an input"),
            Value::Null,
        ),
    };

    let source = candidates.first().unwrap_or(&baseline);
    let failure = (result.status != GateStatus::Pass).then(|| result.details.clone());
    let report = comparison_report(
        paths,
        ReportKind::SmokeGate,
        source,
        Vec::new(),
        vec![result],
        source.quality.clone(),
        metadata,
        output,
        command,
    )?;
    report
        .validate()
        .map_err(|error| Failure::report(error.to_string()))?;

    // The gate report carries the candidate's run and configuration snapshot
    // so that its artifact hashes are self-contained.
    let source_path = candidate_paths
        .first()
        .map_or(baseline_path, PathBuf::as_path);
    let source_dir = source_path.parent().unwrap_or_else(|| Path::new("."));
    let run_text = source
        .artifacts
        .run
        .as_deref()
        .and_then(|name| std::fs::read_to_string(source_dir.join(name)).ok())
        .unwrap_or_default();
    let snapshot = source
        .artifacts
        .config_snapshot
        .as_deref()
        .and_then(|name| std::fs::read_to_string(source_dir.join(name)).ok())
        .unwrap_or_else(|| "{}\n".to_string());

    let artifacts = crate::artifact::ArtifactDir::new(output)?;
    artifacts.write_report("results.json", &report)?;
    artifacts.write_text("summary.md", &seeky_eval::render_markdown(&report))?;
    artifacts.write_json("environment.json", &report.environment)?;
    artifacts.write_text("run.trec", &run_text)?;
    artifacts.write_text("config.snapshot.json", &snapshot)?;
    artifacts.commit()?;

    println!("WP-1.8 smoke gate: {}", report.gates[0].details);
    if let Some(details) = failure {
        return Err(Failure::gate(details));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// report
// ---------------------------------------------------------------------------

/// Render Markdown from an existing results file without recomputing metrics.
pub fn report(results: &Path, output: &Path, overwrite: bool) -> Result<()> {
    let report = read_report(results)?;
    let markdown = seeky_eval::render_markdown(&report);
    if output.exists() {
        let existing = std::fs::read_to_string(output).map_err(|error| {
            Failure::report(format!("cannot read the existing report: {error}"))
        })?;
        if existing == markdown {
            return Ok(());
        }
        if !overwrite {
            return Err(Failure::report(
                "REPORT_INVALID: report exists with different content; pass --overwrite",
            ));
        }
    }
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent).map_err(|error| {
            Failure::report(format!("cannot create the report directory: {error}"))
        })?;
    }
    let temporary = output.with_extension("md.tmp");
    std::fs::write(&temporary, markdown)
        .map_err(|error| Failure::report(format!("cannot write the report: {error}")))?;
    std::fs::rename(&temporary, output)
        .map_err(|error| Failure::report(format!("cannot publish the report: {error}")))?;
    println!("report written to {}", output.display());
    Ok(())
}
