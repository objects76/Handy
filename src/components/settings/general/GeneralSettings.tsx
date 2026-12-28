import React from "react";
import { useTranslation } from "react-i18next";
import { type } from "@tauri-apps/plugin-os";
import { MicrophoneSelector } from "../MicrophoneSelector";
import { ChannelSelector } from "../ChannelSelector";
import { ShortcutInput } from "../ShortcutInput";
import { SettingsGroup } from "../../ui/SettingsGroup";
import { OutputDeviceSelector } from "../OutputDeviceSelector";
import { ShortcutActivationSetting } from "../ShortcutActivation";
import { TypeOnPause } from "../TypeOnPause";
import { SettingToggle } from "../SettingControls";
import { OwnVoice } from "../OwnVoice";
import { useSettings } from "../../../hooks/useSettings";
import { VolumeSlider } from "../VolumeSlider";
import { ModelSettingsCard } from "./ModelSettingsCard";
import { PreferredLanguages } from "../PreferredLanguages";
import { ChineseScriptSetting } from "../ChineseScript";
import { isChinese } from "@/lib/utils/languageSuggestions";

export const GeneralSettings: React.FC = () => {
  const { t } = useTranslation();
  const { audioFeedbackEnabled, getSetting } = useSettings();
  const isLinux = type() === "linux";
  const typesOnPause = (getSetting("type_on_pause_ms") ?? 2000) > 0;
  // Only for Chinese speakers, or anyone who already picked a script.
  const speaksChinese =
    (getSetting("spoken_languages") ?? []).some(isChinese) ||
    (getSetting("chinese_script") ?? "as_transcribed") !== "as_transcribed";
  return (
    <div className="max-w-3xl w-full mx-auto space-y-6">
      <SettingsGroup title={t("settings.general.title")}>
        <ShortcutInput shortcutId="transcribe" />
        <ShortcutActivationSetting />
        <TypeOnPause />
        {/* Ends the recording once a typed part is a question or a request. */}
        <SettingToggle
          setting="end_on_request"
          fallback={true}
          label={t("settings.general.endOnRequest.title")}
          description={t("settings.general.endOnRequest.description")}
          disabled={!typesOnPause}
          forceOff={!typesOnPause}
        />
        {/* Cancel shortcut remains hidden on Linux because of dynamic shortcut instability. */}
        {!isLinux && <ShortcutInput shortcutId="cancel" />}
      </SettingsGroup>
      <SettingsGroup title={t("settings.languages.title")}>
        <PreferredLanguages />
        {speaksChinese && <ChineseScriptSetting />}
      </SettingsGroup>
      <ModelSettingsCard />
      <SettingsGroup title={t("settings.sound.title")}>
        <MicrophoneSelector />
        <ChannelSelector />
        <OwnVoice />
        <SettingToggle
          setting="mute_while_recording"
          fallback={false}
          label={t("settings.debug.muteWhileRecording.label")}
          description={t("settings.debug.muteWhileRecording.description")}
        />
        <SettingToggle
          setting="audio_feedback"
          fallback={false}
          label={t("settings.sound.audioFeedback.label")}
          description={t("settings.sound.audioFeedback.description")}
        />
        <OutputDeviceSelector disabled={!audioFeedbackEnabled} />
        <VolumeSlider disabled={!audioFeedbackEnabled} />
      </SettingsGroup>
    </div>
  );
};
