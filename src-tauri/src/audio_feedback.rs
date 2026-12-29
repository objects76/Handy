use crate::audio_toolkit::audio::output_device_name;
use crate::settings::{get_settings, AppSettings, SoundTheme};
use log::{error, warn};
use rodio::cpal::traits::HostTrait;
use rodio::DeviceSinkBuilder;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::thread;
use tauri::path::BaseDirectory;
use tauri::{AppHandle, Manager};

pub enum SoundType {
    Start,
    Stop,
}

fn sound_path(
    app: &AppHandle,
    settings: &AppSettings,
    sound_type: SoundType,
) -> tauri::Result<PathBuf> {
    let theme = settings.sound_theme;
    if theme == SoundTheme::Custom {
        let file = match sound_type {
            SoundType::Start => "custom_start.wav",
            SoundType::Stop => "custom_stop.wav",
        };
        return crate::portable::resolve_app_data(app, file);
    }
    let file = match sound_type {
        SoundType::Start => theme.to_start_path(),
        SoundType::Stop => theme.to_stop_path(),
    };
    app.path().resolve(file, BaseDirectory::Resource)
}

/// Plays the sound without waiting for it to end.
pub fn play_feedback_sound(app: &AppHandle, sound_type: SoundType) {
    let settings = get_settings(app);
    if settings.audio_feedback {
        let app = app.clone();
        thread::spawn(move || play_sound(&app, &settings, sound_type));
    }
}

pub fn play_feedback_sound_blocking(app: &AppHandle, sound_type: SoundType) {
    let settings = get_settings(app);
    if settings.audio_feedback {
        play_sound(app, &settings, sound_type);
    }
}

/// Plays the sound even while feedback sounds are off.
pub fn play_test_sound(app: &AppHandle, sound_type: SoundType) {
    play_sound(app, &get_settings(app), sound_type);
}

fn play_sound(app: &AppHandle, settings: &AppSettings, sound_type: SoundType) {
    let Ok(path) = sound_path(app, settings, sound_type) else {
        return;
    };
    if let Err(e) = play_audio_file(
        &path,
        settings.selected_output_device.as_deref(),
        settings.audio_feedback_volume,
    ) {
        error!("Failed to play sound '{}': {}", path.display(), e);
    }
}

fn play_audio_file(
    path: &Path,
    selected_device: Option<&str>,
    volume: f32,
) -> Result<(), Box<dyn std::error::Error>> {
    let device = match selected_device.filter(|name| *name != "Default") {
        None => None,
        Some(name) => {
            let found = crate::audio_toolkit::get_cpal_host()
                .output_devices()?
                .find(|device| output_device_name(device).as_deref() == Some(name));
            if found.is_none() {
                warn!("Device '{}' not found, using default device", name);
            }
            found
        }
    };
    let sink_builder = match device {
        Some(device) => DeviceSinkBuilder::from_device(device)?,
        None => DeviceSinkBuilder::from_default_device()?,
    };

    // rodio defaults to a fixed 2048-frame buffer, which some Bluetooth
    // outputs reject (#2524).
    let device_sink = sink_builder
        .with_buffer_size(rodio::cpal::BufferSize::Default)
        .open_stream()?;
    let mixer = device_sink.mixer();

    let file = File::open(path)?;
    let buf_reader = BufReader::new(file);

    let player = rodio::play(mixer, buf_reader)?;
    player.set_volume(volume);
    player.sleep_until_end();

    Ok(())
}
