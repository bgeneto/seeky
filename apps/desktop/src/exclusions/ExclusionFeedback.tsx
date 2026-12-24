// What both exclusion controls show after an action (SPEC-0014 R128, R129): the
// refused entries with their reasons, an error, and the confirmation that names
// the files that would leave the index.
import { ConfirmDialog } from "../components/ConfirmDialog.tsx";
import { useI18n } from "../i18n/I18nProvider";
import { cleanPath } from "../lib/paths.ts";
import {
  REFUSAL_KEYS,
  scopeOf,
  type ExclusionsController,
  type ExclusionScope,
  type ExclusionsState,
} from "./controller.ts";

export function ExclusionFeedback({
  controller,
  state,
  scope,
  onClosed,
}: {
  controller: ExclusionsController;
  state: ExclusionsState;
  scope: ExclusionScope;
  /** The dialog has gone away; the caller puts the focus back. */
  onClosed(confirmed: boolean): void;
}) {
  const { i18n } = useI18n();
  const { t } = i18n;
  const outcome = state.outcome?.scope === scope ? state.outcome : null;
  const pending =
    state.pending !== null && scopeOf(state.pending.change) === scope
      ? state.pending
      : null;
  const more =
    pending === null
      ? 0
      : pending.preview.files - pending.preview.examples.length;

  return (
    <>
      {outcome !== null && outcome.refused.length > 0 && (
        <div className="exclusion-refused" role="alert">
          <p>{t("folders.exclusions.refused.title")}</p>
          <ul>
            {outcome.refused.map((refused, index) => (
              <li key={index}>
                <code>{cleanPath(refused.text)}</code>{" "}
                {t(REFUSAL_KEYS[refused.reason])}
              </li>
            ))}
          </ul>
        </div>
      )}
      {outcome !== null && outcome.error !== null && (
        <p className="diagnostics-error" role="alert">
          {t(outcome.error)}
        </p>
      )}
      {pending !== null && (
        <ConfirmDialog
          id="exclusions-confirm"
          title={t("folders.exclusions.confirm.title", {
            count: pending.preview.files,
          })}
          body={t("folders.exclusions.confirm.body")}
          confirmLabel={t("folders.exclusions.confirm.confirm")}
          cancelLabel={t("folders.exclusions.confirm.cancel")}
          onCancel={() => {
            controller.cancel();
            onClosed(false);
          }}
          onConfirm={() => {
            void controller.confirm();
            onClosed(true);
          }}
        >
          <ul className="exclusion-examples">
            {pending.preview.examples.map((path) => (
              <li key={path}>{cleanPath(path)}</li>
            ))}
            {more > 0 && (
              <li>{t("folders.exclusions.confirm.more", { count: more })}</li>
            )}
          </ul>
        </ConfirmDialog>
      )}
    </>
  );
}
