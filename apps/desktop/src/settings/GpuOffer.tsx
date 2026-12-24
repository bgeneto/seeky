// The suggestion to install the GPU pack (SPEC-0014 R44): at most one offer per
// session, and nothing is downloaded.
import { useI18n } from "../i18n/I18nProvider.tsx";
import type { SettingsController, SettingsState } from "./controller.ts";

export function GpuOffer({
  controller,
  state,
  onOpenPerformance,
}: {
  controller: SettingsController;
  state: SettingsState;
  /** The page with the control the offer names; absent when it is this one. */
  onOpenPerformance?(): void;
}) {
  const {
    i18n: { t },
  } = useI18n();
  const installed = state.packs?.some(
    (pack) => pack.kind === "webgpu" && pack.installed,
  );
  if (state.offer === null || installed) return null;
  return (
    <>
      <div className="gpu-offer" role="status">
        <div>
          <strong>{t("settings.gpuTier.title")}</strong>
          <p>{t("settings.gpuTier.body")}</p>
        </div>
        <div className="setting-row-actions">
          {onOpenPerformance && (
            <button
              type="button"
              className="secondary"
              onClick={onOpenPerformance}
            >
              {t("settings.gpuTier.open")}
            </button>
          )}
          <button
            type="button"
            className="secondary"
            onClick={() => controller.dismissGpuOffer()}
          >
            {t("common.action.dismiss")}
          </button>
        </div>
      </div>
      {state.offerError !== null && (
        <p className="diagnostics-error" role="alert">
          {t(state.offerError)}
        </p>
      )}
    </>
  );
}
