// The first-run welcome tour: what Seeky is, how to search, one download with
// one progress bar, the hardware calibration the engine offers on a machine
// with a supported GPU, and the first folder. It is a modal the user can close
// at any step; closing never stops a running download or the speed check, and
// search keeps working underneath (ADR-0018, ADR-0073). Every string comes from
// the en/pt catalogs.
import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import type { ProviderBenchmarkReport } from "../api/types.ts";
import { Icon } from "../components/Icon.tsx";
import { useI18n } from "../i18n/I18nProvider";
import type { MessageKey } from "../i18n/messages.ts";
import { DownloadProgress } from "../provisioning/DownloadProgress.tsx";
import type { BenchmarkRoutingLine } from "../settings/providers.ts";
import {
  SEARCH_TIPS,
  calibrateView,
  onboardingSteps,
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
  /** Whether this host gets the hardware calibrate step (ADR-0073). */
  calibrate: boolean;
  /** The quick CPU-vs-GPU check the calibrate step runs and shows. */
  benchmark: {
    running: boolean;
    report: ProviderBenchmarkReport | null;
    error: MessageKey | null;
  };
  /** Start the speed check; Skip, Back, Next, and Close stay available. */
  onCalibrate(): void;
  /** Discard calibration measurements when the user skips (ADR-0073 Decision 6). */
  onSkipCalibration?: () => void;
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
  calibrate,
  benchmark,
  onCalibrate,
  onSkipCalibration,
  onDownload,
  onAddFolder,
  onClose,
}: OnboardingProps) {
  const { i18n } = useI18n();
  const { t } = i18n;
  const [step, setStep] = useState<OnboardingStep>(initialStep);
  const dialogRef = useRef<HTMLDivElement>(null);
  const nextRef = useRef<HTMLButtonElement>(null);
  // The steps of this host's tour: `calibrate` only when it can calibrate
  // (ADR-0073), so a CPU-only machine walks four steps, not five. Keep
  // `calibrate` in the list while currently on it so completing calibration
  // (which flips `calibrate` to false) never shrinks `steps` mid-step.
  const steps = onboardingSteps(calibrate || step === "calibrate");
  const index = Math.max(0, steps.indexOf(step));
  const last = index === steps.length - 1;
  // D3: the check starts by itself on entering, once. Skip, Back, Next, and
  // Close stay available the whole time, so the tour never blocks (ADR-0018).
  const [benchmarkStarted, setBenchmarkStarted] = useState(false);
  const calibrateState = calibrateView({
    step: steps[index],
    downloadReady: download.ready,
    started: benchmarkStarted,
    running: benchmark.running,
    report: benchmark.report,
    error: benchmark.error,
  });
  useEffect(() => {
    if (!calibrateState.start) return;
    setBenchmarkStarted(true);
    onCalibrate();
  }, [calibrateState.start, onCalibrate]);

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
    setStep(steps[index + 1]);
  }

  function back() {
    if (index > 0) setStep(steps[index - 1]);
  }

  /**
   * Skip (use CPU): discard calibration measurements and advance to the next
   * step so Auto stays on CPU until the user runs a check in Settings
   * (ADR-0073 Decision 6, P1).
   */
  function skipCalibration() {
    onSkipCalibration?.();
    setStep(steps[index + 1]);
  }

  /**
   * Capability-level per-role line for onboarding (ADR-0073 Decision 8,
   * Vision §5.2): role label and chosen target (CPU/GPU) or status, without
   * model identifiers, percentage speedups, or GPU device indices.
   */
  function routingLineText(line: BenchmarkRoutingLine): string {
    const role = t(line.roleKey);
    const value =
      line.target === null
        ? t(line.statusKey)
        : line.target === "CPU"
          ? t("search.tour.calibrate.targetCpu")
          : t("search.tour.calibrate.targetGpu");
    return t("search.tour.calibrate.roleLine", { role, value });
  }

  // The download names the WebGPU pack whenever this host's plan still has it
  // to fetch, before and during the download (ADR-0073 decision 4).
  const withWebgpu = download.webgpuBytes !== null && download.webgpuBytes > 0;
  const whatLabel = withWebgpu
    ? t("search.tour.download.whatWebgpu")
    : t("search.tour.download.what");

  /** One part's figure: its size before, its count while, Done after. */
  function partStatus(received: number, total: number, started: boolean) {
    if (!download.busy) return i18n.bytes(total);
    if (received >= total) return t("search.tour.download.partDone");
    if (received === 0 && !started)
      return t("search.tour.download.partWaiting");
    return t("provisioning.download.progress", {
      received: i18n.bytes(received),
      total: i18n.bytes(total),
    });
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
            <img className="onboarding-mark" src="/seeky.png" alt="" />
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
            <p className="onboarding-lead">{t("search.tour.tips.chips")}</p>
          </div>
        )}

        {step === "download" && (
          <div className="onboarding-body">
            <h2 id="onboarding-title">{t("search.tour.download.title")}</h2>
            <p className="onboarding-lead">
              {download.ready
                ? t("search.tour.download.ready")
                : withWebgpu
                  ? t("search.tour.download.bodyWebgpu")
                  : t("search.tour.download.body")}
            </p>
            {!downloadAvailable && (
              <p className="muted">{t("search.tour.download.unavailable")}</p>
            )}
            {downloadAvailable && !download.ready && (
              <div className="download-box">
                <div className="download-head">
                  <strong>{whatLabel}</strong>
                  {!download.busy && (
                    <span className="muted">{i18n.bytes(download.total)}</span>
                  )}
                </div>
                {withWebgpu && download.webgpuBytes !== null && (
                  <ul className="download-breakdown">
                    <li>
                      <span>{t("search.tour.download.itemCore")}</span>
                      <span className="muted">
                        {partStatus(
                          download.coreReceived,
                          download.coreBytes,
                          true,
                        )}
                      </span>
                    </li>
                    <li>
                      <span>{t("search.tour.download.itemWebgpu")}</span>
                      <span className="muted">
                        {partStatus(
                          download.webgpuReceived,
                          download.webgpuBytes,
                          download.coreReceived >= download.coreBytes,
                        )}
                      </span>
                    </li>
                  </ul>
                )}
                {download.busy && (
                  <DownloadProgress label={whatLabel} progress={download} />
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
            {download.ready && download.webgpu === "installed" && (
              <p className="download-done">
                <span className="watch-dot" aria-hidden="true" />
                {t("search.tour.download.webgpuInstalled")}
              </p>
            )}
            {download.ready &&
              download.webgpu === "missing" &&
              downloadAvailable && (
                <div className="download-box">
                  <p className="muted">
                    {t("search.tour.download.webgpuMissing")}
                  </p>
                  <button
                    type="button"
                    className="secondary"
                    onClick={onDownload}
                  >
                    {t("search.tour.download.webgpuAction", {
                      size: i18n.bytes(download.total),
                    })}
                  </button>
                </div>
              )}
          </div>
        )}

        {step === "calibrate" && (
          <div className="onboarding-body">
            <h2 id="onboarding-title">{t("search.tour.calibrate.title")}</h2>
            <p className="onboarding-lead">{t("search.tour.calibrate.body")}</p>
            {calibrateState.phase === "blocked" && (
              <p className="muted">{t("search.tour.calibrate.waiting")}</p>
            )}
            {calibrateState.phase === "starting" && (
              <p className="muted">{t("search.tour.calibrate.starting")}</p>
            )}
            {calibrateState.phase === "running" && (
              <p className="calibrate-progress" role="status">
                <span className="spinner" aria-hidden="true" />
                {t("settings.benchmark.running")}
              </p>
            )}
            {calibrateState.phase === "failed" && (
              <p className="diagnostics-error" role="alert">
                {t("search.tour.calibrate.failed")}
              </p>
            )}
            {calibrateState.phase === "done" && (
              <div className="calibrate-summary">
                <strong>{t("search.tour.calibrate.summaryTitle")}</strong>
                <ul className="benchmark-routing-list">
                  {calibrateState.lines.map((line) => (
                    <li key={line.role} className="muted">
                      {routingLineText(line)}
                    </li>
                  ))}
                </ul>
              </div>
            )}
            {calibrateState.phase !== "done" && (
              <button
                type="button"
                className="secondary"
                onClick={skipCalibration}
              >
                {t("search.tour.calibrate.skip")}
              </button>
            )}
            <p className="muted">{t("search.tour.calibrate.note")}</p>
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
            {steps.map((name) => (
              <span key={name} className={name === step ? "active" : ""} />
            ))}
          </div>
          <span className="sr-only">
            {t("search.tour.stepOf", {
              step: index + 1,
              total: steps.length,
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
