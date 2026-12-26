//! Privacy-safe environment capture and the semantically hashed configuration
//! (SPEC-0003 R16, section 4.9).
//!
//! Nothing here contains host or user identity, absolute paths, document
//! content, or query text.

use crate::{Failure, Result, ranking};
use seeky_engine::RankingConfig;
use seeky_eval::{DerivedSetInfo, EvaluationConfiguration, IndexReaders, Split};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Name of the only search that the harness measures (SPEC-0003-R41).
pub const PIPELINE_NAME: &str = "app";
/// Task of a reranker among the models of a snapshot or a record.
pub const RERANKER_TASK: &str = "reranker";

/// Harness run configuration loaded from `--config`.
#[derive(Clone, Debug, PartialEq)]
pub struct RunConfig {
    /// Config file name.
    pub name: String,
    /// Execution provider preference (`auto`, `cpu`, `webgpu`, `npu`).
    pub backend: String,
    /// Whether the semantic channel is enabled.
    pub semantic: bool,
    /// Seed the real measured Auto policy before timing a new data directory.
    pub measured_auto: bool,
    /// The ranking of a file with a `ranking` section: the one that ships,
    /// with the knobs that the section names (SPEC-0003-R42). `None` leaves the
    /// ranking that the engine holds.
    pub ranking: Option<RankingConfig>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigFile {
    schema_version: u32,
    name: String,
    #[serde(default = "default_backend")]
    backend: String,
    #[serde(default = "default_true")]
    semantic: bool,
    #[serde(default)]
    measured_auto: bool,
    #[serde(default)]
    ranking: Option<RankingSource>,
}

/// The `ranking` section of a run configuration: an object, or the path of a
/// JSON document, relative to the file of the run configuration.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum RankingSource {
    /// Path of a JSON document.
    Path(String),
    /// Inline object.
    Inline(Value),
}

fn default_backend() -> String {
    "auto".to_string()
}

fn default_true() -> bool {
    true
}

/// Load and validate a JSON run configuration.
pub fn load_run_config(path: &Path) -> Result<RunConfig> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| Failure::usage(format!("cannot read --config: {error}")))?;
    let file: ConfigFile = serde_json::from_str(&text)
        .map_err(|error| Failure::usage(format!("invalid --config JSON: {error}")))?;
    if file.schema_version != 1 {
        return Err(Failure::usage("--config schema_version must be 1"));
    }
    if file.name.trim().is_empty() {
        return Err(Failure::usage("--config name must be nonempty"));
    }
    if !matches!(
        file.backend.as_str(),
        "auto" | "cpu" | "webgpu" | "gpu" | "npu"
    ) {
        return Err(Failure::usage(
            "--config backend must be auto, cpu, webgpu, or npu",
        ));
    }
    if file.measured_auto && (file.backend != "auto" || !file.semantic) {
        return Err(Failure::usage(
            "measured_auto requires a semantic Auto config",
        ));
    }
    let ranking = file
        .ranking
        .map(|source| load_ranking(source, path))
        .transpose()?;
    Ok(RunConfig {
        name: file.name,
        backend: file.backend,
        semantic: file.semantic,
        measured_auto: file.measured_auto,
        ranking,
    })
}

/// Read one `ranking` section and lay it over the ranking that ships, before
/// any engine work.
fn load_ranking(source: RankingSource, config_path: &Path) -> Result<RankingConfig> {
    let value = match source {
        RankingSource::Inline(value) => value,
        RankingSource::Path(relative) => {
            let path = if Path::new(&relative).is_absolute() {
                PathBuf::from(&relative)
            } else {
                config_path
                    .parent()
                    .unwrap_or_else(|| Path::new("."))
                    .join(&relative)
            };
            let text = std::fs::read_to_string(&path).map_err(|error| {
                Failure::usage(format!("cannot read --config ranking document: {error}"))
            })?;
            serde_json::from_str(&text).map_err(|error| {
                Failure::usage(format!("invalid --config ranking JSON: {error}"))
            })?
        }
    };
    ranking::over_shipped(&value)
}

/// Evaluation settings that are merged into the combined configuration hash.
#[derive(Clone, Debug)]
pub struct EvaluationSettings {
    /// Split.
    pub split: Split,
    /// Configuration.
    pub configuration: EvaluationConfiguration,
    /// Requested depth.
    pub limit: usize,
    /// Metric cutoffs.
    pub metrics: Vec<String>,
    /// Statistics seed.
    pub seed: String,
}

/// Canonical combined configuration document.
#[derive(Clone, Debug)]
pub struct CombinedConfig {
    value: Value,
}

impl CombinedConfig {
    /// Canonical JSON: compact separators, sorted keys, no trailing newline.
    #[must_use]
    pub fn canonical_json(&self) -> String {
        serde_json::to_string(&self.value).expect("canonical JSON of a value cannot fail")
    }

    /// Lowercase SHA-256 of the canonical JSON bytes.
    #[must_use]
    pub fn sha256(&self) -> String {
        sha256_hex(self.canonical_json().as_bytes())
    }

    /// The same without what the ranking decides and without the name of the
    /// run: two rankings of one search share this hash (SPEC-0003-R43).
    #[must_use]
    pub fn base_sha256(&self) -> String {
        let mut value = self.value.clone();
        forget_ranking(&mut value["engine"]);
        value["run"]["name"].take();
        Self { value }.sha256()
    }
}

/// Merge the engine snapshot with the settings of the run and the identity of
/// its search. `settings` are those of an evaluation.
pub fn combined_config(
    snapshot_json: &str,
    config: &RunConfig,
    settings: Option<&EvaluationSettings>,
    derived_sets: &[DerivedSetInfo],
    readers: &IndexReaders,
) -> Result<CombinedConfig> {
    let evaluation = settings.map(|settings| {
        json!({
            "split": settings.split,
            "configuration": settings.configuration,
            "limit": settings.limit,
            "metrics": settings.metrics,
            "seed": settings.seed,
        })
    });
    let mut value = json!({
        "schema_version": 1,
        "engine": parse_snapshot(snapshot_json)?,
        "pipeline": {
            "name": PIPELINE_NAME,
            "version": seeky_engine::PIPELINE_VERSION,
            "derived_sets": derived_sets,
            "readers": readers,
        },
        "run": {
            "name": config.name,
            "backend": config.backend,
            "semantic": config.semantic,
        },
        "evaluation": evaluation,
    });
    if config.measured_auto {
        value["run"]["measured_auto"] = json!(true);
    }
    Ok(CombinedConfig { value })
}

/// Hash of the configuration that makes an index. The ranking changes no
/// index, so its variants share one (SPEC-0003-R17).
pub fn index_config_hash(snapshot_json: &str) -> Result<String> {
    let mut value = parse_snapshot(snapshot_json)?;
    forget_ranking(&mut value);
    Ok(CombinedConfig { value }.sha256())
}

fn parse_snapshot(snapshot_json: &str) -> Result<Value> {
    serde_json::from_str(snapshot_json)
        .map_err(|error| Failure::dataset(format!("invalid config snapshot: {error}")))
}

/// Remove what the ranking decides from an engine snapshot: the ranking, the
/// reranker that it switches on, and the provider of this model.
fn forget_ranking(engine: &mut Value) {
    if let Some(engine) = engine.as_object_mut() {
        engine.remove("ranking");
    }
    for (list, key, name) in [
        ("/models", "task", RERANKER_TASK),
        ("/execution/routing", "role", "reranking"),
    ] {
        if let Some(Value::Array(entries)) = engine.pointer_mut(list) {
            entries.retain(|entry| entry[key] != name);
        }
    }
}

/// One model entry extracted from the engine snapshot.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SnapshotModel {
    /// Public model identifier.
    pub id: String,
    /// Task.
    pub task: String,
    /// Deployed variant.
    pub variant: String,
    /// Content hash.
    pub sha256: String,
    /// Provider.
    pub provider: String,
}

/// The ranking identity a schema-2 engine snapshot declares (SPEC-0002-R42).
///
/// `seeky-bench` records these values as the separately named run-record
/// fields that D-0030 defines.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SnapshotRanking {
    /// `RankingConfig.version` of the configuration the engine executed.
    pub version: u32,
    /// Lowercase SHA-256 of the configuration's canonical JSON.
    pub sha256: String,
}

/// Read the `ranking` object of a schema-2 canonical engine snapshot.
///
/// Returns `None` when the snapshot has no ranking object (a schema-1
/// snapshot) or when it is malformed; the caller decides whether that is a
/// contract failure for the run it is recording.
#[must_use]
pub fn snapshot_ranking(snapshot_json: &str) -> Option<SnapshotRanking> {
    let value: Value = serde_json::from_str(snapshot_json).ok()?;
    let ranking = value.get("ranking")?;
    Some(SnapshotRanking {
        version: u32::try_from(ranking.get("version")?.as_u64()?).ok()?,
        sha256: ranking.get("sha256")?.as_str()?.to_string(),
    })
}

/// The provider of the text model in a canonical engine snapshot.
#[must_use]
pub fn snapshot_provider(snapshot_json: &str) -> String {
    serde_json::from_str::<Value>(snapshot_json)
        .ok()
        .and_then(|value| Some(value["execution"]["provider"].as_str()?.to_string()))
        .unwrap_or_else(|| "cpu".to_string())
}

/// Extract `models` from a canonical engine snapshot.
pub fn snapshot_models(snapshot_json: &str) -> Vec<SnapshotModel> {
    let Ok(value) = serde_json::from_str::<Value>(snapshot_json) else {
        return Vec::new();
    };
    value
        .get("models")
        .and_then(Value::as_array)
        .map(|models| {
            models
                .iter()
                .filter_map(|model| {
                    Some(SnapshotModel {
                        id: model.get("id")?.as_str()?.to_string(),
                        task: model.get("task")?.as_str()?.to_string(),
                        variant: model.get("variant")?.as_str()?.to_string(),
                        sha256: model.get("sha256")?.as_str()?.to_string(),
                        provider: model.get("provider")?.as_str()?.to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Capture the environment of section 4.9. Missing optional facts are null.
pub fn capture(tier: &str, cpus: Option<&str>, memory_limit: Option<u64>) -> Value {
    let logical_cores = std::thread::available_parallelism()
        .ok()
        .map(std::num::NonZeroUsize::get);
    let emulation = if tier == "T1-emulated" {
        json!({
            "logical_cpus": cpus.map(parse_cpus).unwrap_or_default(),
            "memory_limit_bytes": memory_limit,
        })
    } else {
        Value::Null
    };
    json!({
        "schema_version": 1,
        "captured_at": rfc3339_now(),
        "os": {
            "family": std::env::consts::OS,
            "version": null,
            "build": null,
            "arch": std::env::consts::ARCH,
        },
        "cpu": {
            "vendor": null,
            "model": null,
            "physical_cores": null,
            "logical_cores": logical_cores,
            "features": cpu_features(),
        },
        "memory_bytes": null,
        "power": null,
        "tier": tier,
        "emulation": emulation,
        "runtime": {
            "rustc": null,
            "seeky_version": env!("CARGO_PKG_VERSION"),
            "ort_version": null,
        },
        "devices": {"npu": null, "gpu": null},
        "quiet_window": {"verified": false, "heavy_processes": []},
        "process": {"scope": "engine_headless", "sampling_interval_ms": 50},
    })
}

fn parse_cpus(list: &str) -> Vec<u32> {
    let mut cpus: Vec<u32> = list
        .split(',')
        .filter_map(|value| value.trim().parse().ok())
        .collect();
    cpus.sort_unstable();
    cpus.dedup();
    cpus
}

/// Detected CPU feature names (`avx2`, `avx512f`, `vnni`) for the tier check.
#[must_use]
pub fn cpu_feature_names() -> Vec<String> {
    cpu_features()
        .as_array()
        .map(|values| {
            values
                .iter()
                .filter_map(|value| value.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
fn cpu_features() -> Value {
    let mut features = Vec::new();
    if std::is_x86_feature_detected!("avx2") {
        features.push("avx2");
    }
    if std::is_x86_feature_detected!("avx512f") {
        features.push("avx512f");
    }
    if std::is_x86_feature_detected!("avx512vnni") {
        features.push("vnni");
    }
    json!(features)
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
fn cpu_features() -> Value {
    Value::Null
}

/// Lowercase SHA-256 of arbitrary bytes.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    format!("{digest:x}")
}

/// RFC 3339 UTC timestamp for the current wall clock.
#[must_use]
pub fn rfc3339_now() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0);
    let (year, month, day, hour, minute, second) = civil_from_seconds(seconds);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

fn civil_from_seconds(seconds: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = seconds.div_euclid(86_400);
    let remainder = seconds.rem_euclid(86_400);
    let hour = (remainder / 3_600) as u32;
    let minute = ((remainder % 3_600) / 60) as u32;
    let second = (remainder % 60) as u32;
    let (year, month, day) = civil_from_days(days);
    (year, month, day, hour, minute, second)
}

/// Howard Hinnant's `civil_from_days`, with day 0 = 1970-01-01.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

/// Parse an RFC 3339 timestamp into UTC nanoseconds.
pub fn parse_rfc3339_ns(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() < 20 {
        return None;
    }
    let year: i64 = text.get(0..4)?.parse().ok()?;
    let month: u32 = text.get(5..7)?.parse().ok()?;
    let day: u32 = text.get(8..10)?.parse().ok()?;
    let hour: u32 = text.get(11..13)?.parse().ok()?;
    let minute: u32 = text.get(14..16)?.parse().ok()?;
    let second: u32 = text.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    let mut index = 19;
    let mut nanos: u64 = 0;
    if bytes.get(index) == Some(&b'.') {
        index += 1;
        let start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        let digits = text.get(start..index)?;
        if digits.is_empty() || digits.len() > 9 {
            return None;
        }
        let mut value: u64 = digits.parse().ok()?;
        for _ in digits.len()..9 {
            value *= 10;
        }
        nanos = value;
    }
    let offset_seconds: i64 = match bytes.get(index)? {
        b'Z' | b'z' => {
            index += 1;
            0
        }
        b'+' | b'-' => {
            let sign = if bytes[index] == b'+' { 1 } else { -1 };
            index += 1;
            let offset_hour: i64 = text.get(index..index + 2)?.parse().ok()?;
            index += 2;
            if bytes.get(index) != Some(&b':') {
                return None;
            }
            index += 1;
            let offset_minute: i64 = text.get(index..index + 2)?.parse().ok()?;
            index += 2;
            if offset_hour > 23 || offset_minute > 59 {
                return None;
            }
            sign * (offset_hour * 3_600 + offset_minute * 60)
        }
        _ => return None,
    };
    if index != bytes.len() {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let seconds =
        days * 86_400 + i64::from(hour) * 3_600 + i64::from(minute) * 60 + i64::from(second)
            - offset_seconds;
    let nanos = i128::from(seconds) * 1_000_000_000 + i128::from(nanos);
    i64::try_from(nanos).ok()
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let month = i64::from(month);
    let day = i64::from(day);
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339_round_trips_known_instants() {
        assert_eq!(parse_rfc3339_ns("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse_rfc3339_ns("1970-01-02T00:00:00Z"),
            Some(86_400 * 1_000_000_000)
        );
        assert_eq!(
            parse_rfc3339_ns("2026-11-27T12:00:00.5Z"),
            Some(1_795_780_800_500_000_000)
        );
        assert!(parse_rfc3339_ns("2026-11-27T12:00:00+01:00").is_some());
        for malformed in [
            "",
            "not-a-date",
            "2026-13-01T00:00:00Z",
            "2026-11-27T25:00:00Z",
            "2026-11-27T12:00:00",
            "2026-11-27T12:00:00Z trailing",
        ] {
            assert!(parse_rfc3339_ns(malformed).is_none(), "{malformed}");
        }
        assert_eq!(rfc3339_now().len(), 20);
    }

    // SPEC-0003-R16, SPEC-0003-R43
    #[test]
    fn combined_config_hash_is_path_independent_and_semantic() {
        let snapshot = |fusion_k: u32, model: &str, reranker: &str| {
            json!({
                "schema_version": 2,
                "ranking": {"config": {"fusion": {"k": fusion_k}}},
                "models": [
                    {"task": "text-embedding", "id": model},
                    {"task": "reranker", "id": reranker},
                ],
                "execution": {
                    "provider": "cpu",
                    "routing": [
                        {"role": "query_embedding", "provider": "cpu"},
                        {"role": "reranking", "provider": reranker},
                    ],
                },
            })
            .to_string()
        };
        let shipped = snapshot(60, "text", "one");
        let settings = EvaluationSettings {
            split: Split::Dev,
            configuration: EvaluationConfiguration::Default,
            limit: 100,
            metrics: vec!["ndcg_10".into()],
            seed: DEFAULT_SEED.into(),
        };
        let run = |name: &str, semantic: bool| RunConfig {
            name: name.into(),
            backend: "auto".into(),
            semantic,
            measured_auto: false,
            ranking: None,
        };
        let words = |version: &str| {
            [DerivedSetInfo {
                name: "common_terms".into(),
                version: version.into(),
            }]
        };
        let read = |pdf, ocr| IndexReaders {
            pdf,
            ocr,
            ..IndexReaders::default()
        };
        let hashes_of = |snapshot: &str, run: &RunConfig, words: &[DerivedSetInfo], readers| {
            let config = combined_config(snapshot, run, Some(&settings), words, &readers)
                .expect("a configuration");
            assert!(!config.canonical_json().contains(": "));
            assert!(!config.canonical_json().contains('\n'));
            (config.sha256(), config.base_sha256())
        };
        let hashes = |snapshot: &str, run: &RunConfig, words: &[DerivedSetInfo]| {
            hashes_of(snapshot, run, words, read(true, false))
        };

        let first = hashes(&shipped, &run("default", false), &words("1"));
        assert_eq!(first, hashes(&shipped, &run("default", false), &words("1")));
        // Another ranking, and another name of the run, are the same search.
        for (snapshot, name) in [
            (snapshot(30, "text", "one"), "default"),
            (snapshot(60, "text", "two"), "default"),
            (shipped.clone(), "other"),
        ] {
            let changed = hashes(&snapshot, &run(name, false), &words("1"));
            assert_ne!(first.0, changed.0);
            assert_eq!(first.1, changed.1);
        }
        // These are other searches.
        for (snapshot, semantic, version) in [
            (shipped.clone(), true, "1"),
            (shipped.clone(), false, "2"),
            (snapshot(60, "other text", "one"), false, "1"),
        ] {
            let changed = hashes(&snapshot, &run("default", semantic), &words(version));
            assert_ne!(first.0, changed.0);
            assert_ne!(first.1, changed.1);
        }

        // So is the same search of an index that has read other files.
        let with_pictures = IndexReaders {
            images: true,
            ..read(true, false)
        };
        let recognized = IndexReaders {
            recognizer: Some("ocr@r1/1".into()),
            ..read(true, false)
        };
        for readers in [
            read(false, false),
            read(true, true),
            with_pictures,
            recognized,
        ] {
            let changed = hashes_of(&shipped, &run("default", false), &words("1"), readers);
            assert_ne!(first.0, changed.0);
            assert_ne!(first.1, changed.1);
        }

        // Only the text model changes the index.
        let index = |snapshot: &str| index_config_hash(snapshot).expect("a snapshot");
        assert_eq!(index(&shipped), index(&snapshot(30, "text", "two")));
        assert_ne!(index(&shipped), index(&snapshot(60, "other text", "one")));
    }

    /// The committed dense-only ranking document, as a JSON value.
    fn base_ranking() -> Value {
        let text = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("configs/b0-dense-only.json"),
        )
        .expect("committed config");
        let mut value: Value = serde_json::from_str(&text).expect("config JSON");
        value.get_mut("ranking").expect("ranking").take()
    }

    // SPEC-0010-R4, WP-1.7: the run config carries an optional ranking section,
    // inline or as a document path; both give the same ranking.
    #[test]
    fn ranking_config_is_accepted_inline_and_from_a_path() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let section = base_ranking();
        let run_path = directory.path().join("run.json");
        std::fs::write(
            &run_path,
            format!(
                r#"{{"schema_version":1,"name":"inline","backend":"cpu","semantic":false,"ranking":{section}}}"#
            ),
        )
        .expect("write inline config");
        let inline = load_run_config(&run_path).expect("inline ranking");
        let inline = inline.ranking.expect("a ranking");
        let differences = ranking::differences(&section, &ranking::document(&inline));
        assert!(
            differences.values().all(|values| values.baseline.is_null()),
            "a knob does not have the value of the section: {differences:?}"
        );

        let ranking_path = directory.path().join("ranking.json");
        std::fs::write(&ranking_path, section.to_string()).expect("write ranking doc");
        let relative_run = directory.path().join("relative.json");
        std::fs::write(
            &relative_run,
            r#"{"schema_version":1,"name":"path","backend":"cpu","semantic":false,"ranking":"ranking.json"}"#,
        )
        .expect("write path config");
        let from_path = load_run_config(&relative_run).expect("path ranking");
        assert_eq!(from_path.ranking, Some(inline));
    }

    #[test]
    fn malformed_ranking_config_is_rejected_before_open() {
        let directory = tempfile::tempdir().expect("temporary directory");

        let missing = directory.path().join("missing.json");
        std::fs::write(
            &missing,
            r#"{"schema_version":1,"name":"missing","backend":"cpu","semantic":false,"ranking":"absent.json"}"#,
        )
        .expect("write missing config");
        let failure = load_run_config(&missing).expect_err("missing ranking document");
        assert_eq!(failure.code, 2);
        assert!(
            failure.message.contains("ranking document"),
            "{}",
            failure.message
        );

        let broken_doc = directory.path().join("broken.json");
        std::fs::write(&broken_doc, "{not json").expect("write broken ranking");
        let broken_run = directory.path().join("broken-run.json");
        std::fs::write(
            &broken_run,
            r#"{"schema_version":1,"name":"broken","backend":"cpu","semantic":false,"ranking":"broken.json"}"#,
        )
        .expect("write broken config");
        let failure = load_run_config(&broken_run).expect_err("broken ranking JSON");
        assert_eq!(failure.code, 2);
        assert!(
            failure.message.contains("ranking JSON"),
            "{}",
            failure.message
        );

        let scalar = directory.path().join("scalar.json");
        std::fs::write(
            &scalar,
            r#"{"schema_version":1,"name":"scalar","backend":"cpu","semantic":false,"ranking":5}"#,
        )
        .expect("write scalar config");
        let failure = load_run_config(&scalar).expect_err("non-object ranking");
        assert_eq!(failure.code, 2);
        assert!(
            failure.message.contains("JSON object"),
            "{}",
            failure.message
        );
    }

    #[test]
    fn ranking_version_mismatch_is_rejected() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let mut ranking = base_ranking();
        ranking["version"] = json!(seeky_engine::RANKING_CONFIG_VERSION + 1);
        let run_path = directory.path().join("future.json");
        std::fs::write(
            &run_path,
            format!(
                r#"{{"schema_version":1,"name":"future","backend":"cpu","semantic":false,"ranking":{ranking}}}"#
            ),
        )
        .expect("write future config");
        let failure = load_run_config(&run_path).expect_err("version mismatch");
        assert_eq!(failure.code, 2);
        assert!(
            failure.message.contains("ranking version"),
            "{}",
            failure.message
        );
    }

    // WP-1.7: the committed B0 variant configs keep the PoC backend and model
    // channel and differ only in the retriever mix, so their digests differ.
    #[test]
    fn committed_b0_variant_configs_validate() {
        let configs = Path::new(env!("CARGO_MANIFEST_DIR")).join("configs");
        let dense =
            load_run_config(&configs.join("b0-dense-only.json")).expect("dense-only config");
        let filename =
            load_run_config(&configs.join("b0-filename-only.json")).expect("filename-only config");
        for config in [&dense, &filename] {
            assert_eq!(config.backend, "cpu");
            assert!(config.semantic);
        }
        let dense = ranking::document(&dense.ranking.expect("dense ranking"));
        let filename = ranking::document(&filename.ranking.expect("filename ranking"));
        assert_eq!(dense["candidate"]["filename"], json!(0));
        assert_eq!(dense["candidate"]["lexical"], json!(0));
        assert_eq!(dense["candidate"]["dense"], json!(200));
        assert_eq!(filename["candidate"]["filename"], json!(200));
        assert_eq!(filename["candidate"]["lexical"], json!(0));
        assert_eq!(filename["candidate"]["dense"], json!(0));
        // The optional stages stay off, so the retriever mix is the only
        // difference between the two.
        for ranking in [&dense, &filename] {
            assert_eq!(ranking["document"]["enabled"], json!(false));
            assert_eq!(ranking["dedupe"]["enabled"], json!(false));
            assert_eq!(ranking["rerank"]["enabled"], json!(false));
            assert_eq!(ranking["diversity"]["enabled"], json!(false));
        }
        assert_ne!(dense, filename);
    }

    use crate::DEFAULT_SEED;
}
