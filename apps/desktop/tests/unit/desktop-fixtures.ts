// The fake transport for the WP-7.8 component suite (SPEC-0014 §4.14, R53-R55).
// A test never stubs a Tauri global: it supplies this object to
// `createDesktopApi`, exactly as `main.tsx` supplies `tauriTransport()`.
import {
  createDesktopApi,
  type DesktopTransport,
  type SearchChannel,
  type SearchHistoryEntry,
  type Unsubscribe,
  type DesktopApi,
} from "../../src/api/desktop.ts";
import type {
  CapabilitiesProjection,
  ConfigSnapshotView,
  IndexStatusView,
  ProviderDiagnostics,
  ProvisionCapabilities,
  ThirdPartyNotices,
} from "../../src/api/types.ts";
import {
  createSearchController,
  type SearchController,
} from "../../src/search/controller.ts";
import { healthView, type HealthView } from "../../src/indexing/status.ts";
import type {
  IndexHealth,
  IndexProgress,
  Root,
  Status,
} from "../../src/types.ts";

export type Invocation = { command: string; args?: Record<string, unknown> };

export function defaultHealth(
  overrides: Partial<IndexHealth> = {},
): IndexHealth {
  return {
    indexing: false,
    watching: true,
    watched_roots: 0,
    pending: 0,
    last_indexed_at: null,
    current_file: null,
    skipped: 0,
    errors: 0,
    issues: [],
    ...overrides,
  };
}

export function defaultStatus(overrides: Partial<Status> = {}): Status {
  return {
    roots: [],
    counts: { documents: 0, chunks: 0, roots: 0, embeddings: 0 },
    backend: "cpu",
    backend_label: "CPU",
    available_backends: ["cpu"],
    engine: null,
    model_root: null,
    npu_model: "",
    pdfium: "",
    db_path: "",
    model_ready: false,
    health: defaultHealth(),
    ...overrides,
  };
}

export function defaultHealthView(): HealthView {
  return healthView(defaultHealth());
}

export type FakeTransportOptions = {
  status?: Status;
  roots?: Root[];
  /** What the native folder dialog returns; `null` cancels. */
  folder?: string | null;
  /** The initial `get_provider_diagnostics` reply (R43). */
  providerDiagnostics?: ProviderDiagnostics;
  /** The `config_snapshot` reply (R42). */
  configSnapshot?: ConfigSnapshotView;
  /** The `get_capabilities` reply, list or projection (R46). */
  capabilities?: ProvisionCapabilities | CapabilitiesProjection;
  /** The `get_notices` reply (R45). */
  notices?: ThirdPartyNotices;
  /**
   * The `get_index_status` reply (SPEC-0007-R14). Omitted means the shell
   * answers nothing, as a build without the command does.
   */
  indexView?: IndexStatusView;
  /** The `get_code_indexing` reply. Omitted means off (R63). */
  codeIndexing?: boolean;
  imageOcr?: boolean;
  /** The `get_reranking_enabled` reply. Omitted means off (WP-4.8 / U5, D-0177). */
  rerankingEnabled?: boolean;
  /** The `get_ocr_enabled` reply. Omitted means on (WP-3.8 slice 4, ADR-0049). */
  ocrEnabled?: boolean;
  /** The `get_use_gpu_for_background_indexing` reply. Omitted means off (R83). */
  useGpuForBackgroundIndexing?: boolean;
  /** The initial `search_history_enabled` reply. Omitted means on (R76). */
  searchHistoryEnabled?: boolean;
  /** Initial entries for `list_search_history` (R72). */
  searchHistory?: SearchHistoryEntry[];
};

/** An empty notices document: no path and no timestamp (R45). */
export function emptyNotices(): ThirdPartyNotices {
  return {
    format: 1,
    manifest_id: "stable-2026.12.01",
    assets: [],
    dependencies: [],
  };
}

/** The schema-2 snapshot a fake shell answers with (SPEC-0002 §10.4.6). */
export function defaultConfigSnapshot(
  overrides: Partial<ConfigSnapshotView> = {},
): ConfigSnapshotView {
  return {
    document: {
      schema_version: 2,
      execution: {
        provider: "cpu",
        intra_op_threads: 4,
        inter_op_threads: 1,
        query_batch: 1,
      },
      models: [
        {
          task: "embed",
          id: "fake-embedder",
          revision: "r1",
          variant: "q8",
          dimension: 384,
          provider: "cpu",
        },
      ],
      ranking: { version: 3, sha256: "b".repeat(64) },
    },
    sha256: "a".repeat(64),
    ...overrides,
  };
}

/** A default capability list: no optional pack is installed (R46). */
export function defaultCapabilities(): ProvisionCapabilities {
  return [
    ["filename", "ready"],
    ["lexical", "ready"],
    ["semantic", "ready"],
    ["rerank", "unavailable"],
    ["ocr", "unavailable"],
    ["visual", "unavailable"],
    ["npu", "unavailable"],
  ];
}

/**
 * One scriptable transport: records every invocation, opens channels on
 * `start_search`, and lets a test push fixture events and emissions.
 */
export function fakeDesktopTransport(options: FakeTransportOptions = {}) {
  const invocations: Invocation[] = [];
  const channels: SearchChannel<unknown>[] = [];
  const listeners = new Map<string, Set<(payload: unknown) => void>>();
  const replies = new Map<string, unknown>();
  let session = 0;
  let historyEnabled = options.searchHistoryEnabled ?? true;
  let historyEntries: SearchHistoryEntry[] = [...(options.searchHistory ?? [])];
  let nextHistoryId = historyEntries.length + 1;
  let fail: { command: string; error: unknown } | null = null;

  const transport: DesktopTransport = {
    async invoke<T>(command: string, args?: Record<string, unknown>) {
      invocations.push({ command, args });
      if (fail !== null && fail.command === command) {
        const error = fail.error;
        fail = null;
        throw error;
      }
      if (command === "start_search") {
        session += 1;
        return session as T;
      }
      if (command === "get_status") {
        return (options.status ?? defaultStatus()) as T;
      }
      if (command === "list_roots") {
        return (options.roots ?? []) as T;
      }
      if (command === "get_index_status") {
        return (replies.get(command) ?? options.indexView) as T;
      }
      if (command === "get_capabilities") {
        return (replies.get(command) ??
          options.capabilities ??
          defaultCapabilities()) as T;
      }
      if (command === "get_notices") {
        return (replies.get(command) ?? options.notices ?? emptyNotices()) as T;
      }
      if (command === "get_code_indexing") {
        return (replies.get(command) ?? options.codeIndexing ?? false) as T;
      }
      if (command === "set_code_indexing") {
        if (replies.has(command)) return replies.get(command) as T;
        return (args?.enabled === true) as T;
      }
      if (command === "get_image_ocr") {
        return (replies.get(command) ?? options.imageOcr ?? false) as T;
      }
      if (command === "set_image_ocr") {
        if (replies.has(command)) return replies.get(command) as T;
        return (args?.enabled === true) as T;
      }
      if (command === "get_reranking_enabled") {
        return (replies.get(command) ?? options.rerankingEnabled ?? false) as T;
      }
      if (command === "set_reranking_enabled") {
        if (replies.has(command)) return replies.get(command) as T;
        return (args?.enabled === true) as T;
      }
      if (command === "get_ocr_enabled") {
        return (replies.get(command) ?? options.ocrEnabled ?? true) as T;
      }
      if (command === "set_ocr_enabled") {
        if (replies.has(command)) return replies.get(command) as T;
        return (args?.enabled === true) as T;
      }
      if (command === "dismiss_webgpu_pack_offer") {
        return (replies.get(command) ?? true) as T;
      }
      if (command === "reset_webgpu_pack_offer") {
        return (replies.get(command) ?? false) as T;
      }
      if (command === "install_webgpu_pack") {
        return (replies.get(command) ?? true) as T;
      }
      if (command === "remove_webgpu_pack") {
        return (replies.get(command) ?? false) as T;
      }
      if (command === "install_reranker_pack") {
        return (replies.get(command) ?? true) as T;
      }
      if (command === "remove_reranker_pack") {
        return (replies.get(command) ?? false) as T;
      }
      if (command === "get_use_gpu_for_background_indexing") {
        return (replies.get(command) ??
          options.useGpuForBackgroundIndexing ??
          false) as T;
      }
      if (command === "get_gpu_device_preferences") {
        return (replies.get(command) ?? {
          choices: [],
          saved_token: null,
          unavailable: false,
          restart_required: false,
          active_name: null,
        }) as T;
      }
      if (command === "set_use_gpu_for_background_indexing") {
        if (replies.has(command)) return replies.get(command) as T;
        return (args?.enabled === true) as T;
      }
      if (command === "get_global_shortcut") {
        return (replies.get(command) ?? {
          shortcut: "Alt+Space",
          default_shortcut: "Alt+Space",
          status: "registered",
        }) as T;
      }
      if (command === "set_global_shortcut") {
        if (replies.has(command)) return replies.get(command) as T;
        const next = (args?.shortcut ?? null) as string | null;
        return {
          shortcut: next,
          default_shortcut: "Alt+Space",
          status: next === null ? "disabled" : "registered",
        } as T;
      }
      if (command === "get_autostart") {
        return (replies.get(command) ?? {
          enabled: false,
          supported: true,
        }) as T;
      }
      if (command === "set_autostart") {
        if (replies.has(command)) return replies.get(command) as T;
        return {
          enabled: args?.enabled === true,
          supported: true,
        } as T;
      }
      if (command === "get_started_hidden") {
        return (replies.get(command) ?? false) as T;
      }
      if (command === "get_provider_diagnostics") {
        return (replies.get(command) ??
          options.providerDiagnostics ?? {
            schema_version: 1,
            events: [],
          }) as T;
      }
      if (command === "config_snapshot") {
        return (replies.get(command) ??
          options.configSnapshot ??
          defaultConfigSnapshot()) as T;
      }
      if (command === "get_document") {
        return (replies.get(command) ?? null) as T;
      }
      if (command === "get_preview_context") {
        return (replies.get(command) ?? null) as T;
      }
      if (command === "get_preview_info") {
        return (replies.get(command) ?? null) as T;
      }
      if (command === "get_preview_page") {
        return (replies.get(command) ?? new Uint8Array(0)) as T;
      }
      if (command === "get_preview_page_highlights") {
        return (replies.get(command) ?? null) as T;
      }
      if (command === "search_history_enabled") {
        return (replies.get(command) ?? historyEnabled) as T;
      }
      if (command === "set_search_history_enabled") {
        historyEnabled = args?.enabled === true;
        if (!historyEnabled) historyEntries = [];
        return (replies.get(command) ?? undefined) as T;
      }
      if (command === "list_search_history") {
        return (replies.get(command) ?? [...historyEntries]) as T;
      }
      if (command === "record_search") {
        if (replies.has(command)) return replies.get(command) as T;
        const query = typeof args?.query === "string" ? args.query : "";
        if (!historyEnabled || query.trim() === "") return false as T;
        const entry: SearchHistoryEntry = {
          id: String(nextHistoryId++),
          query,
          filters: (args?.filters as SearchHistoryEntry["filters"]) ?? {},
          recorded_at_ms: 1_700_000_000_000 + nextHistoryId * 60_000,
        };
        historyEntries = [entry, ...historyEntries];
        return entry.id as T;
      }
      if (command === "delete_search_history") {
        const id = typeof args?.id === "string" ? args.id : "";
        historyEntries = historyEntries.filter((entry) => entry.id !== id);
        return (replies.get(command) ?? undefined) as T;
      }
      if (command === "clear_search_history") {
        historyEntries = [];
        return (replies.get(command) ?? undefined) as T;
      }
      return replies.get(command) as T;
    },
    channel<T>(onMessage: (message: T) => void): SearchChannel<T> {
      const channel = { onmessage: onMessage };
      channels.push(channel as SearchChannel<unknown>);
      return channel;
    },
    listen<T>(
      event: string,
      handler: (payload: T) => void,
    ): Promise<Unsubscribe> {
      const set = listeners.get(event) ?? new Set();
      listeners.set(event, set);
      set.add(handler as (payload: unknown) => void);
      return Promise.resolve(() => {
        set.delete(handler as (payload: unknown) => void);
      });
    },
    async pickDirectory() {
      return options.folder ?? null;
    },
  };

  return {
    transport,
    invocations,
    channels,
    listeners,
    replies,
    commands(): string[] {
      return invocations.map((call) => call.command);
    },
    setReply(command: string, value: unknown) {
      replies.set(command, value);
    },
    failNext(command: string, error: unknown) {
      fail = { command, error };
    },
    /** Pushes one raw channel payload into the channel opened by call `index`. */
    emitSearch(index: number, message: unknown) {
      channels[index].onmessage(message);
    },
    /** Pushes one event to every current subscriber of `event`. */
    emit(event: string, payload: unknown) {
      for (const handler of [...(listeners.get(event) ?? [])]) {
        handler(payload);
      }
    },
    emitProgress(progress: IndexProgress) {
      this.emit("index-progress", progress);
    },
    emitHealth(health: IndexHealth) {
      this.emit("index-health", health);
    },
    emitProviderDiagnostics(diagnostics: ProviderDiagnostics) {
      this.emit("provider-diagnostics", diagnostics);
    },
  };
}

export type FakeDesktop = ReturnType<typeof fakeDesktopTransport>;

/** The production API factory over the fake, plus the search controller. */
export function fakeSearch(options: FakeTransportOptions = {}): {
  fake: FakeDesktop;
  api: DesktopApi;
  controller: SearchController;
} {
  const fake = fakeDesktopTransport(options);
  const api = createDesktopApi(fake.transport);
  const controller = createSearchController(api);
  return { fake, api, controller };
}
