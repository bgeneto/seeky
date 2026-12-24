// The real Tauri transport for the typed desktop client (SPEC-0014-R53).
// This is the only IPC module that imports a Tauri API; the client
// (`src/api/desktop.ts`) and every pure module stay importable under
// `node --test` (SPEC-0014 §4.14).
import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import type {
  DesktopTransport,
  SearchChannel,
  Unsubscribe,
} from "./desktop.ts";

/** The production transport: `invoke`, `Channel`, `listen`, and the dialog. */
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
    async pickDirectory(title: string, startAt?: string) {
      const picked = await open({
        directory: true,
        multiple: false,
        title,
        defaultPath: startAt,
      });
      return typeof picked === "string" ? picked : null;
    },
  };
}
