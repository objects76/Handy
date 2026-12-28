import React from "react";
import { useTranslation } from "react-i18next";
import { SettingDropdown } from "./SettingControls";

export const ChineseScriptSetting: React.FC = () => {
  const { t } = useTranslation();

  return (
    <SettingDropdown
      setting="chinese_script"
      fallback="as_transcribed"
      label={t("settings.advanced.chineseScript.title")}
      description={t("settings.advanced.chineseScript.description")}
      // The script's own name leads, so it reads the same in every language.
      options={[
        {
          value: "simplified",
          label: `简体 ${t("settings.advanced.chineseScript.options.simplified")}`,
        },
        {
          value: "traditional_tw",
          label: `繁體 ${t("settings.advanced.chineseScript.options.traditionalTw")}`,
        },
        {
          value: "traditional_hk",
          label: `繁體 ${t("settings.advanced.chineseScript.options.traditionalHk")}`,
        },
        {
          value: "as_transcribed",
          label: t("settings.advanced.chineseScript.options.asTranscribed"),
        },
      ]}
    />
  );
};
