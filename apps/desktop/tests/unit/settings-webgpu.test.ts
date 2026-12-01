// The WP-7.12 pack surface (SPEC-0014 R80, R82, R85, R86).
//
// Component tests render the real `SettingsView` over the fake transport
// (§4.14): no Tauri global is stubbed, no engine starts, no GPU is touched.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { act, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

import { createDesktopApi } from "../../src/api/desktop.ts";
import type { CapabilitiesProjection } from "../../src/api/types.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import { createSettingsController } from "../../src/settings/controller.ts";
import { refusalKey } from "../../src/settings/diagnostics.ts";
import { packEntries } from "../../src/settings/packs.ts";
import { policyOptions, selectedPolicy } from "../../src/settings/providers.ts";
import { SettingsView } from "../../src/settings/SettingsView.tsx";
import type { Status } from "../../src/types.ts";
import {
  defaultCapabilities,
  defaultStatus,
  fakeDesktopTransport,
  type FakeTransportOptions,
} from "./desktop-fixtures.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";

const WEBGPU_PACK = {
  id: "ep/webgpu/0.6.0-windows-x64",
  kind: "webgpu",
  bytes: 20_000_000,
  spdx: "MIT",
  installed: false,
} as const;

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
    assert.equal(
      screen.queryByText(en["settings.packs.webgpu.title"]),
      null,
      "no pack row without an offered pack",
    );
    assert.equal(screen.queryByText(en["settings.packs.title"]), null);
    view.unmount();

    await mountSettings("en", { capabilities: withPacks([WEBGPU_PACK]) });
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
    const row = packRow();
    assert.ok(within(row).getByText("MIT"), "the SPDX licence is shown");
    assert.ok(
      within(row).getByText(en["settings.packs.webgpu.description"]),
      "the no-result-change statement is shown",
    );
    // The size is the locale's own formatting of the engine's exact bytes.
    assert.ok(
      within(row).getByText(/MB|\d/),
      "a formatted size is shown before installation",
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
      screen.queryByText(en["settings.packs.webgpu.notice.restartToUse"]),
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
        "settings.packs.webgpu.notice.restartToUse",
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
    const toggle = document.querySelector<HTMLButtonElement>(
      'button[aria-controls="settings-diagnostics"]',
    );
    assert.ok(toggle, "the diagnostics disclosure exists");
    await userEvent.setup().click(toggle);
    await settle();
    assert.ok(
      screen.getByText(catalog["settings.provider.refusal.driverUnsupported"]),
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
