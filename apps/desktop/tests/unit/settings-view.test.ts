// WP-7.6 component tests over the fake transport (SPEC-0014 R42-R48, §4.14).
// No test stubs a Tauri global: the real `SettingsView` renders the controller
// built over `createDesktopApi(fakeDesktopTransport())`.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { act, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

import { createDesktopApi } from "../../src/api/desktop.ts";
import type { ProvisionCapabilities } from "../../src/api/types.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import { createSettingsController } from "../../src/settings/controller.ts";
import {
  CODE_INDEXING_DEFAULT,
  codeIndexingView,
} from "../../src/settings/codeIndexing.ts";
import { policyOptions, selectedPolicy } from "../../src/settings/providers.ts";
import { SettingsView } from "../../src/settings/SettingsView.tsx";
import type { Status } from "../../src/types.ts";
import {
  defaultCapabilities,
  defaultConfigSnapshot,
  defaultStatus,
  fakeDesktopTransport,
  type FakeTransportOptions,
} from "./desktop-fixtures.ts";
import {
  CPU,
  diagnostics,
  gpuOffer,
  measuredQuery,
} from "./settings-fixtures.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";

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

async function mountSettings(
  locale: "en" | "pt" = "en",
  options: FakeTransportOptions = {},
) {
  const fake = fakeDesktopTransport(options);
  const controller = createSettingsController(createDesktopApi(fake.transport));
  const chosen: string[] = [];
  const status = options.status ?? settingsStatus();
  const view = renderLocalized(
    createElement(SettingsView, {
      controller,
      status,
      preference: "system",
      onPreference: () => undefined,
      themePreference: "system",
      onThemePreference: () => undefined,
      probing: null,
      onChoosePolicy: (policy: string) => chosen.push(policy),
    }),
    locale,
  );
  await settle();
  return { fake, controller, chosen, status, view };
}

function disclosure(): HTMLElement {
  const element = document.querySelector<HTMLButtonElement>(
    'button[aria-controls="settings-diagnostics"]',
  );
  assert.ok(element, "the diagnostics disclosure exists");
  return element;
}

async function openDisclosure(): Promise<HTMLElement> {
  const toggle = disclosure();
  await userEvent.setup().click(toggle);
  await settle();
  return toggle;
}

describe("settings disclosure (SPEC-0014 R42)", () => {
  afterEach(resetDom);

  test("advanced_diagnostics_are_behind_a_disclosure", async () => {
    const { fake } = await mountSettings();
    const toggle = disclosure();
    assert.equal(toggle.getAttribute("aria-expanded"), "false");
    assert.equal(document.getElementById("settings-diagnostics"), null);
    assert.equal(
      fake.commands().includes("config_snapshot"),
      false,
      "nothing is read before the disclosure opens",
    );

    await openDisclosure();
    assert.equal(toggle.getAttribute("aria-expanded"), "true");
    assert.ok(document.getElementById("settings-diagnostics"));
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
    assert.equal(screen.queryByText("fake-embedder"), null);
    assert.equal(
      screen.queryByText("/home/ana/.local/share/seeky/models"),
      null,
    );
    assert.equal(screen.queryByText("Model paths"), null);

    await openDisclosure();
    assert.ok(screen.getAllByText("fake-embedder").length > 0);
    assert.ok(screen.getByText("Model paths"));
  });

  test("diagnostic_paths_are_truncated_by_default", async () => {
    await mountSettings("en", { status: settingsStatus() });
    await openDisclosure();
    const full = "/home/ana/.local/share/seeky/models";
    assert.equal(screen.queryByText(full), null);
    assert.ok(screen.getByText("models"), "the last segment is shown");

    const reveal = screen.getByRole("button", { name: "Show full paths" });
    await userEvent.setup().click(reveal);
    assert.ok(screen.getByText(full));
    assert.equal(screen.queryByText("models"), null);
  });
});

describe("provider policy and diagnostics (SPEC-0014 R43)", () => {
  afterEach(resetDom);

  test("policy_change_does_not_need_a_restart", async () => {
    const { chosen } = await mountSettings();
    const cpu = screen.getByRole("button", { name: /Universal fallback/ });
    assert.equal(
      cpu.getAttribute("aria-pressed"),
      "true",
      "the engine's own backend selects the active option",
    );
    await userEvent.setup().click(cpu);
    assert.deepEqual(chosen, ["cpu"], "the intent goes to the app");
    // The engine's own value selects the option; no second vocabulary.
    assert.equal(selectedPolicy("cpu"), "cpu");
    assert.deepEqual(
      policyOptions(["cpu"]).map((option) => [option.id, option.available]),
      [
        ["auto", true],
        ["cpu", true],
        ["cuda", false],
        ["npu", false],
      ],
    );
  });

  test("diagnostics_start_from_the_command_and_follow_the_channel", async () => {
    const { fake } = await mountSettings("en", {
      providerDiagnostics: diagnostics([measuredQuery]),
    });
    await openDisclosure();
    assert.ok(screen.getByText("cpu/native/0"));
    assert.ok(screen.getByText("Measured"));
    assert.ok(screen.getByText(/p50 1,200 µs · p95 2,400 µs/));
    assert.ok(screen.getByText("12 µJ per item"));

    act(() => {
      fake.emitProviderDiagnostics(
        diagnostics([
          { provider_refused: { provider: CPU, reason: "power_policy" } },
        ]),
      );
    });
    assert.ok(screen.getByText("Power policy does not allow it"));
  });

  test("diagnostics_show_both_states_in_portuguese", async () => {
    await mountSettings("pt", {
      providerDiagnostics: diagnostics([measuredQuery]),
    });
    await openDisclosure();
    assert.ok(screen.getByText("Medido"));
    assert.ok(screen.getByText("p50 1.200 µs · p95 2.400 µs"));
    assert.ok(screen.getByText("12 µJ por item"));
  });
});

describe("GPU tier offer (SPEC-0014 R44)", () => {
  afterEach(resetDom);

  test("gpu_tier_offer_is_shown_once_per_session", async () => {
    const { fake } = await mountSettings();
    act(() => {
      fake.emitProviderDiagnostics(diagnostics([gpuOffer]));
      fake.emitProviderDiagnostics(diagnostics([gpuOffer]));
    });
    assert.equal(screen.getAllByRole("status").length, 1);
    assert.ok(screen.getByText("Faster search is possible"));
    assert.ok(screen.getByText("vitisai/native/0"));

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

  test("gpu_tier_never_downloads_without_confirmation", async () => {
    const { fake } = await mountSettings();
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
    assert.equal(screen.queryByText("Optional packs"), null);
    assert.equal(
      screen.queryByText("Text in scanned documents (OCR)"),
      null,
      "an unavailable pack entry is not rendered (R46)",
    );
    assert.equal(
      fake.commands().some((name) => /plan|apply|install|download/i.test(name)),
      false,
      "no pack is planned or downloaded by the desktop",
    );
  });

  test("visual_pack_entry_is_absent_without_the_pack", async () => {
    const capabilities = defaultCapabilities().map(([kind, state]) =>
      kind === "ocr" ? [kind, "ready"] : [kind, state],
    ) as ProvisionCapabilities;
    await mountSettings("en", { capabilities });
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
    assert.ok(screen.getByText(en["settings.privacy.body"]));

    resetDom();
    await mountSettings("pt");
    assert.ok(screen.getByText(pt["settings.privacy.body"]));
  });

  test("no_telemetry_or_analytics_control_exists", async () => {
    await mountSettings("en");
    assert.equal(screen.queryAllByRole("checkbox").length, 0);
    assert.equal(screen.queryAllByRole("switch").length, 0);
    const controls = [
      ...screen.getAllByRole("button"),
      ...screen.getAllByRole("combobox"),
    ];
    for (const control of controls) {
      assert.equal(
        /telemetry|analytics|consent|tracking/i.test(control.textContent ?? ""),
        false,
        "no consent, telemetry, or analytics control exists",
      );
    }
  });
});

describe("code indexing and identifiers (SPEC-0014 R48, R63 default)", () => {
  afterEach(resetDom);

  test("code_indexing_control_defaults_off", async () => {
    await mountSettings("en");
    const view = codeIndexingView();
    assert.equal(view.value, CODE_INDEXING_DEFAULT);
    assert.equal(view.value, false);
    assert.equal(view.offered, false, "R63 is blocked: no control (Q3)");

    const label = screen.getByText("Index source code");
    assert.ok(screen.getByText("Off by default"));
    assert.match(
      screen.getByText(/Source files in your folders are not indexed/)
        .textContent ?? "",
      /Source files/,
    );
    assert.equal(screen.queryAllByRole("checkbox").length, 0);
    assert.equal(screen.queryAllByRole("switch").length, 0);
    const row = label.closest("div");
    assert.ok(row);
    assert.equal(within(row).queryAllByRole("button").length, 0);
  });

  test("technical_identifiers_are_not_translated", async () => {
    const options: FakeTransportOptions = {
      status: settingsStatus(),
      providerDiagnostics: diagnostics([measuredQuery]),
      configSnapshot: defaultConfigSnapshot(),
    };
    await mountSettings("en", options);
    await openDisclosure();
    assert.ok(screen.getAllByText("fake-embedder").length > 0);
    assert.ok(screen.getAllByText("cpu/native/0").length > 0);
    assert.ok(screen.getAllByText("Model").length > 0);

    resetDom();
    await mountSettings("pt", options);
    await openDisclosure();
    assert.ok(
      screen.getAllByText("fake-embedder").length > 0,
      "the model identifier is the same string in both locales",
    );
    assert.ok(screen.getAllByText("cpu/native/0").length > 0);
    assert.ok(screen.getAllByText("Modelo").length > 0);
  });

  test("settings_view_renders_in_both_locales", async () => {
    await mountSettings("en");
    assert.ok(screen.getByText("Settings"));
    resetDom();
    await mountSettings("pt");
    assert.ok(screen.getByText("Configurações"));
  });
});
