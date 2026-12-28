import React from "react";
import { useTranslation } from "react-i18next";
import { SettingDropdown } from "./SettingControls";

export const ClipboardHandlingSetting: React.FC = () => {
  const { t } = useTranslation();

  return (
    <SettingDropdown
      setting="clipboard_handling"
      fallback="dont_modify"
      label={t("settings.advanced.clipboardHandling.title")}
      description={t("settings.advanced.clipboardHandling.description")}
      options={[
        {
          value: "dont_modify",
          label: t("settings.advanced.clipboardHandling.options.dontModify"),
        },
        {
          value: "copy_to_clipboard",
          label: t(
            "settings.advanced.clipboardHandling.options.copyToClipboard",
          ),
        },
      ]}
    />
  );
};
