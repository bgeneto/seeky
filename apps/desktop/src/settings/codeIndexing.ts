// The code-indexing setting as a pure view model (SPEC-0014-R63, ADR-0024).
//
// R63 is blocked: SPEC-0008-R6 gates indexing on `index.code_indexing`, but no
// engine accessor exposes or writes that setting, so §7.4 Q3 and §6.4 require
// Settings to show
// **no code-indexing control** rather than an inert one. ADR-0024 still fixes
// the default: source files are not indexed unless the engine's configuration
// enables them. This module states that default and the effect in one place,
// and the view renders it as read-only information with no switch.
import type { MessageKey } from "../i18n/messages.ts";

/** ADR-0024: source code is opt-in; the shipped default is off. */
export const CODE_INDEXING_DEFAULT = false;

export type CodeIndexingView = {
  /** The ADR-0024 default; the engine's own value is not exposed yet. */
  value: boolean;
  /** `false` while R63 is blocked: no control is offered (§6.4). */
  offered: false;
  label: MessageKey;
  /** What turning it on would do; shown because the option is off. */
  effect: MessageKey;
  /** Why there is no control in this build. */
  note: MessageKey;
};

/** The one description of the setting the Settings view may render. */
export function codeIndexingView(): CodeIndexingView {
  return {
    value: CODE_INDEXING_DEFAULT,
    offered: false,
    label: "settings.indexing.code.label",
    effect: "settings.indexing.code.effect",
    note: "settings.indexing.code.note",
  };
}
