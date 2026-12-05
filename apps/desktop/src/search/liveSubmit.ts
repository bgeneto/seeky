// Adaptive intent-aware live-search scheduler (SPEC-0014-R23 v0.20).
//
// Pure state machine: imports no transport, reads no wall clock, and schedules
// no timers itself. The controller feeds input events with `nowMs`, executes
// the returned intent, and manages the two single-flight timers (live submit
// and tier-2 rerank settle upgrade).
import type { EmissionStage } from "../api/types.ts";

/** How the draft text changed. */
export type LiveInputKind = "typing" | "delete" | "paste" | "drop";

/** Constants tuned for CPU-first local neural retrieval (ADR-0027, SPEC-0014-R23). */
export const LIVE_SUBMIT_CONFIG = {
  /** Initial EWMA inter-keystroke interval before samples arrive (ms). */
  initialEwmaMs: 160,
  /** EWMA smoothing factor for new inter-keystroke samples. */
  ewmaAlpha: 0.35,
  /** Minimum clamped inter-keystroke interval (ms). */
  minSampleMs: 40,
  /** Maximum clamped inter-keystroke interval (ms). */
  maxSampleMs: 600,
  /** Gaps longer than this start a fresh burst without skewing EWMA (ms). */
  burstResetMs: 1200,
  /** Cadence threshold separating fast burst typing from slow/exploratory typing (ms). */
  fastCadenceThresholdMs: 130,
  /** Multiplier for fast-burst debounce delay. */
  fastMultiplier: 2.2,
  /** Fast-burst delay bounds (ms). */
  fastMinMs: 180,
  fastMaxMs: 340,
  /** Word-boundary bonus reduction during fast bursts (ms). */
  wordBoundaryBonusMs: 35,
  wordBoundaryFloorMs: 150,
  /** Slow/exploratory cadence multiplier and bounds (ms). */
  slowMultiplier: 1.15,
  slowMinMs: 200,
  slowMaxMs: 300,
  /** Delay after backspace/cut edits before re-searching (ms). */
  deleteDelayMs: 340,
  /** Max-wait ceiling during continuous typing before firing at a word boundary (ms). */
  maxWaitMs: 750,
  /** Additional settle delay before upgrading a tier-1 live search to full `Reranked` (ms). */
  rerankSettleMs: 220,
  /** Minimum trimmed length for automatic submission (explicit Enter has no minimum). */
  minAutoLength: 2,
} as const;

export type LiveSubmitState = {
  /** Exponentially weighted moving average of inter-keystroke intervals (ms). */
  ewmaIntervalMs: number;
  /** Timestamp of the previous input event, or `null`. */
  lastInputAtMs: number | null;
  /** Start of the current continuous typing burst, or `null`. */
  burstStartMs: number | null;
  /** Normalized `(query, filtersKey, stopAfter)` key of the last dispatched session. */
  lastDispatchedKey: string | null;
};

export type LiveSubmitInput = {
  draft: string;
  kind: LiveInputKind;
  filtersKey: string;
  rerankEnabled: boolean;
  nowMs: number;
};

export type LiveSubmitIntent =
  | { kind: "none" }
  | { kind: "cancel" }
  | {
      kind: "run";
      stopAfter: EmissionStage | null;
      upgradeAfterMs: number | null;
    }
  | {
      kind: "schedule";
      delayMs: number;
      stopAfter: EmissionStage | null;
      upgradeAfterMs: number | null;
    };

export type LiveSubmitResult = {
  state: LiveSubmitState;
  intent: LiveSubmitIntent;
};

export function initialLiveSubmitState(): LiveSubmitState {
  return {
    ewmaIntervalMs: LIVE_SUBMIT_CONFIG.initialEwmaMs,
    lastInputAtMs: null,
    burstStartMs: null,
    lastDispatchedKey: null,
  };
}

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}

/** Stable deduplication key for a dispatched `(query, filters, stage ceiling)` tuple. */
export function liveDispatchKey(
  query: string,
  filtersKey: string,
  stopAfter: EmissionStage | null,
): string {
  return `${query.trim()}\u0000${filtersKey}\u0000${stopAfter ?? "full"}`;
}

/**
 * Returns true when the draft is clearly mid-expression and should wait for
 * the user to finish typing before triggering an automatic search. Explicit
 * Enter always bypasses this guard.
 */
export function isIncompleteQuery(draft: string): boolean {
  const trimmed = draft.trim();
  if (trimmed.length < LIVE_SUBMIT_CONFIG.minAutoLength) return true;

  // Unclosed phrase quote: `"quantum wells`
  let quotes = 0;
  let openParens = 0;
  for (let i = 0; i < trimmed.length; i += 1) {
    const ch = trimmed[i];
    if (ch === '"') quotes += 1;
    else if (ch === "(") openParens += 1;
    else if (ch === ")") openParens = Math.max(0, openParens - 1);
  }
  if (quotes % 2 === 1) return true;
  if (openParens > 0) return true;

  // Dangling Boolean operator at the end of the query: `foo AND`, `bar OR`, `baz NOT`
  if (/(?:^|\s)(?:AND|OR|NOT)$/i.test(trimmed)) return true;

  // Dangling sign or field prefix: `foo +`, `foo -`, `ext:`, `in:`, `after:`, `before:`, `size:`
  if (/(?:^|\s)(?:[+-]|(?:ext|in|after|before|size):)$/i.test(trimmed)) {
    return true;
  }

  return false;
}

/** True when the user just finished a word of at least 3 characters with whitespace. */
function isWordBoundary(draft: string): boolean {
  return /\S{3,}\s+$/.test(draft);
}

/** Records that a search was dispatched (from auto, explicit Enter, or replay). */
export function markLiveDispatched(
  state: LiveSubmitState,
  query: string,
  filtersKey: string,
  stopAfter: EmissionStage | null,
  nowMs?: number,
): LiveSubmitState {
  return {
    ...state,
    burstStartMs: nowMs ?? state.burstStartMs,
    lastDispatchedKey: liveDispatchKey(query, filtersKey, stopAfter),
  };
}

/** Clears dispatch memory (on clear, leave, or rerank setting toggle). */
export function resetLiveDispatch(state: LiveSubmitState): LiveSubmitState {
  return {
    ...state,
    burstStartMs: null,
    lastDispatchedKey: null,
  };
}

/**
 * Computes the next live-submit state and intent for a single user edit.
 */
export function planLiveSubmit(
  state: LiveSubmitState,
  input: LiveSubmitInput,
): LiveSubmitResult {
  const { draft, kind, filtersKey, rerankEnabled, nowMs } = input;
  const trimmed = draft.trim();

  // Update inter-keystroke EWMA for typing/delete cadence tracking.
  let ewmaIntervalMs = state.ewmaIntervalMs;
  let burstStartMs = state.burstStartMs;
  if (kind === "typing" || kind === "delete") {
    if (state.lastInputAtMs !== null) {
      const delta = nowMs - state.lastInputAtMs;
      if (delta > 0 && delta <= LIVE_SUBMIT_CONFIG.burstResetMs) {
        const clamped = clamp(
          delta,
          LIVE_SUBMIT_CONFIG.minSampleMs,
          LIVE_SUBMIT_CONFIG.maxSampleMs,
        );
        ewmaIntervalMs =
          LIVE_SUBMIT_CONFIG.ewmaAlpha * clamped +
          (1 - LIVE_SUBMIT_CONFIG.ewmaAlpha) * ewmaIntervalMs;
      } else if (delta > LIVE_SUBMIT_CONFIG.burstResetMs) {
        burstStartMs = nowMs;
      }
    }
    if (burstStartMs === null) {
      burstStartMs = nowMs;
    }
  } else {
    burstStartMs = null;
  }

  const nextBase: LiveSubmitState = {
    ...state,
    ewmaIntervalMs,
    lastInputAtMs: nowMs,
    burstStartMs,
  };

  // Clearing the field cancels any active session and drops dispatch memory.
  if (trimmed === "") {
    return {
      state: { ...nextBase, burstStartMs: null, lastDispatchedKey: null },
      intent: { kind: "cancel" },
    };
  }

  // Paste and drop represent complete user intent: run immediately with full
  // ranking (including rerank when enabled).
  if (kind === "paste" || kind === "drop") {
    const key = liveDispatchKey(trimmed, filtersKey, null);
    if (key === state.lastDispatchedKey) {
      return { state: nextBase, intent: { kind: "none" } };
    }
    return {
      state: nextBase,
      intent: { kind: "run", stopAfter: null, upgradeAfterMs: null },
    };
  }

  // Hold back automatic submission while syntax is clearly incomplete.
  if (isIncompleteQuery(draft)) {
    return { state: nextBase, intent: { kind: "none" } };
  }

  // Phase 2 two-tier gating: when reranking is enabled, live typing first runs
  // fast up to `refined` and upgrades to full `reranked` only after settling.
  const stopAfter: EmissionStage | null = rerankEnabled ? "refined" : null;
  const upgradeAfterMs = rerankEnabled
    ? LIVE_SUBMIT_CONFIG.rerankSettleMs
    : null;

  // Deduplicate if the normalized query + filters + stage ceiling (or full) was
  // already dispatched (e.g. adding a trailing space after a completed query).
  const tierKey = liveDispatchKey(trimmed, filtersKey, stopAfter);
  const fullKey = liveDispatchKey(trimmed, filtersKey, null);
  if (
    tierKey === state.lastDispatchedKey ||
    fullKey === state.lastDispatchedKey
  ) {
    return { state: nextBase, intent: { kind: "none" } };
  }

  if (kind === "delete") {
    return {
      state: nextBase,
      intent: {
        kind: "schedule",
        delayMs: LIVE_SUBMIT_CONFIG.deleteDelayMs,
        stopAfter,
        upgradeAfterMs,
      },
    };
  }

  const wordBoundary = isWordBoundary(draft);

  // Max-wait ceiling: during continuous typing, refresh at a word boundary
  // once `maxWaitMs` has elapsed so results stay responsive without thrashing.
  if (
    burstStartMs !== null &&
    wordBoundary &&
    nowMs - burstStartMs >= LIVE_SUBMIT_CONFIG.maxWaitMs
  ) {
    return {
      state: { ...nextBase, burstStartMs: nowMs },
      intent: { kind: "run", stopAfter, upgradeAfterMs },
    };
  }

  // Adaptive EWMA delay: fast bursts wait for the burst pause; slow exploratory
  // typing responds promptly once the user pauses.
  let delayMs: number;
  if (ewmaIntervalMs <= LIVE_SUBMIT_CONFIG.fastCadenceThresholdMs) {
    delayMs = clamp(
      Math.round(ewmaIntervalMs * LIVE_SUBMIT_CONFIG.fastMultiplier),
      LIVE_SUBMIT_CONFIG.fastMinMs,
      LIVE_SUBMIT_CONFIG.fastMaxMs,
    );
    if (wordBoundary) {
      delayMs = Math.max(
        LIVE_SUBMIT_CONFIG.wordBoundaryFloorMs,
        delayMs - LIVE_SUBMIT_CONFIG.wordBoundaryBonusMs,
      );
    }
  } else {
    delayMs = clamp(
      Math.round(ewmaIntervalMs * LIVE_SUBMIT_CONFIG.slowMultiplier),
      LIVE_SUBMIT_CONFIG.slowMinMs,
      LIVE_SUBMIT_CONFIG.slowMaxMs,
    );
  }

  return {
    state: nextBase,
    intent: {
      kind: "schedule",
      delayMs,
      stopAfter,
      upgradeAfterMs,
    },
  };
}
