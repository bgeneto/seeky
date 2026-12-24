// Why the install control of one pack is disabled while another is installed or
// removed (SPEC-0014 R81): that work shows its progress on another page.
import { useI18n } from "../i18n/I18nProvider.tsx";
import type { SettingsState } from "./controller.ts";

export function OtherPackNotice({
  state,
  kind,
}: {
  state: SettingsState;
  /** The pack that the control beside this notice installs. */
  kind: SettingsState["packActionKind"];
}) {
  const {
    i18n: { t },
  } = useI18n();
  if (state.packAction === null || state.packActionKind === kind) return null;
  return (
    <p className="muted" role="status">
      {t("settings.packs.otherBusy")}
    </p>
  );
}
