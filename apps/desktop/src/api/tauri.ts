// The real Tauri transport for the typed search client (SPEC-0014-R18).
// This is the only search-path module that imports a Tauri API; the client
// (`src/api/desktop.ts`) and every pure module stay importable under
// `node --test` (SPEC-0014 §4.14, R53).
import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type {
  DesktopTransport,
  SearchChannel,
  Unsubscribe,
} from "./desktop.ts";

/** The production transport: `invoke`, `Channel`, and `listen`. */
export function tauriTransport(): DesktopTransport {
  return {
    invoke<T>(command: string, args?: Record<string, unknown>) {
      return invoke<T>(command, args);
    },
    channel<T>(onMessage: (message: T) => void): SearchChannel<T> {
      const channel = new Channel<T>(onMessage);
      return channel;
    },
    listen<T>(
      event: string,
      handler: (payload: T) => void,
    ): Promise<Unsubscribe> {
      return listen<T>(event, (received) => handler(received.payload));
    },
  };
}
