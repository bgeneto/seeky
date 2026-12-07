// The standalone image OCR setting as a pure view model (SPEC-0014-R99, ADR-0078).
//
// The engine owns the value and the work: turning it on indexes text inside
// standalone PNG, JPEG, WebP, TIFF, and BMP files in the existing roots,
// skipping tiny icons and irrelevant OCR noise; turning it off removes those
// entries. The shipped default is off until the engine replies.
import type { MessageKey } from "../i18n/messages.ts";

/** ADR-0078: standalone image OCR is opt-in; the shipped default is off. */
export const IMAGE_OCR_DEFAULT = false;

export type ImageOcrView = {
  /** The engine's value, or the ADR-0078 default before the read returns. */
  value: boolean;
  /** `true` until `get_image_ocr` has answered. */
  pending: boolean;
  label: MessageKey;
  effect: MessageKey;
  note: MessageKey;
  ocrDisabledHint: MessageKey | null;
};

/** Pure projection of the standalone image OCR toggle for SettingsView. */
export function imageOcrView(
  enabled: boolean | null = null,
  ocrEnabled: boolean | null = null,
): ImageOcrView {
  const value = enabled === true;
  return {
    value,
    pending: enabled === null,
    label: "settings.indexing.imageOcr.label",
    effect: value
      ? "settings.indexing.imageOcr.effectOn"
      : "settings.indexing.imageOcr.effect",
    note: "settings.indexing.imageOcr.note",
    ocrDisabledHint:
      value && ocrEnabled === false
        ? "settings.indexing.imageOcr.ocrDisabledHint"
        : null,
  };
}
