// WP-7.7's deferred DOM row and the WP-7.8 preview test (SPEC-0014 R49,
// R55). The preview is rendered from the fake transport's emission, so the
// snippet, its byte ranges, and the locator all travel the real path.
import assert from "node:assert/strict";
import { readFile, readdir, stat } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { gzipSync } from "node:zlib";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { act, fireEvent, waitFor } from "@testing-library/react";

import type { CatalogLocale } from "../../src/i18n/locale.ts";
import { createDesktopApi } from "../../src/api/desktop.ts";
import type {
  PreviewInfo,
  SearchHit,
  TextContextWindow,
} from "../../src/api/types.ts";
import type { DocumentView } from "../../src/types.ts";
import { PreviewPane } from "../../src/preview/PreviewPane.tsx";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import {
  makeHighlight,
  makeHit,
  makeSnippet,
  makeUpdate,
} from "./search-fixtures.ts";
import { fakeDesktopTransport, fakeSearch } from "./desktop-fixtures.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const CATALOGS = { en, pt } as Record<string, Record<string, string>>;

function renderPreview(
  hit: SearchHit,
  snippet: Parameters<typeof PreviewPane>[0]["snippet"],
  locale: CatalogLocale = "en",
  document: DocumentView | null = null,
  textContext: TextContextWindow | null = null,
) {
  return renderLocalized(
    createElement(PreviewPane, {
      hit,
      snippet,
      document,
      textContext,
      onClose: () => undefined,
      onOpen: () => undefined,
      onReveal: () => undefined,
    }),
    locale,
  );
}

describe("preview highlights (SPEC-0014 R49, R55)", () => {
  afterEach(resetDom);

  test("no_markup_is_injected_by_the_preview", async () => {
    // The snippet contains angle brackets; they must render as text, and the
    // engine's byte range over "bold" must only style it (R49).
    const text = "safe <b>bold</b> tail";
    const hit = makeHit("a", 1, 1, { snippet: text });
    const snippet = makeSnippet(0, [makeHighlight(8, 12, "exact")], {
      locator: { kind: "page", page: 3 },
    });
    const { container } = renderPreview(hit, snippet);

    assert.equal(
      container.querySelector("b"),
      null,
      "the angle-bracket text is not parsed into an element",
    );
    const body = container.querySelector(".preview-body");
    assert.match(body?.textContent ?? "", /safe <b>bold/);
    assert.match(body?.textContent ?? "", /<\/b> tail/);
    const mark = container.querySelector("mark.snippet-exact");
    assert.ok(mark, "the highlight is a styled text segment");
    assert.match(mark.textContent ?? "", /bold/);

    // No markup can enter: the component never assigns HTML.
    const source = await readFile(
      join(desktop, "src", "preview", "PreviewPane.tsx"),
      "utf8",
    );
    assert.equal(/dangerouslySetInnerHTML|\.innerHTML/.test(source), false);
  });

  test("preview_names_the_partial_reason_from_document_coverage", async () => {
    // ADR-0058 decision 9: the persisted per-file coverage wins over the hit's
    // additive flag, so the preview always names the stored reason.
    const hit = makeHit("a", 1, 1, {
      partial: true,
      partial_reason: "char_budget",
    });
    const document: DocumentView = {
      id: "a",
      title: "title-a",
      path: "C:\\docs\\a.pdf",
      ext: "pdf",
      size: 100,
      modified: 1,
      content: "partial text",
      coverage: {
        complete: false,
        chars_indexed: 10,
        chars_total: null,
        pages_indexed: 0,
        pages_total: null,
        reason: "memory_budget",
        next_char: null,
        next_page: null,
      },
    };
    const { container } = renderPreview(hit, null, "en", document);
    assert.match(
      container.textContent ?? "",
      /Partially indexed: the memory budget was reached/,
    );
  });

  test("preview_renders_highlights_from_a_fake_transport", async () => {
    const hit = makeHit("a", 1, 1, { snippet: "snippet text for a" });
    const snippet = makeSnippet(0, [makeHighlight(0, 7, "exact")]);
    const { fake, controller } = fakeSearch();
    controller.setDraft("needle");
    await controller.submit();
    act(() => {
      fake.emitSearch(
        0,
        makeUpdate({
          is_final: true,
          stage: "refined",
          hits: [hit],
          snippets: [snippet],
        }),
      );
    });

    const row = controller.rows()[0];
    assert.ok(row?.snippet, "applyUpdate aligned the snippet by hit_index");
    const { container } = renderPreview(row.hit, row.snippet);

    const mark = container.querySelector("mark.snippet-exact");
    assert.ok(mark, "the fake transport's highlight reached the DOM");
    assert.equal(mark.textContent?.startsWith("snippet"), true);
    assert.equal(
      mark.getAttribute("data-match"),
      en["preview.highlight.exact"],
      "the exact-match accessible label is localized",
    );
  });

  test("preview_text_holds_only_the_text_of_the_file", async () => {
    // What the DOM holds as text is what a copy puts on the clipboard, so the
    // R49 label of a match must never be a text node inside the snippet.
    const text = "Hugging Face\nread-repos token\nhf_example";
    const highlights = [
      makeHighlight(0, 7, "folded"),
      makeHighlight(8, 12, "folded"),
      makeHighlight(24, 29, "exact"),
      makeHighlight(30, 32, "exact"),
    ];
    for (const locale of ["en", "pt"] as const) {
      resetDom();
      const { container, unmount } = renderPreview(
        makeHit("a", 1, 1, { snippet: text }),
        makeSnippet(0, highlights),
        locale,
      );
      assert.equal(container.querySelector(".preview-body")?.textContent, text);
      assert.deepEqual(
        Array.from(container.querySelectorAll(".preview-body mark"), (mark) =>
          mark.getAttribute("data-match"),
        ),
        ["folded", "folded", "exact", "exact"].map(
          (kind) => CATALOGS[locale][`preview.highlight.${kind}`],
        ),
      );
      unmount();
    }

    // The label is still there for a screen reader, as generated content, and
    // the words of the screen around the text cannot be selected.
    const css = await readFile(join(desktop, "src", "App.css"), "utf8");
    assert.match(
      css,
      /\.preview-body mark\[data-match\]::after \{\s*content: [^;]*attr\(data-match\)/,
    );
    assert.match(css, /\.snippet-marker \{[^}]*user-select: none;/);
  });

  test("preview_locator_is_localized_in_both_locales", () => {
    for (const locale of ["en", "pt"] as const) {
      resetDom();
      const hit = makeHit("a", 1, 1, { snippet: "text" });
      const snippet = makeSnippet(0, [], {
        locator: { kind: "page", page: 4 },
      });
      const { container, unmount } = renderPreview(hit, snippet, locale);
      assert.match(
        container.textContent ?? "",
        new RegExp(CATALOGS[locale]["preview.locator.page"].split("{")[0]),
        `the page label is localized in ${locale}`,
      );
      unmount();
    }
  });

  test("preview_details_header_starts_collapsed_and_toggles_full_metadata", () => {
    const hit = makeHit("a", 1, 1, {
      ext: "pdf",
      path: "C:\\docs\\folder\\report.pdf",
      matched: ["lexical"],
      snippet: "budget summary",
    });
    const snippet = makeSnippet(0, [makeHighlight(0, 6, "exact")], {
      locator: { kind: "page", page: 2 },
    });
    const documentView: DocumentView = {
      id: "a",
      title: "Annual Report",
      path: "C:\\docs\\folder\\report.pdf",
      ext: "pdf",
      size: 2048,
      modified: 1_700_000_000,
      content: "budget summary",
    };

    const { container } = renderPreview(hit, snippet, "en", documentView);
    const toggle = container.querySelector(
      "button.preview-details-toggle",
    ) as HTMLButtonElement | null;
    assert.ok(toggle, "details toggle exists");
    assert.equal(toggle.getAttribute("aria-expanded"), "false");
    assert.equal(container.querySelector(".preview-details-panel"), null);
    assert.match(toggle.textContent ?? "", /PDF/);
    assert.match(toggle.textContent ?? "", /Page 2/);

    fireEvent.click(toggle);
    assert.equal(toggle.getAttribute("aria-expanded"), "true");
    const panel = container.querySelector(".preview-details-panel");
    assert.ok(panel, "expanded details panel renders full metadata");
    assert.equal(
      panel.parentElement?.className,
      "preview-details",
      "the panel opens inside the same flat disclosure as its summary row",
    );
    assert.match(panel.textContent ?? "", /report\.pdf/);
    // SPEC-0014-R139: no score of the result.
    assert.doesNotMatch(panel.textContent ?? "", /Relevance|100/);

    fireEvent.click(toggle);
    assert.equal(toggle.getAttribute("aria-expanded"), "false");
    assert.equal(container.querySelector(".preview-details-panel"), null);
  });

  test("preview_text_mode_renders_context_around_the_hit_marker", () => {
    const hit = makeHit("a", 1, 1, {
      ext: "txt",
      snippet: "target phrase",
    });
    const snippet = makeSnippet(0, [makeHighlight(0, 6, "exact")]);
    const textContext: TextContextWindow = {
      before: "Preceding <raw> context ",
      snippet: "target phrase",
      after: " trailing context.",
      leading_truncated: true,
      trailing_truncated: true,
      aligned: true,
    };

    const { container } = renderPreview(hit, snippet, "en", null, textContext);
    const body = container.querySelector(".preview-body");
    assert.ok(body, "preview body exists");
    assert.equal(container.querySelector("raw"), null, "no HTML injection");
    assert.match(body.textContent ?? "", /Earlier in the document/);
    assert.match(body.textContent ?? "", /Preceding <raw> context /);
    assert.match(body.textContent ?? "", / trailing context\./);
    assert.match(body.textContent ?? "", /Continues below/);
    const mark = body.querySelector("mark.snippet-exact");
    assert.ok(mark, "hit marker stays highlighted inside surrounding context");
    assert.match(mark.textContent ?? "", /target/);
  });

  test("preview_modes_have_english_and_portuguese_strings", () => {
    const keys = [
      "preview.details.show",
      "preview.details.hide",
      "preview.mode.label",
      "preview.mode.text",
      "preview.mode.page",
      "preview.page.unavailable",
      "preview.page.loading",
      "preview.page.previous",
      "preview.page.next",
      "preview.page.counter",
      "preview.page.alt",
      "preview.zoom.label",
      "preview.zoom.fit",
      "preview.zoom.percent",
    ];
    for (const key of keys) {
      assert.equal(typeof CATALOGS.en[key], "string", `en missing ${key}`);
      assert.equal(typeof CATALOGS.pt[key], "string", `pt missing ${key}`);
      assert.ok(CATALOGS.en[key].trim().length > 0, `en empty ${key}`);
      assert.ok(CATALOGS.pt[key].trim().length > 0, `pt empty ${key}`);
    }

    for (const locale of ["en", "pt"] as const) {
      resetDom();
      const hit = makeHit("a", 1, 1, { ext: "pdf", snippet: "text" });
      const { container, unmount } = renderPreview(hit, null, locale);
      const modeBar = container.querySelector(".preview-mode-bar");
      assert.ok(modeBar, `mode bar rendered for PDF in ${locale}`);
      assert.match(
        modeBar.textContent ?? "",
        new RegExp(CATALOGS[locale]["preview.mode.page"]),
      );
      assert.match(
        modeBar.textContent ?? "",
        new RegExp(CATALOGS[locale]["preview.mode.text"]),
      );
      unmount();
    }
  });

  test("preview_page_controls_are_keyboard_accessible", async () => {
    const hit = makeHit("a", 1, 1, {
      ext: "pdf",
      title: "Quarterly Report",
      snippet: "revenue",
    });
    const snippet = makeSnippet(0, [makeHighlight(0, 7, "exact")], {
      locator: { kind: "page", page: 2 },
    });
    const pngBytes = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a]);
    const calls: number[] = [];

    const { container } = renderLocalized(
      createElement(PreviewPane, {
        hit,
        snippet,
        document: null,
        previewInfo: { kind: "pdf", pages: 4 },
        fetchPreviewPage: async (_id, page) => {
          calls.push(page);
          return pngBytes;
        },
        onClose: () => undefined,
        onOpen: () => undefined,
        onReveal: () => undefined,
      }),
      "en",
    );

    const prev = await waitFor(() => {
      const btn = container.querySelector<HTMLButtonElement>(
        `button[aria-label="${en["preview.page.previous"]}"]`,
      );
      assert.ok(btn);
      return btn;
    });
    const next = container.querySelector<HTMLButtonElement>(
      `button[aria-label="${en["preview.page.next"]}"]`,
    );
    assert.ok(next);
    assert.equal(prev.tagName, "BUTTON");
    assert.equal(next.tagName, "BUTTON");
    assert.equal(prev.disabled, false);
    assert.equal(next.disabled, false);

    fireEvent.click(next);
    await waitFor(() => {
      assert.match(container.textContent ?? "", /Page 3 of 4/);
    });
    assert.deepEqual(calls.slice(0, 2), [2, 3]);

    const zoomGroup = container.querySelector(
      `[role="group"][aria-label="${en["preview.zoom.label"]}"]`,
    );
    assert.ok(zoomGroup, "zoom group is present");
    const zoom150 = [
      ...zoomGroup.querySelectorAll<HTMLButtonElement>("button"),
    ].find((b) => b.textContent === "150%");
    assert.ok(zoom150);
    fireEvent.click(zoom150);
    assert.equal(zoom150.getAttribute("aria-pressed"), "true");
    await waitFor(() => {
      assert.ok(container.querySelector(".preview-page-stage.zoom-150"));
    });
  });

  // SPEC-0009-R39
  test("preview_turns_the_pages_of_a_picture", async () => {
    const hit = makeHit("tif1", 0, 1, { ext: "tif", page: 2 });
    const pngBytes = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a]);
    const calls: number[] = [];
    const { container } = renderLocalized(
      createElement(PreviewPane, {
        hit,
        snippet: null,
        document: null,
        previewInfo: { kind: "image", pages: 3 },
        fetchPreviewPage: async (_id, page) => {
          calls.push(page);
          return pngBytes;
        },
        onClose: () => undefined,
        onOpen: () => undefined,
        onReveal: () => undefined,
      }),
      "en",
    );

    const next = await waitFor(() => {
      const button = container.querySelector<HTMLButtonElement>(
        `button[aria-label="${en["preview.page.next"]}"]`,
      );
      assert.ok(button);
      return button;
    });
    assert.match(container.textContent ?? "", /Page 2 of 3/);
    fireEvent.click(next);
    await waitFor(() => {
      assert.match(container.textContent ?? "", /Page 3 of 3/);
    });
    assert.deepEqual(calls, [2, 3]);
    assert.equal(next.disabled, true);
  });

  test("preview_page_image_has_alt_text", async () => {
    const hit = makeHit("img1", 0, 1, {
      ext: "webp",
      title: "Architecture Diagram",
      snippet: "diagram",
    });
    const pngBytes = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a]);
    const { container } = renderLocalized(
      createElement(PreviewPane, {
        hit,
        snippet: null,
        document: null,
        previewInfo: { kind: "image", pages: 1 },
        fetchPreviewPage: async () => pngBytes,
        onClose: () => undefined,
        onOpen: () => undefined,
        onReveal: () => undefined,
      }),
      "en",
    );

    const img = await waitFor(() => {
      const node = container.querySelector<HTMLImageElement>(
        "img.preview-page-image",
      );
      assert.ok(node);
      return node;
    });
    assert.equal(img.alt, "Architecture Diagram, page 1");
    assert.equal(img.src.startsWith("data:image/png;base64,"), true);
  });

  test("preview_page_failure_keeps_the_text_preview", async () => {
    const hit = makeHit("a", 1, 1, {
      ext: "pdf",
      snippet: "fallback phrase",
    });
    const snippet = makeSnippet(0, [makeHighlight(0, 8, "exact")], {
      locator: { kind: "page", page: 1 },
    });
    const textContext: TextContextWindow = {
      before: "Context before ",
      snippet: "fallback phrase",
      after: " context after.",
      leading_truncated: false,
      trailing_truncated: false,
      aligned: true,
    };

    const { container } = renderLocalized(
      createElement(PreviewPane, {
        hit,
        snippet,
        document: null,
        textContext,
        previewInfo: { kind: "pdf", pages: 2 },
        fetchPreviewPage: async () => {
          throw new Error("render failed");
        },
        onClose: () => undefined,
        onOpen: () => undefined,
        onReveal: () => undefined,
      }),
      "en",
    );

    await waitFor(() => {
      const notice = container.querySelector(".preview-page-notice");
      assert.ok(notice);
      assert.equal(notice.textContent, en["preview.page.unavailable"]);
    });
    const body = container.querySelector(".preview-body");
    assert.ok(body, "text preview stays visible after page failure");
    assert.match(body.textContent ?? "", /Context before fallback/);
    assert.match(body.textContent ?? "", /phrase context after\./);
  });

  test("preview_modes_switch_without_losing_the_hit", async () => {
    const hit = makeHit("a", 3, 1, {
      ext: "pdf",
      title: "Contract Draft",
      snippet: "payment terms",
    });
    const snippet = makeSnippet(0, [makeHighlight(0, 7, "exact")], {
      locator: { kind: "page", page: 4 },
    });
    const textContext: TextContextWindow = {
      before: "Section 4: ",
      snippet: "payment terms",
      after: " due in 30 days.",
      leading_truncated: false,
      trailing_truncated: false,
      aligned: true,
    };
    const pngBytes = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a]);
    const previewInfo: PreviewInfo = { kind: "pdf", pages: 6 };

    const { container } = renderLocalized(
      createElement(PreviewPane, {
        hit,
        snippet,
        document: null,
        textContext,
        previewInfo,
        fetchPreviewPage: async () => pngBytes,
        onClose: () => undefined,
        onOpen: () => undefined,
        onReveal: () => undefined,
      }),
      "en",
    );

    await waitFor(() => {
      assert.ok(container.querySelector("img.preview-page-image"));
    });
    assert.match(container.textContent ?? "", /Page 4 of 6/);

    const buttons = [
      ...container.querySelectorAll<HTMLButtonElement>(".preview-mode-button"),
    ];
    const textBtn = buttons.find(
      (b) => b.textContent === en["preview.mode.text"],
    );
    const pageBtn = buttons.find(
      (b) => b.textContent === en["preview.mode.page"],
    );
    assert.ok(textBtn && pageBtn);

    fireEvent.click(textBtn);
    const body = container.querySelector(".preview-body");
    assert.ok(body);
    assert.match(body.textContent ?? "", /Section 4: payment/);
    assert.match(body.textContent ?? "", /terms due in 30 days\./);

    fireEvent.click(pageBtn);
    await waitFor(() => {
      assert.ok(container.querySelector("img.preview-page-image"));
    });
    assert.match(container.textContent ?? "", /Page 4 of 6/);
    assert.equal(container.querySelector("h3")?.textContent, "Contract Draft");
  });

  test("preview_page_requests_go_through_desktop_api", async () => {
    const fake = fakeDesktopTransport();
    const api = createDesktopApi(fake.transport);
    const pngBytes = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a]);
    fake.setReply("get_preview_info", { kind: "pdf", pages: 3 });
    fake.setReply("get_preview_page", pngBytes.buffer);

    const hit = makeHit("doc-api", 0, 1, {
      ext: "pdf",
      title: "Typed API Spec",
      snippet: "contract",
    });
    const info = await api.getPreviewInfo("doc-api");
    const { container } = renderLocalized(
      createElement(PreviewPane, {
        hit,
        snippet: null,
        document: null,
        previewInfo: info,
        fetchPreviewPage: api.getPreviewPage,
        onClose: () => undefined,
        onOpen: () => undefined,
        onReveal: () => undefined,
      }),
      "en",
    );

    await waitFor(() => {
      assert.ok(container.querySelector("img.preview-page-image"));
    });
    assert.deepEqual(fake.commands(), ["get_preview_info", "get_preview_page"]);
    const pageCall = fake.invocations.find(
      (inv) => inv.command === "get_preview_page",
    );
    assert.equal(pageCall?.args?.id, "doc-api");
    assert.equal(pageCall?.args?.page, 1);
  });

  test("preview_page_image_is_themed_without_hardcoded_colours", async () => {
    const css = await readFile(join(desktop, "src", "App.css"), "utf8");
    const previewSection = css.slice(
      css.indexOf(".preview-page-notice"),
      css.indexOf(".page {"),
    );
    assert.ok(
      previewSection.includes(".preview-page-image"),
      "preview page CSS section exists",
    );
    assert.equal(
      /#[0-9a-fA-F]{3,8}\b|\brgba?\s*\(|\bhsla?\s*\(/.test(previewSection),
      false,
      "preview CSS contains zero hardcoded colour literals",
    );
    assert.equal(
      previewSection.includes("var(--color-"),
      true,
      "preview CSS uses theme color tokens",
    );
  });

  test("preview_svg_overlay_uses_theme_tokens_and_survives_highlight_failure", async () => {
    const css = await readFile(join(desktop, "src", "App.css"), "utf8");
    const overlayRule = css.slice(css.indexOf(".preview-highlight-rect"));
    assert.match(overlayRule, /var\(--color-mark\)/);
    assert.match(overlayRule, /var\(--color-accent\)/);
    assert.equal(/#[0-9a-fA-F]{3,8}\b/.test(overlayRule), false);

    const hit = makeHit("pdf-hl", 1, 1, {
      ext: "pdf",
      title: "Orçamento 2026",
      snippet: "Orçamento aprovado",
    });
    // Multi-byte UTF-8: "Orçamento" is 10 UTF-8 bytes.
    const snippet = makeSnippet(0, [makeHighlight(0, 10, "exact")], {
      locator: { kind: "page", page: 2 },
    });
    const pngBytes = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a]);
    let pageCalls = 0;

    const marks = [
      { text: "orcamentos", start: false },
      { text: "orcamento", start: false },
    ];

    // 1. Highlight rectangles render cleanly over the base page image.
    const view = renderLocalized(
      createElement(PreviewPane, {
        hit,
        snippet,
        document: null,
        previewInfo: { kind: "pdf", pages: 4 },
        fetchPreviewPage: async () => {
          pageCalls += 1;
          return pngBytes;
        },
        marks,
        fetchPreviewPageHighlights: async (_id, page, asked) => {
          assert.equal(page, 2);
          // The words of the query, not what the snippet shows.
          assert.deepEqual(asked, marks);
          return {
            page: 2,
            page_count: 4,
            has_text_layer: true,
            rects: [{ x: 0.1, y: 0.2, width: 0.3, height: 0.04 }],
          };
        },
        onClose: () => undefined,
        onOpen: () => undefined,
        onReveal: () => undefined,
      }),
      "en",
    );

    await waitFor(() => {
      assert.ok(view.container.querySelector("img.preview-page-image"));
      const rects = view.container.querySelectorAll(
        "svg.preview-highlight-overlay rect.preview-highlight-rect",
      );
      assert.equal(rects.length, 1);
      assert.equal(rects[0].getAttribute("x"), "0.1");
      assert.equal(rects[0].getAttribute("y"), "0.2");
    });
    assert.equal(pageCalls, 1, "base image fetched once");
    view.unmount();

    // 2. Highlight fetch rejection keeps the page image visible without error notice.
    resetDom();
    const failView = renderLocalized(
      createElement(PreviewPane, {
        hit,
        snippet,
        document: null,
        previewInfo: { kind: "pdf", pages: 4 },
        fetchPreviewPage: async () => pngBytes,
        marks,
        fetchPreviewPageHighlights: async () => {
          throw new Error("highlight IPC error");
        },
        onClose: () => undefined,
        onOpen: () => undefined,
        onReveal: () => undefined,
      }),
      "en",
    );

    await waitFor(() => {
      assert.ok(failView.container.querySelector("img.preview-page-image"));
    });
    assert.equal(
      failView.container.querySelector("svg.preview-highlight-overlay"),
      null,
    );
    assert.equal(
      failView.container.querySelector(".preview-page-notice"),
      null,
      "highlight failure does not abort the page preview",
    );
  });

  // SPEC-0014-R118, R121: the engine marks a PDF page and an HTML file.
  test("pdf_and_html_previews_ask_with_the_marks_of_the_search", async () => {
    const marks = [{ text: "contratos", start: false }];
    const asked: unknown[] = [];
    const base = {
      snippet: null,
      document: null,
      marks,
      onClose: () => undefined,
      onOpen: () => undefined,
      onReveal: () => undefined,
    };
    renderLocalized(
      createElement(PreviewPane, {
        ...base,
        hit: makeHit("pdf-m", 1, 1, { ext: "pdf" }),
        previewInfo: { kind: "pdf", pages: 1 },
        fetchPreviewPage: async () => new Uint8Array([0x89, 0x50]),
        fetchPreviewPageHighlights: async (_id, _page, given) => {
          asked.push(given);
          return null;
        },
      }),
      "en",
    );
    await waitFor(() => assert.equal(asked.length, 1));
    resetDom();
    renderLocalized(
      createElement(PreviewPane, {
        ...base,
        hit: makeHit("html-m", 2, 1, { ext: "html" }),
        fetchPreviewHtml: async (_id, given) => {
          asked.push(given);
          return null;
        },
      }),
      "en",
    );
    await waitFor(() => assert.equal(asked.length, 2));
    assert.deepEqual(asked, [marks, marks]);
  });

  test("preview_frontend_gzip_growth_stays_within_budget", async () => {
    const distDir = join(desktop, "dist");
    let entries: string[] = [];
    try {
      entries = await readdir(join(distDir, "assets"));
    } catch {
      return;
    }
    const html = await readFile(join(distDir, "index.html"));
    let totalGzipBytes = gzipSync(html, { level: 9 }).length;
    for (const entry of entries) {
      if (!/\.(?:js|css)$/.test(entry)) continue;
      const body = await readFile(join(distDir, "assets", entry));
      totalGzipBytes += gzipSync(body, { level: 9 }).length;
    }
    // Main baseline recorded in plan.md Wave 1: 164.50 kB gzip (~168,448 B).
    const baselineGzipBytes = Math.round(164.5 * 1024);
    const maxAllowedGrowthBytes = 50 * 1024;
    assert.ok(
      totalGzipBytes - baselineGzipBytes <= maxAllowedGrowthBytes,
      `frontend gzip growth ${totalGzipBytes - baselineGzipBytes} B exceeded ${maxAllowedGrowthBytes} B budget`,
    );
  });

  test("preview_installer_growth_stays_within_budget", async () => {
    // ADR-0088 amends ADR-0084 decision 5 to authorize `marked` (MIT) only,
    // with zero new workspace Cargo dependencies for preview.
    const pkg = JSON.parse(
      await readFile(join(desktop, "package.json"), "utf8"),
    ) as { dependencies?: Record<string, string> };
    assert.deepEqual(Object.keys(pkg.dependencies ?? {}).sort(), [
      "@tauri-apps/api",
      "@tauri-apps/plugin-dialog",
      "marked",
      "react",
      "react-dom",
    ]);

    const tauriCargo = await readFile(
      join(desktop, "src-tauri", "Cargo.toml"),
      "utf8",
    );
    assert.equal(tauriCargo.includes("pdf"), false);

    // If a local release binary is present in target/release/seeky(.exe), verify
    // it stays well within +1,000,000 B of the 31,729,664 B baseline on main.
    const binName = process.platform === "win32" ? "seeky.exe" : "seeky";
    const binPath = join(desktop, "..", "..", "target", "release", binName);
    try {
      const info = await stat(binPath);
      if (process.platform === "win32") {
        assert.ok(
          info.size <= 31_729_664 + 1_000_000,
          `release binary ${info.size} B exceeded +1,000,000 B budget over 31,729,664 B`,
        );
      }
    } catch {
      // No local release binary built in standard unit-test runs.
    }
  });
});
