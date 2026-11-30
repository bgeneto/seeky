// SPEC-0014-R28 and R20: the keyboard model and the anchor reconcile rule.
// Pure: rows are plain `ResultRow` values, no DOM and no key events.
import assert from "node:assert/strict";
import { describe, test } from "node:test";

import type { ResultRow } from "../../src/search/emissions.ts";
import {
  DEFAULT_PAGE_SIZE,
  moveSelection,
  reconcileSelection,
  selectedRow,
} from "../../src/search/selection.ts";
import { makeHit } from "./search-fixtures.ts";

function row(docId: string, chunkId = 1): ResultRow {
  return {
    key: `${docId}:${chunkId}`,
    hit: makeHit(docId, chunkId),
    snippet: null,
  };
}

const ROWS = [row("a"), row("b"), row("c"), row("d")];
const state = (selected: string | null, pageSize = 2) => ({
  selected,
  page_size: pageSize,
});

describe("keyboard selection (SPEC-0014 R28)", () => {
  test("arrow_keys_move_selection_and_stop_at_the_ends", () => {
    assert.equal(moveSelection(state(null), ROWS, "down").selected, "a:1");
    assert.equal(moveSelection(state("b:1"), ROWS, "down").selected, "c:1");
    assert.equal(moveSelection(state("d:1"), ROWS, "down").selected, "d:1");
    assert.equal(moveSelection(state(null), ROWS, "up").selected, "d:1");
    assert.equal(moveSelection(state("a:1"), ROWS, "up").selected, "a:1");
    assert.equal(moveSelection(state("c:1"), ROWS, "up").selected, "b:1");
    // An empty list clears the selection instead of keeping a ghost key.
    assert.equal(moveSelection(state("a:1"), [], "down").selected, null);
  });

  test("home_and_end_select_the_first_and_last_hit", () => {
    assert.equal(moveSelection(state("c:1"), ROWS, "home").selected, "a:1");
    assert.equal(moveSelection(state("c:1"), ROWS, "end").selected, "d:1");
    assert.equal(moveSelection(state(null), ROWS, "home").selected, "a:1");
    assert.equal(moveSelection(state(null), ROWS, "end").selected, "d:1");
  });

  test("page_up_and_page_down_move_by_the_visible_page", () => {
    assert.equal(DEFAULT_PAGE_SIZE > 0, true);
    assert.equal(
      moveSelection(state("a:1", 2), ROWS, "pageDown").selected,
      "c:1",
    );
    assert.equal(
      moveSelection(state("c:1", 2), ROWS, "pageDown").selected,
      "d:1",
    );
    assert.equal(
      moveSelection(state("d:1", 2), ROWS, "pageUp").selected,
      "b:1",
    );
    assert.equal(
      moveSelection(state("a:1", 2), ROWS, "pageUp").selected,
      "a:1",
    );
    // A zero or invalid page size never moves by zero: it uses the default.
    assert.equal(
      moveSelection(state("a:1", 0), ROWS, "pageDown").selected,
      "d:1",
    );
    assert.equal(
      moveSelection(state("a:1", Number.NaN), ROWS, "pageDown").selected,
      "d:1",
    );
  });

  test("focus_moves_to_a_neighbor_when_the_selected_hit_disappears", () => {
    const current = state("c:1");
    const without = [row("a"), row("b"), row("d")];
    assert.equal(reconcileSelection(current, without, ROWS).selected, "d:1");
    // The first row's disappearance selects the next one, not itself.
    assert.equal(
      reconcileSelection(state("a:1"), [row("b"), row("c")], ROWS).selected,
      "b:1",
    );
    // An empty list has no neighbour to focus.
    assert.equal(reconcileSelection(current, [], ROWS).selected, null);
  });

  test("removed_hit_moves_anchor_to_a_neighbour", () => {
    // Removing the selected middle row picks the hit that took its position.
    const gone = [row("a"), row("c"), row("d")];
    assert.equal(reconcileSelection(state("b:1"), gone, ROWS).selected, "c:1");
    // A selection that was never in the previous list has no anchor.
    assert.equal(reconcileSelection(state("zz:1"), gone, ROWS).selected, null);
    // An empty list is cleared, never "index zero".
    assert.equal(reconcileSelection(state("b:1"), [], ROWS).selected, null);
  });

  test("a_surviving_selection_is_not_moved_by_a_reorder", () => {
    const reordered = [row("x"), row("c"), row("a"), row("b")];
    assert.equal(
      reconcileSelection(state("c:1"), reordered, ROWS).selected,
      "c:1",
    );
    assert.equal(selectedRow(state("c:1"), reordered)?.key, "c:1");
    assert.equal(selectedRow(state("c:1"), [row("a")]), null);
  });
});
