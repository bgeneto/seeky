// SPEC-0014-R113 and ADR-0082: a local cap on the next typed search request.
import assert from "node:assert/strict";
import { afterEach, test } from "node:test";
import { act, fireEvent, screen, within } from "@testing-library/react";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import { renderApp, resetApp, settle } from "../support/app.tsx";
import type { FakeDesktop } from "./desktop-fixtures.ts";
import { makeHit, makeUpdate } from "./search-fixtures.ts";
import { openSettingsPage } from "../support/settings.ts";

const STORAGE_KEY = "seeky.ui.searchLimit.v1";

afterEach(resetApp);

async function submitSearch(fake: FakeDesktop, query: string) {
  const workspace = screen.getByRole("navigation", { name: en["nav.label"] });
  fireEvent.click(
    within(workspace).getByRole("button", { name: en["nav.search"] }),
  );
  const input = screen.getByRole("textbox", { name: "Search files" });
  fireEvent.change(input, { target: { value: query } });
  fireEvent.keyDown(input, { key: "Enter" });
  await settle();

  const requests = fake.invocations.filter(
    (call) => call.command === "start_search" && call.args?.query === query,
  );
  assert.equal(requests.length, 1);
  return requests[0]?.args?.limit;
}

async function openSlider(locale: "en" | "pt" = "en") {
  const catalog = locale === "en" ? en : pt;
  fireEvent.click(
    screen.getByRole("button", { name: catalog["nav.settings"] }),
  );
  await openSettingsPage("search", locale);
  const slider = screen.getByRole("slider", {
    name:
      locale === "en"
        ? "Maximum results per search"
        : "Máximo de resultados por busca",
  });
  assert.ok(slider instanceof HTMLInputElement);
  return slider;
}

test("desktop_search_limit_defaults_to_24", async () => {
  const { fake } = renderApp();
  await settle();
  assert.equal(await submitSearch(fake, "default limit"), 24);
  const slider = await openSlider();
  assert.equal(slider.value, "24");
  assert.equal(slider.min, "10");
  assert.equal(slider.max, "50");
  assert.equal(slider.step, "1");
  assert.ok(screen.getByText("24", { selector: "output" }));
});

test("desktop_search_limit_is_saved_and_applied_to_new_searches", async () => {
  const { fake, view } = renderApp();
  await settle();
  for (const limit of [50, 10]) {
    const before = fake
      .commands()
      .filter((command) => command === "start_search").length;
    fireEvent.change(await openSlider(), { target: { value: String(limit) } });
    assert.equal(window.localStorage.getItem(STORAGE_KEY), String(limit));
    assert.equal(
      fake.commands().filter((command) => command === "start_search").length,
      before,
    );
    assert.equal(await submitSearch(fake, "test limit " + limit), limit);
    const update = makeUpdate({
      session_id: before + 1,
      hits: Array.from({ length: limit }, (_, index) =>
        makeHit(String(index), index),
      ),
      is_final: true,
    });
    act(() => fake.emitSearch(before, update));
    assert.equal(screen.getAllByRole("option").length, limit);
  }

  view.unmount();
  const fresh = renderApp();
  await settle();
  assert.equal((await openSlider()).value, "10");
  assert.equal(await submitSearch(fresh.fake, "persisted limit"), 10);
});

test("desktop_search_limit_recovers_from_invalid_storage", async () => {
  for (const value of ["9", "51", "24.5", "invalid"]) {
    resetApp();
    window.localStorage.setItem(STORAGE_KEY, value);
    const { fake } = renderApp();
    await settle();
    assert.equal((await openSlider()).value, "24");
    assert.equal(await submitSearch(fake, "invalid preference"), 24);
  }
});

test("desktop_search_limit_is_localized_in_portuguese", async () => {
  renderApp("pt");
  await settle();
  assert.equal((await openSlider("pt")).value, "24");
  assert.ok(screen.getByText("Aplica-se às próximas buscas."));
});
