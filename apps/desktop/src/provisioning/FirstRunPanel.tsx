// The first-run plan panel the Folders screen shows (SPEC-0013 §5.1, R6, R43;
// ADR-0018). It renders the view model and dispatches one intent: start the
// download. It never blocks, never hides the screen, and never computes a size.
// It reuses the existing panel classes, so both themes style it unchanged.
import { useI18n } from "../i18n/I18nProvider";
import type { FirstRunView } from "./first-run.ts";

export type FirstRunPanelProps = {
  view: FirstRunView;
  onApply(): void;
};

export function FirstRunPanel({ view, onApply }: FirstRunPanelProps) {
  const { i18n } = useI18n();
  const { t } = i18n;
  const plan = view.plan;

  return (
    <div className="provision-panel">
      <div className="panel-heading">{t("provisioning.firstRun.title")}</div>
      <p className="health-hint">{t("provisioning.firstRun.description")}</p>

      {plan !== null && (
        <>
          <span className="coverage-counts">
            {plan.complete
              ? t("provisioning.firstRun.complete")
              : t("provisioning.firstRun.total", {
                  count: plan.downloadCount,
                  size: i18n.bytes(plan.downloadBytes),
                })}
          </span>
          {plan.rows.map((asset) => (
            <div className="provision-asset" key={asset.id}>
              <div className="coverage-line">
                <span>{t(asset.classKey)}</span>
                <span className="coverage-percent">
                  {t("provisioning.firstRun.licence", { spdx: asset.spdx })}
                </span>
                <span className="coverage-percent">
                  {i18n.bytes(asset.bytes)}
                </span>
                <span
                  className={`coverage-state ${asset.installed ? "ready" : ""}`}
                >
                  {asset.installed
                    ? t("provisioning.firstRun.installed")
                    : t("provisioning.firstRun.missing")}
                </span>
              </div>
            </div>
          ))}
        </>
      )}

      {view.errorKey !== null && (
        <div className="provision-failure">
          <strong>{t("provisioning.error.title")}</strong>
          <p>{t(view.errorKey)}</p>
          <p className="health-hint">{t("provisioning.error.nextStep")}</p>
        </div>
      )}

      <div className="root-actions">
        <button className="primary" onClick={onApply} disabled={view.disabled}>
          {view.busy ? t("provisioning.firstRun.applying") : t(view.actionKey)}
        </button>
      </div>
      <p className="health-hint">{t("provisioning.firstRun.note")}</p>
    </div>
  );
}
