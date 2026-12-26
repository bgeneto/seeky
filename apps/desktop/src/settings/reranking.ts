// The opt-in progressive reranking setting as a pure view model (WP-4.8 / U5, D-0177).
//
// The engine owns the value and the reranker session: turning it on enables the
// 10x1 cross-encoder pass after the first ranking when a reranker pack is
// installed; turning it off skips reranking and keeps the faster first
// ordering. Off by default.
import type { MessageKey } from "../i18n/messages.ts";

/** WP-4.8 / U5 (D-0177): progressive reranking is opt-in; off by default. */
export const RERANKING_DEFAULT = false;

export type RerankingView = {
  /** The engine's value, or the opt-in default before the read returns. */
  value: boolean;
  /** The control is offered. The engine owns the reranker session. */
  offered: true;
  /** `true` until `get_reranking_enabled` has answered. */
  pending: boolean;
  label: MessageKey;
  /** What the current value means. */
  effect: MessageKey;
  note: MessageKey;
};

/** The one description of the reranking setting the Settings view may render. */
export function rerankingView(enabled: boolean | null = null): RerankingView {
  const value = enabled === true;
  return {
    value,
    offered: true,
    pending: enabled === null,
    label: "settings.search.reranking.label",
    effect: value
      ? "settings.search.reranking.effectOn"
      : "settings.search.reranking.effect",
    note: "settings.search.reranking.note",
  };
}
