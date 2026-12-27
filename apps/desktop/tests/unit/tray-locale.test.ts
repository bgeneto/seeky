// SPEC-0014-R156: the tray menu speaks the language of the window.
import assert from "node:assert/strict";
import { afterEach, test } from "node:test";
import { act, cleanup, render } from "@testing-library/react";
import { createElement } from "react";
import { createDesktopApi } from "../../src/api/desktop.ts";
import { I18nProvider, useI18n } from "../../src/i18n/I18nProvider.tsx";
import {
  LOCALE_STORAGE_KEY,
  type CatalogLocale,
  type LocalePreference,
} from "../../src/i18n/locale.ts";
import { fakeDesktopTransport } from "./desktop-fixtures.ts";

afterEach(() => {
  cleanup();
  window.localStorage.clear();
});

test("the_tray_hears_the_language_at_the_start_and_after_a_change", async () => {
  window.localStorage.setItem(LOCALE_STORAGE_KEY, "pt");
  const fake = fakeDesktopTransport();
  const api = createDesktopApi(fake.transport);
  const onLocale = (locale: CatalogLocale) => void api.setTrayLocale(locale);
  let choose: (preference: LocalePreference) => void = () => assert.fail();
  function Settings() {
    choose = useI18n().setPreference;
    return null;
  }
  render(createElement(I18nProvider, { onLocale }, createElement(Settings)));
  const sent = () =>
    fake.invocations
      .filter((call) => call.command === "set_tray_locale")
      .map((call) => call.args);
  assert.deepEqual(sent(), [{ locale: "pt" }]);

  act(() => choose("en"));
  assert.deepEqual(sent(), [{ locale: "pt" }, { locale: "en" }]);
  // The same language again says nothing new.
  act(() => choose("en"));
  assert.equal(sent().length, 2);
});
