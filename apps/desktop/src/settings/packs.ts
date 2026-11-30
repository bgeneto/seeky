// Optional packs as a pure view model (SPEC-0014-R46, §5.11, ADR-0023).
// The only pack state the shell carries is the capability list (SPEC-0013
// §4.4): a pack entry is rendered from the engine's state, never from a
// duplicated catalog, and the desktop never plans or downloads anything.
import type { MessageKey } from "../i18n/messages.ts";
import type { CapabilityState, ProvisionCapabilities } from "../api/types.ts";

/** The optional packs of ADR-0023; OCR today, visual when it ships. */
export const PACK_KINDS = ["ocr", "visual"] as const;
export type PackKind = (typeof PACK_KINDS)[number];

export type PackEntry = {
  kind: PackKind;
  /** The pack's localized name. */
  label: MessageKey;
  /** The engine's state, localized; never an installed claim we made up. */
  state: MessageKey;
};

const LABELS: Record<PackKind, MessageKey> = {
  ocr: "settings.packs.ocr.label",
  visual: "settings.packs.visual.label",
};

function stateOf(
  capabilities: ProvisionCapabilities,
  kind: PackKind,
): CapabilityState | null {
  const found = capabilities.find(([candidate]) => candidate === kind);
  return found?.[1] ?? null;
}

/**
 * The localized pack state, or `null` for `unavailable`.
 *
 * `Unavailable` is how the engine names a pack that is not part of the
 * installed build (it also names an opt-in pack that is simply not installed),
 * so no entry is rendered: R46 forbids inventing a pack the build lacks.
 */
export function packStateKey(state: CapabilityState | null): MessageKey | null {
  if (state === null || state === "unavailable") return null;
  if (state === "ready") return "settings.packs.state.installed";
  if (state === "provisioning") return "settings.packs.state.installing";
  return "settings.packs.state.failed";
}

/**
 * The pack entries the engine's capability list supports. A pack whose state
 * is `unavailable` is absent; no pack is ever shown as installed unless the
 * engine says `ready`. Installation and removal are R64, blocked, so no entry
 * carries an action.
 */
export function packEntries(
  capabilities: ProvisionCapabilities | null,
): PackEntry[] {
  if (capabilities === null) return [];
  return PACK_KINDS.flatMap((kind) => {
    const state = packStateKey(stateOf(capabilities, kind));
    return state === null ? [] : [{ kind, label: LABELS[kind], state }];
  });
}
