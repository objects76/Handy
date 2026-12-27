import React from "react";
import { useTranslation } from "react-i18next";
import { Dropdown } from "../ui/Dropdown";
import { SettingContainer } from "../ui/SettingContainer";
import { useSettings } from "../../hooks/useSettings";

interface AutoStopSilenceProps {
  descriptionMode?: "inline" | "tooltip";
  grouped?: boolean;
}

const SECONDS = [1, 2, 3, 4, 5, 7, 10];

/** How long a pause ends a recording that was started with a tap. */
export const AutoStopSilence: React.FC<AutoStopSilenceProps> = React.memo(
  ({ descriptionMode = "tooltip", grouped = false }) => {
    const { t } = useTranslation();
    const { getSetting, updateSetting, isUpdating } = useSettings();

    const options = [
      { value: "0", label: t("settings.general.autoStopSilence.off") },
      ...SECONDS.map((seconds) => ({
        value: String(seconds * 1000),
        label: t("settings.general.autoStopSilence.seconds", {
          value: seconds,
        }),
      })),
    ];

    return (
      <SettingContainer
        title={t("settings.general.autoStopSilence.title")}
        description={t("settings.general.autoStopSilence.description")}
        descriptionMode={descriptionMode}
        grouped={grouped}
      >
        <Dropdown
          options={options}
          selectedValue={String(getSetting("auto_stop_silence_ms") ?? 2000)}
          onSelect={(value) =>
            updateSetting("auto_stop_silence_ms", Number(value))
          }
          disabled={isUpdating("auto_stop_silence_ms")}
        />
      </SettingContainer>
    );
  },
);
