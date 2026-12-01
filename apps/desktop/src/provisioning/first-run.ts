// The first-run default set (SPEC-0013 §5.1, R6, R43, R22; ADR-0018).
//
// Pure TypeScript: it parses the shell's path-free plan into render data and
// maps typed engine tokens to localized keys. It stores no path, no raw engine
// text, and no document content, and it never gates the app — filename and
// lexical search are usable while the plan is shown and while it downloads
// (ADR-0018).
import type { MessageKey } from "../i18n/messages.ts";
import { provisionFailureKey } from "./status.ts";

/** Why a first-run asset is not in the default set (SPEC-0013-R7). */
export type FirstRunSkipReason = "platform_mismatch" | "hardware_mismatch";

/** The two commands the surface issues (SPEC-0013 §5.1). */
export const FIRST_RUN_COMMANDS = {
  plan: "plan_first_run",
  apply: "apply_first_run",
} as const;

/**
 * The client subset this surface needs.
 *
 * The commands are optional on the injected client so a build without them
 * keeps rendering: the surface then states that the plan is unavailable instead
 * of inventing a set.
 */
export type FirstRunApi = {
  planFirstRun?(): Promise<unknown>;
  applyFirstRun?(): Promise<boolean>;
};

export type FirstRunAsset = {
  /** Manifest asset identifier, never a filesystem path. */
  id: string;
  /** A localized class name (`runtime`, `embedding-model`, …). */
  classKey: MessageKey;
  version: string;
  /** SPDX licence expression from the manifest. */
  spdx: string;
  /** Declared bytes of the whole asset. */
  bytes: number;
  /** Whether the installed set already holds it. */
  installed: boolean;
};

export type FirstRunPlanView = {
  manifestId: string;
  rows: FirstRunAsset[];
  /** Assets this plan would download. */
  downloadCount: number;
  /** Bytes still to fetch. */
  downloadBytes: number;
  /** True when the installed set already holds everything the plan names. */
  complete: boolean;
  skipped: FirstRunSkipReason[];
};

const CLASS_KEYS: Record<string, MessageKey> = {
  runtime: "provisioning.firstRun.class.runtime",
  "embedding-model": "provisioning.firstRun.class.embeddingModel",
  "reranker-model": "provisioning.firstRun.class.rerankerModel",
  "ocr-pack": "provisioning.firstRun.class.ocrPack",
  "visual-pack": "provisioning.firstRun.class.visualPack",
  "execution-provider": "provisioning.firstRun.class.executionProvider",
};

/** The localized class name for one manifest class token. */
export function firstRunClassKey(token: unknown): MessageKey {
  return typeof token === "string" && Object.hasOwn(CLASS_KEYS, token)
    ? CLASS_KEYS[token]
    : "provisioning.firstRun.class.other";
}

const ASSET_UNAVAILABLE_KEYS: Record<string, MessageKey> = {
  runtime: "provisioning.assetUnavailable.runtime",
  model: "provisioning.assetUnavailable.model",
  pdfium: "provisioning.assetUnavailable.pdfium",
};

/**
 * The localized key for an engine `asset unavailable: <token>` failure
 * (SPEC-0013-R22).
 *
 * The engine sends the asset class, never a path; an unknown token falls back to
 * the generic message. `null` when the value is not that kind of failure.
 */
export function assetUnavailableKey(error: unknown): MessageKey | null {
  const match = /asset unavailable:\s*([a-z_]+)/i.exec(String(error));
  if (match === null) return null;
  const token = match[1].toLowerCase();
  return Object.hasOwn(ASSET_UNAVAILABLE_KEYS, token)
    ? ASSET_UNAVAILABLE_KEYS[token]
    : "provisioning.assetUnavailable.generic";
}

/**
 * The localized key for a `provision failed: <kind>` failure (SPEC-0013 §5.6).
 *
 * The kind is the provisioner's stable token, so the existing per-kind keys
 * apply unchanged; `null` when the value is not that kind of failure.
 */
export function provisionFailedKey(error: unknown): MessageKey | null {
  const match = /provision failed:\s*([a-z_]+)/i.exec(String(error));
  if (match === null) return null;
  return provisionFailureKey(match[1].toLowerCase());
}

/** The localized key for either typed engine failure, or the generic one. */
export function firstRunErrorKey(error: unknown): MessageKey {
  return (
    assetUnavailableKey(error) ??
    provisionFailedKey(error) ??
    "provisioning.error.unknown"
  );
}

function nonNegative(value: unknown): number {
  return typeof value === "number" && Number.isFinite(value) && value >= 0
    ? Math.floor(value)
    : 0;
}

function text(value: unknown): string {
  return typeof value === "string" ? value : "";
}

const SKIP_REASONS: FirstRunSkipReason[] = [
  "platform_mismatch",
  "hardware_mismatch",
];

function skipReason(value: unknown): FirstRunSkipReason | null {
  return typeof value === "string" && (SKIP_REASONS as string[]).includes(value)
    ? (value as FirstRunSkipReason)
    : null;
}

function parseAsset(value: unknown): FirstRunAsset | null {
  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    return null;
  }
  const row = value as Record<string, unknown>;
  if (typeof row.id !== "string" || row.id === "") return null;
  return {
    id: row.id,
    classKey: firstRunClassKey(row.class),
    version: text(row.version),
    spdx: text(row.spdx),
    bytes: nonNegative(row.bytes),
    installed: row.installed === true,
  };
}

/**
 * Reads a `plan_first_run` reply as the plan view.
 *
 * The shell returns `{ plan, available }`; the bare plan document is accepted
 * too. A payload with no asset rows is not a plan and yields `null`, so the
 * surface never claims an empty set it cannot prove.
 */
export function firstRunPlan(payload: unknown): FirstRunPlanView | null {
  if (
    payload === null ||
    typeof payload !== "object" ||
    Array.isArray(payload)
  ) {
    return null;
  }
  const envelope = payload as Record<string, unknown>;
  const document =
    envelope.plan !== null &&
    typeof envelope.plan === "object" &&
    !Array.isArray(envelope.plan)
      ? (envelope.plan as Record<string, unknown>)
      : envelope;
  const rawRows = document.rows;
  if (!Array.isArray(rawRows) || rawRows.length === 0) return null;

  const rows: FirstRunAsset[] = [];
  for (const raw of rawRows) {
    const row = parseAsset(raw);
    if (row !== null) rows.push(row);
  }
  if (rows.length === 0) return null;

  const skipped: FirstRunSkipReason[] = [];
  for (const raw of Array.isArray(document.skipped) ? document.skipped : []) {
    const reason = skipReason(
      raw !== null && typeof raw === "object"
        ? (raw as Record<string, unknown>).reason
        : null,
    );
    if (reason !== null && !skipped.includes(reason)) skipped.push(reason);
  }

  const downloadCount = nonNegative(document.download_count);
  return {
    manifestId: text(document.manifest_id),
    rows,
    downloadCount,
    downloadBytes: nonNegative(document.download_bytes),
    complete: downloadCount === 0,
    skipped,
  };
}

/**
 * The interaction state of the plan panel.
 *
 * `actionKey` follows the plan: download the missing assets, or state that the
 * set is complete. `disabled` is true while an install runs or when nothing is
 * missing. Nothing here blocks search.
 */
export type FirstRunView = {
  plan: FirstRunPlanView | null;
  busy: boolean;
  errorKey: MessageKey | null;
  actionKey: MessageKey;
  disabled: boolean;
};

export type FirstRunState = {
  plan: FirstRunPlanView | null;
  busy: boolean;
  errorKey: MessageKey | null;
  /** Set once an install finished, so the panel states the outcome. */
  applied: boolean;
};

export const FIRST_RUN_IDLE: FirstRunState = {
  plan: null,
  busy: false,
  errorKey: null,
  applied: false,
};

/** Folds the controller state into render data, or `null` when unusable. */
export function firstRunView(
  state: FirstRunState | null | undefined,
): FirstRunView | null {
  if (state === null || state === undefined) return null;
  if (state.errorKey !== null) {
    return {
      plan: state.plan,
      busy: state.busy,
      errorKey: state.errorKey,
      actionKey: "provisioning.firstRun.action",
      disabled: state.busy || state.plan === null || state.plan.complete,
    };
  }
  if (state.plan === null) return null;
  const complete = state.plan.complete;
  return {
    plan: state.plan,
    busy: state.busy,
    errorKey: null,
    actionKey: complete
      ? state.applied
        ? "provisioning.firstRun.actionInstalled"
        : "provisioning.firstRun.actionComplete"
      : "provisioning.firstRun.action",
    disabled: state.busy || complete,
  };
}
