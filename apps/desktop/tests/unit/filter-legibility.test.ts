// F6 of docs/validation/2026-12-01-desktop-manual-validation.md: at the default
// window with the preview open, the date and size bounds were squeezed until
// their digits were clipped, and the entry convention belonged to the webview
// rather than to the app locale. SPEC-0014 R38, R41, §4.2, §4.11.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };

import { emptyFilterDraft } from "../../src/search/filters.ts";
import { SearchView } from "../../src/search/SearchView.tsx";
import { fakeSearch } from "./desktop-fixtures.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const APP_CSS = join(desktop, "src", "App.css");

const CATALOGS = { en, pt } as Record<"en" | "pt", Record<string, string>>;

async function mountFilters(locale: "en" | "pt"): Promise<void> {
  const user = userEvent.setup();
  const { controller } = fakeSearch();
  controller.setDraft("needle");
  controller.setFilterDraft(emptyFilterDraft());
  renderLocalized(
    createElement(SearchView, {
      controller,
      onOpenPreview: () => undefined,
      roots: [],
    }),
    locale,
  );
  // The panel is collapsed until the user opens it (R37).
  await user.click(
    screen.getByRole("button", {
      name: CATALOGS[locale]["search.filter.action.show"],
    }),
  );
}

function dateInputs(): HTMLInputElement[] {
  return [...document.querySelectorAll<HTMLInputElement>('input[type="date"]')];
}

afterEach(() => {
  resetDom();
});

describe("filter bounds stay legible (F6)", () => {
  test("the_date_pair_wraps_instead_of_clipping_its_digits", async () => {
    const css = await readFile(APP_CSS, "utf8");
    const pair = css.match(/\.filter-pair\s*\{([^}]*)\}/);
    assert.ok(pair, "the pair rule exists");
    assert.match(
      pair[1],
      /repeat\(auto-fit, minmax\(150px, 1fr\)\)/,
      "the pair wraps when the panel narrows",
    );
    assert.doesNotMatch(
      pair[1],
      /grid-template-columns:\s*1fr 1fr;/,
      "a fixed two-column split is what squeezed the fields",
    );
    const date = css.match(/\.filter-field input\[type="date"\]\s*\{([^}]*)\}/);
    assert.ok(date, "the date input has its own rule");
    assert.match(
      date[1],
      /min-width:\s*154px/,
      "a date never shrinks below its own content",
    );
  });

  test("the_date_fields_carry_the_portuguese_locale", async () => {
    await mountFilters("pt");
    const inputs = dateInputs();
    assert.equal(inputs.length, 2, "the after and before fields render");
    for (const input of inputs) {
      assert.equal(
        input.getAttribute("lang"),
        "pt-BR",
        "the native date control follows the app locale, not the webview's",
      );
    }
  });

  test("the_date_fields_carry_the_english_locale", async () => {
    await mountFilters("en");
    for (const input of dateInputs()) {
      assert.equal(input.getAttribute("lang"), "en");
    }
  });
});
