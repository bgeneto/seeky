// The compact setup card the Folders screen shows while the first-run set is
// missing (SPEC-0013 §5.1, R6, R43; ADR-0018): one sentence, one button, one
// progress bar. The components and their licences stay one click away in a
// disclosure. It never blocks and never hides the screen.
import { useI18n } from "../i18n/I18nProvider";
import type { DownloadView } from "../onboarding/onboarding.ts";
import type { FirstRunPlanView } from "./first-run.ts";

export type FirstRunPanelProps = {
  plan: FirstRunPlanView | null;
  download: DownloadView;
  onApply(): void;
};

export function FirstRunPanel({ plan, download, onApply }: FirstRunPanelProps) {
  const { i18n } = useI18n();
  const { t } = i18n;

  return (
    <div className="setup-card">
      <div className="setup-card-main">
        <div>
          <strong>{t("provisioning.firstRun.title")}</strong>
          {plan !== null && (
            <p className="muted">{t("provisioning.firstRun.optional")}</p>
          )}
          <p className="muted">
            {download.busy && download.percent !== null
              ? t("search.tour.download.progress", {
                  received: i18n.bytes(download.received),
                  total: i18n.bytes(download.total),
                })
              : plan !== null
                ? t("provisioning.firstRun.total", {
                    count: plan.downloadCount,
                    size: i18n.bytes(plan.downloadBytes),
                  })
                : t("provisioning.firstRun.note")}
          </p>
        </div>
        <button
          type="button"
          className="secondary"
          onClick={onApply}
          disabled={download.busy || plan === null || plan.complete}
        >
          {download.busy
            ? t("provisioning.firstRun.applying")
            : t("provisioning.firstRun.action")}
        </button>
      </div>
      {download.busy && (
        <div
          className="download-bar"
          role="progressbar"
          aria-label={t("provisioning.firstRun.title")}
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={download.percent ?? 0}
        >
          <span style={{ width: `${download.percent ?? 0}%` }} />
        </div>
      )}
      {download.errorKey !== null && (
        <div className="provision-failure">
          <strong>{t("provisioning.error.title")}</strong>
          <p>{t(download.errorKey)}</p>
          <p className="health-hint">{t("provisioning.error.nextStep")}</p>
        </div>
      )}
      {plan !== null && (
        <details className="setup-details">
          <summary>{t("provisioning.firstRun.details")}</summary>
          <ul>
            {plan.rows.map((asset) => (
              <li key={asset.id}>
                <span>{t(asset.classKey)}</span>
                <span className="muted">
                  {t("provisioning.firstRun.licence", { spdx: asset.spdx })}
                </span>
                <span className="muted">{i18n.bytes(asset.bytes)}</span>
                <span className={asset.installed ? "ready" : "muted"}>
                  {asset.installed
                    ? t("provisioning.firstRun.installed")
                    : t("provisioning.firstRun.missing")}
                </span>
              </li>
            ))}
          </ul>
        </details>
      )}
    </div>
  );
}
