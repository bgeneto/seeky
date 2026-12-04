import { useI18n } from "../i18n/I18nProvider";
import type { DownloadProgressView } from "./status.ts";

export function DownloadProgress({
  label,
  progress,
}: {
  label: string;
  progress: DownloadProgressView | null;
}) {
  const { i18n } = useI18n();
  const { t } = i18n;
  const percent = progress?.percent ?? null;
  const bytes =
    progress && percent !== null
      ? t("provisioning.download.progress", {
          received: i18n.bytes(progress.received),
          total: i18n.bytes(progress.total),
        })
      : null;
  const phase =
    percent === 100
      ? t("provisioning.download.state.finalizing")
      : percent === null
        ? t("provisioning.download.state.preparing")
        : t("provisioning.download.state.downloading");
  const percentage =
    percent === null ? null : i18n.number(percent / 100, { style: "percent" });

  return (
    <div className="download-progress">
      <div className="download-progress-caption">
        <span role="status">{phase}</span>
        {bytes !== null && (
          <span className="muted download-progress-count">
            {bytes} · {percentage}
          </span>
        )}
      </div>
      <div
        className="download-bar"
        role="progressbar"
        aria-label={label}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={percent ?? undefined}
        aria-valuetext={
          bytes === null ? phase : `${phase}: ${bytes} (${percentage})`
        }
      >
        <span style={{ width: percent === null ? undefined : `${percent}%` }} />
      </div>
    </div>
  );
}
