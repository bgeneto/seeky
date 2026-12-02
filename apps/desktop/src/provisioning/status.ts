// Provisioning view models (SPEC-0014 §4.9, R33, R34). Pure TypeScript: the
// module folds the engine's `ProvisionEvent` stream into progress rows and maps
// typed states and errors to localized keys. It never stores a path, a raw
// error string, or a byte of document content, and it never gates the app.
import type {
  CapabilityKind,
  CapabilityState,
  ProvisionCapabilities,
  ProvisionEvent,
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
  failure: ProvisionFailure | null;
};

function isAssetId(value: unknown): value is string {
  return typeof value === "string" && value !== "";
}

/**
 * Folds provisioning events into per-asset rows (SPEC-0014-R34).
 *
 * A repeated `asset_download_started` is a resumed attempt, so the recorded
 * offset is kept instead of restarting at zero. The event order is the asset
 * order; an unknown or malformed event is ignored (§4.8.2).
 */
export function provisionView(
  events: readonly ProvisionEvent[] | null | undefined,
): ProvisionView {
  const assets: AssetProgress[] = [];
  let failure: ProvisionFailure | null = null;
  const find = (id: string) => assets.find((asset) => asset.id === id);
  const percentOf = (received: number, total: number) =>
    total > 0
      ? Math.min(100, Math.max(0, Math.floor((received / total) * 100)))
      : null;

  for (const event of events ?? []) {
    if (event === null || typeof event !== "object") continue;

    const started = event.asset_download_started;
    if (started && isAssetId(started.id)) {
      const known = find(started.id);
      const total = typeof started.bytes === "number" ? started.bytes : 0;
      if (known) {
        // Resume: keep the recorded offset.
        known.state = "downloading";
        known.total = total;
        known.percent = percentOf(known.received, total);
      } else {
        assets.push({
          id: started.id,
          state: "downloading",
          received: 0,
          total,
          percent: percentOf(0, total),
        });
      }
      continue;
    }

    const progress = event.asset_download_progress;
    if (progress && isAssetId(progress.id)) {
      const known = find(progress.id);
      const received =
        typeof progress.received === "number" ? progress.received : 0;
      const total = typeof progress.total === "number" ? progress.total : 0;
      if (known) {
        known.received = received;
        known.total = total;
        known.percent = percentOf(received, total);
        known.state = "downloading";
      } else {
        assets.push({
          id: progress.id,
          state: "downloading",
          received,
          total,
          percent: percentOf(received, total),
        });
      }
      continue;
    }

    const verified = event.asset_verified;
    if (verified && isAssetId(verified.id)) {
      const known = find(verified.id);
      if (known) {
        known.state = "verified";
      } else {
        assets.push({
          id: verified.id,
          state: "verified",
          received: 0,
          total: 0,
          percent: null,
        });
      }
      continue;
    }

    const installed = event.asset_installed;
    if (installed && isAssetId(installed.id)) {
      const known = find(installed.id);
      if (known) {
        known.state = "installed";
      } else {
        assets.push({
          id: installed.id,
          state: "installed",
          received: 0,
          total: 0,
          percent: null,
        });
      }
      continue;
    }

    const failed = event.provision_failed;
    if (failed && typeof failed.error === "string") {
      failure = { kind: failed.error, key: provisionFailureKey(failed.error) };
    }
  }

  return { assets, failure };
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
