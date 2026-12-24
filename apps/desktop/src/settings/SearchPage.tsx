// Settings: how a search answers, and whether it is remembered
// (SPEC-0014 R76, R112, R113).
import {
  useEffect,
  useRef,
  type KeyboardEvent as ReactKeyboardEvent,
} from "react";
import { Switch } from "../components/Switch.tsx";
import { useI18n } from "../i18n/I18nProvider.tsx";
import { DownloadProgress } from "../provisioning/DownloadProgress.tsx";
import { downloadProgress } from "../provisioning/status.ts";
import { MAX_SEARCH_LIMIT, MIN_SEARCH_LIMIT } from "../search/resultLimit.ts";
import type {
  SavedSwitch,
  SettingsController,
  SettingsState,
} from "./controller.ts";
import { OtherPackNotice } from "./OtherPackNotice.tsx";
import { packEntries } from "./packs.ts";
import { rerankingView } from "./reranking.ts";

export function SearchPage({
  controller,
  state,
  searchLimit,
  onSearchLimitChange,
}: {
  controller: SettingsController;
  state: SettingsState;
  searchLimit: number;
  onSearchLimitChange(limit: number): void;
}) {
  const { i18n } = useI18n();
  const { t } = i18n;
  const saving = (name: SavedSwitch) => state.savingSwitches.includes(name);
  const packProgress =
    state.packProgress && downloadProgress(state.packProgress);
  const historySwitchRef = useRef<HTMLButtonElement>(null);
  const cancelDisableRef = useRef<HTMLButtonElement>(null);
  const confirmDisableRef = useRef<HTMLButtonElement>(null);
  const reranking = rerankingView(state.rerankingEnabled);
  const rerankPack =
    packEntries(state.packs).find((pack) => pack.kind === "rerank") ?? null;

  useEffect(() => {
    if (state.searchHistoryDisableDialogOpen) {
      cancelDisableRef.current?.focus();
    }
  }, [state.searchHistoryDisableDialogOpen]);

  // The open question pauses the recording of searches (R76), so it does not
  // outlive the page that shows it.
  useEffect(() => () => controller.cancelDisableSearchHistory(), [controller]);

  function cancelDisable() {
    controller.cancelDisableSearchHistory();
    historySwitchRef.current?.focus();
  }

  async function confirmDisable() {
    await controller.confirmDisableSearchHistory();
    historySwitchRef.current?.focus();
  }

  function onDisableDialogKeyDown(event: ReactKeyboardEvent<HTMLDivElement>) {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      cancelDisable();
      return;
    }
    if (event.key === "Tab") {
      const focusables = [
        cancelDisableRef.current,
        confirmDisableRef.current,
      ].filter((el): el is HTMLButtonElement => el !== null);
      if (focusables.length < 2) return;
      const current = document.activeElement;
      const first = focusables[0];
      const last = focusables[focusables.length - 1];
      if (event.shiftKey) {
        if (
          current === first ||
          !focusables.includes(current as HTMLButtonElement)
        ) {
          event.preventDefault();
          last.focus();
        }
      } else if (
        current === last ||
        !focusables.includes(current as HTMLButtonElement)
      ) {
        event.preventDefault();
        first.focus();
      }
    }
  }

  return (
    <div className="settings-preference-group">
      {/* WP-4.8 / U5 (D-0177): opt-in progressive reranking (10x1). Off by default. */}
      <div className="setting-card">
        <h3 className="panel-heading">{t("settings.search.title")}</h3>
        {/* SPEC-0014-R113: the cap applies when a new search starts. */}
        <div className="setting-row">
          <div className="setting-row-text">
            <label htmlFor="search-result-limit" className="setting-row-label">
              {t("settings.search.limit.label")}
            </label>
            <p id="search-result-limit-hint">
              {t("settings.search.limit.hint")}
            </p>
          </div>
          <div className="setting-range">
            <input
              id="search-result-limit"
              type="range"
              min={MIN_SEARCH_LIMIT}
              max={MAX_SEARCH_LIMIT}
              step={1}
              value={searchLimit}
              aria-describedby="search-result-limit-hint"
              onChange={(event) =>
                onSearchLimitChange(event.currentTarget.valueAsNumber)
              }
            />
            <output htmlFor="search-result-limit" aria-hidden="true">
              {i18n.number(searchLimit)}
            </output>
            <span className="setting-range-bounds" aria-hidden="true">
              <span>{i18n.number(MIN_SEARCH_LIMIT)}</span>
              <span>{i18n.number(MAX_SEARCH_LIMIT)}</span>
            </span>
          </div>
        </div>
        <div className="setting-row">
          <div className="setting-row-text">
            <div id="reranking-label" className="setting-row-label">
              {t(reranking.label)}
            </div>
            <p>{t(reranking.effect)}</p>
            <p className="muted">{t(reranking.note)}</p>
          </div>
          {rerankPack !== null && !rerankPack.installed ? (
            <button
              type="button"
              className="secondary"
              disabled={state.packAction !== null}
              onClick={() => void controller.installAndEnableRerankerPack()}
            >
              {state.packAction === "install" &&
              state.packActionKind === "rerank"
                ? t("settings.packs.rerank.status.installing")
                : t("settings.packs.rerank.action.installAndEnable", {
                    size: i18n.bytes(rerankPack.bytes),
                  })}
            </button>
          ) : (
            <Switch
              checked={reranking.value}
              busy={saving("reranking")}
              labelledBy="reranking-label"
              stateLabel={t(
                reranking.value
                  ? "settings.search.reranking.on"
                  : "settings.search.reranking.off",
              )}
              disabled={reranking.pending}
              onToggle={() =>
                void controller.setRerankingEnabled(!reranking.value)
              }
            />
          )}
        </div>
        {rerankPack !== null && !rerankPack.installed && (
          <OtherPackNotice state={state} kind="rerank" />
        )}
        {state.packAction === "install" &&
          state.packActionKind === "rerank" && (
            <DownloadProgress
              label={t(reranking.label)}
              progress={packProgress}
            />
          )}
        {(state.rerankingError !== null ||
          state.packError === "errors.settings.rerankPack") && (
          <p className="diagnostics-error" role="alert">
            {t(state.rerankingError ?? state.packError!)}
          </p>
        )}
      </div>

      {/* R76: one search-history switch, separate from the R47 privacy card. */}
      <div className="setting-card">
        <h3 className="panel-heading">{t("settings.history.label")}</h3>
        <div className="setting-row">
          <div className="setting-row-text">
            <div id="search-history-label" className="setting-row-label">
              {t("settings.history.switch")}
            </div>
            <p className="muted">{t("settings.history.hint")}</p>
          </div>
          <Switch
            ref={historySwitchRef}
            checked={state.searchHistoryEnabled === true}
            labelledBy="search-history-label"
            stateLabel={t(
              state.searchHistoryEnabled === true
                ? "settings.indexing.code.on"
                : "settings.indexing.code.off",
            )}
            disabled={state.searchHistoryEnabled === null}
            onToggle={() => {
              if (state.searchHistoryEnabled === true) {
                controller.requestDisableSearchHistory();
              } else {
                void controller.enableSearchHistory();
              }
            }}
          />
        </div>
        {state.searchHistoryError !== null && (
          <p className="diagnostics-error" role="alert">
            {t(state.searchHistoryError)}
          </p>
        )}
      </div>

      {state.searchHistoryDisableDialogOpen && (
        <div className="history-dialog-backdrop">
          <div
            role="dialog"
            aria-modal="true"
            aria-labelledby="settings-history-disable-title"
            className="history-dialog"
            onKeyDown={onDisableDialogKeyDown}
          >
            <h3 id="settings-history-disable-title">
              {t("settings.history.disable.title")}
            </h3>
            <p>{t("settings.history.disable.body")}</p>
            <div className="history-dialog-actions">
              <button
                ref={cancelDisableRef}
                type="button"
                className="secondary"
                onClick={cancelDisable}
              >
                {t("settings.history.disable.cancel")}
              </button>
              <button
                ref={confirmDisableRef}
                type="button"
                className="danger"
                onClick={() => void confirmDisable()}
              >
                {t("settings.history.disable.confirm")}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
