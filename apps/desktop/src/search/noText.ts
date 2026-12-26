// A result that is a file without text (SPEC-0014-R131, SPEC-0002-R71). It has
// no passage: nothing asks the engine for one, and a sentence takes the place
// of the snippet.
import type { MessageKey } from "../i18n/messages.ts";
import type { NoTextReason, SearchHit } from "../types.ts";

const REASON_KEYS: Record<NoTextReason, MessageKey> = {
  empty: "search.noText.empty",
  picture_too_small: "search.noText.pictureTooSmall",
  not_recognized: "search.noText.notRecognized",
  no_text_found: "search.noText.noTextFound",
  recognition_failed: "search.noText.recognitionFailed",
  password: "search.noText.password",
  too_large: "search.noText.tooLarge",
  damaged: "search.noText.damaged",
  unsupported: "search.noText.unsupported",
  not_read: "search.noText.notRead",
};

/** Whether the hit is the file itself and not one of its passages. */
export function isFileOnly(hit: Pick<SearchHit, "unit">): boolean {
  return hit.unit === "file";
}

/** The sentence of a reason; an absent or unknown one stays general. */
export function noTextKey(reason: string | null | undefined): MessageKey {
  if (reason && Object.hasOwn(REASON_KEYS, reason)) {
    return REASON_KEYS[reason as NoTextReason];
  }
  return "search.noText.general";
}
