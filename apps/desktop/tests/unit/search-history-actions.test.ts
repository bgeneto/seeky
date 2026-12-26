// SPEC-0014-R147: the history keeps finished searches only, and no old timer
// starts a search. The real App runs over the fake transport with mocked
// timers, so a test decides which delay has passed.
import assert from "node:assert/strict";
import { afterEach, beforeEach, describe, mock, test } from "node:test";
import { act, fireEvent, screen } from "@testing-library/react";

import { COMMANDS } from "../../src/api/desktop.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import { setTurnOffDialogOpen } from "../../src/search/historyGate.ts";
import {
  click,
  resetSearchApp,
  row,
  startSearchApp,
} from "../support/search-app.ts";
import { settle } from "../support/app.tsx";
import { makeHit } from "./search-fixtures.ts";

type App = Awaited<ReturnType<typeof startSearchApp>>;

/** Every delay of the screen passes. */
async function wait(ms = 10_000) {
  await act(async () => mock.timers.tick(ms));
  await settle();
}

/** A search that starts by itself, with its final list. */
async function live(app: App, text: string, hits = [makeHit("a", 1)]) {
  await app.type(text);
  await wait();
  await app.emit({ stage: "refined", is_final: true, hits });
}

function recorded(app: App): unknown[] {
  return app.sent(COMMANDS.recordSearch).map((args) => args.query);
}

function searched(app: App): unknown[] {
  return app.sent(COMMANDS.startSearch).map((args) => args.query);
}

/** Runs one action that must not count, as while the history is being turned off. */
async function quietly(action: () => Promise<void>) {
  await act(async () => setTurnOffDialogOpen(true));
  await action();
  await act(async () => setTurnOffDialogOpen(false));
}

describe("what enters the history (SPEC-0014 R147)", () => {
  beforeEach(() => mock.timers.enable({ apis: ["setTimeout"] }));
  afterEach(() => {
    resetSearchApp();
    mock.timers.reset();
  });

  test("half_typed_queries_stay_out_of_the_history", async () => {
    const app = await startSearchApp();
    await live(app, "quant");
    await wait(60_000);
    await live(app, "quantum");
    await wait(60_000);
    assert.deepEqual(recorded(app), [], "no time records a search");

    // The entry is the search that made the result, not the text of the field.
    await app.type("quantum wel");
    await click(row("title-a"));
    assert.deepEqual(recorded(app), ["quantum"]);
  });

  test("a_change_of_the_search_settings_records_nothing", async () => {
    const app = await startSearchApp();
    await live(app, "budget");
    await click(screen.getByRole("switch"));
    assert.equal(searched(app).length, 2, "the list is searched again");
    // So does a choice of the filter bar (R142).
    await click(
      screen.getByRole("button", { name: en["search.filter.action.show"] }),
    );
    fireEvent.change(
      screen.getByLabelText(en["search.filter.date.afterLabel"]),
      { target: { value: "2024-01-05" } },
    );
    await settle();
    assert.equal(searched(app).length, 3);
    assert.deepEqual(recorded(app), []);
  });

  test("a_copy_records_the_search", async () => {
    const app = await startSearchApp();
    const copied = makeHit("a", 1, 1, {
      copies: {
        count: 1,
        files: [{ doc_id: "c", path: "C:\\docs\\c.pdf" }],
      },
    });
    const menu = (item: keyof typeof en) => async () => {
      fireEvent.contextMenu(row("title-a"));
      await click(screen.getByRole("menuitem", { name: String(en[item]) }));
    };
    const inPreview = (name: string) => async () => {
      await quietly(() => click(row("title-a")));
      await click(screen.getByRole("button", { name }));
    };
    const copy = async (target: HTMLElement) => {
      fireEvent.copy(target);
      await settle();
    };
    const named = { name: "c.pdf", folder: "C:\\docs" };
    const fill = (text: string) =>
      text.replace("{name}", named.name).replace("{folder}", named.folder);

    const places: [string, () => Promise<void>][] = [
      ["a click on the row", () => click(row("title-a"))],
      [
        "Enter in the list",
        async () => {
          const list = screen.getByRole("listbox");
          fireEvent.keyDown(list, { key: "ArrowDown" });
          fireEvent.keyDown(list, { key: "Enter" });
          await settle();
        },
      ],
      ["menu: open", menu("search.contextMenu.open")],
      ["menu: reveal", menu("search.contextMenu.reveal")],
      ["menu: copy file", menu("search.contextMenu.copyFile")],
      ["menu: copy path", menu("search.contextMenu.copyPath")],
      ["menu: copy name", menu("search.contextMenu.copyFileName")],
      ["menu: copy snippet", menu("search.contextMenu.copySnippet")],
      ["a selection copied in the list", () => copy(row("title-a"))],
      ["preview: open", inPreview(en["preview.action.openFile"])],
      ["preview: reveal", inPreview(en["preview.action.reveal"])],
      ["preview: open a copy", inPreview(fill(en["preview.copies.openNamed"]))],
      [
        "preview: show a copy",
        inPreview(fill(en["preview.copies.revealNamed"])),
      ],
      [
        "a selection copied in the preview",
        async () => {
          await quietly(() => click(row("title-a")));
          await copy(screen.getByRole("complementary"));
        },
      ],
    ];

    const expected: string[] = [];
    for (const [index, [place, action]] of places.entries()) {
      const text = `query ${index}`;
      await live(app, text, [copied]);
      assert.deepEqual(recorded(app), expected, `before ${place}`);
      await action();
      expected.push(text);
      assert.deepEqual(recorded(app), expected, place);
    }
    // A search that is recorded already is not recorded by the next action.
    await click(row("title-a"));
    assert.deepEqual(recorded(app), expected);
  });

  test("a_preview_records_the_search_that_made_its_result", async () => {
    const app = await startSearchApp();
    await live(app, "alpha");
    await quietly(() => click(row("title-a")));
    // The first list of the next search lacks the document: the preview waits.
    await app.type("beta");
    await wait();
    await app.emit({ hits: [makeHit("b", 1)] });
    await click(
      screen.getByRole("button", { name: en["preview.action.openFile"] }),
    );
    assert.deepEqual(recorded(app), ["alpha"]);
  });

  test("an_old_timer_starts_nothing", async () => {
    const app = await startSearchApp();
    for (const change of ['budget "x', "b", ""]) {
      await app.type("budget");
      await app.type(change);
      await wait();
      assert.deepEqual(searched(app), [], `after ${JSON.stringify(change)}`);
    }
  });

  test("an_old_timer_starts_no_pass_of_the_reranker", async () => {
    const app = await startSearchApp({ rerankingEnabled: true });
    const tier = { stage: "refined", is_final: true, hits: [makeHit("a", 1)] };

    // The pass waits, and the text is held back.
    await app.type("budget");
    await wait(500);
    await app.emit(tier);
    await app.type('budget "');
    await wait();
    assert.deepEqual(searched(app), ["budget"]);

    // The text is that of the last search again: the pass waits again.
    await app.type("budget");
    await wait(219);
    assert.equal(searched(app).length, 1);
    await wait(1);
    assert.deepEqual(searched(app), ["budget", "budget"]);
    assert.equal(app.sent(COMMANDS.startSearch)[1].stopAfter, undefined);

    // The text changes before the first pass is done: no pass waits for it.
    await app.type("salary");
    await wait(500);
    await app.type('salary "');
    await app.emit(tier);
    await wait();
    assert.equal(searched(app).length, 3);
    await app.type("salary");
    await wait();
    assert.equal(searched(app).length, 4);

    // An empty field forgets it.
    await app.type("rent");
    await wait(500);
    await app.emit(tier);
    await app.type("");
    await wait();
    assert.equal(searched(app).length, 5);
  });
});
