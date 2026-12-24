// WP-7.6 component tests over the fake transport (SPEC-0014 R42-R48, §4.14).
// No test stubs a Tauri global: the real `SettingsView` renders the controller
// built over `createDesktopApi(fakeDesktopTransport())`.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { act, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

import { createDesktopApi } from "../../src/api/desktop.ts";
import type {
  ProvisionCapabilities,
  ThirdPartyNotices,
} from "../../src/api/types.ts";
import { healthView, type HealthView } from "../../src/indexing/status.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import { createSettingsController } from "../../src/settings/controller.ts";
import {
  CODE_INDEXING_DEFAULT,
  codeIndexingView,
} from "../../src/settings/codeIndexing.ts";
import {
  IMAGE_OCR_DEFAULT,
  imageOcrView,
} from "../../src/settings/imageOcr.ts";
import {
  RERANKING_DEFAULT,
  rerankingView,
} from "../../src/settings/reranking.ts";
import { noticesText } from "../../src/settings/notices.ts";
import { policyOptions, selectedPolicy } from "../../src/settings/providers.ts";
import { SettingsView } from "../../src/settings/SettingsView.tsx";
import type { Status } from "../../src/types.ts";
import {
  defaultCapabilities,
  defaultConfigSnapshot,
  defaultHealthView,
  defaultStatus,
  fakeDesktopTransport,
  type FakeTransportOptions,
} from "./desktop-fixtures.ts";
import { sampleHealth, sampleIndexStatus } from "./folders-fixtures.ts";
import {
  CPU,
  diagnostics,
  gpuOffer,
  measuredQuery,
} from "./settings-fixtures.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";
import { openSettingsPage, PAGES } from "../support/settings.ts";

function settingsStatus(overrides: Partial<Status> = {}): Status {
  return defaultStatus({
    engine: {
      backend: "cpu",
      model: "fake-embedder",
      device: "CPU",
      detail: "q8",
    },
    model_root: "/home/ana/.local/share/seeky/models",
    db_path: "/home/ana/.local/share/seeky/index.db",
    counts: { documents: 7, chunks: 11, roots: 2, embeddings: 13 },
    available_backends: ["cpu"],
    ...overrides,
  });
}

async function settle(): Promise<void> {
  await act(async () => {
    for (let step = 0; step < 12; step += 1) await Promise.resolve();
  });
}

function healthRowFiles(label: string): string {
  const term = screen.getByText(label);
  const row = term.closest(".diagnostics-field");
  assert.ok(row instanceof HTMLElement, `row for ${label}`);
  return row.querySelector("dd")?.textContent ?? "";
}

async function mountSettings(
  locale: "en" | "pt" = "en",
  options: FakeTransportOptions = {},
  health: HealthView = defaultHealthView(),
) {
  const fake = fakeDesktopTransport(options);
  const controller = createSettingsController(createDesktopApi(fake.transport));
  const chosen: string[] = [];
  const status = options.status ?? settingsStatus();
  const view = renderLocalized(
    createElement(SettingsView, {
      controller,
      status,
      health,
      preference: "system",
      onPreference: () => undefined,
      themePreference: "system",
      onThemePreference: () => undefined,
      searchLimit: 24,
      onSearchLimitChange: () => undefined,
      probing: null,
      onChoosePolicy: (policy: string) => chosen.push(policy),
    }),
    locale,
  );
  await settle();
  return { fake, controller, chosen, status, view };
}

async function selectPage(name: string): Promise<void> {
  await userEvent.setup().click(screen.getByRole("button", { name }));
}

function disclosure(
  catalog: typeof en | typeof pt,
  section: "index" | "providers" | "configuration",
): HTMLElement {
  const key =
    section === "index"
      ? "settings.index.title"
      : section === "providers"
        ? "settings.navigation.providers"
        : "settings.navigation.configuration";
  return screen.getByRole("button", { name: catalog[key] });
}

async function openDisclosure(
  section: "index" | "providers" | "configuration" = "providers",
  catalog: typeof en | typeof pt = en,
): Promise<void> {
  if (
    !screen.queryByRole("heading", {
      name: catalog["settings.navigation.diagnostics"],
    })
  ) {
    await selectPage(catalog["settings.navigation.diagnostics"]);
  }
  await userEvent.setup().click(disclosure(catalog, section));
  await settle();
}

function healthWithReasons(): HealthView {
  return healthView(
    sampleHealth({ last_indexed_at: 1_700_000_123 }),
    sampleIndexStatus({
      coverage: [
        {
          channel: "text",
          generation: 7,
          active: true,
          files_total: 639,
          files_complete: 506,
          files_partial: 1,
          files_truncated: 3,
          truncated_reasons: [
            { reason: "char_budget", files: 2 },
            { reason: "memory_budget", files: 1 },
          ],
          files_skipped: 132,
          skipped_reasons: [
            { reason: "encrypted", files: 114 },
            { reason: "empty", files: 11 },
            { reason: "image_only", files: 7 },
          ],
          passages_total: 12_602,
          passages_embedded: 12_602,
        },
      ],
    }).coverage,
  );
}

function packList(): HTMLElement {
  const list = document.querySelector(".pack-list");
  assert.ok(list instanceof HTMLElement, "the pack list is rendered");
  return list;
}

const NOTICES: ThirdPartyNotices = {
  format: 1,
  manifest_id: "stable-2026.12.01",
  assets: [
    {
      kind: "asset",
      name: "ocr-pack",
      version: "1.2.3",
      spdx: "Apache-2.0",
      status: "allowed",
      upstream_url: "https://example.com/ocr",
    },
  ],
  dependencies: [
    {
      kind: "dependency",
      name: "serde",
      version: "1.0.219",
      spdx: "MIT",
      status: "allowed",
      upstream_url: null,
    },
  ],
};

function noticesDocument(): string {
  const node = document.querySelector(".notices-document");
  assert.ok(node, "the notices document is rendered");
  return node.textContent ?? "";
}

async function openNotices(): Promise<void> {
  const toggle = document.querySelector<HTMLButtonElement>(
    'button[aria-controls="settings-notices"]',
  );
  assert.ok(toggle, "the notices disclosure exists");
  await userEvent.setup().click(toggle);
  await settle();
}

describe("settings disclosure (SPEC-0014 R42)", () => {
  afterEach(resetDom);

  test("advanced_diagnostics_are_behind_a_disclosure", async () => {
    const { fake } = await mountSettings();
    assert.equal(document.getElementById("settings-diagnostics"), null);
    await selectPage(en["settings.navigation.diagnostics"]);
    const toggle = disclosure(en, "configuration");
    assert.equal(toggle.getAttribute("aria-expanded"), "false");
    assert.equal(
      document.getElementById("settings-diagnostics-configuration"),
      null,
    );
    assert.equal(
      fake.commands().includes("config_snapshot"),
      false,
      "nothing is read before the disclosure opens",
    );

    await openDisclosure("configuration");
    assert.equal(toggle.getAttribute("aria-expanded"), "true");
    assert.ok(document.getElementById("settings-diagnostics-configuration"));
    assert.deepEqual(
      fake.commands().filter((name) => name === "config_snapshot"),
      ["config_snapshot"],
      "opening reads the snapshot through the typed command (R42)",
    );
  });

  test("default_settings_view_shows_no_model_internals", async () => {
    await mountSettings("en", {
      status: settingsStatus(),
      configSnapshot: defaultConfigSnapshot(),
    });
    for (const page of PAGES) {
      await openSettingsPage(page);
      for (const internal of [
        "fake-embedder",
        "/home/ana/.local/share/seeky/models",
        "Model paths",
      ]) {
        assert.equal(screen.queryAllByText(internal).length, 0, page);
      }
    }

    await openDisclosure("configuration");
    assert.ok(screen.getAllByText("fake-embedder").length > 0);
    assert.ok(screen.getByText("Model paths"));
  });

  test("diagnostic_paths_are_truncated_by_default", async () => {
    await mountSettings("en", { status: settingsStatus() });
    await openDisclosure("configuration");
    const full = "/home/ana/.local/share/seeky/models";
    assert.equal(screen.queryByText(full), null);
    assert.ok(screen.getByText("models"), "the last segment is shown");

    const reveal = screen.getByRole("button", { name: "Show full paths" });
    await userEvent.setup().click(reveal);
    assert.ok(screen.getByText(full));
    assert.equal(screen.queryByText("models"), null);
    await selectPage(en["settings.about.title"]);
    await openDisclosure("configuration");
    assert.equal(
      screen.queryByText(full),
      null,
      "leaving Diagnostics hides the revealed path",
    );
    assert.ok(screen.getByText("models"));
  });
});

describe("index health diagnostics (SPEC-0014 R36)", () => {
  afterEach(resetDom);

  // v0.17 / D-0220: the per-reason breakdown is diagnostic detail inside the
  // disclosure, not a warning on the Index health card. Each reason is its own
  // row in the same table as the fields above and below.
  test("health_reasons_are_localized_in_diagnostics", async () => {
    const health = healthWithReasons();
    await mountSettings("en", {}, health);
    assert.equal(
      screen.queryByText(/the file is encrypted/),
      null,
      "nothing is shown before the disclosure opens",
    );
    await openDisclosure("index");
    assert.ok(screen.getByText("Index health details"));
    assert.ok(
      screen.getByText(/Why some files were partially indexed or not indexed/),
    );
    const english: [string, string][] = [
      ["Partially indexed", "3 files"],
      ["Character limit", "2 files"],
      ["Memory limit", "1 file"],
      ["Not indexed", "132 files"],
      ["Encrypted", "114 files"],
      ["No text", "11 files"],
      ["Image-only, no OCR", "7 files"],
    ];
    for (const [label, files] of english) {
      assert.equal(healthRowFiles(label), files, label);
    }

    resetDom();
    await mountSettings("pt", {}, health);
    await openDisclosure("index", pt);
    assert.ok(screen.getByText("Detalhes da saúde do índice"));
    const portuguese: [string, string][] = [
      ["Parcialmente indexados", "3 arquivos"],
      ["Limite de caracteres", "2 arquivos"],
      ["Limite de memória", "1 arquivo"],
      ["Não indexados", "132 arquivos"],
      ["Criptografado", "114 arquivos"],
      ["Sem texto", "11 arquivos"],
      ["Somente imagem, sem OCR", "7 arquivos"],
    ];
    for (const [label, files] of portuguese) {
      assert.equal(healthRowFiles(label), files, label);
    }
  });

  test("health_reason_section_is_absent_without_reasons", async () => {
    await mountSettings("en", {}, defaultHealthView());
    await openDisclosure("index");
    assert.equal(screen.queryByText("Index health details"), null);
  });
});

describe("provider policy and diagnostics (SPEC-0014 R43)", () => {
  afterEach(resetDom);

  test("policy_change_does_not_need_a_restart", async () => {
    const { chosen, fake } = await mountSettings();
    await openSettingsPage("performance");
    const cpu = screen.getByRole("button", { name: /Universal fallback/ });
    assert.equal(
      cpu.getAttribute("aria-pressed"),
      "true",
      "the engine's own backend selects the active option",
    );
    await userEvent.setup().click(cpu);
    await settle();
    assert.deepEqual(chosen, ["cpu"], "the intent goes to the app");
    assert.deepEqual(
      fake.invocations.find((call) => call.command === "set_provider_policy")
        ?.args,
      { policy: "cpu" },
      "the policy command applies to new sessions",
    );
    assert.equal(screen.queryByText(/restart/i), null);
    // The engine's own value selects the option; no second vocabulary.
    assert.equal(selectedPolicy("cpu"), "cpu");
    // ADR-0038 decision 1: 1.0 offers no NPU option, so the list holds the
    // three paths the build can actually take (the WebGPU one gated by the
    // engine's own availability, R82).
    assert.deepEqual(
      policyOptions(["cpu"]).map((option) => [option.id, option.available]),
      [
        ["auto", true],
        ["cpu", true],
        ["webgpu", false],
      ],
    );
  });

  test("diagnostics_start_from_the_command_and_follow_the_channel", async () => {
    const { fake } = await mountSettings("en", {
      providerDiagnostics: diagnostics([measuredQuery]),
    });
    await openDisclosure();
    // The id names the card and the speed-table column (R94).
    assert.ok(screen.getAllByText("cpu/native/0").length >= 1);
    assert.ok(screen.getByText("Measured"));
    // R97: the engine's microseconds read as milliseconds.
    assert.ok(screen.getByText(/p50 1\.2 ms · p95 2\.4 ms/));
    assert.ok(screen.getByText("12 µJ per item"));

    act(() => {
      fake.emitProviderDiagnostics(
        diagnostics([
          { provider_refused: { provider: CPU, reason: "power_policy" } },
        ]),
      );
    });
    // The pill and the refusal list both state it (SPEC-0014-R100).
    assert.ok(
      screen.getAllByText("Power policy does not allow it").length >= 1,
    );
  });

  // SPEC-0014-R100: a scoped refusal reads model · component · workload:
  // reason, with the workload localized.
  test("scoped_refusal_line_is_rendered", async () => {
    await mountSettings("en", {
      providerDiagnostics: {
        schema_version: 2,
        first_seq: 0,
        events: [
          {
            provider_refused: {
              provider: { kind: "webgpu", supplier: "native", device_index: 0 },
              reason: "not_measured",
              scope: {
                model_id: "bekko-a8m",
                revision: "r1",
                component: "text",
                workload: "query",
              },
            },
          },
        ],
      },
    });
    await openDisclosure();
    assert.ok(screen.getByText("Refusals"));
    assert.ok(screen.getByText("bekko-a8m · text · Query: Not measured yet"));
  });

  test("provider_list_shows_state_driver_and_library_bytes", async () => {
    // SPEC-0014-R43: the command's provider list, not a derived row.
    await mountSettings("en", {
      providerDiagnostics: {
        schema_version: 1,
        events: [],
        providers: [
          {
            id: CPU,
            state: "loaded",
            driver_version: "32.0.15",
            library_bytes: 4096,
          },
        ],
      },
    });
    await openDisclosure();
    assert.ok(screen.getByText("cpu/native/0"));
    assert.ok(screen.getByText("Loaded"));
    assert.ok(screen.getByText("32.0.15"));
    assert.ok(screen.getByText("Library"));
    assert.ok(screen.getByText("4 KB"));
  });

  test("diagnostics_show_both_states_in_portuguese", async () => {
    await mountSettings("pt", {
      providerDiagnostics: diagnostics([measuredQuery]),
    });
    await openDisclosure("providers", pt);
    assert.ok(screen.getByText("Medido"));
    assert.ok(screen.getByText("p50 1,2 ms · p95 2,4 ms"));
    assert.ok(screen.getByText("12 µJ por item"));
  });
});

describe("GPU tier offer (SPEC-0014 R44)", () => {
  afterEach(resetDom);

  test("gpu_tier_offer_is_shown_once_per_session", async () => {
    const { fake } = await mountSettings();
    await openSettingsPage("performance");
    act(() => {
      fake.emitProviderDiagnostics(diagnostics([gpuOffer]));
      fake.emitProviderDiagnostics(diagnostics([gpuOffer]));
    });
    assert.equal(screen.getAllByRole("status").length, 1);
    assert.ok(screen.getByText("Faster search is possible"));
    // The notice speaks plain language; no raw provider identifier.
    assert.equal(screen.queryByText("vitisai/native/0"), null);

    await userEvent
      .setup()
      .click(screen.getByRole("button", { name: "Dismiss" }));
    assert.equal(screen.queryByRole("status"), null);
    act(() => {
      fake.emitProviderDiagnostics(diagnostics([gpuOffer]));
    });
    assert.equal(
      screen.queryByRole("status"),
      null,
      "one offer per app session",
    );
  });

  test("gpu_tier_dismissal_persists_through_the_engine", async () => {
    // SPEC-0014-R62: dismissal and reset go through the engine. The post-1.0
    // install confirmation is not this control.
    const { fake } = await mountSettings();
    await openSettingsPage("performance");
    act(() => {
      fake.emitProviderDiagnostics(diagnostics([gpuOffer]));
    });
    await userEvent
      .setup()
      .click(screen.getByRole("button", { name: "Dismiss" }));
    await settle();
    assert.equal(
      fake.commands().filter((name) => name === "dismiss_webgpu_pack_offer")
        .length,
      1,
    );
    assert.equal(screen.queryByRole("status"), null);
    act(() => {
      fake.emitProviderDiagnostics(diagnostics([gpuOffer]));
    });
    assert.equal(
      screen.queryByRole("status"),
      null,
      "a dismissed offer stays down",
    );

    await userEvent
      .setup()
      .click(screen.getByRole("button", { name: "Show GPU tips again" }));
    await settle();
    assert.equal(
      fake.commands().filter((name) => name === "reset_webgpu_pack_offer")
        .length,
      1,
    );
    act(() => {
      fake.emitProviderDiagnostics(diagnostics([gpuOffer]));
    });
    assert.ok(screen.getByRole("status"), "a reset allows the next offer");
    assert.equal(
      fake.commands().some((name) => /plan|apply|install|download/i.test(name)),
      false,
    );
  });

  test("gpu_tier_never_downloads_without_confirmation", async () => {
    const { fake } = await mountSettings();
    await openSettingsPage("performance");
    act(() => {
      fake.emitProviderDiagnostics(diagnostics([gpuOffer]));
    });
    const offer = screen.getByRole("status");
    assert.deepEqual(
      within(offer)
        .getAllByRole("button")
        .map((button) => button.textContent?.trim()),
      ["Dismiss"],
      "the offer only dismisses; acceptance is R62 and blocked",
    );
    assert.equal(
      fake.commands().some((name) => /plan|apply|install|download/i.test(name)),
      false,
    );
  });
});

describe("optional packs and privacy (SPEC-0014 R46, R47)", () => {
  afterEach(resetDom);

  test("optional_packs_are_off_by_default", async () => {
    const { fake } = await mountSettings();
    await openSettingsPage("packs");
    assert.equal(document.querySelectorAll(".pack-row").length, 0);
    assert.equal(
      screen.queryByText("Text in scanned documents (OCR)"),
      null,
      "a pack the projection does not name is not rendered (R46)",
    );
    assert.equal(
      fake.commands().some((name) => /plan|apply|install|download/i.test(name)),
      false,
      "no pack is planned or downloaded by the desktop",
    );

    resetDom();
    await mountSettings("en", {
      capabilities: {
        capabilities: defaultCapabilities(),
        packs: [
          {
            id: "ocr-pack",
            kind: "ocr",
            bytes: 2048,
            spdx: "Apache-2.0",
            installed: false,
          },
        ],
      },
    });
    await openSettingsPage("packs");
    const list = packList();
    assert.equal(within(list).getByText("Off").textContent, "Off");
    assert.equal(within(list).queryByText("Installed"), null);
    assert.equal(
      fake.commands().some((name) => /plan|apply|install|download/i.test(name)),
      false,
    );
  });

  test("pack_entry_shows_size_and_licence", async () => {
    // SPEC-0014-R46: size and SPDX before any install. No install control.
    await mountSettings("en", {
      capabilities: {
        capabilities: defaultCapabilities(),
        packs: [
          {
            id: "ocr-pack",
            kind: "ocr",
            bytes: 2048,
            spdx: "Apache-2.0",
            installed: false,
          },
        ],
      },
    });
    await openSettingsPage("packs");
    const list = packList();
    assert.ok(within(list).getByText("Download size"));
    assert.ok(within(list).getByText("2 KB"));
    assert.ok(within(list).getByText("Licence"));
    assert.ok(within(list).getByText("Apache-2.0"));
    assert.equal(
      screen.queryAllByRole("button", { name: /install/i }).length,
      0,
    );
  });

  test("webgpu_pack_row_installs_through_the_engine", async () => {
    const { fake } = await mountSettings("en", {
      capabilities: {
        capabilities: defaultCapabilities(),
        packs: [
          {
            id: "ep/webgpu/0.6.0",
            kind: "webgpu",
            bytes: 20_000_000,
            spdx: "MIT",
            installed: false,
          },
        ],
      },
    });
    await openSettingsPage("packs");
    assert.ok(screen.getByText("GPU acceleration (WebGPU)"));
    await userEvent
      .setup()
      .click(screen.getByRole("button", { name: "Install GPU pack" }));
    await settle();
    assert.ok(fake.commands().includes("install_webgpu_pack"));
  });

  test("webgpu_backend_card_surfaces_pack_install_error", async () => {
    const { fake } = await mountSettings("en", {
      capabilities: {
        capabilities: defaultCapabilities(),
        packs: [
          {
            id: "ep/webgpu/0.6.0",
            kind: "webgpu",
            bytes: 42_000_000,
            spdx: "MIT",
            installed: false,
          },
        ],
      },
    });
    await openSettingsPage("performance");
    fake.failNext("install_webgpu_pack", new Error("network unavailable"));
    const backendCard = screen.getByRole("button", { name: /WebGPU/i });
    await userEvent.setup().click(backendCard);
    await settle();
    assert.ok(fake.commands().includes("install_webgpu_pack"));
    const providerPanel = backendCard.closest(".setting-card");
    assert.ok(providerPanel, "WebGPU card lives inside the provider card");
    assert.ok(
      providerPanel
        .querySelector('[role="alert"]')
        ?.textContent?.includes("Couldn’t update the GPU pack."),
      "failed install from the WebGPU card shows the error in the Compute backend panel",
    );
  });

  test("webgpu_pack_row_removes_through_the_engine", async () => {
    const { fake } = await mountSettings("en", {
      capabilities: {
        capabilities: defaultCapabilities(),
        packs: [
          {
            id: "ep/webgpu/0.6.0",
            kind: "webgpu",
            bytes: 20_000_000,
            spdx: "MIT",
            installed: true,
          },
        ],
      },
    });
    await openSettingsPage("packs");
    await userEvent
      .setup()
      .click(screen.getByRole("button", { name: "Remove GPU pack" }));
    await settle();
    assert.ok(fake.commands().includes("remove_webgpu_pack"));
  });

  test("visual_pack_entry_is_absent_without_the_pack", async () => {
    const capabilities = defaultCapabilities().map(([kind, state]) =>
      kind === "ocr" ? [kind, "ready"] : [kind, state],
    ) as ProvisionCapabilities;
    await mountSettings("en", {
      capabilities: {
        capabilities,
        packs: [
          {
            id: "ocr-pack",
            kind: "ocr",
            bytes: 2048,
            spdx: "Apache-2.0",
            installed: true,
          },
        ],
      },
    });
    await openSettingsPage("packs");
    assert.ok(screen.getByText("Text in scanned documents (OCR)"));
    assert.equal(screen.getByText("Installed").textContent, "Installed");
    assert.equal(
      screen.queryByText("Image search (visual)"),
      null,
      "a visual pack the build lacks has no entry",
    );
    assert.equal(
      screen.queryAllByRole("button", { name: /install/i }).length,
      0,
    );
  });

  test("privacy_statement_is_localized_and_static", async () => {
    await mountSettings("en");
    await selectPage(en["settings.about.title"]);
    assert.ok(screen.getByText(en["settings.privacy.body"]));

    resetDom();
    await mountSettings("pt");
    await selectPage(pt["settings.about.title"]);
    assert.ok(screen.getByText(pt["settings.privacy.body"]));
  });

  test("about_section_shows_app_version_in_both_locales", async () => {
    await mountSettings("en");
    await selectPage(en["settings.about.title"]);
    assert.ok(screen.getByRole("heading", { name: "About" }));
    assert.ok(screen.getByText(/^Seeky \d+\.\d+\.\d+/));
    assert.ok(screen.getByText("Bernhard Enders"));
    assert.ok(screen.getByText(en["settings.about.description"]));

    resetDom();
    await mountSettings("pt");
    await selectPage(pt["settings.about.title"]);
    assert.ok(screen.getByRole("heading", { name: "Sobre" }));
    assert.ok(screen.getByText(/^Seeky \d+\.\d+\.\d+/));
    assert.ok(screen.getByText("Bernhard Enders"));
    assert.ok(screen.getByText(pt["settings.about.description"]));
  });

  test("about_section_opens_allowlisted_project_links_via_shell_command", async () => {
    const { fake } = await mountSettings("en");
    await selectPage(en["settings.about.title"]);
    const user = userEvent.setup();

    await user.click(
      screen.getByRole("button", { name: en["settings.about.links.github"] }),
    );
    await user.click(screen.getByRole("button", { name: "@bgeneto" }));
    await user.click(
      screen.getByRole("button", { name: en["settings.about.links.issues"] }),
    );

    const linkCalls = fake.invocations.filter(
      (call) => call.command === "open_external_link",
    );
    assert.deepEqual(
      linkCalls.map((call) => call.args),
      [{ link: "repository" }, { link: "author" }, { link: "issues" }],
    );
  });

  test("about_section_reports_inline_error_when_opening_link_fails", async () => {
    const { fake } = await mountSettings("en");
    fake.failNext("open_external_link", new Error("opener failed"));
    await selectPage(en["settings.about.title"]);
    await userEvent
      .setup()
      .click(
        screen.getByRole("button", { name: en["settings.about.links.github"] }),
      );
    await settle();
    const alert = screen.getByRole("alert");
    assert.equal(alert.textContent, en["errors.settings.openLink"]);
  });

  test("no_telemetry_or_analytics_control_exists", async () => {
    await mountSettings("en");
    const switches: (string | null)[] = [];
    for (const page of PAGES) {
      await openSettingsPage(page);
      assert.equal(screen.queryAllByRole("checkbox").length, 0, page);
      switches.push(
        ...screen
          .queryAllByRole("switch")
          .map((control) => control.getAttribute("aria-labelledby")),
      );
      for (const control of [
        ...screen.getAllByRole("button"),
        ...screen.queryAllByRole("combobox"),
      ]) {
        assert.equal(
          /telemetry|analytics|consent|tracking/i.test(
            control.textContent ?? "",
          ),
          false,
          "no consent, telemetry, or analytics control exists",
        );
      }
    }
    assert.deepEqual(
      switches,
      [
        "autostart-label",
        "reranking-label",
        "search-history-label",
        "ocr-enabled-label",
        "image-ocr-label",
        "code-indexing-label",
        "detailed-logging-label",
      ],
      "only start-at-login, progressive reranking, search history, PDF OCR, image OCR, source-code indexing, and detailed local log switches exist",
    );
  });
});

describe("third-party notices (SPEC-0014 R45)", () => {
  afterEach(resetDom);

  test("notices_view_renders_the_deterministic_document", async () => {
    const { fake } = await mountSettings("en", { notices: NOTICES });
    await selectPage(en["settings.about.title"]);
    assert.ok(screen.getByText("Third-party notices"));
    const toggle = document.querySelector<HTMLButtonElement>(
      'button[aria-controls="settings-notices"]',
    );
    assert.ok(toggle, "the notices disclosure exists");
    assert.equal(toggle.getAttribute("aria-expanded"), "false");
    assert.equal(document.getElementById("settings-notices"), null);
    assert.equal(document.querySelector(".notices-document"), null);

    await openNotices();
    const text = noticesDocument();
    assert.equal(text, noticesText(NOTICES));
    for (const value of [
      "ocr-pack",
      "1.2.3",
      "Apache-2.0",
      "serde",
      "1.0.219",
      "MIT",
      "stable-2026.12.01",
      "allowed",
    ]) {
      assert.equal(text.includes(value), true, value);
    }
    assert.equal(fake.commands().includes("get_notices"), true);
  });

  test("notices_view_adds_no_paths_or_timestamps", async () => {
    await mountSettings("en", { notices: NOTICES });
    await selectPage(en["settings.about.title"]);
    await openNotices();
    const text = noticesDocument();
    assert.equal(text, noticesText(NOTICES));
    assert.equal(/\b\d{2}:\d{2}:\d{2}\b/.test(text), false);
    assert.equal(text.includes("\\"), false);
    assert.equal(/\/Users\/|\/home\/|[A-Za-z]:\\/.test(text), false);
    assert.equal(/timestamp|hostname|account/i.test(text), false);
    assert.equal(text.includes("https://example.com/ocr"), true);
  });

  test("notices_identifiers_are_not_translated", async () => {
    await mountSettings("en", { notices: NOTICES });
    await selectPage(en["settings.about.title"]);
    await openNotices();
    const english = noticesDocument();
    assert.ok(screen.getByText("Third-party notices"));
    resetDom();
    await mountSettings("pt", { notices: NOTICES });
    await selectPage(pt["settings.about.title"]);
    await openNotices();
    const portuguese = noticesDocument();
    assert.equal(english, portuguese);
    assert.ok(screen.getByText("Avisos de terceiros"));
    assert.equal(portuguese.includes("Apache-2.0"), true);
    assert.equal(portuguese.includes("MIT"), true);
    assert.equal(portuguese.includes("serde"), true);
    assert.equal(portuguese.includes("permitido"), false);
  });
});

describe("code indexing and identifiers (SPEC-0014 R48, R63)", () => {
  afterEach(resetDom);

  test("code_indexing_control_defaults_off", async () => {
    // SPEC-0014-R63: the control is offered and the engine default is off.
    const { fake } = await mountSettings("en");
    await openSettingsPage("indexing");
    const view = codeIndexingView(false);
    assert.equal(view.value, CODE_INDEXING_DEFAULT);
    assert.equal(view.value, false);
    assert.equal(view.offered, true);

    const control = screen.getByRole("switch", { name: "Index source code" });
    assert.equal(control.getAttribute("aria-checked"), "false");
    assert.equal(control.textContent, "Off");
    assert.ok(screen.getByText("Off by default"));
    assert.match(
      screen.getByText(/Source files in your folders are not indexed/)
        .textContent ?? "",
      /Source files/,
    );
    assert.equal(screen.queryAllByRole("checkbox").length, 0);
    assert.equal(fake.commands().includes("set_code_indexing"), false);
    assert.equal(fake.commands().includes("get_code_indexing"), true);
  });

  test("code_indexing_control_shows_the_engine_value", async () => {
    // SPEC-0014-R63: the switch shows the engine reply, not a local default.
    await mountSettings("en", { codeIndexing: true });
    await openSettingsPage("indexing");
    const control = screen.getByRole("switch", { name: "Index source code" });
    assert.equal(control.getAttribute("aria-checked"), "true");
    assert.equal(control.textContent, "On");
    assert.equal(screen.queryByText("Off by default"), null);
    assert.match(
      screen.getByText(/Turning this off removes those entries/).textContent ??
        "",
      /removes those entries/,
    );
  });

  test("code_indexing_toggle_calls_the_engine", async () => {
    // SPEC-0014-R63: the desktop sends the new value and renders the reply.
    const { fake } = await mountSettings("en");
    await openSettingsPage("indexing");
    const control = screen.getByRole("switch", { name: "Index source code" });
    fake.setReply("set_code_indexing", true);
    await userEvent.setup().click(control);
    await settle();
    assert.deepEqual(
      fake.invocations.find((call) => call.command === "set_code_indexing")
        ?.args,
      { enabled: true },
    );
    assert.equal(control.getAttribute("aria-checked"), "true");

    // Turning it off deletes the indexed code entries, so it asks first and
    // sends nothing until the dialog is confirmed (F6 of the 2026-12-03
    // critique).
    await userEvent.setup().click(control);
    await settle();
    assert.equal(
      fake.invocations.filter((call) => call.command === "set_code_indexing")
        .length,
      1,
      "no engine call before the confirmation",
    );
    assert.ok(
      screen.getByRole("dialog", { name: "Stop indexing source code?" }),
    );
    assert.equal(control.getAttribute("aria-checked"), "true");

    fake.setReply("set_code_indexing", false);
    await userEvent
      .setup()
      .click(screen.getByRole("button", { name: "Turn off and remove" }));
    await settle();
    const updates = fake.invocations.filter(
      (call) => call.command === "set_code_indexing",
    );
    assert.deepEqual(updates.at(-1)?.args, { enabled: false });
    assert.equal(control.getAttribute("aria-checked"), "false");
    assert.equal(
      fake.commands().some((name) => /read_dir|walk|remove_file/i.test(name)),
      false,
      "the desktop adds no file logic",
    );
  });

  test("cancelling_the_code_indexing_dialog_keeps_it_on", async () => {
    const { fake } = await mountSettings("en");
    await openSettingsPage("indexing");
    const control = screen.getByRole("switch", { name: "Index source code" });
    fake.setReply("set_code_indexing", true);
    await userEvent.setup().click(control);
    await settle();

    await userEvent.setup().click(control);
    await settle();
    await userEvent
      .setup()
      .click(screen.getByRole("button", { name: "Keep indexing" }));
    await settle();

    assert.equal(
      fake.invocations.some(
        (call) =>
          call.command === "set_code_indexing" &&
          (call.args as { enabled?: boolean } | undefined)?.enabled === false,
      ),
      false,
      "cancelling never removes the entries",
    );
    assert.equal(control.getAttribute("aria-checked"), "true");
  });

  test("technical_identifiers_are_not_translated", async () => {
    const options: FakeTransportOptions = {
      status: settingsStatus(),
      providerDiagnostics: diagnostics([measuredQuery]),
      configSnapshot: defaultConfigSnapshot(),
    };
    await mountSettings("en", options);
    await openDisclosure("configuration");
    assert.ok(screen.getAllByText("fake-embedder").length > 0);
    assert.ok(screen.getAllByText("Model").length > 0);
    await openDisclosure("providers");
    assert.ok(screen.getAllByText("cpu/native/0").length > 0);

    resetDom();
    await mountSettings("pt", options);
    await openDisclosure("configuration", pt);
    assert.ok(
      screen.getAllByText("fake-embedder").length > 0,
      "the model identifier is the same string in both locales",
    );
    assert.ok(screen.getAllByText("Modelo").length > 0);
    await openDisclosure("providers", pt);
    assert.ok(screen.getAllByText("cpu/native/0").length > 0);
  });

  test("settings_view_renders_in_both_locales", async () => {
    await mountSettings("en");
    assert.ok(screen.getByRole("heading", { name: "General" }));
    resetDom();
    await mountSettings("pt");
    assert.ok(screen.getByRole("heading", { name: "Geral" }));
  });

  test("reranking_control_defaults_off_and_toggles_through_engine", async () => {
    // WP-4.8 / U5 (D-0177): opt-in progressive reranking (10x1) defaults off
    // and persists through the engine command.
    const { fake } = await mountSettings("en");
    await openSettingsPage("search");
    const view = rerankingView(false);
    assert.equal(view.value, RERANKING_DEFAULT);
    assert.equal(view.value, false);
    assert.equal(view.offered, true);

    const control = screen.getByRole("switch", {
      name: "Progressive reranking",
    });
    assert.equal(control.getAttribute("aria-checked"), "false");
    assert.equal(control.textContent, "Off");
    assert.equal(fake.commands().includes("get_reranking_enabled"), true);
    assert.equal(fake.commands().includes("set_reranking_enabled"), false);

    fake.setReply("set_reranking_enabled", true);
    await userEvent.setup().click(control);
    await settle();
    assert.deepEqual(
      fake.invocations.find((call) => call.command === "set_reranking_enabled")
        ?.args,
      { enabled: true },
    );
    assert.equal(control.getAttribute("aria-checked"), "true");
    assert.equal(control.textContent, "On");

    fake.setReply("set_reranking_enabled", false);
    await userEvent.setup().click(control);
    await settle();
    const updates = fake.invocations.filter(
      (call) => call.command === "set_reranking_enabled",
    );
    assert.deepEqual(updates.at(-1)?.args, { enabled: false });
    assert.equal(control.getAttribute("aria-checked"), "false");
  });

  test("reranking_shows_install_button_until_pack_is_installed", async () => {
    const { fake } = await mountSettings("en", {
      capabilities: {
        capabilities: defaultCapabilities(),
        packs: [
          {
            id: "rerank/hs-rerank-1/6bc7caf4",
            kind: "rerank",
            bytes: 194_953_863,
            spdx: "MIT",
            installed: false,
          },
        ],
      },
    });
    await openSettingsPage("search");
    assert.equal(
      screen.queryByRole("switch", { name: "Progressive reranking" }),
      null,
      "no placebo switch while the reranker pack is missing",
    );
    const installButton = screen.getByRole("button", {
      name: /Install & enable/i,
    });
    fake.setReply("install_reranker_pack", true);
    fake.setReply("set_reranking_enabled", true);
    await userEvent.setup().click(installButton);
    await settle();
    assert.equal(fake.commands().includes("install_reranker_pack"), true);
    assert.deepEqual(
      fake.invocations.find((call) => call.command === "set_reranking_enabled")
        ?.args,
      { enabled: true },
    );
  });
});

describe("standalone image OCR toggle (SPEC-0014-R99, ADR-0078)", () => {
  afterEach(resetDom);

  test("image_ocr_setting_defaults_off_and_persists_toggle", async () => {
    const { fake } = await mountSettings("en");
    await openSettingsPage("indexing");
    const view = imageOcrView(false, true);
    assert.equal(view.value, IMAGE_OCR_DEFAULT);
    assert.equal(view.value, false);
    assert.equal(view.ocrDisabledHint, null);

    const control = screen.getByRole("switch", {
      name: "Index text in images (OCR)",
    });
    assert.equal(control.getAttribute("aria-checked"), "false");
    assert.equal(control.textContent, "Off");
    assert.equal(fake.commands().includes("get_image_ocr"), true);
    assert.equal(fake.commands().includes("set_image_ocr"), false);

    fake.setReply("set_image_ocr", true);
    await userEvent.setup().click(control);
    await settle();
    assert.deepEqual(
      fake.invocations.find((call) => call.command === "set_image_ocr")?.args,
      { enabled: true },
    );
    assert.equal(control.getAttribute("aria-checked"), "true");
    assert.equal(control.textContent, "On");
  });

  test("turning_image_ocr_off_asks_before_it_removes_the_entries", async () => {
    // SPEC-0014-R99: like source code (R63), this deletes entries, and reading
    // the images again is slow.
    const { fake } = await mountSettings("en", { imageOcr: true });
    await openSettingsPage("indexing");
    const user = userEvent.setup();
    const control = screen.getByRole("switch", {
      name: "Index text in images (OCR)",
    });
    const sent = () =>
      fake.invocations.filter((call) => call.command === "set_image_ocr");
    assert.ok(screen.getByText(/BMP files locally\. .*removes those entries/));

    await user.click(control);
    await settle();
    assert.ok(
      screen.getByRole("dialog", { name: "Stop indexing text in images?" }),
    );
    assert.equal(sent().length, 0, "no engine call before the confirmation");
    assert.equal(control.getAttribute("aria-checked"), "true");

    await user.click(screen.getByRole("button", { name: "Keep indexing" }));
    await settle();
    assert.equal(screen.queryByRole("dialog"), null);
    assert.equal(sent().length, 0, "cancelling never removes the entries");
    assert.equal(control.getAttribute("aria-checked"), "true");
    assert.equal(document.activeElement, control, "focus returns");

    fake.setReply("set_image_ocr", false);
    await user.click(control);
    await settle();
    await user.click(
      screen.getByRole("button", { name: "Turn off and remove" }),
    );
    await settle();
    assert.deepEqual(
      sent().map((call) => call.args),
      [{ enabled: false }],
    );
    assert.equal(screen.queryByRole("dialog"), null);
    assert.equal(control.getAttribute("aria-checked"), "false");
    assert.equal(document.activeElement, control, "focus returns");
  });

  test("turning_pdf_ocr_off_does_not_ask", async () => {
    // It stops new work and removes nothing (ADR-0049 decision 2).
    const { fake } = await mountSettings("en", { ocrEnabled: true });
    await openSettingsPage("indexing");
    assert.ok(screen.getByText(/Text already read, .* unchanged/));
    await userEvent
      .setup()
      .click(
        screen.getByRole("switch", { name: "Scan text in scanned PDFs (OCR)" }),
      );
    await settle();
    assert.equal(screen.queryByRole("dialog"), null);
    assert.deepEqual(
      fake.invocations.find((call) => call.command === "set_ocr_enabled")?.args,
      { enabled: false },
    );
  });

  test("switch_shows_pending_and_rolls_back", async () => {
    // Plan 2026-12-22 S1.6: a click is acknowledged at once, the engine's
    // reply decides the value, and a failure leaves the confirmed one.
    const { fake } = await mountSettings("en");
    await openSettingsPage("indexing");
    for (const [name, command] of [
      ["Index text in images (OCR)", "set_image_ocr"],
      ["Index source code", "set_code_indexing"],
    ]) {
      const control = screen.getByRole("switch", { name });
      const calls = () =>
        fake.invocations.filter((call) => call.command === command).length;
      let refuse: (error: Error) => void = () => undefined;
      fake.setReply(
        command,
        new Promise((_resolve, reject) => {
          refuse = reject;
        }),
      );
      await userEvent.setup().click(control);
      await settle();
      assert.equal(control.getAttribute("aria-busy"), "true", name);
      assert.equal(control.getAttribute("aria-checked"), "false", name);
      assert.equal(document.activeElement, control, "focus stays");

      // A second click while the first is being saved asks for nothing more.
      await userEvent.setup().click(control);
      await settle();
      assert.equal(calls(), 1, name);

      refuse(new Error("refused"));
      await settle();
      assert.equal(control.getAttribute("aria-busy"), null, name);
      assert.equal(control.getAttribute("aria-checked"), "false", name);
      assert.ok(screen.getAllByRole("alert").length > 0, name);

      fake.setReply(command, true);
      await userEvent.setup().click(control);
      await settle();
      assert.equal(control.getAttribute("aria-busy"), null, name);
      assert.equal(control.getAttribute("aria-checked"), "true", name);
    }
  });

  test("settings_renders_image_ocr_toggle_in_en_and_pt", async () => {
    await mountSettings("en", { imageOcr: true, ocrEnabled: false });
    await openSettingsPage("indexing");
    assert.ok(
      screen.getByRole("switch", { name: "Index text in images (OCR)" }),
    );
    assert.ok(
      screen.getByText(
        /Enable OCR above so newly queued images can be transcribed/,
      ),
    );
    resetDom();

    await mountSettings("pt", { imageOcr: false });
    await openSettingsPage("indexing", "pt");
    const ptControl = screen.getByRole("switch", {
      name: "Indexar texto em imagens (OCR)",
    });
    assert.equal(ptControl.getAttribute("aria-checked"), "false");
    assert.equal(ptControl.textContent, "Desativado");
    assert.ok(screen.getByText("Desativado por padrão."));
  });
});
