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

function row(docId: string, chunkId = 1, key = docId): ResultRow {
  return {
    key,
    hit: makeHit(docId, chunkId),
    snippet: null,
  };
}

const ROWS = [row("a"), row("b"), row("c"), row("d")];
const state = (
  selected: string | null,
  pageSize = 2,
  place: number | null = null,
) => ({
  selected,
  page_size: pageSize,
  place,
});

describe("keyboard selection (SPEC-0014 R28)", () => {
  test("arrow_keys_move_selection_and_stop_at_the_ends", () => {
    assert.equal(moveSelection(state(null), ROWS, "down").selected, "a");
    assert.equal(moveSelection(state("b"), ROWS, "down").selected, "c");
    assert.equal(moveSelection(state("d"), ROWS, "down").selected, "d");
    assert.equal(moveSelection(state(null), ROWS, "up").selected, "d");
    assert.equal(moveSelection(state("a"), ROWS, "up").selected, "a");
    assert.equal(moveSelection(state("c"), ROWS, "up").selected, "b");
    // An empty list clears the selection instead of keeping a ghost key.
    assert.equal(moveSelection(state("a"), [], "down").selected, null);
  });

  test("home_and_end_select_the_first_and_last_hit", () => {
    assert.equal(moveSelection(state("c"), ROWS, "home").selected, "a");
    assert.equal(moveSelection(state("c"), ROWS, "end").selected, "d");
    assert.equal(moveSelection(state(null), ROWS, "home").selected, "a");
    assert.equal(moveSelection(state(null), ROWS, "end").selected, "d");
  });

  test("page_up_and_page_down_move_by_the_visible_page", () => {
    assert.equal(DEFAULT_PAGE_SIZE > 0, true);
    assert.equal(moveSelection(state("a", 2), ROWS, "pageDown").selected, "c");
    assert.equal(moveSelection(state("c", 2), ROWS, "pageDown").selected, "d");
    assert.equal(moveSelection(state("d", 2), ROWS, "pageUp").selected, "b");
    assert.equal(moveSelection(state("a", 2), ROWS, "pageUp").selected, "a");
    // A zero or invalid page size never moves by zero: it uses the default.
    assert.equal(moveSelection(state("a", 0), ROWS, "pageDown").selected, "d");
    assert.equal(
      moveSelection(state("a", Number.NaN), ROWS, "pageDown").selected,
      "d",
    );
  });

  test("the_next_arrow_key_starts_from_the_place_of_a_lost_row", () => {
    // `c` was third and is gone: `d` now stands at its place, `b` above it.
    const without = [row("a"), row("b"), row("d"), row("e")];
    const lost = reconcileSelection(state("c", 2, 2), without, false);
    assert.equal(lost.selected, null);
    assert.equal(moveSelection(lost, without, "down").selected, "d");
    assert.equal(moveSelection(lost, without, "up").selected, "b");
    assert.equal(moveSelection(lost, without, "pageDown").selected, "e");
    assert.equal(moveSelection(lost, without, "pageUp").selected, "a");
    assert.equal(moveSelection(lost, without, "home").selected, "a");
    assert.equal(moveSelection(lost, without, "end").selected, "e");
    // A list that became shorter than the place.
    const short = [row("a")];
    assert.equal(moveSelection(lost, short, "down").selected, "a");
    assert.equal(moveSelection(lost, short, "up").selected, "a");
    // The same while the list can still change and no row is marked.
    const hidden = state("c", 2, 2);
    assert.equal(moveSelection(hidden, without, "down").selected, "d");
    // The first row was lost: nothing is above its place.
    assert.equal(moveSelection(state(null, 2, 0), short, "up").selected, "a");
  });

  test("removed_hit_leaves_no_row_selected_and_keeps_its_place", () => {
    const gone = [row("a"), row("c"), row("d")];
    assert.deepEqual(
      reconcileSelection(state("b", 2, 1), gone, false),
      state(null, 2, 1),
    );
    assert.deepEqual(
      reconcileSelection(state("b", 2, 1), [], false),
      state(null, 2, 1),
    );
    // A list that can still change keeps the selection; it marks no row.
    const open = reconcileSelection(state("b", 2, 1), gone, true);
    assert.equal(open.selected, "b");
    assert.equal(selectedRow(open, gone), null);
  });

  test("a_second_hit_follows_its_passage_else_its_document", () => {
    const two = [row("a"), row("a", 2, "a\u00002")];
    assert.equal(
      reconcileSelection(state("a\u00002"), two, false).selected,
      "a\u00002",
    );
    assert.equal(
      reconcileSelection(state("a\u00002"), [row("a")], false).selected,
      "a",
    );
  });

  test("a_surviving_selection_is_not_moved_by_a_reorder", () => {
    const reordered = [row("x"), row("c"), row("a"), row("b")];
    assert.equal(
      reconcileSelection(state("c"), reordered, false).selected,
      "c",
    );
    assert.equal(selectedRow(state("c"), reordered)?.key, "c");
    assert.equal(selectedRow(state("c"), [row("a")]), null);
  });
});
