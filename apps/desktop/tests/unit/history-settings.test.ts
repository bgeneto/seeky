// Settings search-history switch and turn-off confirmation (SPEC-0014-R76,
// §5.14). Mounts the real `SettingsView` over the fake transport.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { act, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

import { createDesktopApi } from "../../src/api/desktop.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import { createSearchController } from "../../src/search/controller.ts";
import { resetHistoryGate } from "../../src/search/historyGate.ts";
import { createSettingsController } from "../../src/settings/controller.ts";
import { SettingsView } from "../../src/settings/SettingsView.tsx";
import {
  defaultHealthView,
  defaultStatus,
  fakeDesktopTransport,
} from "./desktop-fixtures.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";
import { openSettingsPage, PAGES } from "../support/settings.ts";

async function mountSettings(options: { searchHistoryEnabled?: boolean } = {}) {
  const fake = fakeDesktopTransport({
    searchHistoryEnabled: options.searchHistoryEnabled,
    searchHistory: [
      {
        id: "1",
        query: "existing query",
        filters: {},
        recorded_at_ms: 1_710_000_000_000,
      },
    ],
  });
  const api = createDesktopApi(fake.transport);
  const controller = createSettingsController(api);
  const view = renderLocalized(
    createElement(SettingsView, {
      controller,
      status: defaultStatus(),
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
    "en",
  );
  await act(async () => {
    await Promise.resolve();
  });
  await openSettingsPage("search");
  return { fake, api, controller, view };
}

function historySwitch(): HTMLInputElement {
  return screen.getByRole("switch", {
    name: en["settings.history.switch"],
  }) as HTMLInputElement;
}

describe("settings search-history switch (SPEC-0014-R76)", () => {
  afterEach(() => {
    resetDom();
    resetHistoryGate();
  });

  // SPEC-0014-R76
  test("history_switch_shows_the_engine_value", async () => {
    const first = await mountSettings({ searchHistoryEnabled: true });
    assert.ok(first.fake.commands().includes("search_history_enabled"));
    assert.equal(historySwitch().getAttribute("aria-checked"), "true");

    resetDom();
    resetHistoryGate();

    const second = await mountSettings({ searchHistoryEnabled: false });
    assert.ok(second.fake.commands().includes("search_history_enabled"));
    assert.equal(historySwitch().getAttribute("aria-checked"), "false");
  });

  // SPEC-0014-R76
  test("turning_history_off_stops_recording_immediately", async () => {
    const user = userEvent.setup();
    const { fake, api } = await mountSettings({ searchHistoryEnabled: true });
    const searchController = createSearchController(api);

    // Open the turn-off dialog by toggling the switch off.
    await user.click(historySwitch());
    const dialog = screen.getByRole("dialog");
    assert.ok(within(dialog).getByText(en["settings.history.disable.body"]));
    assert.equal(
      fake.commands().includes("set_search_history_enabled"),
      false,
      "opening the dialog does not yet call set_search_history_enabled",
    );

    // While the dialog is open, a committed search must not call record_search.
    searchController.setDraft("while dialog open");
    await act(async () => {
      await searchController.submit();
    });
    assert.equal(
      fake.commands().includes("record_search"),
      false,
      "recording stops immediately while the turn-off dialog is open",
    );
    searchController.stop();
  });

  // SPEC-0014-R76
  test("cancelling_history_off_keeps_entries_and_resumes_recording", async () => {
    const user = userEvent.setup();
    const { fake, api } = await mountSettings({ searchHistoryEnabled: true });
    const searchController = createSearchController(api);

    await user.click(historySwitch());
    const dialog = screen.getByRole("dialog");
    await user.click(
      within(dialog).getByRole("button", {
        name: en["settings.history.disable.cancel"],
      }),
    );

    assert.equal(screen.queryByRole("dialog"), null);
    assert.equal(
      fake.commands().includes("set_search_history_enabled"),
      false,
      "cancelling never calls set_search_history_enabled",
    );
    assert.equal(
      (await api.listSearchHistory()).length,
      1,
      "existing entries stay in place",
    );
    assert.equal(historySwitch().getAttribute("aria-checked"), "true");

    // Recording resumes after cancelling the dialog.
    searchController.setDraft("after cancel");
    await act(async () => {
      await searchController.submit();
    });
    const recorded = fake.invocations.filter(
      (c) => c.command === "record_search",
    );
    assert.equal(recorded.length, 1);
    assert.equal(recorded[0].args?.query, "after cancel");
    searchController.stop();
  });

  // SPEC-0014-R76
  test("confirming_history_off_calls_set_enabled_false", async () => {
    const user = userEvent.setup();
    const { fake, api } = await mountSettings({ searchHistoryEnabled: true });

    await user.click(historySwitch());
    const dialog = screen.getByRole("dialog");
    await user.click(
      within(dialog).getByRole("button", {
        name: en["settings.history.disable.confirm"],
      }),
    );

    const setCall = fake.invocations.find(
      (c) => c.command === "set_search_history_enabled",
    );
    assert.deepEqual(setCall?.args, { enabled: false });
    assert.equal(historySwitch().getAttribute("aria-checked"), "false");
    assert.equal((await api.listSearchHistory()).length, 0);
  });

  // SPEC-0014-R76
  test("turning_history_on_does_not_clear", async () => {
    const user = userEvent.setup();
    const { fake } = await mountSettings({ searchHistoryEnabled: false });

    assert.equal(historySwitch().getAttribute("aria-checked"), "false");
    await user.click(historySwitch());

    const setCall = fake.invocations.find(
      (c) => c.command === "set_search_history_enabled",
    );
    assert.deepEqual(setCall?.args, { enabled: true });
    assert.equal(
      fake.commands().includes("clear_search_history"),
      false,
      "turning history on never clears entries",
    );
    assert.equal(historySwitch().getAttribute("aria-checked"), "true");
  });

  // SPEC-0014-R76
  test("settings_has_no_history_retention_control", async () => {
    await mountSettings({ searchHistoryEnabled: true });
    assert.ok(historySwitch());
    for (const page of PAGES) {
      await openSettingsPage(page);
      const text = document.body.textContent ?? "";
      assert.equal(
        /\bretention\b|\bdays to keep\b|\bmax entries\b|\bdwell\b/i.test(text),
        false,
        `${page} offers no retention, count, or dwell control`,
      );
    }
    await userEvent.click(
      screen.getByRole("button", { name: en["settings.about.title"] }),
    );
    assert.ok(screen.getByText(en["settings.privacy.title"]));
    assert.equal(
      screen.queryByRole("switch", { name: en["settings.history.switch"] }),
      null,
    );
  });
});
