// SPEC-0014-R139: each row says why it is there, over the real `SearchView`
// and a fake transport, and no surface shows a score.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { act, screen } from "@testing-library/react";

import type {
  HitWhy,
  QueryWord,
  SearchHit,
  SearchUpdate,
} from "../../src/api/types.ts";
import type { CatalogLocale } from "../../src/i18n/locale.ts";
import { PreviewPane } from "../../src/preview/PreviewPane.tsx";
import { rowReasons } from "../../src/search/rowReasons.ts";
import { SearchView } from "../../src/search/SearchView.tsx";
import { fakeSearch } from "./desktop-fixtures.ts";
import { makeHit, makeSnippet, makeUpdate } from "./search-fixtures.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");

function words(...list: (string | [string, boolean])[]): QueryWord[] {
  return list.map((entry) =>
    typeof entry === "string"
      ? { word: entry, whole_text: true }
      : { word: entry[0], whole_text: entry[1] },
  );
}

/** `"n"` name, `"f"` folder, `"t"` text, for each word the file has. */
function why(hitIndex: number, has: Record<number, string>): HitWhy {
  return {
    hit_index: hitIndex,
    words: Object.entries(has).map(([word, places]) => ({
      word: Number(word),
      in_name: places.includes("n"),
      in_folder: places.includes("f"),
      in_text: places.includes("t"),
    })),
  };
}

async function mountSearch(query: string, locale: CatalogLocale) {
  const { fake, controller } = fakeSearch();
  controller.setDraft(query);
  const view = renderLocalized(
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
  return {
    view,
    controller,
    emit: (update: Partial<SearchUpdate> & { hits: SearchHit[] }) => {
      const { hits, ...rest } = update;
      act(() => {
        fake.emitSearch(0, {
          ...makeUpdate({ is_final: true, stage: "refined", hits }),
          ...rest,
        });
      });
    },
  };
}

function rows() {
  return screen.getAllByRole("option");
}

function reasonOf(row: HTMLElement): string | null {
  return row.querySelector(".result-why")?.textContent ?? null;
}

function textOf(row: HTMLElement): string {
  return row.querySelector(".result-snippet")?.textContent ?? "";
}

function noWordLine(): string | null {
  return document.querySelector(".result-no-word")?.textContent ?? null;
}

const SENTENCES = {
  en: {
    row: "In the name: budget · In the folder: garden · In the text: forecast, tax · Missing: rain",
    meaning: "Found by meaning",
    noneInText: "Its text has none of the words of your search.",
    noWord: "No file has any word of your search.",
    noWordFiltered:
      "No file that your filters allow has any word of your search.",
  },
  pt: {
    row: "No nome: budget · Na pasta: garden · No texto: forecast e tax · Faltam: rain",
    meaning: "Encontrado pelo significado",
    noneInText: "O texto deste arquivo não tem nenhuma das palavras da busca.",
    noWord: "Nenhum arquivo tem alguma palavra da sua busca.",
    noWordFiltered:
      "Nenhum arquivo permitido pelos filtros tem alguma palavra da sua busca.",
  },
} as const;

for (const locale of ["en", "pt"] as const) {
  const say = SENTENCES[locale];
  describe(`why a row is there, ${locale} (SPEC-0014-R139)`, () => {
    afterEach(resetDom);

    test("a_row_names_the_words_it_lacks", async () => {
      const { emit } = await mountSearch("budget", locale);
      emit({
        hits: [makeHit("a", 1), makeHit("b", 2)],
        words: words("budget", "garden", "forecast", "tax", "rain", [
          "de",
          false,
        ]),
        // A word in several places is said once, under the first of them.
        why: [
          why(0, { 0: "nft", 1: "ft", 2: "t", 3: "t" }),
          why(1, { 0: "t", 5: "t" }),
        ],
        no_word: false,
      });
      const [first, second] = rows();
      assert.equal(reasonOf(first), say.row);
      // A word that was not searched in the whole text is never missing.
      assert.ok(!reasonOf(second)?.includes("de,"));
      assert.ok(!/(Missing|Faltam):.*\bde\b/.test(reasonOf(second) ?? ""));
      assert.ok(
        /(In the text: budget, de|No texto: budget e de)/.test(
          reasonOf(second) ?? "",
        ),
      );
      // The line is part of the description of the row.
      const described = first.getAttribute("aria-describedby") ?? "";
      assert.equal(document.getElementById(described)?.textContent, say.row);
      assert.equal(textOf(first), "snippet of a");
      assert.equal(noWordLine(), null);
    });

    test("a_row_found_by_meaning_says_so", async () => {
      const { emit } = await mountSearch("budget", locale);
      emit({
        hits: [makeHit("a", 1, 1, { matched: ["semantic"] })],
        words: words("budget"),
        why: [why(0, {})],
        no_word: false,
      });
      assert.equal(reasonOf(rows()[0]), say.meaning);
      // Meaning found it, so its passage is the reason and stays.
      assert.equal(textOf(rows()[0]), "snippet of a");
    });

    test("a_hit_by_name_does_not_show_an_unrelated_text", async () => {
      const { emit } = await mountSearch("budget", locale);
      const byName = { matched: ["filename"] };
      emit({
        is_final: false,
        hits: [
          makeHit("a", 1, 1, byName),
          makeHit("b", 2, 1, { ...byName, snippet: "" }),
          makeHit("c", 0, 1, {
            ...byName,
            unit: "file",
            no_text: "empty",
            snippet: "",
          }),
        ],
        words: words("budget"),
        why: [why(0, { 0: "n" }), why(1, { 0: "n" }), why(2, { 0: "n" })],
        no_word: false,
      });
      const [first, second, file] = rows();
      assert.equal(textOf(first), say.noneInText);
      assert.equal(textOf(second), say.noneInText);
      // A file without text says why it has none (R131).
      assert.notEqual(textOf(file), say.noneInText);
      assert.ok(textOf(file).length > 0);

      // With a word that was not searched in the whole text nobody knows.
      emit({
        sequence: 1,
        hits: [makeHit("a", 1, 1, byName)],
        words: words("budget", ["de", false]),
        why: [why(0, { 0: "n" })],
        no_word: false,
      });
      assert.equal(textOf(rows()[0]), "snippet of a");
    });

    test("a_list_without_any_word_says_so_first", async () => {
      const found = {
        hits: [makeHit("a", 1, 1, { matched: ["semantic"] })],
        words: words("budget"),
        why: [why(0, {})],
      };
      const filtered = {
        mode: "pushdown",
        applications: [],
        examined: 1,
        matched: 1,
        returned: 1,
        possibly_incomplete: false,
      } as const;
      for (const [filter, line] of [
        [null, say.noWord],
        [filtered, say.noWordFiltered],
      ] as const) {
        const { emit, controller } = await mountSearch("budget", locale);
        // Only the final update says it.
        emit({ ...found, is_final: false });
        assert.equal(noWordLine(), null);
        emit({ ...found, sequence: 1, no_word: true, filter });
        assert.equal(noWordLine(), line);
        const list = screen.getByRole("listbox");
        const above = document.querySelector(".result-no-word") as Node;
        assert.ok(
          above.compareDocumentPosition(list) &
            Node.DOCUMENT_POSITION_FOLLOWING,
        );
        // Nothing describes an old list (R143).
        act(() => controller.setDraft("budgets"));
        assert.equal(noWordLine(), null);
        resetDom();
      }
    });
  });
}

describe("why a row is there, without the score", () => {
  afterEach(resetDom);

  test("a_row_without_why_shows_what_it_showed", async () => {
    const { emit } = await mountSearch("budget", "en");
    emit({ hits: [makeHit("a", 1, 1, { matched: ["filename"] })] });
    assert.equal(reasonOf(rows()[0]), null);
    assert.equal(rows()[0].getAttribute("aria-describedby"), null);
    assert.equal(textOf(rows()[0]), "snippet of a");
    assert.equal(noWordLine(), null);
  });

  test("a_query_without_words_has_no_line", () => {
    assert.deepEqual(rowReasons([], why(0, {}), ["semantic"], false), {
      parts: [],
      noneInText: false,
    });
  });
});

describe("no score on the screen (SPEC-0014-R139)", () => {
  afterEach(resetDom);

  test("no_surface_shows_a_score", async () => {
    const hit = makeHit("a", 1, 0.73);
    const { emit } = await mountSearch("budget", "en");
    emit({
      hits: [hit],
      words: words("budget"),
      why: [why(0, { 0: "t" })],
      no_word: false,
    });
    assert.ok(!/73|0[.,]7|relevance|score/i.test(document.body.textContent!));
    resetDom();

    const pane = renderLocalized(
      createElement(PreviewPane, {
        hit,
        snippet: makeSnippet(0),
        document: null,
        onClose: () => undefined,
        onOpen: () => undefined,
        onReveal: () => undefined,
      }),
      "en",
    );
    act(() => {
      pane.container
        .querySelector<HTMLButtonElement>(".preview-details-toggle")
        ?.click();
    });
    const text = pane.container.textContent ?? "";
    assert.ok(text.includes("Matched"), "the details are open");
    assert.ok(!/73\s?%|0[.,]73|relevance|score/i.test(text), text);

    // No catalog has a text for a score of a result.
    for (const locale of ["en", "pt"]) {
      const catalog = JSON.parse(
        await readFile(
          join(desktop, "src", "i18n", "locales", `${locale}.json`),
          "utf8",
        ),
      ) as Record<string, string>;
      assert.equal(catalog["preview.meta.relevance"], undefined);
      assert.equal(catalog["search.result.score"], undefined);
    }
  });
});
