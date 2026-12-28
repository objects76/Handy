import React from "react";
import type { AppSettings } from "@/bindings";
import type { SettingValue } from "@/stores/settingsStore";
import { useSettings } from "../../hooks/useSettings";
import { Dropdown, type DropdownOption } from "../ui/Dropdown";
import { SettingContainer } from "../ui/SettingContainer";
import { Slider } from "../ui/Slider";
import { ToggleSwitch } from "../ui/ToggleSwitch";

/** The settings whose value is a `T`. */
type SettingOf<T> = {
  [K in keyof AppSettings]-?: [SettingValue<K>] extends [T] ? K : never;
}[keyof AppSettings];

interface SettingControlProps<K extends keyof AppSettings> {
  setting: K;
  /** Shown until the backend's settings have loaded. */
  fallback: SettingValue<K>;
  label: string;
  description: string;
  tooltipPosition?: "top" | "bottom";
}

interface SettingToggleProps extends SettingControlProps<SettingOf<boolean>> {
  disabled?: boolean;
  /** Shows the switch off whatever is saved, for a setting without effect now. */
  forceOff?: boolean;
}

/** A switch that shows and saves one setting. */
export const SettingToggle: React.FC<SettingToggleProps> = ({
  setting,
  fallback,
  forceOff = false,
  ...props
}) => {
  const { getSetting, updateSetting, isUpdating } = useSettings();

  return (
    <ToggleSwitch
      checked={!forceOff && (getSetting(setting) ?? fallback)}
      onChange={(enabled) => updateSetting(setting, enabled)}
      isUpdating={isUpdating(setting)}
      {...props}
    />
  );
};

interface SettingSliderProps
  extends Omit<SettingControlProps<SettingOf<number>>, "tooltipPosition"> {
  min: number;
  max: number;
  step?: number;
  formatValue?: (value: number) => string;
}

/** A slider that shows and saves one setting, with a button to reset it. */
export const SettingSlider: React.FC<SettingSliderProps> = ({
  setting,
  fallback,
  ...props
}) => {
  const { getSetting, updateSetting, resetSetting, isUpdating } = useSettings();

  return (
    <Slider
      value={getSetting(setting) ?? fallback}
      onChange={(value) => updateSetting(setting, value)}
      onReset={() => resetSetting(setting)}
      isResetting={isUpdating(setting)}
      {...props}
    />
  );
};

interface SettingDropdownProps<K extends SettingOf<string>>
  extends SettingControlProps<K> {
  options: (DropdownOption & { value: SettingValue<K> })[];
  menuClassName?: string;
}

/** A dropdown that shows and saves one setting. */
export const SettingDropdown = <K extends SettingOf<string>>({
  setting,
  fallback,
  label,
  description,
  tooltipPosition,
  options,
  menuClassName,
}: SettingDropdownProps<K>) => {
  const { getSetting, updateSetting, isUpdating } = useSettings();

  return (
    <SettingContainer
      title={label}
      description={description}
      tooltipPosition={tooltipPosition}
    >
      <Dropdown
        options={options}
        menuClassName={menuClassName}
        selectedValue={getSetting(setting) || fallback}
        onSelect={(value) => updateSetting(setting, value as SettingValue<K>)}
        disabled={isUpdating(setting)}
      />
    </SettingContainer>
  );
};
