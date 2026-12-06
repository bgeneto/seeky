#!/usr/bin/env node
/**
 * Fail-closed pre-bundle check for the pinned PDFium shared library
 * (SPEC-0013-R23, SPEC-0015-R2).
 *
 * Wired into Tauri's `beforeBuildCommand` so `npm run tauri build` never
 * silently produces an installer containing only `resources/pdfium/NOTICE.txt`,
 * while keeping `cargo test`, `cargo clippy`, `npm run build`, and `tauri dev`
 * free of the binary.
 *
 * Set `SEEKY_ALLOW_MISSING_PDFIUM=1` only for non-release smoke builds that
 * explicitly opt out of PDF extraction.
 */

import { createHash } from "node:crypto";
import { readFileSync, statSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const DESKTOP_ROOT = resolve(HERE, "..");
const REPO_ROOT = resolve(DESKTOP_ROOT, "..", "..");

export const DEFAULT_PINS_PATH = join(
  REPO_ROOT,
  "tools",
  "seeky-pdfium",
  "pins.json",
);
export const DEFAULT_RESOURCES_DIR = join(
  DESKTOP_ROOT,
  "src-tauri",
  "resources",
  "pdfium",
);

/**
 * Map Node's `process.platform` and `process.arch` to the target keys used in
 * `tools/seeky-pdfium/pins.json`.
 */
export function resolveHostTarget(
  platform = process.platform,
  arch = process.arch,
) {
  const osKey =
    platform === "win32"
      ? "windows"
      : platform === "darwin"
        ? "macos"
        : platform === "linux"
          ? "linux"
          : null;
  const archKey = arch === "x64" ? "x64" : arch === "arm64" ? "arm64" : null;
  if (!osKey || !archKey) return null;
  return `${osKey}-${archKey}`;
}

/**
 * Verify that the pinned PDFium shared library for the target is staged under
 * `resourcesDir` with the exact pinned byte count and SHA-256 digest.
 *
 * @returns {{ ok: true, skipped?: boolean, target: string, file?: string } | { ok: false, message: string }}
 */
export function verifyStagedPdfium(options = {}) {
  const env = options.env ?? process.env;
  const target =
    options.target ?? resolveHostTarget(options.platform, options.arch);
  if (env.SEEKY_ALLOW_MISSING_PDFIUM === "1") {
    return { ok: true, skipped: true, target: target ?? "unknown" };
  }
  if (!target) {
    return {
      ok: false,
      message: `Unsupported host platform for PDFium bundle verification (${options.platform ?? process.platform}/${options.arch ?? process.arch}).`,
    };
  }

  const pinsPath = options.pinsPath ?? DEFAULT_PINS_PATH;
  const resourcesDir = options.resourcesDir ?? DEFAULT_RESOURCES_DIR;

  let pins;
  try {
    pins = JSON.parse(readFileSync(pinsPath, "utf8"));
  } catch (error) {
    return {
      ok: false,
      message: `Failed to read PDFium pins file at ${pinsPath}: ${error instanceof Error ? error.message : String(error)}`,
    };
  }

  const spec = pins?.targets?.[target]?.library;
  if (!spec || typeof spec.file !== "string") {
    return {
      ok: false,
      message: `No pinned PDFium target "${target}" found in ${pinsPath}.`,
    };
  }

  const stagedPath = join(resourcesDir, spec.file);
  let stats;
  try {
    stats = statSync(stagedPath);
  } catch {
    return {
      ok: false,
      message: [
        `Missing staged PDFium library: ${stagedPath}`,
        `Seeky installers must bundle ${spec.file} (SPEC-0015-R2).`,
        `Stage and verify it from the repository root before running \`npm run tauri build\`:`,
        `  python tools/seeky-pdfium/fetch_pdfium.py --host`,
        `  python tools/seeky-pdfium/fetch_pdfium.py --host --check`,
        `(Set SEEKY_ALLOW_MISSING_PDFIUM=1 only for non-release smoke builds.)`,
      ].join("\n"),
    };
  }

  if (!stats.isFile() || stats.size !== spec.bytes) {
    return {
      ok: false,
      message: [
        `Staged PDFium library ${spec.file} has unexpected size: got ${stats.size} bytes, expected ${spec.bytes} bytes.`,
        `Re-stage it with: python tools/seeky-pdfium/fetch_pdfium.py --host`,
      ].join("\n"),
    };
  }

  const digest = createHash("sha256")
    .update(readFileSync(stagedPath))
    .digest("hex");
  if (digest !== spec.sha256) {
    return {
      ok: false,
      message: [
        `Staged PDFium library ${spec.file} failed SHA-256 verification.`,
        `  expected: ${spec.sha256}`,
        `  got:      ${digest}`,
        `Re-stage it with: python tools/seeky-pdfium/fetch_pdfium.py --host`,
      ].join("\n"),
    };
  }

  return { ok: true, target, file: spec.file };
}

const isMain =
  process.argv[1] &&
  resolve(process.argv[1]) === fileURLToPath(import.meta.url);

if (isMain) {
  const result = verifyStagedPdfium();
  if (!result.ok) {
    console.error(`[check-pdfium] ${result.message}`);
    process.exit(1);
  }
  if (result.skipped) {
    console.warn(
      `[check-pdfium] Skipping PDFium check (SEEKY_ALLOW_MISSING_PDFIUM=1).`,
    );
  } else {
    console.log(
      `[check-pdfium] Verified staged ${result.file} for ${result.target}.`,
    );
  }
}
