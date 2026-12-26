// The real App over the fake transport, driven as a person searches: a test
// puts the whole text in at once and pushes the lists of the engine. Mock the
// timers before starting it, so that no live search starts by itself.
import assert from "node:assert/strict";
import { act, fireEvent, screen } from "@testing-library/react";

import en from "../../src/i18n/locales/en.json" with { type: "json" };
import {
  makeSnippet,
  makeUpdate,
  type UpdateOptions,
} from "../unit/search-fixtures.ts";
import type { SearchUpdate } from "../../src/api/types.ts";
import { resetHistoryGate } from "../../src/search/historyGate.ts";
import { renderApp, resetApp, settle } from "./app.tsx";
import { resetDom } from "./render.tsx";
import type { FakeTransportOptions } from "../unit/desktop-fixtures.ts";

export function searchInput(): HTMLElement {
  return screen.getByLabelText(en["search.input.label"]);
}

export async function startSearchApp(options: FakeTransportOptions = {}) {
  const { fake } = renderApp("en", options);
  await settle();
  let sequence = 0;

  return {
    fake,
    input: searchInput,
    /** A change of the text, without Enter. */
    async type(text: string) {
      fireEvent.change(searchInput(), { target: { value: text } });
      await settle();
    },
    async enter() {
      fireEvent.keyDown(searchInput(), { key: "Enter" });
      await settle();
    },
    async search(text: string) {
      fireEvent.change(searchInput(), { target: { value: text } });
      fireEvent.keyDown(searchInput(), { key: "Enter" });
      await settle();
    },
    /** One list of the newest session. */
    async emit(options: UpdateOptions, patch: Partial<SearchUpdate> = {}) {
      const index = fake.channels.length - 1;
      sequence += 1;
      await act(async () => {
        fake.emitSearch(index, {
          ...makeUpdate({ session_id: index + 1, sequence, ...options }),
          ...patch,
        });
      });
      await settle();
    },
    /** The arguments of every call of one command, in order. */
    sent(command: string): Record<string, unknown>[] {
      return fake.invocations
        .filter((call) => call.command === command)
        .map((call) => call.args ?? {});
    },
  };
}

export function resetSearchApp(): void {
  resetApp();
  resetDom();
  resetHistoryGate();
}

export function row(title: string): HTMLElement {
  const found = screen
    .getAllByRole("option")
    .find((option) => option.textContent?.includes(title));
  assert.ok(found, `no row ${title}`);
  return found;
}

export async function click(element: HTMLElement) {
  fireEvent.click(element);
  await settle();
}

export function preview(): HTMLElement | null {
  return screen.queryByRole("complementary");
}

export function button(name: string): HTMLElement {
  return screen.getByRole("button", { name });
}

/** A snippet on one page, with a window that a request can be told by. */
export function onPage(hitIndex: number, page: number) {
  return makeSnippet(hitIndex, [], {
    start_utf8: page,
    end_utf8: page + 100,
    locator: { kind: "page", page },
  });
}
