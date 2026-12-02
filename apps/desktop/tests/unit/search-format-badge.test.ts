// The result row's file-type badge: label and tone come from a pure module
// (SPEC-0014 R54), and tones reuse checked token pairs only (§4.11).
import assert from "node:assert/strict";
import { describe, test } from "node:test";

import { formatBadge } from "../../src/search/formatBadge.ts";

describe("format badge (SPEC-0014 R54, §4.11)", () => {
  test("office_families_get_their_conventional_tone", () => {
    assert.deepEqual(formatBadge("pdf"), { label: "PDF", tone: "danger" });
    assert.deepEqual(formatBadge("docx"), { label: "DOCX", tone: "info" });
    assert.deepEqual(formatBadge("xlsx"), { label: "XLSX", tone: "success" });
    assert.deepEqual(formatBadge("pptx"), { label: "PPTX", tone: "warning" });
  });

  test("unknown_extensions_are_neutral", () => {
    assert.deepEqual(formatBadge("html"), { label: "HTML", tone: "neutral" });
    assert.deepEqual(formatBadge("rs"), { label: "RS", tone: "neutral" });
  });

  test("extension_is_normalised_before_lookup", () => {
    assert.deepEqual(formatBadge(".PDF"), { label: "PDF", tone: "danger" });
    assert.deepEqual(formatBadge(" Xlsx "), { label: "XLSX", tone: "success" });
  });

  test("empty_extension_renders_no_badge", () => {
    assert.equal(formatBadge(""), null);
    assert.equal(formatBadge("  "), null);
  });
});
