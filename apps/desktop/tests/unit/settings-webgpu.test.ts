// The WP-7.12 pack surface (SPEC-0014 R80, R82, R85, R86).
//
// Component tests render the real `SettingsView` over the fake transport
// (§4.14): no Tauri global is stubbed, no engine starts, no GPU is touched.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { backendNotice } from "../../src/app/viewModel.ts";
import { createElement } from "react";
import { act, fireEvent, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

import { createDesktopApi } from "../../src/api/desktop.ts";
import type {
  CapabilitiesProjection,
  ComponentBenchmarkResult,
  ComponentRoutingEntry,
  ProviderKind,
} from "../../src/api/types.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import { createSettingsController } from "../../src/settings/controller.ts";
import { refusalKey } from "../../src/settings/diagnostics.ts";
import { packEntries } from "../../src/settings/packs.ts";
import {
  benchmarkComponentChip,
  policyOptions,
  selectedPolicy,
} from "../../src/settings/providers.ts";
import { SettingsView } from "../../src/settings/SettingsView.tsx";
import type { Status } from "../../src/types.ts";
import {
  defaultCapabilities,
  defaultHealthView,
  defaultStatus,
  fakeDesktopTransport,
  type FakeTransportOptions,
} from "./desktop-fixtures.ts";
import { renderApp, resetApp, settle as settleApp } from "../support/app.tsx";
import { renderLocalized, resetDom } from "../support/render.tsx";
import { openSettingsPage } from "../support/settings.ts";

const WEBGPU_PACK = {
  id: "ep/webgpu/0.6.0-windows-x64",
  kind: "webgpu",
  bytes: 20_000_000,
  installed_bytes: 20_000_000,
  spdx: "MIT",
  installed: false,
} as const;

/** The routing after a load: where searches and indexing run. */
function routing(
  search: ProviderKind,
  indexing: ProviderKind,
): ComponentRoutingEntry[] {
  const entry = (
    role: ComponentRoutingEntry["role"],
    kind: ProviderKind,
  ): ComponentRoutingEntry => ({
    role,
    status: "active",
    provider: { kind, supplier: "native", device_index: 0 },
  });
  return [
    entry("query_embedding", search),
    entry("indexing_embedding", indexing),
  ];
}

function settingsStatus(overrides: Partial<Status> = {}): Status {
  return defaultStatus({
    engine: {
      backend: "cpu",
      model: "fake-embedder",
      device: "CPU",
      detail: "q8",
    },
    counts: { documents: 7, chunks: 11, roots: 2, embeddings: 13 },
    available_backends: ["cpu"],
    ...overrides,
  });
}

/** A capabilities projection naming only what the test asks for. */
function withPacks(
  packs: CapabilitiesProjection["packs"],
): CapabilitiesProjection {
  return { capabilities: defaultCapabilities(), packs: [...packs] };
}

async function settle(): Promise<void> {
  await act(async () => {
    for (let step = 0; step < 12; step += 1) await Promise.resolve();
  });
}

async function mountSettings(
  locale: "en" | "pt" = "en",
  options: FakeTransportOptions = {},
) {
  const fake = fakeDesktopTransport(options);
  const controller = createSettingsController(createDesktopApi(fake.transport));
  const chosen: string[] = [];
  const statusRefreshes = { count: 0 };
  const status = options.status ?? settingsStatus();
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
      onChoosePolicy: (policy: string) => chosen.push(policy),
      onRefreshStatus: () => {
        statusRefreshes.count += 1;
      },
    }),
    locale,
  );
  await settle();
  return { fake, controller, chosen, status, view, statusRefreshes };
}

function packRow(): HTMLElement {
  const row = document.querySelector<HTMLElement>(".pack-row");
  assert.ok(row instanceof HTMLElement, "the pack row is rendered");
  return row;
}

/** Every key present in a catalog, `plural` objects flattened to their keys. */
function catalogKeys(catalog: Record<string, unknown>): string[] {
  return Object.keys(catalog);
}

describe("WebGPU pack row (SPEC-0014 R80)", () => {
  afterEach(resetDom);

  // R80: the row exists only where the engine's hardware profile offers the
  // pack; the desktop renders exactly the pack the projection names.
  test("webgpu_pack_row_shown_only_on_supported_platform_with_gpu", async () => {
    // No GPU or an unsupported platform: the engine names no pack.
    assert.deepEqual(packEntries(null), []);
    assert.deepEqual(packEntries([]), []);
    const { view } = await mountSettings("en", {
      capabilities: withPacks([]),
    });
    await openSettingsPage("packs");
    assert.equal(
      screen.queryByText(en["settings.packs.webgpu.title"]),
      null,
      "no pack row without an offered pack",
    );
    assert.equal(document.querySelectorAll(".pack-row").length, 0);
    view.unmount();

    await mountSettings("en", { capabilities: withPacks([WEBGPU_PACK]) });
    await openSettingsPage("packs");
    assert.ok(screen.getByText(en["settings.packs.webgpu.title"]));
    assert.ok(screen.getByText(en["settings.packs.webgpu.action.install"]));
  });

  // R80: before installation the row shows the formatted download size, the
  // SPDX `MIT` licence, and a plain statement that results do not change.
  test("webgpu_pack_row_shows_size_mit_and_no_result_change", async () => {
    const entries = packEntries([WEBGPU_PACK]);
    assert.equal(entries.length, 1);
    assert.equal(entries[0]?.bytes, WEBGPU_PACK.bytes);
    assert.equal(entries[0]?.spdx, "MIT");
    assert.equal(
      entries[0]?.description,
      "settings.packs.webgpu.description",
      "the model-neutral statement is part of the entry",
    );

    await mountSettings("en", { capabilities: withPacks([WEBGPU_PACK]) });
    await openSettingsPage("packs");
    const row = packRow();
    assert.ok(within(row).getByText("MIT"), "the SPDX licence is shown");
    assert.ok(
      within(row).getByText(en["settings.packs.webgpu.description"]),
      "the no-result-change statement is shown",
    );
    // Both download size and installed size are formatted from engine bytes (R80).
    assert.ok(
      within(row).getByText(/Download size:/i),
      "formatted download size is shown before installation",
    );
    assert.ok(
      within(row).getByText(/Installed size:/i),
      "formatted installed size is shown before installation",
    );
    assert.equal(
      within(row).queryByText(en["settings.packs.webgpu.installedSize"], {
        exact: false,
      }),
      null,
      "no installed size is claimed before installation",
    );
  });

  // R80: there is no vendor terms checkbox and no acceptance step for the pack.
  test("webgpu_pack_row_has_no_vendor_terms_gate", async () => {
    await mountSettings("en", { capabilities: withPacks([WEBGPU_PACK]) });
    await openSettingsPage("packs");
    const row = packRow();
    assert.equal(row.querySelectorAll('input[type="checkbox"]').length, 0);
    assert.equal(row.querySelectorAll("input").length, 0);
    assert.equal(
      row.querySelectorAll('input[type="radio"]').length,
      0,
      "no acceptance control of any kind",
    );
    const labels = Array.from(row.querySelectorAll("button")).map(
      (button) => button.textContent ?? "",
    );
    assert.deepEqual(labels, [en["settings.packs.webgpu.action.install"]]);
    assert.equal(
      /accept|agree|terms|licen[cs]e agreement/i.test(row.textContent ?? ""),
      false,
      "the row asks for no acceptance",
    );
  });
});

describe("provider override (SPEC-0014 R82)", () => {
  afterEach(resetDom);

  test("auto_toast_confirms_the_policy_when_the_query_probe_returns_cpu", () => {
    const cpu = { backend: "CPU", device: "ONNX Runtime · cpu" };
    assert.equal(backendNotice("auto", cpu).key, "settings.backend.noticeAuto");
    assert.equal(backendNotice("cpu", cpu).key, "settings.backend.noticeReady");
  });

  // Each task has its own provider, so the notice names both (SPEC-0012-R69).
  test("webgpu_notice_says_where_each_task_runs", () => {
    const cpu = { backend: "CPU", device: "ONNX Runtime · cpu" };
    const on = (search: ProviderKind, indexing: ProviderKind) =>
      backendNotice("webgpu", cpu, routing(search, indexing)).key;
    assert.equal(on("webgpu", "webgpu"), "settings.backend.noticeWebgpu.both");
    assert.equal(on("cpu", "webgpu"), "settings.backend.noticeWebgpu.indexing");
    assert.equal(on("webgpu", "cpu"), "settings.backend.noticeWebgpu.search");
    assert.equal(on("cpu", "cpu"), "settings.backend.noticeWebgpu.none");
    for (const unknown of [undefined, [], routing("cpu", "webgpu").slice(1)]) {
      assert.equal(
        backendNotice("webgpu", cpu, unknown).key,
        "settings.backend.noticeWebgpu.selected",
      );
    }
  });

  test("choosing_webgpu_never_answers_that_the_cpu_is_ready", async () => {
    const texts = {
      en: /^WebGPU ready · Indexing runs on the GPU\. Searches stay on the CPU/,
      pt: /^WebGPU pronto · A indexação usa a GPU\. As buscas ficam na CPU/,
    };
    for (const locale of ["en", "pt"] as const) {
      const { fake } = renderApp(locale, {
        status: settingsStatus({ available_backends: ["cpu", "webgpu"] }),
        capabilities: withPacks([{ ...WEBGPU_PACK, installed: true }]),
        providerDiagnostics: {
          schema_version: 2,
          first_seq: 0,
          events: [],
          routing: routing("cpu", "webgpu"),
        },
      });
      fake.setReply("probe_backend", {
        backend: "CPU",
        device: "ONNX Runtime · cpu",
        model: "fake-embedder",
      });
      await settleApp();
      fireEvent.click(
        screen.getByRole("button", {
          name: { en, pt }[locale]["nav.settings"],
        }),
      );
      await settleApp();
      await openSettingsPage("performance", locale);
      fireEvent.click(screen.getByRole("button", { name: /^WebGPU/ }));
      await settleApp();
      assert.match(
        document.querySelector(".toast p")?.textContent ?? "",
        texts[locale],
      );
      resetApp();
    }
  });

  test("speed_test_explains_missing_models_in_an_alert", async () => {
    const { fake } = await mountSettings("en", {
      status: settingsStatus({ available_backends: ["cpu", "webgpu"] }),
      capabilities: withPacks([{ ...WEBGPU_PACK, installed: true }]),
    });
    await openSettingsPage("performance");
    fake.failNext("benchmark_providers", "model_unavailable");
    await userEvent
      .setup()
      .click(
        screen.getByRole("button", { name: en["settings.benchmark.action"] }),
      );
    assert.equal(
      (await screen.findByRole("alert")).textContent,
      en["settings.benchmark.errorModel"],
    );
  });

  test("provider_report_shows_independent_embedder_workload_winners", async () => {
    const { fake } = await mountSettings("pt", {
      status: settingsStatus({ available_backends: ["cpu", "webgpu"] }),
      capabilities: withPacks([{ ...WEBGPU_PACK, installed: true }]),
    });
    await openSettingsPage("performance", "pt");
    fake.setReply("benchmark_providers", {
      winner: "web_gpu",
      weighted_speedup: 1.5,
      components: [],
      elapsed_ms: 100,
      embedder_winners: { query: "cpu", indexing: "web_gpu" },
    });
    await userEvent.setup().click(
      screen.getByRole("button", {
        name: pt["settings.benchmark.action"],
      }),
    );
    await userEvent.click(
      await screen.findByRole("button", {
        name: pt["settings.navigation.viewSpeedTest"],
      }),
    );
    assert.ok(await screen.findByText(/Busca: CPU · Indexação: WebGPU/));
  });

  // R58: the breakdown chip reads the engine's per-component verdict, so an
  // interquartile tie reads "about the same" even when the medians differ.
  test("benchmark_component_chip_reads_the_engine_winner", () => {
    const base: Omit<ComponentBenchmarkResult, "winner"> = {
      component: "embedder",
      weight: 1,
      cpu: {
        median_ms: 100,
        spread: { p25: 90, p75: 110 },
        samples: 5,
        capped: false,
      },
      webgpu: {
        median_ms: 80,
        spread: { p25: 60, p75: 95 },
        samples: 5,
        capped: false,
      },
      speedup_ratio: 1.25,
    };
    assert.equal(
      benchmarkComponentChip({ ...base, winner: "tie" }).statusKey,
      "settings.benchmark.component.tie",
    );
    assert.equal(
      benchmarkComponentChip({ ...base, winner: "web_gpu" }).statusKey,
      "settings.benchmark.component.gpuFaster",
    );
    assert.equal(
      benchmarkComponentChip({ ...base, winner: "cpu" }).statusKey,
      "settings.benchmark.component.cpuFaster",
    );
    assert.equal(
      benchmarkComponentChip({
        ...base,
        webgpu: null,
        speedup_ratio: null,
        winner: "cpu",
      }).statusKey,
      "settings.benchmark.component.cpuOnly",
    );
  });

  test("provider_report_keeps_cpu_only_headline_when_gpu_failed_to_run", async () => {
    const { fake } = await mountSettings("en", {
      status: settingsStatus({ available_backends: ["cpu", "webgpu"] }),
      capabilities: withPacks([{ ...WEBGPU_PACK, installed: true }]),
    });
    await openSettingsPage("performance");
    fake.setReply("benchmark_providers", {
      winner: "cpu",
      weighted_speedup: 0,
      components: [],
      elapsed_ms: 100,
      embedder_winners: { query: "cpu", indexing: "cpu" },
    });
    await userEvent.setup().click(
      screen.getByRole("button", {
        name: en["settings.benchmark.action"],
      }),
    );
    assert.ok(await screen.findByText(en["settings.benchmark.result.cpuOnly"]));
  });

  // R82: `WebGPU` is a selectable override only when the engine offers it —
  // that is, with the pack installed and a supported GPU present.
  test("provider_override_includes_webgpu_only_when_pack_installed", async () => {
    const withoutPack = policyOptions(["cpu"]);
    const webgpuWithout = withoutPack.find((option) => option.id === "webgpu");
    assert.ok(webgpuWithout, "the option keeps its place in the list");
    assert.equal(
      webgpuWithout.available,
      false,
      "WebGPU is not selectable without the pack",
    );

    const withPack = policyOptions(["cpu", "webgpu"]);
    assert.equal(
      withPack.find((option) => option.id === "webgpu")?.available,
      true,
    );

    await mountSettings("en", { capabilities: withPacks([]) });
    await openSettingsPage("performance");
    const disabled = screen.getByRole("button", {
      name: new RegExp(en["settings.backend.webgpu.label"]),
    });
    assert.equal(disabled.hasAttribute("disabled"), true);
    assert.ok(
      screen.getAllByText(en["settings.backend.unavailable"]).length > 0,
    );
  });

  // R82, SPEC-0012-R12: switching the policy applies to new sessions without
  // a restart notice.
  test("provider_override_switches_without_restart_notice", async () => {
    const { chosen } = await mountSettings("en", {
      status: settingsStatus({ available_backends: ["cpu", "webgpu"] }),
      capabilities: withPacks([{ ...WEBGPU_PACK, installed: true }]),
    });
    await openSettingsPage("performance");
    assert.equal(selectedPolicy("webgpu"), "webgpu");
    const button = screen.getByRole("button", {
      name: new RegExp(en["settings.backend.webgpu.label"]),
    });
    assert.equal(button.hasAttribute("disabled"), false);
    await userEvent.setup().click(button);
    await settle();
    assert.ok(
      chosen.includes("webgpu"),
      "the switch dispatches the policy intent",
    );
    assert.equal(
      screen.queryByText(/restart/i),
      null,
      "a policy change needs no restart notice",
    );
  });
});

describe("localized WebGPU messages (SPEC-0014 R85, R86)", () => {
  afterEach(resetDom);

  // R85: every WebGPU refusal and pack error has an en/pt message that names
  // the condition and a next step, with no raw engine string or path.
  test("webgpu_refusals_and_pack_errors_have_localized_en_pt_keys", () => {
    const refusals = [
      "not_present",
      "driver_unsupported",
      "not_provisioned",
      "parity_failed",
      "power_policy",
      "budget_exceeded",
      "not_faster_than_cpu",
      "load_failed",
      "licence_refused",
    ] as const;
    const packErrors = [
      "provisioning.error.webgpuPackUnavailable",
      "provisioning.error.webgpuPackIncomplete",
      "provisioning.error.insufficientSpace",
      "provisioning.error.checksumMismatch",
      "provisioning.error.offline",
    ] as const;

    for (const reason of refusals) {
      const key = refusalKey(reason);
      for (const [name, catalog] of [
        ["en", en],
        ["pt", pt],
      ] as const) {
        const message = (catalog as Record<string, string>)[key];
        assert.equal(
          typeof message,
          "string",
          `${name} catalog has ${key} for ${reason}`,
        );
        assert.ok(message.trim().length > 0, `${name} ${key} is non-empty`);
        assert.equal(
          /[\\/]|::|[A-Z]:|NotPresent|NotProvisioned|IO error|panicked/.test(
            message,
          ),
          false,
          `${name} ${key} exposes no raw error or path`,
        );
        assert.equal(
          /\bcuda\b/i.test(message),
          false,
          `${name} ${key} names no retired CUDA variant`,
        );
      }
    }

    for (const key of packErrors) {
      for (const [name, catalog] of [
        ["en", en],
        ["pt", pt],
      ] as const) {
        const message = (catalog as Record<string, string>)[key];
        assert.equal(typeof message, "string", `${name} catalog has ${key}`);
        assert.ok(message.trim().length > 0, `${name} ${key} is non-empty`);
        assert.equal(
          /[\\/]|::|[A-Z]:/.test(message),
          false,
          `${name} ${key} exposes no path`,
        );
      }
    }

    // The two messages that carry the actionable next step R85 names.
    assert.match(
      en["settings.provider.refusal.driverUnsupported"],
      /update your driver/i,
    );
    assert.match(
      en["provisioning.error.webgpuPackUnavailable"],
      /will use the cpu/i,
    );
    assert.ok(
      pt["settings.provider.refusal.driverUnsupported"].length > 0 &&
        pt["settings.provider.refusal.driverUnsupported"] !==
          en["settings.provider.refusal.driverUnsupported"],
      "pt is translated, not copied",
    );
  });

  // R86: the PoC CUDA and FP16 Gety copy is retired and the model-neutral
  // WebGPU pack strings of §4.16 are present in both catalogs.
  test("poc_cuda_and_fp16_gety_strings_are_retired", () => {
    for (const [name, catalog] of [
      ["en", en],
      ["pt", pt],
    ] as const) {
      const keys = catalogKeys(catalog);
      for (const retired of [
        "settings.backend.cuda.label",
        "settings.backend.cuda.detail",
        "settings.backend.cuda.description",
      ]) {
        assert.equal(
          keys.includes(retired),
          false,
          `${name} still has ${retired}`,
        );
      }
      const text = JSON.stringify(catalog);
      for (const banned of [
        "FP16",
        "fp16 Gety",
        "Gety",
        "uint8 ONNX export",
        "cuda_frozen",
        "CUDA",
      ]) {
        assert.equal(
          text.includes(banned),
          false,
          `${name} catalog still contains \`${banned}\``,
        );
      }
      // Model-neutral replacement copy is present, per §4.16.
      for (const required of [
        "settings.packs.webgpu.title",
        "settings.packs.webgpu.description",
        "settings.packs.webgpu.downloadSize",
        "settings.packs.webgpu.installedSize",
        "settings.packs.webgpu.licence",
        "settings.packs.webgpu.notice.restartToCpu",
        "settings.provider.refusal.driverUnsupported",
        "settings.provider.refusal.notPresent",
        "provisioning.error.webgpuPackUnavailable",
        "provisioning.error.webgpuPackIncomplete",
      ]) {
        assert.ok(keys.includes(required), `${name} has ${required}`);
      }
      assert.match(
        catalog["settings.backendNotes.body"],
        /WebGPU/,
        `${name} backend notes describe the shipped GPU path`,
      );
      assert.equal(
        /FP16|Gety|uint8 ONNX export/.test(
          catalog["settings.backendNotes.body"],
        ),
        false,
        `${name} backend notes carry no retired export copy`,
      );
    }
  });
});

/** A WebGPU provider id, engine data (never translated). */
const WEBGPU_PROVIDER = {
  kind: "webgpu",
  supplier: "native",
  device_index: 0,
} as const;

// R85, component row: a driver-unsupported refusal renders the localized
// guidance with its next step, in both locales, and never the raw reason.
test("driver_unsupported_refusal_shows_localized_guidance", async () => {
  for (const [locale, catalog] of [
    ["en", en],
    ["pt", pt],
  ] as const) {
    resetDom();
    await mountSettings(locale, {
      providerDiagnostics: {
        schema_version: 1,
        events: [
          {
            provider_refused: {
              provider: { ...WEBGPU_PROVIDER },
              reason: "driver_unsupported",
            },
          },
        ],
      },
    });
    const user = userEvent.setup();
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
    assert.ok(
      screen.getAllByText(
        catalog["settings.provider.refusal.driverUnsupported"],
      ).length >= 1,
      `${locale} shows the localized guidance`,
    );
    assert.equal(
      screen.queryByText("driver_unsupported"),
      null,
      `${locale} shows no raw reason`,
    );
    assert.match(
      catalog["settings.provider.refusal.driverUnsupported"],
      /driver/i,
      "the message names the condition and the next step",
    );
  }
});

describe("WebGPU pack install, progress, and removal (SPEC-0014 R81)", () => {
  afterEach(resetDom);

  // SPEC-0014-R81: installing streams live received/total progress without
  // blocking the UI.
  test("webgpu_pack_install_shows_progress", async () => {
    let resolveInstall!: (installed: boolean) => void;
    const installPending = new Promise<boolean>((resolve) => {
      resolveInstall = resolve;
    });
    const { fake } = await mountSettings("en", {
      capabilities: withPacks([WEBGPU_PACK]),
    });
    await openSettingsPage("packs");
    fake.setReply("install_webgpu_pack", installPending);

    await userEvent.setup().click(
      screen.getByRole("button", {
        name: en["settings.packs.webgpu.action.install"],
      }),
    );
    await settle();

    // Button shows installing state while in flight.
    assert.ok(screen.getByText(en["settings.packs.webgpu.status.installing"]));

    // Emit byte-level progress over `provisioning-progress`.
    await act(async () => {
      fake.emit("provisioning-progress", {
        operation: "webgpu",
        asset_id: WEBGPU_PACK.id,
        stage: "downloading",
        received: 5 * 1024 ** 2,
        total: 20 * 1024 ** 2,
      });
      fake.emit("provisioning-progress", {
        operation: "first_run",
        asset_id: "embed/other",
        stage: "downloading",
        received: 0,
        total: 100_000_000,
      });
    });
    await settle();
    const progressEl = screen.getByRole("progressbar");
    assert.ok(progressEl, "byte-level progress element is rendered");
    assert.equal(progressEl.getAttribute("aria-valuenow"), "25");
    assert.match(
      progressEl.getAttribute("aria-valuetext") ?? "",
      /5 MB of 20 MB.*25%/,
    );

    // Finish install so no pending promise leaks.
    fake.setReply(
      "get_capabilities",
      withPacks([{ ...WEBGPU_PACK, installed: true }]),
    );
    resolveInstall(true);
    await settle();
    assert.equal(screen.queryByRole("progressbar"), null);
  });

  // SPEC-0014-R81: once installed, the pack is usable at once (SPEC-0012-R39):
  // no restart notice, the shared status is re-read so the WebGPU card follows
  // the engine, and the row offers the Remove action.
  test("webgpu_pack_installed_is_usable_without_restart_and_offers_remove", async () => {
    const { fake, statusRefreshes } = await mountSettings("en", {
      capabilities: withPacks([WEBGPU_PACK]),
    });
    await openSettingsPage("packs");
    fake.setReply(
      "get_capabilities",
      withPacks([{ ...WEBGPU_PACK, installed: true }]),
    );
    await userEvent.setup().click(
      screen.getByRole("button", {
        name: en["settings.packs.webgpu.action.install"],
      }),
    );
    await settle();

    assert.equal(
      screen.queryByText(/restart/i),
      null,
      "installing the pack needs no restart",
    );
    assert.equal(
      statusRefreshes.count,
      1,
      "the status is re-read once so WebGPU is offered without a restart",
    );
    assert.ok(
      screen.getByRole("button", {
        name: en["settings.packs.webgpu.action.remove"],
      }),
      "offers the Remove GPU pack action",
    );
  });

  // SPEC-0014-R81: Remove calls remove_webgpu_pack and shows the restart-to-CPU
  // notice without claiming a reindex is needed.
  test("webgpu_pack_remove_calls_engine_and_shows_restart_notice", async () => {
    const { fake } = await mountSettings("en", {
      capabilities: withPacks([{ ...WEBGPU_PACK, installed: true }]),
    });
    await openSettingsPage("packs");
    fake.setReply("get_capabilities", withPacks([WEBGPU_PACK]));

    await userEvent.setup().click(
      screen.getByRole("button", {
        name: en["settings.packs.webgpu.action.remove"],
      }),
    );
    await settle();

    assert.ok(
      fake.commands().includes("remove_webgpu_pack"),
      "calls remove_webgpu_pack",
    );
    const notice = screen.getByText(
      en["settings.packs.webgpu.notice.restartToCpu"],
    );
    assert.ok(notice, "shows Restart Seeky to return to CPU notice");
    assert.doesNotMatch(
      notice.textContent ?? "",
      /reindex/i,
      "never claims a reindex is needed",
    );
  });
});

describe("Background indexing GPU switch (SPEC-0014 R83)", () => {
  afterEach(resetDom);

  // SPEC-0014-R83: switch is hidden when pack is absent, and is off by default
  // once the WebGPU pack is installed.
  test("background_indexing_gpu_switch_defaults_off_when_installed", async () => {
    const { view } = await mountSettings("en", {
      capabilities: withPacks([WEBGPU_PACK]),
    });
    await openSettingsPage("performance");
    assert.equal(
      screen.queryByRole("switch", {
        name: en["settings.packs.webgpu.backgroundIndexing.label"],
      }),
      null,
      "switch is hidden when WebGPU pack is not installed",
    );
    view.unmount();

    await mountSettings("en", {
      capabilities: withPacks([{ ...WEBGPU_PACK, installed: true }]),
    });
    await openSettingsPage("performance");
    const sw = screen.getByRole("switch", {
      name: en["settings.packs.webgpu.backgroundIndexing.label"],
    });
    assert.equal(
      sw.getAttribute("aria-checked"),
      "false",
      "defaults off once installed",
    );
  });

  // SPEC-0014-R83: toggling persists via set_use_gpu_for_background_indexing
  // and displays the hint with the rule.
  test("background_indexing_gpu_switch_calls_engine_and_explains_the_rule", async () => {
    const { fake } = await mountSettings("en", {
      capabilities: withPacks([{ ...WEBGPU_PACK, installed: true }]),
      useGpuForBackgroundIndexing: false,
    });
    await openSettingsPage("performance");
    assert.ok(
      screen.getByText(en["settings.packs.webgpu.backgroundIndexing.hint"]),
      "explains what happens while the switch is off and on",
    );
    const sw = screen.getByRole("switch", {
      name: en["settings.packs.webgpu.backgroundIndexing.label"],
    });
    await userEvent.setup().click(sw);
    await settle();

    const calls = fake.invocations.filter(
      (call) => call.command === "set_use_gpu_for_background_indexing",
    );
    assert.equal(calls.length, 1);
    assert.deepEqual(calls[0]?.args, { enabled: true });
    assert.equal(sw.getAttribute("aria-checked"), "true");
  });

  // SPEC-0014-R83: a value that cannot be read is nothing known, so it is off.
  test("background_indexing_gpu_switch_is_off_when_the_value_cannot_be_read", async () => {
    const fake = fakeDesktopTransport();
    fake.failNext(
      "get_use_gpu_for_background_indexing",
      new Error("unavailable"),
    );
    const controller = createSettingsController(
      createDesktopApi(fake.transport),
    );
    controller.start();
    await settle();
    assert.equal(controller.getState().useGpuForBackgroundIndexing, false);
  });

  // SPEC-0014-R126: a refused save is not silent.
  test("background_indexing_gpu_switch_shows_an_error_when_it_is_not_saved", async () => {
    for (const [locale, catalog] of [
      ["en", en],
      ["pt", pt],
    ] as const) {
      const { fake, view } = await mountSettings(locale, {
        capabilities: withPacks([{ ...WEBGPU_PACK, installed: true }]),
      });
      await openSettingsPage("performance", locale);
      fake.failNext("set_use_gpu_for_background_indexing", new Error("engine"));
      const sw = screen.getByRole("switch", {
        name: catalog["settings.packs.webgpu.backgroundIndexing.label"],
      });
      await userEvent.setup().click(sw);
      await settle();
      assert.equal(sw.getAttribute("aria-checked"), "false");
      assert.equal(
        screen.getByRole("alert").textContent,
        catalog["errors.settings.backgroundGpu"],
      );

      // Without the pack there is no switch, so there is no error about it.
      fake.setReply("get_capabilities", withPacks([WEBGPU_PACK]));
      await openSettingsPage("packs", locale);
      await userEvent.setup().click(
        screen.getByRole("button", {
          name: catalog["settings.packs.webgpu.action.remove"],
        }),
      );
      await settle();
      await openSettingsPage("performance", locale);
      assert.equal(screen.queryAllByRole("alert").length, 0);
      view.unmount();
    }
  });
});

describe("WebGPU pack offer banner (SPEC-0014 R84)", () => {
  afterEach(resetDom);

  // SPEC-0014-R84: offer banner appears at most once and dismissal persists
  // through dismiss_webgpu_pack_offer.
  test("webgpu_pack_offer_shown_once_and_dismissal_persists", async () => {
    const { fake } = await mountSettings("en", {
      capabilities: withPacks([WEBGPU_PACK]),
      providerDiagnostics: {
        schema_version: 1,
        events: [
          {
            gpu_tier_offered: {
              provider: { ...WEBGPU_PROVIDER },
            },
          },
        ],
      },
    });
    assert.equal(
      document.querySelectorAll(".gpu-offer").length,
      1,
      "at most one offer banner is shown",
    );
    await userEvent
      .setup()
      .click(screen.getByRole("button", { name: en["common.action.dismiss"] }));
    await settle();

    assert.ok(
      fake.commands().includes("dismiss_webgpu_pack_offer"),
      "dismissal persists through dismiss_webgpu_pack_offer",
    );
    assert.equal(document.querySelectorAll(".gpu-offer").length, 0);
  });

  // SPEC-0014-R84: hardware detection / GpuTierOffered never starts a download
  // or install on its own.
  test("webgpu_pack_offer_never_starts_download_directly", async () => {
    const { fake } = await mountSettings("en", {
      capabilities: withPacks([WEBGPU_PACK]),
      providerDiagnostics: {
        schema_version: 1,
        events: [
          {
            gpu_tier_offered: {
              provider: { ...WEBGPU_PROVIDER },
            },
          },
        ],
      },
    });
    assert.equal(
      fake.commands().includes("install_webgpu_pack"),
      false,
      "GpuTierOffered never triggers install_webgpu_pack",
    );
  });
});
