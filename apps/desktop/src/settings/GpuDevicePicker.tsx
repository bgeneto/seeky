// The GPU that WebGPU runs on, when there is a choice (SPEC-0014 R124).
import { useEffect, useState } from "react";
import type { GpuDevicePreferences } from "../api/types.ts";
import { Icon } from "../components/Icon.tsx";
import { useI18n } from "../i18n/I18nProvider.tsx";
import type { SettingsController } from "./controller.ts";

export function GpuDevicePicker({
  controller,
  installed,
}: {
  controller: SettingsController;
  installed: boolean;
}) {
  const {
    i18n: { t },
  } = useI18n();
  const [preferences, setPreferences] = useState<GpuDevicePreferences | null>(
    null,
  );
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState(false);
  useEffect(() => {
    let current = true;
    void controller
      .gpuDevicePreferences()
      .then((value) => {
        if (current) setPreferences(value);
      })
      .catch(() => {
        if (current) setPreferences(null);
      });
    return () => {
      current = false;
    };
  }, [controller, installed]);

  if (!preferences) {
    return null;
  }
  // Only the adapter-aware pack projects choices: Windows from the verified
  // OS inventory, Linux from the runtime Vulkan list. A stock pack hides this
  // row, while a saved unavailable choice can still render so the user can
  // reset it.
  const selected =
    preferences.saved_token ?? (preferences.unavailable ? "unavailable" : "");
  return (
    <div className="setting-row">
      <div className="setting-row-text">
        <label className="setting-row-label" htmlFor="gpu-device">
          {t("settings.gpuDevice.label")}
        </label>
        <div id="gpu-device-hint" className="setting-row-detail">
          {t("settings.gpuDevice.hint")}
        </div>
        {preferences.restart_required && (
          <p className="gpu-device-restart" role="alert">
            <Icon name="alertCircle" />
            <span>{t("settings.gpuDevice.restart")}</span>
          </p>
        )}
        {preferences.active_name && (
          <div className="setting-row-detail">
            {t("settings.gpuDevice.active", { gpu: preferences.active_name })}
          </div>
        )}
        {error && (
          <p className="diagnostics-error" role="alert">
            {t("settings.gpuDevice.error")}
          </p>
        )}
      </div>
      <select
        id="gpu-device"
        className="gpu-device-picker"
        aria-describedby="gpu-device-hint"
        value={selected}
        disabled={saving}
        onChange={(event) => {
          const token = event.currentTarget.value || null;
          setSaving(true);
          setError(false);
          void controller
            .setGpuDevicePreference(token)
            .then(() => controller.gpuDevicePreferences())
            .then(setPreferences)
            .catch(() => setError(true))
            .finally(() => setSaving(false));
        }}
      >
        {preferences.unavailable && (
          <option value="unavailable" disabled>
            {t("settings.gpuDevice.unavailable")}
          </option>
        )}
        <option value="">{t("settings.gpuDevice.automatic")}</option>
        {preferences.choices.map(({ token, name, inventory_index }) => {
          const sameName = preferences.choices.some(
            (choice) => choice.token !== token && choice.name === name,
          );
          return (
            <option key={token} value={token}>
              {sameName && inventory_index !== undefined
                ? t("settings.gpuDevice.namedSlot", {
                    gpu: name,
                    index: String(inventory_index),
                  })
                : name}
            </option>
          );
        })}
      </select>
    </div>
  );
}
