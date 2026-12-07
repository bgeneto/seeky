// The Settings surface (SPEC-0014-R42-R48, §5.11): language and theme
// unchanged, the provider policy, the code-indexing default, optional packs,
// the privacy statement, and the advanced diagnostics behind a disclosure.
// Only this file's view model modules compute; the controller performs every
// call and the component dispatches intents.
import pkg from "../../package.json" with { type: "json" };
import { DownloadProgress } from "../provisioning/DownloadProgress.tsx";
import { downloadProgress } from "../provisioning/status.ts";
import {
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
  type KeyboardEvent as ReactKeyboardEvent,
} from "react";
import type { LocalePreference } from "../i18n/locale.ts";
import { LOCALE_PREFERENCES } from "../i18n/locale.ts";
import type { MessageKey } from "../i18n/messages.ts";
import { useI18n } from "../i18n/I18nProvider.tsx";
import { Icon } from "../components/Icon.tsx";
import { ConfirmDialog } from "../components/ConfirmDialog.tsx";
import { Switch } from "../components/Switch.tsx";
import type { ThemePreference } from "../theme/theme.ts";
import { THEME_PREFERENCES } from "../theme/theme.ts";
import type { HealthView } from "../indexing/status.ts";
import type { Status } from "../types.ts";
import type { SettingsController } from "./controller.ts";
import {
  diagnosticsSupported,
  diagnosticsView,
  energyKey,
  indexHealthRows,
  latencyKey,
  latencyMs,
  snapshotRows,
  snapshotSupported,
  truncatedPath,
  workloadKey,
} from "./diagnostics.ts";
import { codeIndexingView } from "./codeIndexing.ts";
import { imageOcrView } from "./imageOcr.ts";
import { noticesAreEmpty, noticesText } from "./notices.ts";
import { packEntries } from "./packs.ts";
import {
  benchmarkComponentChip,
  benchmarkGpuLabel,
  benchmarkHeadline,
  benchmarkRoutingLines,
  embedderWinnerLabels,
  policyOptions,
  selectedPolicy,
} from "./providers.ts";
import { rerankingView } from "./reranking.ts";
import {
  DEFAULT_GLOBAL_SHORTCUT,
  shortcutFromKeyEvent,
  shortcutStatusNoticeKey,
} from "./shortcut.ts";
import {
  engineIdentifierRows,
  pathRows,
  settingsStatusRows,
} from "./status.ts";

const LOCALE_OPTIONS: Record<LocalePreference, MessageKey> = {
  system: "settings.locale.option.system",
  en: "settings.locale.option.en",
  pt: "settings.locale.option.pt",
};

const THEME_OPTIONS: Record<ThemePreference, MessageKey> = {
  system: "settings.theme.option.system",
  light: "settings.theme.option.light",
  dark: "settings.theme.option.dark",
};

export type SettingsViewProps = {
  controller: SettingsController;
  /** The shared `Status` view model, not a settings-local derivation (R48). */
  status: Status | null;
  /**
   * The shared Folders health view model (R36, R48). Its per-reason breakdown
   * is diagnostic detail and is rendered here, inside the disclosure, never
   * as a warning on the Index health card.
   */
  health: HealthView;
  preference: LocalePreference;
  onPreference(preference: LocalePreference): void;
  themePreference: ThemePreference;
  onThemePreference(preference: ThemePreference): void;
  /** The policy the app is probing, or `null` (R43). */
  probing: string | null;
  /** The app calls `probe_backend`, so a new session uses the policy. */
  onChoosePolicy(policy: string): void | Promise<void>;
  /**
   * Re-read the shared `Status`: installing or removing the WebGPU pack
   * changes `available_backends` while the app runs (SPEC-0012-R39).
   */
  onRefreshStatus?(): void;
};

export function SettingsView({
  controller,
  status,
  health,
  preference,
  onPreference,
  themePreference,
  onThemePreference,
  probing,
  onChoosePolicy,
  onRefreshStatus,
}: SettingsViewProps) {
  const { i18n } = useI18n();
  const { t } = i18n;
  const state = useSyncExternalStore(controller.subscribe, controller.getState);
  const packProgress =
    state.packProgress && downloadProgress(state.packProgress);
  const embedderWinners = embedderWinnerLabels(state.benchmarkReport);
  const benchmarkGpu = benchmarkGpuLabel(state.benchmarkReport);
  const benchmarkRouting = benchmarkRoutingLines(state.benchmarkReport);
  const healthRows = indexHealthRows(health);
  const [open, setOpen] = useState(false);
  const [noticesOpen, setNoticesOpen] = useState(false);
  // R42: every path is its last segment until one explicit action reveals it.
  const [pathsRevealed, setPathsRevealed] = useState(false);
  const historySwitchRef = useRef<HTMLButtonElement>(null);
  const cancelDisableRef = useRef<HTMLButtonElement>(null);
  const confirmDisableRef = useRef<HTMLButtonElement>(null);
  // Turning code indexing off deletes the indexed code entries, so it asks
  // first (F6 of the 2026-12-03 critique).
  const [codeDisableOpen, setCodeDisableOpen] = useState(false);
  const codeSwitchHost = useRef<HTMLDivElement>(null);
  const [recordingShortcut, setRecordingShortcut] = useState(false);
  const [shortcutCaptureError, setShortcutCaptureError] =
    useState<MessageKey | null>(null);

  // R43: read the provider snapshot and follow both push channels while the
  // view is mounted; `start` is idempotent for the app session.
  useEffect(() => controller.start(), [controller]);

  // The WebGPU pack takes effect without a restart, so the backend cards must
  // follow the engine's status as soon as the pack appears or goes.
  const webgpuInstalled = (state.packs ?? []).some(
    (pack) => pack.kind === "webgpu" && pack.installed,
  );
  const seenWebgpuInstalled = useRef(webgpuInstalled);
  useEffect(() => {
    if (seenWebgpuInstalled.current === webgpuInstalled) return;
    seenWebgpuInstalled.current = webgpuInstalled;
    onRefreshStatus?.();
  }, [webgpuInstalled, onRefreshStatus]);

  useEffect(() => {
    if (state.searchHistoryDisableDialogOpen) {
      cancelDisableRef.current?.focus();
    }
  }, [state.searchHistoryDisableDialogOpen]);

  function cancelDisable() {
    controller.cancelDisableSearchHistory();
    historySwitchRef.current?.focus();
  }

  async function confirmDisable() {
    await controller.confirmDisableSearchHistory();
    historySwitchRef.current?.focus();
  }

  function onDisableDialogKeyDown(event: ReactKeyboardEvent<HTMLDivElement>) {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      cancelDisable();
      return;
    }
    if (event.key === "Tab") {
      const focusables = [
        cancelDisableRef.current,
        confirmDisableRef.current,
      ].filter((el): el is HTMLButtonElement => el !== null);
      if (focusables.length < 2) return;
      const current = document.activeElement;
      const first = focusables[0];
      const last = focusables[focusables.length - 1];
      if (event.shiftKey) {
        if (
          current === first ||
          !focusables.includes(current as HTMLButtonElement)
        ) {
          event.preventDefault();
          last.focus();
        }
      } else if (
        current === last ||
        !focusables.includes(current as HTMLButtonElement)
      ) {
        event.preventDefault();
        first.focus();
      }
    }
  }

  const policies = policyOptions(status?.available_backends);
  const selected = selectedPolicy(status?.backend);
  const codeIndexing = codeIndexingView(state.codeIndexing);
  const imageOcr = imageOcrView(state.imageOcr, state.ocrEnabled);
  const reranking = rerankingView(state.rerankingEnabled);
  const shortcutDefault =
    state.globalShortcut?.default_shortcut ?? DEFAULT_GLOBAL_SHORTCUT;
  const shortcutValue = state.globalShortcut?.shortcut ?? null;
  const shortcutStatusKey = shortcutStatusNoticeKey(
    state.globalShortcut?.status ?? null,
  );
  const shortcutError = shortcutCaptureError ?? state.globalShortcutError;
  const autostartEnabled = state.autostart?.enabled ?? false;
  const autostartReady = state.autostart !== null && state.autostart.supported;
  const packs = packEntries(state.packs);
  // The WebGPU card installs the pack directly when the engine offers it but
  // it is not installed yet; the pack row below stays the detailed view.
  const webgpuPack = packs.find((pack) => pack.kind === "webgpu") ?? null;
  const rerankPack = packs.find((pack) => pack.kind === "rerank") ?? null;
  const diagnostics = state.diagnostics;
  const detail = diagnosticsView(diagnostics);
  const detailSupported = diagnosticsSupported(diagnostics);
  // R97: the engine's microseconds as milliseconds, at most two decimals.
  const msText = (microseconds: number) =>
    i18n.number(latencyMs(microseconds), { maximumFractionDigits: 2 });

  function toggleDiagnostics() {
    if (open) {
      setOpen(false);
      setPathsRevealed(false);
      return;
    }
    setOpen(true);
    void controller.openDiagnostics();
  }

  function handleShortcutKeyDown(event: ReactKeyboardEvent<HTMLButtonElement>) {
    if (!recordingShortcut) return;
    event.preventDefault();
    event.stopPropagation();
    const captured = shortcutFromKeyEvent(event);
    if (captured.kind === "cancel") {
      setRecordingShortcut(false);
      setShortcutCaptureError(null);
      return;
    }
    if (captured.kind === "ignore") return;
    if (captured.kind === "invalid") {
      setShortcutCaptureError("settings.shortcut.error.invalid");
      return;
    }
    setShortcutCaptureError(null);
    void controller.setGlobalShortcut(captured.value).then((ok) => {
      if (ok) setRecordingShortcut(false);
    });
  }

  return (
    <div className="page">
      <div className="page-head">
        <div>
          <h2>{t("settings.title")}</h2>
          <p>{t("settings.description")}</p>
        </div>
      </div>

      {/* R44: at most one offer per session; nothing is downloaded. */}
      {state.offer !== null && (
        <div className="gpu-offer" role="status">
          <div>
            <strong>{t("settings.gpuTier.title")}</strong>
            <p>{t("settings.gpuTier.body")}</p>
          </div>
          <button
            type="button"
            className="secondary"
            onClick={() => controller.dismissGpuOffer()}
          >
            {t("common.action.dismiss")}
          </button>
        </div>
      )}
      {/* Only after a dismissal: a way to bring the suggestion back. */}
      {state.offer === null && state.offerDismissed && (
        <div className="gpu-reset">
          <p>{t("settings.gpuTier.dismissed")}</p>
          <button
            type="button"
            className="secondary"
            onClick={() => controller.resetGpuOffer()}
          >
            {t("settings.gpuTier.reset")}
          </button>
        </div>
      )}
      {state.offerError !== null && (
        <p className="diagnostics-error" role="alert">
          {t(state.offerError)}
        </p>
      )}

      <div className="setting-card">
        <div className="panel-heading">{t("settings.preferences.title")}</div>
        <label className="preference-row">
          <span>{t("settings.locale.label")}</span>
          <select
            value={preference}
            onChange={(event) =>
              onPreference(event.target.value as LocalePreference)
            }
          >
            {LOCALE_PREFERENCES.map((option) => (
              <option
                key={option}
                value={option}
                lang={option === "system" ? undefined : option}
              >
                {t(LOCALE_OPTIONS[option])}
              </option>
            ))}
          </select>
        </label>
        <label className="preference-row">
          <span>{t("settings.theme.label")}</span>
          <select
            value={themePreference}
            onChange={(event) =>
              onThemePreference(event.target.value as ThemePreference)
            }
          >
            {THEME_PREFERENCES.map((option) => (
              <option key={option} value={option}>
                {t(THEME_OPTIONS[option])}
              </option>
            ))}
          </select>
        </label>
      </div>

      {/* SPEC-0014 R108-R110 / ADR-0076: global shortcut & start at login. */}
      <div className="setting-card">
        <div className="panel-heading">{t("settings.desktop.title")}</div>
        <div className="setting-row">
          <div className="setting-row-text">
            <div id="global-shortcut-label" className="setting-row-label">
              {t("settings.shortcut.label")}
            </div>
            <p>{t("settings.shortcut.description")}</p>
          </div>
          <div className="shortcut-controls">
            <button
              type="button"
              className={`shortcut-recorder ${recordingShortcut ? "recording" : ""}`}
              aria-labelledby="global-shortcut-label"
              title={t("settings.shortcut.action.record")}
              aria-pressed={recordingShortcut}
              disabled={state.globalShortcutBusy}
              onClick={() => {
                setShortcutCaptureError(null);
                setRecordingShortcut((current) => !current);
              }}
              onKeyDown={handleShortcutKeyDown}
              onBlur={() => {
                setRecordingShortcut(false);
              }}
            >
              {recordingShortcut
                ? t("settings.shortcut.recording")
                : (shortcutValue ?? t("settings.shortcut.off"))}
            </button>
            {shortcutValue !== shortcutDefault && (
              <button
                type="button"
                className="secondary"
                disabled={state.globalShortcutBusy}
                onClick={() => {
                  setRecordingShortcut(false);
                  setShortcutCaptureError(null);
                  void controller.setGlobalShortcut(shortcutDefault);
                }}
              >
                {t("settings.shortcut.action.reset")}
              </button>
            )}
            {shortcutValue !== null && (
              <button
                type="button"
                className="secondary"
                disabled={state.globalShortcutBusy}
                onClick={() => {
                  setRecordingShortcut(false);
                  setShortcutCaptureError(null);
                  void controller.setGlobalShortcut(null);
                }}
              >
                {t("settings.shortcut.action.disable")}
              </button>
            )}
          </div>
        </div>
        {shortcutError !== null && (
          <p className="diagnostics-error" role="alert">
            {t(shortcutError)}
          </p>
        )}
        {shortcutError === null && shortcutStatusKey !== null && (
          <p className="muted" role="status">
            {t(shortcutStatusKey)}
          </p>
        )}
        <div className="setting-row">
          <div className="setting-row-text">
            <div id="autostart-label" className="setting-row-label">
              {t("settings.autostart.label")}
            </div>
            <p>{t("settings.autostart.description")}</p>
          </div>
          <Switch
            checked={autostartEnabled}
            disabled={!autostartReady || state.autostartBusy}
            labelledBy="autostart-label"
            stateLabel={t(
              autostartEnabled
                ? "settings.autostart.on"
                : "settings.autostart.off",
            )}
            onToggle={() => {
              void controller.setAutostart(!autostartEnabled);
            }}
          />
        </div>
        {state.autostartError !== null && (
          <p className="diagnostics-error" role="alert">
            {t(state.autostartError)}
          </p>
        )}
      </div>

      {/* R42/R43: Auto, CPU, and each validated backend the engine reports. */}
      <div className="setting-card">
        <div className="panel-heading">{t("settings.provider.title")}</div>
        <p className="muted">{t("settings.provider.description")}</p>
        <div className="backend-grid">
          {policies.map((policy) => {
            const active = selected === policy.id;
            // WebGPU on a machine the engine offers the pack for: the card is
            // the install action until the pack is installed. An installed
            // pack is usable at once (SPEC-0012-R39), so once the engine still
            // does not offer WebGPU the card is simply unavailable.
            const gpuPack =
              policy.id === "webgpu" && !policy.available ? webgpuPack : null;
            const installable = gpuPack !== null && !gpuPack.installed;
            const installing = installable && state.packAction === "install";
            return (
              <button
                key={policy.id}
                className={`backend-option ${active ? "selected" : ""} ${!policy.available && !installable ? "unavailable" : ""} ${installable ? "installable" : ""}`}
                onClick={() => {
                  if (installable) {
                    void controller.installWebgpuPack();
                    return;
                  }
                  void (async () => {
                    await controller.setPolicy(policy.id);
                    await onChoosePolicy(policy.id);
                    await controller.refreshRouting();
                  })();
                }}
                disabled={
                  installable
                    ? state.packAction !== null
                    : !policy.available || probing !== null
                }
                aria-pressed={active}
              >
                <div className="backend-option-head">
                  <strong>{t(policy.label)}</strong>
                  {active && (
                    <span className="pill">{t("settings.backend.active")}</span>
                  )}
                  {installable && (
                    <span className="pill">
                      {t(
                        installing
                          ? "settings.backend.webgpu.installing"
                          : "settings.backend.webgpu.install",
                      )}
                    </span>
                  )}
                  {!policy.available && !installable && (
                    <span className="pill muted">
                      {t("settings.backend.unavailable")}
                    </span>
                  )}
                </div>
                <div className="backend-option-detail">{t(policy.detail)}</div>
                <p>
                  {installable && gpuPack !== null
                    ? t("settings.backend.webgpu.installHint", {
                        size: i18n.bytes(gpuPack.bytes),
                      })
                    : t(policy.description)}
                </p>
                {(probing === policy.id || installing) && (
                  <span className="spinner inline" />
                )}
              </button>
            );
          })}
        </div>
        {state.policyError !== null && (
          <p className="diagnostics-error" role="alert">
            {t(state.policyError)}
          </p>
        )}
        {state.packError !== null &&
          webgpuPack !== null &&
          !webgpuPack.installed && (
            <p className="diagnostics-error" role="alert">
              {t(state.packError)}
            </p>
          )}
        {policies.some((p) => p.id === "webgpu" && p.available) && (
          <div className="setting-row">
            <div className="setting-row-text">
              <div className="setting-row-detail">
                {state.benchmarkReport === null
                  ? t("settings.benchmark.hint")
                  : (() => {
                      const headline = benchmarkHeadline(state.benchmarkReport);
                      return headline.pct !== undefined &&
                        headline.factor !== undefined
                        ? t(headline.key, {
                            pct: headline.pct,
                            factor: i18n.number(headline.factor),
                          })
                        : t(headline.key);
                    })()}
              </div>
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
                    state.benchmarkReport !== null &&
                    state.benchmarkReport.weighted_speedup > 0 && (
                      <div className="muted">
                        {t("settings.benchmark.embedderWinners", {
                          query: t(embedderWinners.query),
                          indexing: t(embedderWinners.indexing),
                        })}
                      </div>
                    )}
                  {state.benchmarkReport !== null &&
                    state.benchmarkReport.components.length > 0 && (
                      <div className="muted">
                        {state.benchmarkReport.components
                          .filter(
                            (entry) =>
                              embedderWinners === null ||
                              state.benchmarkReport?.weighted_speedup === 0 ||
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
              {state.benchmarkError !== null && (
                <div className="benchmark-error" role="alert">
                  {t(state.benchmarkError)}
                </div>
              )}
            </div>
            <button
              type="button"
              className="secondary"
              disabled={state.benchmarkRunning}
              onClick={() => {
                void controller.runProviderBenchmark();
              }}
            >
              {state.benchmarkRunning
                ? t("settings.benchmark.running")
                : t("settings.benchmark.action")}
            </button>
          </div>
        )}
      </div>

      <div className="setting-card">
        <div className="panel-heading">{t("settings.indexing.title")}</div>
        {/* WP-3.8 slice 4 (ADR-0049): CPU OCR switch, on by default. */}
        <div className="setting-row">
          <div className="setting-row-text">
            <div id="ocr-enabled-label" className="setting-row-label">
              {t("settings.indexing.ocr.label")}
            </div>
            <p>{t("settings.indexing.ocr.effect")}</p>
            <p className="muted">{t("settings.indexing.ocr.note")}</p>
          </div>
          <Switch
            checked={state.ocrEnabled ?? true}
            labelledBy="ocr-enabled-label"
            stateLabel={t(
              (state.ocrEnabled ?? true)
                ? "settings.indexing.ocr.on"
                : "settings.indexing.ocr.off",
            )}
            onToggle={() => {
              const current = state.ocrEnabled ?? true;
              void controller.setOcrEnabled(!current);
            }}
          />
        </div>
        {state.ocrError !== null && (
          <p className="diagnostics-error" role="alert">
            {t(state.ocrError)}
          </p>
        )}
        {/* R99 (ADR-0078): opt-in standalone image OCR (PNG, JPEG, WebP, TIFF, BMP). */}
        <div className="setting-row">
          <div className="setting-row-text">
            <div id="image-ocr-label" className="setting-row-label">
              {t(imageOcr.label)}
            </div>
            {!imageOcr.value && (
              <p className="muted">{t("settings.indexing.imageOcr.default")}</p>
            )}
            <p>{t(imageOcr.effect)}</p>
            <p className="muted">{t(imageOcr.note)}</p>
            {imageOcr.ocrDisabledHint !== null && (
              <p className="muted">{t(imageOcr.ocrDisabledHint)}</p>
            )}
          </div>
          <Switch
            checked={imageOcr.value}
            labelledBy="image-ocr-label"
            stateLabel={t(
              imageOcr.value
                ? "settings.indexing.imageOcr.on"
                : "settings.indexing.imageOcr.off",
            )}
            disabled={imageOcr.pending}
            onToggle={() => {
              void controller.setImageOcr(!imageOcr.value);
            }}
          />
        </div>
        {state.imageOcrError !== null && (
          <p className="diagnostics-error" role="alert">
            {t(state.imageOcrError)}
          </p>
        )}
        {/* R63: the engine's value. Off until that read says otherwise. */}
        <div className="setting-row">
          <div className="setting-row-text">
            <div id="code-indexing-label" className="setting-row-label">
              {t(codeIndexing.label)}
            </div>
            {!codeIndexing.value && (
              <p className="muted">{t("settings.indexing.code.default")}</p>
            )}
            <p>{t(codeIndexing.effect)}</p>
            <p className="muted">{t(codeIndexing.note)}</p>
          </div>
          <div ref={codeSwitchHost}>
            <Switch
              checked={codeIndexing.value}
              labelledBy="code-indexing-label"
              stateLabel={t(
                codeIndexing.value
                  ? "settings.indexing.code.on"
                  : "settings.indexing.code.off",
              )}
              disabled={codeIndexing.pending}
              onToggle={() => {
                if (codeIndexing.value) {
                  setCodeDisableOpen(true);
                  return;
                }
                void controller.setCodeIndexing(true);
              }}
            />
          </div>
        </div>
        {state.codeIndexingError !== null && (
          <p className="diagnostics-error" role="alert">
            {t(state.codeIndexingError)}
          </p>
        )}
      </div>

      {/* WP-4.8 / U5 (D-0177): opt-in progressive reranking (10x1). Off by default. */}
      <div className="setting-card">
        <div className="panel-heading">{t("settings.search.title")}</div>
        <div className="setting-row">
          <div className="setting-row-text">
            <div id="reranking-label" className="setting-row-label">
              {t(reranking.label)}
            </div>
            <p>{t(reranking.effect)}</p>
            <p className="muted">{t(reranking.note)}</p>
          </div>
          {rerankPack !== null && !rerankPack.installed ? (
            <button
              type="button"
              className="pack-action secondary"
              disabled={state.packAction !== null}
              onClick={() => void controller.installAndEnableRerankerPack()}
            >
              {state.packAction === "install" &&
              state.packActionKind === "rerank"
                ? t("settings.packs.rerank.status.installing")
                : t("settings.packs.rerank.action.installAndEnable", {
                    size: i18n.bytes(rerankPack.bytes),
                  })}
            </button>
          ) : (
            <Switch
              checked={reranking.value}
              labelledBy="reranking-label"
              stateLabel={t(
                reranking.value
                  ? "settings.search.reranking.on"
                  : "settings.search.reranking.off",
              )}
              disabled={reranking.pending}
              onToggle={() =>
                void controller.setRerankingEnabled(!reranking.value)
              }
            />
          )}
        </div>
        {state.packAction === "install" &&
          state.packActionKind === "rerank" && (
            <DownloadProgress
              label={t(reranking.label)}
              progress={packProgress}
            />
          )}
        {(state.rerankingError !== null ||
          state.packError === "errors.settings.rerankPack") && (
          <p className="diagnostics-error" role="alert">
            {t(state.rerankingError ?? state.packError!)}
          </p>
        )}
      </div>

      {/* R76: one search-history switch, separate from the R47 privacy card. */}
      <div className="setting-card">
        <div className="panel-heading">{t("settings.history.label")}</div>
        <div className="setting-row">
          <div className="setting-row-text">
            <div id="search-history-label" className="setting-row-label">
              {t("settings.history.switch")}
            </div>
            <p className="muted">{t("settings.history.hint")}</p>
          </div>
          <Switch
            ref={historySwitchRef}
            checked={state.searchHistoryEnabled === true}
            labelledBy="search-history-label"
            stateLabel={t(
              state.searchHistoryEnabled === true
                ? "settings.indexing.code.on"
                : "settings.indexing.code.off",
            )}
            disabled={state.searchHistoryEnabled === null}
            onToggle={() => {
              if (state.searchHistoryEnabled === true) {
                controller.requestDisableSearchHistory();
              } else {
                void controller.enableSearchHistory();
              }
            }}
          />
        </div>
        {state.searchHistoryError !== null && (
          <p className="diagnostics-error" role="alert">
            {t(state.searchHistoryError)}
          </p>
        )}
      </div>

      {state.searchHistoryDisableDialogOpen && (
        <div className="history-dialog-backdrop">
          <div
            role="dialog"
            aria-modal="true"
            aria-labelledby="settings-history-disable-title"
            className="history-dialog"
            onKeyDown={onDisableDialogKeyDown}
          >
            <h3 id="settings-history-disable-title">
              {t("settings.history.disable.title")}
            </h3>
            <p>{t("settings.history.disable.body")}</p>
            <div className="history-dialog-actions">
              <button
                ref={cancelDisableRef}
                type="button"
                className="secondary"
                onClick={cancelDisable}
              >
                {t("settings.history.disable.cancel")}
              </button>
              <button
                ref={confirmDisableRef}
                type="button"
                className="danger"
                onClick={() => void confirmDisable()}
              >
                {t("settings.history.disable.confirm")}
              </button>
            </div>
          </div>
        </div>
      )}

      {codeDisableOpen && (
        <ConfirmDialog
          id="settings-code-disable"
          title={t("settings.indexing.code.disable.title")}
          body={t("settings.indexing.code.disable.body")}
          confirmLabel={t("settings.indexing.code.disable.confirm")}
          cancelLabel={t("settings.indexing.code.disable.cancel")}
          onCancel={() => {
            setCodeDisableOpen(false);
            codeSwitchHost.current?.querySelector("button")?.focus();
          }}
          onConfirm={() => {
            setCodeDisableOpen(false);
            void controller.setCodeIndexing(false);
            codeSwitchHost.current?.querySelector("button")?.focus();
          }}
        />
      )}

      {/* R46: only a pack the engine's capability list supports is rendered. */}
      {packs.length > 0 && (
        <div className="setting-card">
          <div className="panel-heading">{t("settings.packs.title")}</div>
          <p className="muted">{t("settings.packs.note")}</p>
          <ul className="pack-list">
            {packs.map((pack) => (
              <li key={pack.id} className="pack-row">
                <div className="pack-row-head">
                  <strong>
                    {pack.label === null ? pack.id : t(pack.label)}
                  </strong>
                  <span className="pill">{t(pack.state)}</span>
                </div>
                {pack.description !== null && (
                  <p className="muted">{t(pack.description)}</p>
                )}
                {pack.kind === "webgpu" ? (
                  <>
                    <div className="pack-meta">
                      <span>
                        {t("settings.packs.webgpu.downloadSize", {
                          size: i18n.bytes(pack.bytes),
                        })}
                      </span>
                    </div>
                    <div className="pack-meta">
                      <span>
                        {t("settings.packs.webgpu.installedSize", {
                          size: i18n.bytes(pack.installedBytes),
                        })}
                      </span>
                    </div>
                  </>
                ) : (
                  <div className="pack-meta">
                    <span>{t("settings.packs.size")}</span>
                    <span>{i18n.bytes(pack.bytes)}</span>
                  </div>
                )}
                <div className="pack-meta">
                  <span>{t("settings.packs.licence")}</span>
                  <code>{pack.spdx}</code>
                </div>
                {(pack.kind === "webgpu" || pack.kind === "rerank") &&
                  state.packAction === "install" &&
                  state.packActionKind === pack.kind && (
                    <DownloadProgress
                      label={pack.label === null ? pack.id : t(pack.label)}
                      progress={packProgress}
                    />
                  )}
                {pack.action !== null && (
                  <button
                    type="button"
                    className="pack-action secondary"
                    disabled={state.packAction !== null}
                    onClick={() => {
                      if (pack.kind === "rerank") {
                        if (pack.action === "install") {
                          void controller.installRerankerPack();
                        } else if (pack.action === "remove") {
                          void controller.removeRerankerPack();
                        }
                      } else if (pack.action === "install") {
                        void controller.installWebgpuPack();
                      } else if (pack.action === "remove") {
                        void controller.removeWebgpuPack();
                      }
                    }}
                  >
                    {state.packAction === "install" &&
                    state.packActionKind === pack.kind &&
                    pack.action === "install"
                      ? t(
                          pack.kind === "rerank"
                            ? "settings.packs.rerank.status.installing"
                            : "settings.packs.webgpu.status.installing",
                        )
                      : state.packAction === "remove" &&
                          state.packActionKind === pack.kind &&
                          pack.action === "remove"
                        ? t(
                            pack.kind === "rerank"
                              ? "settings.packs.rerank.status.removing"
                              : "settings.packs.webgpu.status.removing",
                          )
                        : t(
                            pack.kind === "rerank"
                              ? pack.action === "install"
                                ? "settings.packs.rerank.action.install"
                                : "settings.packs.rerank.action.remove"
                              : pack.action === "install"
                                ? "settings.packs.webgpu.action.install"
                                : "settings.packs.webgpu.action.remove",
                          )}
                  </button>
                )}
              </li>
            ))}
          </ul>
          {state.packError !== null && (
            <p className="diagnostics-error" role="alert">
              {t(state.packError)}
            </p>
          )}
          {state.packRestart && (
            <p className="muted">
              {t("settings.packs.webgpu.notice.restartToCpu")}
            </p>
          )}
          {/* SPEC-0014-R83: shown only while the WebGPU pack is installed. */}
          {packs.some((pack) => pack.kind === "webgpu" && pack.installed) && (
            <div className="setting-row">
              <div className="setting-row-text">
                <div
                  id="background-indexing-gpu-label"
                  className="setting-row-label"
                >
                  {t("settings.packs.webgpu.backgroundIndexing.label")}
                </div>
                <p className="muted">
                  {t("settings.packs.webgpu.backgroundIndexing.hint")}
                </p>
              </div>
              <Switch
                checked={state.useGpuForBackgroundIndexing ?? true}
                labelledBy="background-indexing-gpu-label"
                stateLabel={t(
                  (state.useGpuForBackgroundIndexing ?? true)
                    ? "settings.indexing.code.on"
                    : "settings.indexing.code.off",
                )}
                onToggle={() => {
                  const current = state.useGpuForBackgroundIndexing ?? true;
                  void controller.setUseGpuForBackgroundIndexing(!current);
                }}
              />
            </div>
          )}
        </div>
      )}

      {/* R45: the engine's document, as plain text. Labels only are translated.
          The document is long, so the card is a disclosure, collapsed until
          the user asks for it; the title itself stays on the default view. */}
      <div className="setting-card">
        <button
          className="diagnostics-toggle"
          type="button"
          aria-expanded={noticesOpen}
          aria-controls="settings-notices"
          onClick={() => setNoticesOpen((current) => !current)}
        >
          <Icon name="file" />
          <span className="diagnostics-toggle-title">
            {t("settings.notices.title")}
          </span>
          <span className="diagnostics-toggle-action">
            {noticesOpen
              ? t("settings.notices.action.hide")
              : t("settings.notices.action.show")}
          </span>
        </button>
        {noticesOpen && (
          <div id="settings-notices" className="diagnostics-body">
            <p className="muted">{t("settings.notices.description")}</p>
            {state.noticesError !== null && (
              <p className="diagnostics-error" role="alert">
                {t(state.noticesError)}
              </p>
            )}
            {state.notices !== null && noticesAreEmpty(state.notices) && (
              <p>{t("settings.notices.empty")}</p>
            )}
            {state.notices !== null && (
              <pre className="notices-document">
                {noticesText(state.notices)}
              </pre>
            )}
          </div>
        )}
      </div>

      {/* R47: a static statement; no consent, analytics, or telemetry switch. */}
      <div className="setting-card">
        <div className="panel-heading">{t("settings.privacy.title")}</div>
        <p>{t("settings.privacy.body")}</p>
      </div>

      <div className="setting-card">
        <div className="panel-heading">{t("settings.about.title")}</div>
        <p className="muted">
          {t("settings.about.version", { version: pkg.version })}
        </p>
      </div>

      {/* R42: advanced diagnostics, collapsed until the user opens it. */}
      <div className="setting-card">
        <button
          className="diagnostics-toggle"
          type="button"
          aria-expanded={open}
          aria-controls="settings-diagnostics"
          onClick={toggleDiagnostics}
        >
          <Icon name="sliders" />
          <span className="diagnostics-toggle-title">
            {t("settings.diagnostics.title")}
          </span>
          <span className="diagnostics-toggle-action">
            {open
              ? t("settings.diagnostics.action.hide")
              : t("settings.diagnostics.action.show")}
          </span>
        </button>

        {open && (
          <div id="settings-diagnostics" className="diagnostics-body">
            {/* SPEC-0017 R6, R15: the local log, read and copied only here. */}
            <h3>{t("settings.logs.title")}</h3>
            <p className="muted">{t("settings.logs.description")}</p>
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
                  void controller.setDetailedLogging(
                    state.detailedLogging !== true,
                  )
                }
              />
            </div>
            <div className="logs-actions">
              <button
                type="button"
                className="secondary"
                onClick={() => void controller.openLogsFolder()}
              >
                {t("settings.logs.openFolder")}
              </button>
              <button
                type="button"
                className="secondary"
                onClick={() =>
                  void controller.copyDiagnostics((text) =>
                    navigator.clipboard.writeText(text),
                  )
                }
              >
                {t("settings.logs.copy")}
              </button>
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

            <h3>{t("settings.engine.title")}</h3>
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

            <h3>{t("settings.index.title")}</h3>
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
                <h3>{t("settings.diagnostics.indexHealthTitle")}</h3>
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

            <div className="diagnostics-heading">
              <h3>{t("settings.paths.title")}</h3>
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

            {detailSupported ? (
              <>
                <h3>{t("settings.provider.diagnosticsTitle")}</h3>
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
                          {gpu.isDefaultWebGpu && (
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

            <h3>{t("settings.diagnostics.snapshotTitle")}</h3>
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
          </div>
        )}
      </div>
    </div>
  );
}
