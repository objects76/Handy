//! "Only My Voice": the registered voice, the model that recognizes it, and
//! the detector that leaves other voices out of a recording.
//!
//! The recordings made to register a voice are never saved, only the numbers
//! that describe the voice, and those stay in the app data folder.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use futures_util::StreamExt;
use log::{debug, info, warn};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use specta::Type;
use tauri::{AppHandle, Manager};
use tauri_specta::Event;
use tokio::io::AsyncWriteExt;

use crate::audio_toolkit::constants::WHISPER_SAMPLE_RATE;
use crate::audio_toolkit::speaker::{SpeakerModel, VoiceProfile, WINDOW_SAMPLES};
use crate::audio_toolkit::vad::{OwnVoiceVad, VadFrame, VoiceActivityDetector, VoiceScorer};
use crate::audio_toolkit::VadPolicy;
use crate::managers::audio::{create_smoothed_detector, AudioRecordingManager};
use crate::settings::{get_settings, write_settings};

/// CAM++ from 3D-Speaker (Apache-2.0), as converted by sherpa-onnx.
const MODEL_ID: &str = "3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced";
const MODEL_URL: &str = "https://huggingface.co/csukuangfj/speaker-embedding-models/resolve/7829dca2f727a909e19d85983779c16db91a8f98/3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx";
const MODEL_SHA256: &str = "53cab20ba8f2eb2f6e2d89ecc18e88ef3222169b61b4419cbc13666744a4574b";
const MODEL_BYTES: u64 = 28_281_165;

/// Speech at least this similar to the registered voice is kept. Measured on
/// nine Korean speakers taking turns with others: at most 4% of the own speech
/// is lost, and typically 2 to 7% of the other speech gets through (22% for the
/// worst pair). Lower lets similar voices through; higher loses more of the own
/// speech in loud places, already 4 to 18% with noise 5 dB below it.
const SIMILARITY_THRESHOLD: f32 = 0.45;

const REGISTRATION_BINDING: &str = "own_voice_registration";
const REGISTRATION_TIME: Duration = Duration::from_secs(20);
/// Speech needed within that time.
const MIN_SPEECH_SAMPLES: usize = 8 * WHISPER_SAMPLE_RATE as usize;

fn folder(app: &AppHandle) -> Result<PathBuf> {
    Ok(crate::portable::app_data_dir(app)?.join("own_voice"))
}

fn model_path(app: &AppHandle) -> Result<PathBuf> {
    Ok(folder(app)?.join(format!("{MODEL_ID}.onnx")))
}

fn profile_path(app: &AppHandle) -> Result<PathBuf> {
    Ok(folder(app)?.join("profile.json"))
}

/// The registered voice, if there is one that the current model can use.
fn load_profile(app: &AppHandle) -> Option<VoiceProfile> {
    let json = std::fs::read(profile_path(app).ok()?).ok()?;
    match serde_json::from_slice::<VoiceProfile>(&json) {
        Ok(profile) => profile.is_for(MODEL_ID).then_some(profile),
        Err(e) => {
            warn!("The registered voice can't be read: {e}");
            None
        }
    }
}

/// Loads in the background, since that takes a moment and the first voice is
/// only judged seconds into a recording.
struct BackgroundScorer {
    profile: VoiceProfile,
    model: Mutex<ModelSlot>,
}

enum ModelSlot {
    Loading(std::thread::JoinHandle<Result<SpeakerModel>>),
    Ready(SpeakerModel),
    Failed,
}

impl VoiceScorer for BackgroundScorer {
    fn window_samples(&self) -> usize {
        WINDOW_SAMPLES
    }

    fn score(&mut self, speech: &[f32]) -> Result<f32> {
        let slot = self.model.get_mut().unwrap_or_else(PoisonError::into_inner);
        if matches!(slot, ModelSlot::Loading(_)) {
            if let ModelSlot::Loading(thread) = std::mem::replace(slot, ModelSlot::Failed) {
                let model = thread
                    .join()
                    .map_err(|_| anyhow::anyhow!("loading the voice model panicked"))??;
                *slot = ModelSlot::Ready(model);
            }
        }
        match slot {
            ModelSlot::Ready(model) => Ok(self.profile.similarity(&model.embed(speech)?)),
            _ => bail!("the voice model is not loaded"),
        }
    }
}

/// `detector`, with everyone but the registered voice left out.
pub fn filter(app: &AppHandle, detector: Box<dyn VoiceActivityDetector>) -> Result<OwnVoiceVad> {
    let profile = load_profile(app).context("No voice is registered for Only My Voice")?;
    let path = model_path(app)?;
    ensure!(path.is_file(), "The voice model is missing");
    let scorer = BackgroundScorer {
        profile,
        model: Mutex::new(ModelSlot::Loading(std::thread::spawn(move || {
            SpeakerModel::load(&path)
        }))),
    };
    Ok(OwnVoiceVad::new(
        detector,
        Box::new(scorer),
        SIMILARITY_THRESHOLD,
    ))
}

/// Fetches the model unless it's there. Only a complete, verified file gets
/// the final name.
async fn ensure_model(app: &AppHandle) -> Result<PathBuf> {
    let path = model_path(app)?;
    if path.is_file() {
        return Ok(path);
    }
    info!("Downloading the voice model ({MODEL_BYTES} bytes)");
    tokio::fs::create_dir_all(folder(app)?).await?;
    let partial = path.with_extension("partial");
    let mut file = tokio::fs::File::create(&partial).await?;
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(30))
        .build()?;
    let mut body = client
        .get(MODEL_URL)
        .send()
        .await?
        .error_for_status()?
        .bytes_stream();
    let mut hash = Sha256::new();
    while let Some(bytes) = body.next().await {
        let bytes = bytes?;
        hash.update(&bytes);
        file.write_all(&bytes).await?;
    }
    file.sync_all().await?;
    drop(file);
    if format!("{:x}", hash.finalize()) != MODEL_SHA256 {
        let _ = tokio::fs::remove_file(&partial).await;
        bail!("The downloaded voice model is damaged");
    }
    tokio::fs::rename(&partial, &path).await?;
    Ok(path)
}

/// How far a registration's recording has come, from 0 to 1. The first one
/// says the microphone is on.
#[derive(Clone, Debug, Serialize, Deserialize, Type, tauri_specta::Event)]
pub struct OwnVoiceProgress(pub f32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum RegistrationOutcome {
    Registered,
    /// Not enough speech was heard to describe the voice.
    TooShort,
    Cancelled,
}

/// Records for [`REGISTRATION_TIME`]. `None` if it was cancelled.
async fn record_registration(
    app: &AppHandle,
    recorder: &Arc<AudioRecordingManager>,
) -> Result<Option<Vec<f32>>> {
    let generation = recorder.cancel_generation();
    let starter = Arc::clone(recorder);
    // Without VAD: the detector may be leaving other voices out right now.
    let ready = tokio::task::spawn_blocking(move || {
        starter
            .try_start_recording(REGISTRATION_BINDING, VadPolicy::Disabled, None)
            .map(|readiness| readiness.wait())
    })
    .await??;

    let started = tokio::time::Instant::now();
    while ready && started.elapsed() < REGISTRATION_TIME {
        if recorder.was_cancelled_since(generation) {
            return Ok(None);
        }
        let fraction = started.elapsed().as_secs_f32() / REGISTRATION_TIME.as_secs_f32();
        if let Err(e) = OwnVoiceProgress(fraction).emit(app) {
            debug!("Failed to emit registration progress: {e}");
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let stopper = Arc::clone(recorder);
    Ok(tokio::task::spawn_blocking(move || {
        stopper.stop_recording(REGISTRATION_BINDING, generation)
    })
    .await?)
}

/// Describes the voice in `recording` and saves that. `false` if there is too
/// little speech in it.
fn save_profile(app: &AppHandle, model: PathBuf, recording: &[f32]) -> Result<bool> {
    let mut detector = create_smoothed_detector(get_settings(app).vad_backend, app)?;
    let mut speech = Vec::new();
    for frame in recording.chunks_exact(detector.frame_samples()) {
        if let VadFrame::Speech(samples) = detector.push_frame(frame)? {
            speech.extend_from_slice(samples);
        }
    }
    debug!(
        "Registration has {} samples of speech in {}",
        speech.len(),
        recording.len()
    );
    if speech.len() < MIN_SPEECH_SAMPLES {
        return Ok(false);
    }
    let profile = VoiceProfile::from_speech(&SpeakerModel::load(&model)?, MODEL_ID, &speech)?;
    let path = profile_path(app)?;
    let partial = path.with_extension("partial");
    std::fs::write(&partial, serde_json::to_vec(&profile)?)?;
    std::fs::rename(&partial, &path)?;
    Ok(true)
}

/// Saves the setting and puts it in effect, or leaves both as they were.
fn set_enabled(app: &AppHandle, enabled: bool) -> Result<()> {
    let mut settings = get_settings(app);
    let previous = std::mem::replace(&mut settings.own_voice_only, enabled);
    write_settings(app, settings);
    let recorder = Arc::clone(&app.state::<Arc<AudioRecordingManager>>());
    recorder.refresh_vad().inspect_err(|_| {
        let mut settings = get_settings(app);
        settings.own_voice_only = previous;
        write_settings(app, settings);
    })
}

async fn register(app: &AppHandle) -> Result<RegistrationOutcome> {
    let recorder = Arc::clone(&app.state::<Arc<AudioRecordingManager>>());
    let generation = recorder.cancel_generation();
    let model = ensure_model(app).await?;
    if recorder.was_cancelled_since(generation) {
        return Ok(RegistrationOutcome::Cancelled);
    }
    let Some(recording) = record_registration(app, &recorder).await? else {
        return Ok(RegistrationOutcome::Cancelled);
    };
    let app = app.clone();
    tokio::task::spawn_blocking(move || {
        if !save_profile(&app, model, &recording)? {
            return Ok(RegistrationOutcome::TooShort);
        }
        // Whoever registers a voice wants it used.
        set_enabled(&app, true)?;
        Ok(RegistrationOutcome::Registered)
    })
    .await?
}

/// Records the user's voice and turns "Only My Voice" on.
#[tauri::command]
#[specta::specta]
pub async fn register_own_voice(app: AppHandle) -> Result<RegistrationOutcome, String> {
    register(&app).await.map_err(|e| {
        warn!("Registering a voice failed: {e:#}");
        format!("{e:#}")
    })
}

#[tauri::command]
#[specta::specta]
pub async fn cancel_own_voice_registration(app: AppHandle) -> Result<(), String> {
    let recorder = Arc::clone(&app.state::<Arc<AudioRecordingManager>>());
    tokio::task::spawn_blocking(move || recorder.cancel_recording())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn is_own_voice_registered(app: AppHandle) -> bool {
    load_profile(&app).is_some() && model_path(&app).is_ok_and(|path| path.is_file())
}

/// Forgets the registered voice and turns "Only My Voice" off.
#[tauri::command]
#[specta::specta]
pub async fn delete_own_voice(app: AppHandle) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        set_enabled(&app, false)?;
        std::fs::remove_file(profile_path(&app)?).context("Failed to delete the voice")
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
#[specta::specta]
pub async fn change_own_voice_only_setting(app: AppHandle, enabled: bool) -> Result<(), String> {
    tokio::task::spawn_blocking(move || set_enabled(&app, enabled))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}
