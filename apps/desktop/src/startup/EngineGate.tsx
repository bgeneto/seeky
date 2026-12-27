import { useEffect, useReducer, useRef, useState, type ReactNode } from "react";
import { ConfirmDialog } from "../components/ConfirmDialog.tsx";
import { useI18n } from "../i18n/I18nProvider";
import {
  INITIAL_STARTUP,
  nextStartup,
  rebuildDialogView,
  refusalKey,
} from "./startup";

/** The commands the startup surface needs: no engine state in between. */
export interface StartupApi {
  awaitEngineReady(): Promise<void>;
  rebuildDamagedIndex(withoutFolders: boolean): Promise<void>;
  openLogsFolder?(): Promise<void>;
}

export interface EngineGateProps {
  api: StartupApi;
  children: ReactNode;
}

/**
 * ADR-0095: render the startup surface immediately and mount the application
 * only after the shell reports that the engine is ready. The window is already
 * visible at this point (SPEC-0014-R13): the gate never controls `show()`.
 */
export function EngineGate({ api, children }: EngineGateProps) {
  const { i18n } = useI18n();
  const [state, dispatch] = useReducer(nextStartup, INITIAL_STARTUP);
  const rebuildRef = useRef<HTMLButtonElement>(null);

  // How often a rebuild has answered: each answer asks the gate again.
  const [rebuilds, setRebuilds] = useState(0);

  useEffect(() => {
    let active = true;
    void api.awaitEngineReady().then(
      () => {
        if (active) dispatch({ type: "opened" });
      },
      (error: unknown) => {
        if (active) dispatch({ type: "open-failed", error });
      },
    );
    return () => {
      active = false;
    };
  }, [api, rebuilds]);

  if (state.phase === "ready") return <>{children}</>;

  const dialog = rebuildDialogView(state);
  const refusal = refusalKey(state);
  const logsButton =
    api.openLogsFolder !== undefined ? (
      <button
        type="button"
        className="secondary"
        onClick={() => void api.openLogsFolder?.()}
      >
        {i18n.t("settings.logs.openFolder")}
      </button>
    ) : null;

  // The gate has the folders as they are read after a refusal, so it is asked
  // again whatever the rebuild answered.
  const rebuild = (withoutFolders: boolean) => {
    dispatch({ type: "rebuild-started" });
    void api
      .rebuildDamagedIndex(withoutFolders)
      .catch((error: unknown) => dispatch({ type: "rebuild-refused", error }))
      .then(() => setRebuilds((count) => count + 1));
  };

  return (
    <main className="startup-splash" aria-busy={state.phase === "starting"}>
      <div className="brand">
        <span className="brand-name">
          Seeky<span className="brand-dot">.</span>
        </span>
      </div>
      {state.phase === "starting" ? (
        <div className="startup-status" role="status">
          <span className="spinner" aria-hidden="true" />
          <span>
            {i18n.t(
              state.rebuilding ? "startup.rebuild.progress" : "startup.loading",
            )}
          </span>
        </div>
      ) : state.damage !== null ? (
        <div className="startup-error" role="alert">
          <p className="startup-error-title">
            {i18n.t("startup.damaged.title")}
          </p>
          <p className="startup-status">{i18n.t("startup.damaged.body")}</p>
          {refusal !== null ? (
            <p className="diagnostics-error">{i18n.t(refusal)}</p>
          ) : null}
          <div className="startup-actions">
            <button
              ref={rebuildRef}
              type="button"
              className="primary"
              onClick={() => dispatch({ type: "rebuild-asked" })}
            >
              {i18n.t("startup.damaged.rebuild")}
            </button>
            {logsButton}
          </div>
        </div>
      ) : (
        <div className="startup-error" role="alert">
          <p className="startup-error-title">{i18n.t("startup.failed")}</p>
          <p className="startup-status">{i18n.t("startup.failedHint")}</p>
          {logsButton}
        </div>
      )}
      {dialog !== null ? (
        <ConfirmDialog
          id="rebuild-index"
          title={i18n.t("startup.rebuild.title")}
          body={i18n.t(dialog.bodyKey)}
          confirmLabel={i18n.t("startup.rebuild.confirm")}
          cancelLabel={i18n.t("startup.rebuild.cancel")}
          onConfirm={() => rebuild(dialog.withoutFolders)}
          onCancel={() => {
            dispatch({ type: "rebuild-cancelled" });
            rebuildRef.current?.focus();
          }}
        >
          {!dialog.withoutFolders ? (
            <ul className="exclusion-examples">
              {dialog.folders.length === 0 ? (
                <li>{i18n.t("startup.rebuild.noFolders")}</li>
              ) : null}
              {dialog.folders.map((folder) => (
                <li key={folder}>{folder}</li>
              ))}
              {dialog.more > 0 ? (
                <li>
                  {i18n.t("startup.rebuild.more", { count: dialog.more })}
                </li>
              ) : null}
            </ul>
          ) : null}
          <p>{i18n.t("startup.rebuild.advice")}</p>
        </ConfirmDialog>
      ) : null}
    </main>
  );
}
