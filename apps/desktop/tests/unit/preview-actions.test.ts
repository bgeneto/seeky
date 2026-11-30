// SPEC-0014-R52: the preview's primary action calls `open_document` and its
// secondary action calls `reveal_document`; both carry only the document id,
// never a path.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, test } from "node:test";

import {
  createDesktopApi,
  type DesktopTransport,
  type SearchChannel,
  type Unsubscribe,
} from "../../src/api/desktop.ts";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const srcDir = join(desktop, "src");

type Invocation = { command: string; args?: Record<string, unknown> };

function recordingTransport(): {
  transport: DesktopTransport;
  invocations: Invocation[];
} {
  const invocations: Invocation[] = [];
  const transport: DesktopTransport = {
    invoke<T>(command: string, args?: Record<string, unknown>) {
      invocations.push({ command, args });
      return Promise.resolve(undefined as T);
    },
    channel<T>(onMessage: (message: T) => void): SearchChannel<T> {
      return { onmessage: onMessage };
    },
    listen<T>(_event: string, _handler: (payload: T) => void) {
      return Promise.resolve((() => undefined) as Unsubscribe);
    },
    pickDirectory() {
      return Promise.resolve(null);
    },
  };
  return { transport, invocations };
}

describe("preview file actions (SPEC-0014 R52)", () => {
  test("open_and_reveal_take_only_a_document_id", async () => {
    const { transport, invocations } = recordingTransport();
    const api = createDesktopApi(transport);
    await api.openDocument("doc-1");
    await api.revealDocument("doc-1");

    assert.deepEqual(
      invocations.map((call) => call.command),
      ["open_document", "reveal_document"],
    );
    for (const call of invocations) {
      // Exactly one argument: the document id. A path never crosses the seam.
      assert.deepEqual(Object.keys(call.args ?? {}), ["id"]);
      assert.equal((call.args ?? {}).id, "doc-1");
      assert.equal("path" in (call.args ?? {}), false);
      assert.equal("locator" in (call.args ?? {}), false);
    }
  });

  test("open_and_reveal_are_the_preview_actions", async () => {
    const pane = await readFile(
      join(srcDir, "preview", "PreviewPane.tsx"),
      "utf8",
    );
    // The pane dispatches the two intents and never spells a command itself.
    assert.match(pane, /onOpen/);
    assert.match(pane, /onReveal/);
    assert.equal(/\binvoke\b/.test(pane), false);
    assert.equal(/@tauri-apps/.test(pane), false);
    assert.equal(/open_document|reveal_document/.test(pane), false);

    // The app wires them to the typed API with the hit's document id.
    const app = await readFile(join(srcDir, "App.tsx"), "utf8");
    assert.match(app, /api\.openDocument\([^)]*doc_id/);
    assert.match(app, /api\.revealDocument\([^)]*doc_id/);
    // The v1 direct invocation of `open_document` is gone.
    assert.equal(
      /invoke(?:<[^>]*>)?\(\s*["'](?:open|reveal)_document["']/.test(app),
      false,
    );
  });
});
