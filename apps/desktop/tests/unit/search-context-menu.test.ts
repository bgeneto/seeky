import assert from "node:assert/strict";
import { describe, test } from "node:test";
import {
  buildResultMenuEntries,
  clampMenuPosition,
  copyTextForAction,
  isNativeContextMenuTarget,
  nextMenuIndex,
  shouldAllowNativeContextMenu,
} from "../../src/search/contextMenu.ts";
import type { SearchHit } from "../../src/api/types.ts";

function sampleHit(overrides: Partial<SearchHit> = {}): SearchHit {
  return {
    doc_id: "doc-1",
    path: "\\\\?\\C:\\Users\\demo\\docs\\invoice-2026.pdf",
    title: "invoice-2026",
    ext: "pdf",
    snippet: "  Total due: 120.00  ",
    score: 0.9,
    match_kinds: ["lexical"],
    ...overrides,
  };
}

describe("search result context menu model", () => {
  test("builds_all_menu_items_when_snippet_is_present", () => {
    const entries = buildResultMenuEntries({ hit: sampleHit() });
    assert.deepEqual(entries, [
      { kind: "item", action: "open" },
      { kind: "item", action: "reveal" },
      { kind: "separator" },
      { kind: "item", action: "copyFile" },
      { kind: "item", action: "copyPath" },
      { kind: "item", action: "copyFileName" },
      { kind: "item", action: "copySnippet" },
    ]);
  });

  test("omits_copy_snippet_when_snippet_is_blank", () => {
    const entries = buildResultMenuEntries({
      hit: sampleHit({ snippet: "   \n\t  " }),
    });
    assert.deepEqual(entries, [
      { kind: "item", action: "open" },
      { kind: "item", action: "reveal" },
      { kind: "separator" },
      { kind: "item", action: "copyFile" },
      { kind: "item", action: "copyPath" },
      { kind: "item", action: "copyFileName" },
    ]);
  });

  test("clamps_menu_position_within_viewport", () => {
    const viewport = { width: 800, height: 600 };
    const menu = { width: 200, height: 240 };

    // Fits naturally.
    assert.deepEqual(clampMenuPosition({ x: 120, y: 150 }, menu, viewport, 8), {
      x: 120,
      y: 150,
    });
    // Overflows right and bottom edges.
    assert.deepEqual(clampMenuPosition({ x: 760, y: 550 }, menu, viewport, 8), {
      x: 592,
      y: 352,
    });
    // Negative / near-zero coordinates clamp to margin.
    assert.deepEqual(clampMenuPosition({ x: -10, y: 2 }, menu, viewport, 8), {
      x: 8,
      y: 8,
    });
  });

  test("moves_active_index_across_enabled_items_with_wrap", () => {
    assert.equal(nextMenuIndex(-1, 6, "ArrowDown"), 0);
    assert.equal(nextMenuIndex(-1, 6, "ArrowUp"), 5);
    assert.equal(nextMenuIndex(0, 6, "ArrowDown"), 1);
    assert.equal(nextMenuIndex(5, 6, "ArrowDown"), 0);
    assert.equal(nextMenuIndex(0, 6, "ArrowUp"), 5);
    assert.equal(nextMenuIndex(3, 6, "Home"), 0);
    assert.equal(nextMenuIndex(3, 6, "End"), 5);
    assert.equal(nextMenuIndex(0, 0, "ArrowDown"), -1);
  });

  test("allows_native_context_menu_on_inputs_and_text_selections_only", () => {
    assert.equal(
      shouldAllowNativeContextMenu({
        tagName: "INPUT",
        isContentEditable: false,
        hasTextSelection: false,
      }),
      true,
    );
    assert.equal(
      shouldAllowNativeContextMenu({
        tagName: "textarea",
        isContentEditable: false,
        hasTextSelection: false,
      }),
      true,
    );
    assert.equal(
      shouldAllowNativeContextMenu({
        tagName: "DIV",
        isContentEditable: true,
        hasTextSelection: false,
      }),
      true,
    );
    assert.equal(
      shouldAllowNativeContextMenu({
        tagName: "P",
        isContentEditable: false,
        hasTextSelection: true,
      }),
      true,
    );
    assert.equal(
      shouldAllowNativeContextMenu({
        tagName: "DIV",
        isContentEditable: false,
        hasTextSelection: false,
      }),
      false,
    );
    assert.equal(
      isNativeContextMenuTarget(
        { tagName: "DIV" } as unknown as EventTarget,
        "  ",
      ),
      false,
    );
    assert.equal(
      isNativeContextMenuTarget(
        { tagName: "SPAN" } as unknown as EventTarget,
        "selected text",
      ),
      true,
    );
  });

  test("formats_text_copy_payloads_with_cleaned_paths", () => {
    const hit = sampleHit();
    assert.equal(
      copyTextForAction("copyPath", hit),
      "C:\\Users\\demo\\docs\\invoice-2026.pdf",
    );
    assert.equal(copyTextForAction("copyFileName", hit), "invoice-2026.pdf");
    assert.equal(copyTextForAction("copySnippet", hit), "Total due: 120.00");
  });
});
