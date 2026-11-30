// Mount helpers for the component suite (SPEC-0014 §4.14, WP-7.8). The real
// I18nProvider wraps each component, so both catalogs are exercised exactly as
// the app loads them; the locale is chosen through the documented preference
// key rather than a test-only injection.
import type { ReactNode } from "react";
import { cleanup, render, type RenderResult } from "@testing-library/react";
import { I18nProvider } from "../../src/i18n/I18nProvider.tsx";
import {
  LOCALE_STORAGE_KEY,
  type CatalogLocale,
} from "../../src/i18n/locale.ts";

/** Renders `ui` inside the real provider for `locale` ("en" by default). */
export function renderLocalized(
  ui: ReactNode,
  locale: CatalogLocale = "en",
): RenderResult {
  window.localStorage.setItem(LOCALE_STORAGE_KEY, locale);
  return render(<I18nProvider>{ui}</I18nProvider>);
}

/** Unmounts every rendered tree and forgets the stored locale. */
export function resetDom(): void {
  cleanup();
  window.localStorage.clear();
}

export { cleanup };
