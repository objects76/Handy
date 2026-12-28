import React from "react";
import { useTranslation } from "react-i18next";
import { useSettings } from "../../hooks/useSettings";
import { SettingDropdown } from "./SettingControls";

export const ShowOverlay: React.FC = () => {
  const { t } = useTranslation();
  const { getSetting } = useSettings();

  return (
    <>
      <SettingDropdown
        setting="overlay_style"
        fallback="live"
        label={t("settings.advanced.overlay.style.title")}
        description={t("settings.advanced.overlay.style.description")}
        options={[
          {
            value: "none",
            label: t("settings.advanced.overlay.style.options.none"),
          },
          {
            value: "minimal",
            label: t("settings.advanced.overlay.style.options.minimal"),
          },
          {
            value: "live",
            label: t("settings.advanced.overlay.style.options.live"),
          },
        ]}
      />

      {getSetting("overlay_style") !== "none" && (
        <SettingDropdown
          setting="overlay_position"
          fallback="bottom"
          label={t("settings.advanced.overlay.position.title")}
          description={t("settings.advanced.overlay.position.description")}
          options={[
            {
              value: "bottom",
              label: t("settings.advanced.overlay.position.options.bottom"),
            },
            {
              value: "top",
              label: t("settings.advanced.overlay.position.options.top"),
            },
          ]}
        />
      )}
    </>
  );
};
