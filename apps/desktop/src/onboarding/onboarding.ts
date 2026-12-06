// The first-run welcome tour (SPEC-0014; ADR-0018). Pure TypeScript: the tour's
// steps, the one remembered flag, the single download figure the tour and the
// Folders card show, and the hardware calibration step (ADR-0073). Nothing here
// gates the app: the tour can be closed or skipped at any step, and keyword
// search works while the download runs (ADR-0018, P1).
import type {
  ProviderBenchmarkReport,
  ProviderDiagnostics,
} from "../api/types.ts";
import type { MessageKey } from "../i18n/messages.ts";
import type { FirstRunPlanView } from "../provisioning/first-run.ts";
import {
  downloadProgress,
  type ProvisionView,
} from "../provisioning/status.ts";
import {
  benchmarkGpuLabel,
  benchmarkRoutingLines,
  type BenchmarkRoutingLine,
} from "../settings/providers.ts";

/** The local preference that records a finished or skipped tour. */
export const ONBOARDING_KEY = "seeky.onboarding.v1";

export type OnboardingStep =
  "welcome" | "search" | "download" | "calibrate" | "folder";

/** Every step of the tour, in order (ADR-0073 adds `calibrate`). */
export const ONBOARDING_STEPS: readonly OnboardingStep[] = [
  "welcome",
  "search",
  "download",
  "calibrate",
  "folder",
];

/**
 * The steps of this host's tour: `calibrate` only when the machine can
 * calibrate. On a CPU-only host, without the WebGPU pack, or with an existing
 * measurement the step is omitted, never disabled (ADR-0073, plan S6.3).
 */
export function onboardingSteps(calibrate: boolean): OnboardingStep[] {
  return calibrate
    ? [...ONBOARDING_STEPS]
    : ONBOARDING_STEPS.filter((step) => step !== "calibrate");
}

/** One search tip: a localized example query and what it does. */
export type SearchTip = { example: MessageKey; description: MessageKey };

export const SEARCH_TIPS: readonly SearchTip[] = [
  {
    example: "search.tour.tips.plain.example",
    description: "search.tour.tips.plain.description",
  },
  {
    example: "search.tour.tips.phrase.example",
    description: "search.tour.tips.phrase.description",
  },
  {
    example: "search.tour.tips.boolean.example",
    description: "search.tour.tips.boolean.description",
  },
  {
    example: "search.tour.tips.ext.example",
    description: "search.tour.tips.ext.description",
  },
  {
    example: "search.tour.tips.folder.example",
    description: "search.tour.tips.folder.description",
  },
  {
    example: "search.tour.tips.date.example",
    description: "search.tour.tips.date.description",
  },
];

/** Whether the tour opens by itself: only until it is finished or skipped. */
export function onboardingDue(stored: string | null): boolean {
  return stored !== "done";
}

/**
 * The one download figure: every asset of the first-run set summed into a
 * single received/total pair, so the user sees one bar instead of a row per
 * file.
 *
 * The preview uses the first-run plan. Once downloading, the engine's
 * operation budget is authoritative.
 */
export type DownloadView = {
  /** Nothing is missing: semantic search can run. */
  ready: boolean;
  /** A download is running. */
  busy: boolean;
  received: number;
  total: number;
  /** Bytes for core search assets (total minus WebGPU pack bytes). */
  coreBytes: number;
  /** Bytes for the WebGPU execution-provider pack when planned, or null. */
  webgpuBytes: number | null;
  /** Whole percent, or null before any byte is known. */
  percent: number | null;
  /** A localized failure message, or null. */
  errorKey: MessageKey | null;
};

export function downloadView(input: {
  plan: FirstRunPlanView | null;
  busy: boolean;
  errorKey: MessageKey | null;
  provisioning: ProvisionView;
}): DownloadView {
  const { plan, busy, provisioning } = input;
  const progress = downloadProgress(provisioning, plan?.downloadBytes);
  const total = busy ? progress.total : (plan?.downloadBytes ?? 0);
  const webgpuSum = (plan?.rows ?? [])
    .filter(
      (row) =>
        !row.installed &&
        row.classKey === "provisioning.firstRun.class.executionProvider",
    )
    .reduce((sum, row) => sum + row.bytes, 0);
  const webgpuBytes = webgpuSum > 0 ? webgpuSum : null;
  const coreBytes = Math.max(0, total - (webgpuBytes ?? 0));
  return {
    ready: plan !== null && plan.complete && !busy,
    busy,
    ...progress,
    total,
    coreBytes,
    webgpuBytes,
    percent:
      busy &&
      (provisioning.total !== undefined || provisioning.assets.length > 0)
        ? progress.percent
        : null,
    errorKey: input.errorKey ?? provisioning.failure?.key ?? null,
  };
}

// ------------------------------------------------------- hardware calibration

/** What the tour can know about this host before it offers `calibrate`. */
export type CalibrateHost = {
  /** `get_status.available_backends`; `webgpu` means a supported GPU exists. */
  availableBackends: readonly string[] | null | undefined;
  /** The capabilities projection names the WebGPU pack as installed. */
  webgpuInstalled: boolean;
  /** A measurement for this machine already exists (`webgpuMeasured`). */
  measured: boolean;
};

/**
 * Whether this host gets the calibrate step: a supported GPU the engine offers
 * WebGPU for, the pack installed and valid, and nothing measured yet
 * (ADR-0073). Everything else keeps the four-step tour (P1: never required).
 */
export function calibrateOffered(host: CalibrateHost): boolean {
  return (
    (host.availableBackends ?? []).includes("webgpu") &&
    host.webgpuInstalled &&
    !host.measured
  );
}

/**
 * Whether the engine already holds a hardware measurement for this machine.
 *
 * The engine emits a `ProviderMeasured` event for every measurement it takes,
 * and a speed check this session produced a report, so either means `Auto` has
 * real hardware data and the tour's check would only repeat it. Neither payload
 * carries the device fingerprint the engine keys its table with, so this reads
 * "a measurement exists", not "a measurement for today's driver and ORT
 * exists"; the engine's own table stays authoritative.
 */
export function webgpuMeasured(
  diagnostics: ProviderDiagnostics | null,
  report: ProviderBenchmarkReport | null,
): boolean {
  if (report !== null) return true;
  return (diagnostics?.events ?? []).some(
    (event) =>
      "provider_measured" in event &&
      event.provider_measured.measurement.provider.kind === "webgpu",
  );
}

/**
 * What the calibrate step shows. `blocked` is the download the check waits on,
 * `starting` the frame between the automatic start and the engine's first
 * report; neither is a failure, and the tour moves on from both.
 */
export type CalibratePhase =
  "blocked" | "starting" | "running" | "done" | "failed";

export type CalibrateView = {
  /**
   * Start the check now: once, on entering, and only when the assets are
   * there and no measurement exists yet (D3: automatic, but never a second
   * run, and never a retry behind the user's back).
   */
  start: boolean;
  phase: CalibratePhase;
  /** The engine's per-role summary, from the shared speed-test projection. */
  lines: BenchmarkRoutingLine[];
  /** The GPU the engine tested, or `null`. */
  gpu: string | null;
};

/**
 * The calibrate step as render state. The per-role summary is the same pure
 * projection the Settings speed test uses (SPEC-0014-R103), so a tie reads
 * "about the same" exactly as it does there; a failed check shows the CPU
 * fallback and never blocks the tour (ADR-0018).
 */
export function calibrateView(input: {
  step: OnboardingStep;
  downloadReady: boolean;
  /** The mounted tour already started the check. */
  started: boolean;
  running: boolean;
  report: ProviderBenchmarkReport | null;
  error: MessageKey | null;
}): CalibrateView {
  const phase: CalibratePhase =
    input.report !== null
      ? "done"
      : input.error !== null
        ? "failed"
        : input.running
          ? "running"
          : input.downloadReady
            ? "starting"
            : "blocked";
  return {
    start:
      input.step === "calibrate" &&
      input.downloadReady &&
      !input.started &&
      !input.running &&
      input.report === null &&
      input.error === null,
    phase,
    lines: phase === "done" ? benchmarkRoutingLines(input.report) : [],
    gpu: phase === "done" ? benchmarkGpuLabel(input.report) : null,
  };
}
