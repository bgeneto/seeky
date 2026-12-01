// SPEC-0013 §5.1, R6, R22, R43, ADR-0018: the first-run default set.
//
// The plan is parsed from the shell's path-free document, the surface states
// what is missing, its size, and its licence, a complete set offers no download,
// and every typed engine failure localizes in both catalogs.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, test } from "node:test";

import {
  FIRST_RUN_IDLE,
  assetUnavailableKey,
  firstRunErrorKey,
  firstRunPlan,
  firstRunView,
  provisionFailedKey,
} from "../../src/provisioning/first-run.ts";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
function catalog(name: string): Record<string, unknown> {
  return JSON.parse(
    readFileSync(
      join(desktop, "src", "i18n", "locales", `${name}.json`),
      "utf8",
    ),
  ) as Record<string, unknown>;
}

/** The shell's `plan_first_run` reply for a fresh install. */
function reply(): Record<string, unknown> {
  return {
    available: true,
    plan: {
      manifest_id: "stable-2026.12.01",
      download_count: 2,
      download_bytes: 187_680_939,
      rows: [
        {
          id: "runtime/onnxruntime/1.32.0-windows-x64",
          class: "runtime",
          version: "1.32.0",
          spdx: "MIT",
          bytes: 23_012_181,
          installed: false,
        },
        {
          id: "embed/bekko-a8m/c721113d",
          class: "embedding-model",
          version: "c721113d",
          spdx: "MIT",
          bytes: 164_668_758,
          installed: false,
        },
      ],
      skipped: [],
    },
  };
}

describe("first-run default set (SPEC-0013-R6, R43)", () => {
  test("the_plan_states_what_is_missing_its_size_and_its_licence", () => {
    const plan = firstRunPlan(reply());
    assert.notEqual(plan, null);
    assert.equal(plan?.manifestId, "stable-2026.12.01");
    assert.equal(plan?.rows.length, 2);
    assert.equal(plan?.downloadCount, 2);
    assert.equal(plan?.downloadBytes, 187_680_939);
    assert.equal(plan?.complete, false);
    const [runtime, model] = plan?.rows ?? [];
    assert.equal(runtime.classKey, "provisioning.firstRun.class.runtime");
    assert.equal(model.classKey, "provisioning.firstRun.class.embeddingModel");
    assert.equal(runtime.spdx, "MIT");
    assert.equal(runtime.bytes, 23_012_181);
    assert.equal(runtime.installed, false);
  });

  test("a_bare_plan_document_is_accepted", () => {
    const payload = reply();
    const plan = firstRunPlan(payload.plan);
    assert.equal(plan?.rows.length, 2);
  });

  test("an_unknown_or_empty_payload_is_not_a_plan", () => {
    for (const value of [
      null,
      undefined,
      "offline",
      {},
      { plan: {} },
      { plan: { rows: [] } },
      { plan: { rows: [{ class: "runtime" }] } },
    ]) {
      assert.equal(firstRunPlan(value), null, JSON.stringify(value));
    }
  });

  test("a_complete_set_offers_no_download", () => {
    const payload = reply();
    const plan = payload.plan as Record<string, unknown>;
    plan.download_count = 0;
    plan.download_bytes = 0;
    plan.rows = (plan.rows as Record<string, unknown>[]).map((row) => ({
      ...row,
      installed: true,
    }));
    const view = firstRunView({
      ...FIRST_RUN_IDLE,
      plan: firstRunPlan(payload),
    });
    assert.notEqual(view, null);
    assert.equal(view?.plan?.complete, true);
    assert.equal(view?.disabled, true);
    assert.equal(view?.actionKey, "provisioning.firstRun.actionComplete");
  });

  test("the_action_downloads_the_missing_set_and_disables_while_busy", () => {
    const plan = firstRunPlan(reply());
    const view = firstRunView({ ...FIRST_RUN_IDLE, plan });
    assert.equal(view?.actionKey, "provisioning.firstRun.action");
    assert.equal(view?.disabled, false);
    const busy = firstRunView({ ...FIRST_RUN_IDLE, plan, busy: true });
    assert.equal(busy?.disabled, true);
    // Nothing planned means no panel at all: the build cannot plan.
    assert.equal(firstRunView(null), null);
    assert.equal(firstRunView(FIRST_RUN_IDLE), null);
  });

  test("skipped_assets_are_reported_by_their_token", () => {
    const payload = reply();
    const plan = payload.plan as Record<string, unknown>;
    plan.skipped = [
      { id: "ep/webgpu/0.6.0-linux-x64", reason: "platform_mismatch" },
      { id: "runtime/x", reason: "hardware_mismatch" },
      { id: "runtime/y", reason: "not_a_reason" },
    ];
    assert.deepEqual(firstRunPlan(payload)?.skipped, [
      "platform_mismatch",
      "hardware_mismatch",
    ]);
  });
});

describe("typed resolution failures localize (SPEC-0013-R22, R16)", () => {
  test("asset_unavailable_names_the_asset_and_never_a_path", () => {
    // The engine's Display: "asset unavailable: <token>" (no path).
    assert.equal(
      assetUnavailableKey("asset unavailable: runtime"),
      "provisioning.assetUnavailable.runtime",
    );
    assert.equal(
      assetUnavailableKey("engine error: asset unavailable: model"),
      "provisioning.assetUnavailable.model",
    );
    assert.equal(
      assetUnavailableKey("asset unavailable: pdfium"),
      "provisioning.assetUnavailable.pdfium",
    );
    assert.equal(
      assetUnavailableKey("asset unavailable: something_else"),
      "provisioning.assetUnavailable.generic",
    );
    assert.equal(assetUnavailableKey("network root refused"), null);
    assert.equal(firstRunErrorKey("unexpected"), "provisioning.error.unknown");
  });

  test("a_provision_failure_reuses_the_per_kind_keys", () => {
    assert.equal(
      provisionFailedKey("provision failed: license_refused"),
      "provisioning.error.licenseRefused",
    );
    assert.equal(
      firstRunErrorKey("provision failed: insufficient_space"),
      "provisioning.error.insufficientSpace",
    );
    assert.equal(
      firstRunErrorKey("provision failed: offline"),
      "provisioning.error.offline",
    );
    assert.equal(provisionFailedKey("not a provision failure"), null);
  });

  test("every_key_the_surface_uses_exists_in_en_and_pt", () => {
    // SPEC-0014-R1/R9: no hardcoded text, and the two catalogs stay in parity.
    const en = catalog("en");
    const pt = catalog("pt");
    const keys = [
      "provisioning.firstRun.title",
      "provisioning.firstRun.description",
      "provisioning.firstRun.total",
      "provisioning.firstRun.complete",
      "provisioning.firstRun.action",
      "provisioning.firstRun.actionComplete",
      "provisioning.firstRun.actionInstalled",
      "provisioning.firstRun.applying",
      "provisioning.firstRun.note",
      "provisioning.firstRun.licence",
      "provisioning.firstRun.installed",
      "provisioning.firstRun.missing",
      "provisioning.firstRun.class.runtime",
      "provisioning.firstRun.class.embeddingModel",
      "provisioning.firstRun.class.rerankerModel",
      "provisioning.firstRun.class.ocrPack",
      "provisioning.firstRun.class.visualPack",
      "provisioning.firstRun.class.executionProvider",
      "provisioning.firstRun.class.other",
      "provisioning.assetUnavailable.runtime",
      "provisioning.assetUnavailable.model",
      "provisioning.assetUnavailable.pdfium",
      "provisioning.assetUnavailable.generic",
    ];
    for (const key of keys) {
      assert.equal(typeof en[key], "string", `en: ${key}`);
      assert.equal(typeof pt[key], "string", `pt: ${key}`);
      assert.notEqual(String(en[key]).trim(), "", `en: ${key}`);
      assert.notEqual(String(pt[key]).trim(), "", `pt: ${key}`);
    }
    // The total carries both placeholders in both catalogs.
    for (const locale of [en, pt]) {
      assert.match(String(locale["provisioning.firstRun.total"]), /\{count\}/);
      assert.match(String(locale["provisioning.firstRun.total"]), /\{size\}/);
    }
  });
});
