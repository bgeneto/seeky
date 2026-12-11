// ADR-0095: the startup gate is the first window paint. It must render the
// localized startup surface immediately, mount the app only after the engine
// resolves, and show the localized failure with a logs action.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";

import { createElement } from "react";
import { act, fireEvent, screen } from "@testing-library/react";

import { EngineGate } from "../../src/startup/EngineGate.tsx";
import { nextStartupPhase } from "../../src/startup/startup.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";

function deferred<T>(): {
  promise: Promise<T>;
  resolve: (value: T) => void;
  reject: (error: unknown) => void;
} {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function api(ready: Promise<void>, logs: () => void = () => {}) {
  return {
    awaitEngineReady: () => ready,
    openLogsFolder: async () => {
      logs();
    },
  };
}

describe("startup gate", () => {
  afterEach(resetDom);

  test("engine_gate_shows_splash_until_ready", async () => {
    const gate = deferred<void>();
    renderLocalized(
      createElement(
        EngineGate,
        { api: api(gate.promise) },
        createElement("div", null, "app-ready"),
      ),
    );
    assert.ok(screen.getByText("Starting Seeky…"));
    assert.equal(screen.queryByText("app-ready"), null);

    await act(async () => {
      gate.resolve();
      await gate.promise;
    });
    assert.ok(screen.getByText("app-ready"));
    assert.equal(screen.queryByText("Starting Seeky…"), null);
  });

  test("engine_gate_shows_error_on_failure", async () => {
    const gate = deferred<void>();
    let opened = 0;
    renderLocalized(
      createElement(
        EngineGate,
        { api: api(gate.promise, () => (opened += 1)) },
        createElement("div", null, "app-ready"),
      ),
    );
    await act(async () => {
      gate.reject(new Error("open failed"));
      await gate.promise.catch(() => {});
    });
    assert.ok(screen.getByText("Seeky could not open the search index."));
    assert.equal(screen.queryByText("app-ready"), null);
    fireEvent.click(screen.getByText("Open logs folder"));
    assert.equal(opened, 1);
  });

  test("engine_gate_renders_the_startup_surface_in_portuguese", () => {
    const gate = deferred<void>();
    renderLocalized(
      createElement(EngineGate, { api: api(gate.promise) }, "app-ready"),
      "pt",
    );
    assert.ok(screen.getByText("A iniciar o Seeky…"));
  });

  test("startup_phase_is_terminal_after_the_first_result", () => {
    assert.equal(nextStartupPhase("starting", "ready"), "ready");
    assert.equal(nextStartupPhase("starting", "failed"), "failed");
    assert.equal(nextStartupPhase("ready", "failed"), "ready");
    assert.equal(nextStartupPhase("failed", "ready"), "failed");
  });
});
