// SPEC-0014-R108, R109 / ADR-0076: global shortcut recorder, Settings controls,
// conflict/Wayland messaging, and focus-search activation.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { fireEvent, waitFor } from "@testing-library/react";

import { createDesktopApi } from "../../src/api/desktop.ts";
import { createSettingsController } from "../../src/settings/controller.ts";
import { SettingsView } from "../../src/settings/SettingsView.tsx";
import {
  shortcutErrorKey,
  shortcutFromKeyEvent,
  shortcutStatusNoticeKey,
} from "../../src/settings/shortcut.ts";
import {
  defaultHealthView,
  defaultStatus,
  fakeDesktopTransport,
} from "./desktop-fixtures.ts";
import { renderApp, resetApp, settle } from "../support/app.tsx";
import { renderLocalized, resetDom } from "../support/render.tsx";

describe("global shortcut (SPEC-0014 R108, R109)", () => {
  afterEach(resetDom);

  test("global_shortcut_recorder_formats_and_validates_key_combos", () => {
    assert.deepEqual(
      shortcutFromKeyEvent({
        key: "Escape",
        code: "Escape",
        ctrlKey: false,
        altKey: false,
        shiftKey: false,
        metaKey: false,
      }),
      { kind: "cancel" },
    );
    assert.deepEqual(
      shortcutFromKeyEvent({
        key: "Control",
        code: "ControlLeft",
        ctrlKey: true,
        altKey: false,
        shiftKey: false,
        metaKey: false,
      }),
      { kind: "ignore" },
    );
    assert.deepEqual(
      shortcutFromKeyEvent({
        key: " ",
        code: "Space",
        ctrlKey: false,
        altKey: false,
        shiftKey: false,
        metaKey: false,
      }),
      { kind: "invalid" },
    );
    assert.deepEqual(
      shortcutFromKeyEvent({
        key: "k",
        code: "KeyK",
        ctrlKey: true,
        altKey: false,
        shiftKey: true,
        metaKey: false,
      }),
      { kind: "shortcut", value: "Ctrl+Shift+K" },
    );
    assert.deepEqual(
      shortcutFromKeyEvent({
        key: " ",
        code: "Space",
        ctrlKey: false,
        altKey: true,
        shiftKey: false,
        metaKey: false,
      }),
      { kind: "shortcut", value: "Alt+Space" },
    );

    assert.equal(
      shortcutErrorKey("shortcut-conflict"),
      "settings.shortcut.error.conflict",
    );
    assert.equal(
      shortcutErrorKey("shortcut-unsupported"),
      "settings.shortcut.error.unsupportedWayland",
    );
    assert.equal(
      shortcutStatusNoticeKey("unsupported_wayland"),
      "settings.shortcut.status.unsupportedWayland",
    );
    assert.equal(shortcutStatusNoticeKey("registered"), null);
  });

  test("settings_shortcut_control_saves_resets_clears_and_shows_conflicts", async () => {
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

    const recorder = await view.findByRole("button", {
      name: /global shortcut/i,
    });
    await waitFor(() => assert.equal(recorder.textContent, "Alt+Space"));

    // Click to record and press Ctrl+Shift+K.
    fireEvent.click(recorder);
    assert.equal(recorder.getAttribute("aria-pressed"), "true");
    fireEvent.keyDown(recorder, {
      key: "k",
      code: "KeyK",
      ctrlKey: true,
      shiftKey: true,
    });
    await waitFor(() => assert.equal(recorder.textContent, "Ctrl+Shift+K"));

    // Reset button appears and restores Alt+Space.
    const reset = view.getByRole("button", { name: /^reset$/i });
    fireEvent.click(reset);
    await waitFor(() => assert.equal(recorder.textContent, "Alt+Space"));

    // Disable button clears the shortcut.
    const disable = view.getByRole("button", { name: /^disable$/i });
    fireEvent.click(disable);
    await waitFor(() => assert.equal(recorder.textContent, "Off"));

    // Conflict error from shell is localized and shown as an alert.
    fake.failNext("set_global_shortcut", "shortcut-conflict");
    fireEvent.click(recorder);
    fireEvent.keyDown(recorder, {
      key: " ",
      code: "Space",
      ctrlKey: true,
      altKey: true,
    });
    const alert = await view.findByRole("alert");
    assert.match(alert.textContent ?? "", /already in use/i);
  });

  test("shortcut_focus_event_switches_to_search_and_focuses_input", async () => {
    const { fake, view } = renderApp("en");
    await settle();

    // Navigate away to Settings first.
    fireEvent.click(view.getByRole("button", { name: /^settings$/i }));
    await view.findByRole("heading", { name: /^preferences$/i });

    // Emit the global shortcut event from the shell.
    fake.emit("shortcut-focus-search", undefined);
    await settle();

    const searchInput = await waitFor(() => {
      const el = document.getElementById("search-query");
      assert.ok(el instanceof HTMLInputElement);
      return el;
    });
    await waitFor(() => assert.equal(document.activeElement, searchInput));
    resetApp();
  });
});
