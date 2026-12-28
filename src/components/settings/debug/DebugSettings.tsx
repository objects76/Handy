import React from "react";
import { useTranslation } from "react-i18next";
import { LogLevelSelector } from "./LogLevelSelector";
import { LiveLogViewer } from "./LiveLogViewer";
import { SettingsGroup } from "../../ui/SettingsGroup";
import { SettingSlider, SettingToggle } from "../SettingControls";
import { useOsType } from "../../../hooks/useOsType";
import { useSettings } from "../../../hooks/useSettings";
import { SoundPicker } from "../SoundPicker";
import { ClamshellMicrophoneSelector } from "../ClamshellMicrophoneSelector";
import { WhatsNewPreview } from "./WhatsNewPreview";
import { KeyboardDiagnostic } from "./KeyboardDiagnostic";
import { DebugRun, OnboardingPreview } from "./OnboardingPreview";
import type { OnboardingStep } from "../../onboarding/onboardingStore";

const formatMs = (value: number) => `${value}ms`;

interface DebugSettingsProps {
  onPreviewOnboarding: (step: OnboardingStep) => void;
  onRunOnboarding: () => void;
  onRunModelMigration: () => void;
}

export const DebugSettings: React.FC<DebugSettingsProps> = ({
  onPreviewOnboarding,
  onRunOnboarding,
  onRunModelMigration,
}) => {
  const { t } = useTranslation();
  const osType = useOsType();
  const { updateChecksLocked } = useSettings();

  return (
    <div className="max-w-3xl w-full mx-auto space-y-6">
      <SettingsGroup title={t("settings.debug.title")}>
        <LogLevelSelector />
        <WhatsNewPreview />
        <OnboardingPreview onPreview={onPreviewOnboarding} />
        <DebugRun run="onboardingRun" onRun={onRunOnboarding} />
        <DebugRun run="modelMigration" onRun={onRunModelMigration} />
        <SettingToggle
          setting="update_checks_enabled"
          fallback={true}
          disabled={updateChecksLocked !== false}
          forceOff={updateChecksLocked === true}
          label={t("settings.debug.updateChecks.label")}
          description={
            updateChecksLocked
              ? t("settings.debug.updateChecks.lockedDescription")
              : t("settings.debug.updateChecks.description")
          }
        />
        <SoundPicker
          label={t("settings.debug.soundTheme.label")}
          description={t("settings.debug.soundTheme.description")}
        />
        <SettingSlider
          setting="word_correction_threshold"
          fallback={0.18}
          label={t("settings.debug.wordCorrectionThreshold.title")}
          description={t("settings.debug.wordCorrectionThreshold.description")}
          min={0}
          max={1}
        />
        <SettingSlider
          setting="paste_delay_ms"
          fallback={60}
          label={t("settings.debug.pasteDelay.title")}
          description={t("settings.debug.pasteDelay.description")}
          min={10}
          max={5000}
          step={10}
          formatValue={formatMs}
        />
        <SettingSlider
          setting="paste_delay_after_ms"
          fallback={60}
          label={t("settings.debug.pasteDelayAfter.title")}
          description={t("settings.debug.pasteDelayAfter.description")}
          min={10}
          max={5000}
          step={10}
          formatValue={formatMs}
        />
        {/* The receipt-sequenced paste path is implemented for macOS and Windows. */}
        {(osType === "macos" || osType === "windows") && (
          <SettingToggle
            setting="reliable_paste"
            fallback={false}
            label={t("settings.debug.reliablePaste.title")}
            description={t("settings.debug.reliablePaste.description")}
          />
        )}
        <SettingSlider
          setting="hold_threshold_ms"
          fallback={300}
          label={t("settings.debug.holdThreshold.title")}
          description={t("settings.debug.holdThreshold.description")}
          min={100}
          max={1000}
          step={50}
          formatValue={formatMs}
        />
        <SettingSlider
          setting="extra_recording_buffer_ms"
          fallback={0}
          label={t("settings.debug.recordingBuffer.title")}
          description={t("settings.debug.recordingBuffer.description")}
          min={0}
          max={1500}
          step={50}
          formatValue={formatMs}
        />
        <SettingSlider
          setting="language_detection_window_secs"
          fallback={5}
          label={t("settings.debug.languageDetectionWindow.title")}
          description={t("settings.debug.languageDetectionWindow.description")}
          min={2}
          max={30}
          step={1}
          formatValue={(value) => `${value}s`}
        />
        <SettingToggle
          setting="always_on_microphone"
          fallback={false}
          label={t("settings.debug.alwaysOnMicrophone.label")}
          description={t("settings.debug.alwaysOnMicrophone.description")}
        />
        <ClamshellMicrophoneSelector />
        <KeyboardDiagnostic />
        <LiveLogViewer />
      </SettingsGroup>
    </div>
  );
};
