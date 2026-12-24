// WP-3.8 slice 4: OCR Settings switch component tests (ADR-0049, SPEC-0009 R6).
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { act, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

import { createDesktopApi } from "../../src/api/desktop.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import { createSettingsController } from "../../src/settings/controller.ts";
import { SettingsView } from "../../src/settings/SettingsView.tsx";
import {
  defaultHealthView,
  defaultStatus,
  fakeDesktopTransport,
  type FakeTransportOptions,
} from "./desktop-fixtures.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";
import { openSettingsPage } from "../support/settings.ts";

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
  const view = renderLocalized(
    createElement(SettingsView, {
      controller,
      status: options.status ?? defaultStatus(),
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
  await openSettingsPage("indexing", locale);
  return { fake, controller, view };
}

describe("OCR Settings switch (WP-3.8 slice 4, ADR-0049)", () => {
  afterEach(resetDom);

  test("ocr_switch_defaults_on_and_shows_engine_value", async () => {
    const { view } = await mountSettings("en");
    const sw = screen.getByRole("switch", {
      name: en["settings.indexing.ocr.label"],
    });
    assert.equal(sw.getAttribute("aria-checked"), "true");
    view.unmount();

    await mountSettings("en", { ocrEnabled: false });
    const offSw = screen.getByRole("switch", {
      name: en["settings.indexing.ocr.label"],
    });
    assert.equal(offSw.getAttribute("aria-checked"), "false");
  });

  test("ocr_switch_toggles_through_engine_and_never_downloads_when_off", async () => {
    const { fake } = await mountSettings("en", { ocrEnabled: true });
    const sw = screen.getByRole("switch", {
      name: en["settings.indexing.ocr.label"],
    });
    await userEvent.setup().click(sw);
    await settle();

    const calls = fake.invocations.filter(
      (call) => call.command === "set_ocr_enabled",
    );
    assert.equal(calls.length, 1);
    assert.deepEqual(calls[0]?.args, { enabled: false });
    assert.equal(sw.getAttribute("aria-checked"), "false");
    assert.equal(
      fake.commands().includes("apply_first_run"),
      false,
      "turning OCR off never triggers a download",
    );
  });

  test("ocr_switch_renders_in_english_and_portuguese", async () => {
    for (const [locale, catalog] of [
      ["en", en],
      ["pt", pt],
    ] as const) {
      resetDom();
      await mountSettings(locale);
      assert.ok(screen.getByText(catalog["settings.indexing.ocr.label"]));
      assert.ok(screen.getByText(catalog["settings.indexing.ocr.effect"]));
      assert.ok(screen.getByText(catalog["settings.indexing.ocr.note"]));
    }
  });

  test("indexing_options_tab_from_pdf_ocr_to_image_ocr_to_source_code", async () => {
    await mountSettings();
    const user = userEvent.setup();
    screen
      .getByRole("switch", { name: en["settings.indexing.ocr.label"] })
      .focus();
    await user.tab();
    assert.deepEqual(
      document.activeElement,
      screen.getByRole("switch", {
        name: en["settings.indexing.imageOcr.label"],
      }),
    );
    await user.tab();
    assert.deepEqual(
      document.activeElement,
      screen.getByRole("switch", { name: en["settings.indexing.code.label"] }),
    );
  });
});
