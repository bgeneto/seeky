// Indexing view models (SPEC-0014 §4.9, R31-R36). Pure TypeScript: no Tauri
// import, no clock, no storage, and no formatting. Every value is the engine's
// own; the module maps enum strings to localized keys and never estimates,
// aggregates, or rounds a coverage or health value.
import type {
  ChannelCoverage,
  CpuStandIn,
  GovernorMode,
  GovernorStatus,
  IndexStatus,
  JobErrorKind,
  Lane,
  LaneActivity,
  LaneProcessor,
  LaneStatus,
  PowerSource,
  ReconcileState,
  RootCoverage,
} from "../api/types.ts";
import type { MessageKey, MessageValues } from "../i18n/messages.ts";
import { progressPhaseKey } from "../i18n/operations.ts";
import { basename, cleanPath } from "../lib/paths.ts";
import { partialReasonKey } from "../search/partial.ts";
import type {
  HealthIssue,
  IndexHealth,
  IndexProgress,
  Root,
} from "../types.ts";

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
  verifying: "folders.pause.verifying",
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
  "unknown" | "counting" | "not_ready" | "not_indexed" | "partial" | "complete";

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
  counting: "folders.coverage.counting",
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
 * nothing was indexed from. While the store counts its files the engine sends
 * zeros, which must read neither as empty nor as not ready. Nothing here is an
 * error state.
 */
export function coverageView(
  coverage:
    | {
        generation_id?: number | null;
        passages_total?: number;
        passages_embedded?: number;
        coverage?: number;
        counting?: boolean;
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
  if (coverage.counting === true) {
    state = "counting";
  } else if (generationId === null) {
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
    state !== "counting" &&
    state !== "not_ready" &&
    state !== "not_indexed" &&
    ratio !== null;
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

export type LaneActivityView =
  | { stage: "extracting" }
  | { stage: "embedding"; done: number; total: number }
  | { stage: "ocr"; page: number; total: number };

/** The in-flight counts an older engine omits, or a malformed row hides. */
function laneActivityView(
  activity: LaneActivity | null | undefined,
): LaneActivityView | null {
  if (!activity || typeof activity !== "object") return null;
  switch (activity.stage) {
    case "extracting":
      return { stage: "extracting" };
    case "embedding": {
      const { done, total } = activity;
      if (!Number.isInteger(done) || done < 0) return null;
      if (!Number.isInteger(total) || total <= 0) return null;
      return { stage: "embedding", done: Math.min(done, total), total };
    }
    case "ocr": {
      const { page, total_pages: total } = activity;
      if (!Number.isInteger(page) || page < 1) return null;
      if (!Number.isInteger(total) || total <= 0 || page > total) return null;
      return { stage: "ocr", page, total };
    }
    default:
      return null;
  }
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
  /** The in-flight stage, counts only (SPEC-0014-R102); null when idle. */
  activity: LaneActivityView | null;
  /** The badge of the work in flight (SPEC-0014-R149); null without one. */
  processor: LaneProcessorView | null;
};

export type LaneProcessorView = {
  kind: LaneProcessor;
  labelKey: MessageKey;
  hintKey: MessageKey;
};

/** Only the engine's two words give a badge; nothing else stands in for one. */
function laneProcessorView(
  processor: LaneStatus["processor"],
): LaneProcessorView | null {
  switch (processor) {
    case "cpu":
      return {
        kind: "cpu",
        labelKey: "folders.lane.processor.cpu",
        hintKey: "folders.lane.processor.cpuHint",
      };
    case "gpu":
      return {
        kind: "gpu",
        labelKey: "folders.lane.processor.gpu",
        hintKey: "folders.lane.processor.gpuHint",
      };
    default:
      return null;
  }
}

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
    activity: laneActivityView(lane.activity),
    processor: laneProcessorView(lane.processor),
  };
}

export type LaneActivityLine = {
  key: MessageKey;
  values: MessageValues;
};

/** The secondary line under a lane's real rate (SPEC-0014-R102). */
export function laneActivityText(activity: LaneActivityView): LaneActivityLine {
  switch (activity.stage) {
    case "ocr":
      return {
        key: "folders.lane.activityOcr",
        values: { page: activity.page, total: activity.total },
      };
    case "embedding":
      return {
        key: "folders.lane.activityEmbedding",
        values: { done: activity.done, total: activity.total },
      };
    case "extracting":
      return { key: "folders.lane.activityExtracting", values: {} };
  }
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

/**
 * One watcher issue as the health card shows it (SPEC-0014-R36 v0.30): watcher
 * copy, the folder's display name, and whether Retry applies. Never an engine
 * message, a path, or "the last indexing run".
 */
export type WatcherIssueView = {
  kind: "partial" | "unavailable" | "resource_limit" | "internal";
  /** The root to retry; null for an engine-wide issue (no Retry). */
  rootId: string | null;
  /** The folder's last path segment; null when the issue names no root. */
  folder: string | null;
  titleKey: MessageKey;
  bodyKey: MessageKey;
  /** The engine retries by itself at this time (epoch seconds), or null. */
  retryAt: number | null;
  occurrences: number;
  lastAt: number;
};

/** The indexing issue the card shows, the most severe one first. */
export type IndexIssueView = {
  kind:
    | "database_damaged"
    | "index_failed"
    | "index_completed_with_errors"
    | "store_failed"
    | "exclusions_unreadable";
  bodyKey: MessageKey;
};

export type HealthView = {
  /**
   * `degraded` is a watcher issue with no indexing issue: a neutral state,
   * never worded or styled as an index error (ADR-0092 decision 5).
   */
  state: "no_activity" | "indexing" | "idle" | "degraded";
  stateKey: MessageKey;
  indexing: boolean;
  watching: boolean;
  watchedRoots: number;
  pending: number;
  skipped: number;
  errors: number;
  /**
   * Files the active text channel indexed partially or not at all, from the
   * coverage projection (`files_truncated + files_skipped`).
   */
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
  /** An indexing-domain issue or a last-run error count. */
  hasRecordedError: boolean;
  /** The worst indexing issue, or null. */
  indexIssue: IndexIssueView | null;
  /** Watcher issues, engine-wide first, then by folder name. */
  watcherIssues: WatcherIssueView[];
  /** Every typed issue, for Settings › Diagnostics › Index. */
  issues: HealthIssueSummary[];
};

/** A typed issue with its folder's display name instead of its path. */
export type HealthIssueSummary = {
  domain: HealthIssue["domain"];
  kind: string;
  folder: string | null;
  occurrences: number;
  lastAt: number;
};

/** Every well-formed typed issue, newest first, paths reduced to names. */
export function healthIssueSummaries(
  health: IndexHealth | null | undefined,
): HealthIssueSummary[] {
  return typedIssues(health)
    .map((issue) => ({
      domain: issue.domain,
      kind: issue.kind,
      folder:
        typeof issue.root_id === "string" && issue.root_id !== ""
          ? rootName(issue.root_path)
          : null,
      occurrences: count(issue.occurrences),
      lastAt:
        typeof issue.last_at_unix_s === "number" ? issue.last_at_unix_s : 0,
    }))
    .sort((a, b) => b.lastAt - a.lastAt);
}

const WATCHER_ISSUE_KEYS: Record<
  WatcherIssueView["kind"],
  { titleKey: MessageKey; bodyKey: MessageKey }
> = {
  partial: {
    titleKey: "folders.health.watcherIssue.partial.title",
    bodyKey: "folders.health.watcherIssue.partial.body",
  },
  unavailable: {
    titleKey: "folders.health.watcherIssue.unavailable.title",
    bodyKey: "folders.health.watcherIssue.unavailable.body",
  },
  resource_limit: {
    titleKey: "folders.health.watcherIssue.limit.title",
    bodyKey: "folders.health.watcherIssue.limit.body",
  },
  internal: {
    titleKey: "folders.health.watcherIssue.unavailable.title",
    bodyKey: "folders.health.watcherIssue.internal.body",
  },
};

const INDEX_ISSUE_ORDER: readonly IndexIssueView["kind"][] = [
  "database_damaged",
  "store_failed",
  "exclusions_unreadable",
  "index_failed",
  "index_completed_with_errors",
];

const INDEX_ISSUE_KEYS: Record<IndexIssueView["kind"], MessageKey> = {
  database_damaged: "folders.health.indexIssue.databaseDamaged",
  store_failed: "folders.health.indexIssue.storeFailed",
  exclusions_unreadable: "folders.health.indexIssue.exclusionsUnreadable",
  index_failed: "folders.health.indexIssue.failed",
  index_completed_with_errors: "folders.health.indexIssue.completedWithErrors",
};

/** The well-formed typed issues of a payload; anything else is dropped. */
function typedIssues(health: IndexHealth | null | undefined): HealthIssue[] {
  const list = Array.isArray(health?.issues) ? health.issues : [];
  return list.filter(
    (issue): issue is HealthIssue =>
      issue !== null &&
      typeof issue === "object" &&
      (issue.domain === "watcher" || issue.domain === "indexing") &&
      typeof issue.kind === "string",
  );
}

/** The watcher issues the card shows (SPEC-0014-R36 v0.30). */
export function watcherIssueViews(
  health: IndexHealth | null | undefined,
): WatcherIssueView[] {
  const views: WatcherIssueView[] = [];
  for (const issue of typedIssues(health)) {
    if (issue.domain !== "watcher") continue;
    if (!Object.hasOwn(WATCHER_ISSUE_KEYS, issue.kind)) continue;
    const kind = issue.kind as WatcherIssueView["kind"];
    const rootId =
      typeof issue.root_id === "string" && issue.root_id !== ""
        ? issue.root_id
        : null;
    views.push({
      kind,
      rootId,
      folder: rootId === null ? null : rootName(issue.root_path),
      ...WATCHER_ISSUE_KEYS[kind],
      retryAt:
        typeof issue.retry_at_unix_s === "number"
          ? issue.retry_at_unix_s
          : null,
      occurrences: count(issue.occurrences),
      lastAt:
        typeof issue.last_at_unix_s === "number" ? issue.last_at_unix_s : 0,
    });
  }
  return views.sort((a, b) => {
    if ((a.rootId === null) !== (b.rootId === null)) {
      return a.rootId === null ? -1 : 1;
    }
    return (a.folder ?? "").localeCompare(b.folder ?? "");
  });
}

/** Any indexing-domain issue, a kind this build does not know included. */
function hasIndexingIssue(health: IndexHealth | null | undefined): boolean {
  return typedIssues(health).some((issue) => issue.domain === "indexing");
}

/** The most severe indexing issue, or null. */
export function indexIssueView(
  health: IndexHealth | null | undefined,
): IndexIssueView | null {
  const kinds = new Set(
    typedIssues(health)
      .filter((issue) => issue.domain === "indexing")
      .map((issue) => issue.kind),
  );
  const kind = INDEX_ISSUE_ORDER.find((candidate) => kinds.has(candidate));
  return kind === undefined ? null : { kind, bodyKey: INDEX_ISSUE_KEYS[kind] };
}

/**
 * The health counts (SPEC-0014-R36, v1 R8; ADR-0058 decision 9).
 *
 * No `last_message`, `last_error`, `details[]`, or `current_file` value crosses
 * into the view: only counts, booleans, the timestamp, and localized keys. The
 * coverage projection supplies the active text channel's partial and skipped
 * per-reason counts; a missing or older projection is simply no reason line,
 * and so is one that the store is still counting.
 */
export function healthView(
  health: IndexHealth | null | undefined,
  coverage?: readonly ChannelCoverage[] | null,
): HealthView {
  const active =
    coverage?.find((entry) => entry.active && entry.channel === "text") ??
    coverage?.find((entry) => entry.active) ??
    null;
  const extraction = active?.counting === true ? null : active;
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
  const extractionIssues = count(partialFiles) + count(filesSkipped);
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
      extractionIssues,
      partialFiles,
      partialReasons,
      filesSkipped,
      skippedReasons,
      lastIndexedAt: null,
      hasRecordedError: false,
      indexIssue: null,
      watcherIssues: [],
      issues: [],
    };
  }
  const lastIndexedAt =
    typeof health.last_indexed_at === "number" ? health.last_indexed_at : null;
  const indexIssue = indexIssueView(health);
  const watcherIssues = watcherIssueViews(health);
  const hasRecordedError = hasIndexingIssue(health) || count(health.errors) > 0;
  const state = health.indexing
    ? "indexing"
    : !hasRecordedError && watcherIssues.length > 0
      ? "degraded"
      : lastIndexedAt === null
        ? "no_activity"
        : "idle";
  return {
    state,
    stateKey:
      state === "indexing"
        ? "common.state.indexing"
        : state === "degraded"
          ? "folders.health.state.degraded"
          : state === "idle"
            ? "folders.health.state.idle"
            : "folders.health.noActivity",
    indexing: health.indexing,
    watching: health.watching,
    watchedRoots: health.watched_roots,
    pending: health.pending,
    skipped: health.skipped,
    errors: health.errors,
    extractionIssues,
    partialFiles,
    partialReasons,
    filesSkipped,
    skippedReasons,
    lastIndexedAt,
    hasRecordedError,
    indexIssue,
    watcherIssues,
    issues: healthIssueSummaries(health),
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

/**
 * The state the status bar shows, in the order SPEC-0014-R101 fixes: the first
 * one that holds wins. Several can hold at once (paused while a reconcile
 * walks, a fast job next to an OCR page), so the order is the contract.
 */
export type StatusBarState =
  | "reindex"
  | "paused"
  | "verifying"
  | "scanning"
  | "fast"
  | "ocr"
  | "embedding"
  | "issue"
  | "degraded"
  | "ready";

/** The dot's meaning: work in progress, paused, an issue, or caught up. */
export type StatusBarDot = "busy" | "neutral" | "issue" | "ready";

export type StatusBarInput = {
  /** The `get_index_status` snapshot, or null before the first read answers. */
  status: IndexStatus | null | undefined;
  /** Per-root semantic coverage (SPEC-0013-R19). */
  coverage?: readonly RootCoverage[] | null;
  /** The newest governor the engine reported; the snapshot's own otherwise. */
  governor?: GovernorStatus | null;
  /** `get_status().health`: the idle states' issue counters. */
  health?: IndexHealth | null;
  /** The v1 `index-progress` of an explicit reindex; null when none runs. */
  progress?: IndexProgress | null;
  /** `"all"` or a root id while a reindex call is in flight. */
  pendingScope?: string | null;
  /** The configured roots, for the reindexed root's display name. */
  roots?: readonly Root[] | null;
  /** `get_status().counts.documents`, for the searchable count. */
  documents?: number;
};

export type StatusBarView = {
  state: StatusBarState;
  dot: StatusBarDot;
  key: MessageKey;
  /** Interpolation values: the engine's counts only, never a derivation. */
  values: MessageValues;
  /**
   * The truncated coverage ratio for the message's `{pct}`, or null when the
   * message carries no percentage (R101, R32: truncated, never rounded up).
   */
  percent: number | null;
  /** The bar's width in whole truncated percent, or null when it has none. */
  barPercent: number | null;
};

/** One engine count, or zero when the payload omits a usable number. */
function count(value: unknown): number {
  return typeof value === "number" && Number.isInteger(value) && value >= 0
    ? value
    : 0;
}

/** The named lane of a status snapshot, or null when it reported none. */
function laneOf(
  status: IndexStatus | null | undefined,
  name: Lane,
): LaneStatus | null {
  const lanes = Array.isArray(status?.lanes) ? status.lanes : [];
  return lanes.find((entry) => entry?.lane === name) ?? null;
}

/** The pages an OCR activity reports, or null for another stage. */
function ocrPages(
  activity: LaneActivity | null | undefined,
): { page: number; total: number } | null {
  if (!activity || activity.stage !== "ocr") return null;
  const { page, total_pages } = activity;
  if (!Number.isInteger(page) || page < 1) return null;
  if (
    !Number.isInteger(total_pages) ||
    total_pages <= 0 ||
    page > total_pages
  ) {
    return null;
  }
  return { page, total: total_pages };
}

/**
 * The truncated ratio of the summed passage counts across roots (R101).
 *
 * The sum, not the mean of ratios: the counts are the engine's own, and a root
 * with no generation or no passage has nothing to measure, so it is left out
 * and a bar with no measurable root shows no percentage at all (R32). A root
 * that is still being counted would be missing from the sum, so there is none.
 */
function coverageRatio(
  coverage: readonly RootCoverage[] | null | undefined,
): number | null {
  let embedded = 0;
  let total = 0;
  for (const entry of Array.isArray(coverage) ? coverage : []) {
    if (!entry || typeof entry !== "object") continue;
    if (entry.counting === true) return null;
    if (typeof entry.generation_id !== "number") continue;
    const rootTotal = count(entry.passages_total);
    const rootEmbedded = count(entry.passages_embedded);
    if (rootTotal === 0) continue;
    // A malformed row whose embedded count exceeds its total cannot inflate
    // the sum into a percentage the engine never reported.
    total += rootTotal;
    embedded += Math.min(rootEmbedded, rootTotal);
  }
  return total === 0 ? null : embedded / total;
}

/** A root's display name: its last path segment, never a path (R101). */
function rootName(path: unknown): string | null {
  if (typeof path !== "string") return null;
  const name = basename(cleanPath(path).replace(/[\\/]+$/, ""));
  return name === "" || /[\/]/.test(name) ? null : name;
}

/**
 * The display name of the root an explicit reindex names, or null (R101).
 *
 * The scope the caller asked for names the root while its call is in flight;
 * otherwise the engine's `file`, when it reports one, is matched against the
 * root it lies in. Only the root's last path segment becomes copy: the bar
 * never shows a path or a file name.
 */
function reindexedRootName(
  roots: readonly Root[] | null | undefined,
  progress: IndexProgress,
  pendingScope: string | null | undefined,
): string | null {
  const list = Array.isArray(roots) ? roots : [];
  if (
    typeof pendingScope === "string" &&
    pendingScope !== "" &&
    pendingScope !== "all"
  ) {
    const scope = list.find((root) => root?.id === pendingScope);
    if (scope) return rootName(scope.path);
  }
  const file = typeof progress.file === "string" ? progress.file : "";
  if (file === "") return null;
  const target = cleanPath(file).toLowerCase();
  let match: { root: Root; path: string } | null = null;
  for (const root of list) {
    if (!root || typeof root.path !== "string") continue;
    const path = cleanPath(root.path)
      .replace(/[\\/]+$/, "")
      .toLowerCase();
    if (path === "") continue;
    if (!target.startsWith(`${path}/`) && !target.startsWith(`${path}\\`)) {
      continue;
    }
    if (match === null || path.length > match.path.length) {
      match = { root, path };
    }
  }
  return match === null ? null : rootName(match.root.path);
}

/**
 * The text that explains why the CPU replaces the GPU (SPEC-0014-R130), or null
 * when there is nothing to say. A reason that this build does not know gives no
 * notice, rather than a wrong one.
 */
export function cpuNoticeKey(
  reason: CpuStandIn | null | undefined,
): MessageKey | null {
  switch (reason) {
    case "failed":
      return "status.cpuInstead.failed";
    case "slower":
      return "status.cpuInstead.slower";
    case "low_memory":
      return "status.cpuInstead.lowMemory";
    default:
      return null;
  }
}

/**
 * The v2 status bar (SPEC-0014-R101), a pure projection of v2 engine data.
 *
 * The first state that holds wins, in the spec's order: a damaged index, an
 * explicit reindex, the governor paused with work pending, the check of the
 * index after an unexpected stop, a walking reconcile, the fast lane, the
 * semantic lane's OCR activity, the semantic lane's embedding, an index issue,
 * and finally the searchable count. Every count is the engine's own and
 * every string is a catalog key, so `App.tsx` holds no state logic for the bar;
 * no state fabricates a count, an ETA, or a name the engine did not report.
 */
export function statusBarView(input: StatusBarInput): StatusBarView {
  const status = input.status ?? null;
  const governor = input.governor ?? status?.governor ?? null;
  const mode = governorMode(governor?.mode);
  const documents = count(input.documents);

  // A damaged index ends indexing for the run, whatever still waits (R127).
  const indexIssue: StatusBarView = {
    state: "issue",
    dot: "issue",
    key: "status.indexIssue",
    values: {},
    percent: null,
    barPercent: null,
  };
  if (indexIssueView(input.health)?.kind === "database_damaged") {
    return indexIssue;
  }

  // (1) An explicit root reindex runs: busy, the root's name only, phase bar.
  if (input.progress) {
    const folder = reindexedRootName(
      input.roots,
      input.progress,
      input.pendingScope,
    );
    return {
      state: "reindex",
      dot: "busy",
      key: folder === null ? "status.reindexing" : "status.reindexingFolder",
      values: folder === null ? {} : { folder },
      percent: null,
      barPercent: progressView(input.progress)?.percent ?? null,
    };
  }

  // (2) Paused with jobs pending: a neutral dot, never a busy one.
  const pending = (Array.isArray(status?.lanes) ? status.lanes : []).reduce(
    (sum, entry) => sum + count(entry?.pending),
    0,
  );
  if (mode === "paused" && pending > 0) {
    return {
      state: "paused",
      dot: "neutral",
      key: "status.indexingPaused",
      values: { count: pending },
      percent: null,
      barPercent: null,
    };
  }

  // The lanes wait for the check of the index after an unexpected stop (R127).
  const lanes = Array.isArray(status?.lanes) ? status.lanes : [];
  if (lanes.some((entry) => entry?.paused === "verifying")) {
    return {
      state: "verifying",
      dot: "busy",
      key: "status.verifyingIndex",
      values: {},
      percent: null,
      barPercent: null,
    };
  }

  // (3) A walking reconcile: its checked count, or no count on a journal
  // replay where the engine reports none.
  const reconcile = reconcileView(status?.reconcile);
  if (reconcile.state === "walking" || reconcile.state === "journal_replay") {
    const scanned = reconcile.scanned;
    return {
      state: "scanning",
      dot: "busy",
      key:
        scanned === null
          ? "status.scanningFoldersNoCount"
          : "status.scanningFolders",
      values: scanned === null ? {} : { count: scanned, scanned },
      percent: null,
      barPercent: null,
    };
  }

  // (4) The fast lane: pending or in flight, its own remaining count.
  const fast = laneOf(status, "fast");
  if (fast !== null && (count(fast.pending) > 0 || count(fast.in_flight) > 0)) {
    const remaining = Math.max(count(fast.pending), count(fast.in_flight));
    return {
      state: "fast",
      dot: "busy",
      key: "status.indexingFiles",
      values: { count: remaining, pending: remaining },
      percent: null,
      barPercent: null,
    };
  }

  // (5) The semantic lane's OCR page, when the engine reports one (R49).
  const semantic = laneOf(status, "semantic");
  const pages = ocrPages(semantic?.activity);
  if (semantic !== null && pages !== null) {
    const remaining = Math.max(
      count(semantic.pending),
      count(semantic.in_flight),
    );
    const ratio = coverageRatio(input.coverage);
    return {
      state: "ocr",
      dot: "busy",
      key: "status.runningOcr",
      values: {
        count: remaining,
        pending: remaining,
        page: pages.page,
        total: pages.total,
      },
      percent: null,
      barPercent: ratio === null ? null : Math.floor(displayRatio(ratio) * 100),
    };
  }

  // (6) Embedding: the truncated coverage, left out when not measurable.
  if (
    semantic !== null &&
    (count(semantic.pending) > 0 || count(semantic.in_flight) > 0)
  ) {
    const remaining = Math.max(
      count(semantic.pending),
      count(semantic.in_flight),
    );
    const ratio = coverageRatio(input.coverage);
    const percent = ratio === null ? null : displayRatio(ratio);
    return {
      state: "embedding",
      dot: "busy",
      key: percent === null ? "status.embeddingPending" : "status.embedding",
      values: { count: remaining, pending: remaining },
      percent,
      barPercent: percent === null ? null : Math.floor(percent * 100),
    };
  }

  // (7) Idle with an index issue: the issue dot and the existing copy.
  const issue =
    hasIndexingIssue(input.health) || count(input.health?.errors) > 0;
  if (issue) return indexIssue;

  // (7b) A watcher issue: live updates are limited or off, never an index
  // issue (SPEC-0014-R36 v0.30). The dot stays neutral: search still works.
  const watcherIssues = watcherIssueViews(input.health);
  if (watcherIssues.length > 0) {
    const off = watcherIssues.some(
      (entry) => entry.kind === "unavailable" || entry.kind === "internal",
    );
    return {
      state: "degraded",
      dot: "neutral",
      key: off ? "status.liveUpdatesOff" : "status.liveUpdatesLimited",
      values: {},
      percent: null,
      barPercent: null,
    };
  }

  // (8) Caught up: the searchable count, with a ready dot once documents exist.
  return {
    state: "ready",
    dot: documents > 0 ? "ready" : "neutral",
    key: "status.filesSearchable",
    values: { count: documents },
    percent: null,
    barPercent: null,
  };
}

export type NotReadyHint = {
  detailKey: MessageKey;
  /** Offer the model download beside the coverage line. */
  offerDownload: boolean;
};

/**
 * What a "semantic not ready" folder row tells the user. "Starts by itself"
 * is only true while the model is installed or downloading; when the user
 * skipped the download, the row says so and offers it, instead of promising
 * something that never happens.
 */
export function notReadyHint(input: {
  /** The search set is installed. */
  ready: boolean;
  /** A model download is running. */
  busy: boolean;
  /** A first-run plan with something left to fetch is known. */
  canDownload: boolean;
}): NotReadyHint {
  if (input.ready) {
    return {
      detailKey: "folders.coverage.notReadyDetail",
      offerDownload: false,
    };
  }
  if (input.busy) {
    return {
      detailKey: "folders.coverage.notReadyDownloading",
      offerDownload: false,
    };
  }
  if (input.canDownload) {
    return {
      detailKey: "folders.coverage.notReadyMissing",
      offerDownload: true,
    };
  }
  return { detailKey: "folders.coverage.notReadyDetail", offerDownload: false };
}
