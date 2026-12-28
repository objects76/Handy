import React from "react";
import { useTranslation } from "react-i18next";
import { SettingDropdown } from "./SettingControls";

export const ShortcutActivationSetting: React.FC = () => {
  const { t } = useTranslation();

  return (
    <SettingDropdown
      setting="shortcut_activation"
      fallback="hold_or_toggle"
      label={t("settings.general.shortcutActivation.title")}
      description={t("settings.general.shortcutActivation.description")}
      menuClassName="right-0 w-80 max-w-[calc(100vw-2rem)]"
      options={[
        {
          value: "hold_or_toggle",
          label: t("settings.general.shortcutActivation.options.holdOrToggle"),
          description: t(
            "settings.general.shortcutActivation.descriptions.hold_or_toggle",
          ),
        },
        {
          value: "push_to_talk",
          label: t("settings.general.shortcutActivation.options.pushToTalk"),
          description: t(
            "settings.general.shortcutActivation.descriptions.push_to_talk",
          ),
        },
        {
          value: "toggle",
          label: t("settings.general.shortcutActivation.options.toggle"),
          description: t(
            "settings.general.shortcutActivation.descriptions.toggle",
          ),
        },
      ]}
    />
  );
};
