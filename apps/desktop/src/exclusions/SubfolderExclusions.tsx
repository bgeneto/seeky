// "Ignored subfolders" of one folder in Local Files (SPEC-0014 R128, ADR-0101).
import { useRef, useState } from "react";
import { ConfirmDialog } from "../components/ConfirmDialog.tsx";
import { Icon } from "../components/Icon.tsx";
import { useI18n } from "../i18n/I18nProvider";
import type { ExclusionChange } from "../api/types.ts";
import { folderExclusions, type ExclusionsController } from "./controller.ts";
import { ExclusionFeedback } from "./ExclusionFeedback.tsx";
import { useExclusionsState } from "./useExclusions.ts";

export function SubfolderExclusions({
  controller,
  rootId,
  folder,
  path,
  onPick,
}: {
  controller: ExclusionsController;
  rootId: string;
  /** The display name of the folder. */
  folder: string;
  /** Its display path, which decides the separator of the entries. */
  path: string;
  onPick(): Promise<string | null>;
}) {
  const { i18n } = useI18n();
  const { t } = i18n;
  const state = useExclusionsState(controller);
  const summary = useRef<HTMLElement>(null);
  const trigger = useRef<HTMLButtonElement | null>(null);
  /** The entry whose removal waits for the user's answer. */
  const [removing, setRemoving] = useState<string | null>(null);

  const list = folderExclusions(state, rootId);
  const count = list?.subfolders.length ?? 0;
  const separator = path.includes("\\") ? "\\" : "/";
  const shownAs = (subfolder: string) => subfolder.split("/").join(separator);
  const pathOf = (subfolder: string) =>
    `${path.endsWith(separator) ? path : path + separator}${shownAs(subfolder)}`;

  function propose(button: HTMLButtonElement, change: ExclusionChange) {
    trigger.current = button;
    void controller.propose(change).then((saved) => {
      // The control that was used can go away with its entry.
      if (saved && !button.isConnected) summary.current?.focus();
    });
  }

  async function add(button: HTMLButtonElement) {
    if (state.busy) return;
    const picked = await onPick().catch(() => null);
    if (picked === null) return;
    propose(button, { kind: "add_subfolder", root_id: rootId, path: picked });
  }

  return (
    <>
      <details className="exclusions types-disclosure">
        <summary ref={summary}>
          {t("folders.exclusions.title")}
          {count > 0 && ` (${i18n.number(count)})`}
        </summary>
        <p className="health-hint">{t("folders.exclusions.description")}</p>
        {state.loadError !== null && (
          <p className="diagnostics-error" role="alert">
            {t(state.loadError)}
          </p>
        )}
        {count > 0 && (
          <ul
            className="exclusion-list"
            aria-label={t("folders.exclusions.list", { folder })}
          >
            {list?.subfolders.map((subfolder) => {
              const shown = shownAs(subfolder);
              const label = t("folders.exclusions.remove", {
                subfolder: shown,
              });
              return (
                <li key={subfolder}>
                  <Icon name="folder" />
                  <span>{shown}</span>
                  <button
                    type="button"
                    className="icon-button"
                    aria-disabled={state.busy}
                    aria-label={label}
                    title={label}
                    onClick={(event) => {
                      if (state.busy) return;
                      trigger.current = event.currentTarget;
                      setRemoving(subfolder);
                    }}
                  >
                    <Icon name="x" />
                  </button>
                </li>
              );
            })}
          </ul>
        )}
        {list !== null && !list.unreadable && (
          <button
            type="button"
            className="secondary"
            aria-disabled={state.busy}
            onClick={(event) => void add(event.currentTarget)}
          >
            {t("folders.exclusions.add")}
          </button>
        )}
      </details>
      {list?.unreadable && (
        <div className="exclusion-refused" role="alert">
          <p>{t("folders.exclusions.unreadable")}</p>
          <button
            type="button"
            className="secondary"
            aria-disabled={state.busy}
            onClick={(event) =>
              propose(event.currentTarget, {
                kind: "clear_subfolders",
                root_id: rootId,
              })
            }
          >
            {t("folders.exclusions.startOver")}
          </button>
        </div>
      )}
      {removing !== null && (
        <ConfirmDialog
          id="exclusions-stop"
          title={t("folders.exclusions.stop.title", {
            subfolder: shownAs(removing),
          })}
          body={t("folders.exclusions.stop.body", { path: pathOf(removing) })}
          confirmLabel={t("folders.exclusions.stop.confirm")}
          cancelLabel={t("folders.exclusions.stop.cancel")}
          onCancel={() => {
            setRemoving(null);
            trigger.current?.focus();
          }}
          onConfirm={() => {
            setRemoving(null);
            void controller.propose({
              kind: "remove_subfolder",
              root_id: rootId,
              subfolder: removing,
            });
            // The entry and its button go away.
            summary.current?.focus();
          }}
        />
      )}
      <ExclusionFeedback
        controller={controller}
        state={state}
        scope={rootId}
        onClosed={(confirmed) =>
          (confirmed ? summary : trigger).current?.focus()
        }
      />
    </>
  );
}
