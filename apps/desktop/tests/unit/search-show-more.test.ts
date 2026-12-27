// SPEC-0014-R146: "Show more" asks for the largest list of the engine. The
// real App runs over the fake transport with mocked timers.
import assert from "node:assert/strict";
import { afterEach, beforeEach, describe, mock, test } from "node:test";
import { act, fireEvent, screen } from "@testing-library/react";

import { COMMANDS } from "../../src/api/desktop.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import {
  click,
  resetSearchApp,
  startSearchApp,
} from "../support/search-app.ts";
import { settle } from "../support/app.tsx";
import { makeHit, makeUpdate } from "./search-fixtures.ts";

type App = Awaited<ReturnType<typeof startSearchApp>>;

function hits(count: number) {
  return Array.from({ length: count }, (_, index) => makeHit(`doc${index}`, 1));
}

/** The depth report of a list of `count` rows out of `requested`. */
function asked(requested: number, count: number) {
  const { depth } = makeUpdate({ hits: hits(count) });
  return { depth: { ...depth, requested_hits: requested } };
}

function showMore(): HTMLButtonElement | null {
  return screen.queryByRole("button", {
    name: en["search.results.action.showMore"],
  });
}

function searched(app: App): Record<string, unknown>[] {
  return app.sent(COMMANDS.startSearch);
}

function rows(): number {
  return screen.queryAllByRole("option").length;
}

/** The document of the keyboard position. */
function position(): string {
  const id = screen.getByRole("listbox").getAttribute("aria-activedescendant");
  return (
    document.getElementById(id ?? "")?.querySelector(".result-title")
      ?.textContent ?? ""
  );
}

describe("show more (SPEC-0014 R146)", () => {
  beforeEach(() => mock.timers.enable({ apis: ["setTimeout"] }));
  afterEach(() => {
    resetSearchApp();
    mock.timers.reset();
  });

  test("show_more_searches_with_the_largest_limit", async () => {
    const app = await startSearchApp();
    await app.type("budget");
    await act(async () => mock.timers.tick(10_000));
    await settle();
    await app.emit({ stage: "refined", is_final: true, hits: hits(24) });
    const list = screen.getByRole("listbox");
    for (const key of ["ArrowDown", "ArrowDown", "ArrowDown"]) {
      fireEvent.keyDown(list, { key });
    }
    assert.equal(position(), "title-doc2");

    const button = showMore();
    assert.ok(button);
    assert.equal(button.tabIndex, 0);
    await click(button);
    assert.equal(searched(app).length, 2);
    assert.equal(searched(app)[1].query, "budget");
    assert.equal(searched(app)[1].limit, 50);
    assert.equal(searched(app)[1].filters, searched(app)[0].filters);
    assert.equal(searched(app)[0].typing, true);
    assert.equal(searched(app)[1].typing, undefined);
    assert.ok(document.activeElement === list, "the list has the focus");
    assert.equal(showMore() === null, true);

    // The rows are not old, and an earlier stage does not replace them.
    assert.equal(list.classList.contains("old"), false);
    await app.emit({ hits: hits(3) });
    assert.equal(rows(), 24);
    assert.equal(position(), "title-doc2");
    // Enter keeps the list that the search goes on to extend.
    await app.enter();
    assert.equal(searched(app).length, 2);

    await app.emit(
      { stage: "refined", is_final: true, hits: hits(30) },
      asked(50, 30),
    );
    assert.equal(rows(), 30);
    assert.equal(position(), "title-doc2");
    assert.equal(showMore() === null, true);
    assert.match(
      document.querySelector(".sr-only[role='status']")?.textContent ?? "",
      /30 results/,
    );
    await app.enter();
    assert.equal(searched(app).length, 2, "a list of Show more is finished");
    assert.equal(app.sent(COMMANDS.recordSearch).length, 2);

    // Another text asks for the number of the setting again.
    await app.search("rent");
    assert.equal(searched(app)[2].limit, 24);
  });

  test("a_failed_show_more_is_retried_with_the_largest_limit", async () => {
    const app = await startSearchApp();
    await app.search("budget");
    await app.emit({ is_final: true, hits: hits(24) });
    app.fake.failNext(COMMANDS.startSearch, new Error("no"));
    await click(showMore()!);
    assert.equal(rows(), 24);
    await click(
      screen.getByRole("button", { name: en["search.action.retry"] }),
    );
    assert.equal(searched(app)[2].limit, 50);
  });

  test("show_more_is_offered_only_for_a_full_list", async () => {
    const app = await startSearchApp();
    await app.search("budget");
    await app.emit({ hits: hits(24) });
    assert.equal(showMore() === null, true, "the list is not final");
    await app.emit({ is_final: true, hits: hits(23) });
    assert.equal(showMore() === null, true, "there are no more rows");

    await app.search("house");
    await app.emit({ is_final: true, hits: hits(24) });
    assert.ok(showMore());
    await app.type("houses");
    assert.equal(showMore() === null, true, "the list is old");
    await app.type("house");
    assert.ok(showMore());

    await app.search("rent");
    await app.emit({ is_final: true, hits: hits(50) }, asked(50, 50));
    assert.equal(showMore() === null, true, "the engine gives no more");
    assert.equal(pt["search.results.action.showMore"], "Mostrar mais");
  });
});
