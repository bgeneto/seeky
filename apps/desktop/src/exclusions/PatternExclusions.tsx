// "Ignore by name" in Settings (SPEC-0014 R129, ADR-0101): one pattern per line
// for all folders, saved by an explicit action.
import { useEffect, useRef, useState } from "react";
import { useI18n } from "../i18n/I18nProvider";
import type { MessageKey } from "../i18n/messages.ts";
import { PATTERNS_SCOPE, type ExclusionsController } from "./controller.ts";
import { ExclusionFeedback } from "./ExclusionFeedback.tsx";
import { useExclusionsState } from "./useExclusions.ts";

/** Pattern syntax is data, the same in every language. */
const EXAMPLES: readonly [string, MessageKey][] = [
  ["backup/", "settings.indexing.ignore.example.folder"],
  ["*draft*", "settings.indexing.ignore.example.name"],
  ["/Photos/2019/", "settings.indexing.ignore.example.top"],
];

export function PatternExclusions({
  controller,
}: {
  controller: ExclusionsController;
}) {
  const { t } = useI18n().i18n;
  const state = useExclusionsState(controller);
  // What the user typed; null shows the saved list.
  const [draft, setDraft] = useState<string | null>(null);
  const save = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    void controller.load();
    return () => controller.cancel();
  }, [controller]);

  const loaded = state.exclusions;
  const unreadable = loaded?.patterns_unreadable ?? false;
  const saved = loaded?.patterns.join("\n") ?? "";
  const text = draft ?? saved;
  const changed = unreadable || text !== saved;
  const outcome =
    state.outcome?.scope === PATTERNS_SCOPE ? state.outcome : null;

  // Once saved, the field shows the list as the engine keeps it.
  useEffect(() => {
    if (outcome?.saved) setDraft(null);
  }, [outcome]);

  return (
    <div className="exclusion-patterns">
      <label htmlFor="ignore-patterns" className="setting-row-label">
        {t("settings.indexing.ignore.label")}
      </label>
      <div id="ignore-patterns-hint">
        <p>{t("settings.indexing.ignore.effect")}</p>
        <ul>
          {EXAMPLES.map(([pattern, meaning]) => (
            <li key={pattern}>
              <code>{pattern}</code> {t(meaning)}
            </li>
          ))}
        </ul>
      </div>
      {state.loadError !== null && (
        <p className="diagnostics-error" role="alert">
          {t(state.loadError)}
        </p>
      )}
      {unreadable && (
        <p className="diagnostics-error" role="alert">
          {t("settings.indexing.ignore.unreadable")}
        </p>
      )}
      <textarea
        id="ignore-patterns"
        rows={6}
        spellCheck={false}
        autoCapitalize="off"
        autoCorrect="off"
        aria-describedby="ignore-patterns-hint"
        disabled={loaded === null}
        readOnly={state.busy}
        value={text}
        onChange={(event) => setDraft(event.currentTarget.value)}
      />
      <div className="exclusion-actions">
        <button
          ref={save}
          type="button"
          className="secondary"
          aria-disabled={state.busy || !changed}
          disabled={loaded === null}
          onClick={() => {
            if (!changed) return;
            void controller.propose({
              kind: "patterns",
              patterns: text.split("\n"),
            });
          }}
        >
          {t("settings.indexing.ignore.save")}
        </button>
        <span role="status">
          {outcome?.saved && !changed && t("settings.indexing.ignore.saved")}
        </span>
      </div>
      <ExclusionFeedback
        controller={controller}
        state={state}
        scope={PATTERNS_SCOPE}
        onClosed={() => save.current?.focus()}
      />
    </div>
  );
}
