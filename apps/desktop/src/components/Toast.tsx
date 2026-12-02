import { useEffect, useRef, useState, type CSSProperties } from "react";
import { Icon } from "./Icon.tsx";

const DISPLAY_MS = 9000;
const STEP_MS = 1000;

type Notification = {
  id: number;
  message: string;
};

type ToastProps = {
  notification: Notification | null;
  dismissLabel: string;
  onDismiss(id: number): void;
};

export function Toast({ notification, dismissLabel, onDismiss }: ToastProps) {
  return (
    <>
      <div className="sr-only" aria-live="polite" aria-atomic="true">
        {notification && (
          <span key={notification.id}>{notification.message}</span>
        )}
      </div>
      {notification && (
        <ToastCard
          key={notification.id}
          {...notification}
          dismissLabel={dismissLabel}
          onDismiss={onDismiss}
        />
      )}
    </>
  );
}

/** A new confirmation mounts with a fresh timer and progress bar. */
function ToastCard({
  id,
  message,
  dismissLabel,
  onDismiss,
}: Notification & Omit<ToastProps, "notification">) {
  const [hovered, setHovered] = useState(false);
  const [focused, setFocused] = useState(false);
  const [stepProgress, setStepProgress] = useState(1);
  const previousFocus = useRef<HTMLElement | null>(null);
  const remaining = useRef(DISPLAY_MS);
  const paused = hovered || focused;

  useEffect(() => {
    if (paused) return;
    const deadline = performance.now() + remaining.current;
    function tick() {
      const left = deadline - performance.now();
      if (left <= 0) {
        onDismiss(id);
        return;
      }
      setStepProgress(left / DISPLAY_MS);
      timer = setTimeout(tick, Math.min(STEP_MS, left));
    }
    let timer = setTimeout(tick, Math.min(STEP_MS, remaining.current));
    return () => {
      clearTimeout(timer);
      remaining.current = Math.max(0, deadline - performance.now());
    };
  }, [id, onDismiss, paused]);

  function dismiss() {
    if (focused && previousFocus.current?.isConnected) {
      previousFocus.current.focus();
    }
    onDismiss(id);
  }

  return (
    <div
      className="toast"
      data-paused={paused}
      style={
        {
          "--toast-duration": `${DISPLAY_MS}ms`,
          "--toast-remaining": stepProgress,
        } as CSSProperties
      }
      onMouseEnter={() => setHovered(true)}
      onMouseLeave={() => setHovered(false)}
      onFocus={(event) => {
        previousFocus.current =
          event.relatedTarget instanceof HTMLElement
            ? event.relatedTarget
            : null;
        setFocused(true);
      }}
      onBlur={() => setFocused(false)}
      onKeyDown={(event) => {
        if (event.key === "Escape") {
          event.preventDefault();
          event.stopPropagation();
          dismiss();
        }
      }}
    >
      <p aria-hidden="true">{message}</p>
      <button
        type="button"
        className="icon-button"
        aria-label={dismissLabel}
        title={dismissLabel}
        onClick={dismiss}
      >
        <Icon name="x" />
      </button>
      <div className="toast-track" aria-hidden="true">
        <div className="toast-countdown" />
      </div>
    </div>
  );
}
