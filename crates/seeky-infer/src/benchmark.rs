//! Quick, bounded CPU-vs-WebGPU hardware speed check (SPEC-0012-R4, R5).
//!
//! Runs a tiny synthetic workload across the installed neural components
//! (embedder, plus reranker and OCR when installed), records the resulting
//! `WorkloadMeasurement` rows into `ModelRegistry`'s `MeasurementStore` so
//! `ProviderPolicy::Auto` can make real measured decisions, and returns a
//! path-free [`ProviderBenchmarkReport`] for Settings.

use crate::Result;
use crate::manifest::{SelectionComponent, selection_key};
use crate::runtime::ModelRegistry;
use seeky_core::{
    ActiveModelDescriptor, BenchmarkComponentKind, CancelToken, EmbedderWorkloadWinners,
    EnergySample, ImageInput, InferError, MEASUREMENT_SCHEMA_VERSION, MetricSpread, ProbeTiming,
    ProviderBenchmarkReport, ProviderId, ProviderKind, ProviderPolicy, RerankOptions,
    SessionConfig, Workload, WorkloadMeasurement, WorkloadMetric, judge_provider_speed,
    summarize_provider_benchmark,
};
use std::path::Path;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// Synthetic passages for the embedder indexing probe (8 passages, ~35-45 words
/// each, multilingual en/pt, no user data).
const PROBE_PASSAGES: [&str; 8] = [
    "Quarterly financial summary covering operating margin, recurring subscription growth, infrastructure expenditure, and cash flow projections for the next fiscal year.",
    "Relatorio trimestral de receitas operacionais, despesas de infraestrutura, margem liquida e previsao de fluxo de caixa para o proximo exercicio fiscal.",
    "Architecture notes on incremental file indexing, crash-safe write-ahead logging, content-addressed vector caches, and background generation promotion.",
    "Notas de arquitetura sobre indexacao incremental de arquivos, gravacao atomica, cache de vetores por conteudo e promocao em segundo plano.",
    "Maintenance checklist for local network storage, backup verification schedules, certificate rotation reminders, and offline disaster recovery procedures.",
    "Lista de verificacao de manutencao para armazenamento local, rotina de copias de seguranca, renovacao de certificados e recuperacao offline.",
    "Meeting minutes regarding product roadmap milestones, multilingual search relevance benchmarks, latency budgets, and release packaging checks.",
    "Ata de reuniao sobre metas do roteiro do produto, avaliacao de relevancia multilingue, metas de latencia e verificacao do instalador.",
];

const PROBE_QUERY: &str = "quarterly financial summary and operating margin";

/// Synthetic passages for the reranker probe (10 pairs).
const PROBE_RERANK_PASSAGES: [&str; 10] = [
    "Quarterly financial summary covering operating margin and cash flow projections.",
    "Relatorio trimestral de receitas operacionais e margem liquida.",
    "Architecture notes on incremental indexing and write-ahead logging.",
    "Maintenance checklist for local storage and backup verification.",
    "Meeting minutes on multilingual search relevance and latency budgets.",
    "Operating margin improved by three percentage points in the third quarter.",
    "Instructions for configuring local file exclusions and folder watchers.",
    "Release checklist for desktop installers and checksum verification.",
    "Summary of quarterly revenue growth across enterprise and desktop tiers.",
    "Troubleshooting guide for offline document extraction and OCR packs.",
];

fn provider_id_for(kind: ProviderKind) -> ProviderId {
    match kind {
        ProviderKind::Cpu => ProviderId::cpu(),
        other => ProviderId {
            kind: other,
            supplier: seeky_core::EpSupplier::Native,
            device_index: 0,
        },
    }
}

fn driver_version_for(registry: &ModelRegistry, kind: ProviderKind) -> Option<String> {
    registry
        .provider_availability()
        .into_iter()
        .find(|entry| entry.id.kind == kind)
        .and_then(|entry| entry.driver_version)
}

fn now_unix_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn record_metric(
    registry: &ModelRegistry,
    kind: ProviderKind,
    model_revision: &str,
    variant_id: &str,
    workload: Workload,
    metric: WorkloadMetric,
    measured: &Measurement,
) {
    // The spread in the metric's own unit (ADR-0061). Throughput runs opposite
    // to its sample time, so its p25 comes from the slowest timing.
    let spread = match &metric {
        WorkloadMetric::QueryLatency { .. } => MetricSpread {
            p25: measured.p25_ms() * 1000.0,
            p75: measured.p75_ms() * 1000.0,
        },
        WorkloadMetric::IndexingThroughput { items_per_second } => {
            let median = measured.median_ms().max(0.001);
            MetricSpread {
                p25: items_per_second * median / measured.p75_ms().max(0.001),
                p75: items_per_second * median / measured.p25_ms().max(0.001),
            }
        }
    };
    let record = WorkloadMeasurement {
        schema_version: MEASUREMENT_SCHEMA_VERSION,
        provider: provider_id_for(kind),
        model_revision: model_revision.to_string(),
        variant_id: variant_id.to_string(),
        workload,
        ort_version: registry.ort_version().to_string(),
        device_fingerprint: registry.device_fingerprint().to_string(),
        driver_version: driver_version_for(registry, kind),
        metric,
        peak_rss_bytes: None,
        energy: EnergySample {
            microjoules_per_item: None,
        },
        measured_at_unix_s: now_unix_s(),
        spread: Some(spread),
        samples: u16::try_from(measured.samples()).unwrap_or(u16::MAX),
        capped: measured.capped(),
    };
    let _ = registry.record_measurement(record);
}

fn ms_to_us(ms: f64) -> u64 {
    (ms.max(0.0) * 1000.0).round() as u64
}

/// The report's view of one probe sample: the median and the interquartile
/// span, both in milliseconds (ADR-0061, SPEC-0012-R58).
fn probe_timing(measured: &Measurement) -> ProbeTiming {
    ProbeTiming {
        median_ms: measured.median_ms(),
        spread: Some(MetricSpread {
            p25: measured.p25_ms(),
            p75: measured.p75_ms(),
        }),
        samples: u16::try_from(measured.samples()).unwrap_or(u16::MAX),
        capped: measured.capped(),
    }
}

/// How one component's probe is timed (ADR-0061).
///
/// Time caps win over run counts: warmup stops at `max_warmup_ms`, and
/// measurement stops at `max_measure_ms` or `max_samples`, but never before
/// three samples, so a slow probe (CPU OCR) overruns by at most three
/// iterations instead of being timed by a single run.
#[derive(Clone, Copy, Debug)]
pub(crate) struct MeasureSpec {
    /// Warmup runs before the first timed sample is trusted.
    pub(crate) min_warmup_runs: u32,
    /// Warmup time to reach, at least, before measuring.
    pub(crate) min_warmup_ms: u64,
    /// Warmup ceiling: never spend more than this on warmup.
    pub(crate) max_warmup_ms: u64,
    /// Samples a settled measurement wants.
    pub(crate) min_samples: u32,
    /// Measurement time to reach, at least, before stopping.
    pub(crate) min_measure_ms: u64,
    /// Sample ceiling.
    pub(crate) max_samples: u32,
    /// Measurement ceiling: stop here even below `min_samples`.
    pub(crate) max_measure_ms: u64,
}

impl Default for MeasureSpec {
    /// The defaults ADR-0061 sets for a production probe.
    fn default() -> Self {
        Self {
            min_warmup_runs: 3,
            min_warmup_ms: 250,
            max_warmup_ms: 1_500,
            min_samples: 5,
            min_measure_ms: 400,
            max_samples: 15,
            max_measure_ms: 2_500,
        }
    }
}

/// One probe's timing: the median, the interquartile span, how many samples
/// produced them, and whether a budget ended it early (ADR-0061).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Measurement {
    median_ms: f64,
    p25_ms: f64,
    p75_ms: f64,
    samples: u32,
    capped: bool,
}

impl Measurement {
    /// The median sample, in milliseconds.
    pub(crate) fn median_ms(&self) -> f64 {
        self.median_ms
    }

    /// The 25th percentile sample, in milliseconds.
    pub(crate) fn p25_ms(&self) -> f64 {
        self.p25_ms
    }

    /// The 75th percentile sample, in milliseconds.
    pub(crate) fn p75_ms(&self) -> f64 {
        self.p75_ms
    }

    /// How many samples the percentiles came from.
    pub(crate) fn samples(&self) -> u32 {
        self.samples
    }

    /// Whether a time budget stopped the measurement below `max_samples`, so
    /// the spread is wider than a settled one.
    pub(crate) fn capped(&self) -> bool {
        self.capped
    }
}

/// The nearest-rank percentile of `samples`, which the caller has sorted.
fn percentile(samples: &[u64], percent: u32) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let rank = (samples.len() - 1) as u64 * u64::from(percent) / 100;
    let index = usize::try_from(rank).unwrap_or(0).min(samples.len() - 1);
    samples[index] as f64
}

/// Time `f` the way ADR-0061 requires: a warmup that clears the GPU clock ramp
/// and the pipeline compile, then enough samples for a median that one spike
/// cannot move, all under the spec's time caps.
///
/// `now_ms` is the monotonic clock, injected so a test can make a spike or a
/// budget cap deterministic without sleeping.
fn measure_median_ms<E>(
    spec: &MeasureSpec,
    mut now_ms: impl FnMut() -> u64,
    mut f: impl FnMut() -> std::result::Result<(), E>,
) -> Option<Measurement> {
    // Warmup: at least `min_warmup_runs`, then until `min_warmup_ms`, and never
    // past `max_warmup_ms`.
    let warmup_started = now_ms();
    let mut runs = 0_u32;
    loop {
        f().ok()?;
        runs = runs.saturating_add(1);
        let elapsed = now_ms().saturating_sub(warmup_started);
        if (runs >= spec.min_warmup_runs && elapsed >= spec.min_warmup_ms)
            || elapsed >= spec.max_warmup_ms
        {
            break;
        }
    }

    // Measurement: stop at `max_samples`, or once the sample and time targets
    // are both met, but never before three samples.
    let measure_started = now_ms();
    let mut samples: Vec<u64> = Vec::new();
    let mut capped = false;
    loop {
        let started = now_ms();
        f().ok()?;
        let finished = now_ms();
        samples.push(finished.saturating_sub(started));
        let count = u32::try_from(samples.len()).unwrap_or(u32::MAX);
        let elapsed = finished.saturating_sub(measure_started);
        if count >= spec.max_samples {
            break;
        }
        if count >= 3 && elapsed >= spec.max_measure_ms {
            capped = count < spec.max_samples;
            break;
        }
        if count >= spec.min_samples.max(3) && elapsed >= spec.min_measure_ms {
            break;
        }
    }
    samples.sort_unstable();
    Some(Measurement {
        median_ms: percentile(&samples, 50),
        p25_ms: percentile(&samples, 25),
        p75_ms: percentile(&samples, 75),
        samples: u32::try_from(samples.len()).unwrap_or(u32::MAX),
        capped,
    })
}

/// `measure_median_ms` on the process clock.
fn measure<E>(
    spec: &MeasureSpec,
    f: impl FnMut() -> std::result::Result<(), E>,
) -> Option<Measurement> {
    let started = Instant::now();
    measure_median_ms(spec, || started.elapsed().as_millis() as u64, f)
}

/// The probe spec for the shipped components.
const PROBE_SPEC: MeasureSpec = MeasureSpec {
    min_warmup_runs: 3,
    min_warmup_ms: 250,
    max_warmup_ms: 1_500,
    min_samples: 5,
    min_measure_ms: 400,
    max_samples: 15,
    max_measure_ms: 2_500,
};

/// A measurement-purpose load: it reports no `ProviderSelected` (R50).
fn explicit_session(kind: ProviderKind) -> SessionConfig {
    SessionConfig {
        provider_policy: ProviderPolicy::Explicit(kind),
        measurement: true,
        ..SessionConfig::default()
    }
}

/// Whether an accelerator measurement may be recorded under the selection
/// key's variant: only when the measured session reports the requested
/// provider and ran that variant. A session without a descriptor (an OCR
/// engine may have none), or with another provider or variant, records
/// nothing (SPEC-0012-R50).
fn accelerator_record_allowed(
    descriptor: Option<&ActiveModelDescriptor>,
    requested: ProviderKind,
    key_variant: &str,
) -> bool {
    descriptor.is_some_and(|descriptor| {
        descriptor.provider == requested && descriptor.variant_id == key_variant
    })
}

/// Run the bounded CPU-vs-WebGPU speed check across installed components and
/// persist the measured tuples into `registry`'s measurement table.
pub(crate) fn run_provider_benchmark(
    registry: &ModelRegistry,
    embedder_dir: &Path,
    reranker_dir: Option<&Path>,
    ocr_dir: Option<&Path>,
    min_improvement: f64,
) -> Result<ProviderBenchmarkReport> {
    let overall_start = Instant::now();
    let cancel = CancelToken::new();
    let mut samples: Vec<(BenchmarkComponentKind, ProbeTiming, Option<ProbeTiming>)> =
        Vec::with_capacity(3);

    // 1. Embedder (required)
    let embed_manifest = registry.inspect_manifest(embedder_dir, false)?;
    let embed_key = selection_key(embed_manifest.manifest(), SelectionComponent::TextEmbedder);
    let embed_rev = embed_key.revision;
    let embed_var = embed_key.variant_id;
    let cpu_embedder =
        registry.load_text_embedder(&embed_manifest, &explicit_session(ProviderKind::Cpu))?;
    let cpu_idx_ms = measure(&PROBE_SPEC, || {
        cpu_embedder
            .embed_passages(&PROBE_PASSAGES, &cancel)
            .map(|_| ())
    })
    .ok_or(InferError::Runtime {
        provider: ProviderKind::Cpu,
        code: -3,
    })?;
    let cpu_q_ms = measure(&PROBE_SPEC, || {
        cpu_embedder.embed_query(PROBE_QUERY).map(|_| ())
    })
    .ok_or(InferError::Runtime {
        provider: ProviderKind::Cpu,
        code: -4,
    })?;
    record_metric(
        registry,
        ProviderKind::Cpu,
        &embed_rev,
        &embed_var,
        Workload::Indexing,
        WorkloadMetric::IndexingThroughput {
            items_per_second: (PROBE_PASSAGES.len() as f64) * 1000.0
                / cpu_idx_ms.median_ms().max(0.001),
        },
        &cpu_idx_ms,
    );
    let cpu_q_us = ms_to_us(cpu_q_ms.median_ms());
    record_metric(
        registry,
        ProviderKind::Cpu,
        &embed_rev,
        &embed_var,
        Workload::Query,
        WorkloadMetric::QueryLatency {
            p50_us: cpu_q_us,
            p95_us: cpu_q_us,
        },
        &cpu_q_ms,
    );
    drop(cpu_embedder);

    let (gpu_q_ms, gpu_idx_ms) = match registry
        .load_text_embedder(&embed_manifest, &explicit_session(ProviderKind::WebGpu))
    {
        Ok(gpu_embedder)
            if accelerator_record_allowed(
                Some(gpu_embedder.descriptor()),
                ProviderKind::WebGpu,
                &embed_var,
            ) =>
        {
            let idx_ms = measure(&PROBE_SPEC, || {
                gpu_embedder
                    .embed_passages(&PROBE_PASSAGES, &cancel)
                    .map(|_| ())
            })
            .filter(|_| gpu_embedder.indexing_provider() == ProviderKind::WebGpu);
            let q_ms = measure(&PROBE_SPEC, || {
                gpu_embedder.embed_query(PROBE_QUERY).map(|_| ())
            })
            .filter(|_| gpu_embedder.query_provider() == ProviderKind::WebGpu);
            if let Some(ms) = idx_ms {
                record_metric(
                    registry,
                    ProviderKind::WebGpu,
                    &embed_rev,
                    &embed_var,
                    Workload::Indexing,
                    WorkloadMetric::IndexingThroughput {
                        items_per_second: (PROBE_PASSAGES.len() as f64) * 1000.0
                            / ms.median_ms().max(0.001),
                    },
                    &ms,
                );
            }
            if let Some(ms) = q_ms {
                let us = ms_to_us(ms.median_ms());
                record_metric(
                    registry,
                    ProviderKind::WebGpu,
                    &embed_rev,
                    &embed_var,
                    Workload::Query,
                    WorkloadMetric::QueryLatency {
                        p50_us: us,
                        p95_us: us,
                    },
                    &ms,
                );
            }
            (q_ms, idx_ms)
        }
        _ => (None, None),
    };
    samples.push((
        BenchmarkComponentKind::Embedder,
        probe_timing(&cpu_idx_ms),
        gpu_idx_ms.as_ref().map(probe_timing),
    ));

    // 2. Reranker (optional, only if installed)
    if let Some(rerank_dir) = reranker_dir
        && rerank_dir.join("model.json").is_file()
        && let Ok(manifest) = registry.inspect_manifest(rerank_dir, false)
    {
        let key = selection_key(manifest.manifest(), SelectionComponent::FirstComponent);
        let (rev, var) = (key.revision, key.variant_id);
        let cpu_opts = RerankOptions {
            max_pairs: PROBE_RERANK_PASSAGES.len(),
            max_pair_tokens: 192,
            micro_batch_size: 4,
        };
        let gpu_opts = RerankOptions {
            max_pairs: PROBE_RERANK_PASSAGES.len(),
            max_pair_tokens: 192,
            micro_batch_size: 10,
        };
        if let Ok(cpu_rr) = registry.load_reranker(&manifest, &explicit_session(ProviderKind::Cpu))
            && let Some(cpu_ms) = measure(&PROBE_SPEC, || {
                cpu_rr
                    .score_pairs(PROBE_QUERY, &PROBE_RERANK_PASSAGES, cpu_opts, &cancel)
                    .map(|_| ())
            })
        {
            let cpu_us = ms_to_us(cpu_ms.median_ms());
            record_metric(
                registry,
                ProviderKind::Cpu,
                &rev,
                &var,
                Workload::Query,
                WorkloadMetric::QueryLatency {
                    p50_us: cpu_us,
                    p95_us: cpu_us,
                },
                &cpu_ms,
            );
            drop(cpu_rr);
            let gpu_ms =
                match registry.load_reranker(&manifest, &explicit_session(ProviderKind::WebGpu)) {
                    Ok(gpu_rr)
                        if accelerator_record_allowed(
                            Some(gpu_rr.descriptor()),
                            ProviderKind::WebGpu,
                            &var,
                        ) =>
                    {
                        let ms = measure(&PROBE_SPEC, || {
                            gpu_rr
                                .score_pairs(PROBE_QUERY, &PROBE_RERANK_PASSAGES, gpu_opts, &cancel)
                                .map(|_| ())
                        });
                        if let Some(val) = ms {
                            let us = ms_to_us(val.median_ms());
                            record_metric(
                                registry,
                                ProviderKind::WebGpu,
                                &rev,
                                &var,
                                Workload::Query,
                                WorkloadMetric::QueryLatency {
                                    p50_us: us,
                                    p95_us: us,
                                },
                                &val,
                            );
                        }
                        ms
                    }
                    _ => None,
                };
            samples.push((
                BenchmarkComponentKind::Reranker,
                probe_timing(&cpu_ms),
                gpu_ms.as_ref().map(probe_timing),
            ));
        }
    }

    // 3. OCR (optional, only if installed and enabled)
    if let Some(ocr_dir) = ocr_dir
        && ocr_dir.join("model.json").is_file()
        && let Ok(manifest) = registry.inspect_manifest(ocr_dir, false)
    {
        let key = selection_key(manifest.manifest(), SelectionComponent::FirstComponent);
        let (rev, var) = (key.revision, key.variant_id);
        // Lightweight synthetic 640x480 white page: exercises the full DB
        // detector graph without needing any user image.
        let bytes = vec![255u8; 640 * 480 * 3];
        let page = ImageInput::Rgb8 {
            width: 640,
            height: 480,
            bytes: &bytes,
        };
        if let Ok(cpu_ocr) =
            registry.load_ocr_engine(&manifest, &explicit_session(ProviderKind::Cpu))
            && let Some(cpu_ms) = measure(&PROBE_SPEC, || {
                cpu_ocr.recognize_page_detailed(page, &cancel).map(|_| ())
            })
        {
            record_metric(
                registry,
                ProviderKind::Cpu,
                &rev,
                &var,
                Workload::Indexing,
                WorkloadMetric::IndexingThroughput {
                    items_per_second: 1000.0 / cpu_ms.median_ms().max(0.001),
                },
                &cpu_ms,
            );
            drop(cpu_ocr);
            let gpu_ms = match registry
                .load_ocr_engine(&manifest, &explicit_session(ProviderKind::WebGpu))
            {
                Ok(gpu_ocr)
                    if accelerator_record_allowed(
                        gpu_ocr.descriptor(),
                        ProviderKind::WebGpu,
                        &var,
                    ) =>
                {
                    let ms = measure(&PROBE_SPEC, || {
                        gpu_ocr.recognize_page_detailed(page, &cancel).map(|_| ())
                    });
                    if let Some(val) = ms {
                        record_metric(
                            registry,
                            ProviderKind::WebGpu,
                            &rev,
                            &var,
                            Workload::Indexing,
                            WorkloadMetric::IndexingThroughput {
                                items_per_second: 1000.0 / val.median_ms().max(0.001),
                            },
                            &val,
                        );
                    }
                    ms
                }
                _ => None,
            };
            samples.push((
                BenchmarkComponentKind::Ocr,
                probe_timing(&cpu_ms),
                gpu_ms.as_ref().map(probe_timing),
            ));
        }
    }

    let elapsed_ms = overall_start.elapsed().as_millis() as u64;
    let mut report = summarize_provider_benchmark(&samples, min_improvement, elapsed_ms);
    // A query measurement is latency; indexing compares throughput, but both
    // verdicts read the same median-and-spread rule (R58).
    let winner = |cpu: &Measurement, gpu: Option<&Measurement>| {
        judge_provider_speed(probe_timing(cpu), gpu.map(probe_timing), min_improvement)
    };
    report.embedder_winners = Some(EmbedderWorkloadWinners {
        query: winner(&cpu_q_ms, gpu_q_ms.as_ref()),
        indexing: winner(&cpu_idx_ms, gpu_idx_ms.as_ref()),
    });
    Ok(report)
}

#[cfg(test)]
mod measure_tests {
    use super::*;
    use std::cell::Cell;

    /// A clock a test advances itself, so a spike and a budget cap are exact.
    struct TestClock {
        now: Cell<u64>,
        step: Cell<u64>,
        spike_at: Cell<Option<u32>>,
        spike: Cell<u64>,
        calls: Cell<u32>,
    }

    impl TestClock {
        fn new(step: u64) -> Self {
            Self {
                now: Cell::new(0),
                step: Cell::new(step),
                spike_at: Cell::new(None),
                spike: Cell::new(0),
                calls: Cell::new(0),
            }
        }

        /// One probe call: advance the clock by `step`, or by `spike` on the
        /// call number `spike_at`.
        fn run(&self) -> std::result::Result<(), ()> {
            let call = self.calls.get() + 1;
            self.calls.set(call);
            let advance = if self.spike_at.get() == Some(call) {
                self.spike.get()
            } else {
                self.step.get()
            };
            self.now.set(self.now.get() + advance);
            Ok(())
        }

        fn now(&self) -> u64 {
            self.now.get()
        }
    }

    fn spec() -> MeasureSpec {
        MeasureSpec {
            min_warmup_runs: 2,
            min_warmup_ms: 10,
            max_warmup_ms: 100,
            min_samples: 5,
            min_measure_ms: 20,
            max_samples: 9,
            max_measure_ms: 1_000,
        }
    }

    // ADR-0061: one spike must not move the answer. The mean would report ~67 ms
    // for a 10 ms probe with one 500 ms sample; the median reports 10 ms.
    #[test]
    fn measure_median_ms_ignores_single_outlier_spike() {
        let clock = TestClock::new(10);
        clock.spike_at.set(Some(5));
        clock.spike.set(500);
        let ceiling = MeasureSpec {
            min_measure_ms: 10_000,
            ..spec()
        };
        let measured =
            measure_median_ms(&ceiling, || clock.now(), || clock.run()).expect("a measured probe");
        assert_eq!(measured.median_ms(), 10.0);
        assert_eq!(measured.samples(), 9, "the sample ceiling ends it");
        assert!(!measured.capped(), "the sample ceiling is not a time cap");
        assert!(
            measured.p75_ms() < 500.0,
            "the spike does not reach the middle of the distribution: {measured:?}"
        );
    }

    // ADR-0061: the time caps win, and the warmup respects both the run floor and
    // the ceiling.
    #[test]
    fn measure_median_ms_honors_warmup_and_budget_caps() {
        // A warmup slower than its ceiling stops at the ceiling, not at a run
        // count it would never reach.
        let clock = TestClock::new(60);
        let cold = MeasureSpec {
            min_warmup_runs: 10,
            min_warmup_ms: 1_000,
            max_warmup_ms: 100,
            min_samples: 3,
            min_measure_ms: 10_000,
            max_samples: 4,
            max_measure_ms: 10_000,
        };
        let measured =
            measure_median_ms(&cold, || clock.now(), || clock.run()).expect("a measured probe");
        // Two warmup calls take it to 120 ms, past the 100 ms ceiling.
        assert_eq!(clock.calls.get(), 2 + measured.samples());
        assert_eq!(measured.samples(), 4, "the sample ceiling ends it");

        // A measurement time cap below the sample target stops early and says so.
        let clock = TestClock::new(200);
        let budget = MeasureSpec {
            min_warmup_runs: 1,
            min_warmup_ms: 0,
            max_warmup_ms: 0,
            min_samples: 15,
            min_measure_ms: 10_000,
            max_samples: 15,
            max_measure_ms: 500,
        };
        let measured =
            measure_median_ms(&budget, || clock.now(), || clock.run()).expect("a measured probe");
        assert!(measured.capped(), "a time cap ended it");
        assert!(measured.samples() >= 3);
    }

    // ADR-0061: a slow probe overruns by at most three iterations, so CPU OCR at
    // 1.34 s/page still gets three samples instead of one.
    #[test]
    fn measure_median_ms_keeps_three_samples_when_time_cap_hits_first() {
        let clock = TestClock::new(1_340);
        let budgeting = MeasureSpec {
            min_warmup_runs: 1,
            min_warmup_ms: 0,
            max_warmup_ms: 0,
            min_samples: 15,
            min_measure_ms: 5_000,
            max_samples: 15,
            max_measure_ms: 300,
        };
        let measured = measure_median_ms(&budgeting, || clock.now(), || clock.run())
            .expect("a measured probe");
        assert_eq!(measured.samples(), 3, "three samples, then the cap");
        assert!(measured.capped());
        assert_eq!(measured.median_ms(), 1_340.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::parse_manifest;
    use crate::test_support::base_manifest_value;
    use seeky_core::{Modality, ModelRole, Precision};

    fn descriptor(provider: ProviderKind, variant_id: &str) -> ActiveModelDescriptor {
        ActiveModelDescriptor {
            role: ModelRole::Embedding,
            id: "model".into(),
            revision: "r1".into(),
            component: "text".into(),
            modality: Modality::Text,
            variant_id: variant_id.into(),
            precision: Precision::Fp32,
            provider,
            dimension: Some(8),
            space_id: None,
            parity_group: None,
            tokenizer_revision: None,
            preprocessing: String::new(),
            sha256: String::new(),
        }
    }

    // SPEC-0012-R50
    #[test]
    fn speed_test_keeps_only_records_of_the_requested_provider() {
        let webgpu = descriptor(ProviderKind::WebGpu, "v1");
        let fell_back = descriptor(ProviderKind::Cpu, "v1");
        let other_variant = descriptor(ProviderKind::WebGpu, "v2");
        assert!(accelerator_record_allowed(
            Some(&webgpu),
            ProviderKind::WebGpu,
            "v1"
        ));
        assert!(
            !accelerator_record_allowed(Some(&fell_back), ProviderKind::WebGpu, "v1"),
            "a session that fell back to CPU records nothing for WebGPU"
        );
        assert!(
            !accelerator_record_allowed(Some(&other_variant), ProviderKind::WebGpu, "v1"),
            "a session that ran another variant records nothing under the key"
        );
    }

    // SPEC-0012-R50
    #[test]
    fn speed_test_skips_a_session_without_a_descriptor() {
        assert!(!accelerator_record_allowed(
            None,
            ProviderKind::WebGpu,
            "v1"
        ));
    }

    // SPEC-0012-R50
    #[test]
    fn speed_test_keys_records_by_the_selection_key() {
        let manifest =
            parse_manifest(base_manifest_value().to_string().as_bytes()).expect("manifest");
        let text = selection_key(&manifest, SelectionComponent::TextEmbedder);
        let component = manifest
            .components
            .iter()
            .find(|component| component.tokenizer.is_some())
            .expect("text component");
        let cpu_variant = crate::select_variant(component, ProviderKind::Cpu).expect("variant");
        assert_eq!(text.model_id, manifest.id);
        assert_eq!(text.revision, manifest.revision);
        assert_eq!(text.component, component.name);
        assert_eq!(text.variant_id, cpu_variant.variant_id);
        let first = selection_key(&manifest, SelectionComponent::FirstComponent);
        assert_eq!(first.component, manifest.components[0].name);
        assert_eq!(first.revision, manifest.revision);
    }
}
