// WP-7.7's deferred DOM row and the WP-7.8 preview test (SPEC-0014 R49,
// R55). The preview is rendered from the fake transport's emission, so the
// snippet, its byte ranges, and the locator all travel the real path.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { act } from "@testing-library/react";

import type { CatalogLocale } from "../../src/i18n/locale.ts";
import type { SearchHit } from "../../src/api/types.ts";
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
) {
  return renderLocalized(
    createElement(PreviewPane, {
      hit,
      snippet,
      document,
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
});
