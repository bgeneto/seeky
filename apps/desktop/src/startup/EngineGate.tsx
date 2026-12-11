import { useEffect, useState, type ReactNode } from "react";
import { useI18n } from "../i18n/I18nProvider";
import { nextStartupPhase, type StartupPhase } from "./startup";

/** The two commands the startup surface needs: no engine state in between. */
export interface StartupApi {
  awaitEngineReady(): Promise<void>;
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
  const [phase, setPhase] = useState<StartupPhase>("starting");

  useEffect(() => {
    let active = true;
    const settle = (event: "ready" | "failed") => {
      if (active) setPhase((current) => nextStartupPhase(current, event));
    };
    void api.awaitEngineReady().then(
      () => settle("ready"),
      () => settle("failed"),
    );
    return () => {
      active = false;
    };
  }, [api]);

  if (phase === "ready") return <>{children}</>;

  return (
    <main className="startup-splash" aria-busy={phase === "starting"}>
      <div className="brand">
        <span className="brand-name">
          Seeky<span className="brand-dot">.</span>
        </span>
      </div>
      {phase === "starting" ? (
        <div className="startup-status" role="status">
          <span className="spinner" aria-hidden="true" />
          <span>{i18n.t("startup.loading")}</span>
        </div>
      ) : (
        <div className="startup-error" role="alert">
          <p className="startup-error-title">{i18n.t("startup.failed")}</p>
          <p className="startup-status">{i18n.t("startup.failedHint")}</p>
          {api.openLogsFolder !== undefined ? (
            <button
              type="button"
              className="secondary"
              onClick={() => void api.openLogsFolder?.()}
            >
              {i18n.t("settings.logs.openFolder")}
            </button>
          ) : null}
        </div>
      )}
    </main>
  );
}
