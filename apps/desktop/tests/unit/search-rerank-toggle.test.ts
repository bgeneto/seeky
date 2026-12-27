// Main Search bar rerank switch: toggles progressive reranking in place and
// immediately re-runs the active search so the user sees the reordered results
// without switching to Settings and pressing Enter again.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { act, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import { renderApp, resetApp, settle, submitQuery } from "../support/app.tsx";
import { defaultCapabilities } from "./desktop-fixtures.ts";
import { makeHit, makeUpdate } from "./search-fixtures.ts";
import { openSettingsPage } from "../support/settings.ts";

const EN = en as Record<string, string>;
const PT = pt as Record<string, string>;

afterEach(() => {
  resetApp();
});

describe("main search bar rerank switch", () => {
  test("search_rerank_switch_toggles_setting_and_reruns_active_query_in_place", async () => {
    const user = userEvent.setup();
    const { fake } = renderApp("en", { rerankingEnabled: false });
    await settle();

    await submitQuery("quantum wells");

    act(() => {
      fake.emitSearch(
        0,
        makeUpdate({
          sequence: 0,
          stage: "hybrid",
          hits: [makeHit("first", 1), makeHit("second", 1)],
          is_final: true,
        }),
      );
    });

    assert.equal(
      fake.invocations.filter((call) => call.command === "start_search").length,
      1,
    );

    const rerankSwitch = screen.getByRole("switch", {
      name: EN["search.rerank.label"],
    });
    assert.equal(rerankSwitch.getAttribute("aria-checked"), "false");

    await user.click(rerankSwitch);
    await settle();

    assert.equal(rerankSwitch.getAttribute("aria-checked"), "true");
    const setCalls = fake.invocations.filter(
      (call) => call.command === "set_reranking_enabled",
    );
    assert.equal(setCalls.length, 1);
    assert.deepEqual(setCalls[0].args, { enabled: true });

    const searchCalls = fake.invocations.filter(
      (call) => call.command === "start_search",
    );
    assert.equal(
      searchCalls.length,
      2,
      "toggling rerank on immediately re-runs the active search",
    );
    assert.equal(searchCalls[1].args?.query, "quantum wells");

    act(() => {
      fake.emitSearch(
        1,
        makeUpdate({
          session_id: 2,
          sequence: 0,
          stage: "reranked",
          hits: [makeHit("second", 1), makeHit("first", 1)],
          is_final: true,
        }),
      );
    });
    const titles = screen
      .getAllByRole("option")
      .map((row) => row.querySelector(".result-title")?.textContent);
    assert.deepEqual(titles, ["title-second", "title-first"]);

    await user.click(rerankSwitch);
    await settle();

    assert.equal(rerankSwitch.getAttribute("aria-checked"), "false");
    assert.equal(
      fake.invocations.filter((call) => call.command === "start_search").length,
      3,
      "toggling rerank off immediately re-runs the active search",
    );
  });

  test("search_rerank_switch_persists_without_searching_when_no_query_submitted", async () => {
    const user = userEvent.setup();
    const { fake } = renderApp("en", { rerankingEnabled: false });
    await settle();

    const input = screen.getByLabelText(EN["search.input.label"]);
    // One letter: no live search takes it (`minAutoLength`), however slow the
    // computer is.
    await user.type(input, "d");

    const rerankSwitch = screen.getByRole("switch", {
      name: EN["search.rerank.label"],
    });
    await user.click(rerankSwitch);
    await settle();

    assert.equal(rerankSwitch.getAttribute("aria-checked"), "true");
    assert.equal(
      fake.invocations.filter(
        (call) => call.command === "set_reranking_enabled",
      ).length,
      1,
    );
    assert.equal(
      fake.invocations.filter((call) => call.command === "start_search").length,
      0,
      "toggling rerank does not start a search before the user submits",
    );
  });

  test("search_rerank_switch_stays_in_sync_with_settings_view", async () => {
    const user = userEvent.setup();
    renderApp("en", { rerankingEnabled: false });
    await settle();

    const searchSwitch = screen.getByRole("switch", {
      name: EN["search.rerank.label"],
    });
    await user.click(searchSwitch);
    await settle();
    assert.equal(searchSwitch.getAttribute("aria-checked"), "true");

    await user.click(screen.getByRole("button", { name: EN["nav.settings"] }));
    await settle();
    await openSettingsPage("search");

    const settingsSwitch = screen.getByRole("switch", {
      name: EN["settings.search.reranking.label"],
    });
    assert.equal(
      settingsSwitch.getAttribute("aria-checked"),
      "true",
      "Settings reflects the value toggled from the Search view",
    );

    await user.click(settingsSwitch);
    await settle();
    assert.equal(settingsSwitch.getAttribute("aria-checked"), "false");

    await user.click(
      within(
        screen.getByRole("navigation", { name: EN["nav.label"] }),
      ).getByRole("button", { name: EN["nav.search"] }),
    );
    await settle();

    assert.equal(
      screen
        .getByRole("switch", { name: EN["search.rerank.label"] })
        .getAttribute("aria-checked"),
      "false",
      "Search view reflects the value toggled from Settings",
    );
  });

  test("search_rerank_switch_is_hidden_when_reranker_pack_is_not_installed", async () => {
    renderApp("en", {
      rerankingEnabled: false,
      capabilities: {
        capabilities: defaultCapabilities(),
        packs: [
          {
            id: "hs-rerank-1",
            kind: "rerank",
            bytes: 120_000_000,
            spdx: "Apache-2.0",
            installed: false,
          },
        ],
      },
    });
    await settle();

    assert.equal(
      screen.queryByRole("switch", { name: EN["search.rerank.label"] }),
      null,
      "switch is hidden until the reranker pack is installed",
    );

    resetApp();

    renderApp("en", {
      rerankingEnabled: false,
      capabilities: {
        capabilities: defaultCapabilities(),
        packs: [
          {
            id: "hs-rerank-1",
            kind: "rerank",
            bytes: 120_000_000,
            spdx: "Apache-2.0",
            installed: true,
          },
        ],
      },
    });
    await settle();

    assert.ok(
      screen.getByRole("switch", { name: EN["search.rerank.label"] }),
      "switch is visible when the reranker pack is installed",
    );
  });

  test("search_rerank_switch_localizes_in_portuguese", async () => {
    renderApp("pt", { rerankingEnabled: true });
    await settle();

    const rerankSwitch = screen.getByRole("switch", {
      name: PT["search.rerank.label"],
    });
    assert.equal(rerankSwitch.getAttribute("aria-checked"), "true");
  });
});
