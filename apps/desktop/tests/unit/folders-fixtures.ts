// Fakes for the WP-7.4 Folders view tests (SPEC-0014 R31-R36). Every value is
// synthetic engine data; no Tauri runtime, no DOM, no filesystem data.
import type { IndexingApi } from "../../src/api/desktop.ts";
import type {
  CapabilityKind,
  CapabilityState,
  GovernorMode,
  GovernorStatus,
  IndexEvent,
  IndexStatus,
  IndexStatusView,
  ProvisionCapabilities,
  ProvisionEvent,
  RootCoverage,
} from "../../src/api/types.ts";
import type {
  HealthIssue,
  IndexHealth,
  IndexProgress,
  IndexSummary,
  Root,
  Status,
} from "../../src/types.ts";

export type Call = { command: string; args: Record<string, unknown> };

export type FakeIndexing = {
  api: IndexingApi;
  calls: Call[];
  emitProgress(progress: IndexProgress): void;
  emitHealth(health: IndexHealth): void;
  emitIndexEvent(event: IndexEvent): void;
  emitCapabilitiesChanged(): void;
  emitProvisioning(event: ProvisionEvent): void;
  setRoots(roots: Root[]): void;
  setHealth(health: IndexHealth): void;
  setIndexView(view: IndexStatusView): void;
  setCapabilities(capabilities: ProvisionCapabilities): void;
  setModeReply(reply: GovernorStatus): void;
  setWatchReply(reply: Root): void;
  /** The next `add_root` rejects with this command error. */
  failAddRoot(error: unknown): void;
  lastCall(command: string): Call | undefined;
};

export function sampleRoot(overrides: Partial<Root> = {}): Root {
  return {
    id: "root-1",
    path: "C:\\Users\\example\\Documents",
    documents: 12,
    watch_enabled: true,
    ...overrides,
  };
}

export function sampleGovernor(
  overrides: Partial<GovernorStatus> = {},
): GovernorStatus {
  return {
    mode: "default",
    reason: "user",
    power: "ac",
    indexing_provider: { kind: "cpu", device: null, ep: null },
    ceilings: {
      cpu_share_percent: 50,
      memory_ceiling_bytes: 0,
      memory_recovery_percent: 90,
      battery_behavior: "prefer_efficient",
    },
    allow_discrete_gpu: false,
    ...overrides,
  };
}

export function sampleIndexStatus(
  overrides: Partial<IndexStatus> = {},
): IndexStatus {
  return {
    governor: sampleGovernor(),
    lanes: [
      {
        lane: "fast",
        pending: 4,
        in_flight: 1,
        failed: 0,
        throughput_per_s: 12.5,
        eta_s: null,
        paused: null,
      },
      {
        lane: "semantic",
        pending: 9,
        in_flight: 2,
        failed: 1,
        throughput_per_s: 3.25,
        eta_s: null,
        paused: null,
      },
      {
        lane: "visual",
        pending: 0,
        in_flight: 0,
        failed: 0,
        throughput_per_s: 0,
        eta_s: null,
        paused: null,
      },
    ],
    coverage: [],
    cache: { hits: 1, misses: 2, passages_reused: 3 },
    reconcile: "idle",
    queued_since_ms: null,
    ...overrides,
  };
}

export function sampleCoverage(
  overrides: Partial<RootCoverage> = {},
): RootCoverage {
  return {
    root_id: "root-1",
    generation_id: 7,
    passages_total: 1000,
    passages_embedded: 250,
    coverage: 0.25,
    ...overrides,
  };
}

export function sampleIndexView(
  overrides: Partial<IndexStatusView> = {},
): IndexStatusView {
  return {
    status: sampleIndexStatus(),
    coverage: [sampleCoverage()],
    ...overrides,
  };
}

export function sampleHealth(
  overrides: Partial<IndexHealth> = {},
): IndexHealth {
  return {
    indexing: false,
    watching: true,
    watched_roots: 1,
    pending: 3,
    last_indexed_at: 1_700_000_000,
    current_file: null,
    skipped: 4,
    errors: 2,
    issues: [],
    ...overrides,
  };
}

/** One typed health issue (ADR-0092); an indexing failure by default. */
export function sampleHealthIssue(
  overrides: Partial<HealthIssue> = {},
): HealthIssue {
  return {
    domain: "indexing",
    kind: "index_failed",
    root_id: null,
    root_path: null,
    occurrences: 1,
    first_at_unix_s: 1_700_000_000,
    last_at_unix_s: 1_700_000_000,
    retry_at_unix_s: null,
    ...overrides,
  };
}

export function sampleStatus(overrides: Partial<Status> = {}): Status {
  const roots = overrides.roots ?? [sampleRoot()];
  return {
    roots,
    counts: {
      documents: 12,
      chunks: 240,
      roots: roots.length,
      embeddings: 200,
    },
    backend: "cpu",
    backend_label: "CPU",
    available_backends: ["auto", "cpu"],
    engine: {
      backend: "cpu",
      model: "fixture-model",
      device: "cpu",
      detail: "fixture detail",
    },
    model_root: null,
    npu_model: "unavailable",
    pdfium: "bundled",
    db_path: "C:\\data\\index.sqlite",
    model_ready: false,
    health: overrides.health ?? sampleHealth(),
    ...overrides,
  };
}

/** A capability list that always names every kind once, like the engine. */
export function sampleCapabilities(
  states: Partial<Record<CapabilityKind, CapabilityState>> = {},
): ProvisionCapabilities {
  const kinds: CapabilityKind[] = [
    "filename",
    "lexical",
    "semantic",
    "rerank",
    "ocr",
    "visual",
    "npu",
  ];
  return kinds.map((kind) => [kind, states[kind] ?? "unavailable"]);
}

export const INDEX_SUMMARY: IndexSummary = {
  files: 1,
  chunks: 2,
  skipped: 0,
  errors: 0,
};

export function fakeIndexingApi(): FakeIndexing {
  const calls: Call[] = [];
  let roots = [sampleRoot()];
  let health = sampleHealth();
  let indexView = sampleIndexView();
  let capabilities = sampleCapabilities({
    filename: "ready",
    lexical: "ready",
    semantic: "provisioning",
  });
  let modeReply = sampleGovernor();
  let watchReply: Root | null = null;
  let addRootError: { error: unknown } | null = null;

  const progressListeners = new Set<(progress: IndexProgress) => void>();
  const healthListeners = new Set<(health: IndexHealth) => void>();
  const indexEventListeners = new Set<(event: IndexEvent) => void>();
  const capabilitiesListeners = new Set<() => void>();
  const provisioningListeners = new Set<(event: ProvisionEvent) => void>();

  function record(command: string, args: Record<string, unknown> = {}) {
    calls.push({ command, args });
  }

  const api: IndexingApi = {
    async getStatus() {
      record("get_status");
      return sampleStatus({ roots, health });
    },
    async listRoots() {
      record("list_roots");
      return roots.map((root) => ({ ...root }));
    },
    async addRoot(path) {
      record("add_root", { path });
      if (addRootError) {
        const { error } = addRootError;
        addRootError = null;
        throw error;
      }
      const added = sampleRoot({
        id: `root-${roots.length + 1}`,
        path,
        documents: 0,
        watch_enabled: true,
      });
      roots = [...roots, added];
      return added;
    },
    async removeRoot(id) {
      record("remove_root", { id });
      roots = roots.filter((root) => root.id !== id);
    },
    async setRootWatching(id, enabled) {
      record("set_root_watching", { id, enabled });
      const current =
        roots.find((root) => root.id === id) ?? sampleRoot({ id });
      const reply = watchReply ?? { ...current, watch_enabled: enabled };
      roots = roots.map((root) => (root.id === id ? reply : root));
      return reply;
    },
    async getIndexStatus() {
      record("get_index_status");
      return indexView;
    },
    async setIndexMode(mode: GovernorMode) {
      record("set_index_mode", { mode });
      // The engine applies the mode before its reply is observed, so a follow-up
      // status read reports it (SPEC-0007 §4.5).
      indexView = {
        ...indexView,
        status: { ...indexView.status, governor: modeReply },
      };
      return modeReply;
    },
    async reindex(scope) {
      record("reindex", { scope });
      return indexView.status;
    },
    async cancelIndex() {
      record("cancel_index");
    },
    async getCapabilities() {
      record("get_capabilities");
      return capabilities;
    },
    onCapabilitiesChanged(listener) {
      capabilitiesListeners.add(listener);
      return Promise.resolve(() => capabilitiesListeners.delete(listener));
    },
    onIndexProgress(listener) {
      progressListeners.add(listener);
      return Promise.resolve(() => progressListeners.delete(listener));
    },
    onIndexHealth(listener) {
      healthListeners.add(listener);
      return Promise.resolve(() => healthListeners.delete(listener));
    },
    onIndexEvent(listener) {
      indexEventListeners.add(listener);
      return Promise.resolve(() => indexEventListeners.delete(listener));
    },
    onProvisioningProgress(listener) {
      provisioningListeners.add(listener);
      return Promise.resolve(() => provisioningListeners.delete(listener));
    },
  };

  return {
    api,
    calls,
    emitProgress(progress) {
      for (const listener of [...progressListeners]) listener(progress);
    },
    emitHealth(next) {
      health = next;
      for (const listener of [...healthListeners]) listener(next);
    },
    emitIndexEvent(event) {
      for (const listener of [...indexEventListeners]) listener(event);
    },
    emitCapabilitiesChanged() {
      for (const listener of [...capabilitiesListeners]) listener();
    },
    emitProvisioning(event) {
      for (const listener of [...provisioningListeners]) listener(event);
    },
    setRoots(next) {
      roots = next;
    },
    setHealth(next) {
      health = next;
    },
    setIndexView(next) {
      indexView = next;
    },
    setCapabilities(next) {
      capabilities = next;
    },
    setModeReply(reply) {
      modeReply = reply;
    },
    failAddRoot(error) {
      addRootError = { error };
    },
    setWatchReply(reply) {
      watchReply = reply;
    },
    lastCall(command) {
      return [...calls].reverse().find((call) => call.command === command);
    },
  };
}
