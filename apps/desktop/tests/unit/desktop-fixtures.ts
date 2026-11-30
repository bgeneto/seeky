// The fake transport for the WP-7.8 component suite (SPEC-0014 §4.14, R53-R55).
// A test never stubs a Tauri global: it supplies this object to
// `createDesktopApi`, exactly as `main.tsx` supplies `tauriTransport()`.
import {
  createDesktopApi,
  type DesktopTransport,
  type SearchChannel,
  type Unsubscribe,
  type DesktopApi,
} from "../../src/api/desktop.ts";
import type { SearchUpdate } from "../../src/api/types.ts";
import {
  createSearchController,
  type SearchController,
} from "../../src/search/controller.ts";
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
    last_message: null,
    last_error: null,
    current_file: null,
    skipped: 0,
    errors: 0,
    details: [],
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

export type FakeTransportOptions = {
  status?: Status;
  roots?: Root[];
  /** What the native folder dialog returns; `null` cancels. */
  folder?: string | null;
};

/**
 * One scriptable transport: records every invocation, opens channels on
 * `start_search`, and lets a test push fixture events and emissions.
 */
export function fakeDesktopTransport(options: FakeTransportOptions = {}) {
  const invocations: Invocation[] = [];
  const channels: SearchChannel<SearchUpdate>[] = [];
  const listeners = new Map<string, Set<(payload: unknown) => void>>();
  const replies = new Map<string, unknown>();
  let session = 0;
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
      if (command === "get_capabilities") {
        return [
          ["filename", "ready"],
          ["lexical", "ready"],
          ["semantic", "ready"],
        ] as T;
      }
      return replies.get(command) as T;
    },
    channel<T>(onMessage: (message: T) => void): SearchChannel<T> {
      const channel = { onmessage: onMessage };
      channels.push(channel as SearchChannel<SearchUpdate>);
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
    /** Pushes one emission into the channel opened by call `index`. */
    emitSearch(index: number, update: SearchUpdate) {
      channels[index].onmessage(update);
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
