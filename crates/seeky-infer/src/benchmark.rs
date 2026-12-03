//! Quick, bounded CPU-vs-WebGPU hardware speed check (SPEC-0012-R4, R5).
//!
//! Runs a tiny synthetic workload across the installed neural components
//! (embedder, plus reranker and OCR when installed), records the resulting
//! `WorkloadMeasurement` rows into `ModelRegistry`'s `MeasurementStore` so
//! `ProviderPolicy::Auto` can make real measured decisions, and returns a
//! path-free [`ProviderBenchmarkReport`] for Settings.

use crate::Result;
use crate::runtime::ModelRegistry;
use seeky_core::{
    BenchmarkComponentKind, CancelToken, EmbedderWorkloadWinners, EnergySample, ImageInput,
    InferError, MEASUREMENT_SCHEMA_VERSION, ProviderBenchmarkReport, ProviderId, ProviderKind,
    ProviderPolicy, RerankOptions, SessionConfig, Workload, WorkloadMeasurement, WorkloadMetric,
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
) {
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
    };
    let _ = registry.record_measurement(record);
}

fn ms_to_us(ms: f64) -> u64 {
    (ms.max(0.0) * 1000.0).round() as u64
}

fn time_mean_ms<E>(
    warmup: usize,
    runs: usize,
    mut f: impl FnMut() -> std::result::Result<(), E>,
) -> Option<f64> {
    for _ in 0..warmup {
        f().ok()?;
    }
    let started = Instant::now();
    for _ in 0..runs {
        f().ok()?;
    }
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    Some(elapsed_ms / runs.max(1) as f64)
}

fn explicit_session(kind: ProviderKind) -> SessionConfig {
    SessionConfig {
        provider_policy: ProviderPolicy::Explicit(kind),
        ..SessionConfig::default()
    }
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
    let mut samples: Vec<(BenchmarkComponentKind, f64, Option<f64>)> = Vec::with_capacity(3);

    // 1. Embedder (required)
    let embed_manifest = registry.inspect_manifest(embedder_dir, false)?;
    let embed_rev = embed_manifest.manifest().revision.clone();
    let cpu_embedder =
        registry.load_text_embedder(&embed_manifest, &explicit_session(ProviderKind::Cpu))?;
    let embed_var = cpu_embedder.descriptor().variant_id.clone();
    let cpu_idx_ms = time_mean_ms(1, 3, || {
        cpu_embedder
            .embed_passages(&PROBE_PASSAGES, &cancel)
            .map(|_| ())
    })
    .ok_or(InferError::Runtime {
        provider: ProviderKind::Cpu,
        code: -3,
    })?;
    let cpu_q_ms = time_mean_ms(1, 3, || cpu_embedder.embed_query(PROBE_QUERY).map(|_| ())).ok_or(
        InferError::Runtime {
            provider: ProviderKind::Cpu,
            code: -4,
        },
    )?;
    record_metric(
        registry,
        ProviderKind::Cpu,
        &embed_rev,
        &embed_var,
        Workload::Indexing,
        WorkloadMetric::IndexingThroughput {
            items_per_second: (PROBE_PASSAGES.len() as f64) * 1000.0 / cpu_idx_ms.max(0.001),
        },
    );
    let cpu_q_us = ms_to_us(cpu_q_ms);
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
    );
    drop(cpu_embedder);

    let (gpu_q_ms, gpu_idx_ms) = match registry
        .load_text_embedder(&embed_manifest, &explicit_session(ProviderKind::WebGpu))
    {
        Ok(gpu_embedder)
            if gpu_embedder.descriptor().provider == ProviderKind::WebGpu
                && gpu_embedder.descriptor().variant_id == embed_var =>
        {
            let idx_ms = time_mean_ms(1, 3, || {
                gpu_embedder
                    .embed_passages(&PROBE_PASSAGES, &cancel)
                    .map(|_| ())
            })
            .filter(|_| gpu_embedder.indexing_provider() == ProviderKind::WebGpu);
            let q_ms = time_mean_ms(1, 3, || gpu_embedder.embed_query(PROBE_QUERY).map(|_| ()))
                .filter(|_| gpu_embedder.query_provider() == ProviderKind::WebGpu);
            if let Some(ms) = idx_ms {
                record_metric(
                    registry,
                    ProviderKind::WebGpu,
                    &embed_rev,
                    &embed_var,
                    Workload::Indexing,
                    WorkloadMetric::IndexingThroughput {
                        items_per_second: (PROBE_PASSAGES.len() as f64) * 1000.0 / ms.max(0.001),
                    },
                );
            }
            if let Some(ms) = q_ms {
                let us = ms_to_us(ms);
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
                );
            }
            (q_ms, idx_ms)
        }
        _ => (None, None),
    };
    samples.push((BenchmarkComponentKind::Embedder, cpu_idx_ms, gpu_idx_ms));

    // 2. Reranker (optional, only if installed)
    if let Some(rerank_dir) = reranker_dir
        && rerank_dir.join("model.json").is_file()
        && let Ok(manifest) = registry.inspect_manifest(rerank_dir, false)
    {
        let rev = manifest.manifest().revision.clone();
        let var = manifest
            .manifest()
            .components
            .first()
            .and_then(|c| c.variants.first())
            .map(|v| v.variant_id.clone())
            .unwrap_or_default();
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
            && let Some(cpu_ms) = time_mean_ms(1, 2, || {
                cpu_rr
                    .score_pairs(PROBE_QUERY, &PROBE_RERANK_PASSAGES, cpu_opts, &cancel)
                    .map(|_| ())
            })
        {
            let cpu_us = ms_to_us(cpu_ms);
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
            );
            drop(cpu_rr);
            let gpu_ms =
                match registry.load_reranker(&manifest, &explicit_session(ProviderKind::WebGpu)) {
                    Ok(gpu_rr) if gpu_rr.descriptor().provider == ProviderKind::WebGpu => {
                        let ms = time_mean_ms(1, 2, || {
                            gpu_rr
                                .score_pairs(PROBE_QUERY, &PROBE_RERANK_PASSAGES, gpu_opts, &cancel)
                                .map(|_| ())
                        });
                        if let Some(val) = ms {
                            let us = ms_to_us(val);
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
                            );
                        }
                        ms
                    }
                    _ => None,
                };
            samples.push((BenchmarkComponentKind::Reranker, cpu_ms, gpu_ms));
        }
    }

    // 3. OCR (optional, only if installed and enabled)
    if let Some(ocr_dir) = ocr_dir
        && ocr_dir.join("model.json").is_file()
        && let Ok(manifest) = registry.inspect_manifest(ocr_dir, false)
    {
        let rev = manifest.manifest().revision.clone();
        let var = manifest
            .manifest()
            .components
            .first()
            .and_then(|c| c.variants.first())
            .map(|v| v.variant_id.clone())
            .unwrap_or_default();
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
            && let Some(cpu_ms) = time_mean_ms(1, 2, || {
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
                    items_per_second: 1000.0 / cpu_ms.max(0.001),
                },
            );
            drop(cpu_ocr);
            let gpu_ms = match registry
                .load_ocr_engine(&manifest, &explicit_session(ProviderKind::WebGpu))
            {
                Ok(gpu_ocr) => {
                    let ms = time_mean_ms(1, 2, || {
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
                                items_per_second: 1000.0 / val.max(0.001),
                            },
                        );
                    }
                    ms
                }
                Err(_) => None,
            };
            samples.push((BenchmarkComponentKind::Ocr, cpu_ms, gpu_ms));
        }
    }

    let elapsed_ms = overall_start.elapsed().as_millis() as u64;
    let mut report = summarize_provider_benchmark(&samples, min_improvement, elapsed_ms);
    let winner = |cpu_ms, gpu_ms| {
        summarize_provider_benchmark(
            &[(BenchmarkComponentKind::Embedder, cpu_ms, gpu_ms)],
            min_improvement,
            0,
        )
        .winner
    };
    // A query measurement is latency; indexing compares throughput, which is
    // the same speedup ratio for identical input batches.
    report.embedder_winners = Some(EmbedderWorkloadWinners {
        query: winner(cpu_q_ms, gpu_q_ms),
        indexing: winner(cpu_idx_ms, gpu_idx_ms),
    });
    Ok(report)
}
