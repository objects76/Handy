//! The commands behind the settings window: one per setting, plus the
//! post-processing providers and prompts.

use serde::Serialize;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_opener::OpenerExt;

use crate::commands::audio::with_recorder;
use crate::custom_words;
use crate::managers::transcription::{AvailableAccelerators, TranscriptionManager};
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
use crate::settings::APPLE_INTELLIGENCE_DEFAULT_MODEL_ID;
use crate::settings::{
    self, get_settings, try_update_settings, update_settings, AutoSubmitKey, ChineseScript,
    ClipboardHandling, LLMPrompt, LanguageDetectionMode, OverlayPosition, OverlayStyle,
    PasteMethod, PostProcessApiFormat, ShortcutActivation, SoundTheme, Theme,
    TranscribeAcceleratorSetting, TypingTool, VadBackend, APPLE_INTELLIGENCE_PROVIDER_ID,
};
use crate::shortcut::{register_shortcut, unregister_shortcut};
use crate::tray;

/// Tells the settings window that a setting changed behind its back.
fn emit_settings_changed(app: &AppHandle, setting: &str, value: impl Serialize) {
    let _ = app.emit(
        "settings-changed",
        serde_json::json!({ "setting": setting, "value": value }),
    );
}

#[tauri::command]
#[specta::specta]
pub fn change_shortcut_activation_setting(
    app: AppHandle,
    activation: ShortcutActivation,
) -> Result<(), String> {
    update_settings(&app, |settings| settings.shortcut_activation = activation);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_hold_threshold_ms_setting(app: AppHandle, ms: u64) -> Result<(), String> {
    update_settings(&app, |settings| settings.hold_threshold_ms = ms);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_type_on_pause_ms_setting(app: AppHandle, ms: u64) -> Result<(), String> {
    update_settings(&app, |settings| settings.type_on_pause_ms = ms);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_end_on_request_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    update_settings(&app, |settings| settings.end_on_request = enabled);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_audio_feedback_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    update_settings(&app, |settings| settings.audio_feedback = enabled);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_audio_feedback_volume_setting(app: AppHandle, volume: f32) -> Result<(), String> {
    update_settings(&app, |settings| settings.audio_feedback_volume = volume);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_sound_theme_setting(app: AppHandle, theme: SoundTheme) -> Result<(), String> {
    update_settings(&app, |settings| settings.sound_theme = theme);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_theme_setting(app: AppHandle, theme: Theme) -> Result<(), String> {
    update_settings(&app, |settings| settings.theme = theme);
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    apply_window_theme(&app, theme);
    // Notify other webviews (the recording overlay) so they re-apply the palette
    // live — they set `data-theme` on their own document and can't see this one.
    let _ = app.emit("theme-changed", theme);
    Ok(())
}

/// Applies the appearance setting to the native window chrome (title bar), which
/// CSS `data-theme` cannot reach. `System` clears the override so the window
/// follows the OS. Call this on startup and whenever the setting changes to keep
/// the title bar in sync with the in-app palette.
///
/// On Windows this themes the title bar only. On macOS `set_theme` sets
/// `NSApp.appearance` app-wide, which is what we want here: it darkens the title
/// bar and keeps the overlay in step. Linux is left to `data-theme` alone, since
/// its window theming is backend-dependent and unreliable.
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub fn apply_window_theme(app: &AppHandle, theme: Theme) {
    let window_theme = match theme {
        Theme::System => None,
        Theme::Light => Some(tauri::Theme::Light),
        Theme::Dark => Some(tauri::Theme::Dark),
    };
    if let Some(window) = app.get_webview_window("main") {
        if let Err(e) = window.set_theme(window_theme) {
            log::warn!("Failed to apply window theme: {}", e);
        }
    }
}

#[tauri::command]
#[specta::specta]
pub fn change_translate_to_english_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    update_settings(&app, |settings| settings.translate_to_english = enabled);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_selected_language_setting(app: AppHandle, language: String) -> Result<(), String> {
    update_settings(&app, |settings| {
        settings.selected_language = language.clone()
    });
    tray::update_tray_menu(&app);

    // The tray can change it too; keep the settings window in sync.
    emit_settings_changed(&app, "selected_language", language);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_spoken_languages_setting(
    app: AppHandle,
    languages: Vec<String>,
) -> Result<(), String> {
    update_settings(&app, |settings| settings.spoken_languages = languages);
    tray::update_tray_menu(&app);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_overlay_position_setting(
    app: AppHandle,
    position: OverlayPosition,
) -> Result<(), String> {
    update_settings(&app, |settings| settings.overlay_position = position);

    // Whether the overlay shows at all is owned by overlay_style now; position
    // only ever toggles Top/Bottom, so the enabled cache is untouched here.
    // Update overlay position without recreating window
    crate::utils::update_overlay_position(&app);

    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_overlay_style_setting(app: AppHandle, style: OverlayStyle) -> Result<(), String> {
    update_settings(&app, |settings| settings.overlay_style = style);

    // Keep the cached overlay-enabled flag in sync so emit_levels stops (or
    // resumes) emitting on the next audio callback.
    crate::overlay::update_overlay_enabled_cache(style != OverlayStyle::None);

    // Reposition in case the window needs to re-center for the new style.
    crate::utils::update_overlay_position(&app);

    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_debug_mode_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    update_settings(&app, |settings| settings.debug_mode = enabled);

    // Keep webview log streaming in sync: the live log viewer only exists in
    // debug mode, so logs are forwarded to the frontend only while it is on.
    crate::WEBVIEW_LOG_STREAMING.store(enabled, std::sync::atomic::Ordering::Relaxed);

    // Emit event to notify frontend of debug mode change
    emit_settings_changed(&app, "debug_mode", enabled);

    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_start_hidden_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    update_settings(&app, |settings| settings.start_hidden = enabled);

    // Notify frontend
    emit_settings_changed(&app, "start_hidden", enabled);

    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_autostart_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    update_settings(&app, |settings| settings.autostart_enabled = enabled);

    // Apply the autostart setting immediately
    crate::autostart::apply_autostart(&app, enabled);

    // Notify frontend
    emit_settings_changed(&app, "autostart_enabled", enabled);

    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_update_checks_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    if settings::update_checks_forced_disabled() {
        return Err(
            "Update checks are disabled by system configuration (HANDY_DISABLE_UPDATER)".into(),
        );
    }

    update_settings(&app, |settings| settings.update_checks_enabled = enabled);

    emit_settings_changed(&app, "update_checks_enabled", enabled);

    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_show_whats_new_on_update_setting(
    app: AppHandle,
    enabled: bool,
) -> Result<(), String> {
    update_settings(&app, |settings| settings.show_whats_new_on_update = enabled);

    emit_settings_changed(&app, "show_whats_new_on_update", enabled);

    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_whats_new_last_seen_version_setting(
    app: AppHandle,
    version: String,
) -> Result<(), String> {
    let version = version.trim().to_string();
    update_settings(&app, |settings| {
        settings.whats_new_last_seen_version = version.clone()
    });

    emit_settings_changed(&app, "whats_new_last_seen_version", version);

    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn update_custom_words(app: AppHandle, words: Vec<String>) -> Result<(), String> {
    custom_words::save(&app, &words)?;
    update_settings(&app, |settings| settings.custom_words = words);
    Ok(())
}

/// The custom words as they are in the file now, or why it can't be read.
#[tauri::command]
#[specta::specta]
pub fn get_custom_words(app: AppHandle) -> Result<Vec<String>, String> {
    custom_words::load(&app, &get_settings(&app).custom_words)
}

/// Opens the custom words file in the system's editor for JSON files.
#[tauri::command]
#[specta::specta]
pub fn open_custom_words_file(app: AppHandle) -> Result<(), String> {
    // Reading the settings creates a missing file.
    get_settings(&app);
    let path = custom_words::path(&app)?;
    if !path.exists() {
        return Err(format!("{} doesn't exist", path.display()));
    }
    app.opener()
        .open_path(path.to_string_lossy(), None::<String>)
        .map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn change_word_correction_threshold_setting(
    app: AppHandle,
    threshold: f64,
) -> Result<(), String> {
    update_settings(&app, |settings| {
        settings.word_correction_threshold = threshold
    });
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_language_detection_setting(
    app: AppHandle,
    mode: LanguageDetectionMode,
) -> Result<(), String> {
    update_settings(&app, |settings| settings.language_detection = mode);
    tray::update_tray_menu(&app);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_language_detection_window_setting(app: AppHandle, secs: u32) -> Result<(), String> {
    let (min, max) = settings::LANGUAGE_DETECTION_WINDOW_SECS.into_inner();
    update_settings(&app, |settings| {
        settings.language_detection_window_secs = secs.clamp(min, max)
    });
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_extra_recording_buffer_setting(app: AppHandle, ms: u64) -> Result<(), String> {
    update_settings(&app, |settings| settings.extra_recording_buffer_ms = ms);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_paste_delay_ms_setting(app: AppHandle, ms: u64) -> Result<(), String> {
    update_settings(&app, |settings| settings.paste_delay_ms = ms);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_paste_delay_after_ms_setting(app: AppHandle, ms: u64) -> Result<(), String> {
    update_settings(&app, |settings| settings.paste_delay_after_ms = ms);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_reliable_paste_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    update_settings(&app, |settings| settings.reliable_paste = enabled);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_paste_method_setting(app: AppHandle, method: PasteMethod) -> Result<(), String> {
    update_settings(&app, |settings| settings.paste_method = method);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn get_available_typing_tools() -> Vec<String> {
    #[cfg(target_os = "linux")]
    {
        crate::linux_typing::available_typing_tools()
    }
    #[cfg(not(target_os = "linux"))]
    {
        vec!["auto".to_string()]
    }
}

#[tauri::command]
#[specta::specta]
pub fn change_typing_tool_setting(app: AppHandle, tool: TypingTool) -> Result<(), String> {
    update_settings(&app, |settings| settings.typing_tool = tool);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_external_script_path_setting(
    app: AppHandle,
    path: Option<String>,
) -> Result<(), String> {
    update_settings(&app, |settings| settings.external_script_path = path);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_clipboard_handling_setting(
    app: AppHandle,
    handling: ClipboardHandling,
) -> Result<(), String> {
    update_settings(&app, |settings| settings.clipboard_handling = handling);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_auto_submit_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    update_settings(&app, |settings| settings.auto_submit = enabled);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_auto_submit_key_setting(app: AppHandle, key: AutoSubmitKey) -> Result<(), String> {
    update_settings(&app, |settings| settings.auto_submit_key = key);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_post_process_enabled_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    let binding = update_settings(&app, |settings| {
        settings.post_process_enabled = enabled;
        settings
            .bindings
            .get("transcribe_with_post_process")
            .cloned()
    });

    // Register or unregister the post-processing shortcut
    if let Some(binding) = binding {
        let _ = if enabled {
            register_shortcut(&app, binding)
        } else {
            unregister_shortcut(&app, binding)
        };
    }

    crate::secure_input::reconcile_fallback(&app);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_experimental_enabled_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    update_settings(&app, |settings| settings.experimental_enabled = enabled);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_post_process_base_url_setting(
    app: AppHandle,
    provider_id: String,
    base_url: String,
) -> Result<(), String> {
    try_update_settings(&app, |settings| {
        let provider = settings.find_post_process_provider_mut(&provider_id)?;
        if provider.id != "custom" {
            return Err(format!(
                "Provider '{}' does not allow editing the base URL",
                provider.label
            ));
        }
        provider.base_url = base_url;
        Ok(())
    })
}

#[tauri::command]
#[specta::specta]
pub fn change_post_process_api_format_setting(
    app: AppHandle,
    provider_id: String,
    api_format: PostProcessApiFormat,
) -> Result<(), String> {
    try_update_settings(&app, |settings| {
        let provider = settings.find_post_process_provider_mut(&provider_id)?;
        if provider.id != "custom" {
            return Err(format!(
                "Provider '{}' does not allow changing the API format",
                provider.label
            ));
        }
        provider.api_format = api_format;
        Ok(())
    })
}

#[tauri::command]
#[specta::specta]
pub fn change_post_process_api_key_setting(
    app: AppHandle,
    provider_id: String,
    api_key: String,
) -> Result<(), String> {
    try_update_settings(&app, |settings| {
        settings.find_post_process_provider(&provider_id)?;
        settings.post_process_api_keys.insert(provider_id, api_key);
        Ok(())
    })
}

#[tauri::command]
#[specta::specta]
pub fn change_post_process_model_setting(
    app: AppHandle,
    provider_id: String,
    model: String,
) -> Result<(), String> {
    try_update_settings(&app, |settings| {
        settings.find_post_process_provider(&provider_id)?;
        settings.post_process_models.insert(provider_id, model);
        Ok(())
    })
}

#[tauri::command]
#[specta::specta]
pub fn set_post_process_provider(app: AppHandle, provider_id: String) -> Result<(), String> {
    try_update_settings(&app, |settings| {
        settings.find_post_process_provider(&provider_id)?;
        settings.post_process_provider_id = provider_id;
        Ok(())
    })
}

#[tauri::command]
#[specta::specta]
pub fn add_post_process_prompt(
    app: AppHandle,
    name: String,
    prompt: String,
) -> Result<LLMPrompt, String> {
    let new_prompt = LLMPrompt {
        id: format!("prompt_{}", chrono::Utc::now().timestamp_millis()),
        name,
        prompt,
    };
    update_settings(&app, |settings| {
        settings.post_process_prompts.push(new_prompt.clone())
    });
    Ok(new_prompt)
}

#[tauri::command]
#[specta::specta]
pub fn update_post_process_prompt(
    app: AppHandle,
    id: String,
    name: String,
    prompt: String,
) -> Result<(), String> {
    try_update_settings(&app, |settings| {
        let existing = settings
            .post_process_prompts
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or_else(|| prompt_not_found(&id))?;
        existing.name = name;
        existing.prompt = prompt;
        Ok(())
    })
}

fn prompt_not_found(id: &str) -> String {
    format!("Prompt with id '{}' not found", id)
}

#[tauri::command]
#[specta::specta]
pub fn delete_post_process_prompt(app: AppHandle, id: String) -> Result<(), String> {
    try_update_settings(&app, |settings| {
        let prompts = &mut settings.post_process_prompts;
        if prompts.len() <= 1 {
            return Err("Cannot delete the last prompt".to_string());
        }

        let index = prompts
            .iter()
            .position(|p| p.id == id)
            .ok_or_else(|| prompt_not_found(&id))?;
        prompts.remove(index);

        // If the deleted prompt was selected, select the first one
        if settings.post_process_selected_prompt_id.as_ref() == Some(&id) {
            settings.post_process_selected_prompt_id = prompts.first().map(|p| p.id.clone());
        }
        Ok(())
    })
}

#[tauri::command]
#[specta::specta]
pub async fn fetch_post_process_models(
    app: AppHandle,
    provider_id: String,
) -> Result<Vec<String>, String> {
    let settings = get_settings(&app);
    let provider = settings.find_post_process_provider(&provider_id)?;

    if provider.id == APPLE_INTELLIGENCE_PROVIDER_ID {
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        {
            return Ok(vec![APPLE_INTELLIGENCE_DEFAULT_MODEL_ID.to_string()]);
        }

        #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
        {
            return Err("Apple Intelligence is only available on Apple silicon Macs running macOS 15 or later.".to_string());
        }
    }

    // Get API key
    let api_key = settings
        .post_process_api_keys
        .get(&provider_id)
        .cloned()
        .unwrap_or_default();

    // Skip fetching if no API key for providers that typically need one
    if api_key.trim().is_empty() && provider.id != "custom" {
        return Err(format!(
            "API key is required for {}. Please add an API key to list available models.",
            provider.label
        ));
    }

    crate::llm_client::fetch_models(provider, api_key).await
}

#[tauri::command]
#[specta::specta]
pub fn set_post_process_selected_prompt(app: AppHandle, id: String) -> Result<(), String> {
    try_update_settings(&app, |settings| {
        if !settings.post_process_prompts.iter().any(|p| p.id == id) {
            return Err(prompt_not_found(&id));
        }
        settings.post_process_selected_prompt_id = Some(id);
        Ok(())
    })
}

#[tauri::command]
#[specta::specta]
pub fn change_mute_while_recording_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    update_settings(&app, |settings| settings.mute_while_recording = enabled);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_append_trailing_space_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    update_settings(&app, |settings| settings.append_trailing_space = enabled);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_lazy_stream_close_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    update_settings(&app, |settings| settings.lazy_stream_close = enabled);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_vad_enabled_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    update_settings(&app, |settings| settings.vad_enabled = enabled);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_long_form_chunking_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    update_settings(&app, |settings| settings.long_form_chunking = enabled);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_retry_empty_transcription_setting(
    app: AppHandle,
    enabled: bool,
) -> Result<(), String> {
    update_settings(&app, |settings| {
        settings.retry_empty_transcription = enabled;
    });
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_join_short_recordings_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    update_settings(&app, |settings| {
        settings.join_short_recordings = enabled;
    });
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn change_vad_backend_setting(app: AppHandle, backend: VadBackend) -> Result<(), String> {
    if get_settings(&app).vad_backend == backend {
        return Ok(());
    }

    // Construct/swap the detector and, when necessary, reopen cpal away from
    // the webview thread. Persist only after the runtime change succeeds so a
    // rejected in-progress switch or failed microphone reopen rolls back cleanly.
    with_recorder(&app, move |recorder| recorder.update_vad_backend(backend))
        .await?
        .map_err(|e| format!("Failed to update VAD backend: {e}"))?;

    update_settings(&app, |settings| settings.vad_backend = backend);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_korean_numbers_as_digits_setting(
    app: AppHandle,
    enabled: bool,
) -> Result<(), String> {
    update_settings(&app, |settings| settings.korean_numbers_as_digits = enabled);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_filler_word_removal_enabled_setting(
    app: AppHandle,
    enabled: bool,
) -> Result<(), String> {
    update_settings(&app, |settings| {
        settings.filler_word_removal_enabled = enabled
    });
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_chinese_script_setting(app: AppHandle, script: ChineseScript) -> Result<(), String> {
    update_settings(&app, |settings| settings.chinese_script = script);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_app_language_setting(app: AppHandle, language: String) -> Result<(), String> {
    update_settings(&app, |settings| settings.app_language = language.clone());

    // Refresh the tray menu with the new language
    tray::update_tray_menu(&app);

    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_show_tray_icon_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    update_settings(&app, |settings| settings.show_tray_icon = enabled);

    // `--no-tray` keeps the icon hidden for this run.
    tray::set_tray_visibility(&app, tray::tray_enabled_for(&app));

    Ok(())
}

/// Puts a changed accelerator choice into effect on the next model use. The
/// currently running transcription, if any, keeps its existing engine.
fn apply_accelerator_change(app: &AppHandle, what: &str) {
    let tm = app.state::<Arc<TranscriptionManager>>();
    tm.reload_model_on_next_use();
    tm.retry_transcribe_gpu(what);
}

#[tauri::command]
#[specta::specta]
pub fn change_transcribe_accelerator_setting(
    app: AppHandle,
    accelerator: TranscribeAcceleratorSetting,
) -> Result<(), String> {
    update_settings(&app, |settings| {
        settings.transcribe_accelerator = accelerator
    });
    apply_accelerator_change(&app, "the transcribe.cpp accelerator setting changed");
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn change_transcribe_gpu_device(app: AppHandle, device: Option<String>) -> Result<(), String> {
    update_settings(&app, |settings| settings.transcribe_gpu_device = device);
    apply_accelerator_change(&app, "the transcribe.cpp GPU device setting changed");
    Ok(())
}

/// Return which accelerators and GPU devices are available for this build.
///
/// First-call cost is dominated by enumerating GPU devices through the
/// transcribe.cpp Metal/Vulkan backend, which loads dynamic libraries and
/// probes hardware. Run it on the blocking pool so the webview thread
/// stays responsive — see also the startup pre-warm in `lib.rs`.
#[tauri::command]
#[specta::specta]
pub async fn get_available_accelerators(app: AppHandle) -> AvailableAccelerators {
    tauri::async_runtime::spawn_blocking(move || {
        let tm = app.state::<Arc<TranscriptionManager>>();
        crate::managers::transcription::get_available_accelerators(&tm)
    })
    .await
    .expect("get_available_accelerators panicked")
}
