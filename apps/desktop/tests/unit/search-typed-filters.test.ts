// SPEC-0014-R141: each filter that the engine read in the typed words is a
// chip; removing it cuts the bytes of its piece out of those words.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { act, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import type { TypedFilter } from "../../src/api/types.ts";
import type { CatalogLocale } from "../../src/i18n/locale.ts";
import { SearchView } from "../../src/search/SearchView.tsx";
import { createSearchController } from "../../src/search/controller.ts";
import { fakeSearchApi, makeHit, makeUpdate } from "./search-fixtures.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";

const NS = 1_000_000;

/** The entry of the engine for `piece`, the `nth` time it is in `query`. */
function read(
  query: string,
  piece: string,
  kind: TypedFilter["kind"],
  value: string,
  nth = 0,
): TypedFilter {
  const utf8 = new TextEncoder();
  let at = query.indexOf(piece);
  for (let seen = 0; seen < nth; seen += 1) {
    at = query.indexOf(piece, at + piece.length);
  }
  const start = utf8.encode(query.slice(0, at)).length;
  return {
    kind,
    value,
    start_utf8: start,
    end_utf8: start + utf8.encode(piece).length,
  };
}

/** A search view with the list of `query`, in which the engine read `typed`. */
async function mountList(
  query: string,
  typed: readonly TypedFilter[],
  locale: CatalogLocale = "en",
) {
  const fake = fakeSearchApi();
  const controller = createSearchController(fake.api);
  controller.setDraft(query);
  renderLocalized(
    createElement(SearchView, {
      controller,
      onOpenPreview: () => undefined,
      roots: [
        { id: "root-1", path: "/docs", documents: 3, watch_enabled: true },
      ],
    }),
    locale,
  );
  await act(async () => {
    await controller.submit();
    fake.emit(
      0,
      makeUpdate({
        is_final: true,
        hits: [makeHit("a", 1)],
        typed_filters: [...typed],
      }),
    );
  });
  return { fake, controller, user: userEvent.setup() };
}

function chipLabels(locale: Record<string, string> = en): string[] {
  const list = screen.queryByRole("list", {
    name: locale["search.filter.active.label"],
  });
  if (list === null) return [];
  return within(list)
    .getAllByRole("listitem")
    .map((item) => item.textContent ?? "");
}

function removeChip(label: string) {
  return screen.getByRole("button", { name: `Remove filter ${label}` });
}

describe("typed filters are chips (SPEC-0014-R141)", () => {
  afterEach(resetDom);

  test("a_typed_filter_becomes_a_chip", async () => {
    const query = 'relatório ext:PDF,docx in:"Notas 2024"';
    const typed = [
      read(query, "ext:PDF,docx", "extension", "PDF,docx"),
      read(query, 'in:"Notas 2024"', "folder", "Notas 2024"),
    ];
    const { controller } = await mountList(query, typed);
    // The bar is closed.
    assert.ok(screen.queryByRole("group", { name: "Filters" }) === null);
    assert.deepEqual(chipLabels(), ["Type: PDF,docx", "Folder: Notas 2024"]);
    assert.ok(removeChip("Type: PDF,docx"));
    assert.ok(
      screen.getByRole("button", { name: en["search.filter.action.clearAll"] }),
    );
    // An empty field shows no list, and so no chip of it.
    act(() => controller.setDraft(""));
    assert.deepEqual(chipLabels(), []);

    resetDom();
    await mountList(query, typed, "pt");
    assert.deepEqual(chipLabels(pt), ["Tipo: PDF,docx", "Pasta: Notas 2024"]);
  });

  test("removing_a_typed_chip_removes_its_words", async () => {
    // The offsets are bytes: each accent before a piece counts twice.
    const query = "ext:pdf  é relatório ext:pdf   anual in:Atas";
    const typed = [
      read(query, "ext:pdf", "extension", "pdf"),
      read(query, "ext:pdf", "extension", "pdf", 1),
      read(query, "in:Atas", "folder", "Atas"),
    ];
    const at = (piece: number) => async () => {
      const { fake, controller, user } = await mountList(query, typed);
      await user.click(
        screen.getAllByRole("button", { name: /^Remove filter/ })[piece],
      );
      assert.equal(fake.calls.length, 2, "it searches again at once");
      assert.equal(fake.calls[1].request.query, controller.getState().draft);
      const text = controller.getState().draft;
      // Until the new list, the list is old: it shows no chip, and nothing
      // can be cut from its words (R143).
      assert.deepEqual(chipLabels(), []);
      await act(() => controller.removeTypedFilter(typed[piece]));
      assert.equal(fake.calls.length, 2);
      assert.equal(controller.getState().draft, text);
      resetDom();
      return text;
    };
    assert.equal(await at(0)(), "é relatório ext:pdf anual in:Atas");
    assert.equal(await at(1)(), "ext:pdf é relatório anual in:Atas");
    assert.equal(await at(2)(), "ext:pdf é relatório ext:pdf anual");

    // Backspace on the list of chips removes the last one.
    const last = await mountList(query, typed);
    screen
      .getByRole("list", { name: en["search.filter.active.label"] })
      .focus();
    await last.user.keyboard("{Backspace}");
    assert.equal(
      last.controller.getState().draft,
      "ext:pdf é relatório ext:pdf anual",
    );
    resetDom();

    // "Clear filters" takes the typed pieces and the filters of the bar, in
    // one search.
    const all = await mountList(query, typed);
    await act(() =>
      all.controller.setFilterDraft({
        ...all.controller.getState().filterDraft,
        extensions: ["txt"],
      }),
    );
    act(() =>
      all.fake.emit(
        1,
        makeUpdate({
          session_id: 2,
          is_final: true,
          hits: [makeHit("a", 1)],
          typed_filters: typed,
        }),
      ),
    );
    await all.user.click(
      screen.getByRole("button", { name: en["search.filter.action.clearAll"] }),
    );
    assert.equal(all.fake.calls.length, 3);
    assert.equal(all.fake.calls[2].request.query, "é relatório anual");
    assert.equal(all.fake.calls[2].request.filters, null);
    act(() =>
      all.fake.emit(
        2,
        makeUpdate({
          session_id: 3,
          is_final: true,
          hits: [makeHit("a", 1)],
        }),
      ),
    );
    assert.deepEqual(chipLabels(), []);
    resetDom();

    // Nothing is left: the field is empty, and no search runs.
    const only = await mountList("ext:pdf", [
      read("ext:pdf", "ext:pdf", "extension", "pdf"),
    ]);
    await only.user.click(removeChip("Type: pdf"));
    assert.equal(only.controller.getState().draft, "");
    assert.equal(only.fake.calls.length, 1);
    assert.deepEqual(chipLabels(), []);
  });

  test("a_relative_date_becomes_a_chip_with_its_days", async () => {
    const before = process.env.TZ;
    process.env.TZ = "America/Sao_Paulo";
    try {
      const at = (iso: string) => Date.parse(iso) * NS;
      const query = "a last week b yesterday c after:2024-03-01 before:2024-06";
      const date = (piece: string, after?: string, to?: string) => ({
        ...read(query, piece, "modified", piece),
        ...(after === undefined ? {} : { after_ns: at(after) }),
        ...(to === undefined ? {} : { before_ns: at(to) }),
      });
      await mountList(query, [
        date("last week", "2026-12-14T03:00Z", "2026-12-21T03:00Z"),
        // One day, and bounds of an offset that is not that of the day.
        date("yesterday", "2026-12-25T02:00Z", "2026-12-26T02:00Z"),
        date("after:2024-03-01", "2024-03-01T03:00Z"),
        date("before:2024-06", undefined, "2024-06-01T03:00Z"),
      ]);
      assert.deepEqual(chipLabels(), [
        "last week: Dec 14, 2026 – Dec 20, 2026",
        "yesterday: Dec 25, 2026",
        "after:2024-03-01: From Mar 1, 2024",
        "before:2024-06: Until May 31, 2024",
      ]);
    } finally {
      if (before === undefined) delete process.env.TZ;
      else process.env.TZ = before;
    }
  });
});
