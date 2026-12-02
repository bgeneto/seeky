// OS file-type icons for result rows (SPEC-0014 v0.10, R90-R91, §4.18). A
// pure, in-memory, per-extension store: each extension is requested at most
// once per app run, a missing or failed icon becomes "none" (the generic
// glyph stays), and nothing is persisted. The fetcher is injected, so this
// module performs no IPC itself (R54).
import { normaliseExtension } from "./filters.ts";

/** Asks the shell for an extension's icon PNG; empty bytes mean none. */
export type FetchFileTypeIcon = (extension: string) => Promise<Uint8Array>;

/** What the store knows about one extension. */
export type FileIconState = "pending" | "none" | { url: string };

export interface FileIconStore {
  /** The `data:` URL to show for a raw extension, or null for the glyph. */
  iconFor(extension: string): string | null;
  /** Starts the one request for an extension, if none was made this run. */
  request(extension: string): void;
  /** Notifies when any icon settles; returns the unsubscribe function. */
  subscribe(listener: () => void): () => void;
}

/** PNG bytes as a `data:image/png;base64,` URL (§4.15 `img-src` allows it). */
export function pngDataUrl(bytes: Uint8Array): string {
  let binary = "";
  const CHUNK = 0x8000;
  for (let start = 0; start < bytes.length; start += CHUNK) {
    binary += String.fromCharCode(...bytes.subarray(start, start + CHUNK));
  }
  return `data:image/png;base64,${btoa(binary)}`;
}

export function createFileIconStore(
  fetchIcon: FetchFileTypeIcon,
): FileIconStore {
  const states = new Map<string, FileIconState>();
  const listeners = new Set<() => void>();

  function settle(extension: string, state: FileIconState) {
    states.set(extension, state);
    for (const listener of [...listeners]) listener();
  }

  return {
    iconFor(raw) {
      const extension = normaliseExtension(raw);
      if (extension === null) return null;
      const state = states.get(extension);
      return typeof state === "object" ? state.url : null;
    },
    request(raw) {
      const extension = normaliseExtension(raw);
      if (extension === null || states.has(extension)) return;
      states.set(extension, "pending");
      let pending: Promise<Uint8Array>;
      try {
        pending = fetchIcon(extension);
      } catch {
        settle(extension, "none");
        return;
      }
      pending.then(
        (bytes) =>
          settle(
            extension,
            bytes.length > 0 ? { url: pngDataUrl(bytes) } : "none",
          ),
        () => settle(extension, "none"),
      );
    },
    subscribe(listener) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
  };
}
