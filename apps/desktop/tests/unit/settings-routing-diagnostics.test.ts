// SPEC-0014 R103–R104: complete speed-test routing summary and Advanced
// Diagnostics model/device routing + multi-GPU display.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { act, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

import { createDesktopApi } from "../../src/api/desktop.ts";
import type {
  ComponentRoutingEntry,
  ComponentStatus,
  GpuInfo,
  GpuDevicePreferences,
  ProviderBenchmarkReport,
  ProviderDiagnostics,
} from "../../src/api/types.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import { createSettingsController } from "../../src/settings/controller.ts";
import { mergeProviderDiagnostics } from "../../src/settings/diagnostics.ts";
import { SettingsView } from "../../src/settings/SettingsView.tsx";
import {
  defaultHealthView,
  defaultStatus,
  fakeDesktopTransport,
  type FakeTransportOptions,
} from "./desktop-fixtures.ts";
import { CPU, diagnostics } from "./settings-fixtures.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";
import { openSettingsPage } from "../support/settings.ts";

const WEBGPU = {
  kind: "webgpu" as const,
  supplier: "native" as const,
  device_index: 0,
};

const RTX_3090: GpuInfo = {
  vendor: "nvidia",
  is_discrete: true,
  device_index: 0,
  device_name: "NVIDIA GeForce RTX 3090",
  driver_version: null,
};

const INTEL_IGPU: GpuInfo = {
  vendor: "intel",
  is_discrete: false,
  device_index: 1,
  device_name: "Intel(R) UHD Graphics 770",
  driver_version: null,
};

const SAMPLE_ROUTING: ComponentRoutingEntry[] = [
  {
    role: "query_embedding",
    status: "active",
    model_id: "bekko-a8m",
    variant_id: "int8",
    provider: CPU,
    gpu_device: null,
  },
  {
    role: "indexing_embedding",
    status: "active",
    model_id: "bekko-a8m",
    variant_id: "int8",
    provider: WEBGPU,
    gpu_device: RTX_3090,
  },
  {
    role: "reranking",
    status: "disabled",
    model_id: "hs-rerank-1",
    variant_id: "int8",
    provider: null,
    gpu_device: null,
  },
  {
    role: "ocr",
    status: "ready",
    model_id: "ppocrv6-tiny",
    variant_id: "fp32",
    provider: WEBGPU,
    gpu_device: RTX_3090,
  },
];

async function settle(): Promise<void> {
  await act(async () => {
    for (let step = 0; step < 12; step += 1) await Promise.resolve();
  });
}

async function mountSettings(
  locale: "en" | "pt" = "en",
  options: FakeTransportOptions & {
    benchmarkReport?: ProviderBenchmarkReport;
    gpuDevices?: GpuDevicePreferences;
  } = {},
) {
  const { benchmarkReport, gpuDevices, ...transportOptions } = options;
  const fake = fakeDesktopTransport(transportOptions);
  const api = createDesktopApi(fake.transport);
  if (benchmarkReport) {
    api.benchmarkProviders = async () => benchmarkReport;
  }
  const savedGpuTokens: (string | null)[] = [];
  if (gpuDevices) {
    let preferences = gpuDevices;
    api.getGpuDevicePreferences = async () => preferences;
    api.setGpuDevicePreference = async (token) => {
      savedGpuTokens.push(token);
      preferences = {
        ...preferences,
        saved_token: token,
        unavailable: false,
        restart_required: true,
      };
    };
  }
  const controller = createSettingsController(api);
  const status =
    options.status ??
    defaultStatus({
      available_backends: ["cpu", "webgpu"],
    });
  const view = renderLocalized(
    createElement(SettingsView, {
      controller,
      status,
      health: defaultHealthView(),
      preference: "system",
      onPreference: () => undefined,
      themePreference: "system",
      onThemePreference: () => undefined,
      searchLimit: 24,
      onSearchLimitChange: () => undefined,
      probing: null,
      onChoosePolicy: () => undefined,
      onRefreshStatus: () => undefined,
    }),
    locale,
  );
  await settle();
  return { view, controller, fake, savedGpuTokens };
}

describe("Settings routing and multi-GPU diagnostics (SPEC-0014 R103–R104)", () => {
  afterEach(() => {
    resetDom();
  });

  test("gpu_picker_lists_detected_names_and_saves_a_pending_choice", async () => {
    const user = userEvent.setup();
    const { savedGpuTokens } = await mountSettings("en", {
      gpuDevices: {
        choices: [
          { token: "21", name: "Intel Graphics" },
          { token: "22", name: "NVIDIA GeForce RTX 3090" },
        ],
        saved_token: null,
        unavailable: false,
        restart_required: false,
        active_name: null,
      },
    });
    await openSettingsPage("performance");
    const picker = screen.getByRole("combobox", {
      name: en["settings.gpuDevice.label"],
    });
    assert.ok(within(picker).getByRole("option", { name: "Intel Graphics" }));
    await user.selectOptions(picker, "22");
    await settle();
    assert.deepEqual(savedGpuTokens, ["22"]);
    assert.ok(screen.getByText(en["settings.gpuDevice.restart"]));
    assert.equal((picker as HTMLSelectElement).value, "22");
  });

  test("linux_gpu_picker_lists_vulkan_names_and_saves_a_pending_choice", async () => {
    const user = userEvent.setup();
    const { savedGpuTokens } = await mountSettings("en", {
      gpuDevices: {
        choices: [
          { token: "31", name: "AMD Radeon RX 7800 XT" },
          { token: "32", name: "Intel Arc A770" },
        ],
        saved_token: null,
        unavailable: false,
        restart_required: false,
        active_name: null,
      },
    });
    await openSettingsPage("performance");
    const picker = screen.getByRole("combobox", {
      name: en["settings.gpuDevice.label"],
    });
    assert.ok(
      within(picker).getByRole("option", { name: "AMD Radeon RX 7800 XT" }),
    );
    assert.ok(within(picker).getByRole("option", { name: "Intel Arc A770" }));
    await user.selectOptions(picker, "32");
    await settle();
    assert.deepEqual(savedGpuTokens, ["32"]);
    assert.ok(screen.getByText(en["settings.gpuDevice.restart"]));
  });

  test("pending_gpu_choice_shows_a_restart_alert", async () => {
    const user = userEvent.setup();
    await mountSettings("en", {
      gpuDevices: {
        choices: [
          { token: "21", name: "Intel Graphics" },
          { token: "22", name: "NVIDIA GeForce RTX 3090" },
        ],
        saved_token: null,
        unavailable: false,
        restart_required: false,
        active_name: "Intel Graphics",
      },
    });
    await openSettingsPage("performance");
    const picker = screen.getByRole("combobox", {
      name: en["settings.gpuDevice.label"],
    });
    assert.equal(screen.queryByRole("alert"), null);
    await user.selectOptions(picker, "22");
    await settle();
    const alert = screen.getByRole("alert");
    assert.match(alert.textContent ?? "", /Quit and reopen Seeky/);
    assert.ok(alert.querySelector("svg"), "the alert carries an icon");
  });

  test("gpu_picker_can_reset_a_missing_preference", async () => {
    const user = userEvent.setup();
    const { savedGpuTokens } = await mountSettings("pt", {
      gpuDevices: {
        choices: [],
        saved_token: null,
        unavailable: true,
        restart_required: false,
        active_name: null,
      },
    });
    await openSettingsPage("performance", "pt");
    const picker = screen.getByRole("combobox", {
      name: pt["settings.gpuDevice.label"],
    });
    assert.equal((picker as HTMLSelectElement).value, "unavailable");
    await user.selectOptions(picker, "");
    await settle();
    assert.deepEqual(savedGpuTokens, [null]);
  });

  test("legacy_webgpu_pack_offers_only_automatic_selection", async () => {
    await mountSettings();
    await openSettingsPage("performance");
    assert.equal(
      screen.queryByRole("combobox", { name: en["settings.gpuDevice.label"] }),
      null,
    );
  });

  // SPEC-0014-R103
  test("speed_test_uses_compact_result_and_opens_provider_details", async () => {
    const report: ProviderBenchmarkReport = {
      winner: "web_gpu",
      weighted_speedup: 3.4,
      elapsed_ms: 900,
      embedder_winners: { query: "cpu", indexing: "web_gpu" },
      gpu_device: RTX_3090,
      routing: SAMPLE_ROUTING,
      components: [
        {
          component: "embedder",
          weight: 0.8,
          cpu: { median_ms: 340, samples: 5, capped: false },
          webgpu: { median_ms: 100, samples: 5, capped: false },
          speedup_ratio: 3.4,
          winner: "web_gpu",
          model_id: "bekko-a8m",
        },
        {
          component: "ocr",
          weight: 0.2,
          cpu: { median_ms: 112, samples: 5, capped: false },
          webgpu: { median_ms: 100, samples: 5, capped: false },
          speedup_ratio: 1.12,
          winner: "web_gpu",
          model_id: "ppocrv6-tiny",
        },
      ],
    };

    const user = userEvent.setup();
    const { fake } = await mountSettings("en", { benchmarkReport: report });
    await openSettingsPage("performance");

    const button = screen.getByRole("button", {
      name: en["settings.benchmark.action"],
    });
    await user.click(button);
    await settle();

    assert.ok(screen.getByText(/GPU tested: NVIDIA GeForce RTX 3090/));
    assert.equal(screen.queryByText("Query embedding: CPU"), null);
    await user.click(screen.getByRole("button", { name: "View test results" }));
    assert.equal(
      document.activeElement,
      screen.getByRole("heading", { name: "Diagnostics" }),
    );
    assert.equal(
      screen
        .getByRole("button", { name: "Providers and devices" })
        .getAttribute("aria-expanded"),
      "true",
    );

    assert.equal(fake.commands().includes("config_snapshot"), false);

    assert.ok(
      screen.getByText("GPU tested: NVIDIA GeForce RTX 3090"),
      "the tested GPU appears by name",
    );
    assert.ok(
      screen.getByText("Query embedding: CPU"),
      "query embedding CPU target must appear concisely without model ID",
    );
    assert.ok(
      screen.getByText("Indexing embedding: NVIDIA GeForce RTX 3090 +240%"),
      "indexing embedding named GPU target and speedup must appear concisely",
    );
    assert.ok(
      screen.getByText("Reranking: Disabled"),
      "disabled reranker must be stated concisely inline without model ID",
    );
    assert.ok(
      screen.getByText("OCR: NVIDIA GeForce RTX 3090 +12%"),
      "OCR GPU target and speedup must appear concisely",
    );
  });

  // SPEC-0014-R103
  test("speed_test_does_not_name_a_gpu_for_a_cpu_only_report", async () => {
    const user = userEvent.setup();
    await mountSettings("en", {
      benchmarkReport: {
        winner: "cpu",
        weighted_speedup: 0,
        elapsed_ms: 500,
        gpu_device: RTX_3090,
        components: [
          {
            component: "embedder",
            weight: 1,
            cpu: { median_ms: 50, samples: 5, capped: false },
            webgpu: null,
            speedup_ratio: null,
            winner: "cpu",
          },
        ],
      },
    });
    await openSettingsPage("performance");
    await user.click(
      screen.getByRole("button", { name: en["settings.benchmark.action"] }),
    );
    await settle();
    assert.ok(screen.getByText(en["settings.benchmark.result.cpuOnly"]));
    assert.equal(screen.queryByText(/GPU tested/), null);
    await user.click(screen.getByRole("button", { name: "View test results" }));
    assert.equal(screen.queryByText(/GPU tested/), null);
  });

  // SPEC-0014-R104
  test("advanced_diagnostics_renders_all_four_roles_and_multi_gpu_list", async () => {
    const user = userEvent.setup();
    await mountSettings("en", {
      providerDiagnostics: {
        ...diagnostics([]),
        gpus: [RTX_3090, INTEL_IGPU],
        routing: SAMPLE_ROUTING.map((entry) => ({
          ...entry,
          gpu_device: null,
        })),
      },
    });

    await user.click(
      screen.getByRole("button", {
        name: en["settings.navigation.diagnostics"],
      }),
    );
    await user.click(
      screen.getByRole("button", { name: en["settings.navigation.providers"] }),
    );
    await settle();

    const panel = document.getElementById("settings-diagnostics");
    assert.ok(panel, "diagnostics panel must open");

    const routingHeading = within(panel).getByText("Model & device routing");
    assert.ok(routingHeading);
    assert.ok(within(panel).getByText("Query embedding"));
    assert.ok(within(panel).getByText("Indexing embedding"));
    assert.ok(within(panel).getByText("Reranking"));
    assert.ok(within(panel).getByText("OCR"));
    assert.ok(within(panel).getAllByText("bekko-a8m · int8").length >= 2);
    assert.ok(within(panel).getByText("hs-rerank-1 · int8"));
    assert.ok(within(panel).getByText("ppocrv6-tiny · fp32"));

    assert.ok(within(panel).getByText("Detected GPUs"));
    assert.ok(within(panel).getByText("Seeky #0"));
    assert.ok(within(panel).getByText("NVIDIA GeForce RTX 3090"));
    assert.ok(within(panel).getByText("Discrete"));
    assert.equal(within(panel).queryByText("Selected for WebGPU"), null);
    assert.ok(within(panel).getAllByText("WebGPU").length > 0);
    assert.ok(within(panel).getByText("Seeky #1"));
    assert.ok(within(panel).getByText("Intel(R) UHD Graphics 770"));
    assert.ok(within(panel).getByText("Integrated"));
  });

  // SPEC-0007-R78
  test("advanced_diagnostics_shows_the_share_on_efficient_cores_when_there_is_one", async () => {
    const user = userEvent.setup();
    for (const [locale, catalog] of [
      ["en", en],
      ["pt", pt],
    ] as const) {
      for (const share of [92, undefined]) {
        await mountSettings(locale, {
          providerDiagnostics: {
            ...diagnostics([]),
            routing: SAMPLE_ROUTING,
            efficient_core_share_percent: share,
          },
        });
        await user.click(
          screen.getByRole("button", {
            name: catalog["settings.navigation.diagnostics"],
          }),
        );
        await user.click(
          screen.getByRole("button", {
            name: catalog["settings.navigation.providers"],
          }),
        );
        await settle();
        const label = screen.queryByText(
          catalog["settings.diagnostics.efficientCores"],
        );
        if (share === undefined) {
          assert.equal(label, null, locale);
        } else {
          assert.equal(label?.nextElementSibling?.textContent, "92%", locale);
        }
        resetDom();
      }
    }
  });

  // SPEC-0014-R104
  test("advanced_diagnostics_marks_the_adapter_reported_for_an_active_role", async () => {
    const user = userEvent.setup();
    await mountSettings("en", {
      providerDiagnostics: {
        ...diagnostics([]),
        gpus: [RTX_3090, INTEL_IGPU],
        routing: SAMPLE_ROUTING.map((entry) =>
          entry.role === "indexing_embedding"
            ? { ...entry, gpu_device: INTEL_IGPU }
            : { ...entry, gpu_device: null },
        ),
      },
    });
    await user.click(
      screen.getByRole("button", {
        name: en["settings.navigation.diagnostics"],
      }),
    );
    await user.click(
      screen.getByRole("button", { name: en["settings.navigation.providers"] }),
    );
    const selected = screen.getByText("Selected for WebGPU").closest("li");
    assert.ok(selected);
    assert.ok(within(selected).getByText("Intel(R) UHD Graphics 770"));
  });

  // SPEC-0014-R104, SPEC-0012-R62
  test("advanced_diagnostics_does_not_match_independent_linux_inventory_and_vulkan_lists", async () => {
    const linuxRuntime = {
      ...RTX_3090,
      device_name: "llvmpipe: Mesa 25.0.7",
    };
    const linuxOsInventory = {
      ...RTX_3090,
      device_name: "Nvidia GPU (2204)",
    };
    const user = userEvent.setup();
    await mountSettings("en", {
      providerDiagnostics: {
        ...diagnostics([]),
        gpus: [linuxOsInventory],
        routing: SAMPLE_ROUTING.map((entry) =>
          entry.role === "query_embedding"
            ? { ...entry, gpu_device: linuxRuntime }
            : { ...entry, gpu_device: null },
        ),
      },
    });
    await user.click(
      screen.getByRole("button", {
        name: en["settings.navigation.diagnostics"],
      }),
    );
    await user.click(
      screen.getByRole("button", { name: en["settings.navigation.providers"] }),
    );
    assert.equal(screen.queryByText("Selected for WebGPU"), null);
  });

  // SPEC-0014-R104
  test("advanced_diagnostics_reports_disabled_reranker_and_ocr_explicitly", async () => {
    const user = userEvent.setup();
    await mountSettings("en", {
      providerDiagnostics: {
        ...diagnostics([]),
        gpus: [],
        routing: [
          SAMPLE_ROUTING[0],
          SAMPLE_ROUTING[1],
          {
            role: "reranking",
            status: "not_installed",
            model_id: null,
            variant_id: null,
            provider: null,
            gpu_device: null,
          },
          {
            role: "ocr",
            status: "disabled",
            model_id: "ppocrv6-tiny",
            variant_id: "fp32",
            provider: null,
            gpu_device: null,
          },
        ],
      },
    });

    await user.click(
      screen.getByRole("button", {
        name: en["settings.navigation.diagnostics"],
      }),
    );
    await user.click(
      screen.getByRole("button", { name: en["settings.navigation.providers"] }),
    );
    await settle();

    const panel = document.getElementById("settings-diagnostics");
    assert.ok(panel);
    assert.ok(within(panel).getByText("Not installed"));
    assert.ok(within(panel).getByText("Disabled"));
  });

  // SPEC-0014-R103, SPEC-0014-R104
  test("provider_routing_labels_match_en_and_pt_catalogs", () => {
    const requiredKeys = [
      "settings.diagnostics.routingTitle",
      "settings.diagnostics.routingRole",
      "settings.diagnostics.routingStatus",
      "settings.diagnostics.routingModel",
      "settings.diagnostics.routingDevice",
      "settings.diagnostics.role.queryEmbedding",
      "settings.diagnostics.role.indexingEmbedding",
      "settings.diagnostics.role.reranking",
      "settings.diagnostics.role.ocr",
      "settings.diagnostics.status.active",
      "settings.diagnostics.status.ready",
      "settings.diagnostics.status.disabled",
      "settings.diagnostics.status.notInstalled",
      "settings.diagnostics.gpusTitle",
      "settings.diagnostics.gpu.discrete",
      "settings.diagnostics.gpu.integrated",
      "settings.diagnostics.gpu.defaultWebGpu",
      "settings.diagnostics.gpu.index",
      "settings.benchmark.gpuTested",
      "settings.benchmark.routingActive",
      "settings.benchmark.routingActiveNoModel",
      "settings.benchmark.routingInactive",
      "settings.benchmark.routingInactiveNoModel",
    ] as const;

    for (const key of requiredKeys) {
      assert.equal(typeof en[key], "string", `missing en key ${key}`);
      assert.equal(typeof pt[key], "string", `missing pt key ${key}`);
      assert.ok(en[key].length > 0, `empty en key ${key}`);
      assert.ok(pt[key].length > 0, `empty pt key ${key}`);
    }
  });
});

// SPEC-0014-R104, plan S6.2: **Model & device routing** states the engine's
// current routing, so the controller re-reads the provider diagnostics after
// every action that changes it, and every time the disclosure opens — not once
// at startup (the defect: "Reranking: DISABLED" stayed on screen while
// reranking ran).
describe("Advanced diagnostics live routing refresh (SPEC-0014-R104)", () => {
  /** Lets every pending IPC promise settle (the controller never blocks). */
  async function flush(): Promise<void> {
    for (let step = 0; step < 12; step += 1) await Promise.resolve();
  }

  function routingReads(fake: ReturnType<typeof fakeDesktopTransport>): number {
    return fake
      .commands()
      .filter((command) => command === "get_provider_diagnostics").length;
  }

  function withReranking(status: ComponentStatus): ProviderDiagnostics {
    return {
      ...diagnostics([]),
      gpus: [],
      routing: [
        { ...SAMPLE_ROUTING[0] },
        { ...SAMPLE_ROUTING[1] },
        { ...SAMPLE_ROUTING[2], status },
        { ...SAMPLE_ROUTING[3] },
      ],
    };
  }

  test("settings_controller_refreshes_routing_on_rerank_ocr_policy_and_diagnostics_open", async () => {
    const fake = fakeDesktopTransport({
      providerDiagnostics: withReranking("disabled"),
      rerankingEnabled: false,
      ocrEnabled: true,
    });
    const controller = createSettingsController(
      createDesktopApi(fake.transport),
    );
    controller.start();
    await flush();
    assert.equal(routingReads(fake), 1, "the startup read is the first one");

    await controller.setRerankingEnabled(true);
    await flush();
    assert.equal(routingReads(fake), 2, "enabling reranking re-reads routing");

    await controller.setOcrEnabled(false);
    await flush();
    assert.equal(routingReads(fake), 3, "changing OCR re-reads routing");

    await controller.setPolicy("webgpu");
    await flush();
    assert.equal(routingReads(fake), 4, "changing the policy re-reads routing");

    await controller.setUseGpuForBackgroundIndexing(false);
    await flush();
    assert.equal(
      routingReads(fake),
      5,
      "the background-indexing GPU switch re-reads routing",
    );

    await controller.installWebgpuPack();
    await flush();
    assert.equal(routingReads(fake), 6, "installing a pack re-reads routing");

    await controller.removeWebgpuPack();
    await flush();
    assert.equal(routingReads(fake), 7, "removing a pack re-reads routing");

    await controller.installRerankerPack();
    await flush();
    assert.equal(
      routingReads(fake),
      8,
      "installing the reranker pack re-reads routing",
    );

    await controller.openDiagnostics();
    await flush();
    await controller.openDiagnostics();
    await flush();
    assert.equal(
      routingReads(fake),
      10,
      "each expansion of Advanced diagnostics re-reads routing",
    );
  });

  test("a_failed_routing_read_keeps_the_last_rows_and_reports_the_error", async () => {
    const fake = fakeDesktopTransport({
      providerDiagnostics: withReranking("active"),
      rerankingEnabled: false,
    });
    const controller = createSettingsController(
      createDesktopApi(fake.transport),
    );
    controller.start();
    await flush();
    const before = controller.getState().diagnostics;
    assert.equal(before?.routing?.length, 4);

    fake.failNext("get_provider_diagnostics", new Error("unavailable"));
    await controller.setRerankingEnabled(true);
    await flush();

    const after = controller.getState();
    assert.equal(
      after.diagnostics?.routing,
      before?.routing,
      "a failed read leaves the last routing visible",
    );
    assert.equal(
      after.diagnosticsError,
      "errors.settings.diagnostics",
      "and states the failure instead of throwing",
    );
  });

  test("mergeProviderDiagnostics_preserves_measured_for_current_fingerprint", () => {
    for (const schemaVersion of [1, 2] as const) {
      const base = (measured?: boolean): ProviderDiagnostics => ({
        schema_version: schemaVersion,
        ...(schemaVersion === 2 ? { first_seq: 0 } : {}),
        events: [],
        ...(measured !== undefined
          ? { measured_for_current_fingerprint: measured }
          : {}),
      });

      const currentTrue = base(true);
      const currentFalse = base(false);
      const channelPush = base(undefined);

      assert.equal(
        mergeProviderDiagnostics(currentTrue, channelPush)
          .measured_for_current_fingerprint,
        true,
        `schema ${schemaVersion}: channel push without field preserves true`,
      );
      assert.equal(
        mergeProviderDiagnostics(currentFalse, channelPush)
          .measured_for_current_fingerprint,
        false,
        `schema ${schemaVersion}: channel push without field preserves false`,
      );
      assert.equal(
        mergeProviderDiagnostics(currentTrue, base(false))
          .measured_for_current_fingerprint,
        false,
        `schema ${schemaVersion}: incoming false overrides true`,
      );
      assert.equal(
        mergeProviderDiagnostics(currentFalse, base(true))
          .measured_for_current_fingerprint,
        true,
        `schema ${schemaVersion}: incoming true overrides false`,
      );
    }
  });

  test("mergeProviderDiagnostics_keeps_the_share_on_efficient_cores_until_the_next_read", () => {
    const read: ProviderDiagnostics = {
      ...diagnostics([]),
      routing: SAMPLE_ROUTING,
      efficient_core_share_percent: 92,
    };
    const pushed = mergeProviderDiagnostics(read, diagnostics([]));
    assert.equal(pushed.efficient_core_share_percent, 92);
    // A later read without it means that there is no share any more.
    const next = mergeProviderDiagnostics(pushed, {
      ...diagnostics([]),
      routing: SAMPLE_ROUTING,
    });
    assert.equal(next.efficient_core_share_percent, undefined);
  });

  test("settings_controller_ignores_stale_out_of_order_diagnostics_and_refreshes_after_benchmark", async () => {
    const fake = fakeDesktopTransport({
      providerDiagnostics: withReranking("disabled"),
    });
    const baseApi = createDesktopApi(fake.transport);

    type Deferred<T> = {
      promise: Promise<T>;
      resolve: (value: T) => void;
    };
    const deferred = <T>(): Deferred<T> => {
      let resolve!: (value: T) => void;
      const promise = new Promise<T>((res) => {
        resolve = res;
      });
      return { promise, resolve };
    };

    const firstReply = deferred<ProviderDiagnostics>();
    const secondReply = deferred<ProviderDiagnostics>();
    let diagCalls = 0;
    let nextDiag: ProviderDiagnostics = {
      ...withReranking("active"),
      gpus: [RTX_3090],
      measured_for_current_fingerprint: true,
    };
    let discardCalls = 0;

    const report: ProviderBenchmarkReport = {
      winner: "web_gpu",
      weighted_speedup: 2.5,
      elapsed_ms: 400,
      routing: SAMPLE_ROUTING,
      components: [],
    };

    const api = {
      ...baseApi,
      getProviderDiagnostics: async (): Promise<ProviderDiagnostics> => {
        diagCalls += 1;
        if (diagCalls === 1) return firstReply.promise;
        if (diagCalls === 2) return secondReply.promise;
        return nextDiag;
      },
      benchmarkProviders: async (): Promise<ProviderBenchmarkReport> => report,
      discardCalibration: async (): Promise<void> => {
        discardCalls += 1;
      },
    };

    const controller = createSettingsController(api);

    // 1. Out-of-order replies: resolve the newer call first, then the older one.
    const slow = controller.refreshRouting();
    const fast = controller.refreshRouting();

    secondReply.resolve({
      ...withReranking("active"),
      measured_for_current_fingerprint: true,
    });
    await fast;
    assert.equal(
      controller.getState().diagnostics?.routing?.[2]?.status,
      "active",
    );
    assert.equal(
      controller.getState().diagnostics?.measured_for_current_fingerprint,
      true,
    );

    firstReply.resolve({
      ...withReranking("disabled"),
      measured_for_current_fingerprint: false,
    });
    await slow;
    assert.equal(
      controller.getState().diagnostics?.routing?.[2]?.status,
      "active",
      "stale out-of-order diagnostics reply must not overwrite newer state",
    );
    assert.equal(
      controller.getState().diagnostics?.measured_for_current_fingerprint,
      true,
      "stale out-of-order diagnostics reply must not overwrite fingerprint flag",
    );

    // 2. runProviderBenchmark refreshes full diagnostics (including when diagnostics was null).
    const freshController = createSettingsController({
      ...baseApi,
      getProviderDiagnostics: async () => nextDiag,
      benchmarkProviders: async () => report,
      discardCalibration: async () => {
        discardCalls += 1;
      },
    });
    assert.equal(freshController.getState().diagnostics, null);
    await freshController.runProviderBenchmark();
    assert.equal(freshController.getState().benchmarkReport, report);
    assert.equal(freshController.getState().diagnostics?.gpus?.length, 1);
    assert.equal(
      freshController.getState().diagnostics?.measured_for_current_fingerprint,
      true,
    );

    // 3. discardCalibration calls api.discardCalibration, clears benchmark state, and refreshes diagnostics.
    nextDiag = {
      ...withReranking("disabled"),
      gpus: [RTX_3090],
      measured_for_current_fingerprint: false,
    };
    await freshController.discardCalibration();
    assert.equal(discardCalls, 1);
    assert.equal(freshController.getState().benchmarkReport, null);
    assert.equal(freshController.getState().benchmarkError, null);
    assert.equal(
      freshController.getState().diagnostics?.measured_for_current_fingerprint,
      false,
    );
    assert.equal(
      freshController.getState().diagnostics?.routing?.[2]?.status,
      "disabled",
    );
  });
});
