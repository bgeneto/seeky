// The DOM test harness (SPEC-0014 §4.14, WP-7.8): registers the TSX/CSS loader
// and one jsdom document before any test module loads. Dev-only dependencies
// (all MIT): jsdom, @testing-library/react, @testing-library/user-event,
// @testing-library/dom, and esbuild's transform.
import { registerHooks } from "node:module";
import { JSDOM } from "jsdom";
import { load, resolve } from "./loader.mjs";

registerHooks({ resolve, load });

const dom = new JSDOM("<!doctype html><html><body></body></html>", {
  url: "http://localhost/",
  pretendToBeVisual: true,
});
const { window } = dom;

const globals = {
  window,
  document: window.document,
  navigator: window.navigator,
  location: window.location,
  localStorage: window.localStorage,
  sessionStorage: window.sessionStorage,
  HTMLElement: window.HTMLElement,
  HTMLInputElement: window.HTMLInputElement,
  HTMLButtonElement: window.HTMLButtonElement,
  HTMLDivElement: window.HTMLDivElement,
  Element: window.Element,
  Node: window.Node,
  DocumentFragment: window.DocumentFragment,
  Event: window.Event,
  CustomEvent: window.CustomEvent,
  KeyboardEvent: window.KeyboardEvent,
  MouseEvent: window.MouseEvent,
  FocusEvent: window.FocusEvent,
  InputEvent: window.InputEvent,
  MutationObserver: window.MutationObserver,
  getComputedStyle: window.getComputedStyle.bind(window),
  requestAnimationFrame: window.requestAnimationFrame.bind(window),
  cancelAnimationFrame: window.cancelAnimationFrame.bind(window),
};

for (const [name, value] of Object.entries(globals)) {
  Object.defineProperty(globalThis, name, {
    value,
    configurable: true,
    writable: true,
  });
}

// React's act() support: the test runner drives updates through Testing
// Library, so React must not warn that the environment is not configured.
globalThis.IS_REACT_ACT_ENVIRONMENT = true;
