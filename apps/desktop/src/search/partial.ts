// Localized labels for a partially indexed source (ADR-0058 decision 9).
// The engine owns the typed reason; the UI only maps it to catalog keys.
import type { MessageKey } from "../i18n/messages.ts";
import type { PartialReason } from "../types.ts";

const REASON_KEYS: Record<PartialReason, MessageKey> = {
  char_budget: "search.result.partial.reason.charBudget",
  page_budget: "search.result.partial.reason.pageBudget",
  deadline: "search.result.partial.reason.deadline",
  memory_budget: "search.result.partial.reason.memoryBudget",
  semantic_budget: "search.result.partial.reason.semanticBudget",
  ocr_page_budget: "search.result.partial.reason.ocrPageBudget",
  hard_skip: "search.result.partial.reason.hardSkip",
};

/** The reason's localized key; an absent or unknown reason stays generic. */
export function partialReasonKey(
  reason: string | null | undefined,
): MessageKey {
  if (reason !== null && reason !== undefined && reason in REASON_KEYS) {
    return REASON_KEYS[reason as PartialReason];
  }
  return "search.result.partial.reason.unknown";
}
