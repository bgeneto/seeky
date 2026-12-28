// Optional packs as a pure view model (SPEC-0014-R46, §5.11, ADR-0023).
// A pack is rendered only when the capabilities projection names it. The
// desktop never plans or downloads; installation remains R64.
import type { MessageKey } from "../i18n/messages.ts";
import type { OcrUpdate, OptionalPack } from "../api/types.ts";

/** The optional packs: OCR, reranker, visual when it ships, and the WebGPU pack. */
export const PACK_KINDS = ["ocr", "rerank", "visual", "webgpu"] as const;
export type PackKind = (typeof PACK_KINDS)[number];

export type PackEntry = {
  id: string;
  kind: string;
  /** A known kind's localized name, or `null` so the id stays an identifier. */
  label: MessageKey | null;
  bytes: number;
  /** Installed size on disk in bytes (SPEC-0014-R80). */
  installedBytes: number;
  /** SPDX expression. Never translated. */
  spdx: string;
  installed: boolean;
  state: MessageKey;
  /** The one action the row offers, or `null` (most packs are read-only). */
  action: "install" | "remove" | "update" | null;
  /**
   * A plain statement of what installing changes, or `null` when the kind has
   * none. The WebGPU pack states that results do not change (SPEC-0014-R80).
   */
  description: MessageKey | null;
};

const LABELS: Record<PackKind, MessageKey> = {
  ocr: "settings.packs.ocr.label",
  rerank: "settings.packs.rerank.label",
  visual: "settings.packs.visual.label",
  webgpu: "settings.packs.webgpu.title",
};

/** The model-neutral statement a kind states before its install action. */
function descriptionFor(kind: string): MessageKey | null {
  if (kind === "webgpu") return "settings.packs.webgpu.description";
  if (kind === "rerank") return "settings.packs.rerank.description";
  return null;
}

function labelFor(kind: string): MessageKey | null {
  return kind === "ocr" ||
    kind === "rerank" ||
    kind === "visual" ||
    kind === "webgpu"
    ? LABELS[kind]
    : null;
}

/**
 * Pack rows from the engine's list. A pack the projection does not name is
 * absent. `installed: false` is the default and is never shown as installed.
 * No entry carries an install or remove action (R64). The installed OCR pack
 * says where its update stands (R157).
 */
export function packEntries(
  packs: readonly OptionalPack[] | null,
  ocrUpdate: OcrUpdate = "none",
): PackEntry[] {
  if (packs === null) return [];
  const entries: PackEntry[] = packs.map((pack) => ({
    id: pack.id,
    kind: pack.kind,
    label: labelFor(pack.kind),
    bytes: pack.bytes,
    installedBytes: pack.installed_bytes ?? pack.bytes,
    spdx: pack.spdx,
    installed: pack.installed,
    state: pack.installed
      ? "settings.packs.state.installed"
      : "settings.packs.state.off",
    action:
      pack.kind === "webgpu" || pack.kind === "rerank"
        ? pack.installed
          ? "remove"
          : "install"
        : null,
    description: descriptionFor(pack.kind),
  }));
  if (ocrUpdate === "none") return entries;
  return entries.map((entry) =>
    entry.kind === "ocr" && entry.installed
      ? {
          ...entry,
          state:
            ocrUpdate === "running"
              ? "settings.packs.state.updating"
              : "settings.packs.state.updateWaits",
          action: ocrUpdate === "waiting" ? "update" : null,
        }
      : entry,
  );
}
