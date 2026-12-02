import assert from "node:assert/strict";
import { afterEach, test } from "node:test";
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { createElement } from "react";
import { Toast } from "../../src/components/Toast.tsx";
import { renderApp, resetApp, settle } from "../support/app.tsx";
import { sampleIndexView, sampleRoot } from "./folders-fixtures.ts";

afterEach(resetApp);

// SPEC-0014-R58/R59: acknowledge reindex separately from the status and errors.
test("folder_confirmation_appears_in_a_dismissible_toast", async () => {
  const { fake } = renderApp("en", { roots: [sampleRoot()] });
  fake.setReply("get_index_status", sampleIndexView());
  await settle();
  fireEvent.click(screen.getByRole("button", { name: "Local Files" }));
  const reindex = screen.getByRole("button", { name: "Reindex all folders" });
  act(() => reindex.focus());
  fireEvent.click(reindex);
  await settle();

  const toast = document.querySelector<HTMLElement>(".toast");
  assert.ok(toast);
  assert.match(toast.textContent ?? "", /Reindex requested/);
  const dismiss = within(toast).getByRole("button", { name: "Dismiss" });
  assert.equal(document.activeElement, reindex);
  act(() => dismiss.focus());
  fireEvent.click(dismiss);
  assert.equal(document.querySelector(".toast"), null);
  assert.equal(document.activeElement, reindex);
});

test("toast_waits_until_hover_and_focus_are_both_gone", async (t) => {
  let now = 0;
  t.mock.timers.enable({ apis: ["setTimeout"] });
  t.mock.method(performance, "now", () => now);
  function advance(ms: number) {
    now += ms;
    act(() => t.mock.timers.tick(ms));
  }

  const dismissed: number[] = [];
  render(
    createElement(
      "div",
      null,
      createElement("button", null, "Previous control"),
      createElement(Toast, {
        notification: { id: 1, message: "Confirmation" },
        dismissLabel: "Dismiss",
        onDismiss: (id) => dismissed.push(id),
      }),
    ),
  );
  const toast = document.querySelector<HTMLElement>(".toast");
  assert.ok(toast);
  const dismiss = within(toast).getByRole("button", { name: "Dismiss" });
  const previous = screen.getByRole("button", { name: "Previous control" });
  const remaining = () =>
    Number(toast.style.getPropertyValue("--toast-remaining"));

  advance(2000);
  assert.equal(remaining(), 7 / 9);
  fireEvent.mouseEnter(toast);
  act(() => dismiss.focus());
  fireEvent.mouseLeave(toast);
  advance(9000);
  assert.deepEqual(dismissed, []);
  assert.equal(remaining(), 7 / 9);
  assert.equal(toast.dataset.paused, "true");
  act(() => previous.focus());
  advance(6999);
  assert.deepEqual(dismissed, []);
  advance(1);
  assert.deepEqual(dismissed, [1]);
  assert.equal(document.activeElement, previous);
});

test("a_failed_reindex_stays_visible_as_an_actionable_error", async () => {
  const { fake } = renderApp("en", { roots: [sampleRoot()] });
  fake.setReply("get_index_status", sampleIndexView());
  fake.failNext("reindex", new Error("synthetic reindex failure"));
  await settle();
  fireEvent.click(screen.getByRole("button", { name: "Local Files" }));
  fireEvent.click(screen.getByRole("button", { name: "Reindex all folders" }));
  await settle();

  const error = screen.getByRole("alert");
  assert.equal(document.querySelector(".toast"), null);
  assert.ok(error.isConnected);
});
