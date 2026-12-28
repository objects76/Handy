import React from "react";
import { useTranslation } from "react-i18next";
import { ToggleSwitch } from "../ui/ToggleSwitch";
import { useSettings } from "../../hooks/useSettings";

interface KoreanNumbersProps {
  descriptionMode?: "inline" | "tooltip";
  grouped?: boolean;
}

export const KoreanNumbers: React.FC<KoreanNumbersProps> = React.memo(
  ({ descriptionMode = "tooltip", grouped = false }) => {
    const { t } = useTranslation();
    const { getSetting, updateSetting, isUpdating } = useSettings();
    const enabled = getSetting("korean_numbers_as_digits") ?? true;

    return (
      <ToggleSwitch
        checked={enabled}
        onChange={(nextEnabled) =>
          updateSetting("korean_numbers_as_digits", nextEnabled)
        }
        isUpdating={isUpdating("korean_numbers_as_digits")}
        label={t("settings.advanced.koreanNumbers.title")}
        description={t("settings.advanced.koreanNumbers.description")}
        descriptionMode={descriptionMode}
        grouped={grouped}
      />
    );
  },
);
