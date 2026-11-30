// The real App mounted over the fake transport (SPEC-0014 R58, R59). No test
// stubs a Tauri global: the composition root receives the same typed client
// `main.tsx` builds, and the theme controller runs against a fake adapter.
import { act, render, type RenderResult } from "@testing-library/react";
import { createElement } from "react";
import App from "../../src/App.tsx";
import { createDesktopApi } from "../../src/api/desktop.ts";
import { I18nProvider } from "../../src/i18n/I18nProvider.tsx";
import {
  LOCALE_STORAGE_KEY,
  type CatalogLocale,
} from "../../src/i18n/locale.ts";
import {
  browserStorage,
  createPreferenceStore,
} from "../../src/preferences.ts";
import {
  createThemeController,
  type EffectiveTheme,
  type ThemeAdapter,
} from "../../src/theme/theme.ts";
import { ThemeProvider } from "../../src/theme/ThemeProvider.tsx";
import {
  fakeDesktopTransport,
  type FakeDesktop,
  type FakeTransportOptions,
} from "../unit/desktop-fixtures.ts";

/** A deterministic theme adapter: no OS query, no native call. */
export function fakeThemeAdapter(): ThemeAdapter {
  return {
    mediaTheme: (): EffectiveTheme => "light",
    async nativeTheme() {
      return null;
    },
    async setNativeTheme() {},
    async setNativeBackground() {},
    async show() {},
    onOsThemeChange() {
      return () => undefined;
    },
  };
}

export function renderApp(
  locale: CatalogLocale = "en",
  options: FakeTransportOptions = {},
): { fake: FakeDesktop; view: RenderResult } {
  window.localStorage.setItem(LOCALE_STORAGE_KEY, locale);
  const fake = fakeDesktopTransport(options);
  const api = createDesktopApi(fake.transport);
  const controller = createThemeController({
    store: createPreferenceStore(browserStorage),
    adapter: fakeThemeAdapter(),
    apply: () => undefined,
  });
  const view = render(
    createElement(
      ThemeProvider,
      { controller },
      createElement(I18nProvider, null, createElement(App, { api })),
    ),
  );
  return { fake, view };
}

/** Lets the App's startup effects and fake-transport promises settle. */
export async function settle(turns = 24): Promise<void> {
  await act(async () => {
    for (let step = 0; step < turns; step += 1) await Promise.resolve();
  });
}
