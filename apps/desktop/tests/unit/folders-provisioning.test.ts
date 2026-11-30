// SPEC-0014-R34: per-asset progress from received/total, resumed offsets,
// verified/installed transitions, and a localized failure reason.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, test } from "node:test";

import {
  provisionFailureKey,
  provisionView,
} from "../../src/provisioning/status.ts";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
function catalog(name: string): Record<string, unknown> {
  return JSON.parse(
    readFileSync(
      join(desktop, "src", "i18n", "locales", `${name}.json`),
      "utf8",
    ),
  ) as Record<string, unknown>;
}

describe("provisioning progress (SPEC-0014-R34)", () => {
  test("download_progress_uses_received_and_total", () => {
    // SPEC-0014-R34: bytes are the engine's received/total, and the verified
    // and installed transitions are shown without inventing a percentage.
    const view = provisionView([
      { asset_download_started: { id: "embed/example/2026.12", bytes: 1000 } },
      {
        asset_download_progress: {
          id: "embed/example/2026.12",
          received: 400,
          total: 1000,
        },
      },
    ]);
    assert.equal(view.assets.length, 1);
    const [asset] = view.assets;
    assert.equal(asset.received, 400);
    assert.equal(asset.total, 1000);
    assert.equal(asset.state, "downloading");
    assert.equal(view.failure, null);

    const verified = provisionView([
      { asset_download_started: { id: "a", bytes: 1000 } },
      { asset_download_progress: { id: "a", received: 1000, total: 1000 } },
      { asset_verified: { id: "a" } },
    ]);
    assert.equal(verified.assets[0].state, "verified");
    assert.equal(verified.assets[0].received, 1000);

    const installed = provisionView([
      { asset_download_started: { id: "a", bytes: 1000 } },
      { asset_verified: { id: "a" } },
      { asset_installed: { id: "a", version: "2026.12" } },
    ]);
    assert.equal(installed.assets[0].state, "installed");
  });

  test("resumed_download_continues_at_the_recorded_offset", () => {
    // SPEC-0014-R34: a second `asset_download_started` for the same asset is a
    // resume, so the recorded offset is kept instead of restarting at zero.
    const view = provisionView([
      { asset_download_started: { id: "a", bytes: 1000 } },
      { asset_download_progress: { id: "a", received: 400, total: 1000 } },
      { asset_download_started: { id: "a", bytes: 1000 } },
    ]);
    assert.equal(view.assets[0].received, 400);
    assert.equal(view.assets[0].state, "downloading");

    const continued = provisionView([
      { asset_download_started: { id: "a", bytes: 1000 } },
      { asset_download_progress: { id: "a", received: 400, total: 1000 } },
      { asset_download_started: { id: "a", bytes: 1000 } },
      { asset_download_progress: { id: "a", received: 500, total: 1000 } },
    ]);
    assert.equal(continued.assets[0].received, 500);
  });

  test("provision_failure_shows_a_localized_reason", () => {
    // SPEC-0014-R34: the reason is keyed by the typed error kind; the raw
    // string never reaches the view model.
    const view = provisionView([
      { asset_download_started: { id: "a", bytes: 1000 } },
      {
        provision_failed: {
          id: "a",
          error: "offline",
          // A leaking shell must not get a path or free text rendered.
          message: "raw socket error",
          path: "C:\\Users\\example\\secret",
        },
      },
    ]);
    assert.ok(view.failure);
    assert.equal(view.failure.kind, "offline");
    assert.equal(view.failure.key, "provisioning.error.offline");
    const rendered = JSON.stringify(view);
    assert.equal(rendered.includes("raw socket error"), false, "no raw error");
    assert.equal(rendered.includes("secret"), false, "no path");

    const en = catalog("en");
    const pt = catalog("pt");
    for (const key of [
      "provisioning.error.offline",
      "provisioning.error.checksumMismatch",
      "provisioning.error.unknown",
    ]) {
      assert.ok(Object.hasOwn(en, key), `en has ${key}`);
      assert.ok(Object.hasOwn(pt, key), `pt has ${key}`);
    }

    // Every typed provision error kind maps to an existing key.
    for (const kind of [
      "offline",
      "manifest_unavailable",
      "manifest_invalid",
      "signature_rejected",
      "checksum_mismatch",
      "unsupported_platform",
      "license_refused",
      "insufficient_space",
      "version_mismatch",
      "busy",
      "io",
      "bundle_rejected",
    ]) {
      const key = provisionFailureKey(kind);
      assert.ok(Object.hasOwn(en, key), `en has ${key}`);
      assert.ok(Object.hasOwn(pt, key), `pt has ${key}`);
    }
    assert.equal(
      provisionFailureKey("not-a-kind"),
      "provisioning.error.unknown",
    );
  });
});
