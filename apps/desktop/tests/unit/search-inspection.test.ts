// SPEC-0014-R18 and R30: the search path calls only the declared commands,
// adds no webview permission, persists only the documented preference keys,
// and never logs or transmits a query, a result, or a path.
import assert from "node:assert/strict";
import { readFile, readdir } from "node:fs/promises";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, test } from "node:test";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const srcDir = join(desktop, "src");

async function sourceFiles(dir: string): Promise<string[]> {
  const out: string[] = [];
  for (const entry of await readdir(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) out.push(...(await sourceFiles(path)));
    else if (/\.(?:ts|tsx)$/.test(entry.name)) out.push(path);
  }
  return out;
}

async function sources(
  where: string,
): Promise<{ file: string; text: string }[]> {
  const files = await sourceFiles(where);
  return Promise.all(
    files.map(async (file) => ({
      file: relative(srcDir, file).replaceAll("\\", "/"),
      text: await readFile(file, "utf8"),
    })),
  );
}

const V1_PERMISSIONS = [
  "core:default",
  "core:window:allow-set-title",
  "core:window:allow-set-theme",
  "core:window:allow-set-background-color",
  "core:webview:allow-set-webview-background-color",
  "core:window:allow-show",
  "dialog:default",
].sort();

describe("search view command boundary (SPEC-0014 R18)", () => {
  test("search_view_uses_only_the_declared_commands", async () => {
    const files = [
      ...(await sources(join(srcDir, "search"))),
      ...(await sources(join(srcDir, "api"))),
    ];
    const invokes: string[] = [];
    for (const { file, text } of files) {
      assert.equal(
        text.includes("search_documents"),
        false,
        `${file}: the v1 search command is retired from the view`,
      );
      if (file !== "api/tauri.ts" && file !== "api/window.ts") {
        assert.equal(
          text.includes("@tauri-apps"),
          false,
          `${file}: only the api/ boundary may import Tauri (R53)`,
        );
      }
      for (const match of text.matchAll(
        /\binvoke(?:<[^>]*>)?\(\s*["']([^"']+)["']/g,
      )) {
        invokes.push(match[1]);
      }
    }
    // The command names are declared once, in COMMANDS; the search modules
    // never spell an IPC call of their own.
    assert.deepEqual(invokes, []);
    const apiDesktop = await readFile(
      join(srcDir, "api", "desktop.ts"),
      "utf8",
    );
    for (const name of ["start_search", "cancel_search", "get_capabilities"]) {
      assert.equal(
        apiDesktop.includes(`"${name}"`),
        true,
        `${name} is declared`,
      );
    }
    // The whole application no longer uses the v1 search command.
    for (const { file, text } of await sources(srcDir)) {
      assert.equal(
        text.includes("search_documents"),
        false,
        `${file}: search_documents is retired`,
      );
    }
  });

  test("no_new_capability_permission_is_added", async () => {
    const capability = JSON.parse(
      await readFile(
        join(desktop, "src-tauri", "capabilities", "default.json"),
        "utf8",
      ),
    );
    assert.deepEqual(
      [...capability.permissions].sort(),
      V1_PERMISSIONS,
      "only the v1 §4.5 permission set is granted",
    );
  });
});

describe("search privacy (SPEC-0014 R30)", () => {
  test("only_documented_preferences_are_persisted", async () => {
    const keys = new Set<string>();
    for (const { text } of await sources(srcDir)) {
      for (const match of text.matchAll(/seeky\.ui\.[A-Za-z0-9.]+/g)) {
        keys.add(match[0]);
      }
    }
    assert.deepEqual(
      [...keys].sort(),
      [
        "seeky.ui.locale.v1",
        "seeky.ui.previewWidth.v1",
        "seeky.ui.searchLimit.v1",
        "seeky.ui.theme.v1",
      ],
      "only the §4.2 preference keys are stored",
    );
    for (const { file, text } of [
      ...(await sources(join(srcDir, "search"))),
      ...(await sources(join(srcDir, "api"))),
    ]) {
      assert.equal(
        /localStorage|sessionStorage/.test(text),
        false,
        `${file}: the search path does not access browser storage directly`,
      );
    }
  });

  test("query_and_paths_are_not_logged", async () => {
    for (const { file, text } of [
      ...(await sources(join(srcDir, "search"))),
      ...(await sources(join(srcDir, "api"))),
    ]) {
      assert.equal(
        /\bconsole\s*\./.test(text),
        false,
        `${file}: no console output on the search path`,
      );
      assert.equal(
        /\b(?:fetch|XMLHttpRequest|sendBeacon|WebSocket)\b/.test(text),
        false,
        `${file}: no network call exists`,
      );
    }
    // No file in src logs a query, a result, or a path.
    for (const { file, text } of await sources(srcDir)) {
      assert.equal(
        /\bconsole\s*\.\s*(?:log|debug|info)\s*\(/.test(text),
        false,
        `${file}: no log/debug/info output`,
      );
    }
  });

  test("search_path_has_no_debounce_or_timer", async () => {
    // SPEC-0014-R23: a submit starts the session; nothing waits or coalesces.
    // The one exception is `historyDwell.ts`, which owns the R75 2,000 ms
    // history-recording dwell and never touches `start_search`.
    for (const { file, text } of await sources(join(srcDir, "search"))) {
      if (file === "search/historyDwell.ts") {
        assert.equal(
          /\bstart_search\b|\bstartSearch\b/.test(text),
          false,
          `${file}: the history dwell scheduler never starts a search (R75)`,
        );
        continue;
      }
      assert.equal(
        /\b(?:setTimeout|setInterval|requestIdleCallback)\b/.test(text),
        false,
        `${file}: no debounce, throttle, or timer on the search path`,
      );
    }
  });
});
