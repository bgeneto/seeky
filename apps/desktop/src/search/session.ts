// One session slot and the stale/duplicate discard rule (SPEC-0014-R21,
// SPEC-0002 §10.5.1/§10.5.4). Pure: no clock, no transport, no storage.
import type { SearchUpdate, SessionId } from "../api/types.ts";

/** The active session: its id, the last applied sequence, and its terminal flag. */
export type SessionSlot = {
  id: SessionId;
  last_sequence: number | null;
  terminal: boolean;
};

/** A slot for a session that has just been admitted and has sent nothing yet. */
export function newSlot(id: SessionId): SessionSlot {
  return { id, last_sequence: null, terminal: false };
}

/**
 * Applies one update to a slot. An update is accepted only when it belongs to
 * this session, its sequence is strictly greater than the last applied one,
 * and no terminal outcome has been recorded (R21). The result is a new slot;
 * the caller keeps the previous one when `applied` is false.
 *
 * `is_final` is the only completion signal (R24), so it sets `terminal`.
 */
export function acceptUpdate(
  slot: SessionSlot,
  update: SearchUpdate,
): { slot: SessionSlot; applied: boolean } {
  if (slot.terminal) return { slot, applied: false };
  if (update.session_id !== slot.id) return { slot, applied: false };
  const sequence = Number(update.sequence);
  if (!Number.isFinite(sequence)) return { slot, applied: false };
  if (slot.last_sequence !== null && sequence <= slot.last_sequence) {
    return { slot, applied: false };
  }
  return {
    slot: {
      id: slot.id,
      last_sequence: sequence,
      terminal: update.is_final,
    },
    applied: true,
  };
}
