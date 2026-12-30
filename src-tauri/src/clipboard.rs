use crate::input::{self, EnigoState};
#[cfg(target_os = "linux")]
use crate::settings::TypingTool;
use crate::settings::{get_settings, AppSettings, AutoSubmitKey, ClipboardHandling, PasteMethod};
use enigo::{Enigo, Key};
use log::info;
use std::process::Command;
use std::sync::{mpsc, Mutex, PoisonError};
use std::time::Duration;
use tauri::{AppHandle, Manager};
use tauri_plugin_clipboard_manager::ClipboardExt;

#[cfg(target_os = "linux")]
use crate::{linux_typing, utils::is_wayland};

/// Serializes pastes: overlapping ones would restore each other's transcript as
/// the user's clipboard. Only taken by `paste`, which never runs on the main thread.
static PASTE_LOCK: Mutex<()> = Mutex::new(());

/// Runs `f` with the shared Enigo on the main thread (macOS TIS APIs require it)
/// and waits for the result. Runs inline if already on the main thread, so no deadlock.
fn with_enigo<T: Send + 'static>(
    app_handle: &AppHandle,
    f: impl FnOnce(&mut Enigo) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (tx, rx) = mpsc::sync_channel(1);
    let app = app_handle.clone();
    app_handle
        .run_on_main_thread(move || {
            let result = (|| {
                let enigo_state = app
                    .try_state::<EnigoState>()
                    .ok_or("Enigo state not initialized")?;
                let mut enigo = enigo_state
                    .0
                    .lock()
                    .map_err(|e| format!("Failed to lock Enigo: {}", e))?;
                f(&mut enigo)
            })();
            let _ = tx.send(result);
        })
        .map_err(|e| format!("Failed to run input on the main thread: {}", e))?;
    // A dropped closure (event loop shutting down) closes the channel.
    rx.recv()
        .map_err(|_| "Main thread dropped the input request".to_string())?
}

fn write_text_to_clipboard(app_handle: &AppHandle, text: &str) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    if is_wayland() && linux_typing::is_installed("wl-copy") {
        info!("Using wl-copy for clipboard write on Wayland");
        return linux_typing::run_wl_copy(&["--", text]);
    }

    app_handle
        .clipboard()
        .write_text(text)
        .map_err(|e| format!("Failed to write to clipboard: {}", e))
}

fn finish_clipboard_paste(
    paste_result: Result<(), String>,
    paste_delay_after_ms: u64,
    restore_clipboard: impl FnOnce(),
) -> Result<(), String> {
    std::thread::sleep(Duration::from_millis(paste_delay_after_ms));
    restore_clipboard();
    paste_result
}

/// Pastes text using the clipboard: saves current content, writes text, sends paste keystroke, restores clipboard.
fn paste_via_clipboard(
    text: &str,
    app_handle: &AppHandle,
    paste_method: &PasteMethod,
    paste_delay_ms: u64,
    paste_delay_after_ms: u64,
) -> Result<(), String> {
    let clipboard = app_handle.clipboard();
    #[cfg(target_os = "linux")]
    let saved_formats = crate::clipboard_formats::save(app_handle);
    let saved_text = clipboard.read_text().ok().filter(|t| !t.is_empty());
    // Only probe for an image when there is no text to restore. Text is by far the
    // common case, and reading an image decodes the full bitmap, so this keeps the
    // text path exactly as cheap as it was before.
    let saved_image = if saved_text.is_none() {
        clipboard.read_image().ok().map(|image| image.to_owned())
    } else {
        None
    };

    // Shift+Insert reads PRIMARY in many terminals and the clipboard in GUI
    // apps, so put the transcript on both. Only for Shift+Insert: Ctrl+V never
    // reads PRIMARY, and writing it replaces the user's highlighted text.
    #[cfg(target_os = "linux")]
    let saved_primary = if *paste_method == PasteMethod::ShiftInsert {
        let saved = crate::primary_selection::read();
        match crate::primary_selection::write(text) {
            Ok(()) => Some(saved),
            Err(e) => {
                log::warn!("Could not put the transcript on the primary selection: {e}");
                None
            }
        }
    } else {
        None
    };

    // Write text to clipboard first
    if let Err(e) = write_text_to_clipboard(app_handle, text) {
        #[cfg(target_os = "linux")]
        if let Some(saved) = saved_primary {
            crate::primary_selection::restore(saved);
        }
        return Err(e);
    }

    std::thread::sleep(Duration::from_millis(paste_delay_ms));

    // Capture key injection errors so the original clipboard is restored before
    // propagating them to the caller.
    let paste_result = (|| -> Result<(), String> {
        // Send paste key combo
        #[cfg(target_os = "linux")]
        let key_combo_sent = linux_typing::send_paste_keys(*paste_method);

        #[cfg(not(target_os = "linux"))]
        let key_combo_sent = false;

        // Fall back to enigo if no native tool handled it
        if !key_combo_sent {
            let paste_method = *paste_method;
            // This path cannot detect a mistimed chord, so it keeps a
            // conservative modifier hold.
            let hold = Duration::from_millis(100);
            with_enigo(app_handle, move |enigo| {
                input::send_paste_keys(enigo, paste_method, hold)
            })?;
        }

        Ok(())
    })();

    finish_clipboard_paste(paste_result, paste_delay_after_ms, || {
        #[cfg(target_os = "linux")]
        let restored = saved_formats
            .is_some_and(|formats| crate::clipboard_formats::restore(app_handle, formats));
        #[cfg(not(target_os = "linux"))]
        let restored = false;
        // Restore original clipboard content even when key injection failed.
        // Text takes priority so this path stays identical to the previous behavior;
        // an image is only restored when the clipboard held no text at all, which is
        // the case that used to silently wipe screenshots.
        if restored {
            info!("Restored the clipboard with all its formats");
        } else if let Some(clipboard_content) = saved_text {
            let _ = write_text_to_clipboard(app_handle, &clipboard_content);
        } else if let Some(image) = saved_image {
            info!("Restoring image to clipboard");
            let _ = clipboard.write_image(&image);
        } else {
            // Nothing was there to begin with — don't leave the transcription behind.
            let _ = clipboard.clear();
        }
        #[cfg(target_os = "linux")]
        if let Some(saved) = saved_primary {
            crate::primary_selection::restore(saved);
        }
    })
}

/// Pastes text by invoking an external script.
/// The script receives the text to paste as a single argument.
fn paste_via_external_script(text: &str, script_path: &str) -> Result<(), String> {
    info!("Pasting via external script: {}", script_path);

    // Do not capture the script's stdio. Wayland clipboard helpers such as
    // wl-copy may fork a background selection daemon that inherits those file
    // descriptors; waiting for captured output would then block until the
    // clipboard selection is replaced instead of returning after the script
    // itself exits.
    use std::process::Stdio;
    let status = Command::new(script_path)
        .arg(text)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("Failed to execute external script '{}': {}", script_path, e))?;

    if !status.success() {
        return Err(format!(
            "External script '{}' failed with exit code {:?}",
            script_path,
            status.code()
        ));
    }

    Ok(())
}

/// Whether `text` has Hangul, Han or kana, which X11 cannot reliably type.
///
/// X11 layouts rarely have keys for them, so xdotool and enigo temporarily assign each
/// character to a spare key. An app that reads the new assignment late drops or
/// swaps characters, and longer delays between keys only make that rarer.
#[cfg(target_os = "linux")]
fn has_cjk(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(c,
            '\u{1100}'..='\u{11FF}'     // Hangul Jamo
            | '\u{3040}'..='\u{30FF}'   // Hiragana, Katakana
            | '\u{3130}'..='\u{318F}'   // Hangul Compatibility Jamo
            | '\u{3400}'..='\u{4DBF}'   // Han extension A
            | '\u{4E00}'..='\u{9FFF}'   // Han
            | '\u{AC00}'..='\u{D7A3}'   // Hangul syllables
            | '\u{F900}'..='\u{FAFF}'   // Han compatibility
            | '\u{20000}'..='\u{3FFFF}' // Han, supplementary planes
        )
    })
}

/// Whether direct typing should go through the clipboard instead. A typing tool
/// the user picked is always used as is.
#[cfg(target_os = "linux")]
fn direct_needs_clipboard(text: &str, typing_tool: TypingTool, wayland: bool) -> bool {
    !wayland && typing_tool == TypingTool::Auto && has_cjk(text)
}

/// Types text directly by simulating individual key presses.
fn paste_direct(
    text: &str,
    app_handle: &AppHandle,
    #[cfg(target_os = "linux")] typing_tool: TypingTool,
    #[cfg(target_os = "linux")] paste_delay_ms: u64,
    #[cfg(target_os = "linux")] paste_delay_after_ms: u64,
) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        if direct_needs_clipboard(text, typing_tool, is_wayland()) {
            info!("Pasting CJK text with Shift+Insert: X11 typing can drop characters");
            return paste_via_clipboard(
                text,
                app_handle,
                &PasteMethod::ShiftInsert,
                paste_delay_ms,
                paste_delay_after_ms,
            );
        }
        if linux_typing::type_text(text, typing_tool)? {
            return Ok(());
        }
        info!("Falling back to enigo for direct text input");
    }

    let text = text.to_string();
    with_enigo(app_handle, move |enigo| {
        input::paste_text_direct(enigo, &text)
    })
}

pub(crate) fn send_return_key(enigo: &mut Enigo, key_type: AutoSubmitKey) -> Result<(), String> {
    let modifiers: &[Key] = match key_type {
        AutoSubmitKey::Enter => &[],
        AutoSubmitKey::CtrlEnter => &[Key::Control],
        AutoSubmitKey::CmdEnter => &[Key::Meta],
    };
    input::press_chord(enigo, modifiers, Key::Return, Duration::ZERO)
}

/// Returns `false` when the X server didn't take the keys. Tried before enigo,
/// which doesn't start when the keyboard layout leaves no keycode unused.
#[cfg(target_os = "linux")]
fn send_return_key_via_xtest(key_type: AutoSubmitKey) -> bool {
    use crate::x11_keys::{send_combo, CONTROL_L, RETURN, SUPER_L};
    let modifiers: &[u32] = match key_type {
        AutoSubmitKey::Enter => &[],
        AutoSubmitKey::CtrlEnter => &[CONTROL_L],
        AutoSubmitKey::CmdEnter => &[SUPER_L],
    };
    send_combo(modifiers, RETURN)
        .inspect_err(|e| log::warn!("XTEST could not send the auto-submit key: {e}"))
        .is_ok()
}

fn should_send_auto_submit(auto_submit: bool, paste_method: PasteMethod) -> bool {
    auto_submit && paste_method != PasteMethod::None
}

/// What [`paste`] did with the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteOutcome {
    Pasted,
    /// The focused window takes no input from Handy, so nothing arrived.
    Blocked,
}

/// Whether `paste_method` works by sending keystrokes to the focused window.
fn sends_keys(paste_method: PasteMethod) -> bool {
    match paste_method {
        PasteMethod::Direct
        | PasteMethod::CtrlV
        | PasteMethod::CtrlShiftV
        | PasteMethod::ShiftInsert => true,
        PasteMethod::None | PasteMethod::ExternalScript => false,
    }
}

/// Pastes `text` into the focused app. Call from a worker thread, never the main
/// thread: it sleeps between steps (input injection hops via `with_enigo`).
pub fn paste(text: String, app_handle: AppHandle) -> Result<PasteOutcome, String> {
    let settings = get_settings(&app_handle);
    paste_with(text, app_handle, settings)
}

/// [`paste`] for part of a dictation that is still going: never submits it.
/// [`submit_typed`] does, if the part turns out to be the last.
pub fn paste_part(text: String, app_handle: AppHandle) -> Result<PasteOutcome, String> {
    let settings = AppSettings {
        auto_submit: false,
        ..get_settings(&app_handle)
    };
    paste_with(text, app_handle, settings)
}

/// Submits what [`paste_part`] typed, if auto-submit is on. For a dictation that
/// ends with nothing left to paste. Call from a worker thread, like [`paste`].
pub fn submit_typed(app_handle: &AppHandle) {
    let settings = get_settings(app_handle);
    // A reliable paste may still be waiting for the app to read the text, and
    // Enter would then submit whatever was there before.
    if settings.reliable_paste && cfg!(any(target_os = "macos", target_os = "windows")) {
        info!("Not auto-submitting: the reliable paste may not have arrived yet");
        return;
    }
    if should_send_auto_submit(settings.auto_submit, settings.paste_method) {
        let _paste = PASTE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        send_auto_submit(app_handle, settings.auto_submit_key);
    }
}

fn send_auto_submit(app_handle: &AppHandle, key: AutoSubmitKey) {
    std::thread::sleep(Duration::from_millis(50));
    #[cfg(target_os = "linux")]
    let sent = !is_wayland() && send_return_key_via_xtest(key);
    #[cfg(not(target_os = "linux"))]
    let sent = false;
    if sent {
        info!("Auto-submitted using XTEST");
    } else if let Err(error) = with_enigo(app_handle, move |enigo| send_return_key(enigo, key)) {
        log::warn!("Paste succeeded, but auto-submit failed: {error}");
    }
}

fn paste_with(
    text: String,
    app_handle: AppHandle,
    settings: AppSettings,
) -> Result<PasteOutcome, String> {
    let _paste = PASTE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);

    // Windows drops the keystrokes Handy sends to an elevated window and may
    // not say so, so ask before pasting instead of trusting the result. The
    // paste still runs as usual; only what Handy reports changes.
    let blocked =
        sends_keys(settings.paste_method) && crate::utils::foreground_window_is_elevated();
    let result = paste_as_configured(text, app_handle, settings);
    if !blocked {
        return result.map(|()| PasteOutcome::Pasted);
    }
    if let Err(e) = result {
        log::warn!("Paste into an elevated window failed: {e}");
    }
    Ok(PasteOutcome::Blocked)
}

fn paste_as_configured(
    text: String,
    app_handle: AppHandle,
    settings: AppSettings,
) -> Result<(), String> {
    let paste_method = settings.paste_method;
    let paste_delay_ms = settings.paste_delay_ms;
    let paste_delay_after_ms = settings.paste_delay_after_ms;

    // Append trailing space if setting is enabled
    let text = if settings.append_trailing_space {
        format!("{} ", text)
    } else {
        text
    };

    info!(
        "Using paste method: {:?}, delay before: {}ms, delay after: {}ms",
        paste_method, paste_delay_ms, paste_delay_after_ms
    );

    // Perform the paste operation
    match paste_method {
        PasteMethod::None => {
            info!("PasteMethod::None selected - skipping paste action");
        }
        PasteMethod::Direct => {
            paste_direct(
                &text,
                &app_handle,
                #[cfg(target_os = "linux")]
                settings.typing_tool,
                #[cfg(target_os = "linux")]
                paste_delay_ms,
                #[cfg(target_os = "linux")]
                paste_delay_after_ms,
            )?;
        }
        PasteMethod::CtrlV | PasteMethod::CtrlShiftV | PasteMethod::ShiftInsert => {
            // Debug-gated receipt-sequenced paste (#502): restore the clipboard
            // after the target actually reads the transcript, not on a timer.
            // On success it fully handles the paste (including auto-submit and
            // clipboard handling) asynchronously; on failure fall through to
            // the legacy path untouched.
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            if settings.reliable_paste {
                // Runs entirely on the main thread, as it requires.
                let (text, app) = (text.clone(), app_handle.clone());
                let (auto_submit, auto_submit_key, clipboard_handling) = (
                    settings.auto_submit,
                    settings.auto_submit_key,
                    settings.clipboard_handling,
                );
                let reliable_result = with_enigo(&app_handle, move |enigo| {
                    crate::paste_tx::try_reliable_paste(
                        &text,
                        &app,
                        &paste_method,
                        enigo,
                        auto_submit,
                        auto_submit_key,
                        clipboard_handling,
                    )
                });
                match reliable_result {
                    Ok(()) => return Ok(()),
                    Err(e) => {
                        log::warn!("Reliable paste unavailable ({e}); falling back to legacy paste")
                    }
                }
            }
            paste_via_clipboard(
                &text,
                &app_handle,
                &paste_method,
                paste_delay_ms,
                paste_delay_after_ms,
            )?
        }
        PasteMethod::ExternalScript => {
            let script_path = settings
                .external_script_path
                .as_ref()
                .filter(|p| !p.is_empty())
                .ok_or("External script path is not configured")?;
            paste_via_external_script(&text, script_path)?;
        }
    }

    if should_send_auto_submit(settings.auto_submit, paste_method) {
        send_auto_submit(&app_handle, settings.auto_submit_key);
    }

    // After pasting, optionally copy to clipboard based on settings
    if settings.clipboard_handling == ClipboardHandling::CopyToClipboard {
        write_text_to_clipboard(&app_handle, &text)?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[cfg(target_os = "linux")]
    #[test]
    fn direct_typing_of_cjk_on_x11_uses_the_clipboard() {
        for text in ["안녕하세요", "GPU 4개", "ㅋㅋ", "こんにちは", "漢字"] {
            assert!(
                direct_needs_clipboard(text, TypingTool::Auto, false),
                "{text}"
            );
        }
        for text in ["hello, world 123!", "Grüße, café", "Привет", ""] {
            assert!(
                !direct_needs_clipboard(text, TypingTool::Auto, false),
                "{text}"
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn direct_typing_keeps_a_chosen_tool_and_wayland_tools() {
        assert!(!direct_needs_clipboard(
            "안녕하세요",
            TypingTool::Xdotool,
            false
        ));
        assert!(!direct_needs_clipboard(
            "안녕하세요",
            TypingTool::Auto,
            true
        ));
    }

    #[test]
    fn auto_submit_requires_setting_enabled() {
        assert!(!should_send_auto_submit(false, PasteMethod::CtrlV));
        assert!(!should_send_auto_submit(false, PasteMethod::Direct));
    }

    #[test]
    fn auto_submit_skips_none_paste_method() {
        assert!(!should_send_auto_submit(true, PasteMethod::None));
    }

    #[test]
    fn auto_submit_runs_for_active_paste_methods() {
        assert!(should_send_auto_submit(true, PasteMethod::CtrlV));
        assert!(should_send_auto_submit(true, PasteMethod::Direct));
        assert!(should_send_auto_submit(true, PasteMethod::CtrlShiftV));
        assert!(should_send_auto_submit(true, PasteMethod::ShiftInsert));
    }

    #[test]
    fn clipboard_is_restored_before_key_injection_error_is_returned() {
        let restored = Cell::new(false);
        let result = finish_clipboard_paste(Err("input failed".into()), 0, || {
            restored.set(true);
        });

        assert_eq!(result.unwrap_err(), "input failed");
        assert!(restored.get());
    }

    #[cfg(unix)]
    #[test]
    fn external_script_does_not_wait_for_inherited_stdio() {
        use std::fs;
        use std::os::unix::fs::PermissionsExt;
        use std::sync::mpsc;
        use std::thread;

        let script_path = std::env::temp_dir().join(format!(
            "handy-external-script-{}-{}.sh",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("system clock should be after UNIX_EPOCH")
                .as_nanos()
        ));
        fs::write(&script_path, "#!/bin/sh\nsleep 3 &\nexit 0\n").expect("write external script");
        let mut permissions = fs::metadata(&script_path)
            .expect("read external script metadata")
            .permissions();
        permissions.set_mode(0o700);
        fs::set_permissions(&script_path, permissions).expect("make external script executable");

        let (sender, receiver) = mpsc::channel();
        let script_path_for_thread = script_path.clone();
        thread::spawn(move || {
            let result =
                paste_via_external_script("test", script_path_for_thread.to_str().unwrap());
            sender.send(result).expect("send script result");
        });

        let result = receiver
            .recv_timeout(Duration::from_secs(1))
            .expect("external script should return without waiting for its child");
        fs::remove_file(script_path).expect("remove external script");
        assert!(result.is_ok());
    }
}
