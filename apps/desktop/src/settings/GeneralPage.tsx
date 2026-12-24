// Settings: language, theme, global shortcut, and start at login
// (SPEC-0014 R42, R108-R110, R112).
import { useState, type KeyboardEvent as ReactKeyboardEvent } from "react";
import { Switch } from "../components/Switch.tsx";
import { useI18n } from "../i18n/I18nProvider.tsx";
import { LOCALE_PREFERENCES, type LocalePreference } from "../i18n/locale.ts";
import type { MessageKey } from "../i18n/messages.ts";
import { THEME_PREFERENCES, type ThemePreference } from "../theme/theme.ts";
import type { SettingsController, SettingsState } from "./controller.ts";
import { GpuOffer } from "./GpuOffer.tsx";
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

export function GeneralPage({
  controller,
  state,
  preference,
  onPreference,
  themePreference,
  onThemePreference,
  onOpenPerformance,
}: {
  controller: SettingsController;
  state: SettingsState;
  preference: LocalePreference;
  onPreference(preference: LocalePreference): void;
  themePreference: ThemePreference;
  onThemePreference(preference: ThemePreference): void;
  onOpenPerformance(): void;
}) {
  const {
    i18n: { t },
  } = useI18n();
  const [recordingShortcut, setRecordingShortcut] = useState(false);
  const [shortcutCaptureError, setShortcutCaptureError] =
    useState<MessageKey | null>(null);
  const shortcutDefault =
    state.globalShortcut?.default_shortcut ?? DEFAULT_GLOBAL_SHORTCUT;
  const shortcutValue = state.globalShortcut?.shortcut ?? null;
  const shortcutStatusKey = shortcutStatusNoticeKey(
    state.globalShortcut?.status ?? null,
  );
  const shortcutError = shortcutCaptureError ?? state.globalShortcutError;
  const autostartEnabled = state.autostart?.enabled ?? false;
  const autostartReady = state.autostart !== null && state.autostart.supported;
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
    <div className="settings-preference-group">
      <GpuOffer
        controller={controller}
        state={state}
        onOpenPerformance={onOpenPerformance}
      />
      <div className="setting-card">
        <h3 className="panel-heading">{t("settings.navigation.appearance")}</h3>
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
        <h3 className="panel-heading">{t("settings.desktop.title")}</h3>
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
    </div>
  );
}
