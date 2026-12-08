// SPEC-0014-R57: the shipped Content Security Policy is strict. These tests
// parse the real Tauri configuration; a null, missing, or remote-permissive
// policy fails them, so the build cannot ship one.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, test } from "node:test";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const CONFIG = join(desktop, "src-tauri", "tauri.conf.json");
const CAPABILITIES = join(desktop, "src-tauri", "capabilities", "default.json");

type Directives = Map<string, string[]>;

export function parseCsp(policy: string): Directives {
  const directives: Directives = new Map();
  for (const part of policy.split(";")) {
    const tokens = part.trim().split(/\s+/).filter(Boolean);
    if (tokens.length === 0) continue;
    const [name, ...sources] = tokens;
    directives.set(name, sources);
  }
  return directives;
}

function isRemoteSource(source: string): boolean {
  return (
    /^(?:https?|wss?):\/\//i.test(source) ||
    /^[a-z][a-z0-9+.-]*:\/\//i.test(source)
  );
}

async function readSecurity(): Promise<{
  csp: unknown;
  devCsp: unknown;
  disableModification: unknown;
}> {
  const config = JSON.parse(await readFile(CONFIG, "utf8")) as {
    app?: {
      security?: {
        csp?: unknown;
        devCsp?: unknown;
        dangerousDisableAssetCspModification?: unknown;
      };
    };
  };
  const security = config.app?.security ?? {};
  return {
    csp: security.csp,
    devCsp: security.devCsp,
    disableModification: security.dangerousDisableAssetCspModification,
  };
}

function assertReleasePolicy(policy: string): void {
  const directives = parseCsp(policy);
  for (const name of [
    "default-src",
    "script-src",
    "style-src",
    "img-src",
    "font-src",
    "connect-src",
    "object-src",
    "base-uri",
    "form-action",
    "frame-ancestors",
  ]) {
    assert.ok(directives.has(name), `${name} is declared`);
  }
  assert.deepEqual(directives.get("default-src"), ["'self'"]);
  assert.deepEqual(
    directives.get("script-src"),
    ["'self'"],
    "no inline script",
  );
  assert.ok(
    directives.get("style-src")?.includes("'unsafe-inline'"),
    "React style attributes need the documented style exception",
  );
  assert.deepEqual(directives.get("object-src"), ["'none'"]);
  assert.deepEqual(directives.get("base-uri"), ["'self'"]);
  assert.deepEqual(directives.get("form-action"), ["'none'"]);
  assert.deepEqual(directives.get("frame-ancestors"), ["'none'"]);
  // The Tauri IPC transport is the only local HTTP origin; every other
  // scheme-qualified source is either `self`, a local custom scheme, or an
  // inline keyword (`blob:` is authorized exclusively for `frame-src` per ADR-0088).
  const LOCAL_SCHEMES = new Set(["asset:", "data:", "ipc:"]);
  for (const [name, sources] of directives) {
    for (const source of sources) {
      if (source === "http://ipc.localhost") continue;
      if (name === "frame-src" && source === "blob:") continue;
      assert.equal(
        isRemoteSource(source),
        false,
        `${name} must not allow remote origin ${source}`,
      );
      if (/^[a-z][a-z0-9+.-]*:$/i.test(source)) {
        assert.ok(
          LOCAL_SCHEMES.has(source),
          `${name} allows only a local scheme, not ${source}`,
        );
      }
    }
  }
}

describe("Content Security Policy (SPEC-0014 R57)", () => {
  test("csp_is_not_null_and_allows_no_remote_origin", async () => {
    const { csp, devCsp, disableModification } = await readSecurity();
    assert.equal(typeof csp, "string", "csp is not null");
    assert.notEqual(csp, null);
    assert.ok((csp as string).trim().length > 0);
    assertReleasePolicy(csp as string);

    // Tauri appends nonces/hashes for its injected scripts unless this is on.
    assert.notEqual(disableModification, true);

    // The dev exception is local only: the Vite server and its HMR socket.
    assert.equal(typeof devCsp, "string", "devCsp documents the dev exception");
    const dev = parseCsp(devCsp as string);
    const devScripts = (dev.get("script-src") ?? []).filter(isRemoteSource);
    const devConnects = (dev.get("connect-src") ?? []).filter(
      (source) => isRemoteSource(source) && source !== "http://ipc.localhost",
    );
    assert.deepEqual(devScripts, ["http://localhost:1420"]);
    assert.deepEqual(devConnects, [
      "http://localhost:1420",
      "ws://localhost:1420",
    ]);
    for (const [name, sources] of dev) {
      for (const source of sources) {
        if (!isRemoteSource(source)) continue;
        if (source === "http://ipc.localhost") continue;
        assert.match(
          source,
          /^(?:http|ws):\/\/localhost:1420$/,
          `${name} allows only the local dev server, not ${source}`,
        );
      }
    }
  });

  test("csp_allows_no_unsafe_eval_or_inline_script", async () => {
    const { csp, devCsp } = await readSecurity();
    for (const [label, policy] of [
      ["release", csp],
      ["dev", devCsp],
    ] as const) {
      assert.equal(typeof policy, "string", `${label} policy exists`);
      const directives = parseCsp(policy as string);
      assert.equal(
        (policy as string).includes("'unsafe-eval'"),
        false,
        `${label} policy forbids eval`,
      );
      if (label === "release") {
        assert.deepEqual(directives.get("script-src"), ["'self'"]);
      }
      const scripts = directives.get("script-src") ?? [];
      assert.equal(
        scripts.includes("'unsafe-inline'"),
        label === "dev",
        label === "dev"
          ? "the Vite React refresh preamble is dev-only"
          : "inline script is forbidden in the release policy",
      );
      for (const source of scripts) {
        assert.notEqual(source, "data:");
        assert.notEqual(source, "blob:");
      }
    }
  });

  test("preview_adds_no_capability_or_csp_source", async () => {
    const { csp } = await readSecurity();
    assert.equal(typeof csp, "string");
    const directives = parseCsp(csp as string);
    // Page previews use `data:image/png` returned over Tauri IPC; no custom
    // protocol, blob:, or remote origin was added.
    assert.deepEqual(directives.get("img-src"), ["'self'", "asset:", "data:"]);
    assert.equal((directives.get("img-src") ?? []).includes("blob:"), false);

    const cap = JSON.parse(await readFile(CAPABILITIES, "utf8")) as {
      permissions?: string[];
    };
    assert.deepEqual(cap.permissions, [
      "core:default",
      "core:window:allow-set-title",
      "core:window:allow-set-theme",
      "core:window:allow-set-background-color",
      "core:webview:allow-set-webview-background-color",
      "core:window:allow-show",
      "dialog:default",
    ]);
  });

  // SPEC-0014-R119, R122, ADR-0088
  test("preview_csp_adds_only_blob_frame_src_and_no_capabilities", async () => {
    const { csp, devCsp } = await readSecurity();
    assert.equal(typeof csp, "string");
    assert.equal(typeof devCsp, "string");
    const releaseDirectives = parseCsp(csp as string);
    const devDirectives = parseCsp(devCsp as string);

    // Only frame-src carries `blob:` for locked-down HTML iframe previews.
    assert.deepEqual(releaseDirectives.get("frame-src"), ["blob:"]);
    assert.deepEqual(devDirectives.get("frame-src"), ["blob:"]);
    for (const [name, sources] of releaseDirectives) {
      if (name === "frame-src") continue;
      assert.equal(
        sources.includes("blob:"),
        false,
        `${name} must not include blob:`,
      );
    }

    const cap = JSON.parse(await readFile(CAPABILITIES, "utf8")) as {
      permissions?: string[];
    };
    assert.deepEqual(cap.permissions, [
      "core:default",
      "core:window:allow-set-title",
      "core:window:allow-set-theme",
      "core:window:allow-set-background-color",
      "core:webview:allow-set-webview-background-color",
      "core:window:allow-show",
      "dialog:default",
    ]);
  });
});
