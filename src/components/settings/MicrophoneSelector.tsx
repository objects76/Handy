import React from "react";
import { useTranslation } from "react-i18next";
import { AudioDeviceDropdown, AudioDeviceSetting } from "./AudioDeviceSetting";

/** The microphone list, as a dropdown: Settings' selector, and Try it's. */
export const MicrophoneDropdown: React.FC<{
  placement?: "below" | "above";
  tone?: "brand" | "neutral";
  /** After a microphone is picked and saved. */
  onPicked?: () => void;
}> = (props) => {
  const { t } = useTranslation();
  return (
    <AudioDeviceDropdown
      setting="selected_microphone"
      placeholder={t("settings.sound.microphone.placeholder")}
      loadingText={t("settings.sound.microphone.loading")}
      {...props}
    />
  );
};

export const MicrophoneSelector: React.FC = React.memo(() => {
  const { t } = useTranslation();
  return (
    <AudioDeviceSetting
      setting="selected_microphone"
      title={t("settings.sound.microphone.title")}
      description={t("settings.sound.microphone.description")}
    >
      <MicrophoneDropdown />
    </AudioDeviceSetting>
  );
});
