// "Ignore by name" in Settings (SPEC-0014-R129, ADR-0101).
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";

import { createElement } from "react";
import { act, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

import { PatternExclusions } from "../../src/exclusions/PatternExclusions.tsx";
import type { CatalogLocale } from "../../src/i18n/locale.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import { fakeExclusions, type FakeExclusions } from "./exclusions-fixtures.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";

async function renderPatterns(
  fake: FakeExclusions,
  locale: CatalogLocale = "en",
) {
  await act(async () => {
    renderLocalized(
      createElement(PatternExclusions, { controller: fake.controller }),
      locale,
    );
  });
  const catalog = locale === "pt" ? pt : en;
  return {
    user: userEvent.setup(),
    field: screen.getByRole<HTMLTextAreaElement>("textbox", {
      name: catalog["settings.indexing.ignore.label"],
    }),
    save: screen.getByRole("button", {
      name: catalog["settings.indexing.ignore.save"],
    }),
  };
}

describe("ignore by name", () => {
  afterEach(resetDom);

  // SPEC-0014-R129: with the keyboard alone, and only by the explicit action.
  test("the_patterns_are_saved_one_per_line", async () => {
    const fake = fakeExclusions({ exclusions: { patterns: ["*.tmp"] } });
    const { user, field, save } = await renderPatterns(fake);
    assert.equal(field.value, "*.tmp");
    await user.tab();
    assert.equal(document.activeElement, field);
    await user.keyboard("{Control>}{End}{/Control}{Enter}backup/{Enter}");
    assert.deepEqual(fake.previewed, [], "typing changes nothing");
    await user.tab();
    assert.equal(document.activeElement, save);
    await user.keyboard("{Enter}");
    assert.deepEqual(fake.saved, [
      { kind: "patterns", patterns: ["*.tmp", "backup/", ""] },
    ]);
    assert.equal(field.value, "*.tmp\nbackup/");
    assert.equal(
      screen.getByRole("status").textContent,
      en["settings.indexing.ignore.saved"],
    );
  });

  // SPEC-0014-R129
  test("a_refused_pattern_shows_its_reason", async () => {
    for (const [locale, reason] of [
      ["en", /\*\.\* needs at least one letter or number/],
      ["pt", /\*\.\* precisa de pelo menos uma letra ou um número/],
    ] as const) {
      const fake = fakeExclusions({
        preview: { refused: [{ text: "*.*", reason: "no_letter_or_digit" }] },
      });
      const { user, field, save } = await renderPatterns(fake, locale);
      await user.type(field, "backup/{Enter}*.*");
      await user.click(save);
      assert.match(screen.getByRole("alert").textContent ?? "", reason);
      assert.deepEqual(fake.saved, []);
      assert.equal(field.value, "backup/\n*.*", "the text stays to be fixed");
      resetDom();
    }
  });

  // SPEC-0014-R129
  test("the_patterns_confirmation_names_the_number_of_files", async () => {
    const fake = fakeExclusions({
      preview: { files: 1, examples: ["\\\\?\\D:\\Work\\draft.txt"] },
    });
    const { user, field, save } = await renderPatterns(fake);
    await user.type(field, "*draft*");
    await user.click(save);
    const dialog = screen.getByRole("dialog");
    assert.match(dialog.textContent ?? "", /Remove 1 file from/);
    assert.match(dialog.textContent ?? "", /D:\\Work\\draft\.txt/);
    assert.deepEqual(fake.saved, []);
    await user.keyboard("{Escape}");
    assert.equal(document.activeElement, save);
    assert.equal(field.value, "*draft*");

    await user.click(save);
    await user.tab();
    await user.keyboard("{Enter}");
    assert.deepEqual(fake.saved, [{ kind: "patterns", patterns: ["*draft*"] }]);
  });

  test("an_unreadable_pattern_list_can_be_replaced", async () => {
    const fake = fakeExclusions({ exclusions: { patterns_unreadable: true } });
    const { user, save } = await renderPatterns(fake);
    assert.match(
      screen.getByRole("alert").textContent ?? "",
      /can’t be read.*adds nothing new/,
    );
    await user.click(save);
    assert.deepEqual(fake.saved, [{ kind: "patterns", patterns: [""] }]);
    assert.equal(screen.queryByRole("alert"), null);
  });
});
