// SPEC-0014-R27: a terminal `Failed` session keeps the last rendered list,
// shows exactly one localized operation error (never the typed `SessionError`
// text, a store error, a path, or the raw cause), and offers a retry that
// starts a new search. `Completed`, `Cancelled`, and `Superseded` produce no
// error state. Every test mounts the real `SearchView` over the fake transport
// and pushes the raw SPEC-0002 v2.1 wire shape through `parseSessionMessage`.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { act, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import type { CatalogLocale } from "../../src/i18n/locale.ts";
import type { SessionFailureCause } from "../../src/api/types.ts";
import { SearchView } from "../../src/search/SearchView.tsx";
import { makeHit, makeUpdate } from "./search-fixtures.ts";
import { fakeSearch, type FakeDesktop } from "./desktop-fixtures.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";

const CATALOGS: Record<CatalogLocale, Record<string, string>> = { en, pt };

const FAILURE_KEYS: Record<SessionFailureCause, string> = {
  store: "search.error.sessionFailed.store",
  generation_unavailable: "search.error.sessionFailed.generationUnavailable",
  shutdown_timeout: "search.error.sessionFailed.shutdownTimeout",
  ranking: "search.error.sessionFailed.ranking",
  internal: "search.error.sessionFailed.internal",
};

async function mount(locale: CatalogLocale = "en") {
  const { fake, controller } = fakeSearch();
  controller.setDraft("needle");
  renderLocalized(
    createElement(SearchView, {
      controller,
      onOpenPreview: () => undefined,
      roots: [],
    }),
    locale,
  );
  await act(async () => {
    await controller.submit();
  });
  return { fake, controller };
}

function emit(fake: FakeDesktop, message: unknown) {
  act(() => {
    fake.emitSearch(0, message);
  });
}

function alertText(): string {
  return screen.getByRole("alert").textContent ?? "";
}

describe("terminal failure (SPEC-0014 R27)", () => {
  afterEach(resetDom);

  test("failed_session_keeps_the_last_list_and_offers_retry", async () => {
    const { fake } = await mount();
    emit(
      fake,
      makeUpdate({
        sequence: 0,
        hits: [makeHit("a", 1), makeHit("b", 1)],
      }),
    );
    assert.equal(screen.getAllByRole("option").length, 2);

    emit(fake, { session_id: 1, cause: "ranking" });

    assert.ok(screen.getByText("title-a"), "the first hit is kept");
    assert.ok(screen.getByText("title-b"), "the second hit is kept");
    assert.equal(screen.getAllByRole("option").length, 2);
    assert.equal(screen.getAllByRole("alert").length, 1, "one error");
    assert.ok(alertText().includes(en[FAILURE_KEYS.ranking]));
    assert.equal(alertText().includes("ranking"), false, "no raw cause");

    const retry = screen.getByRole("button", {
      name: en["search.action.retry"],
    });
    assert.equal(document.activeElement, retry, "focus moves to the retry");

    const user = userEvent.setup();
    await user.click(retry);
    await act(async () => {
      await Promise.resolve();
    });
    assert.equal(
      fake.commands().filter((command) => command === "start_search").length,
      2,
      "retry starts a new search",
    );
    assert.equal(fake.invocations.at(-1)?.args?.query, "needle");
    assert.equal(
      screen.queryAllByRole("alert").length,
      0,
      "the new session clears the error state",
    );
  });

  test("one_error_per_failure", async () => {
    const { fake, controller } = await mount();
    emit(fake, makeUpdate({ sequence: 0, hits: [makeHit("a", 1)] }));

    emit(fake, { session_id: 1, cause: "store" });
    const failed = controller.getState();
    // A duplicate terminal message is not a second error (R21).
    emit(fake, { session_id: 1, cause: "ranking" });

    assert.equal(
      controller.getState(),
      failed,
      "the second message is ignored",
    );
    assert.equal(screen.getAllByRole("alert").length, 1);
    assert.ok(alertText().includes(en[FAILURE_KEYS.store]));
    assert.equal(alertText().includes(en[FAILURE_KEYS.ranking]), false);
  });

  test("failure_is_localized_per_cause", async () => {
    for (const locale of ["en", "pt"] as const) {
      const catalog = CATALOGS[locale];
      for (const [cause, key] of Object.entries(FAILURE_KEYS) as [
        SessionFailureCause,
        string,
      ][]) {
        resetDom();
        const { fake } = await mount(locale);
        emit(fake, makeUpdate({ sequence: 0, hits: [makeHit("a", 1)] }));
        emit(fake, { session_id: 1, cause });
        assert.ok(
          screen.getByText(catalog[key]),
          `${locale}: ${cause} has its localized message`,
        );
        assert.equal(
          alertText().includes(cause),
          false,
          `${locale}: the raw cause is never rendered`,
        );
      }
    }
  });

  test("cancelled_and_superseded_are_not_errors", async () => {
    // Completed: the final update is the only completion signal (R24).
    {
      const { fake } = await mount();
      emit(
        fake,
        makeUpdate({
          sequence: 0,
          is_final: true,
          stage: "refined",
          hits: [makeHit("a", 1)],
        }),
      );
      assert.equal(screen.queryAllByRole("alert").length, 0);
      assert.equal(screen.getAllByRole("option").length, 1);
      resetDom();
    }

    // Cancelled: Escape keeps the last list and shows no error (R22).
    {
      const { fake, controller } = await mount();
      emit(fake, makeUpdate({ sequence: 0, hits: [makeHit("a", 1)] }));
      await act(async () => {
        await controller.escape();
      });
      assert.equal(controller.getState().outcome, "cancelled");
      assert.equal(screen.queryAllByRole("alert").length, 0);
      assert.equal(screen.getAllByRole("option").length, 1);
      resetDom();
    }

    // Superseded: the new query's final update replaces the list silently.
    {
      const { fake, controller } = await mount();
      emit(fake, makeUpdate({ sequence: 0, hits: [makeHit("a", 1)] }));
      act(() => {
        controller.setDraft("second");
      });
      await act(async () => {
        await controller.submit();
      });
      act(() => {
        fake.emitSearch(
          1,
          makeUpdate({
            session_id: 2,
            sequence: 0,
            is_final: true,
            stage: "refined",
            hits: [makeHit("b", 1)],
          }),
        );
      });
      assert.equal(controller.getState().outcome, "completed");
      assert.equal(screen.queryAllByRole("alert").length, 0);
      assert.equal(
        screen.getAllByRole("option").length,
        1,
        "the superseding list replaced the old one",
      );
    }
  });

  test("session_error_text_is_never_displayed", async () => {
    const { fake } = await mount();
    emit(fake, makeUpdate({ sequence: 0, hits: [makeHit("a", 1)] }));

    // A newer engine's cause is an unknown shape: it maps to `internal`, never
    // to the raw text, a store error, or a path.
    emit(fake, {
      session_id: 1,
      cause: "store error: C:\\docs\\private.pdf",
    });

    const text = alertText();
    assert.ok(text.includes(en[FAILURE_KEYS.internal]));
    assert.equal(text.includes("store error"), false);
    assert.equal(text.includes("private.pdf"), false);
    assert.equal(text.includes("C:"), false);
    assert.equal(
      document.body.textContent?.includes("private.pdf"),
      false,
      "no element renders the engine text",
    );
  });

  test("unknown_session_message_shape_keeps_the_last_list", async () => {
    const { fake, controller } = await mount();
    emit(fake, makeUpdate({ sequence: 0, hits: [makeHit("a", 1)] }));

    // An older client receiving a future variant: not an update, not a
    // failure, so it changes nothing and throws nothing.
    emit(fake, { session_id: 1, kind: "future-variant" });
    emit(fake, null);

    assert.equal(screen.getAllByRole("option").length, 1);
    assert.equal(screen.queryAllByRole("alert").length, 0);
    assert.equal(controller.getState().status, "streaming");
    assert.equal(controller.getState().outcome, null);
  });
});
