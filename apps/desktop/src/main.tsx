import React from "react";
import ReactDOM from "react-dom/client";
import { flushSync } from "react-dom";
import App from "./App";
import { createDesktopApi } from "./api/desktop";
import { tauriTransport } from "./api/tauri";
import { I18nProvider } from "./i18n/I18nProvider";
import type { CatalogLocale } from "./i18n/locale";
import { browserStorage, createPreferenceStore } from "./preferences";
import { ThemeProvider } from "./theme/ThemeProvider";
import { createTauriThemeAdapter } from "./theme/tauriAdapter";
import {
  applyThemeToRoot,
  createThemeController,
  initializeWindow,
} from "./theme/theme";
import { EngineGate } from "./startup/EngineGate";

function diagnostic(what: string) {
  // Developer-only; names the failed step, never user data (§4.5 step 3).
  if (import.meta.env.DEV) console.warn(`[theme] ${what} failed`);
}

// SPEC-0014-R53: the composition root builds the one typed client over the
// real transport; every component receives it and imports no Tauri API.
const api = createDesktopApi(tauriTransport());

// SPEC-0014 §4.5: the window starts hidden; resolve and apply the theme,
// render (which also sets <html lang> and the localized title), then show.
const adapter = createTauriThemeAdapter();
const controller = createThemeController({
  store: createPreferenceStore(browserStorage),
  adapter,
  apply: (theme) => applyThemeToRoot(document.documentElement, theme),
  onDiagnostic: diagnostic,
});
// SPEC-0014-R156: the tray keeps its text when the shell cannot take the new one.
function tellTray(locale: CatalogLocale) {
  api.setTrayLocale(locale).catch(() => diagnostic("tray language"));
}
const root = ReactDOM.createRoot(
  document.getElementById("root") as HTMLElement,
);

void initializeWindow({
  controller,
  adapter,
  onDiagnostic: diagnostic,
  shouldShow: async () =>
    api.getStartedHidden === undefined ? true : !(await api.getStartedHidden()),
  render: () =>
    flushSync(() =>
      root.render(
        <React.StrictMode>
          <ThemeProvider controller={controller}>
            <I18nProvider onLocale={tellTray}>
              <EngineGate api={api}>
                <App api={api} />
              </EngineGate>
            </I18nProvider>
          </ThemeProvider>
        </React.StrictMode>,
      ),
    ),
});
