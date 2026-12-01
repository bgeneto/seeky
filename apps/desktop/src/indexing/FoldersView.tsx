// The Folders screen (SPEC-0014-R31-R36). It renders one `FoldersView`: every
// value, count, and state comes from the engine through the view model, and the
// component only chooses a localized message and dispatches an intent.
import { Icon } from "../components/Icon.tsx";
import { useI18n } from "../i18n/I18nProvider";
import type { MessageKey } from "../i18n/messages";
import { FirstRunPanel } from "../provisioning/FirstRunPanel.tsx";
import type { ProvisionView } from "../provisioning/status.ts";
import type { CoverageView } from "./status.ts";
import type { FoldersView } from "./folders.ts";

const SUPPORTED_TYPES: readonly [MessageKey, MessageKey][] = [
  ["folders.supported.pdf.label", "folders.supported.pdf"],
  ["folders.supported.docx.label", "folders.supported.docx"],
  ["folders.supported.xlsx.label", "folders.supported.xlsx"],
  ["folders.supported.pptx.label", "folders.supported.pptx"],
  ["folders.supported.text.label", "folders.supported.text"],
  ["folders.supported.html.label", "folders.supported.html"],
  ["folders.supported.code.label", "folders.supported.code"],
];

export type FoldersViewProps = {
  view: FoldersView;
  /** A reindex call is in flight (R35 pending state). */
  busy: boolean;
  onAdd(): void;
  onRemove(id: string): void;
  onToggleWatch(id: string): void;
  onReindexRoot(id: string): void;
  onReindexAll(): void;
  onCancel(): void;
  onPause(): void;
  onResume(): void;
  onFullSpeed(): void;
  /** Start the first-run default-set download (SPEC-0013 §5.1). */
  onApplyFirstRun(): void;
  /** Verify and repair corrupt or missing assets (SPEC-0014-R61). */
  onRepair?(): void;
};

function CoverageBlock({ coverage }: { coverage: CoverageView }) {
  const { i18n } = useI18n();
  const { t } = i18n;
  if (coverage.state === "unknown") return null;

  const counts =
    coverage.state !== "not_ready" &&
    coverage.total !== null &&
    coverage.embedded !== null
      ? t("folders.coverage.counts", {
          embedded: i18n.number(coverage.embedded),
          total: i18n.number(coverage.total),
        })
      : null;
  const percent =
    coverage.displayRatio !== null
      ? i18n.number(coverage.displayRatio, {
          style: "percent",
          maximumFractionDigits: 1,
        })
      : null;

  return (
    <div className="coverage-block">
      <div className="coverage-line">
        <span>{t("folders.coverage.label")}</span>
        <span className={`coverage-state ${coverage.state}`}>
          {t(coverage.stateKey)}
        </span>
        {percent !== null && (
          <span className="coverage-percent">{percent}</span>
        )}
        {coverage.barPercent !== null && (
          <span className="coverage-bar" aria-hidden="true">
            <span
              className="coverage-fill"
              style={{ width: `${coverage.barPercent}%` }}
            />
          </span>
        )}
      </div>
      {counts !== null && <span className="coverage-counts">{counts}</span>}
      {coverage.state === "not_ready" && (
        <p className="coverage-detail">
          {t("folders.coverage.notReadyDetail")}
        </p>
      )}
    </div>
  );
}

function AssetRows({
  provisioning,
  repairing,
  repairOutcome,
  onRepair,
}: {
  provisioning: ProvisionView;
  repairing: boolean;
  repairOutcome: FoldersView["repairOutcome"];
  onRepair?: () => void;
}) {
  const { i18n } = useI18n();
  const { t } = i18n;
  return (
    <div className="provision-panel">
      <div className="panel-heading">{t("provisioning.download.title")}</div>
      {provisioning.assets.map((asset) => (
        <div className="provision-asset" key={asset.id}>
          <div className="coverage-line">
            <span>{t(`provisioning.download.state.${asset.state}`)}</span>
            <span className="coverage-percent">
              {t("provisioning.download.progress", {
                received: i18n.bytes(asset.received),
                total: i18n.bytes(asset.total),
              })}
            </span>
            {asset.percent !== null && (
              <span className="coverage-bar" aria-hidden="true">
                <span
                  className="coverage-fill"
                  style={{ width: `${asset.percent}%` }}
                />
              </span>
            )}
          </div>
        </div>
      ))}
      {provisioning.failure && (
        <div className="provision-failure">
          <strong>{t("provisioning.error.title")}</strong>
          <p>{t(provisioning.failure.key)}</p>
          <p className="health-hint">{t("provisioning.error.nextStep")}</p>
          {onRepair && (
            <button
              className="secondary"
              type="button"
              onClick={onRepair}
              disabled={repairing}
            >
              {t(
                repairing
                  ? "provisioning.action.repairing"
                  : "provisioning.action.repair",
              )}
            </button>
          )}
        </div>
      )}
      {repairOutcome && repairOutcome.assets.length > 0 && (
        <div className="provision-repair-outcomes">
          {repairOutcome.assets.map((asset) => (
            <div className="provision-asset" key={asset.id}>
              <div className="coverage-line">
                <span>{asset.id}</span>
                <span>
                  {asset.status === "repaired"
                    ? t("provisioning.repair.repaired", {
                        files: asset.files ?? 0,
                        bytes: i18n.bytes(asset.bytes ?? 0),
                      })
                    : t(`provisioning.repair.${asset.status}`)}
                </span>
              </div>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

export function FoldersView({
  view,
  busy,
  onAdd,
  onRemove,
  onToggleWatch,
  onReindexRoot,
  onReindexAll,
  onCancel,
  onPause,
  onResume,
  onFullSpeed,
  onApplyFirstRun,
  onRepair,
}: FoldersViewProps) {
  const { i18n } = useI18n();
  const { t } = i18n;
  const governor = view.governor;

  return (
    <div className="page">
      <div className="page-head">
        <div>
          <div className="eyebrow">{t("folders.eyebrow")}</div>
          <h2>{t("folders.title")}</h2>
          <p>{t("folders.description")}</p>
        </div>
        <div className="root-actions">
          <button
            className="secondary"
            onClick={onReindexAll}
            disabled={busy || view.rows.length === 0}
          >
            {busy ? t("folders.reindex.pending") : t("folders.reindex.all")}
          </button>
          <button className="primary" onClick={onAdd}>
            <Icon name="folder" />
            {t("folders.action.add")}
          </button>
        </div>
      </div>

      <div className="root-list">
        {view.empty && (
          <div className="empty-state">
            <Icon name="folder" />
            <h3>{t("folders.empty.title")}</h3>
            <p>{t("folders.empty.body")}</p>
          </div>
        )}
        {view.rows.map((row) => (
          <div className="root-card" key={row.id}>
            <div className="root-icon">
              <Icon name="folder" />
            </div>
            <div className="root-body">
              <div className="root-title">{row.name}</div>
              <div className="root-path">{row.path}</div>
              <div className="root-meta">
                {t("folders.root.meta.documents", {
                  count: row.documents,
                })}{" "}
                ·{" "}
                {row.documents > 0
                  ? t("folders.root.status.indexed")
                  : t("folders.root.status.readyToIndex")}
              </div>
              <CoverageBlock coverage={row.coverage} />
            </div>
            <div className="root-actions">
              <button
                className={`watch-button ${row.watching ? "on" : ""}`}
                onClick={() => onToggleWatch(row.id)}
                aria-pressed={row.watching}
                title={t(row.watchActionKey)}
              >
                <span className="watch-dot" />
                {t(row.watchStateKey)}
              </button>
              <button
                className="secondary"
                onClick={() => onReindexRoot(row.id)}
                disabled={busy}
              >
                {t(row.indexActionKey)}
              </button>
              <button
                className="icon-button"
                onClick={() => onRemove(row.id)}
                aria-label={t("folders.root.action.remove")}
              >
                <Icon name="x" />
              </button>
            </div>
          </div>
        ))}
      </div>

      <div className="health-panel">
        <div className="health-heading">
          <div>
            <div className="panel-heading">{t("folders.governor.title")}</div>
            <p>{t("folders.governor.description")}</p>
          </div>
          <div className="health-actions">
            <span className="health-state">{t(governor.modeKey)}</span>
            {governor.canPause && (
              <button className="ghost-button" onClick={onPause}>
                {t("folders.governor.action.pause")}
              </button>
            )}
            {governor.canResume && (
              <button className="ghost-button" onClick={onResume}>
                {t("folders.governor.action.resume")}
              </button>
            )}
            {governor.fullSpeedOffered && (
              <button
                className="ghost-button"
                onClick={onFullSpeed}
                aria-pressed={governor.fullSpeedActive}
                disabled={governor.fullSpeedActive}
              >
                {t("folders.governor.action.fullSpeed")}
              </button>
            )}
          </div>
        </div>

        {governor.batteryNoteKey && (
          <p className="health-hint">{t(governor.batteryNoteKey)}</p>
        )}
        <p className="health-hint">
          {t("folders.governor.note.fullSpeedTemporary")}
        </p>

        <div className="lane-grid">
          {governor.lanes.map((lane) => (
            <div className="lane-cell" key={lane.lane}>
              <span className="lane-label">{t(lane.labelKey)}</span>
              <strong className="lane-counts">
                {t("folders.lane.counts", {
                  pending: lane.pending,
                  inFlight: lane.inFlight,
                  failed: lane.failed,
                })}
              </strong>
              <span className="lane-throughput">
                {t("folders.lane.throughput", {
                  rate: i18n.number(lane.throughputPerSecond, {
                    maximumFractionDigits: 1,
                  }),
                })}
              </span>
              {lane.pausedKey && (
                <span className="lane-paused">{t(lane.pausedKey)}</span>
              )}
            </div>
          ))}
        </div>

        <div className="health-grid">
          <div>
            <span>{t("folders.governor.reconcile")}</span>
            <strong>
              {t(governor.reconcile.key, {
                scanned: i18n.number(governor.reconcile.scanned ?? 0),
              })}
            </strong>
          </div>
        </div>
      </div>

      <div className="type-panel">
        <div className="panel-heading">{t("provisioning.status.title")}</div>
        <div className="capability-grid">
          {view.capabilities.rows.map((row) => (
            <div className="type-chip" key={row.kind}>
              <strong>{t(row.labelKey)}</strong>
              <span>{t(row.stateKey)}</span>
            </div>
          ))}
        </div>
        {view.capabilities.firstRunKey && (
          <p className="health-hint">{t(view.capabilities.firstRunKey)}</p>
        )}
        {!view.capabilities.firstRun && view.search.noteKey && (
          <p className="health-hint">{t(view.search.noteKey)}</p>
        )}
      </div>

      {view.firstRun && (
        <FirstRunPanel view={view.firstRun} onApply={onApplyFirstRun} />
      )}

      {(view.provisioning.assets.length > 0 ||
        view.provisioning.failure ||
        (view.repairOutcome && view.repairOutcome.assets.length > 0)) && (
        <AssetRows
          provisioning={view.provisioning}
          repairing={view.repairing}
          repairOutcome={view.repairOutcome}
          onRepair={onRepair}
        />
      )}

      <div className="health-panel">
        <div className="health-heading">
          <div>
            <div className="panel-heading">{t("folders.health.title")}</div>
          </div>
          <div className="health-actions">
            {view.health.indexing && (
              <button className="ghost-button" onClick={onCancel}>
                {t("folders.health.action.cancel")}
              </button>
            )}
            <span
              className={`health-state ${view.health.indexing ? "busy" : ""}`}
            >
              {t(view.health.stateKey)}
            </span>
          </div>
        </div>
        <div className="health-grid">
          <div>
            <span>{t("folders.health.pending")}</span>
            <strong>{i18n.number(view.health.pending)}</strong>
          </div>
          <div>
            <span>{t("folders.health.skipped")}</span>
            <strong>{i18n.number(view.health.skipped)}</strong>
          </div>
          <div>
            <span>{t("folders.health.errors")}</span>
            <strong>{i18n.number(view.health.errors)}</strong>
          </div>
          <div>
            <span>{t("folders.health.lastIndexed")}</span>
            <strong>
              {view.health.lastIndexedAt === null
                ? t("common.time.never")
                : i18n.dateTime(view.health.lastIndexedAt)}
            </strong>
          </div>
          <div>
            <span>{t("folders.health.issues")}</span>
            <strong>
              {t("folders.health.extractionIssues", {
                count: view.health.extractionIssues,
              })}
            </strong>
          </div>
        </div>
        {view.health.indexing && view.progress && (
          <div className="health-current">
            {t(view.progress.phaseKey)}
            {view.progress.percent !== null && (
              <span className="coverage-bar" aria-hidden="true">
                <span
                  className="coverage-fill"
                  style={{ width: `${view.progress.percent}%` }}
                />
              </span>
            )}
          </div>
        )}
        {view.health.hasRecordedError && (
          <div className="health-error">{t("folders.health.lastError")}</div>
        )}
        <p className="health-hint">{t("folders.health.hint")}</p>
      </div>

      <div className="type-panel">
        <div className="panel-heading">{t("folders.supported.title")}</div>
        <div className="type-grid">
          {SUPPORTED_TYPES.map(([label, detail]) => (
            <div className="type-chip" key={label}>
              <strong>{t(label)}</strong>
              <span>{t(detail)}</span>
            </div>
          ))}
        </div>
      </div>

      <div className="callout">
        <Icon name="database" />
        <div>
          <strong>{t("folders.how.title")}</strong>
          <p>{t("folders.how.body")}</p>
        </div>
      </div>
    </div>
  );
}
