// The main search field's rotating hint (SPEC-0014 §4.7): it types examples
// from the welcome tour, never carries a query, and honors reduced motion.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { afterEach, describe, test } from "node:test";

import { createElement } from "react";
import { screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import {
  GHOST_DELETE_MS,
  GHOST_GAP_MS,
  GHOST_HOLD_MS,
  GHOST_TYPE_MS,
  SearchPlaceholder,
} from "../../src/components/SearchPlaceholder.tsx";
import { SEARCH_TIPS } from "../../src/onboarding/onboarding.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";
import { renderApp, resetApp, settle } from "../support/app.tsx";

const catalog = en as Record<string, string>;
const tips = SEARCH_TIPS.map((tip) => catalog[tip.example]);

function ghostValue(container: ParentNode): string | null {
  return container.querySelector(".search-ghost-value")?.textContent ?? null;
}

function withReducedMotion(run: () => void) {
  const descriptor = Object.getOwnPropertyDescriptor(window, "matchMedia");
  Object.defineProperty(window, "matchMedia", {
    configurable: true,
    writable: true,
    value: () => ({
      matches: true,
      media: "(prefers-reduced-motion: reduce)",
      onchange: null,
      addListener: () => undefined,
      removeListener: () => undefined,
      addEventListener: () => undefined,
      removeEventListener: () => undefined,
      dispatchEvent: () => false,
    }),
  });
  try {
    run();
  } finally {
    if (descriptor) {
      Object.defineProperty(window, "matchMedia", descriptor);
    } else {
      delete (window as { matchMedia?: unknown }).matchMedia;
    }
  }
}

describe("rotating search hint", () => {
  afterEach(resetDom);

  test("placeholder_tips_exist_in_both_catalogs", () => {
    for (const tip of SEARCH_TIPS) {
      for (const locale of [en, pt] as Record<string, string>[]) {
        assert.equal(typeof locale[tip.example], "string", tip.example);
      }
    }
  });

  test("examples_cover_phrases_booleans_grouping_and_unary_operators", () => {
    assert.match(catalog["search.tour.tips.phrase.example"], /^".+"$/);
    const boolean = catalog["search.tour.tips.boolean.example"];
    assert.match(boolean, /^\(.+ OR .+\) AND \+\S+ -\S+$/);
    assert.match(catalog["search.tour.tips.ext.example"], /^ext:/);
    assert.match(catalog["search.tour.tips.folder.example"], /^in:/);
  });

  test("examples_fit_the_tour_code_column", () => {
    // The tour's code column fits 30 monospace characters at 12px (230px
    // minus padding and border). A longer example wraps mid-token.
    for (const tip of tips) {
      assert.ok(
        Array.from(tip).length <= 30,
        `${tip} is longer than 30 characters`,
      );
    }
  });

  test("the_hint_types_holds_deletes_and_moves_on", (t) => {
    t.mock.timers.enable({ apis: ["setTimeout"] });
    const view = renderLocalized(
      createElement(SearchPlaceholder, { active: true }),
    );
    const value = view.container.querySelector(".search-ghost-value");
    assert.ok(value);
    assert.equal(value.textContent, "");

    const first = Array.from(tips[0]);
    const second = Array.from(tips[1]);
    for (let index = 0; index < first.length; index += 1) {
      t.mock.timers.tick(GHOST_TYPE_MS);
      assert.equal(value.textContent, first.slice(0, index + 1).join(""));
    }

    // The complete example holds, then keeps its text while deletion begins.
    t.mock.timers.tick(GHOST_TYPE_MS);
    assert.equal(value.textContent, first.join(""));
    t.mock.timers.tick(GHOST_HOLD_MS);
    assert.equal(value.textContent, first.join(""));

    t.mock.timers.tick(GHOST_DELETE_MS);
    assert.equal(value.textContent, first.slice(0, -1).join(""));
    for (let index = 1; index < first.length; index += 1) {
      t.mock.timers.tick(GHOST_DELETE_MS);
    }
    assert.equal(value.textContent, "");

    // The next example starts only after the empty gap.
    t.mock.timers.tick(GHOST_DELETE_MS);
    assert.equal(value.textContent, "");
    t.mock.timers.tick(GHOST_GAP_MS);
    assert.equal(value.textContent, second[0]);
  });

  test("reduced_motion_shows_the_complete_first_example", () => {
    withReducedMotion(() => {
      const view = renderLocalized(
        createElement(SearchPlaceholder, { active: true }),
      );
      assert.equal(ghostValue(view.container), tips[0]);
    });
  });

  test("the_prefix_is_localized", () => {
    const view = renderLocalized(
      createElement(SearchPlaceholder, { active: true }),
      "pt",
    );
    assert.equal(
      view.container.querySelector(".search-ghost-prefix")?.textContent,
      pt["search.input.examplePrefix"],
    );
  });
});

describe("search field integration", () => {
  afterEach(resetApp);

  test("focus_hides_the_hint_and_blur_on_empty_restores_it", async () => {
    const user = userEvent.setup();
    const { fake } = renderApp("en");
    await settle();
    const input = screen.getByPlaceholderText(
      catalog["search.input.placeholder"],
    );
    const field = document.querySelector(".search-field");
    assert.ok(field);

    // The search field auto-focuses on mount, so the ghost writer stays hidden
    // and the native caret + static placeholder remain visible.
    assert.equal(document.activeElement, input);
    assert.equal(document.querySelector(".search-ghost"), null);
    assert.equal(field.classList.contains("has-ghost"), false);

    // Blurring while empty starts the animated hint.
    await user.tab();
    assert.notEqual(document.activeElement, input);
    const ghost = document.querySelector(".search-ghost");
    assert.ok(ghost, "the hinted example shows while empty and unfocused");
    assert.equal(ghost.getAttribute("aria-hidden"), "true");
    assert.equal(field.classList.contains("has-ghost"), true);
    assert.equal(
      fake.invocations.filter((call) => call.command === "start_search").length,
      0,
      "the hint never starts a search",
    );

    // Clicking the field stops the ghost writer immediately.
    await user.click(input);
    assert.equal(document.activeElement, input);
    assert.equal(document.querySelector(".search-ghost"), null);
    assert.equal(field.classList.contains("has-ghost"), false);

    // Blurring again brings the hint back, and Ctrl+K stops it again.
    await user.tab();
    assert.ok(document.querySelector(".search-ghost"));
    await user.keyboard("{Control>}k{/Control}");
    assert.equal(document.activeElement, input);
    assert.equal(document.querySelector(".search-ghost"), null);
    assert.equal(field.classList.contains("has-ghost"), false);

    // Typing and blurring keeps the hint hidden; clearing then blurring restores it.
    await user.type(input, "r");
    await user.tab();
    assert.equal(document.querySelector(".search-ghost"), null);

    await user.click(input);
    await user.keyboard("{Backspace}");
    assert.equal(
      document.querySelector(".search-ghost"),
      null,
      "clearing while still focused keeps the native caret unobstructed",
    );
    await user.tab();
    assert.ok(
      document.querySelector(".search-ghost"),
      "blurring the cleared draft brings the hint back",
    );
    assert.equal(
      fake.invocations.filter((call) => call.command === "start_search").length,
      0,
    );
  });

  test("search_input_never_hides_the_native_caret", () => {
    const css = readFileSync(
      new URL("../../src/App.css", import.meta.url),
      "utf8",
    );
    assert.doesNotMatch(
      css,
      /\.searchbox\s+input[^{]*\{[^}]*caret-color\s*:\s*transparent/,
    );
  });
});
