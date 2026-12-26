// SPEC-0014 R19 and R24: one emission becomes one full ordered list, and a
// stage is labelled from the update's own value.
import assert from "node:assert/strict";
import { describe, test } from "node:test";

import {
  applyUpdate,
  matchTags,
  rowKeys,
  stageKey,
  stageName,
} from "../../src/search/emissions.ts";
import { makeHit, makeUpdate } from "./search-fixtures.ts";

describe("emissions (SPEC-0014 R19, R24)", () => {
  test("update_replaces_the_full_list", () => {
    const first = applyUpdate(
      null,
      makeUpdate({
        hits: [makeHit("a", 1), makeHit("b", 2)],
        sequence: 0,
        took_ms: 7,
      }),
    );
    assert.equal(first.rows.length, 2);
    assert.equal(first.sequence, 0);
    assert.equal(first.took_ms, 7);
    assert.equal(first.is_final, false);

    const second = applyUpdate(
      first,
      makeUpdate({
        stage: "hybrid",
        hits: [makeHit("b", 2)],
        sequence: 1,
        took_ms: 9,
      }),
    );
    // The list is the emission's complete list, never a merge with the last.
    assert.deepEqual(
      second.rows.map((row) => row.key),
      ["b"],
    );
    assert.equal(second.stage, "hybrid");
    assert.equal(second.sequence, 1);
    assert.equal(second.took_ms, 9);
    // `previous` is not mutated.
    assert.equal(first.rows.length, 2);
  });

  test("final_empty_update_replaces_the_list_with_nothing", () => {
    const view = applyUpdate(
      applyUpdate(null, makeUpdate({ hits: [makeHit("a", 1)] })),
      makeUpdate({ stage: "refined", is_final: true, hits: [] }),
    );
    assert.deepEqual(view.rows, []);
    assert.equal(view.is_final, true);
  });

  test("a_row_is_keyed_by_its_document", () => {
    assert.deepEqual(rowKeys([{ doc_id: "doc-a", chunk_id: 7 }]), ["doc-a"]);
    const view = applyUpdate(
      null,
      makeUpdate({ hits: [makeHit("doc-a", 7), makeHit("doc-b", 7)] }),
    );
    assert.deepEqual(
      view.rows.map((row) => row.key),
      ["doc-a", "doc-b"],
    );
    // A better passage of the document keeps the row's identity.
    const again = applyUpdate(
      view,
      makeUpdate({ hits: [makeHit("doc-a", 9)] }),
    );
    assert.equal(again.rows[0].key, "doc-a");
  });

  test("a_second_hit_of_a_document_is_a_row_of_its_own", () => {
    const keys = rowKeys([
      { doc_id: "doc-a", chunk_id: 7 },
      { doc_id: "doc-a", chunk_id: 8 },
      { doc_id: "doc-b", chunk_id: 7 },
      { doc_id: "doc-a", chunk_id: 9 },
    ]);
    assert.equal(keys[0], "doc-a");
    assert.equal(keys[2], "doc-b");
    assert.equal(new Set(keys).size, 4, "every row has its own key");
  });

  test("list_is_never_sorted_by_score", () => {
    // Scores deliberately not monotonic: the engine's order is the list.
    const hits = [
      makeHit("low", 1, 0.2),
      makeHit("high", 2, 0.9),
      makeHit("middle", 3, 0.5),
    ];
    const view = applyUpdate(null, makeUpdate({ hits }));
    assert.deepEqual(
      view.rows.map((row) => row.key),
      ["low", "high", "middle"],
    );
    assert.deepEqual(
      view.rows.map((row) => row.hit.score),
      [0.2, 0.9, 0.5],
    );
  });

  test("stage_label_follows_the_emission", () => {
    const cases = [
      ["instant", "search.stage.instant"],
      ["hybrid", "search.stage.hybrid"],
      ["refined", "search.stage.refined"],
      ["reranked", "search.stage.reranked"],
    ] as const;
    for (const [wire, key] of cases) {
      assert.equal(stageName(wire), wire);
      assert.equal(stageKey(stageName(wire)), key);
      assert.equal(applyUpdate(null, makeUpdate({ stage: wire })).stage, wire);
    }
    // An engine build without a reranker simply never sends `reranked`; the
    // refined emission is final and nothing is assumed (ADR-0027).
    const refinedFinal = applyUpdate(
      null,
      makeUpdate({ stage: "refined", is_final: true }),
    );
    assert.equal(refinedFinal.stage, "refined");
    assert.equal(refinedFinal.is_final, true);
  });

  test("unknown_stage_uses_a_localized_generic", () => {
    const view = applyUpdate(null, makeUpdate({ stage: "quantum" }));
    assert.equal(view.stage, "unknown");
    assert.equal(stageKey(view.stage), "search.stage.unknown");
    assert.equal(JSON.stringify(view).includes("quantum"), false);
  });

  test("apply_update_is_total_on_a_malformed_payload", () => {
    const broken = { ...makeUpdate(), response: undefined } as never;
    const view = applyUpdate(null, broken);
    assert.deepEqual(view.rows, []);
    assert.equal(view.is_final, false);
  });

  test("match_tags_have_a_distinct_tone_per_kind", () => {
    const hit = makeHit("a", 1, 1, {
      matched: ["bm25", "semantic", "filename", "toString", "quantum"],
    });
    const tags = matchTags(hit);
    // Engine order is kept; unknown and prototype names are dropped.
    assert.deepEqual(
      tags.map((tag) => tag.key),
      ["search.tag.bm25", "search.tag.semantic", "search.tag.filename"],
    );
    assert.equal(new Set(tags.map((tag) => tag.tone)).size, 3);
  });
});
