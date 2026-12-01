// The settings status rows (SPEC-0014-R48): the same `Status` view model the
// sidebar, Folders, and the status bar read, not a second derivation. The
// rows carry keys and engine numbers; the component formats them through the
// active `I18n`, and a technical identifier is never interpolated as copy.
import type { MessageKey } from "../i18n/messages.ts";
import type { Status } from "../types.ts";

export type StatusRow = { label: MessageKey; value: number };

/** The index counts exactly as `get_status` reported them (R48). */
export function settingsStatusRows(status: Status | null): StatusRow[] {
  return [
    { label: "settings.index.documents", value: status?.counts.documents ?? 0 },
    { label: "settings.index.chunks", value: status?.counts.chunks ?? 0 },
    {
      label: "settings.index.embeddings",
      value: status?.counts.embeddings ?? 0,
    },
    { label: "settings.index.roots", value: status?.counts.roots ?? 0 },
  ];
}

/** One engine identifier row; the value is raw data, never translated. */
export type IdentifierRow = {
  label: MessageKey;
  value: string | null;
};

/**
 * The v1 "Active engine" identifiers, moved inside the diagnostics disclosure
 * (R42). A missing field is `null`, rendered as the localized not-available
 * fallback rather than a guessed value.
 */
export function engineIdentifierRows(status: Status | null): IdentifierRow[] {
  const engine = status?.engine ?? null;
  return [
    { label: "settings.engine.backend", value: engine?.backend ?? null },
    { label: "settings.engine.device", value: engine?.device ?? null },
    { label: "settings.engine.model", value: engine?.model ?? null },
    { label: "settings.engine.shape", value: engine?.detail ?? null },
  ];
}

/**
 * The v1 model paths, moved inside the diagnostics disclosure (R42).
 *
 * 1.0 ships no OpenVINO IR (ADR-0053 decision 2, ADR-0038 decision 1), so the
 * IR row is not rendered. `status.npu_model` stays on the wire for the engine,
 * but a path the build never installs is not presented as a Seeky model path
 * (ADR-0012 minimal UI), and no row can leak it into the diagnostics.
 */
export function pathRows(status: Status | null): IdentifierRow[] {
  return [
    {
      label: "settings.paths.embeddingModel",
      value: status?.model_root ?? null,
    },
    {
      label: "settings.paths.pdfium",
      value: status?.pdfium ? status.pdfium : null,
    },
    { label: "settings.paths.database", value: status?.db_path ?? null },
  ];
}
