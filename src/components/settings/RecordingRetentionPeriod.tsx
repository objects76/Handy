import React from "react";
import { useTranslation } from "react-i18next";
import { useSettings } from "../../hooks/useSettings";
import { SettingDropdown } from "./SettingControls";

export const RecordingRetentionPeriodSelector: React.FC = () => {
  const { t } = useTranslation();
  const { getSetting } = useSettings();

  return (
    <SettingDropdown
      setting="recording_retention_period"
      fallback="never"
      label={t("settings.debug.recordingRetention.title")}
      description={t("settings.debug.recordingRetention.description")}
      options={[
        { value: "never", label: t("settings.debug.recordingRetention.never") },
        {
          value: "preserve_limit",
          label: t("settings.debug.recordingRetention.preserveLimit", {
            count: getSetting("history_limit") || 5,
          }),
        },
        { value: "days3", label: t("settings.debug.recordingRetention.days3") },
        {
          value: "weeks2",
          label: t("settings.debug.recordingRetention.weeks2"),
        },
        {
          value: "months3",
          label: t("settings.debug.recordingRetention.months3"),
        },
      ]}
    />
  );
};
