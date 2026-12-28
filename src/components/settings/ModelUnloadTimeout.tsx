import React from "react";
import { useTranslation } from "react-i18next";
import type { ModelUnloadTimeout } from "@/bindings";
import { useSettings } from "../../hooks/useSettings";
import { SettingDropdown } from "./SettingControls";

const TIMEOUTS: ModelUnloadTimeout[] = [
  "never",
  "immediately",
  "min2",
  "min5",
  "min10",
  "min15",
  "hour1",
];

export const ModelUnloadTimeoutSetting: React.FC = () => {
  const { t } = useTranslation();
  const { getSetting } = useSettings();
  const timeouts: ModelUnloadTimeout[] = getSetting("debug_mode")
    ? [...TIMEOUTS, "sec15"]
    : TIMEOUTS;

  return (
    <SettingDropdown
      setting="model_unload_timeout"
      fallback="never"
      label={t("settings.advanced.modelUnload.title")}
      description={t("settings.advanced.modelUnload.description")}
      options={timeouts.map((value) => ({
        value,
        label: t(`settings.advanced.modelUnload.options.${value}`),
      }))}
    />
  );
};
