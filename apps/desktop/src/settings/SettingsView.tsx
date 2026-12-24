// Settings workspace and preference controls (SPEC-0014 R42, R112).
import { DownloadProgress } from "../provisioning/DownloadProgress.tsx";
import { downloadProgress } from "../provisioning/status.ts";
import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  useSyncExternalStore,
  type KeyboardEvent as ReactKeyboardEvent,
} from "react";
import type { LocalePreference } from "../i18n/locale.ts";
import { LOCALE_PREFERENCES } from "../i18n/locale.ts";
import type { MessageKey } from "../i18n/messages.ts";
import { useI18n } from "../i18n/I18nProvider.tsx";
import { ConfirmDialog } from "../components/ConfirmDialog.tsx";
import { Icon } from "../components/Icon.tsx";
import { Switch } from "../components/Switch.tsx";
import { MAX_SEARCH_LIMIT, MIN_SEARCH_LIMIT } from "../search/resultLimit.ts";
import type { ThemePreference } from "../theme/theme.ts";
import { THEME_PREFERENCES } from "../theme/theme.ts";
import type { HealthView } from "../indexing/status.ts";
import type { Status } from "../types.ts";
import type { GpuDevicePreferences } from "../api/types.ts";
import type {
  SavedSwitch,
  SettingsController,
  SettingsState,
} from "./controller.ts";
import { AboutView } from "./AboutView.tsx";
import { DiagnosticsView, type DiagnosticSection } from "./DiagnosticsView.tsx";
import type { ExclusionsController } from "../exclusions/controller.ts";
import { PatternExclusions } from "../exclusions/PatternExclusions.tsx";
import { codeIndexingView } from "./codeIndexing.ts";
import { imageOcrView } from "./imageOcr.ts";
import { packEntries } from "./packs.ts";
import {
  benchmarkGpuLabel,
  benchmarkHeadline,
  policyOptions,
  selectedPolicy,
} from "./providers.ts";
import { rerankingView } from "./reranking.ts";
import {
  DEFAULT_GLOBAL_SHORTCUT,
  shortcutFromKeyEvent,
  shortcutStatusNoticeKey,
} from "./shortcut.ts";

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
  /** "Ignore by name" (R129); absent hides the control. */
  exclusions?: ExclusionsController;
  /** The shared `Status` view model, not a settings-local derivation (R48). */
  status: Status | null;
  /**
   * The shared Folders health view model (R36, R48). Its per-reason breakdown
   * is rendered under Index in Diagnostics.
   */
  health: HealthView;
  preference: LocalePreference;
  onPreference(preference: LocalePreference): void;
  themePreference: ThemePreference;
  onThemePreference(preference: ThemePreference): void;
  searchLimit: number;
  onSearchLimitChange(limit: number): void;
  /** The policy the app is probing, or `null` (R43). */
  probing: string | null;
  /** The app calls `probe_backend`, so a new session uses the policy. */
  onChoosePolicy(policy: string): void | Promise<void>;
  /**
   * Re-read the shared `Status`: installing or removing the WebGPU pack
   * changes `available_backends` while the app runs (SPEC-0012-R39).
   */
  onRefreshStatus?(): void;
  initialDestination?: "preferences" | "index";
};

type SettingsPage = "preferences" | "diagnostics" | "about";

const SETTINGS_PAGES: Record<SettingsPage, MessageKey> = {
  preferences: "settings.preferences.title",
  diagnostics: "settings.navigation.diagnostics",
  about: "settings.about.title",
};

export function SettingsView({
  health,
  onRefreshStatus,
  initialDestination = "preferences",
  ...props
}: SettingsViewProps) {
  const { controller, status } = props;
  const {
    i18n: { t },
  } = useI18n();
  const state = useSyncExternalStore(controller.subscribe, controller.getState);
  const [destination, setDestination] = useState<{
    page: SettingsPage;
    section: DiagnosticSection | null;
  }>(() =>
    initialDestination === "index"
      ? { page: "diagnostics", section: "index" }
      : { page: "preferences", section: null },
  );
  const pageHeading = useRef<HTMLHeadingElement>(null);
  const pageRoot = useRef<HTMLDivElement>(null);

  useEffect(() => controller.start(), [controller]);

  // Pack changes can finish while another Settings page is selected.
  const webgpuInstalled = (state.packs ?? []).some(
    (pack) => pack.kind === "webgpu" && pack.installed,
  );
  const seenWebgpuInstalled = useRef(webgpuInstalled);
  useEffect(() => {
    if (seenWebgpuInstalled.current === webgpuInstalled) return;
    seenWebgpuInstalled.current = webgpuInstalled;
    onRefreshStatus?.();
  }, [webgpuInstalled, onRefreshStatus]);

  useLayoutEffect(() => {
    const scrollArea = pageRoot.current?.parentElement;
    if (scrollArea) scrollArea.scrollTop = 0;
    pageHeading.current?.focus({ preventScroll: true });
  }, [destination]);

  return (
    <div ref={pageRoot} className="page settings-workspace">
      <nav
        className="settings-navigation"
        aria-label={t("settings.navigation.label")}
      >
        {(Object.keys(SETTINGS_PAGES) as SettingsPage[]).map((page) => (
          <button
            key={page}
            type="button"
            className="nav-item"
            aria-current={destination.page === page ? "page" : undefined}
            onClick={() => {
              if (destination.page !== page)
                setDestination({ page, section: null });
            }}
          >
            {t(SETTINGS_PAGES[page])}
          </button>
        ))}
      </nav>
      <div className="settings-page-heading">
        <h2 ref={pageHeading} tabIndex={-1}>
          {t(SETTINGS_PAGES[destination.page])}
        </h2>
      </div>
      {destination.page === "preferences" && (
        <PreferencesView
          {...props}
          state={state}
          onShowBenchmark={() =>
            setDestination({ page: "diagnostics", section: "providers" })
          }
        />
      )}
      {destination.page === "diagnostics" && (
        <DiagnosticsView
          controller={controller}
          state={state}
          status={status}
          health={health}
          initialSection={destination.section}
        />
      )}
      {destination.page === "about" && (
        <AboutView controller={controller} state={state} />
      )}
    </div>
  );
}

function GpuDevicePicker({
  controller,
  installed,
}: {
  controller: SettingsController;
  installed: boolean;
}) {
  const {
    i18n: { t },
  } = useI18n();
  const [preferences, setPreferences] = useState<GpuDevicePreferences | null>(
    null,
  );
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState(false);
  useEffect(() => {
    let current = true;
    void controller
      .gpuDevicePreferences()
      .then((value) => {
        if (current) setPreferences(value);
      })
      .catch(() => {
        if (current) setPreferences(null);
      });
    return () => {
      current = false;
    };
  }, [controller, installed]);

  if (!preferences) {
    return null;
  }
  // Only the adapter-aware pack projects choices: Windows from the verified
  // OS inventory, Linux from the runtime Vulkan list. A stock pack hides this
  // row, while a saved unavailable choice can still render so the user can
  // reset it.
  const selected =
    preferences.saved_token ?? (preferences.unavailable ? "unavailable" : "");
  return (
    <div className="setting-row">
      <div className="setting-row-text">
        <label className="setting-row-label" htmlFor="gpu-device">
          {t("settings.gpuDevice.label")}
        </label>
        <div id="gpu-device-hint" className="setting-row-detail">
          {t("settings.gpuDevice.hint")}
        </div>
        {preferences.restart_required && (
          <p className="gpu-device-restart" role="alert">
            <Icon name="alertCircle" />
            <span>{t("settings.gpuDevice.restart")}</span>
          </p>
        )}
        {preferences.active_name && (
          <div className="setting-row-detail">
            {t("settings.gpuDevice.active", { gpu: preferences.active_name })}
          </div>
        )}
        {error && (
          <p className="diagnostics-error" role="alert">
            {t("settings.gpuDevice.error")}
          </p>
        )}
      </div>
      <select
        id="gpu-device"
        className="gpu-device-picker"
        aria-describedby="gpu-device-hint"
        value={selected}
        disabled={saving}
        onChange={(event) => {
          const token = event.currentTarget.value || null;
          setSaving(true);
          setError(false);
          void controller
            .setGpuDevicePreference(token)
            .then(() => controller.gpuDevicePreferences())
            .then(setPreferences)
            .catch(() => setError(true))
            .finally(() => setSaving(false));
        }}
      >
        {preferences.unavailable && (
          <option value="unavailable" disabled>
            {t("settings.gpuDevice.unavailable")}
          </option>
        )}
        <option value="">{t("settings.gpuDevice.automatic")}</option>
        {preferences.choices.map(({ token, name, inventory_index }) => {
          const sameName = preferences.choices.some(
            (choice) => choice.token !== token && choice.name === name,
          );
          return (
            <option key={token} value={token}>
              {sameName && inventory_index !== undefined
                ? t("settings.gpuDevice.namedSlot", {
                    gpu: name,
                    index: String(inventory_index),
                  })
                : name}
            </option>
          );
        })}
      </select>
    </div>
  );
}

function PreferencesView({
  controller,
  exclusions,
  status,
  preference,
  onPreference,
  themePreference,
  onThemePreference,
  searchLimit,
  onSearchLimitChange,
  probing,
  onChoosePolicy,
  state,
  onShowBenchmark,
}: Omit<
  SettingsViewProps,
  "health" | "onRefreshStatus" | "initialDestination"
> & {
  state: SettingsState;
  onShowBenchmark(): void;
}) {
  const saving = (name: SavedSwitch) => state.savingSwitches.includes(name);
  const { i18n } = useI18n();
  const { t } = i18n;
  const packProgress =
    state.packProgress && downloadProgress(state.packProgress);
  const benchmarkGpu = benchmarkGpuLabel(state.benchmarkReport);
  const historySwitchRef = useRef<HTMLButtonElement>(null);
  const cancelDisableRef = useRef<HTMLButtonElement>(null);
  const confirmDisableRef = useRef<HTMLButtonElement>(null);
  // Turning source code or image text off deletes the entries of that class,
  // so it asks first (F6 of the 2026-12-03 critique; SPEC-0014 R63, R99).
  const [classToDisable, setClassToDisable] = useState<
    "code" | "imageOcr" | null
  >(null);
  const codeSwitchHost = useRef<HTMLDivElement>(null);
  const imageOcrSwitchHost = useRef<HTMLDivElement>(null);
  function closeClassDialog() {
    const host =
      classToDisable === "code" ? codeSwitchHost : imageOcrSwitchHost;
    setClassToDisable(null);
    host.current?.querySelector("button")?.focus();
  }
  const [recordingShortcut, setRecordingShortcut] = useState(false);
  const [shortcutCaptureError, setShortcutCaptureError] =
    useState<MessageKey | null>(null);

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
    <>
      <section className="settings-preference-group">
        <h3>{t("settings.navigation.application")}</h3>
        <div className="setting-card">
          <h4 className="panel-heading">
            {t("settings.navigation.appearance")}
          </h4>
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
          <h4 className="panel-heading">{t("settings.desktop.title")}</h4>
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
      </section>
      <section className="settings-preference-group">
        <h3>{t("settings.navigation.searchIndex")}</h3>
        <div className="setting-card">
          <h4 className="panel-heading">{t("settings.indexing.title")}</h4>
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
              busy={saving("ocr")}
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
                <p className="muted">
                  {t("settings.indexing.imageOcr.default")}
                </p>
              )}
              <p>{t(imageOcr.effect)}</p>
              <p className="muted">{t(imageOcr.note)}</p>
              {imageOcr.ocrDisabledHint !== null && (
                <p className="muted">{t(imageOcr.ocrDisabledHint)}</p>
              )}
            </div>
            <div ref={imageOcrSwitchHost}>
              <Switch
                checked={imageOcr.value}
                busy={saving("imageOcr")}
                labelledBy="image-ocr-label"
                stateLabel={t(
                  imageOcr.value
                    ? "settings.indexing.imageOcr.on"
                    : "settings.indexing.imageOcr.off",
                )}
                disabled={imageOcr.pending}
                onToggle={() => {
                  if (imageOcr.value) {
                    setClassToDisable("imageOcr");
                    return;
                  }
                  void controller.setImageOcr(true);
                }}
              />
            </div>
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
                busy={saving("codeIndexing")}
                labelledBy="code-indexing-label"
                stateLabel={t(
                  codeIndexing.value
                    ? "settings.indexing.code.on"
                    : "settings.indexing.code.off",
                )}
                disabled={codeIndexing.pending}
                onToggle={() => {
                  if (codeIndexing.value) {
                    setClassToDisable("code");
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
          {exclusions && <PatternExclusions controller={exclusions} />}
        </div>

        {/* WP-4.8 / U5 (D-0177): opt-in progressive reranking (10x1). Off by default. */}
        <div className="setting-card">
          <h4 className="panel-heading">{t("settings.search.title")}</h4>
          {/* SPEC-0014-R113: the cap applies when a new search starts. */}
          <div className="setting-row">
            <div className="setting-row-text">
              <label
                htmlFor="search-result-limit"
                className="setting-row-label"
              >
                {t("settings.search.limit.label")}
              </label>
              <p id="search-result-limit-hint">
                {t("settings.search.limit.hint")}
              </p>
            </div>
            <div className="setting-range">
              <input
                id="search-result-limit"
                type="range"
                min={MIN_SEARCH_LIMIT}
                max={MAX_SEARCH_LIMIT}
                step={1}
                value={searchLimit}
                aria-describedby="search-result-limit-hint"
                onChange={(event) =>
                  onSearchLimitChange(event.currentTarget.valueAsNumber)
                }
              />
              <output htmlFor="search-result-limit" aria-hidden="true">
                {i18n.number(searchLimit)}
              </output>
              <span className="setting-range-bounds" aria-hidden="true">
                <span>{i18n.number(MIN_SEARCH_LIMIT)}</span>
                <span>{i18n.number(MAX_SEARCH_LIMIT)}</span>
              </span>
            </div>
          </div>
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
                className="secondary"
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
                busy={saving("reranking")}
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
          <h4 className="panel-heading">{t("settings.history.label")}</h4>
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

        {classToDisable !== null && (
          <ConfirmDialog
            id={`settings-${classToDisable}-disable`}
            title={t(`settings.indexing.${classToDisable}.disable.title`)}
            body={t(`settings.indexing.${classToDisable}.disable.body`)}
            confirmLabel={t(
              `settings.indexing.${classToDisable}.disable.confirm`,
            )}
            cancelLabel={t(
              `settings.indexing.${classToDisable}.disable.cancel`,
            )}
            onCancel={closeClassDialog}
            onConfirm={() => {
              if (classToDisable === "code") {
                void controller.setCodeIndexing(false);
              } else {
                void controller.setImageOcr(false);
              }
              closeClassDialog();
            }}
          />
        )}

        {/* R46: only a pack the engine's capability list supports is rendered. */}
      </section>
      <section className="settings-preference-group">
        <h3>{t("settings.navigation.performance")}</h3>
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

        {/* R42/R43: Auto, CPU, and each validated backend the engine reports. */}
        <div className="setting-card">
          <h4 className="panel-heading">{t("settings.provider.title")}</h4>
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
                      <span className="pill">
                        {t("settings.backend.active")}
                      </span>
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
                  <div className="backend-option-detail">
                    {t(policy.detail)}
                  </div>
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
          <GpuDevicePicker
            controller={controller}
            installed={webgpuPack?.installed ?? false}
          />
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
            <div className="setting-row setting-row-with-actions">
              <div className="setting-row-text">
                <div
                  className={
                    state.benchmarkReport === null
                      ? "setting-row-detail"
                      : "setting-row-label"
                  }
                >
                  {state.benchmarkReport === null
                    ? t("settings.benchmark.hint")
                    : (() => {
                        const headline = benchmarkHeadline(
                          state.benchmarkReport,
                        );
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
                  <div className="setting-row-detail">
                    {t("settings.benchmark.gpuTested", { gpu: benchmarkGpu })}
                  </div>
                )}
                {state.benchmarkError !== null && (
                  <div className="benchmark-error" role="alert">
                    {t(state.benchmarkError)}
                  </div>
                )}
              </div>
              <div className="setting-row-actions">
                {state.benchmarkReport !== null && (
                  <button
                    type="button"
                    className="secondary"
                    onClick={onShowBenchmark}
                  >
                    {t("settings.navigation.viewSpeedTest")}
                  </button>
                )}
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
            </div>
          )}
        </div>

        {packs.length > 0 && (
          <div className="setting-card">
            <h4 className="panel-heading">{t("settings.packs.title")}</h4>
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
                  <div className="pack-row-foot">
                    <div className="pack-meta">
                      {pack.kind === "webgpu" ? (
                        <>
                          <span>
                            {t("settings.packs.webgpu.downloadSize", {
                              size: i18n.bytes(pack.bytes),
                            })}
                          </span>
                          <span>
                            {t("settings.packs.webgpu.installedSize", {
                              size: i18n.bytes(pack.installedBytes),
                            })}
                          </span>
                        </>
                      ) : (
                        <span>
                          <span className="pack-meta-label">
                            {t("settings.packs.size")}
                          </span>
                          <span>{i18n.bytes(pack.bytes)}</span>
                        </span>
                      )}
                      <span>
                        <span className="pack-meta-label">
                          {t("settings.packs.licence")}
                        </span>
                        <span>{pack.spdx}</span>
                      </span>
                    </div>
                    {pack.action !== null && (
                      <button
                        type="button"
                        className="secondary"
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
                  </div>
                  {(pack.kind === "webgpu" || pack.kind === "rerank") &&
                    state.packAction === "install" &&
                    state.packActionKind === pack.kind && (
                      <DownloadProgress
                        label={pack.label === null ? pack.id : t(pack.label)}
                        progress={packProgress}
                      />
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
                  busy={saving("backgroundGpu")}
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
      </section>
    </>
  );
}
