// SPEC-0014-R35 and SPEC-0007-R44: the lane's time-remaining estimate comes
// from the engine and is only worded here. The UI never derives one, rounds
// it down, or shows one the engine did not report.
import assert from "node:assert/strict";
import { describe, test } from "node:test";

import { etaParts, etaText } from "../../src/indexing/eta.ts";
import { governorView } from "../../src/indexing/status.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import { createI18n, type Catalog } from "../../src/i18n/messages.ts";
import type { LaneStatus } from "../../src/api/types.ts";
import { sampleIndexStatus } from "./folders-fixtures.ts";

const catalogs = { en: en as Catalog, pt: pt as Catalog };
const i18n = (locale: "en" | "pt") => createI18n({ locale, catalogs });

function lane(overrides: Partial<LaneStatus>): LaneStatus {
  return {
    lane: "fast",
    pending: 100,
    in_flight: 1,
    failed: 0,
    throughput_per_s: 10,
    eta_s: null,
    paused: null,
    ...overrides,
  };
}

describe("lane time remaining (SPEC-0014-R35)", () => {
  test("lane_eta_is_shown_only_when_the_engine_reports_it", () => {
    // SPEC-0014-R35: the view carries the engine's `eta_s` verbatim, and a
    // missing, zero, negative, or non-finite value is no estimate at all.
    const view = governorView(
      sampleIndexStatus({
        lanes: [
          lane({ eta_s: 95 }),
          lane({ lane: "semantic", eta_s: null }),
          lane({ lane: "visual", eta_s: 0 }),
        ],
      }),
    );
    assert.equal(view.lanes[0].etaSeconds, 95);
    assert.equal(view.lanes[1].etaSeconds, null);
    assert.equal(view.lanes[2].etaSeconds, null);
    for (const bad of [-5, Number.NaN, Number.POSITIVE_INFINITY]) {
      const odd = governorView(
        sampleIndexStatus({ lanes: [lane({ eta_s: bad })] }),
      );
      assert.equal(odd.lanes[0].etaSeconds, null, `eta_s ${bad}`);
    }
    // A shell that predates the field reports none rather than crashing.
    const legacy = { ...lane({}) } as Partial<LaneStatus>;
    delete legacy.eta_s;
    const old = governorView(
      sampleIndexStatus({ lanes: [legacy as LaneStatus] }),
    );
    assert.equal(old.lanes[0].etaSeconds, null);
  });

  test("lane_eta_is_never_computed_by_the_ui", () => {
    // SPEC-0014-R35: 100 pending at 10/s looks like 10 s, but the engine said
    // it has no steady rate, so the UI says nothing.
    const view = governorView(
      sampleIndexStatus({
        lanes: [lane({ pending: 100, throughput_per_s: 10, eta_s: null })],
      }),
    );
    assert.equal(view.lanes[0].etaSeconds, null);
    assert.equal(etaText(i18n("en"), view.lanes[0].etaSeconds), null);
  });

  test("lane_eta_rounds_up_and_never_counts_seconds", () => {
    // SPEC-0014-R35: coarse and rounded up, so the text is never earlier than
    // the engine's figure.
    assert.equal(etaParts(null), null);
    assert.equal(etaParts(0), null);
    assert.deepEqual(etaParts(1), { kind: "soon" });
    assert.deepEqual(etaParts(59), { kind: "soon" });
    assert.deepEqual(etaParts(60), {
      kind: "duration",
      unit: "minute",
      value: 1,
    });
    assert.deepEqual(etaParts(61), {
      kind: "duration",
      unit: "minute",
      value: 2,
    });
    assert.deepEqual(etaParts(5340), {
      kind: "duration",
      unit: "minute",
      value: 89,
    });
    // 89 min 1 s rounds up to 90 min, shown as 1.5 hours.
    assert.deepEqual(etaParts(5341), {
      kind: "duration",
      unit: "hour",
      value: 1.5,
    });
    assert.deepEqual(etaParts(86_400), {
      kind: "duration",
      unit: "hour",
      value: 24,
    });
    for (let seconds = 60; seconds <= 86_400; seconds += 37) {
      const parts = etaParts(seconds);
      assert.ok(parts !== null && parts.kind === "duration");
      const shown =
        parts.unit === "minute" ? parts.value * 60 : parts.value * 3600;
      assert.ok(shown >= seconds, `${seconds} s was shown as ${shown} s`);
    }
  });

  test("lane_eta_text_states_the_current_speed_in_both_locales", () => {
    // SPEC-0014-R35: the sentence says the figure holds at this speed, so it
    // is not read as a promise.
    assert.equal(etaText(i18n("en"), 61), "about 2 minutes left at this speed");
    assert.equal(
      etaText(i18n("pt"), 61),
      "faltam cerca de 2 minutos neste ritmo",
    );
    assert.equal(
      etaText(i18n("en"), 30),
      "less than a minute left at this speed",
    );
    assert.equal(
      etaText(i18n("pt"), 30),
      "falta menos de um minuto neste ritmo",
    );
    assert.equal(
      etaText(i18n("en"), 5341),
      "about 1.5 hours left at this speed",
    );
    assert.match(etaText(i18n("pt"), 5341) ?? "", /^faltam cerca de 1,5 hora/);
    assert.match(etaText(i18n("pt"), 5341) ?? "", /neste ritmo$/);
  });
});
