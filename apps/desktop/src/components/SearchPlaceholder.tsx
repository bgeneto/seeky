// The main search field's animated hint (SPEC-0014 §4.7). It types and
// deletes the same examples the welcome tour shows, so the two surfaces cannot
// drift. This is decoration only: the text is aria-hidden, never interactive,
// and never starts or changes a search. The input keeps its own placeholder
// attribute for assistive technology and the stable test contract.
import { useEffect, useMemo, useRef, useState } from "react";
import { useI18n } from "../i18n/I18nProvider";
import { SEARCH_TIPS } from "../onboarding/onboarding.ts";

/** How long one typed character stays pending. */
export const GHOST_TYPE_MS = 55;
/** How long a complete example stays visible. */
export const GHOST_HOLD_MS = 2600;
/** How long each deleted character stays pending. */
export const GHOST_DELETE_MS = 24;
/** The empty pause between one example and the next. */
export const GHOST_GAP_MS = 520;

type Phase = "typing" | "holding" | "deleting";

/** Whether the user asked the platform to reduce motion. */
function usePrefersReducedMotion(): boolean {
  const [reduced, setReduced] = useState(() => {
    if (typeof window === "undefined" || !window.matchMedia) return false;
    return window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  });

  useEffect(() => {
    if (typeof window === "undefined" || !window.matchMedia) return;
    const query = window.matchMedia("(prefers-reduced-motion: reduce)");
    const update = () => setReduced(query.matches);
    update();
    // Older webviews may only have the deprecated listener API.
    if (query.addEventListener) {
      query.addEventListener("change", update);
      return () => query.removeEventListener("change", update);
    }
    query.addListener(update);
    return () => query.removeListener(update);
  }, []);

  return reduced;
}

export function SearchPlaceholder({ active }: { active: boolean }) {
  const { i18n } = useI18n();
  const { t } = i18n;
  const valueRef = useRef<HTMLSpanElement>(null);
  const reduced = usePrefersReducedMotion();
  const tips = useMemo(() => SEARCH_TIPS.map((tip) => t(tip.example)), [t]);

  useEffect(() => {
    const node = valueRef.current;
    if (!node || !active) return;
    node.textContent = "";
    if (reduced) {
      node.textContent = tips[0] ?? "";
      return;
    }
    if (tips.length === 0) return;

    let tip = 0;
    let shown = 0;
    let phase: Phase = "typing";
    let timer: ReturnType<typeof setTimeout> | undefined;
    let cancelled = false;

    // The text is written directly: this runs several times a second and is
    // purely decorative, so it should not re-render the search surface.
    const step = () => {
      if (cancelled) return;
      const chars = Array.from(tips[tip % tips.length]);
      let delay: number;
      if (phase === "typing") {
        if (shown < chars.length) {
          shown += 1;
          node.textContent = chars.slice(0, shown).join("");
          delay = GHOST_TYPE_MS;
        } else {
          phase = "holding";
          delay = GHOST_HOLD_MS;
        }
      } else if (phase === "holding") {
        phase = "deleting";
        delay = GHOST_DELETE_MS;
      } else if (shown > 0) {
        shown -= 1;
        node.textContent = chars.slice(0, shown).join("");
        delay = GHOST_DELETE_MS;
      } else {
        tip += 1;
        phase = "typing";
        delay = GHOST_GAP_MS;
      }
      timer = globalThis.setTimeout(step, delay);
    };

    timer = globalThis.setTimeout(step, GHOST_TYPE_MS);
    return () => {
      cancelled = true;
      if (timer !== undefined) globalThis.clearTimeout(timer);
    };
  }, [active, reduced, tips]);

  if (!active) return null;
  return (
    <span className="search-ghost" aria-hidden="true">
      <span className="search-ghost-prefix">
        {t("search.input.examplePrefix")}
      </span>
      <span className="search-ghost-value" ref={valueRef} />
      <span className="search-ghost-caret" />
    </span>
  );
}
