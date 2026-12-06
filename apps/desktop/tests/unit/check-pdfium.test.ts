import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, test } from "node:test";
import {
  resolveHostTarget,
  verifyStagedPdfium,
} from "../../scripts/check-pdfium.mjs";

function writeFixturePins(dir: string, payload: Buffer) {
  const sha256 = createHash("sha256").update(payload).digest("hex");
  const pinsPath = join(dir, "pins.json");
  writeFileSync(
    pinsPath,
    JSON.stringify({
      schema: 1,
      targets: {
        "windows-x64": {
          os: "windows",
          arch: "x86_64",
          library: {
            file: "pdfium.dll",
            bytes: payload.length,
            sha256,
          },
        },
      },
    }),
    "utf8",
  );
  return pinsPath;
}

describe("check-pdfium pre-bundle guard (SPEC-0015-R2)", () => {
  test("check_pdfium_fails_when_library_missing_or_corrupt_and_passes_when_valid", () => {
    const dir = mkdtempSync(join(tmpdir(), "seeky-check-pdfium-"));
    try {
      const payload = Buffer.from("synthetic-pdfium-binary-payload");
      const pinsPath = writeFixturePins(dir, payload);
      const resourcesDir = join(dir, "resources");

      // Missing library fails closed with actionable remediation.
      const missing = verifyStagedPdfium({
        target: "windows-x64",
        pinsPath,
        resourcesDir,
        env: {},
      });
      assert.equal(missing.ok, false);
      if (!missing.ok) {
        assert.match(missing.message, /fetch_pdfium\.py --host/);
      }

      // Explicit opt-out skips verification for non-release smoke builds.
      const skipped = verifyStagedPdfium({
        target: "windows-x64",
        pinsPath,
        resourcesDir,
        env: { SEEKY_ALLOW_MISSING_PDFIUM: "1" },
      });
      assert.equal(skipped.ok, true);
      if (skipped.ok) {
        assert.equal(skipped.skipped, true);
      }

      // Corrupt / wrong-size file fails closed.
      writeFileSync(join(dir, "pdfium.dll"), Buffer.from("wrong"));
      const wrongSize = verifyStagedPdfium({
        target: "windows-x64",
        pinsPath,
        resourcesDir: dir,
        env: {},
      });
      assert.equal(wrongSize.ok, false);
      if (!wrongSize.ok) {
        assert.match(wrongSize.message, /unexpected size/);
      }

      // Same-size but wrong SHA-256 fails closed.
      const tampered = Buffer.alloc(payload.length, 0x41);
      writeFileSync(join(dir, "pdfium.dll"), tampered);
      const wrongHash = verifyStagedPdfium({
        target: "windows-x64",
        pinsPath,
        resourcesDir: dir,
        env: {},
      });
      assert.equal(wrongHash.ok, false);
      if (!wrongHash.ok) {
        assert.match(wrongHash.message, /SHA-256/);
      }

      // Exact pinned payload passes.
      writeFileSync(join(dir, "pdfium.dll"), payload);
      const valid = verifyStagedPdfium({
        target: "windows-x64",
        pinsPath,
        resourcesDir: dir,
        env: {},
      });
      assert.deepEqual(valid, {
        ok: true,
        target: "windows-x64",
        file: "pdfium.dll",
      });

      assert.equal(resolveHostTarget("win32", "x64"), "windows-x64");
      assert.equal(resolveHostTarget("linux", "x64"), "linux-x64");
      assert.equal(resolveHostTarget("darwin", "arm64"), "macos-arm64");
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
