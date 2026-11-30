// SPEC-0014-R27: the typed session channel accepts the SPEC-0002 v2.1
// `SessionMessage` union (D-0132), normalizes a failure to its five categories,
// and discards a shape this build does not know without throwing.
import assert from "node:assert/strict";
import { describe, test } from "node:test";

import { parseSessionMessage } from "../../src/api/desktop.ts";
import {
  SESSION_FAILURE_CAUSES,
  isSessionFailure,
} from "../../src/api/types.ts";
import { makeUpdate } from "./search-fixtures.ts";

describe("session message parsing (SPEC-0014 R27, SPEC-0002 v2.1)", () => {
  test("a_terminal_failure_carries_session_id_and_cause", () => {
    const message = parseSessionMessage({ session_id: 7, cause: "store" });
    assert.ok(message !== null);
    assert.equal(isSessionFailure(message), true);
    assert.deepEqual(message, { session_id: 7, cause: "store" });
  });

  test("the_five_causes_round_trip", () => {
    assert.deepEqual(SESSION_FAILURE_CAUSES, [
      "store",
      "generation_unavailable",
      "shutdown_timeout",
      "ranking",
      "internal",
    ]);
    for (const cause of SESSION_FAILURE_CAUSES) {
      assert.deepEqual(parseSessionMessage({ session_id: 3, cause }), {
        session_id: 3,
        cause,
      });
    }
  });

  test("an_unknown_cause_uses_the_internal_category_not_the_raw_text", () => {
    // A newer engine's cause is an unknown shape to this build: it must never
    // reach the UI as text (SPEC-0014-R27, §4.8.2's unknown-variant rule).
    const message = parseSessionMessage({
      session_id: 3,
      cause: "database at C:\\docs\\private.pdf",
    });
    assert.deepEqual(message, { session_id: 3, cause: "internal" });
  });

  test("an_unknown_shape_is_discarded_without_throwing", () => {
    for (const value of [
      null,
      undefined,
      42,
      "session",
      [],
      {},
      { session_id: 1, kind: "progress" },
      { cause: "store" },
      { session_id: -1, cause: "store" },
      { session_id: 1, cause: 7 },
    ]) {
      assert.equal(parseSessionMessage(value), null, JSON.stringify(value));
    }
  });

  test("an_update_passes_through_unchanged", () => {
    const update = makeUpdate({ session_id: 2, sequence: 4, hits: [] });
    assert.equal(parseSessionMessage(update), update);
  });
});
