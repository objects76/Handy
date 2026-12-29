import React from "react";
import { useTranslation } from "react-i18next";
import { AudioDeviceDropdown, AudioDeviceSetting } from "./AudioDeviceSetting";

interface OutputDeviceSelectorProps {
  disabled?: boolean;
}

export const OutputDeviceSelector: React.FC<OutputDeviceSelectorProps> =
  React.memo(({ disabled = false }) => {
    const { t } = useTranslation();
    return (
      <AudioDeviceSetting
        setting="selected_output_device"
        title={t("settings.sound.outputDevice.title")}
        description={t("settings.sound.outputDevice.description")}
        disabled={disabled}
      >
        <AudioDeviceDropdown
          setting="selected_output_device"
          placeholder={t("settings.sound.outputDevice.placeholder")}
          loadingText={t("settings.sound.outputDevice.loading")}
          disabled={disabled}
        />
      </AudioDeviceSetting>
    );
  });
