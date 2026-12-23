// An on/off switch: a `role="switch"` button drawn as a track and thumb.
// The localized state ("On"/"Off") stays in the accessible text, visually
// hidden, so assistive technology and tests read the same words as before.
import type { Ref } from "react";

export type SwitchProps = {
  checked: boolean;
  /** The id of the element that names the switch. */
  labelledBy: string;
  /** The localized state word for the current value. */
  stateLabel: string;
  disabled?: boolean;
  /** The new value is being saved: shown, focusable, and not clickable. */
  busy?: boolean;
  onToggle(): void;
  ref?: Ref<HTMLButtonElement>;
};

export function Switch({
  checked,
  labelledBy,
  stateLabel,
  disabled = false,
  busy = false,
  onToggle,
  ref,
}: SwitchProps) {
  return (
    <button
      ref={ref}
      type="button"
      role="switch"
      className="switch"
      aria-labelledby={labelledBy}
      aria-checked={checked}
      aria-busy={busy || undefined}
      disabled={disabled}
      onClick={busy ? undefined : onToggle}
    >
      <span className="switch-track" aria-hidden="true">
        <span className="switch-thumb" />
      </span>
      <span className="sr-only">{stateLabel}</span>
    </button>
  );
}
