// SPEC-0014-R53 and R54: one typed IPC module owns every invoke/listen call,
// no component or hook imports a Tauri API or computes view data, and the
// declared command surface matches the §4.8.1 inventory.
import assert from "node:assert/strict";
import { readFile, readdir } from "node:fs/promises";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, test } from "node:test";

import {
  COMMANDS,
  createDesktopApi,
  type DesktopTransport,
} from "../../src/api/desktop.ts";
import { fakeDesktopTransport } from "./desktop-fixtures.ts";
import { resetDom } from "../support/render.tsx";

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

async function sources(): Promise<{ file: string; text: string }[]> {
  return Promise.all(
    (await sourceFiles(srcDir)).map(async (file) => ({
      file: relative(srcDir, file).replaceAll("\\", "/"),
      text: await readFile(file, "utf8"),
    })),
  );
}

// The modules that may touch Tauri: the IPC transport, the narrow window
// adapter, and the §4.3 theme adapter. Everything else is pure or a component.
const TAURI_BOUNDARY = new Set([
  "api/tauri.ts",
  "api/window.ts",
  "theme/tauriAdapter.ts",
]);

// §4.8.1 plus the v1 backend control, which WP-7.6 replaces rather than the
// boundary. The retired search command and the v1.1 blocking command are not
// part of the desktop surface (R18, R39).
const COMMAND_INVENTORY = new Set([
  "get_status",
  "list_roots",
  "add_root",
  "remove_root",
  "set_root_watching",
  "start_index",
  "cancel_index",
  "get_document",
  "get_preview_context",
  "get_preview_info",
  "get_preview_page",
  "get_preview_page_highlights",
  "get_preview_markdown",
  "get_preview_html",
  "get_preview_office",
  "open_document",
  "open_external_link",
  "probe_backend",
  "start_search",
  "cancel_search",
  "get_capabilities",
  "config_snapshot",
  "get_index_status",
  "set_index_mode",
  "reindex",
  "get_provider_diagnostics",
  "reveal_document",
  "copy_document_file",
  // SPEC-0014 §4.18 / R88: the shell-owned file-type icon.
  "get_file_type_icon",
  "get_notices",
  "get_code_indexing",
  "set_code_indexing",
  "get_exclusions",
  "preview_exclusions",
  "set_exclusions",
  "get_image_ocr",
  "set_image_ocr",
  "get_reranking_enabled",
  "set_reranking_enabled",
  "get_ocr_enabled",
  "set_ocr_enabled",
  "dismiss_webgpu_pack_offer",
  "reset_webgpu_pack_offer",
  "get_use_gpu_for_background_indexing",
  "get_gpu_device_preferences",
  "set_gpu_device_preference",
  "set_use_gpu_for_background_indexing",
  "install_webgpu_pack",
  "remove_webgpu_pack",
  "benchmark_providers",
  "discard_calibration",
  "install_reranker_pack",
  "remove_reranker_pack",
  "update_ocr_pack",
  "set_provider_policy",
  // SPEC-0013 §5.1 / R6 / R43: the first-run default-set commands (WP-6.8),
  // plus SPEC-0014-R61 asset repair.
  "plan_first_run",
  "apply_first_run",
  "repair_assets",
  // SPEC-0014 §4.17 / R72-R77: the six search-history commands.
  "record_search",
  "list_search_history",
  "delete_search_history",
  "clear_search_history",
  "search_history_enabled",
  "set_search_history_enabled",
  // SPEC-0017 R6, R14, R15: the local log's desktop surface.
  "log_ui_event",
  "get_diagnostics_text",
  "open_logs_folder",
  "get_detailed_logging",
  "set_detailed_logging",
  // SPEC-0014 R108-R111 / ADR-0076: global shortcut & autostart.
  "get_global_shortcut",
  "set_global_shortcut",
  "get_autostart",
  "set_autostart",
  "get_started_hidden",
  // SPEC-0014-R156: the language of the tray menu.
  "set_tray_locale",
  "await_engine_ready",
  // SPEC-0014-R150 (ADR-0123): the rebuild of a damaged index.
  "rebuild_damaged_index",
]);

const SEARCH_COMMANDS = ["start_search", "cancel_search", "get_capabilities"];

// One method per declared command: the API has no command without a method and
// no method that issues an undeclared command.
const METHOD_BY_COMMAND: Record<
  string,
  keyof ReturnType<typeof createDesktopApi>
> = {
  get_status: "getStatus",
  list_roots: "listRoots",
  add_root: "addRoot",
  remove_root: "removeRoot",
  set_root_watching: "setRootWatching",
  start_index: "startIndex",
  cancel_index: "cancelIndex",
  get_document: "getDocument",
  get_preview_context: "getPreviewContext",
  get_preview_info: "getPreviewInfo",
  get_preview_page: "getPreviewPage",
  get_preview_page_highlights: "getPreviewPageHighlights",
  get_preview_markdown: "getPreviewMarkdown",
  get_preview_html: "getPreviewHtml",
  get_preview_office: "getPreviewOffice",
  probe_backend: "probeBackend",
  open_document: "openDocument",
  open_external_link: "openExternalLink",
  reveal_document: "revealDocument",
  copy_document_file: "copyDocumentFile",
  get_file_type_icon: "getFileTypeIcon",
  start_search: "startSearch",
  cancel_search: "cancelSearch",
  get_capabilities: "getCapabilities",
  config_snapshot: "configSnapshot",
  get_provider_diagnostics: "getProviderDiagnostics",
  get_notices: "getNotices",
  get_code_indexing: "getCodeIndexing",
  set_code_indexing: "setCodeIndexing",
  get_exclusions: "getExclusions",
  preview_exclusions: "previewExclusions",
  set_exclusions: "setExclusions",
  get_image_ocr: "getImageOcr",
  set_image_ocr: "setImageOcr",
  get_reranking_enabled: "getRerankingEnabled",
  set_reranking_enabled: "setRerankingEnabled",
  get_ocr_enabled: "getOcrEnabled",
  set_ocr_enabled: "setOcrEnabled",
  dismiss_webgpu_pack_offer: "dismissWebgpuPackOffer",
  reset_webgpu_pack_offer: "resetWebgpuPackOffer",
  get_use_gpu_for_background_indexing: "getUseGpuForBackgroundIndexing",
  get_gpu_device_preferences: "getGpuDevicePreferences",
  set_gpu_device_preference: "setGpuDevicePreference",
  set_use_gpu_for_background_indexing: "setUseGpuForBackgroundIndexing",
  install_webgpu_pack: "installWebgpuPack",
  remove_webgpu_pack: "removeWebgpuPack",
  benchmark_providers: "benchmarkProviders",
  discard_calibration: "discardCalibration",
  install_reranker_pack: "installRerankerPack",
  remove_reranker_pack: "removeRerankerPack",
  update_ocr_pack: "updateOcrPack",
  set_provider_policy: "setProviderPolicy",
  plan_first_run: "planFirstRun",
  apply_first_run: "applyFirstRun",
  repair_assets: "repairAssets",
  record_search: "recordSearch",
  list_search_history: "listSearchHistory",
  delete_search_history: "deleteSearchHistory",
  clear_search_history: "clearSearchHistory",
  search_history_enabled: "searchHistoryEnabled",
  set_search_history_enabled: "setSearchHistoryEnabled",
  log_ui_event: "logUiEvent",
  get_diagnostics_text: "getDiagnosticsText",
  open_logs_folder: "openLogsFolder",
  get_detailed_logging: "getDetailedLogging",
  set_detailed_logging: "setDetailedLogging",
  get_global_shortcut: "getGlobalShortcut",
  set_global_shortcut: "setGlobalShortcut",
  get_autostart: "getAutostart",
  set_autostart: "setAutostart",
  get_started_hidden: "getStartedHidden",
  set_tray_locale: "setTrayLocale",
  await_engine_ready: "awaitEngineReady",
  rebuild_damaged_index: "rebuildDamagedIndex",
};

const PURE_MODULES = [
  "search/session.ts",
  "search/emissions.ts",
  "search/selection.ts",
  "search/filters.ts",
  "search/fileIcons.ts",
  "preview/adapters.ts",
  "preview/pages.ts",
  "preview/segments.ts",
  "preview/locator.ts",
  "preview/office.ts",
  "app/viewModel.ts",
  "settings/diagnostics.ts",
  "settings/packs.ts",
  "settings/codeIndexing.ts",
  "settings/imageOcr.ts",
  "settings/reranking.ts",
  "settings/shortcut.ts",
  "settings/notices.ts",
  "settings/providers.ts",
  "settings/status.ts",
  "settings/controller.ts",
  "exclusions/controller.ts",
];

const COMPONENTS = [
  "App.tsx",
  "search/SearchView.tsx",
  "search/FilterBar.tsx",
  "preview/PreviewPane.tsx",
  "preview/PreviewPage.tsx",
  "preview/OfficePreview.tsx",
  "settings/SettingsView.tsx",
  "settings/GeneralPage.tsx",
  "settings/SearchPage.tsx",
  "settings/IndexingPage.tsx",
  "settings/PerformancePage.tsx",
  "settings/PacksPage.tsx",
  "settings/GpuDevicePicker.tsx",
  "settings/GpuOffer.tsx",
  "settings/OtherPackNotice.tsx",
  "components/Icon.tsx",
];

describe("one typed IPC module (SPEC-0014 R53)", () => {
  afterEach(resetDom);

  test("components_do_not_call_invoke_or_listen", async () => {
    const all = await sources();
    for (const { file, text } of all) {
      // The api/ modules own the transport calls; the theme adapter is the
      // §4.3 exception. Every other module is a component, hook, or pure code.
      if (file.startsWith("api/") || file === "theme/tauriAdapter.ts") continue;
      assert.equal(
        text.includes("@tauri-apps"),
        false,
        `${file}: only the api/ and theme/ boundary modules import Tauri`,
      );
      assert.equal(
        /\binvoke(?:<[^>]*>)?\s*\(/.test(text),
        false,
        `${file}: no module outside the api/ boundary calls invoke`,
      );
      assert.equal(
        /\blisten(?:<[^>]*>)?\s*\(/.test(text),
        false,
        `${file}: no module outside the api/ boundary calls listen`,
      );
    }

    // The static IPC imports live only in the real transport and the window
    // adapter; the theme adapter is the §4.3 exception.
    for (const { file, text } of all) {
      if (!/@tauri-apps/.test(text)) continue;
      assert.ok(TAURI_BOUNDARY.has(file), `${file}: unexpected Tauri import`);
    }
  });

  test("api_surface_matches_the_command_inventory", () => {
    const names = Object.values(COMMANDS);
    assert.equal(new Set(names).size, names.length, "one wire name per entry");
    for (const name of names) {
      assert.ok(COMMAND_INVENTORY.has(name), `${name} is in SPEC-0014 §4.8.1`);
    }
    assert.deepEqual(
      [COMMANDS.startSearch, COMMANDS.cancelSearch, COMMANDS.getCapabilities],
      SEARCH_COMMANDS,
      "the search surface is exactly the session contract (R18)",
    );

    const api = createDesktopApi(fakeDesktopTransport().transport);
    for (const name of names) {
      const method = METHOD_BY_COMMAND[name];
      assert.ok(method !== undefined, `${name} has a typed method`);
      assert.equal(
        typeof api[method],
        "function",
        `${method} is exposed for ${name}`,
      );
    }
    // The retired commands never enter the desktop surface.
    assert.equal(names.includes("search_documents"), false);
    assert.equal(names.includes("search_with"), false);
  });

  test("fake_transport_satisfies_the_api_interface", async () => {
    const fake = fakeDesktopTransport({
      status: undefined,
      roots: [],
      folder: null,
    });
    const transport: DesktopTransport = fake.transport;
    for (const method of ["invoke", "channel", "listen", "pickDirectory"]) {
      assert.equal(
        typeof transport[method as keyof DesktopTransport],
        "function",
        `the fake implements ${method}`,
      );
    }
    const api = createDesktopApi(transport);
    // Every API method is a function; the fake answers the v1 reads.
    for (const method of Object.values(METHOD_BY_COMMAND)) {
      assert.equal(typeof api[method], "function", `${method} is callable`);
    }
    assert.equal((await api.getStatus()).backend, "cpu");
    assert.deepEqual(await api.listRoots(), []);
    assert.equal(await api.pickFolder("x"), null);
    assert.deepEqual(
      fake.commands(),
      ["get_status", "list_roots"],
      "only the two reads above reached the transport",
    );
  });

  // SPEC-0014-R130
  test("index_status_keeps_the_stand_in", async () => {
    const fake = fakeDesktopTransport();
    const api = createDesktopApi(fake.transport);
    const status = { governor: { mode: "default" } };
    const view = { status, coverage: [], cpu_stand_in: "slower" };
    fake.setReply("get_index_status", view);
    assert.deepEqual(await api.getIndexStatus(), view);
  });

  test("injected_client_routes_indexing_commands_and_events", async () => {
    const fake = fakeDesktopTransport();
    const api = createDesktopApi(fake.transport);
    const status = { governor: { mode: "paused" } };
    fake.setReply("get_index_status", { status, coverage: [] });
    fake.setReply("set_index_mode", status.governor);
    fake.setReply("reindex", status);

    assert.deepEqual(await api.getIndexStatus(), {
      status,
      coverage: [],
      cpu_stand_in: null,
    });
    assert.deepEqual(await api.setIndexMode("paused"), status.governor);
    assert.deepEqual(await api.reindex("all"), status);
    assert.deepEqual(fake.invocations, [
      { command: "get_index_status", args: undefined },
      { command: "set_index_mode", args: { mode: "paused" } },
      { command: "reindex", args: { scope: "all" } },
    ]);

    const received: unknown[] = [];
    const unsubscribe = await api.onIndexEvent((event) => received.push(event));
    const event = { mode_changed: { status: status.governor, reason: "user" } };
    fake.emit("index-event", event);
    unsubscribe();
    fake.emit("index-event", event);
    assert.deepEqual(received, [event]);
  });

  test("settings_projections_keep_packs_and_call_the_shell", async () => {
    // SPEC-0014-R43, R45, R46, R62, R63: the client projects the shell
    // commands and does not drop optional packs off the capabilities read.
    const fake = fakeDesktopTransport();
    const pack = {
      id: "ocr-pack",
      kind: "ocr",
      bytes: 2048,
      spdx: "Apache-2.0",
      installed: false,
    };
    fake.setReply("get_capabilities", {
      capabilities: [["ocr", "unavailable"]],
      packs: [pack],
    });
    fake.setReply("get_notices", {
      format: 1,
      manifest_id: "stable-2026.12.01",
      assets: [],
      dependencies: [],
    });
    fake.setReply("get_code_indexing", false);
    fake.setReply("set_code_indexing", true);
    fake.setReply("get_reranking_enabled", false);
    fake.setReply("set_reranking_enabled", true);
    fake.setReply("dismiss_webgpu_pack_offer", true);
    fake.setReply("reset_webgpu_pack_offer", false);
    fake.setReply("install_webgpu_pack", true);
    fake.setReply("remove_webgpu_pack", false);
    fake.setReply("set_provider_policy", { policy: "cpu" });
    const api = createDesktopApi(fake.transport);

    assert.deepEqual(await api.getCapabilities(), [["ocr", "unavailable"]]);
    assert.deepEqual((await api.getCapabilitiesProjection()).packs, [pack]);
    assert.equal((await api.getNotices()).manifest_id, "stable-2026.12.01");
    assert.equal(await api.getCodeIndexing(), false);
    assert.equal(await api.setCodeIndexing(true), true);
    assert.equal(await api.getRerankingEnabled(), false);
    assert.equal(await api.setRerankingEnabled(true), true);
    assert.equal(await api.dismissWebgpuPackOffer(), true);
    assert.equal(await api.resetWebgpuPackOffer(), false);
    assert.equal(await api.installWebgpuPack(), true);
    assert.equal(await api.removeWebgpuPack(), false);
    assert.deepEqual(await api.setProviderPolicy("cpu"), { policy: "cpu" });
    assert.deepEqual(
      fake.invocations.map((call) => call.command),
      [
        "get_capabilities",
        "get_capabilities",
        "get_notices",
        "get_code_indexing",
        "set_code_indexing",
        "get_reranking_enabled",
        "set_reranking_enabled",
        "dismiss_webgpu_pack_offer",
        "reset_webgpu_pack_offer",
        "install_webgpu_pack",
        "remove_webgpu_pack",
        "set_provider_policy",
      ],
    );
    assert.deepEqual(
      fake.invocations.find((call) => call.command === "set_code_indexing")
        ?.args,
      { enabled: true },
    );
    assert.deepEqual(
      fake.invocations.find((call) => call.command === "set_provider_policy")
        ?.args,
      { policy: "cpu" },
    );
  });
});

describe("pure modules own the computation (SPEC-0014 R54)", () => {
  test("pure_modules_own_computation", async () => {
    for (const file of PURE_MODULES) {
      const text = await readFile(join(srcDir, file), "utf8");
      assert.equal(
        /from\s+["']react["']|@tauri-apps|\.tsx["']/.test(text),
        false,
        `${file} stays free of React, Tauri, and components`,
      );
      assert.equal(
        /\binvoke(?:<[^>]*>)?\s*\(|\blisten(?:<[^>]*>)?\s*\(/.test(text),
        false,
        `${file} performs no IPC`,
      );
    }
    // The exported pure functions exist and run without a renderer.
    const emissions = await import("../../src/search/emissions.ts");
    const selection = await import("../../src/search/selection.ts");
    const session = await import("../../src/search/session.ts");
    const filters = await import("../../src/search/filters.ts");
    const segments = await import("../../src/preview/segments.ts");
    const locator = await import("../../src/preview/locator.ts");
    const viewModel = await import("../../src/app/viewModel.ts");
    for (const fn of [
      emissions.applyUpdate,
      emissions.matchTags,
      selection.moveSelection,
      selection.reconcileSelection,
      session.acceptUpdate,
      filters.toMetadataFilter,
      segments.toSegments,
      locator.locatorLabel,
      viewModel.indexProgressPercent,
      viewModel.healthMessageKey,
    ]) {
      assert.equal(typeof fn, "function");
    }
  });

  test("components_render_view_models_only", async () => {
    for (const file of COMPONENTS) {
      const text = await readFile(join(srcDir, file), "utf8");
      assert.equal(
        /@tauri-apps|\binvoke(?:<[^>]*>)?\s*\(|\blisten(?:<[^>]*>)?\s*\(/.test(
          text,
        ),
        false,
        `${file} dispatches intents, never IPC`,
      );
      assert.equal(
        /dangerouslySetInnerHTML|\.innerHTML/.test(text),
        false,
        `${file} never injects markup`,
      );
    }
  });

  test("no_formatting_or_filtering_in_components", async () => {
    const forbidden = [
      /\bIntl\./,
      /toLocaleString|toLocaleDateString/,
      /\.toFixed\(/,
      /\.sort\(/,
      /\.reduce\(/,
      /new Date\(/,
      /Date\.now\(/,
      /Math\.round\(/,
      /Math\.random\(/,
    ];
    for (const file of COMPONENTS) {
      const text = await readFile(join(srcDir, file), "utf8");
      for (const pattern of forbidden) {
        assert.equal(
          pattern.test(text),
          false,
          `${file}: ${pattern} belongs in a pure module`,
        );
      }
    }
  });

  test("preview_info_and_page_wrappers_pass_ids_and_decode_bytes", async () => {
    const fake = fakeDesktopTransport();
    const api = createDesktopApi(fake.transport);
    fake.setReply("get_preview_info", { kind: "pdf", pages: 4 });
    const info = await api.getPreviewInfo?.("doc-42");
    assert.deepEqual(info, { kind: "pdf", pages: 4 });

    const buf = new Uint8Array([0x89, 0x50, 0x4e, 0x47]).buffer;
    fake.setReply("get_preview_page", buf);
    const bytes = await api.getPreviewPage?.("doc-42", 2, 960);
    assert.deepEqual(bytes, new Uint8Array([0x89, 0x50, 0x4e, 0x47]));

    assert.equal(
      fake.invocations.some(
        (c) =>
          c.command === "get_preview_page" &&
          c.args?.id === "doc-42" &&
          c.args?.page === 2 &&
          c.args?.maxWidth === 960,
      ),
      true,
    );
  });

  // SPEC-0002-R68, SPEC-0014-R119, R123
  test("preview_office_wrapper_passes_id_and_primitive_hints", async () => {
    const fake = fakeDesktopTransport();
    const api = createDesktopApi(fake.transport);
    const payload = {
      kind: "presentation",
      slides: [],
      active_slide: 3,
      thumbnail_data_url: null,
      truncated: false,
      bytes_read: 10,
    };
    fake.setReply("get_preview_office", payload);
    assert.deepEqual(
      await api.getPreviewOffice?.("doc-7", null, null, 3),
      payload,
    );
    fake.setReply("get_preview_office", null);
    assert.equal(await api.getPreviewOffice?.("doc-8", 2, 41, null), null);

    const calls = fake.invocations.filter(
      (call) => call.command === "get_preview_office",
    );
    assert.deepEqual(
      calls.map((call) => call.args),
      [
        { id: "doc-7", sheetHint: null, rowHint: null, slideHint: 3 },
        { id: "doc-8", sheetHint: 2, rowHint: 41, slideHint: null },
      ],
    );
  });
});
