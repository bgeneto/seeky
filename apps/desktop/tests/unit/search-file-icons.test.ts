// SPEC-0014 v0.10 R90-R91: OS file-type icons on result rows. The store is
// pure and in memory, the request goes through the typed client only, the
// glyph shows until an icon arrives, and nothing widens the webview.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { act } from "@testing-library/react";

import { createDesktopApi } from "../../src/api/desktop.ts";
import {
  createFileIconStore,
  pngDataUrl,
  type FileIconStore,
} from "../../src/search/fileIcons.ts";
import { SearchView } from "../../src/search/SearchView.tsx";
import { fakeDesktopTransport, fakeSearch } from "./desktop-fixtures.ts";
import { makeHit, makeUpdate } from "./search-fixtures.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const PNG = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 1, 2, 3]);

/** A fetcher whose answers the test releases by hand. */
function deferredFetcher() {
  const calls: string[] = [];
  const pending = new Map<string, (bytes: Uint8Array) => void>();
  const failures = new Map<string, (error: unknown) => void>();
  return {
    calls,
    fetch(extension: string) {
      calls.push(extension);
      return new Promise<Uint8Array>((resolve, reject) => {
        pending.set(extension, resolve);
        failures.set(extension, reject);
      });
    },
    answer(extension: string, bytes: Uint8Array) {
      pending.get(extension)?.(bytes);
    },
    fail(extension: string) {
      failures.get(extension)?.(new Error("lookup failed"));
    },
  };
}

async function settle() {
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
}

describe("file-type icon store (SPEC-0014 R90)", () => {
  test("icon_is_requested_once_per_extension", async () => {
    const fetcher = deferredFetcher();
    const store = createFileIconStore(fetcher.fetch);
    store.request("pdf");
    store.request(".PDF");
    store.request("pdf");
    store.request("docx");
    fetcher.answer("pdf", PNG);
    await settle();
    store.request("pdf");
    assert.deepEqual(fetcher.calls, ["pdf", "docx"]);
    assert.equal(store.iconFor("PDF"), pngDataUrl(PNG));
  });

  test("empty_or_failed_icon_keeps_the_generic_glyph", async () => {
    const fetcher = deferredFetcher();
    const store = createFileIconStore(fetcher.fetch);
    store.request("none");
    store.request("bad");
    fetcher.answer("none", new Uint8Array(0));
    fetcher.fail("bad");
    await settle();
    assert.equal(store.iconFor("none"), null);
    assert.equal(store.iconFor("bad"), null);
    store.request("bad");
    assert.deepEqual(
      fetcher.calls,
      ["none", "bad"],
      "a failure is not retried",
    );

    const throwing = createFileIconStore(() => {
      throw new Error("sync failure");
    });
    throwing.request("pdf");
    assert.equal(throwing.iconFor("pdf"), null);
  });

  test("invalid_extension_is_never_requested", () => {
    const fetcher = deferredFetcher();
    const store = createFileIconStore(fetcher.fetch);
    for (const bad of ["", "a/b", "C:\\x.pdf", "x y", "é"]) store.request(bad);
    assert.deepEqual(fetcher.calls, []);
  });

  test("png_bytes_become_a_data_url", () => {
    assert.equal(
      pngDataUrl(new Uint8Array([0, 1, 2, 255])),
      "data:image/png;base64,AAEC/w==",
    );
  });
});

describe("icon IPC boundary (SPEC-0014 R90, R91)", () => {
  test("icon_requests_go_through_desktop_api", async () => {
    const fake = fakeDesktopTransport();
    const api = createDesktopApi(fake.transport);
    fake.setReply("get_file_type_icon", PNG.buffer.slice(0));
    assert.deepEqual(await api.getFileTypeIcon("pdf"), PNG);
    fake.setReply("get_file_type_icon", new ArrayBuffer(0));
    assert.equal((await api.getFileTypeIcon("zzz")).length, 0);
    fake.setReply("get_file_type_icon", null);
    assert.equal((await api.getFileTypeIcon("zzz")).length, 0);
    assert.deepEqual(fake.invocations, [
      { command: "get_file_type_icon", args: { extension: "pdf" } },
      { command: "get_file_type_icon", args: { extension: "zzz" } },
      { command: "get_file_type_icon", args: { extension: "zzz" } },
    ]);

    // The store and the row take a fetcher; only App wires it to the client.
    const app = await readFile(join(desktop, "src", "App.tsx"), "utf8");
    assert.match(
      app,
      /createFileIconStore\(\s*\(extension\) => api\.getFileTypeIcon\(extension\)/,
    );
  });

  test("icon_cache_adds_no_storage_key", async () => {
    for (const file of ["search/fileIcons.ts", "search/ResultIcon.tsx"]) {
      const text = await readFile(join(desktop, "src", file), "utf8");
      assert.equal(
        /localStorage|sessionStorage|console\./.test(text),
        false,
        `${file} persists or logs nothing`,
      );
    }
    const before = globalThis.localStorage?.length ?? 0;
    const store = createFileIconStore(async () => PNG);
    store.request("pdf");
    await settle();
    assert.equal(globalThis.localStorage?.length ?? 0, before);
  });

  test("csp_policy_is_unchanged_by_icons", async () => {
    const config = JSON.parse(
      await readFile(join(desktop, "src-tauri", "tauri.conf.json"), "utf8"),
    ) as { app: { security: { csp: string } } };
    const imgSrc = config.app.security.csp
      .split(";")
      .map((part) => part.trim().split(/\s+/))
      .find(([name]) => name === "img-src")
      ?.slice(1);
    assert.deepEqual(imgSrc, ["'self'", "asset:", "data:"]);
  });

  test("icons_add_no_webview_capability", async () => {
    const capability = JSON.parse(
      await readFile(
        join(desktop, "src-tauri", "capabilities", "default.json"),
        "utf8",
      ),
    ) as { permissions: string[] };
    assert.deepEqual(capability.permissions, [
      "core:default",
      "core:window:allow-set-title",
      "core:window:allow-set-theme",
      "core:window:allow-set-background-color",
      "core:webview:allow-set-webview-background-color",
      "core:window:allow-show",
      "dialog:default",
    ]);
  });
});

describe("result row icon (SPEC-0014 R90)", () => {
  afterEach(resetDom);

  async function mountWith(icons: FileIconStore) {
    const { fake, controller } = fakeSearch();
    controller.setDraft("needle");
    const view = renderLocalized(
      createElement(SearchView, {
        controller,
        onOpenPreview: () => undefined,
        roots: [],
        icons,
      }),
      "en",
    );
    await act(async () => {
      await controller.submit();
    });
    act(() => {
      fake.emitSearch(
        0,
        makeUpdate({
          hits: [
            makeHit("a", 1),
            makeHit("b", 2, 0.9, { ext: "docx" }),
            makeHit("c", 3, 0.8),
          ],
          is_final: true,
        }),
      );
    });
    return view;
  }

  function tiles(container: HTMLElement) {
    return [...container.querySelectorAll<HTMLElement>(".result-icon")];
  }

  test("result_row_shows_the_generic_glyph_until_the_os_icon_arrives", async () => {
    const fetcher = deferredFetcher();
    const view = await mountWith(createFileIconStore(fetcher.fetch));
    assert.deepEqual(fetcher.calls, ["pdf", "docx"], "one request per type");
    assert.equal(tiles(view.container).length, 3);
    for (const tile of tiles(view.container)) {
      assert.ok(tile.querySelector("svg"), "the glyph shows first");
      assert.equal(tile.querySelector("img"), null);
    }

    fetcher.answer("pdf", PNG);
    await settle();
    const [first, second, third] = tiles(view.container);
    assert.equal(
      first.querySelector("img")?.getAttribute("src"),
      pngDataUrl(PNG),
    );
    assert.equal(
      third.querySelector("img")?.getAttribute("src"),
      pngDataUrl(PNG),
    );
    assert.ok(second.querySelector("svg"), "docx is still pending");

    fetcher.answer("docx", new Uint8Array(0));
    await settle();
    assert.ok(
      tiles(view.container)[1].querySelector("svg"),
      "none keeps the glyph",
    );
  });

  test("os_icon_is_decorative", async () => {
    const view = await mountWith(createFileIconStore(async () => PNG));
    await settle();
    const images = [...view.container.querySelectorAll("img")];
    assert.equal(images.length, 3);
    for (const image of images) {
      assert.equal(image.getAttribute("alt"), "");
      assert.equal(image.getAttribute("aria-hidden"), "true");
    }
  });

  test("os_icon_fills_the_fixed_icon_tile", async () => {
    const view = await mountWith(createFileIconStore(async () => PNG));
    await settle();
    for (const tile of tiles(view.container)) {
      assert.ok(tile.classList.contains("os-icon"));
      assert.equal(tile.children.length, 1, "the image replaces the glyph");
    }
    // The tile's size is fixed in CSS and the image is sized inside it, so
    // swapping the glyph for the image cannot change the row's height.
    const css = await readFile(join(desktop, "src", "App.css"), "utf8");
    const tileRule = /\.result-icon \{([^}]*)\}/.exec(css)?.[1] ?? "";
    assert.match(tileRule, /width: 30px;/);
    assert.match(tileRule, /height: 32px;/);
    assert.match(tileRule, /flex: none;/);
    const imageRule = /\.result-icon img \{([^}]*)\}/.exec(css)?.[1] ?? "";
    assert.match(imageRule, /width: 28px;/);
    assert.match(imageRule, /height: 28px;/);
  });
});
