// The 1.0 Settings surface after ADR-0038: no NPU option and no OpenVINO IR
// path row, while the engine keeps its typed refusal for an explicit request
// (SPEC-0012-R8, §5.9) and diagnostics stay truthful.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { act, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

import { createDesktopApi } from "../../src/api/desktop.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import { createSettingsController } from "../../src/settings/controller.ts";
import { policyOptions } from "../../src/settings/providers.ts";
import { pathRows } from "../../src/settings/status.ts";
import { SettingsView } from "../../src/settings/SettingsView.tsx";
import type { Status } from "../../src/types.ts";
import {
  defaultHealthView,
  defaultStatus,
  fakeDesktopTransport,
} from "./desktop-fixtures.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";
import { openSettingsPage } from "../support/settings.ts";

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

async function settle(): Promise<void> {
  await act(async () => {
    for (let step = 0; step < 12; step += 1) await Promise.resolve();
  });
}

async function mountSettings(
  locale: "en" | "pt" = "en",
  status: Status = settingsStatus(),
) {
  const fake = fakeDesktopTransport({ status });
  const controller = createSettingsController(createDesktopApi(fake.transport));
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
    }),
    locale,
  );
  await settle();
  return { fake, controller, status, view };
}

async function openDisclosure(): Promise<void> {
  const user = userEvent.setup();
  await user.click(
    screen.getByRole("button", { name: en["settings.navigation.diagnostics"] }),
  );
  await user.click(
    screen.getByRole("button", {
      name: en["settings.navigation.configuration"],
    }),
  );
  await settle();
}

describe("1.0 offers no NPU surface (ADR-0038, ADR-0012)", () => {
  afterEach(resetDom);

  // ADR-0038 decision 1 and its consequences: 1.0 shows no NPU option that
  // does nothing, whatever the engine reports as available. The engine keeps
  // its typed refusal for an explicit request, which the Rust side proves
  // (`explicit_npu_request_keeps_a_typed_refusal`, SPEC-0012-R8).
  test("npu_option_is_hidden_in_a_1_0_build", async () => {
    for (const available of [
      ["cpu"],
      ["cpu", "npu"],
      ["cpu", "webgpu", "npu", "openvino"],
    ]) {
      const offer = policyOptions(available);
      assert.equal(
        offer.some((option) => option.id === "npu"),
        false,
        `no NPU option is offered for ${available.join(",")}`,
      );
      assert.ok(offer.some((option) => option.id === "auto"));
      assert.ok(offer.some((option) => option.id === "cpu"));
    }

    // Even when the engine reports an NPU backend, Settings renders no NPU row.
    await mountSettings(
      "en",
      settingsStatus({ backend: "npu", available_backends: ["cpu", "npu"] }),
    );
    await openSettingsPage("performance");
    assert.equal(
      screen.queryByText(/\bNPU\b/i),
      null,
      "the NPU option is not rendered",
    );
    assert.equal(
      screen.queryByText(/OpenVINO/i),
      null,
      "the OpenVINO detail line is not rendered",
    );
    // Neither catalog carries retired NPU or OpenVINO copy.
    for (const [name, catalog] of [
      ["en", en],
      ["pt", pt],
    ] as const) {
      const serialized = JSON.stringify(catalog);
      assert.equal(
        /\bNPU\b|OpenVINO|Intel AI Boost/i.test(serialized),
        false,
        `${name} catalog contains no retired NPU/OpenVINO copy`,
      );
    }
  });

  // ADR-0053 decision 2 and ADR-0038 decision 1: 1.0 ships no OpenVINO IR, so
  // its diagnostics path row is hidden while the real rows remain.
  test("openvino_ir_path_row_is_hidden_in_a_1_0_build", async () => {
    const status = settingsStatus({
      npu_model: "C:\\paths\\does-not-ship\\openvino-ir",
      model_root: "models",
      pdfium: "pdfium.dll",
      db_path: "index.db",
    });
    const rows = pathRows(status);
    assert.equal(
      rows.some((row) => String(row.label).includes("openvino")),
      false,
      "no OpenVINO IR row",
    );
    for (const label of [
      "settings.paths.embeddingModel",
      "settings.paths.pdfium",
      "settings.paths.database",
    ]) {
      assert.ok(
        rows.some((row) => row.label === label),
        `${label} is still reported`,
      );
    }
    assert.equal(
      rows.some((row) => row.value === status.npu_model),
      false,
      "the NPU model path is shown nowhere",
    );

    await mountSettings("en", status);
    await openDisclosure();
    assert.equal(
      screen.queryByText(/OpenVINO IR/i),
      null,
      "the view renders no OpenVINO IR row",
    );
    assert.equal(
      screen.queryByText("openvino-ir", { exact: false }),
      null,
      "the NPU path value is not rendered",
    );
    assert.ok(screen.getByText(en["settings.paths.embeddingModel"]));
  });
});
