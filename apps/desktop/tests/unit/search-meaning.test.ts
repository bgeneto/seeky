// SPEC-0014-R144: when the final list does not cover what the search by
// meaning would, one line says it, above the list or the empty state.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { act, screen } from "@testing-library/react";

import en from "../../src/i18n/locales/en.json" with { type: "json" };
import type { RankingEvent } from "../../src/api/types.ts";
import type { CatalogLocale } from "../../src/i18n/locale.ts";
import { SearchView } from "../../src/search/SearchView.tsx";
import { createSearchController } from "../../src/search/controller.ts";
import {
  fakeSearchApi,
  makeHit,
  makeUpdate,
  type UpdateOptions,
} from "./search-fixtures.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";

const PARTIAL = "Not every file can be searched by meaning yet.";
const FAILED = "Search by meaning did not work this time.";
const PENDING = en["search.status.semanticPending"];

async function mount(locale: CatalogLocale = "en") {
  const fake = fakeSearchApi();
  const controller = createSearchController(fake.api);
  controller.setDraft("needle");
  const view = renderLocalized(
    createElement(SearchView, {
      controller,
      onOpenPreview: () => undefined,
      roots: [],
    }),
    locale,
  );
  await act(async () => {
    await controller.submit();
  });
  const emit = (options: UpdateOptions) =>
    act(() => fake.emit(0, makeUpdate({ session_id: 1, ...options })));
  const announced = () =>
    view.container.querySelector("[aria-live='polite']")?.textContent ?? "";
  return { emit, announced };
}

const final = (options: UpdateOptions): UpdateOptions => ({
  sequence: 1,
  is_final: true,
  stage: "refined",
  hits: [makeHit("a", 1)],
  ...options,
});

/** The elements that show exactly `line`, the announcement left out. */
function shown(line: string): HTMLElement[] {
  return screen
    .queryAllByText(line)
    .filter((element) => element.getAttribute("aria-live") === null);
}

/** Whether `line` is on the screen once, before `other`. */
function above(line: string, other: Element): boolean {
  const found = shown(line);
  return (
    found.length === 1 &&
    (found[0].compareDocumentPosition(other) &
      Node.DOCUMENT_POSITION_FOLLOWING) !==
      0
  );
}

function degraded(...reasons: string[]): RankingEvent[] {
  return reasons.map((reason) => ({
    kind: "degraded",
    emission: "refined",
    stage: "retrieve",
    reason,
  })) as RankingEvent[];
}

describe("missing meaning is said above the results (SPEC-0014-R144)", () => {
  afterEach(resetDom);

  test("a_partial_index_is_announced_with_results", async () => {
    const { emit, announced } = await mount();
    emit({ hits: [makeHit("a", 1)] });
    assert.equal(shown(PARTIAL).length, 0, "nothing while the search runs");
    emit(final({ meaning: "partial" }));
    assert.ok(above(PARTIAL, screen.getByRole("listbox")));
    assert.match(announced(), /1 result/);
    assert.ok(announced().includes(PARTIAL));

    resetDom();
    const portuguese = await mount("pt");
    portuguese.emit(final({ meaning: "partial" }));
    assert.equal(
      shown("Ainda não é possível buscar todos os arquivos pelo significado.")
        .length,
      1,
    );
  });

  test("a_missing_meaning_is_said_above_results", async () => {
    const list = await mount();
    list.emit(final({ meaning: "not_ready" }));
    assert.ok(above(PENDING, screen.getByRole("listbox")));

    resetDom();
    const empty = await mount();
    empty.emit(final({ meaning: "not_ready", hits: [] }));
    assert.ok(
      above(PENDING, screen.getByText(en["search.empty.title"])),
      "also above the empty state, and once",
    );

    // The line says that names and keywords were searched; the text was not.
    resetDom();
    const noText = await mount();
    noText.emit(
      final({ meaning: "not_ready", events: degraded("no_lexical") }),
    );
    assert.equal(shown(PENDING).length, 0);

    // A value of a newer engine says nothing.
    resetDom();
    const newer = await mount();
    newer.emit(final({ meaning: "other" as never }));
    assert.equal(document.querySelectorAll(".result-notice").length, 0);
  });

  test("a_failed_meaning_is_said_once", async () => {
    const { emit, announced } = await mount();
    emit(
      final({
        meaning: "failed",
        events: degraded("no_vectors", "no_names"),
      }),
    );
    assert.ok(above(FAILED, screen.getByRole("listbox")));
    assert.equal(announced().split(FAILED).length, 2, "announced once");
    // The notice of R134 does not name meaning a second time.
    const notices = Array.from(
      document.querySelectorAll(".result-notice"),
      (element) => element.textContent,
    );
    assert.equal(notices.length, 2);
    assert.ok(
      notices.every(
        (notice) =>
          notice === FAILED ||
          !notice?.includes(en["search.notSearched.meaning"]),
      ),
      String(notices),
    );
  });
});
