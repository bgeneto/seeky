// Settings diagnostics (SPEC-0014 R36, R42, R104 and SPEC-0017 R6, R15).
import { useEffect, useRef, useState, type ReactNode } from "react";
import { Switch } from "../components/Switch.tsx";
import { useI18n } from "../i18n/I18nProvider.tsx";
import type { MessageKey } from "../i18n/messages.ts";
import type { HealthView } from "../indexing/status.ts";
import type { Status } from "../types.ts";
import type { SettingsController, SettingsState } from "./controller.ts";
import {
  diagnosticsSupported,
  diagnosticsView,
  energyKey,
  healthIssueRows,
  indexHealthRows,
  latencyKey,
  latencyMs,
  snapshotRows,
  snapshotSupported,
  truncatedPath,
  workloadKey,
} from "./diagnostics.ts";
import {
  benchmarkComponentChip,
  benchmarkGpuLabel,
  benchmarkRoutingLines,
  embedderWinnerLabels,
} from "./providers.ts";
import {
  engineIdentifierRows,
  pathRows,
  settingsStatusRows,
} from "./status.ts";

export type DiagnosticSection = "index" | "providers" | "configuration";

function DiagnosticDisclosure({
  id,
  title,
  expanded,
  onToggle,
  children,
}: {
  id: DiagnosticSection;
  title: MessageKey;
  expanded: boolean;
  onToggle(): void;
  children: ReactNode;
}) {
  const {
    i18n: { t },
  } = useI18n();
  const panelId = "settings-diagnostics-" + id;
  return (
    <section className="setting-card settings-disclosure">
      <h3>
        <button
          type="button"
          className="diagnostics-toggle"
          aria-expanded={expanded}
          aria-controls={expanded ? panelId : undefined}
          onClick={onToggle}
        >
          <span className="diagnostics-toggle-title">{t(title)}</span>
        </button>
      </h3>
      {expanded && (
        <div id={panelId} className="diagnostics-body">
          {children}
        </div>
      )}
    </section>
  );
}

export function DiagnosticsView({
  controller,
  state,
  status,
  health,
  initialSection,
}: {
  controller: SettingsController;
  state: SettingsState;
  status: Status | null;
  health: HealthView;
  initialSection: DiagnosticSection | null;
}) {
  const { i18n } = useI18n();
  const { t } = i18n;
  const [section, setSection] = useState<DiagnosticSection | null>(
    initialSection,
  );
  const [pathsRevealed, setPathsRevealed] = useState(false);
  const previousSection = useRef<DiagnosticSection | null>(null);

  useEffect(() => {
    if (section === previousSection.current) return;
    previousSection.current = section;
    if (section === "providers") void controller.refreshRouting();
    if (section === "configuration") void controller.openDiagnostics();
  }, [controller, section]);

  function toggle(sectionToOpen: DiagnosticSection) {
    setPathsRevealed(false);
    setSection((current) => (current === sectionToOpen ? null : sectionToOpen));
  }

  const healthRows = section === "index" ? indexHealthRows(health) : [];
  const issueRows = section === "index" ? healthIssueRows(health) : [];
  const providerDiagnostics =
    section === "providers" ? state.diagnostics : null;
  const detail = diagnosticsView(providerDiagnostics);
  const detailSupported = diagnosticsSupported(providerDiagnostics);
  const benchmarkReport =
    section === "providers" ? state.benchmarkReport : null;
  const embedderWinners = embedderWinnerLabels(benchmarkReport);
  const benchmarkGpu = benchmarkGpuLabel(benchmarkReport);
  const benchmarkRouting = benchmarkRoutingLines(benchmarkReport);
  const msText = (microseconds: number) =>
    i18n.number(latencyMs(microseconds), { maximumFractionDigits: 2 });

  return (
    <div id="settings-diagnostics">
      <section className="settings-support settings-preference-group">
        {/* SPEC-0017 R6, R15: the local log, read and copied only here. */}
        <h3>{t("settings.logs.title")}</h3>
        <p className="muted">{t("settings.logs.description")}</p>
        <div className="logs-actions">
          <button
            type="button"
            className="primary"
            onClick={() =>
              void controller.copyDiagnostics((text) =>
                navigator.clipboard.writeText(text),
              )
            }
          >
            {t("settings.logs.copy")}
          </button>
          <button
            type="button"
            className="secondary"
            onClick={() => void controller.openLogsFolder()}
          >
            {t("settings.logs.openFolder")}
          </button>
        </div>
        <div className="setting-row">
          <div className="setting-row-text">
            <div id="detailed-logging-label" className="setting-row-label">
              {t("settings.logs.detailed")}
            </div>
            <p className="muted">{t("settings.logs.detailedHint")}</p>
          </div>
          <Switch
            checked={state.detailedLogging === true}
            labelledBy="detailed-logging-label"
            stateLabel={t(
              state.detailedLogging === true
                ? "settings.logs.detailedOn"
                : "settings.logs.detailedOff",
            )}
            disabled={state.detailedLogging === null}
            onToggle={() =>
              void controller.setDetailedLogging(state.detailedLogging !== true)
            }
          />
        </div>
        {state.diagnosticsCopied && (
          <p className="muted" role="status">
            {t("settings.logs.copied")}
          </p>
        )}
        {state.logsError !== null && (
          <p className="diagnostics-error" role="alert">
            {t(state.logsError)}
          </p>
        )}
      </section>

      <DiagnosticDisclosure
        id="index"
        title="settings.index.title"
        expanded={section === "index"}
        onToggle={() => toggle("index")}
      >
        {section === "index" && (
          <>
            <dl className="diagnostics-table">
              {settingsStatusRows(status).map((row) => (
                <div key={row.label} className="diagnostics-field">
                  <dt>{t(row.label)}</dt>
                  <dd>{i18n.number(row.value)}</dd>
                </div>
              ))}
            </dl>

            {/* R36 (v0.17): the per-reason breakdown is diagnostic detail, not
                a warning on the Index health card. One row per reason, in the
                same table as the fields above and below; only what the engine
                reported is shown, through the shared `HealthView`. */}
            {healthRows.length > 0 && (
              <>
                <h4>{t("settings.diagnostics.indexHealthTitle")}</h4>
                <p className="diagnostics-note">
                  {t("settings.diagnostics.indexHealthNote")}
                </p>
                <dl className="diagnostics-table">
                  {healthRows.map((row, index) => (
                    <div
                      key={`${row.label}-${index}`}
                      className="diagnostics-field"
                    >
                      <dt
                        className={
                          row.nested ? "diagnostics-reason" : undefined
                        }
                      >
                        {t(row.label)}
                      </dt>
                      <dd>{t("common.count.files", { count: row.files })}</dd>
                    </div>
                  ))}
                </dl>
              </>
            )}

            {issueRows.length > 0 && (
              <>
                <h4>{t("settings.diagnostics.healthIssuesTitle")}</h4>
                <p className="diagnostics-note">
                  {t("settings.diagnostics.healthIssuesNote")}
                </p>
                <dl className="diagnostics-table">
                  {issueRows.map((row, index) => (
                    <div
                      key={`${row.label}-${row.folder ?? ""}-${index}`}
                      className="diagnostics-field"
                    >
                      <dt>
                        {t(row.label)} ·{" "}
                        {row.folder ??
                          t("settings.diagnostics.issueAllFolders")}
                      </dt>
                      <dd>
                        {t("settings.diagnostics.issueOccurrences", {
                          count: row.occurrences,
                          time: i18n.dateTime(row.lastAt),
                        })}
                      </dd>
                    </div>
                  ))}
                </dl>
              </>
            )}
          </>
        )}
      </DiagnosticDisclosure>

      <DiagnosticDisclosure
        id="providers"
        title="settings.navigation.providers"
        expanded={section === "providers"}
        onToggle={() => toggle("providers")}
      >
        {section === "providers" && (
          <>
            {benchmarkReport !== null && (
              <section className="settings-benchmark-result">
                <h4>{t("settings.navigation.lastSpeedTest")}</h4>
                {benchmarkGpu !== null && (
                  <div className="muted">
                    {t("settings.benchmark.gpuTested", { gpu: benchmarkGpu })}
                  </div>
                )}
                {benchmarkRouting.length > 0 ? (
                  <ul className="benchmark-routing-list">
                    {benchmarkRouting.map((line) => {
                      const role = t(line.roleKey);
                      const speedSuffix =
                        line.speedChip !== null
                          ? (() => {
                              const chip = line.speedChip;
                              if (
                                chip.statusKey ===
                                  "settings.benchmark.component.gpuFaster" &&
                                chip.pct !== undefined
                              ) {
                                return line.providerKind === "webgpu"
                                  ? ` +${chip.pct}%`
                                  : ` (GPU +${chip.pct}%)`;
                              }
                              if (
                                chip.statusKey ===
                                  "settings.benchmark.component.cpuFaster" &&
                                chip.pct !== undefined
                              ) {
                                return line.providerKind === "cpu"
                                  ? ` +${chip.pct}%`
                                  : ` (CPU +${chip.pct}%)`;
                              }
                              if (
                                chip.statusKey ===
                                "settings.benchmark.component.tie"
                              ) {
                                return ` · ${t("settings.benchmark.winner.tie")}`;
                              }
                              return "";
                            })()
                          : "";
                      if (line.target !== null) {
                        return (
                          <li key={line.role} className="muted">
                            {t("settings.benchmark.routingActiveNoModel", {
                              role,
                              target: line.target,
                            })}
                            {speedSuffix}
                          </li>
                        );
                      }
                      return (
                        <li key={line.role} className="muted">
                          {t("settings.benchmark.routingInactiveNoModel", {
                            role,
                            status: t(line.statusKey),
                          })}
                        </li>
                      );
                    })}
                  </ul>
                ) : (
                  <>
                    {embedderWinners !== null &&
                      benchmarkReport !== null &&
                      benchmarkReport.weighted_speedup > 0 && (
                        <div className="muted">
                          {t("settings.benchmark.embedderWinners", {
                            query: t(embedderWinners.query),
                            indexing: t(embedderWinners.indexing),
                          })}
                        </div>
                      )}
                    {benchmarkReport !== null &&
                      benchmarkReport.components.length > 0 && (
                        <div className="muted">
                          {benchmarkReport.components
                            .filter(
                              (entry) =>
                                embedderWinners === null ||
                                benchmarkReport?.weighted_speedup === 0 ||
                                entry.component !== "embedder",
                            )
                            .map((entry) => {
                              const chip = benchmarkComponentChip(entry);
                              const name = t(chip.nameKey);
                              return chip.pct !== undefined
                                ? t(chip.statusKey, { name, pct: chip.pct })
                                : t(chip.statusKey, { name });
                            })
                            .join(" · ")}
                        </div>
                      )}
                  </>
                )}
              </section>
            )}
            {detailSupported ? (
              <>
                {state.diagnosticsError !== null && (
                  <p className="diagnostics-error" role="alert">
                    {t(state.diagnosticsError)}
                  </p>
                )}
                {state.diagnosticsError === null &&
                  detail.rows.length === 0 && (
                    <p className="muted">{t("settings.provider.none")}</p>
                  )}
                {detail.routing.length > 0 && (
                  <section className="routing-section">
                    <h4>{t("settings.diagnostics.routingTitle")}</h4>
                    <table className="speed-table routing-table">
                      <thead>
                        <tr>
                          <th scope="col">
                            {t("settings.diagnostics.routingRole")}
                          </th>
                          <th scope="col">
                            {t("settings.diagnostics.routingStatus")}
                          </th>
                          <th scope="col">
                            {t("settings.diagnostics.routingModel")}
                          </th>
                          <th scope="col">
                            {t("settings.diagnostics.routingDevice")}
                          </th>
                        </tr>
                      </thead>
                      <tbody>
                        {detail.routing.map((row) => (
                          <tr key={row.role}>
                            <th scope="row">{t(row.roleKey)}</th>
                            <td>
                              <span className="pill">{t(row.statusKey)}</span>
                            </td>
                            <td>
                              {row.model !== null ? (
                                <code>{row.model}</code>
                              ) : (
                                t("common.status.notAvailable")
                              )}
                            </td>
                            <td>
                              {row.targetLabel !== null ? (
                                <>
                                  <span>{row.targetLabel}</span>
                                  {row.providerId !== null && (
                                    <code className="routing-provider-id">
                                      {row.providerId}
                                    </code>
                                  )}
                                </>
                              ) : (
                                t("common.status.notAvailable")
                              )}
                            </td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                    {detail.efficientCoreShare !== null && (
                      <dl className="diagnostics-table">
                        <div className="diagnostics-field">
                          <dt>{t("settings.diagnostics.efficientCores")}</dt>
                          <dd>
                            {i18n.number(detail.efficientCoreShare, {
                              style: "percent",
                            })}
                          </dd>
                        </div>
                      </dl>
                    )}
                  </section>
                )}
                {detail.gpus.length > 0 && (
                  <section className="gpu-list-section">
                    <h4>{t("settings.diagnostics.gpusTitle")}</h4>
                    <ul className="gpu-diagnostics-list">
                      {detail.gpus.map((gpu) => (
                        <li
                          key={gpu.deviceIndex}
                          className="gpu-diagnostics-row"
                        >
                          <code>
                            {t("settings.diagnostics.gpu.index", {
                              index: gpu.deviceIndex,
                            })}
                          </code>
                          <span>{gpu.name}</span>
                          <span className="pill">{t(gpu.classKey)}</span>
                          {gpu.selectedForWebGpu && (
                            <span className="pill">
                              {t("settings.diagnostics.gpu.defaultWebGpu")}
                            </span>
                          )}
                        </li>
                      ))}
                    </ul>
                  </section>
                )}
                {detail.chosen.length > 0 && (
                  <ul className="chosen-list">
                    {detail.chosen.map((choice) => (
                      <li key={`${choice.model}-${choice.workload}`}>
                        {t("settings.provider.chosenByModel", {
                          model: choice.model,
                          workload: t(workloadKey(choice.workload)),
                          provider: choice.provider,
                        })}
                      </li>
                    ))}
                  </ul>
                )}
                <ul className="provider-list">
                  {detail.rows.map((row) => (
                    <li key={row.id} className="provider-row">
                      <div className="provider-head">
                        <code>{row.id}</code>
                        <span className="pill">{t(row.state)}</span>
                      </div>
                      <div className="provider-meta">
                        <span>{t("settings.provider.driver")}</span>
                        <code>
                          {row.driver ?? t("common.status.notAvailable")}
                        </code>
                      </div>
                      {row.libraryBytes !== null && (
                        <div className="provider-meta">
                          <span>{t("settings.provider.library")}</span>
                          <span>{i18n.bytes(row.libraryBytes)}</span>
                        </div>
                      )}
                      {row.chosenFor.length > 0 && (
                        <div className="provider-meta">
                          <span>{t("settings.provider.chosenFor")}</span>
                          <span>
                            {i18n.list(
                              row.chosenFor.map((workload) =>
                                t(workloadKey(workload)),
                              ),
                            )}
                          </span>
                        </div>
                      )}
                      {row.refusals.length > 0 && (
                        <div className="provider-meta provider-refusals">
                          <span>{t("settings.provider.refusals")}</span>
                          <ul>
                            {row.refusals.map((line, index) => (
                              // One line per scope, in first-refused order.
                              <li key={index}>
                                {line.scope === null || line.workload === null
                                  ? t(line.reason)
                                  : t("settings.provider.refusalScoped", {
                                      scope: line.scope,
                                      workload: t(line.workload),
                                      reason: t(line.reason),
                                    })}
                              </li>
                            ))}
                          </ul>
                        </div>
                      )}
                    </li>
                  ))}
                </ul>
                {detail.speed.length > 0 && (
                  <section className="speed-section">
                    <h4>{t("settings.provider.speedTitle")}</h4>
                    {detail.speed.map((group) => (
                      <table key={group.model} className="speed-table">
                        <caption>
                          <code>{group.model}</code>
                        </caption>
                        <thead>
                          <tr>
                            <th scope="col">
                              {t("settings.provider.speedWorkload")}
                            </th>
                            {detail.speedProviders.map((provider) => (
                              <th key={provider} scope="col">
                                <code>{provider}</code>
                              </th>
                            ))}
                          </tr>
                        </thead>
                        <tbody>
                          {group.lines.map((line) => (
                            <tr key={line.workload}>
                              <th scope="row">{t(line.label)}</th>
                              {line.cells.map((cell, index) => (
                                <td key={detail.speedProviders[index]}>
                                  {cell === null ? (
                                    t("common.status.notAvailable")
                                  ) : (
                                    <>
                                      <span>
                                        {cell.latency !== null
                                          ? t(latencyKey(cell.latency), {
                                              p50: msText(cell.latency.p50_us),
                                              p95: msText(cell.latency.p95_us),
                                              value: msText(
                                                cell.latency.p50_us,
                                              ),
                                            })
                                          : t("settings.provider.throughput", {
                                              rate: i18n.number(
                                                cell.throughput ?? 0,
                                                { maximumFractionDigits: 1 },
                                              ),
                                            })}
                                      </span>
                                      {detail.energyMeasured && (
                                        <span className="speed-energy">
                                          {cell.energy === null
                                            ? t(energyKey(cell))
                                            : t(energyKey(cell), {
                                                energy: i18n.number(
                                                  cell.energy,
                                                ),
                                              })}
                                        </span>
                                      )}
                                    </>
                                  )}
                                </td>
                              ))}
                            </tr>
                          ))}
                        </tbody>
                      </table>
                    ))}
                    {!detail.energyMeasured && (
                      <p className="muted speed-note">
                        {t("settings.provider.energyNotMeasuredHere")}
                      </p>
                    )}
                  </section>
                )}
              </>
            ) : (
              <p className="diagnostics-note">
                {t("settings.diagnostics.unsupported")}
              </p>
            )}
          </>
        )}
      </DiagnosticDisclosure>

      <DiagnosticDisclosure
        id="configuration"
        title="settings.navigation.configuration"
        expanded={section === "configuration"}
        onToggle={() => toggle("configuration")}
      >
        {section === "configuration" && (
          <>
            <h4>{t("settings.engine.title")}</h4>
            <dl className="diagnostics-table">
              {engineIdentifierRows(status).map((row) => (
                <div key={row.label} className="diagnostics-field">
                  <dt>{t(row.label)}</dt>
                  <dd>
                    <code>{row.value ?? t("common.status.notAvailable")}</code>
                  </dd>
                </div>
              ))}
            </dl>

            <div className="diagnostics-heading">
              <h4>{t("settings.paths.title")}</h4>
              <button
                type="button"
                className="secondary"
                aria-pressed={pathsRevealed}
                onClick={() => setPathsRevealed((current) => !current)}
              >
                {pathsRevealed
                  ? t("settings.paths.action.hide")
                  : t("settings.paths.action.reveal")}
              </button>
            </div>
            <dl className="diagnostics-table">
              {pathRows(status).map((row) => (
                <div key={row.label} className="diagnostics-field">
                  <dt>{t(row.label)}</dt>
                  <dd>
                    {row.value === null ? (
                      t("common.status.notFound")
                    ) : (
                      <code>
                        {pathsRevealed ? row.value : truncatedPath(row.value)}
                      </code>
                    )}
                  </dd>
                </div>
              ))}
            </dl>

            <h4>{t("settings.diagnostics.snapshotTitle")}</h4>
            {state.snapshotLoading && (
              <p className="muted">{t("common.state.working")}</p>
            )}
            {state.snapshotError !== null && (
              <p className="diagnostics-error" role="alert">
                {t(state.snapshotError)}
              </p>
            )}
            {state.snapshot !== null && !snapshotSupported(state.snapshot) ? (
              <p className="diagnostics-note">
                {t("settings.diagnostics.unsupported")}
              </p>
            ) : (
              state.snapshot !== null && (
                <dl className="diagnostics-table">
                  {snapshotRows(state.snapshot).map((row, index) => (
                    <div
                      key={`${row.label}-${index}`}
                      className="diagnostics-field"
                    >
                      <dt>{t(row.label)}</dt>
                      <dd>
                        <code>{row.value}</code>
                      </dd>
                    </div>
                  ))}
                </dl>
              )
            )}
          </>
        )}
      </DiagnosticDisclosure>
    </div>
  );
}
