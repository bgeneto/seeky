// The Folders screen (SPEC-0014-R31-R36). It renders one `FoldersView`: every
// value, count, and state comes from the engine through the view model, and the
// component only chooses a localized message and dispatches an intent.
import { useEffect, useRef, useState } from "react";
import { ConfirmDialog } from "../components/ConfirmDialog.tsx";
import { Icon } from "../components/Icon.tsx";
import { useI18n } from "../i18n/I18nProvider";
import type { MessageKey } from "../i18n/messages";
import type { ExclusionsController } from "../exclusions/controller.ts";
import { SubfolderExclusions } from "../exclusions/SubfolderExclusions.tsx";
import { FirstRunPanel } from "../provisioning/FirstRunPanel.tsx";
import { DownloadProgress } from "../provisioning/DownloadProgress.tsx";
import {
  downloadProgress,
  type DownloadProgressView,
} from "../provisioning/status.ts";
import { downloadView } from "../onboarding/onboarding.ts";
import { etaText } from "./eta.ts";
import {
  laneActivityText,
  notReadyHint,
  type CoverageView,
  type NotReadyHint,
} from "./status.ts";
import type { FoldersView } from "./folders.ts";

const SUPPORTED_TYPES: readonly [MessageKey, MessageKey][] = [
  ["folders.supported.pdf.label", "folders.supported.pdf"],
  ["folders.supported.documents.label", "folders.supported.documents"],
  ["folders.supported.spreadsheets.label", "folders.supported.spreadsheets"],
  ["folders.supported.presentations.label", "folders.supported.presentations"],
  ["folders.supported.images.label", "folders.supported.images"],
  ["folders.supported.email.label", "folders.supported.email"],
  ["folders.supported.text.label", "folders.supported.text"],
  ["folders.supported.markup.label", "folders.supported.markup"],
  ["folders.supported.structured.label", "folders.supported.structured"],
  ["folders.supported.code.label", "folders.supported.code"],
];

export type FoldersViewProps = {
  view: FoldersView;
  /** A reindex call is in flight (R35 pending state). */
  busy: boolean;
  onAdd(): void;
  onRemove(id: string): void;
  onToggleWatch(id: string): void;
  /** Retry live updates for a root with a watcher issue (`set_root_watching(id, true)`). */
  onRetryWatch?(id: string): void;
  onReindexRoot(id: string): void;
  onReindexAll(): void;
  onPause(): void;
  onResume(): void;
  /** The Full speed toggle: on from another mode, off while it runs. */
  onFullSpeed(): void;
  /** Start the first-run default-set download (SPEC-0013 §5.1). */
  onApplyFirstRun(): void;
  /** Verify and repair corrupt or missing assets (SPEC-0014-R61). */
  onRepair?(): void;
  onIndexDiagnostics?(): void;
  /** Ignored subfolders (R128); absent hides the control. */
  exclusions?: ExclusionsController;
  /** The folder dialog, opened at `startAt`; null when it was cancelled. */
  onPickSubfolder?(startAt: string): Promise<string | null>;
};

function CoverageBlock({
  coverage,
  hint,
  onDownload,
}: {
  coverage: CoverageView;
  hint: NotReadyHint;
  onDownload?: () => void;
}) {
  const { i18n } = useI18n();
  const { t } = i18n;
  if (coverage.state === "unknown") return null;

  const counts =
    coverage.state !== "counting" &&
    coverage.state !== "not_ready" &&
    coverage.state !== "not_indexed" &&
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
        {counts !== null && <span className="coverage-counts">{counts}</span>}
        {/* The percentage is the number the user asks for, so it stays on
            every measurable row, complete or not. The adjective is only
            useful while something is still missing. */}
        {coverage.state !== "complete" && (
          <span className={`coverage-state ${coverage.state}`}>
            {t(coverage.stateKey)}
          </span>
        )}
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
      {coverage.state === "not_ready" && (
        <div className="coverage-detail-line">
          <p className="coverage-detail">{t(hint.detailKey)}</p>
          {hint.offerDownload && onDownload && (
            <button
              type="button"
              className="ghost-button coverage-download"
              onClick={onDownload}
            >
              {t("folders.coverage.download")}
            </button>
          )}
        </div>
      )}
    </div>
  );
}

// Asset repair (SPEC-0014-R61): offered beside a provisioning failure, with
// the per-asset outcome after it ran.
function RepairPanel({
  failureKey,
  repairing,
  progress,
  repairOutcome,
  onRepair,
}: {
  failureKey: MessageKey | null;
  repairing: boolean;
  progress: DownloadProgressView;
  repairOutcome: FoldersView["repairOutcome"];
  onRepair?: () => void;
}) {
  const { i18n } = useI18n();
  const { t } = i18n;
  return (
    <div className="provision-panel">
      {failureKey !== null && (
        <div className="provision-failure">
          <strong>{t("provisioning.error.title")}</strong>
          <p>{t(failureKey)}</p>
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
      {repairing && (
        <DownloadProgress
          label={t("provisioning.action.repair")}
          progress={progress}
        />
      )}
      {repairOutcome?.ocr_update_offered === true && (
        <p className="health-hint">{t("provisioning.repair.ocrReplaced")}</p>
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
  onRetryWatch,
  onReindexRoot,
  onReindexAll,
  onPause,
  onResume,
  onFullSpeed,
  onApplyFirstRun,
  onRepair,
  onIndexDiagnostics,
  exclusions,
  onPickSubfolder,
}: FoldersViewProps) {
  const { i18n } = useI18n();
  const { t } = i18n;
  // Removing a folder deletes its indexed documents, so it asks first.
  const [removing, setRemoving] = useState<string | null>(null);
  const removeTrigger = useRef<HTMLButtonElement | null>(null);
  const addRef = useRef<HTMLButtonElement>(null);
  const removingRow =
    removing === null
      ? null
      : (view.rows.find((row) => row.id === removing && !row.removing) ?? null);
  // A folder that was just added is not in an earlier answer.
  const rootIds = view.rows.map((row) => row.id).join();
  useEffect(() => {
    if (exclusions === undefined || rootIds === "") return;
    void exclusions.load();
    return () => exclusions.cancel();
  }, [exclusions, rootIds]);
  const governor = view.governor;
  const indexIssue = view.health.hasRecordedError;
  // One download figure for the whole first-run set (no row per file).
  const download = downloadView({
    plan: view.firstRun?.plan ?? null,
    busy: view.firstRun?.busy ?? false,
    errorKey: view.firstRun?.errorKey ?? null,
    // A provisioning failure is shown once, in the repair panel below.
    provisioning: { ...view.provisioning, failure: null },
  });
  const plan = view.firstRun?.plan ?? null;
  const hint = notReadyHint({
    ready: download.ready,
    busy: download.busy,
    canDownload: plan !== null && !plan.complete,
  });

  return (
    <div className="page">
      <div className="page-head">
        <div>
          <h2>{t("folders.title")}</h2>
          <p>{t("folders.description")}</p>
        </div>
        <div className="root-actions">
          <button
            className="secondary"
            onClick={onReindexAll}
            disabled={
              busy ||
              view.rows.length === 0 ||
              view.rows.every((row) => row.removing)
            }
          >
            {busy ? t("folders.reindex.pending") : t("folders.reindex.all")}
          </button>
          <button ref={addRef} className="primary" onClick={onAdd}>
            <Icon name="folder" />
            {t("folders.action.add")}
          </button>
        </div>
      </div>

      <div className="root-list">
        {view.loading && (
          <div className="empty-state" role="status">
            <span className="spinner" aria-hidden="true" />
            <p>{t("folders.loading")}</p>
          </div>
        )}
        {view.empty && (
          <div className="empty-state">
            <Icon name="folder" />
            <h3>{t("folders.empty.title")}</h3>
            <p>{t("folders.empty.body")}</p>
          </div>
        )}
        {view.rows.map((row) => (
          <div
            className={`root-card ${row.removing ? "removing" : ""}`}
            key={row.id}
            aria-busy={row.removing || undefined}
          >
            <div className="root-icon">
              <Icon name="folder" />
            </div>
            <div className="root-body">
              <div className="root-title">{row.name}</div>
              <div className="root-path" title={row.path}>
                {row.path}
              </div>
              <div className="root-meta">
                {t("folders.root.meta.documents", {
                  count: row.documents,
                })}{" "}
                ·{" "}
                {row.removing
                  ? t("folders.root.status.removing")
                  : row.documents > 0
                    ? t("folders.root.status.indexed")
                    : t("folders.root.status.readyToIndex")}
              </div>
              <CoverageBlock
                coverage={row.coverage}
                hint={hint}
                onDownload={onApplyFirstRun}
              />
              {exclusions && onPickSubfolder && !row.removing && (
                <SubfolderExclusions
                  controller={exclusions}
                  rootId={row.id}
                  folder={row.name}
                  path={row.path}
                  onPick={() => onPickSubfolder(row.path)}
                />
              )}
            </div>
            <div className="root-actions">
              {row.removing ? (
                <span
                  className="root-removing-status"
                  role="status"
                  aria-live="polite"
                >
                  <span className="spinner" aria-hidden="true" />
                  <span>{t("folders.root.action.removing")}</span>
                </span>
              ) : (
                <>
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
                    onClick={(event) => {
                      removeTrigger.current = event.currentTarget;
                      setRemoving(row.id);
                    }}
                    aria-label={t("folders.root.action.remove")}
                    title={t("folders.root.action.remove")}
                  >
                    <Icon name="x" />
                  </button>
                </>
              )}
            </div>
          </div>
        ))}
      </div>

      <div className="health-panel">
        <div className="health-heading">
          <div>
            <div className="panel-heading">{t("folders.health.title")}</div>
          </div>
          <div className="health-actions">
            <span
              className={`health-state ${view.health.indexing || indexIssue ? "busy" : ""}`}
            >
              {t(
                indexIssue && !view.health.indexing
                  ? "folders.health.state.issue"
                  : view.health.stateKey,
              )}
            </span>
            {onIndexDiagnostics && (
              <button
                type="button"
                className="secondary"
                onClick={onIndexDiagnostics}
              >
                {t("folders.health.action.diagnostics")}
              </button>
            )}
          </div>
        </div>
        {/* One line answers "is my content indexed?"; the full metric grid was
            a dashboard the product forbids (ADR-0012, F3). */}
        <div className="health-summary">
          <span>
            {t("folders.health.lastIndexed")}:{" "}
            {view.health.lastIndexedAt === null
              ? t("common.time.never")
              : i18n.dateTime(view.health.lastIndexedAt)}
          </span>
          <span>
            {t("folders.health.errors")}: {i18n.number(view.health.errors)}
          </span>
          {view.health.pending > 0 && (
            <span>
              {t("folders.health.pending")}: {i18n.number(view.health.pending)}
            </span>
          )}
          {view.health.skipped > 0 && (
            <span>
              {t("folders.health.skipped")}: {i18n.number(view.health.skipped)}
            </span>
          )}
          {view.health.extractionIssues > 0 && (
            <span>
              {t("folders.health.issues")}:{" "}
              {i18n.number(view.health.extractionIssues)}
            </span>
          )}
          {view.health.partialFiles > 0 && (
            <span>
              {t("folders.health.partial")}:{" "}
              {i18n.number(view.health.partialFiles)}
            </span>
          )}
        </div>
        {view.health.indexing && view.progress && (
          <div className="health-current">
            {t(view.progress.phaseKey)}
            {view.progress.percent !== null && (
              <span
                className="coverage-bar"
                role="progressbar"
                aria-label={t(view.progress.phaseKey)}
                aria-valuenow={view.progress.percent}
              >
                <span
                  className="coverage-fill"
                  style={{ width: `${view.progress.percent}%` }}
                />
              </span>
            )}
          </div>
        )}
        {view.health.indexIssue !== null && (
          <div className="health-error">
            {t(view.health.indexIssue.bodyKey)}
          </div>
        )}
        {view.health.watcherIssues.map((issue) => (
          <div
            key={`${issue.rootId ?? "engine"}-${issue.kind}`}
            className="health-watcher-issue"
            role="status"
          >
            <strong>{t(issue.titleKey)}</strong>
            <p>
              {t(issue.bodyKey, {
                folder:
                  issue.folder ?? t("folders.health.watcherIssue.allFolders"),
              })}
            </p>
            {issue.retryAt !== null && (
              <p className="health-retry-at">
                {t("folders.health.watcherIssue.retryAt", {
                  time: i18n.dateTime(issue.retryAt),
                })}
              </p>
            )}
            {issue.rootId !== null && onRetryWatch && (
              <button
                type="button"
                className="secondary"
                onClick={() => onRetryWatch(issue.rootId as string)}
              >
                {t("folders.health.watcherIssue.retry")}
              </button>
            )}
          </div>
        ))}
        <p className="health-hint">{t("folders.health.hint")}</p>
      </div>

      {view.firstRun !== null && (!download.ready || download.busy) && (
        <FirstRunPanel
          plan={view.firstRun.plan}
          download={download}
          onApply={onApplyFirstRun}
        />
      )}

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
              // A toggle, not a one-way action: pressed while the engine runs
              // full speed, and a second click asks for the default mode
              // (SPEC-0014-R35).
              <button
                className="ghost-button"
                onClick={onFullSpeed}
                aria-pressed={governor.fullSpeedActive}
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
          {governor.lanes.map((lane) => {
            // The engine's estimate, worded; absent unless the engine has a
            // steady rate to base it on (SPEC-0007-R44).
            const eta = etaText(i18n, lane.etaSeconds);
            // The in-flight stage, counts only; the real rate stays above it
            // (SPEC-0014-R102).
            const activity =
              lane.activity === null ? null : laneActivityText(lane.activity);
            return (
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
                {(activity || lane.processor) && (
                  <div className="lane-work">
                    {activity && (
                      <span className="lane-activity">
                        {t(activity.key, activity.values)}
                      </span>
                    )}
                    {/* A label, not a control (SPEC-0014-R149). The sentence
                        is the tooltip and the screen reader's text. */}
                    {lane.processor && (
                      <span className={`lane-processor ${lane.processor.kind}`}>
                        <span
                          aria-hidden="true"
                          title={t(lane.processor.hintKey)}
                        >
                          {t(lane.processor.labelKey)}
                        </span>
                        <span className="sr-only">
                          {t(lane.processor.hintKey)}
                        </span>
                      </span>
                    )}
                  </div>
                )}
                {eta && <span className="lane-eta">{eta}</span>}
                {lane.pausedKey && (
                  <span className="lane-paused">{t(lane.pausedKey)}</span>
                )}
              </div>
            );
          })}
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

      {(view.repairing ||
        view.provisioning.failure ||
        (view.repairOutcome && view.repairOutcome.assets.length > 0)) && (
        <RepairPanel
          failureKey={view.provisioning.failure?.key ?? null}
          repairing={view.repairing}
          progress={downloadProgress(view.provisioning)}
          repairOutcome={view.repairOutcome}
          onRepair={onRepair}
        />
      )}

      <details className="type-panel types-disclosure">
        <summary className="panel-heading">
          {t("folders.supported.title")}
        </summary>
        <div className="type-grid">
          {SUPPORTED_TYPES.map(([label, detail]) => (
            <div className="type-chip" key={label}>
              <strong>{t(label)}</strong>
              <span>{t(detail)}</span>
            </div>
          ))}
        </div>
      </details>

      <div className="callout">
        <Icon name="database" />
        <div>
          <strong>{t("folders.how.title")}</strong>
          <p>{t("folders.how.body")}</p>
        </div>
      </div>

      {removingRow !== null && (
        <ConfirmDialog
          id="folders-remove"
          title={t("folders.remove.title", { folder: removingRow.name })}
          body={t("folders.remove.body", {
            count: removingRow.documents,
            path: removingRow.path,
          })}
          confirmLabel={t("folders.remove.confirm")}
          cancelLabel={t("folders.remove.cancel")}
          onCancel={() => {
            setRemoving(null);
            removeTrigger.current?.focus();
          }}
          onConfirm={() => {
            setRemoving(null);
            onRemove(removingRow.id);
            // The row and its button go away; focus lands on a stable control.
            addRef.current?.focus();
          }}
        />
      )}
    </div>
  );
}
