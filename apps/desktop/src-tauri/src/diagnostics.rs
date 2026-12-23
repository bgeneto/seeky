//! The per-session startup record (SPEC-0017-R7, §4.3; WP-8.6).
//!
//! One `info` event per run tells a bug report what Seeky ran on: app build,
//! hardware (from the engine's `HardwareProfile`, which carries no serial,
//! host, account, or path; SPEC-0012-R3), the backend and model in use, and
//! index counts. Paths the engine status carries (`db_path`, `model_root`,
//! `pdfium`) are never read here; the data folder is only measured for free
//! space (`system_info`), never written to the record.

use crate::system_info::{self, Memory};
use seeky_engine::{
    Engine, EngineStatus, HardwareProfile, ORT_LABEL, ProbeField, RootCoverage,
    STORE_SCHEMA_VERSION,
};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// The commit the build came from (`build.rs`), when it knew one.
const GIT_COMMIT: &str = match option_env!("SEEKY_GIT_COMMIT") {
    Some(commit) => commit,
    None => "unknown",
};

/// The field names of the `startup` event, in emission order (R7 test): the
/// §4.3 names in §4.3 order. `quality_tier` and `ui_locale` have no source
/// yet and are absent, not faked (D-0204, D-0208). A read the platform cannot
/// answer shows as `unknown`.
#[cfg(test)]
pub(crate) const STARTUP_FIELDS: [&str; 25] = [
    "event",
    "app_version",
    "build_profile",
    "git_commit",
    "os",
    "os_version",
    "arch",
    "cpu_isa",
    "physical_cores",
    "logical_cores",
    "ram_total_mb",
    "ram_available_mb",
    "gpus",
    "npus",
    "power",
    "ort_version",
    "providers",
    "provider_policy",
    "models",
    "store_schema_version",
    "roots",
    "files",
    "passages",
    "coverage",
    "data_dir_free_mb",
];

/// The OS reads the engine does not make: version, memory, free disk.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SystemReadings {
    pub os_version: Option<String>,
    pub memory: Option<Memory>,
    pub data_dir_free_mb: Option<u64>,
}

impl SystemReadings {
    /// Read them now; `data_dir` is measured, never recorded.
    pub(crate) fn read(data_dir: &Path) -> Self {
        Self {
            os_version: system_info::os_version(),
            memory: system_info::memory(),
            data_dir_free_mb: system_info::free_disk_mb(data_dir),
        }
    }
}

/// What the record says; every value is a public identifier or a count.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StartupRecord {
    pub os: String,
    pub os_version: String,
    pub arch: String,
    pub cpu_isa: String,
    pub physical_cores: u16,
    pub logical_cores: u16,
    pub ram_total_mb: String,
    pub ram_available_mb: String,
    pub gpus: String,
    pub npus: String,
    pub power: String,
    pub provider_policy: String,
    pub providers: String,
    pub models: String,
    pub roots: usize,
    pub files: i64,
    /// Embedded and all passages; `None` while the store counts them.
    pub passages: Option<(u64, u64)>,
    pub data_dir_free_mb: String,
}

/// Build the record from the engine's public reads.
pub(crate) fn build_record(
    status: &EngineStatus,
    coverage: &[RootCoverage],
    hardware: &HardwareProfile,
    system: &SystemReadings,
) -> StartupRecord {
    let unknown = || "unknown".to_string();
    let number = |value: Option<u64>| value.map_or_else(unknown, |value| value.to_string());
    let gpus = if hardware.probed.missing().contains(&ProbeField::Gpu) {
        unknown()
    } else {
        let mut text = String::new();
        for gpu in &hardware.gpus {
            if !text.is_empty() {
                text.push(';');
            }
            let kind = if gpu.is_discrete {
                "discrete"
            } else {
                "integrated"
            };
            let _ = write!(text, "{:?}/{kind}/{}", gpu.vendor, gpu.device_index);
            if let Some(name) = gpu.device_name.as_deref() {
                let _ = write!(text, "/{name}");
            }
        }
        if text.is_empty() { "none".into() } else { text }
    };
    let npus = if hardware.probed.missing().contains(&ProbeField::Npu) {
        unknown()
    } else {
        let mut text = String::new();
        for npu in &hardware.npus {
            if !text.is_empty() {
                text.push(';');
            }
            let _ = write!(
                text,
                "{:?}/{}/{}",
                npu.vendor,
                npu.device_name,
                npu.driver_version.as_deref().unwrap_or("unknown")
            );
        }
        if text.is_empty() { "none".into() } else { text }
    };
    StartupRecord {
        os: format!("{:?}", hardware.os),
        os_version: system.os_version.clone().unwrap_or_else(unknown),
        arch: format!("{:?}", hardware.arch),
        cpu_isa: format!("{:?}", hardware.cpu.isa),
        physical_cores: hardware.cpu.physical_cores,
        logical_cores: hardware.cpu.logical_cores,
        ram_total_mb: number(system.memory.map(|memory| memory.total_mb)),
        ram_available_mb: number(system.memory.map(|memory| memory.available_mb)),
        gpus,
        npus,
        power: format!("{:?}", hardware.power),
        provider_policy: status.backend.clone(),
        providers: status.available_backends.join(";"),
        // role:id:backend:device:readiness; `none` before any model loads.
        models: status.engine.as_ref().map_or_else(
            || "none".to_string(),
            |info| {
                let ready = if status.model_ready {
                    "ready"
                } else {
                    "loading"
                };
                format!(
                    "text:{}:{}:{}:{ready}",
                    info.model, info.backend, info.device
                )
            },
        ),
        roots: status.roots.len(),
        files: status.counts.documents,
        passages: coverage.iter().try_fold((0, 0), |(embedded, total), root| {
            (!root.counting).then_some((
                embedded + root.passages_embedded,
                total + root.passages_total,
            ))
        }),
        data_dir_free_mb: number(system.data_dir_free_mb),
    }
}

/// Emit the record as one `info` event on `seeky::diagnostics` (R7).
pub(crate) fn emit(record: &StartupRecord) {
    let coverage = record.passages.map_or_else(
        || "counting".to_owned(),
        |(embedded, total)| format!("{embedded}/{total}"),
    );
    tracing::info!(
        target: "seeky::diagnostics",
        event = "startup",
        app_version = env!("CARGO_PKG_VERSION"),
        build_profile = if cfg!(debug_assertions) { "debug" } else { "release" },
        git_commit = GIT_COMMIT,
        os = %record.os,
        os_version = %record.os_version,
        arch = %record.arch,
        cpu_isa = %record.cpu_isa,
        physical_cores = record.physical_cores,
        logical_cores = record.logical_cores,
        ram_total_mb = %record.ram_total_mb,
        ram_available_mb = %record.ram_available_mb,
        gpus = %record.gpus,
        npus = %record.npus,
        power = %record.power,
        ort_version = ORT_LABEL,
        providers = %record.providers,
        provider_policy = %record.provider_policy,
        models = %record.models,
        store_schema_version = STORE_SCHEMA_VERSION,
        roots = record.roots,
        files = record.files,
        passages = record.passages.map(|(_, total)| total),
        coverage = %coverage,
        data_dir_free_mb = %record.data_dir_free_mb,
        "startup record"
    );
}

/// Build and emit the record off the setup thread: the hardware probe may
/// load the provider layer, which must not delay the first window.
pub(crate) fn spawn_startup_record(engine: Engine, data_dir: PathBuf) {
    let _ = std::thread::Builder::new()
        .name("seeky-startup-record".into())
        .spawn(move || {
            let Ok(status) = engine.status() else {
                return;
            };
            let coverage = engine.semantic_coverage().unwrap_or_default();
            let hardware = engine.hardware_for_diagnostics();
            let system = SystemReadings::read(&data_dir);
            emit(&build_record(&status, &coverage, &hardware, &system));
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logging::{LogLimits, Redactor, build, filter_from};
    use seeky_engine::{EngineConfig, EngineEvents, IndexHealth, IndexProgress};
    use std::sync::Arc;
    use std::time::Duration;

    struct NoopEvents;

    impl EngineEvents for NoopEvents {
        fn index_progress(&self, _progress: &IndexProgress) {}

        fn index_health(&self, _health: &IndexHealth) {}
    }

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("seeky-diagnostics-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("scratch dir");
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    // SPEC-0017-R7: the startup event carries exactly the documented fields,
    // and no path of the engine status (data, model, or PDFium location).
    #[test]
    fn startup_record_has_exactly_the_documented_fields() {
        let scratch = Scratch::new("startup");
        let data_dir = scratch.0.join("data");
        let engine = Engine::open_lexical(
            EngineConfig {
                data_dir: data_dir.clone(),
                resource_dir: None,
            },
            Arc::new(NoopEvents),
        )
        .expect("engine");
        let corpus = scratch.0.join("corpus");
        std::fs::create_dir_all(&corpus).expect("corpus");
        std::fs::write(
            corpus.join("note.txt"),
            "A short synthetic note for the startup record test.",
        )
        .expect("file");
        engine.index_path(&corpus).expect("index");
        let status = engine.status().expect("status");
        let coverage = engine.semantic_coverage().expect("coverage");
        let system = SystemReadings::read(&data_dir);
        let hardware = engine.hardware_for_diagnostics();
        let record = build_record(&status, &coverage, &hardware, &system);
        assert_eq!(record.roots, 1);
        assert_eq!(record.files, 1);
        // Passages count the semantic generation; a lexical engine has none.
        assert_eq!(record.passages, Some((0, 0)));
        // Zeros that mean "not counted yet" are not logged as a coverage.
        let counting = [RootCoverage::counting("root", 1)];
        let counting = build_record(&status, &counting, &hardware, &system);
        assert_eq!(counting.passages, None);
        assert_ne!(record.os, "unknown");
        assert!(record.logical_cores >= 1);
        assert!(
            !record.gpus.is_empty(),
            "GPU diagnostics field must be populated"
        );
        assert_eq!(record.models, "none");
        assert_ne!(record.data_dir_free_mb, "unknown");
        if cfg!(any(windows, target_os = "linux")) {
            assert_ne!(record.os_version, "unknown");
            assert_ne!(record.ram_total_mb, "unknown");
            assert_ne!(record.ram_available_mb, "unknown");
        }

        let logs = scratch.0.join("logs");
        let (subscriber, handle) = build(
            &logs,
            LogLimits::default(),
            Arc::new(Redactor::new([3; 32])),
            filter_from(None),
            false,
        )
        .expect("subscriber");
        tracing::subscriber::with_default(subscriber, || emit(&record));
        handle.flush(Duration::from_secs(5));
        engine.shutdown().expect("shutdown");

        let text: String = std::fs::read_dir(&logs)
            .expect("logs")
            .flatten()
            .map(|entry| std::fs::read_to_string(entry.path()).unwrap_or_default())
            .collect();
        let line = text
            .lines()
            .find(|line| line.contains("event=\"startup\""))
            .expect("a startup line");
        let keys: Vec<&str> = line
            .split_whitespace()
            .filter_map(|token| token.split_once('=').map(|(key, _)| key))
            .collect();
        assert_eq!(keys, STARTUP_FIELDS, "{line}");
        let scratch_text = scratch.0.display().to_string();
        assert!(!line.contains(&scratch_text), "{line}");
        assert!(
            !line.contains("<path:"),
            "no path reached the writer: {line}"
        );
    }

    // SPEC-0012-R61
    #[test]
    fn startup_and_copy_diagnostics_include_gpu_names_without_paths() {
        let scratch = Scratch::new("gpu-names");
        let engine = Engine::open(
            EngineConfig {
                data_dir: scratch.0.join("data"),
                resource_dir: None,
            },
            Arc::new(NoopEvents),
        )
        .expect("open engine");
        let status = engine.status().expect("status");
        let mut hardware = engine.hardware_for_diagnostics();
        hardware.gpus = vec![seeky_engine::GpuInfo {
            vendor: seeky_engine::GpuVendor::Nvidia,
            is_discrete: true,
            device_index: 0,
            device_name: Some("NVIDIA GeForce RTX 3090".to_string()),
            driver_version: None,
        }];
        hardware.probed = seeky_engine::ProbeCompleteness::Complete;
        let record = build_record(&status, &[], &hardware, &SystemReadings::default());
        assert!(
            record.gpus.contains("NVIDIA GeForce RTX 3090"),
            "GPU name must appear in startup diagnostics: {}",
            record.gpus
        );
        assert!(!record.gpus.contains(&scratch.0.display().to_string()));
        engine.shutdown().expect("shutdown");
    }
}
