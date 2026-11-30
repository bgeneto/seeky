// The code-indexing setting as a pure view model (SPEC-0014-R63, ADR-0024).
//
// The engine owns the value and the work: turning it on indexes source files
// in the existing roots, and turning it off removes those entries. This module
// only names that value. The shipped default is off until the engine replies.
import type { MessageKey } from "../i18n/messages.ts";

/** ADR-0024: source code is opt-in; the shipped default is off. */
export const CODE_INDEXING_DEFAULT = false;

export type CodeIndexingView = {
  /** The engine's value, or the ADR-0024 default before the read returns. */
  value: boolean;
  /** The control is offered. The engine performs the file work. */
  offered: true;
  /** `true` until `get_code_indexing` has answered. */
  pending: boolean;
  label: MessageKey;
  /** What the current value means. */
  effect: MessageKey;
  note: MessageKey;
};

/** The one description of the setting the Settings view may render. */
export function codeIndexingView(
  enabled: boolean | null = null,
): CodeIndexingView {
  const value = enabled === true;
  return {
    value,
    offered: true,
    pending: enabled === null,
    label: "settings.indexing.code.label",
    effect: value
      ? "settings.indexing.code.effectOn"
      : "settings.indexing.code.effect",
    note: "settings.indexing.code.note",
  };
}
