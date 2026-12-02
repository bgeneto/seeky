// The time-remaining text for a lane (SPEC-0014-R35, SPEC-0007-R44).
//
// The engine decides whether an estimate exists and what it is (`eta_s`); this
// module only turns that whole-second figure into words. It never computes,
// extrapolates, or smooths an estimate, and it rounds up: an estimate shown
// to the user is never earlier than the engine's.
import type { I18n } from "../i18n/messages.ts";

export type EtaParts =
  | { kind: "soon" }
  | { kind: "duration"; unit: "minute" | "hour"; value: number };

/** Minutes up to this many are shown as minutes; beyond it, as hours. */
const MAX_MINUTES = 90;

/**
 * Splits the engine's seconds into a coarse, rounded-up display value.
 *
 * Under a minute there is no seconds figure: counting seconds off a ten-second
 * measurement would claim precision the engine does not have.
 */
export function etaParts(seconds: number | null): EtaParts | null {
  if (seconds === null || !Number.isFinite(seconds) || seconds <= 0) {
    return null;
  }
  if (seconds < 60) return { kind: "soon" };
  const minutes = Math.ceil(seconds / 60);
  if (minutes < MAX_MINUTES) {
    return { kind: "duration", unit: "minute", value: minutes };
  }
  // Half-hour steps, rounded up.
  return {
    kind: "duration",
    unit: "hour",
    value: Math.ceil(seconds / 1800) / 2,
  };
}

/** The localized estimate, or null when the engine reported none. */
export function etaText(
  i18n: Pick<I18n, "t" | "number">,
  seconds: number | null,
): string | null {
  const parts = etaParts(seconds);
  if (parts === null) return null;
  if (parts.kind === "soon") return i18n.t("folders.lane.etaSoon");
  return i18n.t("folders.lane.eta", {
    time: i18n.number(parts.value, {
      style: "unit",
      unit: parts.unit,
      unitDisplay: "long",
      maximumFractionDigits: 1,
    }),
  });
}
