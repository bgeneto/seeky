// The line of text of a result row (SPEC-0014-R140), over the real
// `SearchView` and a fake transport.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { act, screen } from "@testing-library/react";

import type { SearchUpdate } from "../../src/api/types.ts";
import type { CatalogLocale } from "../../src/i18n/locale.ts";
import { SearchView } from "../../src/search/SearchView.tsx";
import { fakeSearch } from "./desktop-fixtures.ts";
import { makeHit, makeSnippet, makeUpdate } from "./search-fixtures.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");

const NO_PASSAGE = {
  en: "No passage of this file can be shown.",
  pt: "Não é possível mostrar um trecho deste arquivo.",
};

async function mountSearch(query: string, locale: CatalogLocale = "en") {
  const { fake, controller } = fakeSearch();
  controller.setDraft(query);
  renderLocalized(
    createElement(SearchView, {
      controller,
      onOpenPreview: () => {},
      roots: [],
    }),
    locale,
  );
  await act(async () => {
    await controller.submit();
  });
  return (update: SearchUpdate) =>
    act(() => {
      fake.emitSearch(0, update);
    });
}

/** The line of text of each row, in the order of the list. */
function lines(): string[] {
  return screen
    .getAllByRole("option")
    .map((row) => row.querySelector(".result-snippet")?.textContent ?? "");
}

describe("the line of text of a row (SPEC-0014-R140)", () => {
  afterEach(resetDom);

  test("a_row_has_its_text_line_from_the_first_list_on", async () => {
    const emit = await mountSearch("needle");
    const file = makeHit("c", 0, 1, {
      unit: "file",
      no_text: "empty",
      snippet: "",
    });
    emit(
      makeUpdate({
        sequence: 0,
        stage: "instant",
        hits: [
          makeHit("a", 1, 1, { snippet: "the first passage" }),
          makeHit("b", 1, 1, { snippet: "" }),
          file,
        ],
        snippets: [makeSnippet(0)],
      }),
    );
    assert.equal(lines()[0], "the first passage");
    assert.equal(lines()[1], NO_PASSAGE.en);
    assert.ok(lines()[2].trim().length > 0, "a file without text says why");
    assert.notEqual(lines()[2], NO_PASSAGE.en);

    // A better list changes the text where it stands: the same node, for a row
    // that also moves.
    const before = screen.getAllByRole("option")[0];
    const text = before.querySelector(".result-snippet");
    emit(
      makeUpdate({
        sequence: 1,
        stage: "hybrid",
        hits: [
          makeHit("b", 2, 1, { snippet: "found by meaning" }),
          makeHit("a", 2, 1, { snippet: "a better passage" }),
          file,
        ],
        snippets: [makeSnippet(0), makeSnippet(1)],
      }),
    );
    assert.equal(screen.getAllByRole("option")[1], before);
    assert.equal(before.querySelector(".result-snippet"), text);
    assert.equal(text?.textContent, "a better passage");

    // The line reserves its two lines, so that a shorter or longer text does
    // not move the rows below it.
    const css = await readFile(join(desktop, "src", "App.css"), "utf8");
    const rule = /\.result-snippet\s*\{([^}]*)\}/.exec(css)?.[1] ?? "";
    assert.match(rule, /line-height:\s*1\.45;/);
    assert.match(rule, /min-height:\s*calc\(2 \* 1\.45em\);/);
  });

  test("a_row_has_its_text_line_in_portuguese", async () => {
    const emit = await mountSearch("needle", "pt");
    emit(
      makeUpdate({
        sequence: 0,
        stage: "instant",
        hits: [makeHit("a", 1, 1, { snippet: " \n " })],
      }),
    );
    assert.deepEqual(lines(), [NO_PASSAGE.pt]);
  });

  test("a_version_number_keeps_the_snippets", async () => {
    // Such a query ends at the second list: nothing comes after it to fill an
    // empty line.
    const emit = await mountSearch("2.4.1");
    const hits = [makeHit("a", 1, 1, { snippet: "release 2.4.1 is out" })];
    emit(
      makeUpdate({
        sequence: 0,
        stage: "instant",
        hits,
        snippets: [makeSnippet(0)],
      }),
    );
    assert.deepEqual(lines(), ["release 2.4.1 is out"]);
    emit(
      makeUpdate({
        sequence: 1,
        stage: "hybrid",
        is_final: true,
        hits,
        snippets: [makeSnippet(0)],
      }),
    );
    assert.deepEqual(lines(), ["release 2.4.1 is out"]);
  });
});
