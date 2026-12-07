// SPEC-0014-R110 / ADR-0076: Start-at-login switch in Settings reflects the
// shell's OS registration reply and never toggles optimistically on failure.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { fireEvent, waitFor } from "@testing-library/react";

import { createDesktopApi } from "../../src/api/desktop.ts";
import { createSettingsController } from "../../src/settings/controller.ts";
import { SettingsView } from "../../src/settings/SettingsView.tsx";
import {
  defaultHealthView,
  defaultStatus,
  fakeDesktopTransport,
} from "./desktop-fixtures.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";

describe("start at login (SPEC-0014 R110)", () => {
  afterEach(resetDom);

  test("settings_autostart_switch_reflects_shell_reply_and_handles_errors", async () => {
    const fake = fakeDesktopTransport();
    const api = createDesktopApi(fake.transport);
    const controller = createSettingsController(api);

    const view = renderLocalized(
      createElement(SettingsView, {
        controller,
        status: defaultStatus(),
        health: defaultHealthView(),
        preference: "en",
        onPreference: () => {},
        themePreference: "system",
        onThemePreference: () => {},
        searchLimit: 24,
        onSearchLimitChange: () => undefined,
        probing: null,
        onChoosePolicy: () => {},
      }),
      "en",
    );

    const toggle = await waitFor(() => {
      const sw = view.getByRole("switch", { name: /start at login/i });
      assert.equal(sw.hasAttribute("disabled"), false);
      return sw;
    });
    assert.equal(toggle.getAttribute("aria-checked"), "false");

    // Enabling updates to the shell's reply.
    fireEvent.click(toggle);
    await waitFor(() =>
      assert.equal(toggle.getAttribute("aria-checked"), "true"),
    );

    // A failing write keeps the previous state and shows a localized alert.
    fake.failNext("set_autostart", "autostart-failed");
    fireEvent.click(toggle);
    const alert = await view.findByRole("alert");
    assert.match(alert.textContent ?? "", /start-at-login/i);
    assert.equal(toggle.getAttribute("aria-checked"), "true");
  });
});
