import React, { useState, useEffect } from "react";
import { useTranslation } from "react-i18next";
import { commands } from "@/bindings";
import { AudioDeviceDropdown, AudioDeviceSetting } from "./AudioDeviceSetting";

export const ClamshellMicrophoneSelector: React.FC = React.memo(() => {
  const { t } = useTranslation();

  const [isLaptop, setIsLaptop] = useState(false);

  useEffect(() => {
    const checkIsLaptop = async () => {
      try {
        const result = await commands.isLaptop();
        setIsLaptop(result.status === "ok" && result.data);
      } catch (error) {
        console.error("Failed to check if device is laptop:", error);
      }
    };

    checkIsLaptop();
  }, []);

  // Only render on laptops
  if (!isLaptop) {
    return null;
  }

  return (
    <AudioDeviceSetting
      setting="clamshell_microphone"
      title={t("settings.debug.clamshellMicrophone.title")}
      description={t("settings.debug.clamshellMicrophone.description")}
    >
      <AudioDeviceDropdown
        setting="clamshell_microphone"
        placeholder={t("settings.sound.microphone.placeholder")}
        loadingText={t("common.loading")}
      />
    </AudioDeviceSetting>
  );
});

ClamshellMicrophoneSelector.displayName = "ClamshellMicrophoneSelector";
