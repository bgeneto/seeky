// Settings: where the models run, and how fast (SPEC-0014 R42-R44, R82, R83,
// R103, R112).
import { Switch } from "../components/Switch.tsx";
import { useI18n } from "../i18n/I18nProvider.tsx";
import { DownloadProgress } from "../provisioning/DownloadProgress.tsx";
import { downloadProgress } from "../provisioning/status.ts";
import type { Status } from "../types.ts";
import type { SettingsController, SettingsState } from "./controller.ts";
import { GpuDevicePicker } from "./GpuDevicePicker.tsx";
import { GpuOffer } from "./GpuOffer.tsx";
import { OtherPackNotice } from "./OtherPackNotice.tsx";
import { packEntries } from "./packs.ts";
import {
  benchmarkGpuLabel,
  benchmarkHeadline,
  policyOptions,
  selectedPolicy,
} from "./providers.ts";

export function PerformancePage({
  controller,
  state,
  status,
  probing,
  onChoosePolicy,
  onShowBenchmark,
}: {
  controller: SettingsController;
  state: SettingsState;
  status: Status | null;
  /** The policy the app is probing, or `null` (R43). */
  probing: string | null;
  /** The app calls `probe_backend`, so a new session uses the policy. */
  onChoosePolicy(policy: string): void | Promise<void>;
  onShowBenchmark(): void;
}) {
  const { i18n } = useI18n();
  const { t } = i18n;
  const benchmarkGpu = benchmarkGpuLabel(state.benchmarkReport);
  const policies = policyOptions(status?.available_backends);
  const selected = selectedPolicy(status?.backend);
  // The WebGPU card installs the pack directly when the engine offers it but
  // it is not installed yet; Optional packs stays the detailed view.
  const webgpuPack =
    packEntries(state.packs).find((pack) => pack.kind === "webgpu") ?? null;
  // SPEC-0014-R83: off when nothing is known.
  const backgroundGpuOn = state.useGpuForBackgroundIndexing ?? false;
  const installingWebgpu =
    state.packAction === "install" && state.packActionKind === "webgpu";

  return (
    <div className="settings-preference-group">
      <GpuOffer controller={controller} state={state} />
      {/* Only after a dismissal: a way to bring the suggestion back. */}
      {state.offer === null && state.offerDismissed && (
        <div className="gpu-reset">
          <p>{t("settings.gpuTier.dismissed")}</p>
          <button
            type="button"
            className="secondary"
            onClick={() => controller.resetGpuOffer()}
          >
            {t("settings.gpuTier.reset")}
          </button>
        </div>
      )}
      {state.offer === null && state.offerError !== null && (
        <p className="diagnostics-error" role="alert">
          {t(state.offerError)}
        </p>
      )}

      {/* R42/R43: Auto, CPU, and each validated backend the engine reports. */}
      <div className="setting-card">
        <h3 className="panel-heading">{t("settings.provider.title")}</h3>
        <p className="muted">{t("settings.provider.description")}</p>
        <div className="backend-grid">
          {policies.map((policy) => {
            const active = selected === policy.id;
            // WebGPU on a machine the engine offers the pack for: the card is
            // the install action until the pack is installed. An installed
            // pack is usable at once (SPEC-0012-R39), so once the engine still
            // does not offer WebGPU the card is simply unavailable.
            const gpuPack =
              policy.id === "webgpu" && !policy.available ? webgpuPack : null;
            const installable = gpuPack !== null && !gpuPack.installed;
            const installing = installable && installingWebgpu;
            return (
              <button
                key={policy.id}
                className={`backend-option ${active ? "selected" : ""} ${!policy.available && !installable ? "unavailable" : ""} ${installable ? "installable" : ""}`}
                onClick={() => {
                  if (installable) {
                    void controller.installWebgpuPack();
                    return;
                  }
                  void (async () => {
                    await controller.setPolicy(policy.id);
                    await onChoosePolicy(policy.id);
                    await controller.refreshRouting();
                  })();
                }}
                disabled={
                  installable
                    ? state.packAction !== null
                    : !policy.available || probing !== null
                }
                aria-pressed={active}
              >
                <div className="backend-option-head">
                  <strong>{t(policy.label)}</strong>
                  {active && (
                    <span className="pill">{t("settings.backend.active")}</span>
                  )}
                  {installable && (
                    <span className="pill">
                      {t(
                        installing
                          ? "settings.backend.webgpu.installing"
                          : "settings.backend.webgpu.install",
                      )}
                    </span>
                  )}
                  {!policy.available && !installable && (
                    <span className="pill muted">
                      {t("settings.backend.unavailable")}
                    </span>
                  )}
                </div>
                <div className="backend-option-detail">{t(policy.detail)}</div>
                <p>
                  {installable && gpuPack !== null
                    ? t("settings.backend.webgpu.installHint", {
                        size: i18n.bytes(gpuPack.bytes),
                      })
                    : t(policy.description)}
                </p>
                {(probing === policy.id || installing) && (
                  <span className="spinner inline" />
                )}
              </button>
            );
          })}
        </div>
        {installingWebgpu && (
          <DownloadProgress
            label={t("settings.packs.webgpu.title")}
            progress={
              state.packProgress && downloadProgress(state.packProgress)
            }
          />
        )}
        {webgpuPack !== null && !webgpuPack.installed && (
          <OtherPackNotice state={state} kind="webgpu" />
        )}
        <GpuDevicePicker
          controller={controller}
          installed={webgpuPack?.installed ?? false}
        />
        {state.policyError !== null && (
          <p className="diagnostics-error" role="alert">
            {t(state.policyError)}
          </p>
        )}
        {state.packError === "errors.settings.pack" &&
          webgpuPack !== null &&
          !webgpuPack.installed && (
            <p className="diagnostics-error" role="alert">
              {t(state.packError)}
            </p>
          )}
        {/* SPEC-0014-R83: shown only while the WebGPU pack is installed. */}
        {webgpuPack?.installed && (
          <div className="setting-row">
            <div className="setting-row-text">
              <div
                id="background-indexing-gpu-label"
                className="setting-row-label"
              >
                {t("settings.packs.webgpu.backgroundIndexing.label")}
              </div>
              <p className="muted">
                {t("settings.packs.webgpu.backgroundIndexing.hint")}
              </p>
            </div>
            <Switch
              checked={backgroundGpuOn}
              busy={state.savingSwitches.includes("backgroundGpu")}
              labelledBy="background-indexing-gpu-label"
              stateLabel={t(
                backgroundGpuOn
                  ? "settings.indexing.code.on"
                  : "settings.indexing.code.off",
              )}
              onToggle={() => {
                void controller.setUseGpuForBackgroundIndexing(
                  !backgroundGpuOn,
                );
              }}
            />
          </div>
        )}
        {webgpuPack?.installed &&
          state.useGpuForBackgroundIndexingError !== null && (
            <p className="diagnostics-error" role="alert">
              {t(state.useGpuForBackgroundIndexingError)}
            </p>
          )}
        {policies.some((p) => p.id === "webgpu" && p.available) && (
          <div className="setting-row setting-row-with-actions">
            <div className="setting-row-text">
              <div
                className={
                  state.benchmarkReport === null
                    ? "setting-row-detail"
                    : "setting-row-label"
                }
              >
                {state.benchmarkReport === null
                  ? t("settings.benchmark.hint")
                  : (() => {
                      const headline = benchmarkHeadline(state.benchmarkReport);
                      return headline.pct !== undefined &&
                        headline.factor !== undefined
                        ? t(headline.key, {
                            pct: headline.pct,
                            factor: i18n.number(headline.factor),
                          })
                        : t(headline.key);
                    })()}
              </div>
              {benchmarkGpu !== null && (
                <div className="setting-row-detail">
                  {t("settings.benchmark.gpuTested", { gpu: benchmarkGpu })}
                </div>
              )}
              {state.benchmarkError !== null && (
                <div className="benchmark-error" role="alert">
                  {t(state.benchmarkError)}
                </div>
              )}
            </div>
            <div className="setting-row-actions">
              {state.benchmarkReport !== null && (
                <button
                  type="button"
                  className="secondary"
                  onClick={onShowBenchmark}
                >
                  {t("settings.navigation.viewSpeedTest")}
                </button>
              )}
              <button
                type="button"
                className="secondary"
                disabled={state.benchmarkRunning}
                onClick={() => {
                  void controller.runProviderBenchmark();
                }}
              >
                {state.benchmarkRunning
                  ? t("settings.benchmark.running")
                  : t("settings.benchmark.action")}
              </button>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
