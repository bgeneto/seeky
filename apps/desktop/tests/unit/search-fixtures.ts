// Literal SPEC-0002 §10.4.1 fixtures for the WP-7.3 unit tests
// (SPEC-0014 §6.1: committed beside the tests, no engine, no Tauri global).
import type { CancelOutcome, SearchApi } from "../../src/api/desktop.ts";
import type {
  Highlight,
  HitSnippet,
  ProvisionCapabilities,
  SearchHit,
  SearchUpdate,
  SessionFailure,
  SessionFailureCause,
  SessionMessage,
  StartSearchRequest,
} from "../../src/api/types.ts";

export function makeHit(
  docId: string,
  chunkId: number,
  score = 1,
  overrides: Partial<SearchHit> = {},
): SearchHit {
  return {
    chunk_id: chunkId,
    doc_id: docId,
    title: `title-${docId}`,
    path: `C:\\docs\\${docId}.pdf`,
    ext: "pdf",
    snippet: `snippet of ${docId}`,
    score,
    page: null,
    start: 0,
    end: 12,
    matched: ["bm25"],
    ...overrides,
  };
}

/** One highlight fixture over a snippet's UTF-8 byte range. */
export function makeHighlight(
  start: number,
  end: number,
  kind: "exact" | "folded" = "exact",
): Highlight {
  return { start_utf8: start, end_utf8: end, kind };
}

/** One `HitSnippet` fixture aligned to `hitIndex` (SPEC-0002 §10.4.1). */
export function makeSnippet(
  hitIndex: number,
  highlights: Highlight[] = [],
  overrides: Partial<HitSnippet> = {},
): HitSnippet {
  return {
    hit_index: hitIndex,
    start_utf8: 0,
    end_utf8: 120,
    highlights,
    leading_truncated: false,
    trailing_truncated: false,
    locator: { kind: "page", page: 1 },
    strategy: "heuristic",
    ...overrides,
  };
}

export type UpdateOptions = {
  session_id?: number;
  sequence?: number;
  stage?: string;
  is_final?: boolean;
  hits?: SearchHit[];
  took_ms?: number;
  snippets?: HitSnippet[];
  capabilities?: ProvisionCapabilities;
  filter?: SearchUpdate["filter"];
  marks?: SearchUpdate["marks"];
};

export function makeUpdate(options: UpdateOptions = {}): SearchUpdate {
  return {
    session_id: options.session_id ?? 1,
    stage: options.stage ?? "instant",
    sequence: options.sequence ?? 0,
    is_final: options.is_final ?? false,
    response: {
      hits: options.hits ?? [],
      backend: "cpu",
      semantic_used: false,
      took_ms: options.took_ms ?? 4,
    },
    snippets: options.snippets ?? [],
    marks: options.marks ?? [],
    events: [],
    depth: {
      requested_hits: 24,
      returned_hits: (options.hits ?? []).length,
      distinct_documents: (options.hits ?? []).length,
      candidate_depths: { filename: 0, lexical: 0, dense: 0 },
      candidate_cap_reached: false,
    },
    filter: options.filter ?? null,
    telemetry: null,
    capabilities: options.capabilities ?? [],
    elapsed_ns: 1_000_000,
    config_version: 2,
    config_hash: "0".repeat(64),
  };
}

/**
 * The one terminal `SessionFailure` a session sends after admission
 * (SPEC-0002 v2.1 §10.4.1, D-0132).
 */
export function makeFailure(
  cause: SessionFailureCause = "internal",
  sessionId = 1,
): SessionFailure {
  return { session_id: sessionId, cause };
}

type PendingAdmission = {
  resolve: (id: number) => void;
  reject: (error: unknown) => void;
};

/**
 * A scriptable `DesktopApi` matching the WP-4.3 shell: `startSearch` resolves
 * with the admitted session id (by default immediately, one per call), and
 * `emit` pushes one `SessionMessage` into a call's channel whether or not its
 * admission has resolved yet.
 */
export function fakeSearchApi() {
  const calls: {
    request: StartSearchRequest;
    onMessage: (message: SessionMessage) => void;
  }[] = [];
  const pending: PendingAdmission[] = [];
  const cancelled: number[] = [];
  const opened: string[] = [];
  const revealed: string[] = [];
  const capabilityHandlers = new Set<() => void>();
  let holdAdmission = false;
  let nextFailure: unknown = null;
  let hasNextFailure = false;
  let capabilities: ProvisionCapabilities = [
    ["filename", "ready"],
    ["lexical", "ready"],
    ["semantic", "ready"],
  ];
  let capabilityListeners = 0;

  const api: SearchApi = {
    startSearch(request, onMessage) {
      const index = calls.length;
      calls.push({ request, onMessage });
      if (hasNextFailure) {
        hasNextFailure = false;
        const error = nextFailure;
        nextFailure = null;
        return Promise.reject(error);
      }
      return new Promise<number>((resolve, reject) => {
        pending.push({ resolve, reject });
        if (!holdAdmission) resolve(index + 1);
      });
    },
    async cancelSearch(sessionId): Promise<CancelOutcome> {
      cancelled.push(sessionId);
      return "cancelled";
    },
    async getCapabilities() {
      return capabilities;
    },
    async openDocument(id) {
      opened.push(id);
    },
    async revealDocument(id) {
      revealed.push(id);
    },
    async onCapabilitiesChanged(listener) {
      capabilityListeners += 1;
      capabilityHandlers.add(listener);
      return () => {
        capabilityHandlers.delete(listener);
        capabilityListeners -= 1;
      };
    },
  };

  return {
    api,
    calls,
    cancelled,
    opened,
    revealed,
    get capabilityListeners() {
      return capabilityListeners;
    },
    /** When true, admissions stay pending until `admit` is called. */
    holdAdmission(value = true) {
      holdAdmission = value;
    },
    /** Makes the next `startSearch` reject (a busy or validation failure). */
    failNext(error: unknown) {
      nextFailure = error;
      hasNextFailure = true;
    },
    setCapabilities(next: ProvisionCapabilities) {
      capabilities = next;
    },
    /** Pushes one message into call `index`'s channel. */
    emit(index: number, message: SessionMessage) {
      calls[index].onMessage(message);
    },
    /** Resolves the admission of call `index` with `id`. */
    admit(index: number, id: number) {
      pending[index].resolve(id);
    },
    /** Simulates the engine's `capabilities-changed` push. */
    capabilitiesChanged() {
      for (const handler of [...capabilityHandlers]) handler();
    },
  };
}

/** The capability set of an install whose semantic assets are still arriving. */
export const SEMANTIC_PENDING: ProvisionCapabilities = [
  ["filename", "ready"],
  ["lexical", "ready"],
  ["semantic", "provisioning"],
  ["rerank", "unavailable"],
];
