// The two facts the Settings switch and the Search view share (SPEC-0014-R76,
// §5.14). App.tsx builds one settings controller and one search controller, so
// the process-wide facts live here rather than in either of them: whether the
// turn-off dialog is open, and the last enabled value the engine reported.
//
// It holds no history: no query, no entry, no filter, and no flag of its own
// (R78). It imports no transport and reads no clock.
import type { Subscription } from "./historyList.ts";

let turnOffDialogOpen = false;
/** `null` until `search_history_enabled` has answered once (R75). */
let enabledKnown: boolean | null = null;

const listeners = new Set<() => void>();

function announce(): void {
  for (const listener of [...listeners]) listener();
}

/** Opening the dialog stops recording; closing it resumes (R76). */
export function setTurnOffDialogOpen(open: boolean): void {
  if (turnOffDialogOpen === open) return;
  turnOffDialogOpen = open;
  announce();
}

export function isTurnOffDialogOpen(): boolean {
  return turnOffDialogOpen;
}

/** Records the engine's answer so both surfaces agree (R75, R76). */
export function setKnownHistoryEnabled(enabled: boolean | null): void {
  const value = typeof enabled === "boolean" ? enabled : null;
  if (enabledKnown === value) return;
  enabledKnown = value;
  announce();
}

export function knownHistoryEnabled(): boolean | null {
  return enabledKnown;
}

/** Notifies a listener of either change; returns the unsubscribe. */
export function subscribeHistoryGate(listener: () => void): Subscription {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** Test seam: forget both facts. Nothing in the shipped app calls this. */
export function resetHistoryGate(): void {
  turnOffDialogOpen = false;
  enabledKnown = null;
  listeners.clear();
}
