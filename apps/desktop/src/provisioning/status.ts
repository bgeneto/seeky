// Provisioning view models (SPEC-0014 §4.9, R33, R34). Pure TypeScript: the
// module folds the engine's `ProvisionEvent` stream into progress rows and maps
// typed states and errors to localized keys. It never stores a path, a raw
// error string, or a byte of document content, and it never gates the app.
import type {
  CapabilityKind,
  CapabilityState,
  ProvisionCapabilities,
  ProvisionEvent,
  ProvisioningProgress,
} from "../api/types.ts";
import type { MessageKey } from "../i18n/messages.ts";

/** Why a provisioning step failed (SPEC-0013 §5.6), a closed token set. */
const PROVISION_ERROR_KEYS: Record<string, MessageKey> = {
  offline: "provisioning.error.offline",
  manifest_unavailable: "provisioning.error.manifestUnavailable",
  manifest_invalid: "provisioning.error.manifestInvalid",
  signature_rejected: "provisioning.error.signatureRejected",
  checksum_mismatch: "provisioning.error.checksumMismatch",
  unsupported_platform: "provisioning.error.unsupportedPlatform",
  license_refused: "provisioning.error.licenseRefused",
  insufficient_space: "provisioning.error.insufficientSpace",
  version_mismatch: "provisioning.error.versionMismatch",
  busy: "provisioning.error.busy",
  io: "provisioning.error.io",
  bundle_rejected: "provisioning.error.bundleRejected",
};

/** The localized reason key for a typed provision error kind. */
export function provisionFailureKey(kind: string): MessageKey {
  return Object.hasOwn(PROVISION_ERROR_KEYS, kind)
    ? PROVISION_ERROR_KEYS[kind]
    : "provisioning.error.unknown";
}

export type AssetState = "downloading" | "verified" | "installed";

export type AssetProgress = {
  id: string;
  state: AssetState;
  /** Bytes written so far, exactly as the event reported them. */
  received: number;
  /** Declared bytes for the asset, exactly as the event reported them. */
  total: number;
  /** Whole percent from received/total, or null when the total is unknown. */
  percent: number | null;
};

export type ProvisionFailure = {
  /** The typed engine token; data, never rendered as copy. */
  kind: string;
  key: MessageKey;
};

export type ProvisionView = {
  assets: AssetProgress[];
  /** Fixed byte budget issued before the operation starts transferring files. */
  total?: number;
  failure: ProvisionFailure | null;
};

export type DownloadProgressView = {
  received: number;
  total: number;
  percent: number | null;
};

/** Sum only the current action's assets against its planned download size. */
export function downloadProgress(
  view: ProvisionView,
  fallbackTotal = 0,
): DownloadProgressView {
  let received = 0;
  let declared = 0;
  for (const asset of view.assets) {
    declared += asset.total;
    received += asset.state === "downloading" ? asset.received : asset.total;
  }
  const total = view.total ?? Math.max(fallbackTotal, declared);
  return {
    received: Math.min(received, total),
    total,
    percent: percentOf(received, total),
  };
}

function percentOf(received: number, total: number): number | null {
  return total > 0 ? Math.min(100, Math.floor((received / total) * 100)) : null;
}

/** Fold one wire event and keep one record per asset for the whole operation. */
export function updateProvisionView(
  view: ProvisionView,
  event: ProvisionEvent | ProvisioningProgress,
): ProvisionView {
  if (event === null || typeof event !== "object") return view;
  if ("stage" in event) {
    switch (event.stage) {
      case "planned":
        return { ...view, total: byteCount(event.total) };
      case "downloading":
        return updateAsset(
          view,
          event.asset_id,
          "downloading",
          event.received,
          event.total,
        );
      case "verifying":
        return updateAsset(view, event.asset_id, "verified");
      case "installed":
        return updateAsset(view, event.asset_id, "installed");
      case "failed":
        return updateFailure(view, event.error);
    }
    return view;
  }
  const started = event.asset_download_started;
  if (started)
    return updateAsset(view, started.id, "downloading", 0, started.bytes);
  const progress = event.asset_download_progress;
  if (progress) {
    return updateAsset(
      view,
      progress.id,
      "downloading",
      progress.received,
      progress.total,
    );
  }
  if (event.asset_verified)
    return updateAsset(view, event.asset_verified.id, "verified");
  if (event.asset_installed)
    return updateAsset(view, event.asset_installed.id, "installed");
  return updateFailure(view, event.provision_failed?.error);
}

function byteCount(value: unknown): number {
  return typeof value === "number" && Number.isFinite(value) && value >= 0
    ? value
    : 0;
}

function updateFailure(view: ProvisionView, kind: unknown): ProvisionView {
  if (typeof kind !== "string") return view;
  return { ...view, failure: { kind, key: provisionFailureKey(kind) } };
}

function updateAsset(
  view: ProvisionView,
  id: string,
  state: AssetState,
  incoming?: number,
  declared?: number,
): ProvisionView {
  if (typeof id !== "string" || id === "") return view;
  const index = view.assets.findIndex((asset) => asset.id === id);
  const known = view.assets[index];
  // Late download samples cannot undo verification or installation.
  if (
    known?.state === "installed" ||
    (known?.state === "verified" && state === "downloading")
  ) {
    return view;
  }
  const total = known?.total || byteCount(declared);
  const received =
    state === "downloading"
      ? Math.max(known?.received ?? 0, Math.min(byteCount(incoming), total))
      : total;
  if (
    known?.state === state &&
    known.received === received &&
    known.total === total
  )
    return view;
  const asset: AssetProgress = {
    id,
    state,
    received,
    total,
    percent: percentOf(received, total),
  };
  const assets = view.assets.slice();
  assets[index < 0 ? assets.length : index] = asset;
  return { ...view, assets };
}

/** SPEC-0014-R34 event-sequence projection used by the contract tests. */
export function provisionView(
  events: readonly ProvisionEvent[],
): ProvisionView {
  return events.reduce<ProvisionView>(updateProvisionView, {
    assets: [],
    failure: null,
  });
}

const CAPABILITY_KEYS: Record<string, MessageKey> = {
  filename: "provisioning.capability.filename",
  lexical: "provisioning.capability.lexical",
  semantic: "provisioning.capability.semantic",
  rerank: "provisioning.capability.rerank",
  ocr: "provisioning.capability.ocr",
  visual: "provisioning.capability.visual",
};

/** Capabilities that do not ship in 1.0 and must never be shown (ADR-0038). */
const UNSHIPPED_CAPABILITIES = new Set<string>(["npu"]);

export type CapabilityStateName =
  "ready" | "provisioning" | "unavailable" | "failed";

const CAPABILITY_STATE_KEYS: Record<CapabilityStateName, MessageKey> = {
  ready: "provisioning.state.ready",
  provisioning: "provisioning.state.provisioning",
  unavailable: "provisioning.state.unavailable",
  failed: "provisioning.state.failed",
};

export type CapabilityRowView = {
  kind: CapabilityKind | "unknown";
  labelKey: MessageKey;
  state: CapabilityStateName;
  stateKey: MessageKey;
};

export type CapabilityStatement = {
  /** False until `get_capabilities` has answered once. */
  known: boolean;
  rows: CapabilityRowView[];
  ready: CapabilityKind[];
  semanticReady: boolean;
  /** A capability transition changed this statement, never the layout. */
  searchAvailable: boolean;
  firstRun: boolean;
  firstRunKey: MessageKey | null;
};

function stateName(state: CapabilityState | undefined): CapabilityStateName {
  if (
    state === "ready" ||
    state === "provisioning" ||
    state === "unavailable"
  ) {
    return state;
  }
  if (state !== null && typeof state === "object" && "failed" in state) {
    return "failed";
  }
  return "unavailable";
}

/** The active capabilities the Folders view states (SPEC-0014-R33). */
export function capabilityStatement(
  capabilities: ProvisionCapabilities | null | undefined,
): CapabilityStatement {
  const rows: CapabilityRowView[] = [];
  for (const entry of capabilities ?? []) {
    if (!Array.isArray(entry) || entry.length !== 2) continue;
    const [kind, state] = entry;
    if (
      typeof kind !== "string" ||
      UNSHIPPED_CAPABILITIES.has(kind) ||
      !Object.hasOwn(CAPABILITY_KEYS, kind)
    ) {
      continue;
    }
    const name = stateName(state);
    // Optional capabilities that do not ship in 1.0 (such as visual/image
    // search) are omitted while unavailable so the UI never displays dead
    // "Not installed" chips for features the user cannot install (ADR-0012).
    if (kind === "visual" && name === "unavailable") {
      continue;
    }
    rows.push({
      kind: kind as CapabilityKind,
      labelKey: CAPABILITY_KEYS[kind],
      state: name,
      stateKey: CAPABILITY_STATE_KEYS[name],
    });
  }
  const ready = rows
    .filter((row) => row.state === "ready")
    .map((row) => row.kind as CapabilityKind);
  const filenameReady = ready.includes("filename");
  const lexicalReady = ready.includes("lexical");
  const semantic = rows.find((row) => row.kind === "semantic");
  const known = rows.length > 0;
  const searchAvailable = !known || (filenameReady && lexicalReady);
  const semanticReady = semantic?.state === "ready";
  const firstRun =
    known &&
    searchAvailable &&
    (semantic?.state === "provisioning" || semantic?.state === "unavailable");
  return {
    known,
    rows,
    ready,
    semanticReady,
    searchAvailable,
    firstRun,
    firstRunKey: firstRun ? "provisioning.firstRun.note" : null,
  };
}

export type SearchAvailability = {
  available: boolean;
  /** Always false: nothing in the app waits for provisioning (R33). */
  blocked: false;
  noteKey: MessageKey | null;
};

/**
 * Whether search is usable and what to state about semantic search.
 *
 * The return type has no blocking branch: a fresh install searches filename and
 * lexical immediately (ADR-0018), and provisioning never shows a wall.
 */
export function searchAvailability(
  capabilities: ProvisionCapabilities | null | undefined,
): SearchAvailability {
  const statement = capabilityStatement(capabilities);
  return {
    available: statement.searchAvailable,
    blocked: false,
    noteKey:
      statement.known && !statement.semanticReady
        ? "search.status.semanticPending"
        : null,
  };
}
