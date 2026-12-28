// Settings: the optional packs (SPEC-0014 R46, R80, R81, R112).
import { useI18n } from "../i18n/I18nProvider.tsx";
import { DownloadProgress } from "../provisioning/DownloadProgress.tsx";
import { downloadProgress } from "../provisioning/status.ts";
import type { SettingsController, SettingsState } from "./controller.ts";
import { packEntries } from "./packs.ts";

export function PacksPage({
  controller,
  state,
}: {
  controller: SettingsController;
  state: SettingsState;
}) {
  const { i18n } = useI18n();
  const { t } = i18n;
  const packProgress =
    state.packProgress && downloadProgress(state.packProgress);
  // R46: only a pack the engine's capability list supports is rendered.
  const packs = packEntries(state.packs, state.ocrUpdate);

  return (
    <div className="settings-preference-group">
      {state.packs?.length === 0 && (
        <p className="muted">{t("settings.packs.empty")}</p>
      )}
      {state.packs === null && state.packsError !== null && (
        <p className="diagnostics-error" role="alert">
          {t(state.packsError)}
        </p>
      )}
      {packs.length > 0 && (
        <div className="setting-card">
          <p className="muted">{t("settings.packs.note")}</p>
          <ul className="pack-list">
            {packs.map((pack) => (
              <li key={pack.id} className="pack-row">
                <div className="pack-row-head">
                  <strong>
                    {pack.label === null ? pack.id : t(pack.label)}
                  </strong>
                  <span className="pill">{t(pack.state)}</span>
                </div>
                {pack.description !== null && (
                  <p className="muted">{t(pack.description)}</p>
                )}
                <div className="pack-row-foot">
                  <div className="pack-meta">
                    {pack.kind === "webgpu" ? (
                      <>
                        <span>
                          {t("settings.packs.webgpu.downloadSize", {
                            size: i18n.bytes(pack.bytes),
                          })}
                        </span>
                        <span>
                          {t("settings.packs.webgpu.installedSize", {
                            size: i18n.bytes(pack.installedBytes),
                          })}
                        </span>
                      </>
                    ) : (
                      <span>
                        <span className="pack-meta-label">
                          {t("settings.packs.size")}
                        </span>
                        <span>{i18n.bytes(pack.bytes)}</span>
                      </span>
                    )}
                    <span>
                      <span className="pack-meta-label">
                        {t("settings.packs.licence")}
                      </span>
                      <span>{pack.spdx}</span>
                    </span>
                  </div>
                  {pack.action === "update" && (
                    <button
                      type="button"
                      className="secondary"
                      disabled={state.ocrUpdateRequested}
                      onClick={() => void controller.updateOcrPack()}
                    >
                      {t("settings.packs.ocr.action.update")}
                    </button>
                  )}
                  {(pack.action === "install" || pack.action === "remove") && (
                    <button
                      type="button"
                      className="secondary"
                      disabled={state.packAction !== null}
                      onClick={() => {
                        if (pack.kind === "rerank") {
                          if (pack.action === "install") {
                            void controller.installRerankerPack();
                          } else if (pack.action === "remove") {
                            void controller.removeRerankerPack();
                          }
                        } else if (pack.action === "install") {
                          void controller.installWebgpuPack();
                        } else if (pack.action === "remove") {
                          void controller.removeWebgpuPack();
                        }
                      }}
                    >
                      {state.packAction === "install" &&
                      state.packActionKind === pack.kind &&
                      pack.action === "install"
                        ? t(
                            pack.kind === "rerank"
                              ? "settings.packs.rerank.status.installing"
                              : "settings.packs.webgpu.status.installing",
                          )
                        : state.packAction === "remove" &&
                            state.packActionKind === pack.kind &&
                            pack.action === "remove"
                          ? t(
                              pack.kind === "rerank"
                                ? "settings.packs.rerank.status.removing"
                                : "settings.packs.webgpu.status.removing",
                            )
                          : t(
                              pack.kind === "rerank"
                                ? pack.action === "install"
                                  ? "settings.packs.rerank.action.install"
                                  : "settings.packs.rerank.action.remove"
                                : pack.action === "install"
                                  ? "settings.packs.webgpu.action.install"
                                  : "settings.packs.webgpu.action.remove",
                            )}
                    </button>
                  )}
                </div>
                {(pack.kind === "webgpu" || pack.kind === "rerank") &&
                  state.packAction === "install" &&
                  state.packActionKind === pack.kind && (
                    <DownloadProgress
                      label={pack.label === null ? pack.id : t(pack.label)}
                      progress={packProgress}
                    />
                  )}
              </li>
            ))}
          </ul>
          {state.packError !== null && (
            <p className="diagnostics-error" role="alert">
              {t(state.packError)}
            </p>
          )}
          {state.packRestart && (
            <p className="muted">
              {t("settings.packs.webgpu.notice.restartToCpu")}
            </p>
          )}
        </div>
      )}
    </div>
  );
}
