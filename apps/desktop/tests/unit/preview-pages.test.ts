// Pure page navigation, width clamping/bucketing, initial hit page, and bounded
// two-entry data-URL cache tests (SPEC-0014-R116..R119).
import assert from "node:assert/strict";
import { describe, test } from "node:test";

import {
  clampPage,
  createPreviewPageCache,
  extractHighlightTerms,
  initialPreviewPage,
  pageCacheKey,
  stepPage,
  widthBucket,
} from "../../src/preview/pages.ts";
import { makeHighlight, makeHit, makeSnippet } from "./search-fixtures.ts";

describe("preview page state and cache (SPEC-0014 R116-R119)", () => {
  test("preview_page_width_is_clamped_and_bucketed", () => {
    // Clamps below 480 CSS px up to 480 CSS px (bucketed by 64 px).
    assert.equal(widthBucket(200, 1, "fit"), 512);
    assert.equal(widthBucket(480, 1, "fit"), 512);
    // Clamps above 2000 CSS px at 2000 CSS px * DPR, capped at 4096 px.
    assert.equal(widthBucket(4000, 1, "fit"), 1984);
    assert.equal(widthBucket(4000, 2, "fit"), 4032);
    assert.equal(widthBucket(4000, 3, "fit"), 4096);
    // Minor resize within the same 64px bucket produces an identical width.
    assert.equal(widthBucket(640, 1, "fit"), widthBucket(650, 1, "fit"));
    // Zoom modes increase bucket width predictably.
    assert.ok(widthBucket(520, 1, "100") > widthBucket(520, 1, "fit"));
    assert.ok(widthBucket(520, 1, "150") > widthBucket(520, 1, "100"));
  });

  test("preview_page_request_uses_the_hit_page", () => {
    const pdfHitWithFallbackPage = makeHit("doc-1", 4, 1, {
      ext: "pdf",
      page: 5,
    });
    const locatorSnippet = makeSnippet(0, [makeHighlight(0, 4, "exact")], {
      locator: { kind: "page", page: 12 },
    });
    // Locator page takes precedence over hit.page fallback.
    assert.equal(
      initialPreviewPage(pdfHitWithFallbackPage, locatorSnippet),
      12,
    );
    // Without locator, hit.page is used.
    assert.equal(initialPreviewPage(pdfHitWithFallbackPage, null), 5);
    // Without either, PDF starts on page 1.
    assert.equal(
      initialPreviewPage(makeHit("doc-2", 0, 1, { ext: "pdf" }), null),
      1,
    );
    // A picture with pages (a TIFF) opens on the page of its hit, and one
    // without a page on page 1 (SPEC-0009-R39).
    assert.equal(
      initialPreviewPage(makeHit("img-1", 0, 1, { ext: "tif", page: 3 }), null),
      3,
    );
    assert.equal(
      initialPreviewPage(makeHit("img-2", 0, 1, { ext: "png" }), null),
      1,
    );
    // Page clamping & stepping obey 1..=totalPages.
    assert.equal(clampPage(0, 7), 1);
    assert.equal(clampPage(99, 7), 7);
    assert.equal(stepPage(1, -1, 7), 1);
    assert.equal(stepPage(7, 1, 7), 7);
    assert.equal(stepPage(3, 1, 7), 4);
  });

  test("preview_page_cache_is_bounded_to_two_entries", () => {
    const cache = createPreviewPageCache(2);
    const pngHeader = new Uint8Array([0x89, 0x50, 0x4e, 0x47]);
    const k1 = pageCacheKey("doc-a", 1, 640);
    const k2 = pageCacheKey("doc-a", 2, 640);
    const k3 = pageCacheKey("doc-a", 3, 640);

    const url1 = cache.put(k1, pngHeader);
    assert.equal(url1.startsWith("data:image/png;base64,"), true);
    cache.put(k2, pngHeader);
    assert.equal(cache.size(), 2);

    // Touch k1 so k2 becomes the least recently used entry.
    assert.equal(cache.get(k1), url1);
    cache.put(k3, pngHeader);
    assert.equal(cache.size(), 2);
    assert.equal(cache.has(k1), true);
    assert.equal(cache.has(k2), false);
    assert.equal(cache.has(k3), true);
  });

  test("extractHighlightTerms_uses_utf8_byte_offsets_and_caps_terms", () => {
    const hit = makeHit("doc-pt", 0, 1, {
      ext: "pdf",
      snippet: "Orçamento aprovado rapidamente",
    });
    // "Orçamento" is 10 UTF-8 bytes; "aprovado" starts at byte 11..19.
    const snippet = makeSnippet(0, [
      makeHighlight(0, 10, "exact"),
      makeHighlight(11, 19, "folded"),
      makeHighlight(0, 10, "exact"),
    ]);
    assert.deepEqual(extractHighlightTerms(hit, snippet), [
      "Orçamento",
      "aprovado",
    ]);
    // Semantic-only hit (null snippet or empty highlights) extracts zero terms.
    assert.deepEqual(extractHighlightTerms(hit, null), []);
    assert.deepEqual(extractHighlightTerms(hit, makeSnippet(0, [])), []);
  });
});
