import React from "react";
import { useTranslation } from "react-i18next";
import { ShowOverlay } from "../ShowOverlay";
import { ModelUnloadTimeoutSetting } from "../ModelUnloadTimeout";
import { CustomWords } from "../CustomWords";
import { SettingsGroup } from "../../ui/SettingsGroup";
import { StartHidden } from "../StartHidden";
import { PasteMethodSetting } from "../PasteMethod";
import { TypingToolSetting } from "../TypingTool";
import { ClipboardHandlingSetting } from "../ClipboardHandling";
import { AutoSubmit } from "../AutoSubmit";
import { HistoryLimit } from "../HistoryLimit";
import { RecordingRetentionPeriodSelector } from "../RecordingRetentionPeriod";
import { SettingToggle } from "../SettingControls";
import { useOsType } from "../../../hooks/useOsType";
import { useSettings } from "../../../hooks/useSettings";
import { KeyboardImplementationSelector } from "../debug/KeyboardImplementationSelector";
import { LanguageDetection } from "../LanguageDetection";
import { AccelerationSelector } from "../AccelerationSelector";
import { VadBackendSelector } from "../VadBackendSelector";

export const AdvancedSettings: React.FC = () => {
  const { t } = useTranslation();
  const osType = useOsType();
  const { getSetting } = useSettings();
  const experimentalEnabled = getSetting("experimental_enabled") || false;

  return (
    <div className="max-w-3xl w-full mx-auto space-y-6">
      <SettingsGroup title={t("settings.advanced.groups.app")}>
        <StartHidden />
        <SettingToggle
          setting="autostart_enabled"
          fallback={false}
          label={t("settings.advanced.autostart.label")}
          description={t("settings.advanced.autostart.description")}
        />
        <SettingToggle
          setting="show_tray_icon"
          fallback={true}
          label={t("settings.advanced.showTrayIcon.label")}
          description={
            osType === "macos"
              ? t("settings.advanced.showTrayIcon.descriptionMacos")
              : t("settings.advanced.showTrayIcon.description")
          }
          tooltipPosition="bottom"
        />
        <ShowOverlay />
        <ModelUnloadTimeoutSetting />
        <SettingToggle
          setting="experimental_enabled"
          fallback={false}
          label={t("settings.advanced.experimentalToggle.label")}
          description={t("settings.advanced.experimentalToggle.description")}
        />
      </SettingsGroup>

      <SettingsGroup title={t("settings.advanced.groups.output")}>
        <PasteMethodSetting />
        <TypingToolSetting />
        <ClipboardHandlingSetting />
        <AutoSubmit />
      </SettingsGroup>

      <SettingsGroup title={t("settings.advanced.groups.transcription")}>
        <SettingToggle
          setting="vad_enabled"
          fallback={true}
          label={t("settings.advanced.voiceActivityDetection.title")}
          description={t(
            "settings.advanced.voiceActivityDetection.description",
          )}
        />
        <SettingToggle
          setting="long_form_chunking"
          fallback={true}
          label={t("settings.advanced.longFormChunking.title")}
          description={t("settings.advanced.longFormChunking.description")}
        />
        <SettingToggle
          setting="retry_empty_transcription"
          fallback={true}
          label={t("settings.advanced.retryEmpty.title")}
          description={t("settings.advanced.retryEmpty.description")}
        />
        <SettingToggle
          setting="join_short_recordings"
          fallback={true}
          label={t("settings.advanced.joinShort.title")}
          description={t("settings.advanced.joinShort.description")}
        />
        <SettingToggle
          setting="filler_word_removal_enabled"
          fallback={true}
          label={t("settings.advanced.fillerWordRemoval.title")}
          description={t("settings.advanced.fillerWordRemoval.description")}
        />
        <SettingToggle
          setting="korean_numbers_as_digits"
          fallback={true}
          label={t("settings.advanced.koreanNumbers.title")}
          description={t("settings.advanced.koreanNumbers.description")}
        />
        <CustomWords />
        <SettingToggle
          setting="append_trailing_space"
          fallback={false}
          label={t("settings.debug.appendTrailingSpace.label")}
          description={t("settings.debug.appendTrailingSpace.description")}
        />
      </SettingsGroup>

      <SettingsGroup title={t("settings.advanced.groups.history")}>
        <HistoryLimit />
        <RecordingRetentionPeriodSelector />
      </SettingsGroup>

      {experimentalEnabled && (
        <SettingsGroup title={t("settings.advanced.groups.experimental")}>
          <SettingToggle
            setting="post_process_enabled"
            fallback={false}
            label={t("settings.debug.postProcessingToggle.label")}
            description={t("settings.debug.postProcessingToggle.description")}
          />
          <KeyboardImplementationSelector />
          <AccelerationSelector />
          <SettingToggle
            setting="lazy_stream_close"
            fallback={false}
            label={t("settings.advanced.lazyStreamClose.label")}
            description={t("settings.advanced.lazyStreamClose.description")}
          />
          {osType === "macos" && (
            <SettingToggle
              setting="airpods_mode"
              fallback={false}
              label={t("settings.advanced.airpodsMode.label")}
              description={t("settings.advanced.airpodsMode.description")}
            />
          )}
          <VadBackendSelector />
          <LanguageDetection />
        </SettingsGroup>
      )}
    </div>
  );
};
