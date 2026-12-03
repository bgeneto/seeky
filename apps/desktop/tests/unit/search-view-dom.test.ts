// WP-7.3's deferred DOM rows and the WP-7.8 search view tests (SPEC-0014
// R20, R28, R29, R55). Every test mounts the real `SearchView` over a fake
// transport; no Tauri global is stubbed (SPEC-0014 §4.14).
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { act, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

import type { CatalogLocale } from "../../src/i18n/locale.ts";
import type { ResultRow } from "../../src/search/emissions.ts";
import { SearchView } from "../../src/search/SearchView.tsx";
import type { SearchUpdate } from "../../src/api/types.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import { makeHit, makeUpdate } from "./search-fixtures.ts";
import { fakeSearch } from "./desktop-fixtures.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const CATALOGS = { en, pt };

async function mountSearch(
  locale: CatalogLocale = "en",
  options: { submit?: boolean } = {},
) {
  const { fake, controller } = fakeSearch();
  controller.setDraft("needle");
  const opened: ResultRow[] = [];
  const view = renderLocalized(
    createElement(SearchView, {
      controller,
      onOpenPreview: (row: ResultRow) => opened.push(row),
      roots: [],
    }),
    locale,
  );
  if (options.submit !== false) {
    await act(async () => {
      await controller.submit();
    });
  }
  return { fake, controller, opened, view };
}

function emit(
  fake: ReturnType<typeof fakeSearch>["fake"],
  update: SearchUpdate,
) {
  act(() => {
    fake.emitSearch(0, update);
  });
}

function statusText(): string {
  return screen.getByRole("status").textContent ?? "";
}

async function selectSecondRow() {
  const list = screen.getByRole("listbox");
  list.focus();
  const user = userEvent.setup();
  await user.keyboard("{ArrowDown}{ArrowDown}");
  return { list, user };
}

describe("search view over the fake transport (SPEC-0014 R55)", () => {
  afterEach(resetDom);

  test("partial_hit_shows_a_localized_badge_and_reason", async () => {
    // ADR-0058 decision 9: a partial file is never presented as complete, and
    // the result badge names the typed reason in the active locale.
    const en = await mountSearch("en");
    emit(
      en.fake,
      makeUpdate({
        sequence: 0,
        stage: "instant",
        hits: [
          makeHit("a", 1, 1, {
            partial: true,
            partial_reason: "char_budget",
          }),
        ],
      }),
    );
    const enBadge = screen.getByText("Partially indexed");
    assert.equal(
      enBadge.getAttribute("title"),
      "Partially indexed: the character limit was reached",
    );
    en.view.unmount();

    const pt = await mountSearch("pt");
    emit(
      pt.fake,
      makeUpdate({
        sequence: 0,
        stage: "instant",
        hits: [
          makeHit("a", 1, 1, {
            partial: true,
            partial_reason: "memory_budget",
          }),
        ],
      }),
    );
    const ptBadge = screen.getByText("Parcialmente indexado");
    assert.equal(
      ptBadge.getAttribute("title"),
      "Parcialmente indexado: o limite de memória foi atingido",
    );
  });

  test("search_view_renders_each_emission_from_a_fake_transport", async () => {
    const { fake } = await mountSearch();
    assert.deepEqual(fake.commands(), ["start_search"], "one session start");

    emit(
      fake,
      makeUpdate({ sequence: 0, stage: "instant", hits: [makeHit("a", 1)] }),
    );
    assert.match(statusText(), /Instant/);
    assert.equal(screen.getAllByRole("option").length, 1);

    emit(
      fake,
      makeUpdate({
        sequence: 1,
        stage: "hybrid",
        hits: [makeHit("a", 1), makeHit("b", 1)],
      }),
    );
    assert.match(statusText(), /Hybrid/);
    assert.equal(screen.getAllByRole("option").length, 2);

    emit(
      fake,
      makeUpdate({
        sequence: 2,
        stage: "refined",
        hits: [makeHit("a", 1), makeHit("b", 1), makeHit("c", 1)],
      }),
    );
    assert.match(statusText(), /Refined/);
    assert.equal(screen.getAllByRole("option").length, 3);

    emit(
      fake,
      makeUpdate({
        sequence: 3,
        stage: "reranked",
        hits: [makeHit("a", 1), makeHit("b", 1), makeHit("c", 1)],
      }),
    );
    assert.match(statusText(), /Reranked/);
    assert.equal(screen.getAllByRole("option").length, 3);

    emit(
      fake,
      makeUpdate({
        sequence: 4,
        stage: "reranked",
        is_final: true,
        hits: [makeHit("a", 1), makeHit("b", 1), makeHit("c", 1)],
      }),
    );
    assert.match(statusText(), /3 results/, "the final count is shown (R24)");
    assert.equal(
      screen.getByRole("listbox").getAttribute("aria-busy"),
      "false",
    );
  });

  test("component_states_render_in_both_locales", async () => {
    for (const locale of ["en", "pt"] as const) {
      const catalog = CATALOGS[locale];

      // Empty final emission.
      resetDom();
      {
        const { fake } = await mountSearch(locale);
        emit(
          fake,
          makeUpdate({
            sequence: 0,
            stage: "refined",
            is_final: true,
            hits: [],
          }),
        );
        assert.ok(screen.getByText(catalog["search.empty.title"]));
        assert.ok(screen.getByText(catalog["search.empty.body"]));
      }

      // SearchBusy is a transient notice (R26).
      resetDom();
      {
        const { fake, controller } = await mountSearch(locale, {
          submit: false,
        });
        fake.failNext("start_search", { kind: "busy" });
        await act(async () => {
          await controller.submit();
        });
        assert.ok(screen.getByText(catalog["search.notice.busy"]));
      }

      // A rejected start is the observable failure path (R27).
      resetDom();
      {
        const { fake, controller } = await mountSearch(locale, {
          submit: false,
        });
        fake.failNext("start_search", new Error("engine failure"));
        await act(async () => {
          await controller.submit();
        });
        assert.ok(screen.getByText(catalog["search.error.sessionFailed"]));
        assert.ok(screen.getByText(catalog["search.action.retry"]));
      }
    }
  });
});

describe("search view keyboard and stability (SPEC-0014 R20, R28, R29)", () => {
  afterEach(resetDom);

  test("focus_survives_a_reorder", async () => {
    const { fake, controller } = await mountSearch();
    emit(
      fake,
      makeUpdate({ hits: [makeHit("a", 1), makeHit("b", 1), makeHit("c", 1)] }),
    );
    const { list } = await selectSecondRow();
    assert.equal(controller.getState().selection.selected, "b:1");

    emit(
      fake,
      makeUpdate({
        sequence: 1,
        stage: "hybrid",
        hits: [makeHit("c", 1), makeHit("a", 1), makeHit("b", 1)],
      }),
    );

    assert.equal(document.activeElement, list, "the list keeps DOM focus");
    assert.equal(
      list.getAttribute("aria-activedescendant"),
      "search-row-2",
      "the active descendant follows the hit identity, not the index",
    );
    const selected = screen
      .getAllByRole("option")
      .find((option) => option.getAttribute("aria-selected") === "true");
    assert.match(selected?.textContent ?? "", /title-b/);
  });

  test("scroll_anchor_survives_items_inserted_above", async () => {
    const { fake, controller } = await mountSearch();
    emit(
      fake,
      makeUpdate({ hits: [makeHit("a", 1), makeHit("b", 1), makeHit("c", 1)] }),
    );
    const { list } = await selectSecondRow();
    // jsdom has no layout; the property still proves nothing resets it.
    list.scrollTop = 120;

    emit(
      fake,
      makeUpdate({
        sequence: 1,
        stage: "hybrid",
        hits: [
          makeHit("x", 1),
          makeHit("y", 1),
          makeHit("a", 1),
          makeHit("b", 1),
          makeHit("c", 1),
        ],
      }),
    );

    assert.equal(list.scrollTop, 120, "the container offset is untouched");
    assert.equal(controller.getState().selection.selected, "b:1");
    assert.equal(
      list.getAttribute("aria-activedescendant"),
      "search-row-3",
      "the anchor followed b to its new index",
    );
  });

  test("unchanged_rows_are_not_remounted", async () => {
    const { fake } = await mountSearch();
    emit(fake, makeUpdate({ hits: [makeHit("a", 1), makeHit("b", 1)] }));
    const before = screen.getByText("title-a").closest('[role="option"]');
    assert.ok(before);

    emit(
      fake,
      makeUpdate({ sequence: 1, hits: [makeHit("b", 1), makeHit("a", 1)] }),
    );
    const after = screen.getByText("title-a").closest('[role="option"]');
    assert.equal(after, before, "the same DOM node moved, not a remount");
    assert.equal(before?.isConnected, true);
  });

  test("container_scroll_offset_is_stable_on_reorder", async () => {
    const { fake } = await mountSearch();
    emit(
      fake,
      makeUpdate({ hits: [makeHit("a", 1), makeHit("b", 1), makeHit("c", 1)] }),
    );
    const list = screen.getByRole("listbox");
    list.scrollTop = 64;

    emit(
      fake,
      makeUpdate({
        sequence: 1,
        hits: [makeHit("c", 1), makeHit("b", 1), makeHit("a", 1)],
      }),
    );

    assert.equal(list.scrollTop, 64);
  });

  test("no_transition_animates_a_reordered_row", async () => {
    const css = await readFile(join(desktop, "src", "App.css"), "utf8");
    for (const selector of [".result", ".result:hover", ".result.selected"]) {
      const pattern = new RegExp(
        `${selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}\\s*\\{([^}]*)\\}`,
      );
      const match = pattern.exec(css);
      assert.ok(match, `${selector} is styled`);
      assert.equal(
        /transition|animation/.test(match[1]),
        false,
        `${selector} never animates a reorder (R29)`,
      );
    }
  });

  test("enter_loads_the_selected_hit_preview", async () => {
    const { fake, opened, controller } = await mountSearch();
    emit(
      fake,
      makeUpdate({
        is_final: true,
        stage: "refined",
        hits: [makeHit("a", 1), makeHit("b", 1)],
      }),
    );
    const list = screen.getByRole("listbox");
    list.focus();
    const user = userEvent.setup();
    await user.keyboard("{ArrowDown}");
    assert.equal(controller.getState().selection.selected, "a:1");
    await user.keyboard("{Enter}");

    assert.equal(opened.length, 1);
    assert.equal(opened[0].key, "a:1", "the whole row travels to the preview");
    assert.equal(fake.channels.length, 1, "Enter starts no new session");
  });
});
