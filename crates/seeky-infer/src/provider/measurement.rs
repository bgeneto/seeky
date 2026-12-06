//! Measurement records and the bounded measurement protocol (SPEC-0012-R5,
//! §5.4).
//!
//! One record per (provider, model revision, variant, workload, ORT version,
//! device fingerprint, driver version). The table is written atomically into
//! the app cache, carries public identifiers only, and a record from another
//! schema version is discarded rather than reinterpreted.

use super::{AssetCache, ProviderError};
use seeky_core::{
    EnergySample, MEASUREMENT_SCHEMA_VERSION, MeasurementTable, ProviderId, Workload,
    WorkloadMeasurement, WorkloadMetric,
};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The tuple a measurement belongs to (R5).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct MeasurementKey {
    /// Provider and device.
    pub(crate) provider: ProviderId,
    /// Model revision.
    pub(crate) model_revision: String,
    /// Variant identifier.
    pub(crate) variant_id: String,
    /// Workload measured.
    pub(crate) workload: Workload,
    /// ONNX Runtime version.
    pub(crate) ort_version: String,
    /// Device fingerprint.
    pub(crate) device_fingerprint: String,
    /// Driver version.
    pub(crate) driver_version: Option<String>,
}

impl MeasurementKey {
    /// Whether `record` belongs to this tuple and is current.
    pub(crate) fn matches(&self, record: &WorkloadMeasurement) -> bool {
        record.schema_version == MEASUREMENT_SCHEMA_VERSION
            && record.provider == self.provider
            && record.model_revision == self.model_revision
            && record.variant_id == self.variant_id
            && record.workload == self.workload
            && record.ort_version == self.ort_version
            && record.device_fingerprint == self.device_fingerprint
            && record.driver_version == self.driver_version
    }
}

/// The persisted measurement table (§5.4).
#[derive(Clone, Debug)]
pub(crate) struct MeasurementStore {
    path: PathBuf,
}

impl MeasurementStore {
    /// A store at `path`; the parent directory is created on write.
    pub(crate) fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// A store inside the app cache.
    pub(crate) fn in_cache(cache: &AssetCache) -> Self {
        Self::new(cache.measurements_path())
    }

    /// Path of the table.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Read the table; a missing, unreadable, or corrupt file is an empty table
    /// at the current schema version, never an error and never a panic.
    pub(crate) fn load(&self) -> MeasurementTable {
        let Ok(bytes) = std::fs::read(&self.path) else {
            return MeasurementTable::empty();
        };
        match serde_json::from_slice::<MeasurementTable>(&bytes) {
            Ok(mut table) if table.schema_version == MEASUREMENT_SCHEMA_VERSION => {
                table
                    .records
                    .retain(|record| record.schema_version == MEASUREMENT_SCHEMA_VERSION);
                table
            }
            _ => MeasurementTable::empty(),
        }
    }

    /// Write the table atomically (temp file + rename) with public identifiers
    /// only.
    pub(crate) fn save(&self, table: &MeasurementTable) -> Result<(), ProviderError> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|_| ProviderError::Measure)?;
        }
        let bytes = serde_json::to_vec_pretty(table).map_err(|_| ProviderError::Measure)?;
        let temporary = self.path.with_extension("json.tmp");
        std::fs::write(&temporary, &bytes).map_err(|_| ProviderError::Measure)?;
        std::fs::rename(&temporary, &self.path).map_err(|_| ProviderError::Measure)
    }

    /// The newest record for `key`, if present and current.
    ///
    /// A table that accumulated two records of one tuple — a replaced writer,
    /// or a file written by a build before the tuple matched the driver — never
    /// shadows a fresher one: the latest `measured_at` wins (R5).
    pub(crate) fn lookup(&self, key: &MeasurementKey) -> Option<WorkloadMeasurement> {
        self.load()
            .records
            .into_iter()
            .filter(|record| key.matches(record))
            .max_by_key(|record| record.measured_at_unix_s)
    }

    /// Insert or replace the record for its own tuple.
    pub(crate) fn upsert(&self, record: WorkloadMeasurement) -> Result<(), ProviderError> {
        let mut table = self.load();
        let key = MeasurementKey {
            provider: record.provider,
            model_revision: record.model_revision.clone(),
            variant_id: record.variant_id.clone(),
            workload: record.workload,
            ort_version: record.ort_version.clone(),
            device_fingerprint: record.device_fingerprint.clone(),
            driver_version: record.driver_version.clone(),
        };
        table.records.retain(|existing| !key.matches(existing));
        table.schema_version = MEASUREMENT_SCHEMA_VERSION;
        table.records.push(record);
        self.save(&table)
    }
}

/// What one bounded measurement run observed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Sample {
    /// The workload metric.
    pub(crate) metric: WorkloadMetric,
    /// Peak resident bytes over an `Indexing` window; `None` otherwise.
    pub(crate) peak_rss_bytes: Option<u64>,
    /// Measured energy, or `Unavailable`.
    pub(crate) energy: EnergySample,
}

/// Runs one candidate's timed window on synthetic manifest inputs (§5.4).
///
/// The production implementation wraps a real session; tests use fakes, so no
/// measurement test needs hardware.
pub(crate) trait MetricSampler: Send + Sync {
    /// Time `workload` and report the metric plus what the OS exposed.
    fn sample(&self, workload: Workload) -> Result<Sample, ProviderError>;
}

/// Run one candidate's measurement, bounded by `limit` (R5).
///
/// A timeout leaves the record absent, so CPU stays the choice; it never
/// produces a partial or estimated record. The sampler runs on its own worker
/// so the query thread never waits for provider work (R13).
pub(crate) fn measure_bounded(
    sampler: std::sync::Arc<dyn MetricSampler>,
    workload: Workload,
    limit: Duration,
) -> Option<Sample> {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("seeky-provider-measure".to_string())
        .spawn(move || {
            let _ = sender.send(sampler.sample(workload));
        })
        .ok()?;
    let result = receiver.recv_timeout(limit).ok()?;
    result.ok()
}

/// Build a measurement record from one sample.
pub(crate) fn measurement_record(
    key: &MeasurementKey,
    sample: Sample,
    measured_at_unix_s: u64,
) -> WorkloadMeasurement {
    WorkloadMeasurement {
        schema_version: MEASUREMENT_SCHEMA_VERSION,
        provider: key.provider,
        workload: key.workload,
        model_revision: key.model_revision.clone(),
        variant_id: key.variant_id.clone(),
        ort_version: key.ort_version.clone(),
        device_fingerprint: key.device_fingerprint.clone(),
        driver_version: key.driver_version.clone(),
        metric: sample.metric,
        // A `Query` measurement never carries a peak-RSS value (R5).
        peak_rss_bytes: if key.workload == Workload::Indexing {
            sample.peak_rss_bytes
        } else {
            None
        },
        energy: sample.energy,
        measured_at_unix_s,
        spread: None,
        samples: 0,
        capped: false,
    }
}

#[cfg(test)]
mod spread_tests {
    use super::*;
    use seeky_core::{EnergySample, MEASUREMENT_SCHEMA_VERSION};

    fn store() -> (crate::test_support::TestDir, MeasurementStore) {
        let dir = crate::test_support::TestDir::new("measurements-spread");
        let store = MeasurementStore::new(dir.path().join("measurements.json"));
        (dir, store)
    }

    fn record() -> WorkloadMeasurement {
        WorkloadMeasurement {
            schema_version: MEASUREMENT_SCHEMA_VERSION,
            provider: ProviderId::cpu(),
            workload: Workload::Indexing,
            model_revision: "rev-1".to_string(),
            variant_id: "fp32".to_string(),
            ort_version: "ort-test".to_string(),
            device_fingerprint: "windows-x86_64".to_string(),
            driver_version: None,
            metric: WorkloadMetric::IndexingThroughput {
                items_per_second: 120.0,
            },
            peak_rss_bytes: None,
            energy: EnergySample::unavailable(),
            measured_at_unix_s: 1_800_000_000,
            spread: Some(seeky_core::MetricSpread {
                p25: 100.0,
                p75: 140.0,
            }),
            samples: 9,
            capped: false,
        }
    }

    // ADR-0061, SPEC-0012-R55 compatibility: a measurement file written before
    // spreads were recorded still loads, and its record simply has no spread.
    #[test]
    fn measurement_file_without_spread_still_loads() {
        let (_dir, store) = store();
        let written = serde_json::to_value(MeasurementTable {
            schema_version: MEASUREMENT_SCHEMA_VERSION,
            records: vec![record()],
            ..MeasurementTable::empty()
        })
        .expect("a serialisable table");
        // Drop the additive fields, as an older build's file would not have them.
        let mut json = written;
        let row = json["records"]
            .as_array_mut()
            .and_then(|records| records.first_mut())
            .expect("one record");
        for field in ["spread", "samples", "capped"] {
            row.as_object_mut()
                .expect("an object")
                .remove(field)
                .expect("the field is there to remove");
        }
        std::fs::create_dir_all(store.path().parent().expect("a parent")).expect("the directory");
        std::fs::write(store.path(), serde_json::to_vec(&json).expect("bytes")).expect("the file");

        let table = store.load();
        assert_eq!(table.records.len(), 1, "the old record still loads");
        assert_eq!(table.records[0].spread, None, "and carries no spread");
        assert_eq!(table.records[0].samples, 0);
        assert!(!table.records[0].capped);
    }

    // SPEC-0012-R55: an unreadable measurement file means "not measured", never
    // an error and never a startup failure.
    #[test]
    fn unparseable_measurement_file_means_not_measured() {
        let (_dir, store) = store();
        std::fs::create_dir_all(store.path().parent().expect("a parent")).expect("the directory");
        std::fs::write(store.path(), b"{ this is not the table }").expect("the file");
        let table = store.load();
        assert!(table.records.is_empty(), "a corrupt file is no measurement");
        assert_eq!(table.schema_version, MEASUREMENT_SCHEMA_VERSION);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::{
        EpSupplier, MeasurementEnvironment, ProviderId, ProviderKind, Workload,
        WorkloadMeasurement, WorkloadMetric,
    };
    use std::sync::atomic::{AtomicU64, Ordering};

    /// A unique table path: a system temporary directory, never a user path,
    /// unique per process and per call so parallel tests cannot collide.
    fn table_path() -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "seeky-measurements-{}-{unique}.json",
            std::process::id()
        ))
    }

    fn legacy_record() -> WorkloadMeasurement {
        WorkloadMeasurement {
            schema_version: MEASUREMENT_SCHEMA_VERSION,
            provider: ProviderId {
                kind: ProviderKind::WebGpu,
                supplier: EpSupplier::Native,
                device_index: 0,
            },
            workload: Workload::Query,
            model_revision: "revision-1".to_string(),
            variant_id: "published-default".to_string(),
            ort_version: "ort-2.0.0-rc.15".to_string(),
            device_fingerprint: "windows-x86_64".to_string(),
            driver_version: Some("32.0.15.6094".to_string()),
            metric: WorkloadMetric::QueryLatency {
                p50_us: 4_210,
                p95_us: 4_900,
            },
            peak_rss_bytes: None,
            energy: EnergySample::unavailable(),
            measured_at_unix_s: 1_800_000_000,
            spread: None,
            samples: 0,
            capped: false,
        }
    }

    // SPEC-0012-R63: the runtime a record was taken in is never persisted, and
    // every field this plan added to the file is optional with a default, so a
    // `measurements.json` written by an earlier build still loads.
    #[test]
    fn legacy_measurements_file_without_fingerprint_still_loads() {
        let path = table_path();
        let store = MeasurementStore::new(&path);

        // The file an earlier build wrote: the record carries no `spread`,
        // `samples`, `capped`, or `environment` member.
        let mut legacy = serde_json::to_value(MeasurementTable {
            schema_version: MEASUREMENT_SCHEMA_VERSION,
            records: vec![legacy_record()],
            environment: Some(MeasurementEnvironment::new(
                "ort-2.0.0-rc.15",
                "windows-x86_64",
            )),
        })
        .expect("the table serializes");
        let record = legacy
            .get_mut("records")
            .and_then(|records| records.get_mut(0))
            .and_then(serde_json::Value::as_object_mut)
            .expect("one record object");
        for newer in ["spread", "samples", "capped"] {
            record.remove(newer);
        }
        legacy
            .as_object_mut()
            .expect("the table object")
            .remove("environment");
        std::fs::write(
            &path,
            serde_json::to_vec_pretty(&legacy).expect("legacy bytes"),
        )
        .expect("write the legacy table");

        let loaded = store.load();
        assert_eq!(loaded.schema_version, MEASUREMENT_SCHEMA_VERSION);
        assert_eq!(loaded.records.len(), 1, "the legacy record still loads");
        let record = &loaded.records[0];
        assert_eq!(record.samples, 0, "a missing sample count defaults to zero");
        assert!(!record.capped, "a missing cap flag defaults to false");
        assert!(record.spread.is_none(), "a missing spread stays absent");
        assert!(
            record.driver_version.is_some(),
            "the persisted tuple still carries the driver"
        );

        // The tuple it was taken in still resolves, so an upgrade keeps a valid
        // record instead of silently dropping it.
        let key = MeasurementKey {
            provider: record.provider.clone(),
            model_revision: record.model_revision.clone(),
            variant_id: record.variant_id.clone(),
            workload: record.workload,
            ort_version: record.ort_version.clone(),
            device_fingerprint: record.device_fingerprint.clone(),
            driver_version: record.driver_version.clone(),
        };
        let found = store.lookup(&key).expect("the legacy record matches");
        assert_eq!(found.measured_at_unix_s, record.measured_at_unix_s);

        let _ = std::fs::remove_file(&path);
    }
}
