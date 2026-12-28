//! Quick, bounded CPU-vs-WebGPU hardware speed check (SPEC-0012-R4, R5).
//!
//! Runs a representative synthetic workload — a production-sized indexing
//! batch, production-length reranker pairs, and a whole OCR page drawn in code
//! (SPEC-0012-R59) — across the installed neural components (embedder, plus
//! reranker and OCR when installed), records the resulting `WorkloadMeasurement`
//! rows into `ModelRegistry`'s `MeasurementStore` so `ProviderPolicy::Auto` can
//! make real measured decisions, and returns a path-free
//! [`ProviderBenchmarkReport`] for Settings.

use crate::Result;
use crate::manifest::{SelectionComponent, selection_key};
use crate::runtime::ModelRegistry;
use seeky_core::{
    ActiveModelDescriptor, BenchmarkComponentKind, CancelToken, CpuTopology,
    EmbedderWorkloadWinners, EnergySample, GovernorMode, ImageInput, InferError,
    MEASUREMENT_SCHEMA_VERSION, MetricSpread, OcrPageText, ProbeTiming, Processor,
    ProviderBenchmarkReport, ProviderId, ProviderKind, ProviderPolicy, RerankOptions,
    SessionConfig, ThreadPlacement, ThreadPlacer, ThreadPlan, Workload, WorkloadMeasurement,
    WorkloadMetric, judge_provider_speed, summarize_provider_benchmark, thread_plan,
};
use std::path::Path;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// Synthetic source paragraphs the embedder indexing probe assembles its
/// passages from: five in English, five in Portuguese, each a plausible page of
/// a document library. Authored for Seeky; no user data or file content.
const PROBE_PARAGRAPHS_EN: [&str; 5] = [
    "Quarterly revenue grew by eight percent, driven by renewals in the desktop tier and by new deployments in regional offices. Operating margin improved even as infrastructure spending rose, because caching cut the cost of repeated analysis. The finance team expects the trend to hold through the next fiscal year, provided that renewal rates stay above ninety percent. Cash flow remains positive, and the reserve covers six months of running costs.",
    "Incremental indexing walks each root, hashes new content, and queues one job per changed file. A write-ahead log records every passage before it is committed, so a crash loses at most one window of work. Vector caches are keyed by content hash, which lets a renamed file keep its embeddings. Background promotion turns a finished generation into the one queries read, and it never blocks a search that is already running.",
    "Local network storage is checked every Monday for free space, stale mounts, and failing disks. Backup verification restores a sample of files and compares their checksums with the archive manifest. Certificate rotation happens thirty days before expiry, and the reminder lands in the operations calendar. The offline disaster recovery procedure is printed and stored with the hardware, not only on it.",
    "Meeting minutes record the roadmap milestones agreed for the quarter, the owners of each work item, and the tests that prove the work is done. Multilingual search relevance is reviewed with the same queries in every supported language, and any regression is written down before the next release. Latency budgets are checked against the measured numbers rather than the promised ones.",
    "Scanning a page produces an image, and its text layer is rebuilt from the detector's boxes and the recognizer's transcript. Confidence is kept per line, so a poor scan can be reviewed instead of silently trusted. Character error rate is measured against a small redistributable corpus before a model change ships, and a regression blocks the release. Nothing about the page leaves the machine.",
];

/// The same five pages in Portuguese (SPEC-0012-R59's en/pt probe).
const PROBE_PARAGRAPHS_PT: [&str; 5] = [
    "A receita trimestral cresceu oito por cento, puxada pelas renovações do plano desktop e pelas novas instalações em escritórios regionais. A margem operacional melhorou mesmo com o aumento do gasto em infraestrutura, porque o cache reduziu o custo da análise repetida. A equipe financeira espera manter o ritmo no próximo exercício, desde que as renovações fiquem acima de noventa por cento. O fluxo de caixa segue positivo e a reserva cobre seis meses de operação.",
    "A indexação incremental percorre cada raiz, calcula o hash do conteúdo novo e enfileira um trabalho por arquivo alterado. Um registro de gravação antecipada anota cada passagem antes da confirmação, de modo que uma queda perde no máximo uma janela de trabalho. O cache de vetores é indexado pelo hash do conteúdo, então um arquivo renomeado mantém seus vetores. A promoção em segundo plano transforma a geração concluída naquela que as consultas leem.",
    "O armazenamento da rede local é verificado toda segunda-feira quanto a espaço livre, montagens obsoletas e discos com falha. A verificação das cópias restaura uma amostra de arquivos e compara as somas com o manifesto do arquivo. A renovação de certificados acontece trinta dias antes do vencimento, e o lembrete entra no calendário da operação. O procedimento de recuperação offline fica impresso junto do equipamento.",
    "A ata da reunião registra os marcos do roteiro acordados para o trimestre, os responsáveis por cada item e os testes que provam a conclusão do trabalho. A relevância da busca multilíngue é revista com as mesmas consultas em todos os idiomas suportados, e qualquer regressão é anotada antes da próxima versão. As metas de latência são conferidas com os números medidos, não com os prometidos.",
    "Digitalizar uma página produz uma imagem, e a camada de texto é refeita a partir das caixas do detector e da transcrição do reconhecedor. A confiança é guardada por linha, então uma digitalização ruim pode ser revisada em vez de aceita em silêncio. A taxa de erro de caractere é medida com um corpus pequeno e redistribuível antes de uma troca de modelo, e uma regressão bloqueia a versão. Nada da página sai da máquina.",
];

/// Passages in the embedder indexing probe: the production CPU micro-batch
/// (ADR-0056), so a timed call does the batching indexing does.
const EMBED_INDEXING_BATCH: usize = 32;
/// Words a passage of that batch carries at least; the builder adds whole
/// sentences, so the plan's 160–220 word band holds on both ends: the batch
/// lands at 190–214 words a passage, ~6.4k words or ~8.3k tokens a call.
const EMBED_PROBE_MIN_WORDS: usize = 190;
/// Pairs in the reranker query probe (SPEC-0012-R59).
const RERANK_PROBE_PAIRS: usize = 16;
/// Words a reranker passage carries at least (the plan's 120–160 band).
const RERANK_PROBE_MIN_WORDS: usize = 126;
/// The production pair-token limit the reranker probe runs at.
const RERANK_PROBE_MAX_PAIR_TOKENS: usize = 192;
/// Production's reranker micro-batch on CPU, and the one WebGPU runs at
/// (SPEC-0012-R59).
const RERANK_PROBE_CPU_MICRO_BATCH: usize = 4;
/// Production's reranker micro-batch on WebGPU.
const RERANK_PROBE_GPU_MICRO_BATCH: usize = 16;
/// Lines the synthetic OCR page must yield before a provider is timed: fewer
/// means the probe degraded to a no-op, which records nothing (SPEC-0012-R59).
pub(crate) const OCR_PROBE_MIN_LINES: usize = 10;

const PROBE_QUERY: &str = "quarterly financial summary and operating margin";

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

/// Linearly interpolated percentile of `samples`, which the caller has sorted.
///
/// Linear interpolation ensures 3-sample probes (`[a, b, c]`) include `c` in
/// `p75` instead of collapsing `p75 == p50 == b`.
fn percentile(samples: &[u64], percent: u32) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let pos = (samples.len() - 1) as f64 * f64::from(percent) / 100.0;
    let lo = (pos.floor() as usize).min(samples.len() - 1);
    let hi = (pos.ceil() as usize).min(samples.len() - 1);
    let frac = pos - lo as f64;
    samples[lo] as f64 * (1.0 - frac) + samples[hi] as f64 * frac
}

/// Time `f` in microseconds the way ADR-0061 requires, optionally starting with
/// `initial_warmup_runs` already completed since `warmup_started_us`.
fn measure_median_us<E>(
    spec: &MeasureSpec,
    mut now_us: impl FnMut() -> u64,
    warmup_started_us: u64,
    initial_warmup_runs: u32,
    mut f: impl FnMut() -> std::result::Result<(), E>,
) -> Option<Measurement> {
    let min_warmup_us = spec.min_warmup_ms.saturating_mul(1_000);
    let max_warmup_us = spec.max_warmup_ms.saturating_mul(1_000);
    let min_measure_us = spec.min_measure_ms.saturating_mul(1_000);
    let max_measure_us = spec.max_measure_ms.saturating_mul(1_000);

    // Warmup: at least `min_warmup_runs`, then until `min_warmup_ms`, and never
    // past `max_warmup_ms`.
    let mut runs = initial_warmup_runs;
    loop {
        let elapsed = now_us().saturating_sub(warmup_started_us);
        if runs > 0
            && ((runs >= spec.min_warmup_runs && elapsed >= min_warmup_us)
                || elapsed >= max_warmup_us)
        {
            break;
        }
        f().ok()?;
        runs = runs.saturating_add(1);
    }

    // Measurement: stop at `max_samples`, or once the sample and time targets
    // are both met, but never before three samples.
    let measure_started = now_us();
    let mut samples: Vec<u64> = Vec::new();
    let mut capped = false;
    loop {
        let started = now_us();
        f().ok()?;
        let finished = now_us();
        samples.push(finished.saturating_sub(started));
        let count = u32::try_from(samples.len()).unwrap_or(u32::MAX);
        let elapsed = finished.saturating_sub(measure_started);
        if count >= spec.max_samples {
            break;
        }
        if count >= 3 && elapsed >= max_measure_us {
            capped = count < spec.max_samples;
            break;
        }
        if count >= spec.min_samples.max(3) && elapsed >= min_measure_us {
            break;
        }
    }
    samples.sort_unstable();
    Some(Measurement {
        median_ms: percentile(&samples, 50) / 1_000.0,
        p25_ms: percentile(&samples, 25) / 1_000.0,
        p75_ms: percentile(&samples, 75) / 1_000.0,
        samples: u32::try_from(samples.len()).unwrap_or(u32::MAX),
        capped,
    })
}

/// Time `f` the way ADR-0061 requires on an injected millisecond clock.
#[cfg(test)]
fn measure_median_ms<E>(
    spec: &MeasureSpec,
    mut now_ms: impl FnMut() -> u64,
    f: impl FnMut() -> std::result::Result<(), E>,
) -> Option<Measurement> {
    let warmup_started_us = now_ms().saturating_mul(1_000);
    measure_median_us(
        spec,
        || now_ms().saturating_mul(1_000),
        warmup_started_us,
        0,
        f,
    )
}

/// `measure_median_us` on the process clock (microsecond resolution so fast
/// sub-millisecond probes never truncate to `0.0 ms`).
fn measure<E>(
    spec: &MeasureSpec,
    f: impl FnMut() -> std::result::Result<(), E>,
) -> Option<Measurement> {
    let started = Instant::now();
    measure_median_us(
        spec,
        || u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX),
        0,
        0,
        f,
    )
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

/// Which authored paragraph set a probe sentence comes from.
#[derive(Clone, Copy)]
enum ProbeLanguage {
    /// The English paragraphs.
    English,
    /// The Portuguese paragraphs.
    Portuguese,
}

/// The sentences of the authored paragraphs in `language`, in reading order.
fn probe_sentences(language: ProbeLanguage) -> Vec<&'static str> {
    let paragraphs: &[&'static str] = match language {
        ProbeLanguage::English => &PROBE_PARAGRAPHS_EN,
        ProbeLanguage::Portuguese => &PROBE_PARAGRAPHS_PT,
    };
    paragraphs
        .iter()
        .flat_map(|paragraph| paragraph.split_inclusive('.'))
        .map(str::trim)
        .filter(|sentence| !sentence.is_empty())
        .collect()
}

/// One probe passage of `min_words` words at least, assembled from the authored
/// sentences from `seed` onwards, wrapping around the set. Whole sentences keep
/// the passage readable prose and keep the build deterministic: no random
/// source, no files, the same batch on every run (SPEC-0012-R59).
fn probe_passage(sentences: &[&'static str], seed: usize, min_words: usize) -> String {
    let mut passage = String::new();
    let mut words = 0;
    let mut index = seed;
    while words < min_words && !sentences.is_empty() {
        if !passage.is_empty() {
            passage.push(' ');
        }
        let sentence = sentences[index % sentences.len()];
        passage.push_str(sentence);
        words += sentence.split_whitespace().count();
        index += 1;
    }
    passage
}

/// The embedder indexing probe: [`EMBED_INDEXING_BATCH`] en/pt passages of
/// 160–220 words, so one timed call carries ~8–10k tokens the way a window of
/// stored passages does (SPEC-0012-R59).
fn indexing_probe_passages() -> Vec<String> {
    let english = probe_sentences(ProbeLanguage::English);
    let portuguese = probe_sentences(ProbeLanguage::Portuguese);
    let mut passages = Vec::with_capacity(EMBED_INDEXING_BATCH);
    for index in 0..EMBED_INDEXING_BATCH {
        let (sentences, seed) = if index % 2 == 0 {
            (&english, index / 2)
        } else {
            (&portuguese, index / 2)
        };
        passages.push(probe_passage(sentences, seed, EMBED_PROBE_MIN_WORDS));
    }
    passages
}

/// The reranker query probe: [`RERANK_PROBE_PAIRS`] en/pt passages of 120–160
/// words, scored against [`PROBE_QUERY`] at the production pair-token limit
/// (SPEC-0012-R59).
fn reranker_probe_passages() -> Vec<String> {
    let english = probe_sentences(ProbeLanguage::English);
    let portuguese = probe_sentences(ProbeLanguage::Portuguese);
    let mut passages = Vec::with_capacity(RERANK_PROBE_PAIRS);
    for index in 0..RERANK_PROBE_PAIRS {
        let (sentences, seed) = if index % 2 == 0 {
            (&english, index / 2 + 1)
        } else {
            (&portuguese, index / 2 + 1)
        };
        passages.push(probe_passage(sentences, seed, RERANK_PROBE_MIN_WORDS));
    }
    passages
}

/// Production's reranker options for `provider`, which the probe runs at
/// (SPEC-0012-R59).
fn reranker_probe_options(provider: ProviderKind) -> RerankOptions {
    let micro_batch_size = if provider == ProviderKind::WebGpu {
        RERANK_PROBE_GPU_MICRO_BATCH
    } else {
        RERANK_PROBE_CPU_MICRO_BATCH
    };
    RerankOptions {
        max_pairs: RERANK_PROBE_PAIRS,
        max_pair_tokens: RERANK_PROBE_MAX_PAIR_TOKENS,
        micro_batch_size,
    }
}

/// Time one OCR provider on the synthetic page, or record nothing when the page
/// did not yield text.
///
/// The first call doubles as the warmup's first run and the text check: a
/// raster the graph could not read (a mis-scaled page, a detector that found
/// nothing) would otherwise be timed as the cheapest OCR and win the selection.
/// Fewer than [`OCR_PROBE_MIN_LINES`] lines — or a failed call — records
/// nothing and logs the count as `ocr_probe_lines`, counts only (SPEC-0012-R59,
/// R57, R29). The returned count rides the report for the engine's R57 record.
fn measure_ocr_probe(
    spec: &MeasureSpec,
    mut recognize: impl FnMut() -> std::result::Result<OcrPageText, InferError>,
) -> Option<(Measurement, u32)> {
    let started = Instant::now();
    let lines = match recognize() {
        Ok(page) if page.lines.len() >= OCR_PROBE_MIN_LINES => {
            tracing::info!(
                ocr_probe_lines = page.lines.len(),
                min_lines = OCR_PROBE_MIN_LINES,
                "ocr probe page carries text"
            );
            u32::try_from(page.lines.len()).unwrap_or(u32::MAX)
        }
        Ok(page) => {
            tracing::info!(
                ocr_probe_lines = page.lines.len(),
                min_lines = OCR_PROBE_MIN_LINES,
                "ocr probe page carries too little text; not measured"
            );
            return None;
        }
        Err(_) => {
            tracing::info!(
                ocr_probe_lines = 0,
                min_lines = OCR_PROBE_MIN_LINES,
                "ocr probe page could not be read; not measured"
            );
            return None;
        }
    };
    // The validation call above already served as warmup run 1 within `max_warmup_ms`.
    measure_median_us(
        spec,
        || u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX),
        0,
        1,
        || recognize().map(|_| ()),
    )
    .map(|measured| (measured, lines))
}

/// A measurement-purpose load: it reports no `ProviderSelected` (R50). `Auto`
/// asks whether an accelerator is faster than the CPU can be, so indexing gets
/// the threads of full speed; a search keeps its own (SPEC-0012-R71).
fn explicit_session(kind: ProviderKind, full_speed: &ThreadPlan) -> SessionConfig {
    SessionConfig {
        provider_policy: ProviderPolicy::Explicit(kind),
        indexing_intra_op_threads: full_speed.threads,
        indexing_placement: full_speed.placement,
        measurement: true,
        ..SessionConfig::default()
    }
}

/// Measures indexing where full speed runs it. The calling thread computes
/// with the threads of the session, so it needs the place too; a thread of its
/// own takes that place away when it ends.
fn on_indexing_thread<T: Send>(
    placer: &dyn ThreadPlacer,
    placement: ThreadPlacement,
    work: impl FnOnce() -> T + Send,
) -> Result<T> {
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new()
            .name("seeky-speed-test".to_string())
            .spawn_scoped(scope, || {
                // A refused wish is no error: the work runs on any core.
                placer.place(placement);
                work()
            })
            .map_err(|error| InferError::Io(error.kind()))?;
        match thread.join() {
            Ok(value) => Ok(value),
            Err(panic) => std::panic::resume_unwind(panic),
        }
    })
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

/// What the embedder part measured: the CPU, and the card where it ran.
struct EmbedderTimes {
    model_id: String,
    query: (Measurement, Option<Measurement>),
    indexing: (Measurement, Option<Measurement>),
}

fn measure_embedder(
    registry: &ModelRegistry,
    dir: &Path,
    full_speed: &ThreadPlan,
    placer: &dyn ThreadPlacer,
) -> Result<EmbedderTimes> {
    let session = |kind| explicit_session(kind, full_speed);
    let place = full_speed.placement;
    let cancel = CancelToken::new();
    let embed_manifest = registry.inspect_manifest(dir, false)?;
    let embed_key = selection_key(embed_manifest.manifest(), SelectionComponent::TextEmbedder);
    let embed_rev = embed_key.revision;
    let embed_var = embed_key.variant_id;
    // The indexing probe is a full production micro-batch of stored-length
    // passages; the query probe stays batch 1 (SPEC-0012-R59).
    let indexing_passages = indexing_probe_passages();
    let indexing_texts: Vec<&str> = indexing_passages.iter().map(String::as_str).collect();
    let indexing_items = indexing_texts.len() as f64;
    let cpu_embedder = registry.load_text_embedder(&embed_manifest, &session(ProviderKind::Cpu))?;
    let cpu_idx_ms = on_indexing_thread(placer, place, || {
        measure(&PROBE_SPEC, || {
            cpu_embedder
                .embed_passages(&indexing_texts, &cancel)
                .map(|_| ())
        })
    })?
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
            items_per_second: indexing_items * 1000.0 / cpu_idx_ms.median_ms().max(0.001),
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

    let (gpu_q_ms, gpu_idx_ms) =
        match registry.load_text_embedder(&embed_manifest, &session(ProviderKind::WebGpu)) {
            Ok(gpu_embedder)
                if accelerator_record_allowed(
                    Some(gpu_embedder.descriptor()),
                    ProviderKind::WebGpu,
                    &embed_var,
                ) =>
            {
                let idx_ms = on_indexing_thread(placer, place, || {
                    measure(&PROBE_SPEC, || {
                        gpu_embedder
                            .embed_passages(&indexing_texts, &cancel)
                            .map(|_| ())
                    })
                })?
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
                            items_per_second: indexing_items * 1000.0 / ms.median_ms().max(0.001),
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
    Ok(EmbedderTimes {
        model_id: embed_key.model_id,
        query: (cpu_q_ms, gpu_q_ms),
        indexing: (cpu_idx_ms, gpu_idx_ms),
    })
}

/// Run the bounded CPU-vs-WebGPU speed check across installed components and
/// persist the measured tuples into `registry`'s measurement table.
pub(crate) fn run_provider_benchmark(
    registry: &ModelRegistry,
    embedder_dir: Option<&Path>,
    reranker_dir: Option<&Path>,
    ocr_dir: Option<&Path>,
    min_improvement: f64,
    topology: &CpuTopology,
    placer: &dyn ThreadPlacer,
) -> Result<ProviderBenchmarkReport> {
    let overall_start = Instant::now();
    let full_speed = thread_plan(topology, GovernorMode::FullSpeed, Processor::Cpu);
    let session = |kind| explicit_session(kind, &full_speed);
    let place = full_speed.placement;
    let cancel = CancelToken::new();
    let mut samples: Vec<(BenchmarkComponentKind, ProbeTiming, Option<ProbeTiming>)> =
        Vec::with_capacity(3);
    let mut model_ids: Vec<(BenchmarkComponentKind, String)> = Vec::with_capacity(3);
    let mut ocr_lines: Option<u32> = None;

    // 1. Embedder (left out when OCR alone is measured, SPEC-0012-R72)
    let embedder = embedder_dir
        .map(|dir| measure_embedder(registry, dir, &full_speed, placer))
        .transpose()?;
    if let Some(embedder) = &embedder {
        model_ids.push((BenchmarkComponentKind::Embedder, embedder.model_id.clone()));
        samples.push((
            BenchmarkComponentKind::Embedder,
            probe_timing(&embedder.indexing.0),
            embedder.indexing.1.as_ref().map(probe_timing),
        ));
    }

    // 2. Reranker (optional, only if installed)
    if let Some(rerank_dir) = reranker_dir
        && rerank_dir.join("model.json").is_file()
        && let Ok(manifest) = registry.inspect_manifest(rerank_dir, false)
    {
        let key = selection_key(manifest.manifest(), SelectionComponent::FirstComponent);
        let rerank_model_id = key.model_id.clone();
        let (rev, var) = (key.revision, key.variant_id);
        // Production-sized pairs at production's pair-token limit and
        // micro-batches, not a handful of one-line snippets (SPEC-0012-R59).
        let pair_passages = reranker_probe_passages();
        let pairs: Vec<&str> = pair_passages.iter().map(String::as_str).collect();
        let cpu_opts = reranker_probe_options(ProviderKind::Cpu);
        let gpu_opts = reranker_probe_options(ProviderKind::WebGpu);
        if let Ok(cpu_rr) = registry.load_reranker(&manifest, &session(ProviderKind::Cpu))
            && let Some(cpu_ms) = measure(&PROBE_SPEC, || {
                cpu_rr
                    .score_pairs(PROBE_QUERY, &pairs, cpu_opts, &cancel)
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
            let gpu_ms = match registry.load_reranker(&manifest, &session(ProviderKind::WebGpu)) {
                Ok(gpu_rr)
                    if accelerator_record_allowed(
                        Some(gpu_rr.descriptor()),
                        ProviderKind::WebGpu,
                        &var,
                    ) =>
                {
                    let ms = measure(&PROBE_SPEC, || {
                        gpu_rr
                            .score_pairs(PROBE_QUERY, &pairs, gpu_opts, &cancel)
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
            model_ids.push((BenchmarkComponentKind::Reranker, rerank_model_id));
        }
    }

    // 3. OCR (optional, only if installed and enabled)
    if let Some(ocr_dir) = ocr_dir
        && ocr_dir.join("model.json").is_file()
        && let Ok(manifest) = registry.inspect_manifest(ocr_dir, false)
    {
        let key = selection_key(manifest.manifest(), SelectionComponent::FirstComponent);
        let ocr_model_id = key.model_id.clone();
        let (rev, var) = (key.revision, key.variant_id);
        // A deterministic 1,200 × 1,600 page of 24 text lines drawn from the
        // embedded bitmap font: the probe runs detection and recognition over a
        // whole page and never opens a user image (SPEC-0012-R59).
        let bytes = crate::probe_page::render_page();
        let page = ImageInput::Rgb8 {
            width: crate::probe_page::PAGE_WIDTH,
            height: crate::probe_page::PAGE_HEIGHT,
            bytes: &bytes,
        };
        if let Ok(cpu_ocr) = registry.load_ocr_engine(&manifest, &session(ProviderKind::Cpu))
            && let Some((cpu_ms, lines)) = on_indexing_thread(placer, place, || {
                measure_ocr_probe(&PROBE_SPEC, || {
                    cpu_ocr.recognize_page_detailed(page, &cancel)
                })
            })?
        {
            ocr_lines = Some(lines);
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
            let gpu_ms = match registry.load_ocr_engine(&manifest, &session(ProviderKind::WebGpu)) {
                Ok(gpu_ocr)
                    if accelerator_record_allowed(
                        gpu_ocr.descriptor(),
                        ProviderKind::WebGpu,
                        &var,
                    ) =>
                {
                    let ms = on_indexing_thread(placer, place, || {
                        measure_ocr_probe(&PROBE_SPEC, || {
                            gpu_ocr.recognize_page_detailed(page, &cancel)
                        })
                    })?
                    .map(|(measured, _)| measured);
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
            model_ids.push((BenchmarkComponentKind::Ocr, ocr_model_id));
        }
    }

    let elapsed_ms = overall_start.elapsed().as_millis() as u64;
    let mut report = summarize_provider_benchmark(&samples, min_improvement, elapsed_ms);
    for (kind, id) in model_ids {
        if let Some(component) = report
            .components
            .iter_mut()
            .find(|component| component.component == kind)
        {
            component.model_id = Some(id);
        }
    }
    if let Some(lines) = ocr_lines
        && let Some(component) = report
            .components
            .iter_mut()
            .find(|component| component.component == BenchmarkComponentKind::Ocr)
    {
        component.ocr_lines = Some(lines);
    }
    // A query measurement is latency; indexing compares throughput, but both
    // verdicts read the same median-and-spread rule (R58).
    let winner = |cpu: &Measurement, gpu: Option<&Measurement>| {
        judge_provider_speed(probe_timing(cpu), gpu.map(probe_timing), min_improvement)
    };
    report.embedder_winners = embedder.map(|embedder| EmbedderWorkloadWinners {
        query: winner(&embedder.query.0, embedder.query.1.as_ref()),
        indexing: winner(&embedder.indexing.0, embedder.indexing.1.as_ref()),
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
mod probe_tests {
    use super::*;
    use seeky_core::{OcrLine, OcrPageText};
    use std::cell::Cell;

    /// A spec whose warmup and measurement end after one call and three
    /// samples, so the test never spends the production time caps.
    fn quick_spec() -> MeasureSpec {
        MeasureSpec {
            min_warmup_runs: 1,
            min_warmup_ms: 0,
            max_warmup_ms: 0,
            min_samples: 3,
            min_measure_ms: 0,
            max_samples: 3,
            max_measure_ms: 0,
        }
    }

    fn page_with_lines(lines: usize) -> OcrPageText {
        OcrPageText {
            text: "synthetic line".to_string(),
            lines: (0..lines)
                .map(|_| OcrLine {
                    text: "synthetic line".to_string(),
                    confidence: None,
                })
                .collect(),
            mean_confidence: None,
            stage_timings: None,
        }
    }

    // SPEC-0012-R59: a page that came back nearly empty is a degraded probe, and
    // a no-op would otherwise be timed as the fastest OCR and win the selection.
    #[test]
    fn ocr_probe_with_too_few_lines_records_nothing() {
        let calls = Cell::new(0);
        let refused = measure_ocr_probe(&quick_spec(), || {
            calls.set(calls.get() + 1);
            Ok(page_with_lines(OCR_PROBE_MIN_LINES - 1))
        });
        assert!(refused.is_none(), "too few lines records nothing");
        assert_eq!(calls.get(), 1, "the text check stops before any sample");

        let calls = Cell::new(0);
        let failed = measure_ocr_probe(&quick_spec(), || {
            calls.set(calls.get() + 1);
            Err(InferError::Cancelled)
        });
        assert!(failed.is_none(), "a failed warmup records nothing");
        assert_eq!(calls.get(), 1);

        let calls = Cell::new(0);
        let (measured, lines) = measure_ocr_probe(&quick_spec(), || {
            calls.set(calls.get() + 1);
            Ok(page_with_lines(OCR_PROBE_MIN_LINES))
        })
        .expect("a page with enough text is timed");
        assert_eq!(measured.samples(), 3);
        assert_eq!(lines as usize, OCR_PROBE_MIN_LINES);
        assert!(calls.get() > 1, "the timed runs follow the text check");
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

    // SPEC-0012-R59: the indexing probe is the production micro-batch of stored
    // passages, not eight one-line snippets, and it is the same batch each run.
    #[test]
    fn indexing_probe_builds_thirty_two_long_passages() {
        let passages = indexing_probe_passages();
        assert_eq!(passages.len(), EMBED_INDEXING_BATCH);
        let mut total_words = 0;
        for (index, passage) in passages.iter().enumerate() {
            let words = passage.split_whitespace().count();
            assert!(
                (160..=220).contains(&words),
                "passage {index} carries {words} words"
            );
            total_words += words;
        }
        // At ~1.3 tokens per word the call carries ~8k tokens, the 8-10k the
        // plan asks a representative indexing call to hold.
        assert!(
            (6_000..=6_800).contains(&total_words),
            "the batch carries {total_words} words"
        );

        assert_eq!(passages, indexing_probe_passages(), "deterministic");
        let mut distinct = passages.clone();
        distinct.sort();
        distinct.dedup();
        assert_eq!(
            distinct.len(),
            passages.len(),
            "every passage of the batch differs from the others"
        );
    }

    // SPEC-0012-R59: the reranker probe is 16 passages of stored-passage length
    // at production's pair-token limit and micro-batch sizes.
    #[test]
    fn reranker_probe_pairs_sixteen_representative_passages() {
        let passages = reranker_probe_passages();
        assert_eq!(passages.len(), RERANK_PROBE_PAIRS);
        for (index, passage) in passages.iter().enumerate() {
            let words = passage.split_whitespace().count();
            assert!(
                (120..=160).contains(&words),
                "pair {index} carries {words} words"
            );
        }
        assert_eq!(passages, reranker_probe_passages(), "deterministic");

        let cpu = reranker_probe_options(ProviderKind::Cpu);
        let gpu = reranker_probe_options(ProviderKind::WebGpu);
        assert_eq!(cpu.micro_batch_size, 4, "production's CPU micro-batch");
        assert_eq!(gpu.micro_batch_size, 16, "production's GPU micro-batch");
        assert_eq!(cpu.max_pair_tokens, 192);
        assert_eq!(gpu.max_pair_tokens, 192);
        assert_eq!(cpu.max_pairs, RERANK_PROBE_PAIRS);
        assert_eq!(gpu.max_pairs, RERANK_PROBE_PAIRS);
    }

    #[test]
    fn sub_millisecond_probe_does_not_truncate_to_zero_ms() {
        let clock = std::cell::Cell::new(0_u64);
        let spec = MeasureSpec {
            min_warmup_runs: 1,
            min_warmup_ms: 0,
            max_warmup_ms: 100,
            min_samples: 3,
            min_measure_ms: 0,
            max_samples: 3,
            max_measure_ms: 100,
        };
        // Simulate a 400-microsecond probe (0.4 ms): whole-ms truncation would
        // have produced 0.0 ms and triggered a false CPU win.
        let measured = measure_median_us(
            &spec,
            || clock.get(),
            0,
            0,
            || -> std::result::Result<(), ()> {
                clock.set(clock.get() + 400);
                Ok(())
            },
        )
        .expect("sub-millisecond measurement");
        assert!(
            (measured.median_ms() - 0.4).abs() < 1e-6,
            "expected 0.4 ms, got {}",
            measured.median_ms()
        );
        assert!(measured.p25_ms() > 0.0 && measured.p75_ms() > 0.0);
    }

    #[test]
    fn three_sample_percentile_includes_upper_sample_in_p75() {
        let samples = [10_u64, 20, 40];
        assert!((percentile(&samples, 25) - 15.0).abs() < 1e-9);
        assert!((percentile(&samples, 50) - 20.0).abs() < 1e-9);
        assert!(
            (percentile(&samples, 75) - 30.0).abs() < 1e-9,
            "3-sample p75 must interpolate between samples[1]=20 and samples[2]=40, got {}",
            percentile(&samples, 75)
        );
    }
}

#[cfg(all(test, feature = "hw-tests"))]
mod probe_hw_tests {
    #![allow(clippy::unwrap_used, clippy::print_stderr)]

    use super::*;
    use crate::probe_page;
    use crate::{ModelRegistry, OrtRuntimeConfig, dev_ocr_dir_override};
    use seeky_core::OcrEngine;
    use std::path::PathBuf;
    use std::sync::Arc;

    /// The smallest spec that still yields three samples, so the hardware check
    /// spends its time on the graph rather than on the production caps.
    fn quick_spec() -> MeasureSpec {
        MeasureSpec {
            min_warmup_runs: 1,
            min_warmup_ms: 0,
            max_warmup_ms: 0,
            min_samples: 3,
            min_measure_ms: 0,
            max_samples: 3,
            max_measure_ms: 60_000,
        }
    }

    /// The PP-OCRv6 graph from the development overrides, or `None` to skip.
    fn ocr_engine() -> Option<Arc<dyn OcrEngine>> {
        let library = std::env::var_os("SEEKY_ORT_LIB")
            .map(PathBuf::from)
            .filter(|path| path.is_file());
        let (Some(library), Some(model_dir)) = (library, dev_ocr_dir_override()) else {
            eprintln!("skipping: set SEEKY_ORT_LIB and SEEKY_OCR_DIR");
            return None;
        };
        let cache = std::env::temp_dir().join(format!("seeky-ocr-probe-hw-{}", std::process::id()));
        let registry = ModelRegistry::init(
            OrtRuntimeConfig {
                ort_library_path: library,
                cache_dir: cache,
                webgpu_library_path: None,
            },
            Arc::new(seeky_core::NoopEventSink),
        )
        .expect("initialize ONNX Runtime");
        let manifest = registry
            .inspect_manifest(&model_dir, false)
            .expect("the PP-OCRv6 tiny manifest");
        Some(
            registry
                .load_ocr_engine(&manifest, &SessionConfig::default())
                .expect("load the OCR engine"),
        )
    }

    // SPEC-0012-R59: the synthetic page reaches both halves of the graph — the
    // detector returns the drawn lines and the recognizer transcribes them — so
    // the probe cannot time two no-ops.
    #[test]
    fn ocr_probe_page_triggers_both_detector_and_recognizer() {
        let Some(engine) = ocr_engine() else {
            return;
        };
        let bytes = probe_page::render_page();
        let page = ImageInput::Rgb8 {
            width: probe_page::PAGE_WIDTH,
            height: probe_page::PAGE_HEIGHT,
            bytes: &bytes,
        };
        let cancel = CancelToken::new();

        let page_text = engine
            .recognize_page_detailed(page, &cancel)
            .expect("recognize the probe page");
        assert!(
            page_text.lines.len() >= OCR_PROBE_MIN_LINES,
            "the detector found {} of {} drawn lines",
            page_text.lines.len(),
            probe_page::PAGE_LINES
        );
        for line in &page_text.lines {
            assert!(
                !line.text.trim().is_empty(),
                "a detected line came back with no transcript"
            );
        }
        let letters = page_text
            .text
            .chars()
            .filter(|character| character.is_alphanumeric())
            .count();
        assert!(
            letters >= 120,
            "the recognizer transcribed {letters} characters"
        );

        // The production gate accepts the page, so a provider is timed on it
        // rather than recording nothing.
        let measured = measure_ocr_probe(&quick_spec(), || {
            engine.recognize_page_detailed(page, &cancel)
        });
        assert!(
            measured.is_some(),
            "the page passes the text gate, so the OCR probe measures it"
        );
    }
}
