// The first-run welcome tour: what Seeky is, how to search, one download with
// one progress bar, and the first folder. It is a modal the user can close at
// any step; closing never stops a running download, and search keeps working
// underneath (ADR-0018). Every string comes from the en/pt catalogs.
import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { Icon } from "../components/Icon.tsx";
import { useI18n } from "../i18n/I18nProvider";
import {
  ONBOARDING_STEPS,
  SEARCH_TIPS,
  type DownloadView,
  type OnboardingStep,
} from "./onboarding.ts";

export type OnboardingProps = {
  /** The step the tour opens on (the search tips reopen on `search`). */
  initialStep?: OnboardingStep;
  download: DownloadView;
  /** False when this build cannot plan the download; the step says so. */
  downloadAvailable: boolean;
  folderCount: number;
  onDownload(): void;
  onAddFolder(): void;
  /** Close the tour; it does not open by itself again. */
  onClose(): void;
};

export function Onboarding({
  initialStep = "welcome",
  download,
  downloadAvailable,
  folderCount,
  onDownload,
  onAddFolder,
  onClose,
}: OnboardingProps) {
  const { i18n } = useI18n();
  const { t } = i18n;
  const [step, setStep] = useState<OnboardingStep>(initialStep);
  const dialogRef = useRef<HTMLDivElement>(null);
  const nextRef = useRef<HTMLButtonElement>(null);
  const index = ONBOARDING_STEPS.indexOf(step);
  const last = index === ONBOARDING_STEPS.length - 1;

  // Each step lands on its forward action, so Enter walks the tour.
  useEffect(() => {
    nextRef.current?.focus();
  }, [step]);

  /** Keeps Tab inside the dialog while it is open. */
  function trapTab(event: KeyboardEvent<HTMLDivElement>) {
    const dialog = dialogRef.current;
    if (dialog === null) return;
    const focusable = Array.from(
      dialog.querySelectorAll<HTMLElement>(
        "button:not(:disabled), summary, [href], [tabindex='0']",
      ),
    );
    if (focusable.length === 0) return;
    const first = focusable[0];
    const lastItem = focusable[focusable.length - 1];
    if (event.shiftKey && document.activeElement === first) {
      event.preventDefault();
      lastItem.focus();
    } else if (!event.shiftKey && document.activeElement === lastItem) {
      event.preventDefault();
      first.focus();
    }
  }

  function next() {
    if (last) {
      onClose();
      return;
    }
    setStep(ONBOARDING_STEPS[index + 1]);
  }

  function back() {
    if (index > 0) setStep(ONBOARDING_STEPS[index - 1]);
  }

  return (
    <div className="modal-backdrop">
      <div
        ref={dialogRef}
        className="onboarding"
        role="dialog"
        aria-modal="true"
        aria-labelledby="onboarding-title"
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.preventDefault();
            onClose();
          } else if (event.key === "Tab") {
            trapTab(event);
          }
        }}
      >
        <button
          type="button"
          className="onboarding-close icon-button"
          onClick={onClose}
          aria-label={t("search.tour.action.close")}
        >
          <Icon name="x" />
        </button>

        {step === "welcome" && (
          <div className="onboarding-body">
            <div className="onboarding-mark" aria-hidden="true">
              s
            </div>
            <h2 id="onboarding-title">{t("search.tour.welcome.title")}</h2>
            <p className="onboarding-lead">{t("search.tour.welcome.body")}</p>
            <ul className="onboarding-points">
              <li>
                <Icon name="search" />
                <div>
                  <strong>{t("search.tour.welcome.meaning.title")}</strong>
                  <span>{t("search.tour.welcome.meaning.body")}</span>
                </div>
              </li>
              <li>
                <Icon name="database" />
                <div>
                  <strong>{t("search.tour.welcome.local.title")}</strong>
                  <span>{t("search.tour.welcome.local.body")}</span>
                </div>
              </li>
              <li>
                <Icon name="bolt" />
                <div>
                  <strong>{t("search.tour.welcome.cpu.title")}</strong>
                  <span>{t("search.tour.welcome.cpu.body")}</span>
                </div>
              </li>
            </ul>
          </div>
        )}

        {step === "search" && (
          <div className="onboarding-body">
            <h2 id="onboarding-title">{t("search.tour.tips.title")}</h2>
            <p className="onboarding-lead">{t("search.tour.tips.body")}</p>
            <dl className="tip-list">
              {SEARCH_TIPS.map((tip) => (
                <div className="tip-row" key={tip.example}>
                  <dt>
                    <code>{t(tip.example)}</code>
                  </dt>
                  <dd>{t(tip.description)}</dd>
                </div>
              ))}
            </dl>
          </div>
        )}

        {step === "download" && (
          <div className="onboarding-body">
            <h2 id="onboarding-title">{t("search.tour.download.title")}</h2>
            <p className="onboarding-lead">
              {download.ready
                ? t("search.tour.download.ready")
                : t("search.tour.download.body")}
            </p>
            {!downloadAvailable && (
              <p className="muted">{t("search.tour.download.unavailable")}</p>
            )}
            {downloadAvailable && !download.ready && (
              <div className="download-box">
                <div className="download-head">
                  <strong>{t("search.tour.download.what")}</strong>
                  <span className="muted">
                    {download.busy && download.percent !== null
                      ? t("search.tour.download.progress", {
                          received: i18n.bytes(download.received),
                          total: i18n.bytes(download.total),
                        })
                      : i18n.bytes(download.total)}
                  </span>
                </div>
                {download.busy && (
                  <div
                    className="download-bar"
                    role="progressbar"
                    aria-label={t("search.tour.download.what")}
                    aria-valuemin={0}
                    aria-valuemax={100}
                    aria-valuenow={download.percent ?? 0}
                  >
                    <span style={{ width: `${download.percent ?? 0}%` }} />
                  </div>
                )}
                {download.errorKey !== null && (
                  <p className="diagnostics-error" role="alert">
                    {t(download.errorKey)}
                  </p>
                )}
                <button
                  type="button"
                  className="primary"
                  onClick={onDownload}
                  disabled={download.busy}
                >
                  {download.busy
                    ? t("search.tour.download.running")
                    : download.errorKey !== null
                      ? t("search.tour.download.retry")
                      : t("search.tour.download.action")}
                </button>
                <p className="muted">{t("search.tour.download.note")}</p>
              </div>
            )}
            {download.ready && (
              <p className="download-done">
                <span className="watch-dot" aria-hidden="true" />
                {t("search.tour.download.done")}
              </p>
            )}
          </div>
        )}

        {step === "folder" && (
          <div className="onboarding-body">
            <h2 id="onboarding-title">{t("search.tour.folder.title")}</h2>
            <p className="onboarding-lead">
              {folderCount > 0
                ? t("search.tour.folder.existing", { count: folderCount })
                : t("search.tour.folder.body")}
            </p>
            <button type="button" className="primary" onClick={onAddFolder}>
              <Icon name="folder" />
              {t("search.tour.folder.action")}
            </button>
            <p className="muted">{t("search.tour.folder.note")}</p>
          </div>
        )}

        <div className="onboarding-foot">
          <div className="onboarding-dots" aria-hidden="true">
            {ONBOARDING_STEPS.map((name) => (
              <span key={name} className={name === step ? "active" : ""} />
            ))}
          </div>
          <span className="sr-only">
            {t("search.tour.stepOf", {
              step: index + 1,
              total: ONBOARDING_STEPS.length,
            })}
          </span>
          <div className="onboarding-nav">
            {index > 0 && (
              <button type="button" className="secondary" onClick={back}>
                {t("search.tour.action.back")}
              </button>
            )}
            <button
              ref={nextRef}
              type="button"
              className="primary"
              onClick={next}
            >
              {last
                ? t("search.tour.action.finish")
                : t("search.tour.action.next")}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
