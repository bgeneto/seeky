// Settings About (SPEC-0014 R45, R47, R112).
import { useEffect, useRef, useState } from "react";
import pkg from "../../package.json" with { type: "json" };
import type { ExternalLinkId } from "../api/desktop.ts";
import { Icon, type IconName } from "../components/Icon.tsx";
import { useI18n } from "../i18n/I18nProvider.tsx";
import type { MessageKey } from "../i18n/messages.ts";
import type { SettingsController, SettingsState } from "./controller.ts";
import { noticesAreEmpty, noticesText } from "./notices.ts";

const RESOURCE_LINKS: ReadonlyArray<{
  id: ExternalLinkId;
  label: MessageKey;
  icon: IconName;
}> = [
  { id: "repository", label: "settings.about.links.github", icon: "code" },
  { id: "website", label: "settings.about.links.website", icon: "globe" },
  { id: "releases", label: "settings.about.links.releases", icon: "tag" },
  {
    id: "documentation",
    label: "settings.about.links.documentation",
    icon: "bookOpen",
  },
  { id: "issues", label: "settings.about.links.issues", icon: "alertCircle" },
];

export function AboutView({
  controller,
  state,
}: {
  controller: SettingsController;
  state: SettingsState;
}) {
  const {
    i18n: { t },
  } = useI18n();
  const [noticesOpen, setNoticesOpen] = useState(false);
  const [copiedVersion, setCopiedVersion] = useState(false);
  const copyTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(
    () => () => {
      if (copyTimerRef.current !== null) clearTimeout(copyTimerRef.current);
    },
    [],
  );

  const versionLabel = t("settings.about.version", { version: pkg.version });

  async function handleCopyVersion() {
    if (!navigator.clipboard?.writeText) return;
    try {
      await navigator.clipboard.writeText(versionLabel);
      setCopiedVersion(true);
      if (copyTimerRef.current !== null) clearTimeout(copyTimerRef.current);
      copyTimerRef.current = setTimeout(() => {
        setCopiedVersion(false);
        copyTimerRef.current = null;
      }, 2000);
    } catch {
      // Clipboard write unavailable in restricted contexts; ignore silently.
    }
  }

  function openLink(link: ExternalLinkId) {
    void controller.openExternalLink(link);
  }

  return (
    <div className="about-layout">
      <section className="setting-card about-hero">
        <div className="about-hero-header">
          <div className="about-identity">
            <img className="about-brand-mark" src="/seeky.png" alt="" />
            <div className="about-identity-text">
              <div className="about-title-row">
                <p className="settings-version">{versionLabel}</p>
                <span className="about-badge">{pkg.license}</span>
              </div>
              <p className="about-tagline">{t("settings.about.tagline")}</p>
            </div>
          </div>
          <button
            type="button"
            className="secondary about-copy-btn"
            onClick={() => void handleCopyVersion()}
          >
            <Icon name={copiedVersion ? "check" : "copy"} />
            <span>
              {copiedVersion
                ? t("settings.about.copied")
                : t("settings.about.copyVersion")}
            </span>
          </button>
        </div>

        <p className="about-description">{t("settings.about.description")}</p>

        <dl
          className="about-meta"
          aria-label={t("settings.about.details.title")}
        >
          <div className="about-meta-row">
            <dt>{t("settings.about.details.author")}</dt>
            <dd>
              <span>Bernhard Enders</span>
              <span className="about-meta-sep" aria-hidden="true">
                ·
              </span>
              <button
                type="button"
                className="about-inline-link"
                onClick={() => openLink("author")}
              >
                @bgeneto
              </button>
            </dd>
          </div>
          <div className="about-meta-row">
            <dt>{t("settings.about.details.license")}</dt>
            <dd>
              <button
                type="button"
                className="about-inline-link"
                onClick={() => openLink("license")}
              >
                {pkg.license}
              </button>
            </dd>
          </div>
          <div className="about-meta-row">
            <dt>{t("settings.about.details.repository")}</dt>
            <dd>
              <button
                type="button"
                className="about-inline-link"
                onClick={() => openLink("repository")}
              >
                github.com/bgeneto/seeky
              </button>
            </dd>
          </div>
          <div className="about-meta-row">
            <dt>{t("settings.about.details.website")}</dt>
            <dd>
              <button
                type="button"
                className="about-inline-link"
                onClick={() => openLink("website")}
              >
                bgeneto.github.io/seeky
              </button>
            </dd>
          </div>
        </dl>

        <div
          className="about-links"
          role="group"
          aria-label={t("settings.about.links.title")}
        >
          {RESOURCE_LINKS.map((item) => (
            <button
              key={item.id}
              type="button"
              className="secondary about-link-btn"
              onClick={() => openLink(item.id)}
            >
              <Icon name={item.icon} />
              <span>{t(item.label)}</span>
              <span className="about-link-ext" aria-hidden="true">
                <Icon name="externalLink" />
              </span>
            </button>
          ))}
        </div>

        {state.externalLinkError !== null && (
          <p className="diagnostics-error about-link-error" role="alert">
            {t(state.externalLinkError)}
          </p>
        )}
      </section>

      {/* R47: static localized privacy statement; no consent or telemetry controls. */}
      <section className="setting-card about-privacy">
        <div className="about-privacy-header">
          <Icon name="shield" />
          <h3>{t("settings.privacy.title")}</h3>
        </div>
        <p>{t("settings.privacy.body")}</p>
      </section>

      {/* R45: the engine's document, as plain text. Labels only are translated.
          The document is long, so the card is a disclosure, collapsed until
          the user asks for it; the title stays on the About page. */}
      <div className="setting-card settings-disclosure about-notices">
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

      <p className="about-footer">{t("settings.about.footer")}</p>
    </div>
  );
}
