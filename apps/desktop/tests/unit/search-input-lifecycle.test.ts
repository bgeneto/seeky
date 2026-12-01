// F1 of docs/validation/2026-12-01-desktop-manual-validation.md: a `tauri dev`
// session focused the query field but discarded typing and paste. The dev build
// mounts the app under React StrictMode (src/main.tsx), whose effect replay runs
// setup, cleanup, setup without remounting; a cleanup that disposes the
// controller the view keeps rendering leaves the draft frozen and Enter inert.
// These tests mount the composition root exactly as `main.tsx` does and drive
// the field through the DOM (SPEC-0014 R18, R23, §5.6, §6.4 WP-7.3).
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { act, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

import en from "../../src/i18n/locales/en.json" with { type: "json" };
import { makeHit, makeUpdate } from "./search-fixtures.ts";
import { renderApp, resetApp, settle } from "../support/app.tsx";

const catalog = en as Record<string, string>;

function queryField(): HTMLInputElement {
  return screen.getByPlaceholderText(
    catalog["search.input.placeholder"],
  ) as HTMLInputElement;
}

/** The `start_search` calls the shell received, with their arguments. */
function submissions(fake: ReturnType<typeof renderApp>["fake"]) {
  return fake.invocations.filter((call) => call.command === "start_search");
}

afterEach(() => {
  resetApp();
});

describe("query field lifecycle under Strict Mode (F1)", () => {
  test("typing_updates_the_draft_after_the_strict_mode_effect_replay", async () => {
    const user = userEvent.setup();
    renderApp("en");
    await settle();
    const input = queryField();
    assert.equal(input.value, "", "the field starts empty");

    await user.type(input, "renewal");

    assert.equal(
      screen.getByPlaceholderText(catalog["search.input.placeholder"]).value,
      "renewal",
      "typing reaches the store the field renders",
    );
  });

  test("paste_updates_the_draft_after_the_strict_mode_effect_replay", async () => {
    const user = userEvent.setup();
    renderApp("en");
    await settle();
    const input = queryField();

    await user.click(input);
    await user.paste("renewal contract");

    assert.equal(
      screen.getByPlaceholderText(catalog["search.input.placeholder"]).value,
      "renewal contract",
      "paste reaches the store the field renders",
    );
  });

  test("enter_starts_the_search_over_the_session_channel", async () => {
    const user = userEvent.setup();
    const { fake } = renderApp("en");
    await settle();
    const input = queryField();

    await user.type(input, "renewal{Enter}");
    await settle();

    const calls = submissions(fake);
    assert.equal(calls.length, 1, "Enter starts exactly one session");
    assert.equal(calls[0].args?.query, "renewal", "the draft is the query");
    assert.equal(fake.channels.length, 1, "the session channel is opened");

    act(() => {
      fake.emitSearch(
        0,
        makeUpdate({
          is_final: true,
          stage: "refined",
          hits: [makeHit("a", 1)],
        }),
      );
    });
    await settle();
    assert.equal(
      screen.getByPlaceholderText(catalog["search.input.placeholder"]).value,
      "renewal",
      "the applied emission leaves the draft intact",
    );
    assert.ok(
      screen.getByText(catalog["search.results.label"]),
      "the results view renders the emission",
    );
  });

  test("escape_cancels_the_active_session_after_the_replay", async () => {
    const user = userEvent.setup();
    const { fake } = renderApp("en");
    await settle();
    const input = queryField();

    await user.type(input, "renewal{Enter}");
    await settle();
    assert.equal(submissions(fake).length, 1, "one session was admitted");

    await user.keyboard("{Escape}");
    await settle();

    assert.ok(
      fake.commands().includes("cancel_search"),
      "Escape still cancels the active session",
    );
  });
});
