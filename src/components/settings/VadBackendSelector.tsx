import React from "react";
import { useTranslation } from "react-i18next";
import { SettingDropdown } from "./SettingControls";

export const VadBackendSelector: React.FC = () => {
  const { t } = useTranslation();

  return (
    <SettingDropdown
      setting="vad_backend"
      fallback="silero"
      label={t("settings.advanced.vadBackend.title")}
      description={t("settings.advanced.vadBackend.description")}
      options={[
        {
          value: "silero",
          label: t("settings.advanced.vadBackend.options.silero"),
        },
        {
          value: "earshot",
          label: t("settings.advanced.vadBackend.options.earshot"),
        },
      ]}
    />
  );
};
