// WP-7.7's deferred DOM row and the WP-7.8 preview test (SPEC-0014 R49,
// R55). The preview is rendered from the fake transport's emission, so the
// snippet, its byte ranges, and the locator all travel the real path.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { act, fireEvent } from "@testing-library/react";

import type { CatalogLocale } from "../../src/i18n/locale.ts";
import type { SearchHit, TextContextWindow } from "../../src/api/types.ts";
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
import { fakeSearch } from "./desktop-fixtures.ts";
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
    assert.ok(
      container.querySelector(".sr-only")?.textContent ===
        en["preview.highlight.exact"],
      "the exact-match accessible label is localized",
    );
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
    assert.match(panel.textContent ?? "", /report\.pdf/);
    assert.match(panel.textContent ?? "", /Relevance/);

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
});
