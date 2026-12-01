// SPEC-0014-R50: a hit's `HitSnippet` is attached by `hit_index` into the same
// emission's `response.hits`, follows the hit's identity across emissions, and
// never rewrites the snippet string.
import assert from "node:assert/strict";
import { describe, test } from "node:test";

import { toSegments } from "../../src/preview/segments.ts";
import { applyUpdate } from "../../src/search/emissions.ts";
import {
  makeHit,
  makeHighlight,
  makeSnippet,
  makeUpdate,
} from "./search-fixtures.ts";

function locatorPage(row: { snippet: { locator: unknown } | null }): number {
  const locator = row.snippet?.locator as { kind?: string; page?: number };
  return locator?.kind === "page" && typeof locator.page === "number"
    ? locator.page
    : -1;
}

describe("snippet alignment (SPEC-0014 R50)", () => {
  test("snippets_align_by_hit_index", () => {
    const first = makeHit("doc-a", 1);
    const second = makeHit("doc-b", 1);
    const view = applyUpdate(
      null,
      makeUpdate({
        hits: [first, second],
        snippets: [
          makeSnippet(0, [], { locator: { kind: "page", page: 2 } }),
          makeSnippet(1, [], { locator: { kind: "page", page: 9 } }),
        ],
      }),
    );
    assert.deepEqual(
      view.rows.map((row) => row.key),
      ["doc-a:1", "doc-b:1"],
    );
    assert.equal(locatorPage(view.rows[0]), 2);
    assert.equal(locatorPage(view.rows[1]), 9);

    // A later emission reorders the same hits; each row keeps the snippet of
    // its own identity, not the snippet of its old position.
    const reordered = applyUpdate(
      view,
      makeUpdate({
        stage: "refined",
        sequence: 1,
        is_final: true,
        hits: [second, first],
        snippets: [
          makeSnippet(0, [], { locator: { kind: "page", page: 9 } }),
          makeSnippet(1, [], { locator: { kind: "page", page: 2 } }),
        ],
      }),
    );
    assert.deepEqual(
      reordered.rows.map((row) => row.key),
      ["doc-b:1", "doc-a:1"],
    );
    assert.equal(locatorPage(reordered.rows[0]), 9);
    assert.equal(locatorPage(reordered.rows[1]), 2);
  });

  test("an_out_of_range_or_duplicate_hit_index_is_ignored", () => {
    const hit = makeHit("doc-a", 1);
    const view = applyUpdate(
      null,
      makeUpdate({
        hits: [hit],
        snippets: [
          makeSnippet(1, [], { locator: { kind: "page", page: 7 } }), // out of range
          makeSnippet(-1, [], { locator: { kind: "page", page: 8 } }),
          makeSnippet(0, [], { locator: { kind: "page", page: 3 } }), // first wins
          makeSnippet(0, [], { locator: { kind: "page", page: 4 } }),
        ],
      }),
    );
    assert.equal(view.rows.length, 1);
    assert.equal(locatorPage(view.rows[0]), 3);
    // An emission with no snippets leaves every row without one.
    const bare = applyUpdate(
      view,
      makeUpdate({ stage: "instant", hits: [hit] }),
    );
    assert.equal(bare.rows[0].snippet, null);
  });

  test("snippet_text_is_never_reflowed", () => {
    // Tabs, newlines, runs of spaces, and a non-breaking space are engine
    // text: the desktop keeps the string byte-for-byte.
    const text = "linha 1\n\tlinha 2   com\nespaços\u00a0e\tfim";
    const hit = makeHit("doc-ws", 1, 1, { snippet: text });
    const [start, end] = [0, new TextEncoder().encode("linha 1").length];
    const view = applyUpdate(
      null,
      makeUpdate({
        hits: [hit],
        snippets: [makeSnippet(0, [makeHighlight(start, end, "exact")])],
      }),
    );
    assert.equal(view.rows[0].hit.snippet, text);
    // Segmenting preserves every byte in order, including the line breaks.
    const segments = toSegments(view.rows[0].hit.snippet, [
      makeHighlight(start, end, "exact"),
    ]);
    assert.equal(segments.map((segment) => segment.text).join(""), text);
    assert.equal(segments[0].text, "linha 1");
  });
});
