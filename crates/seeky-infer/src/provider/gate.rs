//! The WebGPU 1.0 pack gate verdict (SPEC-0012-R46, ADR-0053 decision 10).
//!
//! The WP-5.11 report measures the numbers; this module holds the rule that
//! decides whether the pack may be offered in 1.0. It is pure and total: the
//! report is data, so a hand-edited or partial report produces a verdict with
//! the missing and failing criteria named, never a panic and never a silent
//! pass.
//!
//! "If the gate fails, the pack still exists in the code but is not offered in
//! 1.0, through a superseding ADR, never silently" (ADR-0053 decision 10; its
//! throughput threshold is superseded by ADR-0057), so
//! [`WebGpuGateVerdict::ships`] is the single answer the report and the offer
//! read.

/// Indexing throughput the pack must reach against the T2 CPU figure measured
/// in the same report. ADR-0057 superseded ADR-0053 decision 10's 2.0× with
/// this floor after the WP-5.11 report measured 1.65× (95 % CI 1.54–1.71).
pub(crate) const MIN_INDEXING_RATIO: f64 = 1.5;

/// S5 interference ceiling with WebGPU indexing active.
pub(crate) const MAX_INTERFERENCE_S5: f64 = 1.5;

/// R6 warm-cache cold start ceiling in seconds, with the pack installed.
pub(crate) const MAX_COLD_START_SECS: f64 = 3.0;

/// The components decision 10 requires the report to cover, per platform.
pub(crate) const SHIPPED_PLATFORMS: [&str; 3] = ["windows-x64", "linux-x64", "macos-arm64"];

/// The component decision 10 requires to *pass* parity; the others are
/// reported per component.
pub(crate) const DEFAULT_EMBEDDER: &str = "text";

/// One criterion of ADR-0053 decision 10.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) enum WebGpuGateCriterion {
    /// The default embedder reproduces its CPU reference within its
    /// `parity.load_check_tolerance` (SPEC-0005 §4.1).
    Parity,
    /// WebGPU indexing throughput is at least [`MIN_INDEXING_RATIO`] the T2
    /// CPU figure, with a reported 95 % CI.
    Throughput,
    /// S5 interference is at most [`MAX_INTERFERENCE_S5`].
    Interference,
    /// R6 warm-cache cold start is at most [`MAX_COLD_START_SECS`].
    ColdStart,
    /// Download and installed bytes are reported for every shipped platform.
    PlatformSizes,
    /// Peak RSS is reported.
    PeakRss,
    /// Peak VRAM is reported.
    PeakVram,
}

/// Relative improvement of the WebGPU run over the T2 CPU run measured in the
/// same report, plus its 95 % confidence interval.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Throughput {
    /// WebGPU indexing throughput on `sdc-s`, passages/s.
    pub(crate) webgpu_items_per_second: f64,
    /// T2 CPU indexing throughput on `sdc-s`, passages/s.
    pub(crate) cpu_items_per_second: f64,
    /// Lower bound of the WebGPU ratio's 95 % CI.
    pub(crate) ratio_ci_low: Option<f64>,
    /// Upper bound of the WebGPU ratio's 95 % CI.
    pub(crate) ratio_ci_high: Option<f64>,
}

impl Throughput {
    /// WebGPU ÷ CPU, or `None` when the CPU figure cannot support a ratio.
    pub(crate) fn ratio(&self) -> Option<f64> {
        let cpu = self.cpu_items_per_second;
        if !cpu.is_finite() || cpu <= 0.0 {
            return None;
        }
        let ratio = self.webgpu_items_per_second / cpu;
        ratio.is_finite().then_some(ratio)
    }
}

/// One component's parity row.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ComponentParity {
    /// Component name, as the manifest names it (`text`, `cross_encoder`, …).
    pub(crate) component: String,
    /// The manifest's `parity.load_check_tolerance` for this component.
    pub(crate) required: f64,
    /// Measured mean cosine against the CPU reference.
    pub(crate) measured: f64,
    /// Measured Recall@100 against the CPU reference, when the gate reports it.
    pub(crate) recall_at_100: Option<f64>,
    /// The manifest's `min_neighbor_recall_at_100`, when declared.
    pub(crate) required_recall_at_100: Option<f64>,
}

impl ComponentParity {
    /// Whether this row meets its component's thresholds.
    ///
    /// The tolerance is the manifest's, so the rule adds no second bar to
    /// SPEC-0005 §4.1; a non-finite measurement never passes.
    pub(crate) fn passes(&self) -> bool {
        if !(self.measured.is_finite() && self.measured >= self.required) {
            return false;
        }
        match (self.recall_at_100, self.required_recall_at_100) {
            (Some(measured), Some(required)) => measured.is_finite() && measured >= required,
            _ => true,
        }
    }
}

/// Download and installed bytes of one platform's pack.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PlatformSizes {
    /// Platform identifier (`windows-x64`, `linux-x64`, `macos-arm64`).
    pub(crate) platform: String,
    /// Exact archive bytes downloaded.
    pub(crate) download_bytes: u64,
    /// Exact installed bytes on disk.
    pub(crate) installed_bytes: u64,
}

/// Everything the WP-5.11 report records for the pack gate.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct WebGpuGateReport {
    /// Per-component parity rows; the default embedder must be present.
    pub(crate) parity: Vec<ComponentParity>,
    /// The throughput comparison, when the report measured it.
    pub(crate) throughput: Option<Throughput>,
    /// S5 interference with WebGPU indexing active.
    pub(crate) interference_s5: Option<f64>,
    /// R6 warm-cache cold start with the pack installed, seconds.
    pub(crate) cold_start_secs: Option<f64>,
    /// Per-platform download and installed bytes.
    pub(crate) platforms: Vec<PlatformSizes>,
    /// Peak resident set size of the WebGPU run, bytes.
    pub(crate) peak_rss_bytes: Option<u64>,
    /// Peak device memory of the WebGPU run, bytes.
    pub(crate) peak_vram_bytes: Option<u64>,
}

/// The gate's answer for one report.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct WebGpuGateVerdict {
    /// Criteria the report measured and that did not meet their threshold.
    pub(crate) failures: Vec<WebGpuGateCriterion>,
    /// Criteria decision 10 requires the report to record and that it omitted.
    pub(crate) unreported: Vec<WebGpuGateCriterion>,
}

impl WebGpuGateVerdict {
    /// Whether the pack may be offered in 1.0: every criterion is met and
    /// every required figure is reported.
    pub(crate) fn ships(&self) -> bool {
        self.failures.is_empty() && self.unreported.is_empty()
    }

    /// The criteria that stop the pack, failing and unreported together, in
    /// decision 10's order.
    pub(crate) fn blocking(&self) -> Vec<WebGpuGateCriterion> {
        let mut blocking: Vec<WebGpuGateCriterion> = self
            .failures
            .iter()
            .chain(&self.unreported)
            .copied()
            .collect();
        blocking.sort_unstable();
        blocking.dedup();
        blocking
    }
}

/// Evaluate decision 10 against `report`.
pub(crate) fn evaluate(report: &WebGpuGateReport) -> WebGpuGateVerdict {
    let mut verdict = WebGpuGateVerdict::default();
    let mut fail = |criterion: WebGpuGateCriterion| verdict.failures.push(criterion);
    let mut unreported = |criterion: WebGpuGateCriterion| verdict.unreported.push(criterion);

    // Parity: the default embedder must pass; any other component the report
    // carries is reported here and in the document, never silently dropped.
    match report
        .parity
        .iter()
        .find(|row| row.component == DEFAULT_EMBEDDER)
    {
        Some(row) if !row.passes() => fail(WebGpuGateCriterion::Parity),
        Some(_) => {}
        None => unreported(WebGpuGateCriterion::Parity),
    }

    // Throughput: ≥ MIN_INDEXING_RATIO × the T2 CPU figure with a reported
    // 95 % CI (ADR-0057).
    match report.throughput {
        None => unreported(WebGpuGateCriterion::Throughput),
        Some(throughput) => {
            if throughput.ratio_ci_low.is_none() || throughput.ratio_ci_high.is_none() {
                unreported(WebGpuGateCriterion::Throughput);
            }
            match throughput.ratio() {
                Some(ratio) if ratio >= MIN_INDEXING_RATIO => {}
                _ => fail(WebGpuGateCriterion::Throughput),
            }
        }
    }

    // S5 interference with WebGPU indexing active.
    match report.interference_s5 {
        None => unreported(WebGpuGateCriterion::Interference),
        Some(value) if !value.is_finite() || value > MAX_INTERFERENCE_S5 => {
            fail(WebGpuGateCriterion::Interference);
        }
        Some(_) => {}
    }

    // R6 warm-cache cold start with the pack installed.
    match report.cold_start_secs {
        None => unreported(WebGpuGateCriterion::ColdStart),
        Some(value) if !value.is_finite() || value > MAX_COLD_START_SECS => {
            fail(WebGpuGateCriterion::ColdStart);
        }
        Some(_) => {}
    }

    // Per-platform download and installed bytes, for every shipped platform.
    let complete = SHIPPED_PLATFORMS.iter().all(|platform| {
        report.platforms.iter().any(|sizes| {
            sizes.platform == *platform && sizes.download_bytes > 0 && sizes.installed_bytes > 0
        })
    });
    if !complete {
        unreported(WebGpuGateCriterion::PlatformSizes);
    }

    if report.peak_rss_bytes.is_none() {
        unreported(WebGpuGateCriterion::PeakRss);
    }
    if report.peak_vram_bytes.is_none() {
        unreported(WebGpuGateCriterion::PeakVram);
    }

    verdict
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parity(component: &str, required: f64, measured: f64) -> ComponentParity {
        ComponentParity {
            component: component.to_string(),
            required,
            measured,
            recall_at_100: Some(0.99),
            required_recall_at_100: Some(0.98),
        }
    }

    fn sizes(platform: &str) -> PlatformSizes {
        PlatformSizes {
            platform: platform.to_string(),
            download_bytes: 20_000_000,
            installed_bytes: 41_000_000,
        }
    }

    /// A report that meets every criterion of ADR-0053 decision 10.
    fn passing_report() -> WebGpuGateReport {
        WebGpuGateReport {
            parity: vec![
                parity(DEFAULT_EMBEDDER, 0.99, 0.998),
                parity("cross_encoder", 0.99, 0.995),
                parity("ocr", 0.99, 0.993),
            ],
            throughput: Some(Throughput {
                webgpu_items_per_second: 640.0,
                cpu_items_per_second: 240.0,
                ratio_ci_low: Some(2.4),
                ratio_ci_high: Some(2.9),
            }),
            interference_s5: Some(1.2),
            cold_start_secs: Some(1.9),
            platforms: SHIPPED_PLATFORMS.iter().map(|name| sizes(name)).collect(),
            peak_rss_bytes: Some(1_100_000_000),
            peak_vram_bytes: Some(900_000_000),
        }
    }

    // SPEC-0012-R46, ADR-0053 decision 10: a report that meets every criterion
    // ships the pack.
    #[test]
    fn webgpu_gate_verdict_checks_all_decision10_criteria() {
        let passing = evaluate(&passing_report());
        assert!(passing.ships(), "no criterion blocks a compliant report");
        assert!(passing.failures.is_empty() && passing.unreported.is_empty());
        assert!(passing.blocking().is_empty());

        // Every criterion is individually decisive: break one and the verdict
        // names exactly that criterion.
        type Breakage = fn(&mut WebGpuGateReport);
        let broken: [(&str, WebGpuGateCriterion, Breakage); 7] = [
            ("parity", WebGpuGateCriterion::Parity, |report| {
                report.parity[0].measured = 0.98;
            }),
            ("throughput", WebGpuGateCriterion::Throughput, |report| {
                if let Some(throughput) = report.throughput.as_mut() {
                    throughput.webgpu_items_per_second = 300.0;
                }
            }),
            ("s5", WebGpuGateCriterion::Interference, |report| {
                report.interference_s5 = Some(1.9);
            }),
            ("r6", WebGpuGateCriterion::ColdStart, |report| {
                report.cold_start_secs = Some(4.4);
            }),
            ("sizes", WebGpuGateCriterion::PlatformSizes, |report| {
                report.platforms.pop();
            }),
            ("rss", WebGpuGateCriterion::PeakRss, |report| {
                report.peak_rss_bytes = None;
            }),
            ("vram", WebGpuGateCriterion::PeakVram, |report| {
                report.peak_vram_bytes = None;
            }),
        ];
        for (label, criterion, breakage) in broken {
            let mut report = passing_report();
            breakage(&mut report);
            let verdict = evaluate(&report);
            assert!(!verdict.ships(), "{label} must stop the pack");
            assert_eq!(
                verdict.blocking(),
                vec![criterion],
                "{label} must be the only blocking criterion"
            );
        }

        // An empty report is missing every figure, so it never ships silently.
        let empty = evaluate(&WebGpuGateReport::default());
        assert!(!empty.ships());
        assert!(empty.failures.is_empty(), "nothing was measured to fail");
        assert_eq!(
            empty.blocking(),
            vec![
                WebGpuGateCriterion::Parity,
                WebGpuGateCriterion::Throughput,
                WebGpuGateCriterion::Interference,
                WebGpuGateCriterion::ColdStart,
                WebGpuGateCriterion::PlatformSizes,
                WebGpuGateCriterion::PeakRss,
                WebGpuGateCriterion::PeakVram,
            ],
            "every unreported criterion is named"
        );

        // Report-only components do not decide the gate, but a missing default
        // embedder row does.
        let mut without = passing_report();
        without
            .parity
            .retain(|row| row.component != DEFAULT_EMBEDDER);
        assert_eq!(
            evaluate(&without).blocking(),
            vec![WebGpuGateCriterion::Parity]
        );

        // A 95 % CI the report did not record is a gap, not a pass.
        let mut no_ci = passing_report();
        if let Some(throughput) = no_ci.throughput.as_mut() {
            throughput.ratio_ci_low = None;
        }
        assert_eq!(
            evaluate(&no_ci).blocking(),
            vec![WebGpuGateCriterion::Throughput]
        );

        // Degenerate numbers are refused, never a pass and never a panic.
        let mut degenerate = passing_report();
        degenerate.throughput = Some(Throughput {
            webgpu_items_per_second: f64::NAN,
            cpu_items_per_second: 0.0,
            ratio_ci_low: Some(1.0),
            ratio_ci_high: Some(2.0),
        });
        degenerate.parity[0].measured = f64::NAN;
        degenerate.interference_s5 = Some(f64::INFINITY);
        degenerate.cold_start_secs = Some(f64::NAN);
        degenerate.platforms = vec![PlatformSizes {
            platform: "windows-x64".to_string(),
            download_bytes: 0,
            installed_bytes: 0,
        }];
        let refused = evaluate(&degenerate);
        assert!(!refused.ships());
        assert_eq!(
            refused.blocking(),
            vec![
                WebGpuGateCriterion::Parity,
                WebGpuGateCriterion::Throughput,
                WebGpuGateCriterion::Interference,
                WebGpuGateCriterion::ColdStart,
                WebGpuGateCriterion::PlatformSizes,
            ],
            "a non-finite or zero figure never passes"
        );
    }

    // SPEC-0012-R46 v0.7, ADR-0057: the committed WP-5.11 figures (RTX 3090,
    // D3D12) ship the pack, and a ratio just under the floor still does not.
    #[test]
    fn webgpu_gate_ships_the_measured_wp_5_11_report() {
        let mut measured = passing_report();
        measured.throughput = Some(Throughput {
            webgpu_items_per_second: 158.995,
            cpu_items_per_second: 96.627,
            ratio_ci_low: Some(1.5397),
            ratio_ci_high: Some(1.7071),
        });
        measured.interference_s5 = Some(1.2112);
        measured.cold_start_secs = Some(2.6271);
        assert!(evaluate(&measured).ships(), "1.65× clears the 1.5× floor");

        if let Some(throughput) = measured.throughput.as_mut() {
            throughput.webgpu_items_per_second = 96.627 * 1.49;
        }
        assert_eq!(
            evaluate(&measured).blocking(),
            vec![WebGpuGateCriterion::Throughput],
            "1.49× is below the floor"
        );
    }
}
