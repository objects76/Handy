import React from "react";
import { useTranslation } from "react-i18next";
import { SettingDropdown } from "../SettingControls";

export const LogLevelSelector: React.FC = () => {
  const { t } = useTranslation();

  return (
    <SettingDropdown
      setting="log_level"
      fallback="debug"
      label={t("settings.debug.logLevel.title")}
      description={t("settings.debug.logLevel.description")}
      options={[
        { value: "error", label: "Error" },
        { value: "warn", label: "Warn" },
        { value: "info", label: "Info" },
        { value: "debug", label: "Debug" },
        { value: "trace", label: "Trace" },
      ]}
    />
  );
};
