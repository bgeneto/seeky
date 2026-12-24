// Settings: what goes into the index (SPEC-0014 R63, R99, R112, R129).
import { useRef, useState } from "react";
import { ConfirmDialog } from "../components/ConfirmDialog.tsx";
import { Switch } from "../components/Switch.tsx";
import type { ExclusionsController } from "../exclusions/controller.ts";
import { PatternExclusions } from "../exclusions/PatternExclusions.tsx";
import { useI18n } from "../i18n/I18nProvider.tsx";
import { codeIndexingView } from "./codeIndexing.ts";
import type {
  SavedSwitch,
  SettingsController,
  SettingsState,
} from "./controller.ts";
import { imageOcrView } from "./imageOcr.ts";

export function IndexingPage({
  controller,
  state,
  exclusions,
}: {
  controller: SettingsController;
  state: SettingsState;
  /** "Ignore by name" (R129); absent hides the control. */
  exclusions?: ExclusionsController;
}) {
  const {
    i18n: { t },
  } = useI18n();
  const saving = (name: SavedSwitch) => state.savingSwitches.includes(name);
  // Turning source code or image text off deletes the entries of that class,
  // so it asks first (F6 of the 2026-12-03 critique; SPEC-0014 R63, R99).
  const [classToDisable, setClassToDisable] = useState<
    "code" | "imageOcr" | null
  >(null);
  const codeSwitchHost = useRef<HTMLDivElement>(null);
  const imageOcrSwitchHost = useRef<HTMLDivElement>(null);
  function closeClassDialog() {
    const host =
      classToDisable === "code" ? codeSwitchHost : imageOcrSwitchHost;
    setClassToDisable(null);
    host.current?.querySelector("button")?.focus();
  }
  const codeIndexing = codeIndexingView(state.codeIndexing);
  const imageOcr = imageOcrView(state.imageOcr, state.ocrEnabled);

  return (
    <>
      <div className="setting-card">
        <h4 className="panel-heading">{t("settings.indexing.title")}</h4>
        {/* WP-3.8 slice 4 (ADR-0049): CPU OCR switch, on by default. */}
        <div className="setting-row">
          <div className="setting-row-text">
            <div id="ocr-enabled-label" className="setting-row-label">
              {t("settings.indexing.ocr.label")}
            </div>
            <p>{t("settings.indexing.ocr.effect")}</p>
            <p className="muted">{t("settings.indexing.ocr.note")}</p>
          </div>
          <Switch
            checked={state.ocrEnabled ?? true}
            busy={saving("ocr")}
            labelledBy="ocr-enabled-label"
            stateLabel={t(
              (state.ocrEnabled ?? true)
                ? "settings.indexing.ocr.on"
                : "settings.indexing.ocr.off",
            )}
            onToggle={() => {
              const current = state.ocrEnabled ?? true;
              void controller.setOcrEnabled(!current);
            }}
          />
        </div>
        {state.ocrError !== null && (
          <p className="diagnostics-error" role="alert">
            {t(state.ocrError)}
          </p>
        )}
        {/* R99 (ADR-0078): opt-in standalone image OCR (PNG, JPEG, WebP, TIFF, BMP). */}
        <div className="setting-row">
          <div className="setting-row-text">
            <div id="image-ocr-label" className="setting-row-label">
              {t(imageOcr.label)}
            </div>
            {!imageOcr.value && (
              <p className="muted">{t("settings.indexing.imageOcr.default")}</p>
            )}
            <p>{t(imageOcr.effect)}</p>
            <p className="muted">{t(imageOcr.note)}</p>
            {imageOcr.ocrDisabledHint !== null && (
              <p className="muted">{t(imageOcr.ocrDisabledHint)}</p>
            )}
          </div>
          <div ref={imageOcrSwitchHost}>
            <Switch
              checked={imageOcr.value}
              busy={saving("imageOcr")}
              labelledBy="image-ocr-label"
              stateLabel={t(
                imageOcr.value
                  ? "settings.indexing.imageOcr.on"
                  : "settings.indexing.imageOcr.off",
              )}
              disabled={imageOcr.pending}
              onToggle={() => {
                if (imageOcr.value) {
                  setClassToDisable("imageOcr");
                  return;
                }
                void controller.setImageOcr(true);
              }}
            />
          </div>
        </div>
        {state.imageOcrError !== null && (
          <p className="diagnostics-error" role="alert">
            {t(state.imageOcrError)}
          </p>
        )}
        {/* R63: the engine's value. Off until that read says otherwise. */}
        <div className="setting-row">
          <div className="setting-row-text">
            <div id="code-indexing-label" className="setting-row-label">
              {t(codeIndexing.label)}
            </div>
            {!codeIndexing.value && (
              <p className="muted">{t("settings.indexing.code.default")}</p>
            )}
            <p>{t(codeIndexing.effect)}</p>
            <p className="muted">{t(codeIndexing.note)}</p>
          </div>
          <div ref={codeSwitchHost}>
            <Switch
              checked={codeIndexing.value}
              busy={saving("codeIndexing")}
              labelledBy="code-indexing-label"
              stateLabel={t(
                codeIndexing.value
                  ? "settings.indexing.code.on"
                  : "settings.indexing.code.off",
              )}
              disabled={codeIndexing.pending}
              onToggle={() => {
                if (codeIndexing.value) {
                  setClassToDisable("code");
                  return;
                }
                void controller.setCodeIndexing(true);
              }}
            />
          </div>
        </div>
        {state.codeIndexingError !== null && (
          <p className="diagnostics-error" role="alert">
            {t(state.codeIndexingError)}
          </p>
        )}
        {exclusions && <PatternExclusions controller={exclusions} />}
      </div>

      {classToDisable !== null && (
        <ConfirmDialog
          id={`settings-${classToDisable}-disable`}
          title={t(`settings.indexing.${classToDisable}.disable.title`)}
          body={t(`settings.indexing.${classToDisable}.disable.body`)}
          confirmLabel={t(
            `settings.indexing.${classToDisable}.disable.confirm`,
          )}
          cancelLabel={t(`settings.indexing.${classToDisable}.disable.cancel`)}
          onCancel={closeClassDialog}
          onConfirm={() => {
            if (classToDisable === "code") {
              void controller.setCodeIndexing(false);
            } else {
              void controller.setImageOcr(false);
            }
            closeClassDialog();
          }}
        />
      )}
    </>
  );
}
