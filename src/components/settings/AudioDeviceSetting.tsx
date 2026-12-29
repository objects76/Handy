import React from "react";
import { useTranslation } from "react-i18next";
import { Dropdown } from "../ui/Dropdown";
import { SettingContainer } from "../ui/SettingContainer";
import { ResetButton } from "../ui/ResetButton";
import { useSettings } from "../../hooks/useSettings";

type DeviceSetting =
  | "selected_microphone"
  | "clamshell_microphone"
  | "selected_output_device";

interface AudioDeviceDropdownProps {
  /** The setting that holds the device's name. */
  setting: DeviceSetting;
  placeholder: string;
  /** Shown until the devices are known. */
  loadingText: string;
  disabled?: boolean;
  placement?: "below" | "above";
  tone?: "brand" | "neutral";
  /** After a device is picked and saved. */
  onPicked?: () => void;
}

/** The devices a setting can be set to, as a dropdown. */
export const AudioDeviceDropdown: React.FC<AudioDeviceDropdownProps> = ({
  setting,
  placeholder,
  loadingText,
  disabled = false,
  placement,
  tone,
  onPicked,
}) => {
  const {
    getSetting,
    updateSetting,
    isUpdating,
    isLoading,
    audioDevices,
    refreshAudioDevices,
    outputDevices,
    refreshOutputDevices,
  } = useSettings();
  const isOutput = setting === "selected_output_device";
  const devices = isOutput ? outputDevices : audioDevices;
  const selected = getSetting(setting);
  const waiting = isLoading || devices.length === 0;

  return (
    <Dropdown
      options={devices.map(({ name }) => ({ value: name, label: name }))}
      selectedValue={!selected || selected === "default" ? "Default" : selected}
      onSelect={async (name) => {
        await updateSetting(setting, name);
        onPicked?.();
      }}
      placeholder={waiting ? loadingText : placeholder}
      disabled={disabled || isUpdating(setting) || waiting}
      onOpen={isOutput ? refreshOutputDevices : refreshAudioDevices}
      placement={placement}
      tone={tone}
    />
  );
};

interface AudioDeviceSettingProps {
  title: string;
  description: string;
  setting: DeviceSetting;
  disabled?: boolean;
  /** The AudioDeviceDropdown for `setting`. */
  children: React.ReactNode;
}

/** A device dropdown as a row of the settings, with a button to reset it. */
export const AudioDeviceSetting: React.FC<AudioDeviceSettingProps> = ({
  title,
  description,
  setting,
  disabled = false,
  children,
}) => {
  const { t } = useTranslation();
  const { resetSetting, isUpdating, isLoading } = useSettings();
  return (
    <SettingContainer
      title={title}
      description={description}
      disabled={disabled}
    >
      <div className="flex items-center space-x-1">
        {children}
        <ResetButton
          ariaLabel={t("common.resetSetting", { setting: title })}
          onClick={() => resetSetting(setting)}
          disabled={disabled || isUpdating(setting) || isLoading}
        />
      </div>
    </SettingContainer>
  );
};
