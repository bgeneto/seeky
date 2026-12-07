// Settings About (SPEC-0014 R45, R47).
import { useState } from "react";
import pkg from "../../package.json" with { type: "json" };
import { Icon } from "../components/Icon.tsx";
import { useI18n } from "../i18n/I18nProvider.tsx";
import type { SettingsState } from "./controller.ts";
import { noticesAreEmpty, noticesText } from "./notices.ts";

export function AboutView({ state }: { state: SettingsState }) {
  const {
    i18n: { t },
  } = useI18n();
  const [noticesOpen, setNoticesOpen] = useState(false);

  return (
    <>
      <p className="settings-version">
        {t("settings.about.version", { version: pkg.version })}
      </p>
      <section className="settings-preference-group">
        <h3>{t("settings.privacy.title")}</h3>
        <p>{t("settings.privacy.body")}</p>
      </section>
      {/* R45: the engine's document, as plain text. Labels only are translated.
          The document is long, so the card is a disclosure, collapsed until
          the user asks for it; the title stays on the About page. */}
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
    </>
  );
}
