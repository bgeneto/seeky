// SPEC-0014-R138: every preview opens at the passage that matched.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { afterEach, beforeEach, describe, test } from "node:test";
import { act, waitFor } from "@testing-library/react";
import { createElement } from "react";

import { createDesktopApi } from "../../src/api/desktop.ts";
import type {
  Mark,
  PreviewOffice,
  SearchHit,
  TextContextWindow,
} from "../../src/api/types.ts";
import { passagePlace, showPlace } from "../../src/preview/passage.ts";
import {
  PreviewPane,
  type PreviewPaneProps,
} from "../../src/preview/PreviewPane.tsx";
import { I18nProvider } from "../../src/i18n/I18nProvider.tsx";
import { renderLocalized, resetDom } from "../support/render.tsx";
import { fakeDesktopTransport } from "./desktop-fixtures.ts";
import { makeHit, makeSnippet } from "./search-fixtures.ts";

/** What the preview scrolled into view, in order. */
let scrolled: Element[] = [];
let restore: () => void = () => undefined;

const MARKS: Mark[] = [{ text: "needle", start: false }];

function open(
  ext: string,
  passage: string,
  props: Partial<PreviewPaneProps> = {},
  overrides: Partial<SearchHit> = {},
) {
  return renderLocalized(
    createElement(PreviewPane, {
      hit: makeHit("a", 1, 1, { ext, snippet: passage, ...overrides }),
      snippet: makeSnippet(0, [], { locator: null }),
      marks: MARKS,
      document: null,
      onClose: () => undefined,
      onOpen: () => undefined,
      onReveal: () => undefined,
      onOpenCopy: () => undefined,
      onRevealCopy: () => undefined,
      ...props,
    }),
  );
}

/** The text of the one element that the preview scrolled to. */
async function scrolledText(): Promise<string> {
  await waitFor(() => assert.equal(scrolled.length, 1));
  return scrolled[0].textContent ?? "";
}

function markdown(content: string): Partial<PreviewPaneProps> {
  return {
    previewInfo: { kind: "markdown", pages: null },
    fetchPreviewMarkdown: async () => ({
      kind: "markdown",
      content,
      truncated: false,
      bytes_read: content.length,
    }),
  };
}

function office(preview: PreviewOffice): Partial<PreviewPaneProps> {
  return {
    previewInfo: { kind: preview.kind, pages: null },
    fetchPreviewOffice: async () => preview,
  };
}

function paragraph(text: string) {
  return {
    kind: "paragraph" as const,
    runs: [{ text, bold: false, italic: false, code: false }],
  };
}

const DOCUMENT: PreviewOffice = {
  kind: "document",
  blocks: [
    paragraph("first needle here"),
    { kind: "heading", level: 2, text: "Delivery" },
    paragraph("The goods arrive in May."),
  ],
  truncated: false,
  bytes_read: 10,
};

function slide(number: number, ...texts: string[]) {
  return {
    number,
    title: `Slide ${number}`,
    items: texts.map((text) => ({ kind: "paragraph" as const, text })),
    notes: null,
  };
}

const DECK: PreviewOffice = {
  kind: "presentation",
  active_slide: 2,
  thumbnail_data_url: null,
  truncated: false,
  bytes_read: 10,
  slides: [
    slide(1, "the goods arrive"),
    slide(2, "first needle here", "Later: the goods arrive in May."),
  ],
};

describe("a preview opens at the passage (SPEC-0014 R138)", () => {
  beforeEach(() => {
    scrolled = [];
    const proto = window.Element.prototype as unknown as {
      scrollIntoView?: () => void;
    };
    const original = proto.scrollIntoView;
    proto.scrollIntoView = function (this: Element) {
      scrolled.push(this);
    };
    restore = () => {
      proto.scrollIntoView = original;
    };
  });

  afterEach(() => {
    restore();
    resetDom();
  });

  test("the_passage_is_found_by_the_shared_examples", async () => {
    const examples = JSON.parse(
      await readFile(
        new URL(
          "../../../../tests/fixtures/preview-passage/examples.json",
          import.meta.url,
        ),
        "utf8",
      ),
    ) as {
      name: string;
      blocks: string[];
      passage: string;
      found: string | null;
    }[];
    assert.ok(examples.length > 0);
    for (const example of examples) {
      const content = document.createElement("div");
      for (const block of example.blocks) {
        content.appendChild(document.createElement("p")).textContent = block;
      }
      const place = passagePlace(content, example.passage);
      if (example.found === null) {
        assert.equal(place, null, example.name);
        continue;
      }
      assert.ok(place, example.name);
      const rest = place.startContainer.textContent?.slice(place.startOffset);
      assert.equal(
        rest?.slice(0, example.found.length),
        example.found,
        example.name,
      );
    }
  });

  test("every_preview_opens_at_the_passage", async () => {
    const passage = "the goods arrive in May";

    open(
      "md",
      passage,
      markdown("first needle here\n\nThe goods arrive in May."),
    );
    assert.equal(await scrolledText(), "The goods arrive in May.");
    resetDom();

    scrolled = [];
    open("docx", passage, office(DOCUMENT));
    assert.equal(await scrolledText(), "The goods arrive in May.");
    resetDom();

    // The slide of the locator decides; the passage is looked for inside it.
    scrolled = [];
    open("pptx", passage, {
      ...office(DECK),
      snippet: makeSnippet(0, [], { locator: { kind: "slide", slide: 2 } }),
    });
    assert.equal(await scrolledText(), "Later: the goods arrive in May.");
    resetDom();

    // The Text view shows the marked passage of the context window.
    scrolled = [];
    const context: TextContextWindow = {
      before: "first needle here ",
      snippet: passage,
      after: " and more",
      leading_truncated: false,
      trailing_truncated: false,
      aligned: true,
    };
    open("txt", passage, { textContext: context });
    assert.equal(await scrolledText(), passage);
    resetDom();

    // Without that window, the passage is looked for in what is shown.
    scrolled = [];
    open("txt", passage, {
      snippet: null,
      textContext: {
        ...context,
        before: "",
        snippet: "",
        after: "An opening. The goods arrive in May.",
        aligned: false,
      },
    });
    assert.equal(await scrolledText(), "An opening. The goods arrive in May.");
    resetDom();

    // The frame cannot be read, so the engine puts the anchor.
    const { createObjectURL, revokeObjectURL } = URL;
    URL.createObjectURL = () => "blob:seeky-passage-test";
    URL.revokeObjectURL = () => undefined;
    try {
      const fake = fakeDesktopTransport();
      fake.setReply("get_preview_html", {
        html: "<p>x</p>",
        truncated: false,
        bytes_read: 8,
        match_count: 1,
        has_first_hit: true,
        has_passage: true,
        external_resources_blocked: false,
      });
      const api = createDesktopApi(fake.transport);
      const view = open("html", passage, {
        previewInfo: { kind: "html", pages: null },
        fetchPreviewHtml: api.getPreviewHtml,
      });
      await waitFor(() => {
        assert.equal(
          view.container.querySelector("iframe")?.getAttribute("src"),
          "blob:seeky-passage-test#seeky-passage",
        );
      });
      assert.equal(fake.invocations.at(-1)?.args?.passage, passage);
    } finally {
      URL.createObjectURL = createObjectURL;
      URL.revokeObjectURL = revokeObjectURL;
    }
  });

  test("a_markdown_passage_is_found_without_its_syntax", async () => {
    const file = [
      "first needle here",
      "",
      "## Delivery",
      "",
      "- The **goods** arrive in [May](https://example.com) of `2026`.",
      "",
      "| Item | Price |",
      "| ---- | ----- |",
      "| pump | 100   |",
      "",
      "> [!NOTE]-",
      "> Sealed *twice* by hand.",
      "",
      "```",
      "# count rows\ntotal = __len__",
      "```",
    ].join("\n");
    // As the extractor writes them: its blocks, one in each line.
    const passages: [string, string][] = [
      [
        "Delivery\n- The **goods** arrive in [May](https://example.com) of `2026`.",
        "Delivery",
      ],
      ["pump\n100", "pump"],
      ["Sealed *twice* by hand.", "Sealed "],
      // Code is shown as it is written, and so is its passage.
      ["# count rows\ntotal = __len__", "# count rows\ntotal = __len__"],
    ];
    for (const [passage, place] of passages) {
      scrolled = [];
      const view = open("md", passage, markdown(file));
      assert.equal(await scrolledText(), place, passage);
      // A closed callout is opened, so that the place can be seen.
      if (passage.startsWith("Sealed")) {
        assert.equal(view.container.querySelector("details")?.open, true);
      }
      resetDom();
    }
  });

  test("without_the_passage_a_preview_opens_at_the_first_mark", async () => {
    const missing = "a passage that the file does not have";

    open("md", missing, markdown("some text\n\nfirst needle here"));
    assert.equal(await scrolledText(), "needle");
    resetDom();

    scrolled = [];
    open("docx", missing, office(DOCUMENT));
    assert.equal(await scrolledText(), "needle");
    resetDom();

    // Without a mark it stays at the top.
    scrolled = [];
    const view = open("md", missing, {
      ...markdown("some text"),
      marks: [],
    });
    await waitFor(() => {
      assert.ok(view.container.querySelector(".preview-markdown-body"));
    });
    assert.deepEqual(scrolled, []);
  });

  test("a_place_far_down_a_long_block_is_brought_into_view", () => {
    const scroller = document.body.appendChild(document.createElement("div"));
    scroller.style.overflowY = "auto";
    Object.defineProperties(scroller, {
      scrollHeight: { value: 900 },
      clientHeight: { value: 100 },
    });
    scroller.getBoundingClientRect = () => ({ top: 10 }) as DOMRect;
    const block = scroller.appendChild(document.createElement("pre"));
    block.textContent = "many lines then the place";
    const proto = window.Range.prototype as unknown as {
      getBoundingClientRect?: () => { top: number };
    };
    proto.getBoundingClientRect = () => ({ top: 500 });
    try {
      const place = passagePlace(scroller, "the place");
      assert.ok(place);
      showPlace(place);
    } finally {
      delete proto.getBoundingClientRect;
      scroller.remove();
    }

    assert.deepEqual(scrolled, [block]);
    // The place ends up in the middle of the scrolled box.
    assert.equal(scroller.scrollTop, 440);
  });

  test("a_document_that_is_shown_again_is_read_again", async () => {
    let reads = 0;
    const pane = (docId: string, ext: string) =>
      createElement(PreviewPane, {
        hit: makeHit(docId, 1, 1, { ext }),
        snippet: null,
        document: null,
        onClose: () => undefined,
        onOpen: () => undefined,
        onReveal: () => undefined,
        onOpenCopy: () => undefined,
        onRevealCopy: () => undefined,
        fetchPreviewMarkdown: async () => {
          reads += 1;
          const content = `version ${reads}`;
          return {
            kind: "markdown",
            content,
            truncated: false,
            bytes_read: content.length,
          };
        },
      });
    const view = renderLocalized(pane("a", "md"));
    await waitFor(() =>
      assert.match(view.container.textContent ?? "", /version 1/),
    );
    for (const [docId, ext] of [
      ["b", "txt"],
      ["a", "md"],
    ]) {
      await act(async () => {
        view.rerender(createElement(I18nProvider, null, pane(docId, ext)));
      });
    }
    await waitFor(() =>
      assert.match(view.container.textContent ?? "", /version 2/),
    );
  });
});
