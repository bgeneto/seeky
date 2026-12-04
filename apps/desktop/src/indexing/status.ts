// Indexing view models (SPEC-0014 §4.9, R31-R36). Pure TypeScript: no Tauri
// import, no clock, no storage, and no formatting. Every value is the engine's
// own; the module maps enum strings to localized keys and never estimates,
// aggregates, or rounds a coverage or health value.
import type {
  ChannelCoverage,
  GovernorMode,
  GovernorStatus,
  IndexStatus,
  JobErrorKind,
  Lane,
  LaneStatus,
  PowerSource,
  ReconcileState,
} from "../api/types.ts";
import type { MessageKey } from "../i18n/messages.ts";
import { progressPhaseKey } from "../i18n/operations.ts";
import { partialReasonKey } from "../search/partial.ts";
import type { IndexHealth, IndexProgress } from "../types.ts";

const MODE_KEYS: Record<GovernorMode | "unknown", MessageKey> = {
  default: "folders.governor.mode.default",
  full_speed: "folders.governor.mode.fullSpeed",
  paused: "folders.governor.mode.paused",
  unknown: "folders.governor.mode.unknown",
};

const LANE_KEYS: Record<Lane | "unknown", MessageKey> = {
  fast: "folders.lane.fast",
  semantic: "folders.lane.semantic",
  visual: "folders.lane.visual",
  unknown: "folders.lane.unknown",
};

const PAUSE_KEYS: Record<string, MessageKey> = {
  user_paused: "folders.pause.userPaused",
  battery_policy: "folders.pause.batteryPolicy",
  memory_pressure: "folders.pause.memoryPressure",
  disk_full: "folders.pause.diskFull",
  writes_paused: "folders.pause.writesPaused",
  model_unavailable: "folders.pause.modelUnavailable",
  provider_unavailable: "folders.pause.providerUnavailable",
  generation_not_ready: "folders.pause.generationNotReady",
};

/** Normalizes one governor mode string; anything else is unknown. */
export function governorMode(
  value: string | null | undefined,
): GovernorMode | "unknown" {
  return value === "default" || value === "full_speed" || value === "paused"
    ? value
    : "unknown";
}

function isLane(value: string): value is Lane {
  return value === "fast" || value === "semantic" || value === "visual";
}

/**
 * Truncates a coverage ratio to one decimal of a percent for display.
 *
 * Truncation, never rounding: a value below `1.0` can never read as 100 %
 * (SPEC-0014-R32, "never round a coverage value in the user's favour").
 */
export function displayRatio(ratio: number): number {
  if (!Number.isFinite(ratio) || ratio <= 0) return 0;
  if (ratio >= 1) return 1;
  return Math.floor(ratio * 1000) / 1000;
}

export type CoverageState =
  "unknown" | "not_ready" | "not_indexed" | "partial" | "complete";

export type CoverageView = {
  state: CoverageState;
  stateKey: MessageKey;
  generationId: number | null;
  /** Exact engine count, or null when the shell reported no coverage. */
  embedded: number | null;
  /** Exact engine count, or null when the shell reported no coverage. */
  total: number | null;
  /** The engine's `coverage` value, verbatim (never `embedded / total`). */
  ratio: number | null;
  /** `ratio` truncated for display; null when no ratio was reported. */
  displayRatio: number | null;
  /** Whole percent for the bar width; truncated, never rounded up. */
  barPercent: number | null;
};

const COVERAGE_KEYS: Record<CoverageState, MessageKey> = {
  unknown: "folders.coverage.notReported",
  not_ready: "folders.coverage.notReady",
  not_indexed: "folders.coverage.notIndexed",
  partial: "folders.coverage.partial",
  complete: "folders.coverage.complete",
};

/**
 * The per-root coverage state (SPEC-0014-R32, SPEC-0013-R19).
 *
 * A missing generation is the "semantic not ready" state; an empty root is
 * complete, unless the shell says it holds no indexed document, which is the
 * "not indexed yet" state (F3, SPEC-0014-R32 v0.13): the engine's `1.0` for a
 * root with no passages never reads as "fully embedded 100 %" for a folder
 * nothing was indexed from. Nothing here is an error state.
 */
export function coverageView(
  coverage:
    | {
        generation_id?: number | null;
        passages_total?: number;
        passages_embedded?: number;
        coverage?: number;
      }
    | null
    | undefined,
  /** The root's indexed document count, when the caller knows it. */
  documents?: number,
): CoverageView {
  if (!coverage) {
    return {
      state: "unknown",
      stateKey: COVERAGE_KEYS.unknown,
      generationId: null,
      embedded: null,
      total: null,
      ratio: null,
      displayRatio: null,
      barPercent: null,
    };
  }
  const generationId =
    typeof coverage.generation_id === "number" ? coverage.generation_id : null;
  const total =
    typeof coverage.passages_total === "number" ? coverage.passages_total : 0;
  const embedded =
    typeof coverage.passages_embedded === "number"
      ? coverage.passages_embedded
      : 0;
  const ratio =
    typeof coverage.coverage === "number" && Number.isFinite(coverage.coverage)
      ? coverage.coverage
      : null;

  let state: CoverageState;
  if (generationId === null) {
    state = "not_ready";
  } else if (total === 0 && documents === 0) {
    state = "not_indexed";
  } else if (total === 0) {
    state = "complete";
  } else if (ratio !== null && ratio >= 1) {
    state = "complete";
  } else {
    state = "partial";
  }

  // Without a generation there is nothing to measure: the row shows the
  // localized state and its explanation, never `0 %`, an empty bar, or `0 of 0`
  // counts (SPEC-0014-R32, §5.9; F2 of the 2026-12-01 validation).
  // Nothing indexed is likewise nothing to measure: no `100 %`, no full bar.
  const measurable =
    state !== "not_ready" && state !== "not_indexed" && ratio !== null;
  return {
    state,
    stateKey: COVERAGE_KEYS[state],
    generationId,
    embedded,
    total,
    ratio,
    displayRatio: measurable ? displayRatio(ratio) : null,
    barPercent: measurable ? Math.floor(displayRatio(ratio) * 100) : null,
  };
}

export type LaneView = {
  lane: Lane | "unknown";
  labelKey: MessageKey;
  pending: number;
  inFlight: number;
  failed: number;
  throughputPerSecond: number;
  /**
   * The engine's `eta_s`, verbatim: whole seconds, or null when the engine
   * offers no estimate. It is never derived from `pending` and the rate here
   * (SPEC-0014-R35, SPEC-0007-R44).
   */
  etaSeconds: number | null;
  /** The typed reason token, kept as data and never rendered as copy. */
  paused: string | null;
  pausedKey: MessageKey | null;
};

function laneView(lane: LaneStatus): LaneView {
  const name = typeof lane.lane === "string" ? lane.lane : "";
  const paused = typeof lane.paused === "string" ? lane.paused : null;
  return {
    lane: isLane(name) ? name : "unknown",
    labelKey: isLane(name) ? LANE_KEYS[name] : LANE_KEYS.unknown,
    pending: lane.pending ?? 0,
    inFlight: lane.in_flight ?? 0,
    failed: lane.failed ?? 0,
    throughputPerSecond: lane.throughput_per_s ?? 0,
    etaSeconds:
      typeof lane.eta_s === "number" &&
      Number.isFinite(lane.eta_s) &&
      lane.eta_s > 0
        ? lane.eta_s
        : null,
    paused,
    pausedKey:
      paused === null
        ? null
        : Object.hasOwn(PAUSE_KEYS, paused)
          ? PAUSE_KEYS[paused]
          : "folders.pause.unknown",
  };
}

export type ReconcileView = {
  state: "unknown" | "idle" | "walking" | "journal_replay" | "failed";
  key: MessageKey;
  /** Directories and files seen so far, when the engine reports a walk. */
  scanned: number | null;
};

const RECONCILE_KEYS: Record<ReconcileView["state"], MessageKey> = {
  unknown: "folders.reconcile.unknown",
  idle: "folders.reconcile.idle",
  walking: "folders.reconcile.walking",
  journal_replay: "folders.reconcile.journalReplay",
  failed: "folders.reconcile.failed",
};

function reconcileView(
  state: ReconcileState | null | undefined,
): ReconcileView {
  if (state === "idle") {
    return { state: "idle", key: RECONCILE_KEYS.idle, scanned: null };
  }
  if (state !== null && typeof state === "object") {
    if ("walking" in state && state.walking !== null) {
      return {
        state: "walking",
        key: RECONCILE_KEYS.walking,
        scanned:
          typeof state.walking.scanned === "number"
            ? state.walking.scanned
            : null,
      };
    }
    if ("journal_replay" in state) {
      return {
        state: "journal_replay",
        key: RECONCILE_KEYS.journal_replay,
        scanned: null,
      };
    }
    if ("failed" in state) {
      return { state: "failed", key: RECONCILE_KEYS.failed, scanned: null };
    }
  }
  return { state: "unknown", key: RECONCILE_KEYS.unknown, scanned: null };
}

function powerSource(
  value: string | null | undefined,
): PowerSource | "unknown" {
  return value === "ac" || value === "battery" || value === "unknown"
    ? value
    : "unknown";
}

export type GovernorView = {
  mode: GovernorMode | "unknown";
  modeKey: MessageKey;
  /** Typed engine reason token; data, never copy. */
  reason: string | null;
  power: PowerSource | "unknown";
  onBattery: boolean;
  fullSpeedActive: boolean;
  canPause: boolean;
  canResume: boolean;
  /** The Full speed toggle is offered except while paused. */
  fullSpeedOffered: boolean;
  lanes: LaneView[];
  reconcile: ReconcileView;
  batteryNoteKey: MessageKey | null;
};

/**
 * The governor and lane view (SPEC-0014-R35).
 *
 * `governor` overrides the status snapshot only where the engine has reported a
 * newer value (a `set_index_mode` reply or a `ModeChanged`): the lanes and the
 * reconcile state always come from `get_index_status`. Full speed is active only
 * for the engine's own `full_speed` value, and the mode is never stored here.
 */
export function governorView(
  status: IndexStatus | null | undefined,
  governor?: GovernorStatus | null,
): GovernorView {
  const live = governor ?? status?.governor ?? null;
  const mode = governorMode(live?.mode);
  const power = powerSource(live?.power);
  const onBattery = power === "battery";
  const lanes = Array.isArray(status?.lanes)
    ? status.lanes.map((lane) => laneView(lane))
    : [];
  const fullSpeedActive = mode === "full_speed";
  return {
    mode,
    modeKey: MODE_KEYS[mode],
    reason: typeof live?.reason === "string" ? live.reason : null,
    power,
    onBattery,
    fullSpeedActive,
    canPause: mode !== "paused" && mode !== "unknown",
    canResume: mode === "paused",
    fullSpeedOffered: mode !== "paused" && mode !== "unknown",
    lanes,
    reconcile: reconcileView(status?.reconcile),
    batteryNoteKey: onBattery
      ? fullSpeedActive
        ? "folders.governor.note.fullSpeedBattery"
        : "folders.governor.note.battery"
      : null,
  };
}

export type HealthPartialReason = {
  /** The engine's typed reason label. */
  reason: string;
  /** The localized reason. */
  labelKey: MessageKey;
  /** Files that stopped for this reason. */
  files: number;
};

export type HealthSkippedReason = {
  /** The engine's typed job result. */
  reason: JobErrorKind;
  /** The localized reason. */
  labelKey: MessageKey;
  /** Files with no indexable content for this reason. */
  files: number;
};

const SKIPPED_REASON_KEYS: Record<JobErrorKind, MessageKey> = {
  encrypted: "folders.health.skipReason.encrypted",
  unsupported: "folders.health.skipReason.unsupported",
  binary: "folders.health.skipReason.binary",
  too_large: "folders.health.skipReason.tooLarge",
  empty: "folders.health.skipReason.empty",
  image_only: "folders.health.skipReason.imageOnly",
  corrupt: "folders.health.skipReason.corrupt",
  timeout: "folders.health.skipReason.timeout",
  memory_limit: "folders.health.skipReason.memoryLimit",
  panic: "folders.health.skipReason.panic",
  permission_denied: "folders.health.skipReason.permissionDenied",
  vanished: "folders.health.skipReason.vanished",
  io: "folders.health.skipReason.io",
  busy: "folders.health.skipReason.busy",
  model_unavailable: "folders.health.skipReason.modelUnavailable",
  store: "folders.health.skipReason.store",
  inference: "folders.health.skipReason.inference",
};

/** The job result's localized key; an unknown label stays generic. */
export function skippedReasonKey(reason: string): MessageKey {
  return Object.hasOwn(SKIPPED_REASON_KEYS, reason)
    ? SKIPPED_REASON_KEYS[reason as JobErrorKind]
    : "folders.health.skipReason.unknown";
}

export type HealthView = {
  state: "no_activity" | "indexing" | "idle";
  stateKey: MessageKey;
  indexing: boolean;
  watching: boolean;
  watchedRoots: number;
  pending: number;
  skipped: number;
  errors: number;
  /** Number of issues the engine recorded; the strings stay in the engine. */
  extractionIssues: number;
  /** Files with an incomplete extraction or OCR range. */
  partialFiles: number;
  /** Per-reason breakdown of `partialFiles` (ADR-0058 decision 9). */
  partialReasons: HealthPartialReason[];
  /** Files with no indexable content (SPEC-0008-R26, R29). */
  filesSkipped: number;
  /** Per-reason breakdown of `filesSkipped`. */
  skippedReasons: HealthSkippedReason[];
  lastIndexedAt: number | null;
  hasRecordedError: boolean;
};

/**
 * The health counts (SPEC-0014-R36, v1 R8; ADR-0058 decision 9).
 *
 * No `last_message`, `last_error`, `details[]`, or `current_file` value crosses
 * into the view: only counts, booleans, the timestamp, and localized keys. The
 * coverage projection supplies the active text channel's partial and skipped
 * per-reason counts; a missing or older projection is simply no reason line.
 */
export function healthView(
  health: IndexHealth | null | undefined,
  coverage?: readonly ChannelCoverage[] | null,
): HealthView {
  const extraction =
    coverage?.find((entry) => entry.active && entry.channel === "text") ??
    coverage?.find((entry) => entry.active) ??
    null;
  const partialReasons = (extraction?.truncated_reasons ?? [])
    .filter(
      (entry) =>
        entry !== null &&
        typeof entry.reason === "string" &&
        Number.isInteger(entry.files) &&
        entry.files > 0,
    )
    .map((entry) => ({
      reason: entry.reason,
      labelKey: partialReasonKey(entry.reason),
      files: entry.files,
    }));
  const partialFiles =
    typeof extraction?.files_truncated === "number"
      ? extraction.files_truncated
      : 0;
  const skippedReasons = (extraction?.skipped_reasons ?? [])
    .filter(
      (entry) =>
        entry !== null &&
        typeof entry.reason === "string" &&
        Number.isInteger(entry.files) &&
        entry.files > 0,
    )
    .map((entry) => ({
      reason: entry.reason,
      labelKey: skippedReasonKey(entry.reason),
      files: entry.files,
    }));
  const filesSkipped =
    typeof extraction?.files_skipped === "number"
      ? extraction.files_skipped
      : skippedReasons.reduce((sum, entry) => sum + entry.files, 0);
  if (!health) {
    return {
      state: "no_activity",
      stateKey: "folders.health.noActivity",
      indexing: false,
      watching: false,
      watchedRoots: 0,
      pending: 0,
      skipped: 0,
      errors: 0,
      extractionIssues: 0,
      partialFiles,
      partialReasons,
      filesSkipped,
      skippedReasons,
      lastIndexedAt: null,
      hasRecordedError: false,
    };
  }
  const lastIndexedAt =
    typeof health.last_indexed_at === "number" ? health.last_indexed_at : null;
  const state = health.indexing
    ? "indexing"
    : lastIndexedAt === null
      ? "no_activity"
      : "idle";
  return {
    state,
    stateKey:
      state === "indexing"
        ? "common.state.indexing"
        : state === "idle"
          ? "folders.health.state.idle"
          : "folders.health.noActivity",
    indexing: health.indexing,
    watching: health.watching,
    watchedRoots: health.watched_roots,
    pending: health.pending,
    skipped: health.skipped,
    errors: health.errors,
    extractionIssues: Array.isArray(health.details) ? health.details.length : 0,
    partialFiles,
    partialReasons,
    filesSkipped,
    skippedReasons,
    lastIndexedAt,
    hasRecordedError: typeof health.last_error === "string",
  };
}

export type ProgressView = {
  phaseKey: MessageKey;
  current: number;
  total: number;
  /** Whole percent of the current phase, or null when the total is unknown. */
  percent: number | null;
};

/**
 * The progress bar's view (SPEC-0014-R36, v1 R8).
 *
 * Only the localized phase and the counts: an `IndexProgress.message` is engine
 * text and never becomes copy.
 */
export function progressView(
  progress: IndexProgress | null | undefined,
): ProgressView | null {
  if (!progress) return null;
  const total = typeof progress.total === "number" ? progress.total : 0;
  const current = typeof progress.current === "number" ? progress.current : 0;
  return {
    phaseKey: progressPhaseKey(progress.phase),
    current,
    total,
    percent:
      total > 0
        ? Math.min(100, Math.max(0, Math.floor((current / total) * 100)))
        : null,
  };
}

// Kept at the top of the module: an unknown phase string never reaches copy.
/** Whether a reindex for `scope` is still in flight (SPEC-0014-R35). */
export function isReindexPending(
  pendingScope: string | null,
  scope: string,
): boolean {
  return pendingScope !== null && pendingScope === scope;
}
