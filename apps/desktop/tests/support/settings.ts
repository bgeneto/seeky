// Opens one page of Settings, as the user does (SPEC-0014-R112).
import { act, fireEvent, screen, within } from "@testing-library/react";
import type { CatalogLocale } from "../../src/i18n/locale.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };

export const PAGE_LABELS = {
  general: "settings.navigation.general",
  search: "settings.navigation.search",
  indexing: "settings.navigation.indexing",
  performance: "settings.navigation.performance",
  packs: "settings.packs.title",
  diagnostics: "settings.navigation.diagnostics",
  about: "settings.about.title",
} as const;

export type PageName = keyof typeof PAGE_LABELS;

export const PAGES = Object.keys(PAGE_LABELS) as PageName[];

export function settingsNavigation(locale: CatalogLocale = "en"): HTMLElement {
  const catalog = locale === "pt" ? pt : en;
  return screen.getByRole("navigation", {
    name: catalog["settings.navigation.label"],
  });
}

export async function openSettingsPage(
  page: PageName,
  locale: CatalogLocale = "en",
): Promise<void> {
  const catalog = locale === "pt" ? pt : en;
  fireEvent.click(
    within(settingsNavigation(locale)).getByRole("button", {
      name: catalog[PAGE_LABELS[page]],
    }),
  );
  await act(async () => {
    for (let step = 0; step < 12; step += 1) await Promise.resolve();
  });
}
