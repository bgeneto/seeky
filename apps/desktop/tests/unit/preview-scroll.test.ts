// SPEC-0014-R137: when a preview scrolls and when it asks again. The real App
// runs over the fake transport; each test pushes the lists of the engine and
// counts what the preview scrolled and asked for.
import assert from "node:assert/strict";
import { afterEach, beforeEach, describe, test } from "node:test";
import { act, screen } from "@testing-library/react";

import { COMMANDS } from "../../src/api/desktop.ts";
import type { Mark, PreviewOffice, SearchHit } from "../../src/api/types.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import { resetApp, settle } from "../support/app.tsx";
import {
  button,
  click,
  onPage,
  preview,
  row,
  startSearchApp,
} from "../support/search-app.ts";
import { defaultHealth } from "./desktop-fixtures.ts";
import { makeHit, makeSnippet } from "./search-fixtures.ts";

const PNG = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a]);

/** What the preview scrolled into view, in order. */
let scrolled: Element[] = [];
let restore: () => void = () => undefined;

function words(...texts: string[]): Mark[] {
  return texts.map((text) => ({ text, start: false }));
}

function hit(ext: string, chunkId = 1): SearchHit {
  return makeHit("a", chunkId, 1, { ext, path: `C:\\docs\\a.${ext}` });
}

type App = Awaited<ReturnType<typeof startSearchApp>>;

/** Reads of the index status, which render the whole screen again. */
async function readStatus(app: App) {
  for (const pending of [1, 2, 3]) {
    await act(async () => {
      app.fake.emitHealth(defaultHealth({ pending }));
      app.fake.emitProgress({ done: pending, total: 9 });
    });
    await settle();
  }
}

const MARKDOWN = {
  kind: "markdown",
  content: "# Head\n\nfirst needle\n\nsecond needle and word",
  truncated: false,
  bytes_read: 40,
};

const SHEETS: PreviewOffice = {
  kind: "spreadsheet",
  active_sheet: 0,
  truncated: false,
  bytes_read: 10,
  sheets: ["One", "Two"].map((name) => ({
    name,
    headers: ["Item"],
    rows: [2, 3].map((row_number) => ({
      row_number,
      cells: [`needle ${name} ${row_number}`],
    })),
    total_rows: 3,
    truncated_rows: false,
    truncated_cols: false,
  })),
};

function onCell(row_: number) {
  return makeSnippet(0, [], {
    locator: { kind: "sheet_cell", sheet: 1, row: row_, col: 0 },
  });
}

/** Opens the preview of one document whose first list has its snippet. */
async function open(
  app: App,
  first: SearchHit,
  snippet = onPage(0, 1),
  marks = words("needle"),
) {
  await app.search("needle");
  await app.emit({ hits: [first], snippets: [snippet], marks });
  await click(row("title-a"));
}

describe("a preview scrolls and asks by values (SPEC-0014 R137)", () => {
  beforeEach(() => {
    scrolled = [];
    const proto = window.Element.prototype as unknown as {
      scrollIntoView?: () => void;
    };
    const original = proto.scrollIntoView;
    proto.scrollIntoView = function (this: Element) {
      if (this.closest("aside.preview")) scrolled.push(this);
    };
    restore = () => {
      proto.scrollIntoView = original;
    };
  });

  afterEach(() => {
    restore();
    resetApp();
  });

  test("a_status_poll_does_not_scroll_the_preview", async () => {
    const app = await startSearchApp();
    app.fake.setReply(COMMANDS.getPreviewMarkdown, MARKDOWN);
    await open(app, hit("md"));
    assert.equal(scrolled.length, 1, "once when it opens");

    await readStatus(app);

    assert.equal(scrolled.length, 1);
    assert.equal(app.sent(COMMANDS.getPreviewMarkdown).length, 1);
  });

  test("a_list_with_the_same_passage_does_not_scroll_the_preview", async () => {
    const app = await startSearchApp();
    app.fake.setReply(COMMANDS.getPreviewInfo, {
      kind: "spreadsheet",
      pages: null,
    });
    app.fake.setReply(COMMANDS.getPreviewOffice, SHEETS);
    await open(app, hit("xlsx"), onCell(1));
    assert.equal(scrolled.length, 1);

    // Without a snippet yet, then with other marks: the same passage.
    await app.emit({
      stage: "hybrid",
      hits: [hit("xlsx")],
      marks: words("needle"),
    });
    await app.emit({
      stage: "refined",
      is_final: true,
      hits: [hit("xlsx")],
      snippets: [onCell(1)],
      marks: words("needle", "two"),
    });

    assert.equal(scrolled.length, 1);
    assert.equal(app.sent(COMMANDS.getPreviewOffice).length, 1);
    assert.match(preview()?.textContent ?? "", /sheet 1, cell 1:0/i);
  });

  test("a_new_passage_scrolls_once_also_in_the_same_content", async () => {
    const app = await startSearchApp();
    app.fake.setReply(COMMANDS.getPreviewMarkdown, MARKDOWN);
    await open(app, hit("md"));

    // The search still runs and the new passage has no snippet yet.
    await app.emit({ stage: "hybrid", hits: [hit("md", 2)] });
    assert.equal(scrolled.length, 1, "it waits for the passage");
    const snippets = [onPage(0, 1)];
    await app.emit({ stage: "refined", hits: [hit("md", 2)], snippets });
    await app.emit({
      stage: "reranked",
      is_final: true,
      hits: [hit("md", 2)],
      snippets,
    });

    assert.equal(scrolled.length, 2);
    assert.equal(app.sent(COMMANDS.getPreviewMarkdown).length, 1);
  });

  test("a_view_that_the_person_opens_scrolls_once", async () => {
    const app = await startSearchApp();
    app.fake.setReply(COMMANDS.getPreviewInfo, {
      kind: "spreadsheet",
      pages: null,
    });
    app.fake.setReply(COMMANDS.getPreviewOffice, SHEETS);
    app.fake.setReply(COMMANDS.getPreviewContext, {
      before: "earlier text ",
      snippet: "snippet of a",
      after: " later text",
      leading_truncated: false,
      trailing_truncated: false,
      aligned: true,
    });
    await open(app, hit("xlsx"), onCell(1));
    assert.equal(scrolled.length, 1);

    await click(screen.getByRole("tab", { name: "Two" }));
    assert.equal(scrolled.length, 2, "a sheet counts as opening");
    await readStatus(app);
    assert.equal(scrolled.length, 2);

    await click(button(en["preview.mode.text"]));
    assert.equal(scrolled.length, 3, "the text view");
    await readStatus(app);
    assert.equal(scrolled.length, 3);

    await click(button(en["preview.mode.rendered"]));
    assert.equal(scrolled.length, 4, "the rendered view again");
    assert.equal(app.sent(COMMANDS.getPreviewOffice).length, 1, "asked once");
  });

  test("the_pdf_preview_asks_for_a_page_once", async () => {
    const app = await startSearchApp();
    app.fake.setReply(COMMANDS.getPreviewInfo, { kind: "pdf", pages: 9 });
    app.fake.setReply(COMMANDS.getPreviewPage, PNG);
    app.fake.setReply(COMMANDS.getPreviewPageHighlights, {
      page: 4,
      page_count: 9,
      has_text_layer: true,
      rects: [],
    });
    await open(app, hit("pdf"), onPage(0, 4));
    await readStatus(app);
    await app.emit({
      stage: "hybrid",
      hits: [hit("pdf")],
      marks: words("needle"),
    });
    await app.emit({
      stage: "refined",
      is_final: true,
      hits: [hit("pdf")],
      snippets: [onPage(0, 4)],
      marks: words("needle"),
    });

    // Another view and back: nothing differs from the last request.
    await click(button(en["preview.mode.text"]));
    await click(button(en["preview.mode.page"]));
    assert.deepEqual(
      app.sent(COMMANDS.getPreviewPage).map((args) => args.page),
      [4],
    );
    assert.equal(app.sent(COMMANDS.getPreviewPageHighlights).length, 1);

    await app.search("needle two");
    await app.emit({
      hits: [hit("pdf")],
      snippets: [onPage(0, 4)],
      marks: words("needle", "two"),
    });
    assert.equal(app.sent(COMMANDS.getPreviewPage).length, 1, "same image");
    assert.equal(app.sent(COMMANDS.getPreviewPageHighlights).length, 2);
  });

  test("a_preview_opens_when_its_passage_is_known", async () => {
    const app = await startSearchApp();
    app.fake.setReply(COMMANDS.getPreviewInfo, { kind: "pdf", pages: 9 });
    app.fake.setReply(COMMANDS.getPreviewPage, PNG);
    await app.search("needle");
    await app.emit({ hits: [hit("pdf")] });
    await click(row("title-a"));
    assert.equal(app.sent(COMMANDS.getPreviewPage).length, 0);

    await app.emit({
      stage: "refined",
      hits: [hit("pdf")],
      snippets: [onPage(0, 4)],
    });

    assert.deepEqual(
      app.sent(COMMANDS.getPreviewPage).map((args) => args.page),
      [4],
    );
  });

  test("the_html_preview_reloads_only_for_new_marks_of_a_final_list", async () => {
    const { createObjectURL, revokeObjectURL } = URL;
    let blobs = 0;
    URL.createObjectURL = () => `blob:seeky-scroll-${(blobs += 1)}`;
    URL.revokeObjectURL = () => undefined;
    try {
      const app = await startSearchApp();
      app.fake.setReply(COMMANDS.getPreviewInfo, { kind: "html", pages: null });
      app.fake.setReply(COMMANDS.getPreviewHtml, {
        html: "<p>needle</p>",
        truncated: false,
        bytes_read: 13,
        match_count: 1,
        has_first_hit: true,
        external_resources_blocked: false,
      });
      const asked = () =>
        app
          .sent(COMMANDS.getPreviewHtml)
          .map((args) => (args.marks as Mark[]).map((mark) => mark.text));
      const frame = () => preview()?.querySelector("iframe")?.src;
      const list = async (
        stage: string,
        isFinal: boolean,
        ...texts: string[]
      ) => {
        await app.emit({
          stage,
          is_final: isFinal,
          hits: [hit("html")],
          snippets: [onPage(0, 1)],
          marks: words(...texts),
        });
      };
      await open(app, hit("html"));
      const first = frame();
      await readStatus(app);

      await list("hybrid", false, "needle", "two");
      assert.deepEqual(asked(), [["needle"]], "not for a list on the way");
      assert.equal(frame(), first);

      await list("refined", true, "needle");
      assert.equal(asked().length, 1, "not for the same marks");

      await app.search("needle two");
      await list("instant", false, "needle", "two");
      assert.equal(asked().length, 1, "not for the first list of a search");
      await list("refined", true, "needle", "two");
      assert.deepEqual(asked(), [["needle"], ["needle", "two"]]);
      assert.notEqual(frame(), first);
      assert.match(frame() ?? "", /#seeky-first-hit$/);
      assert.equal(blobs, 2);
    } finally {
      URL.createObjectURL = createObjectURL;
      URL.revokeObjectURL = revokeObjectURL;
    }
  });
});
