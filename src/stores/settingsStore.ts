import { create } from "zustand";
import { subscribeWithSelector } from "zustand/middleware";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type {
  AppSettings as Settings,
  AudioDevice,
  PostProcessApiFormat,
  Result,
} from "@/bindings";
import { commands } from "@/bindings";
import { notify } from "@/stores/noticeStore";

/** A setting to save. `undefined` only means the backend left it out. */
export type SettingValue<K extends keyof Settings> = Exclude<
  Settings[K],
  undefined
>;

export interface SettingsStore {
  settings: Settings | null;
  defaultSettings: Settings | null;
  isLoading: boolean;
  isUpdating: Record<string, boolean>;
  audioDevices: AudioDevice[];
  outputDevices: AudioDevice[];
  customSounds: { start: boolean; stop: boolean };
  postProcessModelOptions: Record<string, string[]>;
  // null until loadUpdateChecksLocked() resolves
  updateChecksLocked: boolean | null;

  // Actions
  initialize: () => Promise<void>;
  loadDefaultSettings: () => Promise<void>;
  loadUpdateChecksLocked: () => Promise<void>;
  updateSetting: <K extends keyof Settings>(
    key: K,
    value: SettingValue<K>,
  ) => Promise<void>;
  resetSetting: (key: keyof Settings) => Promise<void>;
  refreshSettings: () => Promise<void>;
  reloadCustomWords: () => Promise<void>;
  refreshAudioDevices: () => Promise<void>;
  refreshOutputDevices: () => Promise<void>;
  updateBinding: (id: string, binding: string) => Promise<void>;
  resetBinding: (id: string) => Promise<void>;
  getSetting: <K extends keyof Settings>(key: K) => Settings[K] | undefined;
  isUpdatingKey: (key: string) => boolean;
  playTestSound: (soundType: "start" | "stop") => Promise<void>;
  checkCustomSounds: () => Promise<void>;
  setPostProcessProvider: (providerId: string) => Promise<void>;
  updatePostProcessSetting: (
    settingType: "api_key" | "model",
    providerId: string,
    value: string,
  ) => Promise<void>;
  updatePostProcessBaseUrl: (
    providerId: string,
    baseUrl: string,
  ) => Promise<void>;
  updatePostProcessApiFormat: (
    providerId: string,
    apiFormat: PostProcessApiFormat,
  ) => Promise<void>;
  updatePostProcessApiKey: (
    providerId: string,
    apiKey: string,
  ) => Promise<void>;
  updatePostProcessModel: (providerId: string, model: string) => Promise<void>;
  fetchPostProcessModels: (providerId: string) => Promise<string[]>;
  setPostProcessModelOptions: (providerId: string, models: string[]) => void;

  setUpdating: (key: string, updating: boolean) => void;
}

// Note: Default settings are now fetched from Rust via commands.getDefaultSettings()
// This ensures platform-specific defaults (like overlay_position, shortcuts, paste_method) work correctly

const DEFAULT_AUDIO_DEVICE: AudioDevice = {
  index: "default",
  name: "Default",
  is_default: true,
};

/** The devices to choose from: the system default first, then the real ones. */
const listDevices = async (
  kind: string,
  load: () => Promise<Result<AudioDevice[], string>>,
): Promise<AudioDevice[]> => {
  try {
    const result = await load();
    if (result.status === "ok") {
      return [
        DEFAULT_AUDIO_DEVICE,
        ...result.data.filter(
          (d) => d.name !== "Default" && d.name !== "default",
        ),
      ];
    }
  } catch (error) {
    console.error(`Failed to load ${kind} devices:`, error);
  }
  return [DEFAULT_AUDIO_DEVICE];
};

/** The backend's name for a device: it spells the default in lower case. */
const deviceId = (name: string | null) =>
  name === null || name === "Default" ? "default" : name;

/** Throws when the backend refused, so `updateSetting` rolls the control back. */
const orThrow = async (command: Promise<Result<unknown, string>>) => {
  const result = await command;
  if (result.status === "error") {
    throw new Error(result.error);
  }
};

/** Like `orThrow`, and tells the user why, such as a change during a recording. */
const orNotify = async (command: Promise<Result<unknown, string>>) => {
  const result = await command;
  if (result.status === "error") {
    notify({ title: result.error });
    throw new Error(result.error);
  }
};

const settingUpdaters: {
  [K in keyof Settings]?: (value: SettingValue<K>) => Promise<unknown>;
} = {
  always_on_microphone: commands.updateMicrophoneMode,
  audio_feedback: commands.changeAudioFeedbackSetting,
  audio_feedback_volume: commands.changeAudioFeedbackVolumeSetting,
  sound_theme: commands.changeSoundThemeSetting,
  start_hidden: commands.changeStartHiddenSetting,
  autostart_enabled: commands.changeAutostartSetting,
  spoken_languages: commands.changeSpokenLanguagesSetting,
  update_checks_enabled: commands.changeUpdateChecksSetting,
  show_whats_new_on_update: commands.changeShowWhatsNewOnUpdateSetting,
  whats_new_last_seen_version: commands.changeWhatsNewLastSeenVersionSetting,
  shortcut_activation: commands.changeShortcutActivationSetting,
  hold_threshold_ms: commands.changeHoldThresholdMsSetting,
  type_on_pause_ms: commands.changeTypeOnPauseMsSetting,
  own_voice_only: (value) =>
    orNotify(commands.changeOwnVoiceOnlySetting(value)),
  end_on_request: commands.changeEndOnRequestSetting,
  selected_microphone: (value) =>
    commands.setSelectedMicrophone(deviceId(value)),
  selected_channel: (value) => orThrow(commands.setSelectedChannel(value)),
  clamshell_microphone: (value) =>
    commands.setClamshellMicrophone(deviceId(value)),
  selected_output_device: (value) =>
    commands.setSelectedOutputDevice(deviceId(value)),
  recording_retention_period: commands.updateRecordingRetentionPeriod,
  translate_to_english: commands.changeTranslateToEnglishSetting,
  selected_language: commands.changeSelectedLanguageSetting,
  overlay_position: commands.changeOverlayPositionSetting,
  debug_mode: commands.changeDebugModeSetting,
  custom_words: (value) => orNotify(commands.updateCustomWords(value)),
  word_correction_threshold: commands.changeWordCorrectionThresholdSetting,
  paste_delay_ms: commands.changePasteDelayMsSetting,
  paste_delay_after_ms: commands.changePasteDelayAfterMsSetting,
  reliable_paste: commands.changeReliablePasteSetting,
  paste_method: commands.changePasteMethodSetting,
  typing_tool: commands.changeTypingToolSetting,
  external_script_path: commands.changeExternalScriptPathSetting,
  clipboard_handling: commands.changeClipboardHandlingSetting,
  auto_submit: commands.changeAutoSubmitSetting,
  auto_submit_key: commands.changeAutoSubmitKeySetting,
  history_limit: commands.updateHistoryLimit,
  post_process_enabled: commands.changePostProcessEnabledSetting,
  post_process_selected_prompt_id: (id) =>
    commands.setPostProcessSelectedPrompt(id ?? ""),
  mute_while_recording: commands.changeMuteWhileRecordingSetting,
  append_trailing_space: commands.changeAppendTrailingSpaceSetting,
  log_level: commands.setLogLevel,
  app_language: commands.changeAppLanguageSetting,
  theme: commands.changeThemeSetting,
  experimental_enabled: commands.changeExperimentalEnabledSetting,
  lazy_stream_close: commands.changeLazyStreamCloseSetting,
  airpods_mode: (value) => orNotify(commands.changeAirpodsModeSetting(value)),
  overlay_style: commands.changeOverlayStyleSetting,
  vad_enabled: commands.changeVadEnabledSetting,
  long_form_chunking: commands.changeLongFormChunkingSetting,
  retry_empty_transcription: commands.changeRetryEmptyTranscriptionSetting,
  join_short_recordings: commands.changeJoinShortRecordingsSetting,
  vad_backend: (value) => orNotify(commands.changeVadBackendSetting(value)),
  korean_numbers_as_digits: commands.changeKoreanNumbersAsDigitsSetting,
  filler_word_removal_enabled: commands.changeFillerWordRemovalEnabledSetting,
  chinese_script: commands.changeChineseScriptSetting,
  show_tray_icon: commands.changeShowTrayIconSetting,
  transcribe_accelerator: commands.changeTranscribeAcceleratorSetting,
  transcribe_gpu_device: commands.changeTranscribeGpuDevice,
  extra_recording_buffer_ms: commands.changeExtraRecordingBufferSetting,
  language_detection: commands.changeLanguageDetectionSetting,
  language_detection_window_secs: commands.changeLanguageDetectionWindowSetting,
  model_unload_timeout: commands.setModelUnloadTimeout,
};

export const useSettingsStore = create<SettingsStore>()(
  subscribeWithSelector((set, get) => ({
    settings: null,
    defaultSettings: null,
    isLoading: true,
    isUpdating: {},
    audioDevices: [],
    outputDevices: [],
    customSounds: { start: false, stop: false },
    postProcessModelOptions: {},
    updateChecksLocked: null,

    // Internal setters
    setUpdating: (key, updating) =>
      set((state) => ({
        isUpdating: { ...state.isUpdating, [key]: updating },
      })),

    // Getters
    getSetting: (key) => get().settings?.[key],
    isUpdatingKey: (key) => get().isUpdating[key] || false,

    // Load settings from store
    refreshSettings: async () => {
      try {
        const result = await commands.getAppSettings();
        if (result.status === "ok") {
          const settings = result.data;
          const normalizedSettings: Settings = {
            ...settings,
            always_on_microphone: settings.always_on_microphone ?? false,
            selected_microphone: settings.selected_microphone ?? "Default",
            clamshell_microphone: settings.clamshell_microphone ?? "Default",
            selected_output_device:
              settings.selected_output_device ?? "Default",
          };
          set({ settings: normalizedSettings, isLoading: false });
        } else {
          console.error("Failed to load settings:", result.error);
          set({ isLoading: false });
        }
      } catch (error) {
        console.error("Failed to load settings:", error);
        set({ isLoading: false });
      }
    },

    // Picks up what was changed in the custom words file outside the app. The
    // backend raises a notice when it can't be read.
    reloadCustomWords: async () => {
      const result = await commands.getCustomWords();
      // A change being saved here is newer than what was just read.
      if (result.status === "error" || get().isUpdating.custom_words) return;
      set(({ settings }) => ({
        settings: settings && { ...settings, custom_words: result.data },
      }));
    },

    refreshAudioDevices: async () =>
      set({
        audioDevices: await listDevices(
          "audio",
          commands.getAvailableMicrophones,
        ),
      }),

    refreshOutputDevices: async () =>
      set({
        outputDevices: await listDevices(
          "output",
          commands.getAvailableOutputDevices,
        ),
      }),

    // Play a test sound
    playTestSound: async (soundType: "start" | "stop") => {
      try {
        await commands.playTestSound(soundType);
      } catch (error) {
        console.error(`Failed to play test sound (${soundType}):`, error);
      }
    },

    checkCustomSounds: async () => {
      try {
        set({ customSounds: await commands.checkCustomSounds() });
      } catch (error) {
        console.error("Failed to check custom sounds:", error);
      }
    },

    // Update a specific setting
    updateSetting: async <K extends keyof Settings>(
      key: K,
      value: SettingValue<K>,
    ) => {
      const { settings, setUpdating } = get();
      const updateKey = String(key);
      const originalValue = settings?.[key];

      setUpdating(updateKey, true);

      try {
        set((state) => ({
          settings: state.settings ? { ...state.settings, [key]: value } : null,
        }));

        const updater = settingUpdaters[key];
        if (updater) {
          await updater(value);
        } else if (key !== "bindings" && key !== "selected_model") {
          console.warn(`No handler for setting: ${String(key)}`);
        }
      } catch (error) {
        console.error(`Failed to update setting ${String(key)}:`, error);
        if (settings) {
          set({ settings: { ...settings, [key]: originalValue } });
        }
      } finally {
        setUpdating(updateKey, false);
      }
    },

    // Reset a setting to its default value
    resetSetting: async (key) => {
      const { defaultSettings } = get();
      if (defaultSettings) {
        const defaultValue = defaultSettings[key];
        if (defaultValue !== undefined) {
          await get().updateSetting(key, defaultValue);
        }
      }
    },

    // Update a specific binding
    updateBinding: async (id, binding) => {
      const { settings, setUpdating } = get();
      const updateKey = `binding_${id}`;
      const originalBinding = settings?.bindings?.[id]?.current_binding;

      setUpdating(updateKey, true);

      try {
        // Optimistic update
        set((state) => ({
          settings: state.settings
            ? {
                ...state.settings,
                bindings: {
                  ...state.settings.bindings,
                  [id]: {
                    ...state.settings.bindings?.[id]!,
                    current_binding: binding,
                  },
                },
              }
            : null,
        }));

        const result = await commands.changeBinding(id, binding);

        // Check if the command executed successfully
        if (result.status === "error") {
          throw new Error(result.error);
        }

        // Check if the binding change was successful
        if (!result.data.success) {
          throw new Error(result.data.error || "Failed to update binding");
        }
      } catch (error) {
        console.error(`Failed to update binding ${id}:`, error);

        // Rollback on error
        if (originalBinding && get().settings) {
          set((state) => ({
            settings: state.settings
              ? {
                  ...state.settings,
                  bindings: {
                    ...state.settings.bindings,
                    [id]: {
                      ...state.settings.bindings?.[id]!,
                      current_binding: originalBinding,
                    },
                  },
                }
              : null,
          }));
        }

        // Re-throw to let the caller know it failed
        throw error;
      } finally {
        setUpdating(updateKey, false);
      }
    },

    // Reset a specific binding
    resetBinding: async (id) => {
      const { setUpdating, refreshSettings } = get();
      const updateKey = `binding_${id}`;

      setUpdating(updateKey, true);

      try {
        await commands.resetBinding(id);
        await refreshSettings();
      } catch (error) {
        console.error(`Failed to reset binding ${id}:`, error);
      } finally {
        setUpdating(updateKey, false);
      }
    },

    setPostProcessProvider: async (providerId) => {
      const {
        settings,
        setUpdating,
        refreshSettings,
        setPostProcessModelOptions,
      } = get();
      const updateKey = "post_process_provider_id";
      const previousId = settings?.post_process_provider_id ?? null;

      setUpdating(updateKey, true);

      if (settings) {
        set((state) => ({
          settings: state.settings
            ? { ...state.settings, post_process_provider_id: providerId }
            : null,
        }));
      }

      // Clear cached model options for the new provider so the dropdown
      // doesn't show stale models from a previous fetch or base_url.
      setPostProcessModelOptions(providerId, []);

      try {
        await commands.setPostProcessProvider(providerId);
        await refreshSettings();
      } catch (error) {
        console.error("Failed to set post-process provider:", error);
        if (previousId !== null) {
          set((state) => ({
            settings: state.settings
              ? { ...state.settings, post_process_provider_id: previousId }
              : null,
          }));
        }
      } finally {
        setUpdating(updateKey, false);
      }
    },

    // Generic updater for post-processing provider settings
    updatePostProcessSetting: async (
      settingType: "api_key" | "model",
      providerId: string,
      value: string,
    ) => {
      const { setUpdating, refreshSettings } = get();
      const updateKey = `post_process_${settingType}:${providerId}`;

      setUpdating(updateKey, true);

      try {
        if (settingType === "api_key") {
          await commands.changePostProcessApiKeySetting(providerId, value);
        } else {
          await commands.changePostProcessModelSetting(providerId, value);
        }
        await refreshSettings();
      } catch (error) {
        console.error(
          `Failed to update post-process ${settingType.replace("_", " ")}:`,
          error,
        );
      } finally {
        setUpdating(updateKey, false);
      }
    },

    updatePostProcessBaseUrl: async (providerId, baseUrl) => {
      const { setUpdating, refreshSettings } = get();
      const updateKey = `post_process_base_url:${providerId}`;

      setUpdating(updateKey, true);

      try {
        // Persist the new base URL first.
        const urlResult = await commands.changePostProcessBaseUrlSetting(
          providerId,
          baseUrl,
        );
        if (urlResult.status === "error") {
          console.error("Failed to persist base URL:", urlResult.error);
          return;
        }

        // Reset the stored model since the previous value is almost certainly
        // invalid for the new endpoint (e.g. switching Custom from Groq to
        // Cerebras). Only proceed if the reset succeeds.
        const modelResult = await commands.changePostProcessModelSetting(
          providerId,
          "",
        );
        if (modelResult.status === "error") {
          console.error("Failed to reset model setting:", modelResult.error);
          return;
        }

        // Clear cached model options only after both backend writes succeed.
        get().setPostProcessModelOptions(providerId, []);

        // Single refresh after both backend writes.
        await refreshSettings();
      } catch (error) {
        console.error("Failed to update post-process base URL:", error);
      } finally {
        setUpdating(updateKey, false);
      }
    },

    updatePostProcessApiFormat: async (providerId, apiFormat) => {
      const { setUpdating, refreshSettings } = get();
      const updateKey = `post_process_api_format:${providerId}`;

      // The format decides the auth headers, so models listed under the old
      // format may not reflect this one - user should click refresh after
      get().setPostProcessModelOptions(providerId, []);
      setUpdating(updateKey, true);

      try {
        const result = await commands.changePostProcessApiFormatSetting(
          providerId,
          apiFormat,
        );
        if (result.status === "error") {
          console.error("Failed to update API format:", result.error);
          return;
        }
        await refreshSettings();
      } catch (error) {
        console.error("Failed to update post-process API format:", error);
      } finally {
        setUpdating(updateKey, false);
      }
    },

    updatePostProcessApiKey: async (providerId, apiKey) => {
      // Clear cached models when API key changes - user should click refresh after
      get().setPostProcessModelOptions(providerId, []);
      return get().updatePostProcessSetting("api_key", providerId, apiKey);
    },

    updatePostProcessModel: async (providerId, model) => {
      return get().updatePostProcessSetting("model", providerId, model);
    },

    fetchPostProcessModels: async (providerId) => {
      const updateKey = `post_process_models_fetch:${providerId}`;
      const { setUpdating, setPostProcessModelOptions } = get();

      setUpdating(updateKey, true);

      try {
        // Call Tauri backend command instead of fetch
        const result = await commands.fetchPostProcessModels(providerId);
        if (result.status === "ok") {
          setPostProcessModelOptions(providerId, result.data);
          return result.data;
        } else {
          console.error("Failed to fetch models:", result.error);
          return [];
        }
      } catch (error) {
        console.error("Failed to fetch models:", error);
        // Don't cache empty array on error - let user retry
        return [];
      } finally {
        setUpdating(updateKey, false);
      }
    },

    setPostProcessModelOptions: (providerId, models) =>
      set((state) => ({
        postProcessModelOptions: {
          ...state.postProcessModelOptions,
          [providerId]: models,
        },
      })),

    // Load default settings from Rust
    loadDefaultSettings: async () => {
      try {
        const result = await commands.getDefaultSettings();
        if (result.status === "ok") {
          set({ defaultSettings: result.data });
        } else {
          console.error("Failed to load default settings:", result.error);
        }
      } catch (error) {
        console.error("Failed to load default settings:", error);
      }
    },

    // Check whether update checks are locked by system configuration
    // (e.g. HANDY_DISABLE_UPDATER, set by the Nix package)
    loadUpdateChecksLocked: async () => {
      try {
        const locked = await commands.isUpdateChecksLocked();
        set({ updateChecksLocked: locked });
      } catch (error) {
        console.error("Failed to check update checks lock state:", error);
        // Fail open: an unknown lock state means "not locked", otherwise the
        // update checker waits for it forever and checks never start.
        set({ updateChecksLocked: false });
      }
    },

    // Initialize everything
    initialize: async () => {
      const {
        refreshSettings,
        checkCustomSounds,
        loadDefaultSettings,
        loadUpdateChecksLocked,
      } = get();

      // Note: Audio devices are NOT refreshed here. The frontend (App.tsx)
      // is responsible for calling refreshAudioDevices/refreshOutputDevices
      // after onboarding completes. This avoids triggering permission dialogs
      // on macOS before the user is ready.
      await Promise.all([
        loadDefaultSettings(),
        refreshSettings(),
        checkCustomSounds(),
        loadUpdateChecksLocked(),
      ]);
      get().reloadCustomWords();

      // Re-fetch settings when the backend changes them (e.g. language
      // reset during model switch). The backend is the source of truth.
      getCurrentWindow().onFocusChanged(({ payload: focused }) => {
        if (focused) get().reloadCustomWords();
      });
      listen("model-state-changed", () => {
        get().refreshSettings();
      });
      listen<{ setting?: string }>("settings-changed", (event) => {
        get().refreshSettings();
        if (event.payload.setting === "selected_microphone") {
          get().refreshAudioDevices();
        }
      });
    },
  })),
);
