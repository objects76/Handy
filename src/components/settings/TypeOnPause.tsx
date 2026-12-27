import React from "react";
import { useTranslation } from "react-i18next";
import { Dropdown } from "../ui/Dropdown";
import { SettingContainer } from "../ui/SettingContainer";
import { useSettings } from "../../hooks/useSettings";

interface TypeOnPauseProps {
  descriptionMode?: "inline" | "tooltip";
  grouped?: boolean;
}

const SECONDS = [1, 2, 3, 4, 5, 7, 10];

/** How long a pause types what was said so far, after starting with a tap. */
export const TypeOnPause: React.FC<TypeOnPauseProps> = React.memo(
  ({ descriptionMode = "tooltip", grouped = false }) => {
    const { t } = useTranslation();
    const { getSetting, updateSetting, isUpdating } = useSettings();

    const options = [
      { value: "0", label: t("settings.general.typeOnPause.off") },
      ...SECONDS.map((seconds) => ({
        value: String(seconds * 1000),
        label: t("settings.general.typeOnPause.seconds", {
          value: seconds,
        }),
      })),
    ];

    return (
      <SettingContainer
        title={t("settings.general.typeOnPause.title")}
        description={t("settings.general.typeOnPause.description")}
        descriptionMode={descriptionMode}
        grouped={grouped}
      >
        <Dropdown
          options={options}
          selectedValue={String(getSetting("type_on_pause_ms") ?? 2000)}
          onSelect={(value) => updateSetting("type_on_pause_ms", Number(value))}
          disabled={isUpdating("type_on_pause_ms")}
        />
      </SettingContainer>
    );
  },
);
