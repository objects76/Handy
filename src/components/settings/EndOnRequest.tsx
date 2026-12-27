import React from "react";
import { useTranslation } from "react-i18next";
import { ToggleSwitch } from "../ui/ToggleSwitch";
import { useSettings } from "../../hooks/useSettings";

interface EndOnRequestProps {
  descriptionMode?: "inline" | "tooltip";
  grouped?: boolean;
}

/** Ends the recording once a typed part is a question or a request. */
export const EndOnRequest: React.FC<EndOnRequestProps> = React.memo(
  ({ descriptionMode = "tooltip", grouped = false }) => {
    const { t } = useTranslation();
    const { getSetting, updateSetting, isUpdating } = useSettings();
    const typesOnPause = (getSetting("type_on_pause_ms") ?? 2000) > 0;

    return (
      <ToggleSwitch
        checked={typesOnPause && (getSetting("end_on_request") ?? true)}
        onChange={(enabled) => updateSetting("end_on_request", enabled)}
        isUpdating={isUpdating("end_on_request")}
        disabled={!typesOnPause}
        label={t("settings.general.endOnRequest.title")}
        description={t("settings.general.endOnRequest.description")}
        descriptionMode={descriptionMode}
        grouped={grouped}
      />
    );
  },
);
