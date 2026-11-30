// SPEC-0014-R21: the session slot discards a stale session, a duplicate or
// out-of-order sequence, and anything after the terminal outcome.
import assert from "node:assert/strict";
import { describe, test } from "node:test";

import { acceptUpdate, newSlot } from "../../src/search/session.ts";
import { makeUpdate } from "./search-fixtures.ts";

describe("session slot (SPEC-0014 R21)", () => {
  test("update_from_a_previous_session_is_discarded", () => {
    const slot = newSlot(7);
    const stale = acceptUpdate(
      slot,
      makeUpdate({ session_id: 6, sequence: 9 }),
    );
    assert.equal(stale.applied, false);
    assert.equal(stale.slot, slot);
    assert.equal(stale.slot.last_sequence, null);

    const current = acceptUpdate(
      slot,
      makeUpdate({ session_id: 7, sequence: 3 }),
    );
    assert.equal(current.applied, true);
    assert.equal(current.slot.last_sequence, 3);
  });

  test("non_increasing_sequence_is_discarded", () => {
    const slot = { id: 7, last_sequence: 3, terminal: false };
    assert.equal(
      acceptUpdate(slot, makeUpdate({ session_id: 7, sequence: 3 })).applied,
      false,
    );
    assert.equal(
      acceptUpdate(slot, makeUpdate({ session_id: 7, sequence: 2 })).applied,
      false,
    );
    const next = acceptUpdate(slot, makeUpdate({ session_id: 7, sequence: 4 }));
    assert.equal(next.applied, true);
    assert.equal(next.slot.last_sequence, 4);
  });

  test("update_after_a_terminal_outcome_is_discarded", () => {
    const applied = acceptUpdate(
      newSlot(7),
      makeUpdate({ session_id: 7, sequence: 0, is_final: true }),
    );
    assert.equal(applied.applied, true);
    assert.equal(applied.slot.terminal, true);
    const after = acceptUpdate(
      applied.slot,
      makeUpdate({ session_id: 7, sequence: 1 }),
    );
    assert.equal(after.applied, false);
    assert.equal(after.slot.last_sequence, 0);
  });

  test("only_is_final_sets_the_terminal_flag", () => {
    const applied = acceptUpdate(
      newSlot(7),
      makeUpdate({ session_id: 7, sequence: 0, is_final: false }),
    );
    assert.equal(applied.slot.terminal, false);
    const final = acceptUpdate(
      applied.slot,
      makeUpdate({ session_id: 7, sequence: 1, is_final: true }),
    );
    assert.equal(final.slot.terminal, true);
  });
});
