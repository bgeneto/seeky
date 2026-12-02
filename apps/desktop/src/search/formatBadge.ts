// The result row's file-type badge (SPEC-0014 R54: computation lives in a
// pure module, the component only renders it). The label is the extension as
// an acronym, which §4.6 exempts from translation; the tone maps a format
// family to an existing semantic token pair, so the badge adds no palette
// (§4.11) and every pair is contrast-checked by `check-theme.mjs`.

/** The token pair a badge is painted with; `neutral` is muted on raised. */
export type BadgeTone = "danger" | "info" | "success" | "warning" | "neutral";

export type FormatBadge = { label: string; tone: BadgeTone };

const TONES: Readonly<Record<string, BadgeTone>> = {
  pdf: "danger",
  doc: "info",
  docx: "info",
  odt: "info",
  rtf: "info",
  xls: "success",
  xlsx: "success",
  ods: "success",
  csv: "success",
  ppt: "warning",
  pptx: "warning",
  odp: "warning",
};

/** Badge for a hit's extension; an empty extension renders no badge. */
export function formatBadge(ext: string): FormatBadge | null {
  const normalised = ext.trim().replace(/^\.+/, "").toLowerCase();
  if (normalised === "") return null;
  return {
    label: normalised.toUpperCase(),
    tone: TONES[normalised] ?? "neutral",
  };
}
