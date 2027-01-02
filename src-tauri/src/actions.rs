use crate::audio_feedback::{play_feedback_sound, play_feedback_sound_blocking, SoundType};
use crate::audio_toolkit::{SilenceAlert, TakenAudio, VadPolicy};
use crate::dictation_state::{DictationState, EndedBy, RecordingSettings};
use crate::managers::audio::{recording_notice_code, AudioRecordingManager};
use crate::managers::history::HistoryManager;
use crate::managers::model::ModelManager;
use crate::managers::transcription::policy::{live_decode, LiveDecode, ModelTraits};
use crate::managers::transcription::StreamWorkKind;
use crate::managers::transcription::{LivePart, Transcription, TranscriptionManager};
use crate::notices::{self, Notice, NoticeCode, NoticeSource};
use crate::post_processing::process_transcription_output;
use crate::request_ending::ends_in_request;
use crate::settings::{get_settings, OverlayStyle};
use crate::shortcut;
use crate::take_name::{add_active_app, new_recording_name};
use crate::transcription_coordinator::ended_by;
use crate::tray::{set_tray_state, TrayIconState};
use crate::typing_queue::TypingTurn;
use crate::utils::{
    self, show_processing_overlay, show_recording_overlay, show_transcribing_overlay,
};
use crate::TranscriptionCoordinator;
use log::{debug, error, warn};
use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};
use specta::Type;
use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};
use tauri_specta::Event;

/// How a dictation ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum TranscriptionOutcome {
    /// The text was typed.
    Typed,
    /// Nothing was heard, so nothing was typed.
    Empty,
    /// The microphone sent only digital silence (e.g. muted).
    Silent,
    /// Transcribing or pasting failed.
    Failed,
}

/// Emitted when a dictation finishes (not on cancel); onboarding uses it to measure speed.
#[derive(Clone, Debug, Serialize, Deserialize, Type, tauri_specta::Event)]
pub struct TranscriptionCompleteEvent {
    pub outcome: TranscriptionOutcome,
    pub audio_seconds: f64,
    pub wait_seconds: f64,
}

fn emit_transcription_complete(
    app: &AppHandle,
    outcome: TranscriptionOutcome,
    sample_count: usize,
    stop_time: Instant,
) {
    let event = TranscriptionCompleteEvent {
        outcome,
        audio_seconds: sample_count as f64
            / crate::audio_toolkit::constants::WHISPER_SAMPLE_RATE as f64,
        wait_seconds: stop_time.elapsed().as_secs_f64(),
    };
    if let Err(e) = event.emit(app) {
        warn!("Failed to emit transcription complete: {e}");
    }
}

/// Nothing to type: `Typed` if parts of it were typed at pauses, `Silent` if
/// the microphone sent only zeros, else `Empty`.
fn empty_outcome(input_silent: bool, parts_typed: bool) -> TranscriptionOutcome {
    if parts_typed {
        TranscriptionOutcome::Typed
    } else if input_silent {
        TranscriptionOutcome::Silent
    } else {
        TranscriptionOutcome::Empty
    }
}

const CANCELLATION_POLL_INTERVAL: Duration = Duration::from_millis(25);

/// Bumped per recording session, so a late paste from an earlier session
/// doesn't reset the tray or hide the overlay of a newer one.
static RECORDING_SESSION: AtomicU64 = AtomicU64::new(0);

/// What the current recording started with.
static RECORDING_SETTINGS: Mutex<Option<RecordingSettings>> = Mutex::new(None);

/// Drop guard that finishes the transcription pipeline, including immediate
/// model unloading on early exits.
struct FinishGuard(AppHandle, Arc<TranscriptionManager>);
impl Drop for FinishGuard {
    fn drop(&mut self) {
        self.1.maybe_unload_immediately("transcription session");
        if let Some(c) = self.0.try_state::<TranscriptionCoordinator>() {
            c.notify_processing_finished();
        }
        // The pipeline just freed its large transient buffers (captured PCM,
        // WAV copy, engine scratch); hand the cached pages back to the OS so
        // they don't sit in malloc arenas until they get swapped out (#1792).
        crate::memory::trim_freed_memory();
    }
}

// Shortcut Action Trait
pub trait ShortcutAction: Send + Sync {
    fn start(&self, app: &AppHandle, binding_id: &str, shortcut_str: &str);
    fn stop(&self, app: &AppHandle, binding_id: &str, shortcut_str: &str);
    /// Type what was said so far while the recording goes on.
    fn type_so_far(&self, _app: &AppHandle, _binding_id: &str) {}
}

// Transcribe Action
struct TranscribeAction {
    post_process: bool,
}

async fn complete_unless_cancelled<F, C>(operation: F, is_cancelled: C) -> Option<F::Output>
where
    F: Future,
    C: Fn() -> bool,
{
    tokio::pin!(operation);

    loop {
        if is_cancelled() {
            return None;
        }

        if let Ok(result) =
            tokio::time::timeout(CANCELLATION_POLL_INTERVAL, operation.as_mut()).await
        {
            return Some(result);
        }
    }
}

fn should_use_streaming_overlay(style: OverlayStyle, is_streaming: bool) -> bool {
    style == OverlayStyle::Live && is_streaming
}

impl ShortcutAction for TranscribeAction {
    fn start(&self, app: &AppHandle, binding_id: &str, _shortcut_str: &str) {
        let start_time = Instant::now();
        debug!("TranscribeAction::start called for binding: {}", binding_id);

        // Load model in the background
        let tm = app.state::<Arc<TranscriptionManager>>();
        let rm = app.state::<Arc<AudioRecordingManager>>();

        // Load ASR model and VAD model in parallel
        let kickoff_started = Instant::now();
        // An empty selection has nothing to load; the check below says so.
        let selected_model = get_settings(app).selected_model;
        let load_started = !selected_model.is_empty() && tm.initiate_model_load(true);
        let rm_clone = Arc::clone(&rm);
        std::thread::spawn(move || {
            if let Err(e) = rm_clone.preload_vad() {
                debug!("VAD pre-load failed: {}", e);
            }
        });
        let kickoff_elapsed = kickoff_started.elapsed();

        // Don't open the mic if nothing can transcribe the recording. A load
        // started above reports its own failure; one already running doesn't.
        if !tm.is_model_loaded() {
            if selected_model.is_empty() {
                warn!("Not starting recording: no model is selected");
                tm.raise_no_model_selected();
                return;
            }
            if let Err(e) = app
                .state::<Arc<ModelManager>>()
                .get_model_path(&selected_model)
            {
                warn!("Not starting recording: no model can transcribe it ({})", e);
                if !load_started {
                    tm.raise_model_load_failed(&selected_model, &e);
                }
                return;
            }
        }

        let binding_id = binding_id.to_string();
        RECORDING_SESSION.fetch_add(1, Ordering::SeqCst);
        let tray_started = Instant::now();
        set_tray_state(app, TrayIconState::Recording);
        let tray_elapsed = tray_started.elapsed();

        // Get the microphone mode to determine audio feedback timing
        let plan_started = Instant::now();
        let settings = get_settings(app);
        let is_always_on = settings.always_on_microphone;
        *RECORDING_SETTINGS
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(RecordingSettings::new(&settings));

        let selected_model_info = app
            .state::<Arc<ModelManager>>()
            .get_model_info(&settings.selected_model);

        // Use the app-facing model capability as the single pre-recording source
        // for live streaming decisions. Unknown support is represented as false
        // until the model registry is updated by discovery or runtime load.
        let model_supports_streaming = selected_model_info
            .as_ref()
            .map(|m| m.supports_streaming)
            .unwrap_or(false);
        let previews_live = selected_model_info
            .as_ref()
            .is_some_and(|m| m.previews_live);
        // Telling voices apart needs VAD, so that setting counts as on.
        let vad_policy = if !settings.vad_enabled && !settings.own_voice_only {
            VadPolicy::Disabled
        } else if model_supports_streaming {
            VadPolicy::Streaming
        } else if previews_live {
            VadPolicy::Phrases
        } else {
            VadPolicy::Offline
        };
        // A guess until the model loads: the worker decides again with the loaded
        // model, and a wrong guess costs only an idle worker.
        let expected_model = ModelTraits {
            streaming: model_supports_streaming,
            long_form: previews_live && !model_supports_streaming,
        };
        if live_decode(expected_model, settings.long_form_chunking) != LiveDecode::None {
            tm.start_stream();
        }
        let plan_elapsed = plan_started.elapsed();

        // Sizing the overlay follows the same advertised capability. A model that
        // shows no text while recording (or whose capability is not known yet)
        // gets the compact pill instead of an oversized transparent live window.
        let overlay_started = Instant::now();
        match settings.overlay_style {
            OverlayStyle::Live if previews_live => utils::show_streaming_overlay(app),
            OverlayStyle::Live | OverlayStyle::Minimal => show_recording_overlay(app),
            OverlayStyle::None => {} // show_overlay_state no-ops on None anyway
        }
        // Everything above runs before capture can begin, so each span here is
        // added keypress->capture latency.
        debug!(
            "start-path pre-recording steps: model_kickoff={:?} tray={:?} settings+stream_plan={:?} overlay={:?}",
            kickoff_elapsed,
            tray_elapsed,
            plan_elapsed,
            overlay_started.elapsed()
        );
        debug!("Microphone mode - always_on: {}", is_always_on);

        // The coordinator decides what a pause does: nothing while the key is
        // held.
        let silence_alert = (settings.type_on_pause_ms > 0).then(|| {
            let app = app.clone();
            SilenceAlert {
                after: Duration::from_millis(settings.type_on_pause_ms),
                notify: Arc::new(move |silence| {
                    if let Some(coordinator) = app.try_state::<TranscriptionCoordinator>() {
                        coordinator.notify_silence(silence);
                    }
                }),
            }
        });

        let mut recording_error: Option<anyhow::Error> = None;
        let recording_start_time = Instant::now();
        match rm.try_start_recording(&binding_id, vad_policy, silence_alert) {
            Ok(readiness) => {
                debug!(
                    "Recording request accepted in {:?}; waiting for first microphone samples",
                    recording_start_time.elapsed()
                );
                let generation = readiness.generation();
                let app_clone = app.clone();
                let rm_clone = Arc::clone(&rm);
                std::thread::spawn(move || {
                    if !readiness.wait() {
                        debug!("Microphone readiness wait ended without receiving samples");
                        return;
                    }

                    // Development-only preview hook for evaluating the brief
                    // arming animation on hardware that normally starts too fast
                    // to make it visible.
                    #[cfg(debug_assertions)]
                    if let Ok(delay_ms) = std::env::var("HANDY_DEBUG_MIC_READY_DELAY_MS")
                        .unwrap_or_default()
                        .parse::<u64>()
                    {
                        let delay_ms = delay_ms.min(10_000);
                        if delay_ms > 0 {
                            debug!("Delaying microphone-ready cue by {delay_ms}ms for UI preview");
                            std::thread::sleep(Duration::from_millis(delay_ms));
                        }
                    }

                    if !rm_clone.is_recording_readiness_current(generation) {
                        debug!("Microphone became ready for an inactive recording");
                        return;
                    }

                    debug!("Microphone is receiving samples; recording is ready");
                    utils::emit_recording_ready(&app_clone);

                    // The start chime is a readiness cue, so it must follow the
                    // first real input callback rather than Stream::play() or a
                    // fixed delay. The helper returns immediately when feedback
                    // is disabled; mute still follows the same readiness point.
                    if rm_clone.is_recording_readiness_current(generation) {
                        play_feedback_sound_blocking(&app_clone, SoundType::Start);
                    }
                    if rm_clone.is_recording_readiness_current(generation) {
                        rm_clone.apply_mute();
                    }
                });
            }
            Err(e) => {
                debug!("Failed to start recording: {}", e);
                recording_error = Some(e);
            }
        }

        if recording_error.is_none() {
            // Dynamically register the cancel shortcut in a separate task to avoid deadlock
            shortcut::register_cancel_shortcut(app);
        } else {
            // Starting failed (for example due to blocked microphone permissions).
            // Revert UI state so we don't stay stuck in the recording overlay.
            tm.cancel_stream();
            set_tray_state(app, TrayIconState::Idle);
            if let Some(err) = recording_error {
                notices::raise(
                    app,
                    Notice::new(recording_notice_code(&err), NoticeSource::Dictation)
                        .with_detail(format!("{err:#}")),
                );
            }
        }

        debug!(
            "TranscribeAction::start completed in {:?}",
            start_time.elapsed()
        );
    }

    fn stop(&self, app: &AppHandle, binding_id: &str, shortcut_str: &str) {
        // Prevent a slow microphone from emitting a ready event or start chime
        // after the user has already requested stop.
        app.state::<Arc<AudioRecordingManager>>()
            .invalidate_recording_readiness();

        // Unregister the cancel shortcut when transcription stops
        shortcut::unregister_cancel_shortcut(app);

        let stop_time = Instant::now();
        debug!("TranscribeAction::stop called for binding: {}", binding_id);

        let rm = Arc::clone(&app.state::<Arc<AudioRecordingManager>>());
        let tm = Arc::clone(&app.state::<Arc<TranscriptionManager>>());

        set_tray_state(app, TrayIconState::Transcribing);
        // Stop should give immediate visual feedback. Live streaming can keep
        // the larger panel, but it still switches from listening to a working
        // spinner while the stream finalizes. Non-streaming paths use the
        // compact transcribing pill (None no-ops in show_*).
        let style = get_settings(app).overlay_style;
        // Capture this before finalizing the stream so every later working state
        // targets the same overlay that was shown for this transcription.
        let use_streaming_overlay = should_use_streaming_overlay(style, tm.is_streaming());
        if use_streaming_overlay {
            tm.emit_stream_working(StreamWorkKind::Transcribing);
        } else {
            show_transcribing_overlay(app);
        }

        // Unmute before playing audio feedback so the stop sound is audible
        rm.remove_mute();

        // Play audio feedback for recording stop
        play_feedback_sound(app, SoundType::Stop);

        let binding_id = binding_id.to_string();
        let turn = TypingTurn::join(RECORDING_SESSION.load(Ordering::SeqCst));
        let dictation = StoppedDictation {
            take: Take::new(app, rm, self.post_process),
            tm,
            use_streaming_overlay,
            ended_by: ended_by(shortcut_str),
            stop_time,
        };
        tauri::async_runtime::spawn(async move {
            let _guard = FinishGuard(dictation.take.app.clone(), Arc::clone(&dictation.tm));
            dictation.finish(&binding_id, turn).await;
        });

        debug!(
            "TranscribeAction::stop completed in {:?}",
            stop_time.elapsed()
        );
    }

    fn type_so_far(&self, app: &AppHandle, binding_id: &str) {
        let rm = Arc::clone(&app.state::<Arc<AudioRecordingManager>>());
        let take = Take::new(app, rm, self.post_process);
        let tm = app.state::<Arc<TranscriptionManager>>();
        let mut live = None;
        let recorded = take.rm.take_recorded(binding_id, |samples| {
            live = tm.split_live(samples);
        });
        let Some(recorded) = recorded else {
            return;
        };
        debug!(
            "Typing {} samples said before a pause",
            recorded.samples.len()
        );
        let turn = TypingTurn::join(RECORDING_SESSION.load(Ordering::SeqCst));
        tauri::async_runtime::spawn(type_part(take, recorded, live, turn));
    }
}

/// Recorded audio on its way to being typed text.
struct Take {
    app: AppHandle,
    rm: Arc<AudioRecordingManager>,
    post_process: bool,
    cancel_generation: u64,
    recording_settings: RecordingSettings,
}

struct TakeText {
    /// What to type. Empty if nothing was said.
    text: String,
    /// What was said ends in a question or a request.
    is_request: bool,
    /// `text` is the bare transcript because post-processing failed.
    post_process_failed: bool,
}

impl Take {
    /// Create it before the audio is taken, so that no cancel goes unseen.
    fn new(app: &AppHandle, rm: Arc<AudioRecordingManager>, post_process: bool) -> Self {
        Self {
            app: app.clone(),
            cancel_generation: rm.cancel_generation(),
            rm,
            post_process,
            recording_settings: RECORDING_SETTINGS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .unwrap_or_default(),
        }
    }

    /// The state to save with a history entry, before anything has happened.
    fn state(&self) -> DictationState {
        DictationState::new(self.recording_settings, &get_settings(&self.app))
    }

    fn update_state(&self, entry: Option<i64>, change: impl FnOnce(&mut DictationState)) {
        let Some(entry) = entry else {
            return;
        };
        let hm = self.app.state::<Arc<HistoryManager>>();
        if let Err(e) = hm.update_dictation_state(entry, change) {
            error!("Failed to update the state of history entry {entry}: {e}");
        }
    }

    fn cancelled(&self) -> bool {
        self.rm.was_cancelled_since(self.cancel_generation)
    }

    /// Transcribes `samples` with `transcribe` and prepares the text for
    /// typing. Adds a history entry with `state`, also when transcribing fails,
    /// so the user can retry it. `None` once cancelled.
    async fn to_text(
        &self,
        samples: Vec<f32>,
        transcribe: impl FnOnce(Vec<f32>) -> Result<Transcription, anyhow::Error> + Send + 'static,
        mut state: DictationState,
        turn: &mut TypingTurn,
        show_post_processing: impl FnOnce(),
    ) -> Option<Result<TakeText, anyhow::Error>> {
        let hm = Arc::clone(&self.app.state::<Arc<HistoryManager>>());
        let file_name = new_recording_name(hm.recordings_dir());
        let wav_path = hm.recordings_dir().join(&file_name);
        let wav_samples = samples.clone();
        let wav = tauri::async_runtime::spawn_blocking(move || {
            crate::audio_toolkit::save_wav_file(&wav_path, &wav_samples)?;
            crate::audio_toolkit::verify_wav_file(&wav_path, wav_samples.len())
        });

        // Transcribe concurrently with the WAV save: the live decode's result
        // when it has one (all audio was already fed to it), otherwise a batch
        // run of the samples. A cancel is surfaced as an error, so it never
        // starts a batch run.
        let started = Instant::now();
        let result = tauri::async_runtime::spawn_blocking(move || transcribe(samples)).await;
        let wav_saved = match wav.await {
            Ok(Ok(())) => true,
            Ok(Err(e)) => {
                error!("Failed to save WAV file: {e}");
                false
            }
            Err(e) => {
                error!("WAV save task panicked: {e}");
                false
            }
        };
        if self.cancelled() {
            return None;
        }

        let save = |transcription, state, post_processed, prompt| {
            if !wav_saved {
                return;
            }
            let file_name = add_active_app(hm.recordings_dir(), file_name);
            match hm.save_entry(
                file_name,
                transcription,
                state,
                self.post_process,
                post_processed,
                prompt,
            ) {
                Ok(entry) => turn.saved_as(entry.id),
                Err(e) => error!("Failed to save history entry: {e}"),
            }
        };
        let transcription = match result.map_err(anyhow::Error::from).flatten() {
            Ok(transcription) => transcription,
            Err(e) => {
                error!("Transcription failed: {e}");
                save(Transcription::default(), state, None, None);
                return Some(Err(e));
            }
        };
        debug!(
            "Transcription completed in {:?}: '{}'",
            started.elapsed(),
            utils::redact_text(&transcription.text)
        );

        if self.post_process {
            show_post_processing();
        }
        let processed = complete_unless_cancelled(
            process_transcription_output(&self.app, &transcription.text, self.post_process),
            || self.cancelled(),
        )
        .await?;
        if self.cancelled() {
            return None;
        }
        // As spoken: post-processing may rewrite or translate the ending.
        let is_request = ends_in_request(&transcription.text);
        state.is_request = is_request;
        save(
            transcription,
            state,
            processed.post_processed_text,
            processed.post_process_prompt,
        );

        // The user's hook only changes what gets pasted; history above keeps
        // the text as produced.
        let text = complete_unless_cancelled(
            crate::transcription_hook::apply(&self.app, processed.final_text),
            || self.cancelled(),
        )
        .await?;
        Some(Ok(TakeText {
            text,
            is_request,
            post_process_failed: processed.post_process_failed,
        }))
    }
}

/// The notice about a paste that didn't go as set up.
fn paste_notice(
    pasted: &Result<utils::PasteOutcome, String>,
    post_process_failed: bool,
) -> Option<Notice> {
    let notice = |code| Notice::new(code, NoticeSource::Dictation);
    match pasted {
        Ok(utils::PasteOutcome::Pasted) => {
            post_process_failed.then(|| notice(NoticeCode::PostProcessFailed))
        }
        Ok(utils::PasteOutcome::Blocked) => Some(notice(NoticeCode::PasteBlockedElevated)),
        Err(e) => {
            error!("Failed to paste transcription: {e}");
            Some(notice(NoticeCode::PasteFailed))
        }
    }
}

fn transcription_failed_notice(error: &anyhow::Error) -> Notice {
    Notice::new(NoticeCode::TranscriptionFailed, NoticeSource::Dictation)
        .with_detail(error.to_string())
}

/// A dictation whose recording has ended.
struct StoppedDictation {
    take: Take,
    tm: Arc<TranscriptionManager>,
    use_streaming_overlay: bool,
    ended_by: EndedBy,
    stop_time: Instant,
}

impl StoppedDictation {
    async fn finish(self, binding_id: &str, mut turn: TypingTurn) {
        let app = &self.take.app;
        let rm = &self.take.rm;
        let Some(samples) = rm.stop_recording(binding_id, self.take.cancel_generation) else {
            debug!("No samples retrieved from recording stop");
            // Tear down any streaming worker so its channel doesn't leak and
            // block the next start_stream.
            self.tm.cancel_stream();
            self.hide();
            if !self.take.cancelled() {
                self.emit_complete(TranscriptionOutcome::Empty, 0);
            }
            return;
        };
        // Read now: by the time transcribing ends, another take may have
        // replaced it.
        let input_silent = rm.last_input_silent();
        let only_other_voices = rm.last_only_other_voices();
        let sample_count = samples.len();
        debug!(
            "Recording stopped in {:?}, sample count: {sample_count}",
            self.stop_time.elapsed()
        );
        // The microphone is off by now; parts typed at a pause may still be on
        // their way.
        turn.wait().await;

        if self.take.cancelled() {
            debug!("Dictation cancelled after recording stop");
            self.tm.cancel_stream();
            self.hide();
            return;
        }
        if samples.is_empty() {
            debug!("Recording produced no audio samples; skipping persistence");
            self.tm.cancel_stream();
            // Everything was typed at pauses, so the last part tells the end.
            self.mark_ended(turn.last_entry());
            self.submit_request(&mut turn).await;
            let outcome = empty_outcome(input_silent, turn.follows_text());
            self.finish_without_text(outcome, only_other_voices, 0);
            return;
        }

        let state = DictationState {
            ended_by: Some(self.ended_by),
            ..self.take.state()
        };
        let part_before = turn.last_entry();
        let tm = Arc::clone(&self.tm);
        let transcribe = move |samples| tm.transcribe_recording(samples);
        let text = self
            .take
            .to_text(samples, transcribe, state, &mut turn, || {
                if self.use_streaming_overlay {
                    self.tm.emit_stream_working(StreamWorkKind::Polishing);
                } else {
                    show_processing_overlay(app);
                }
            });
        match text.await {
            None => {
                debug!("Dictation cancelled while transcribing");
                self.hide();
            }
            Some(Err(e)) => {
                notices::raise(app, transcription_failed_notice(&e));
                set_tray_state(app, TrayIconState::Idle);
                self.emit_complete(TranscriptionOutcome::Failed, sample_count);
            }
            Some(Ok(result)) if result.text.is_empty() => {
                self.mark_ended(part_before);
                self.submit_request(&mut turn).await;
                let outcome = empty_outcome(input_silent, turn.follows_text());
                self.finish_without_text(outcome, false, sample_count);
            }
            Some(Ok(result)) => self.start_paste(result, turn, sample_count),
        }
    }

    /// Saves what ended the recording with history entry `entry`.
    fn mark_ended(&self, entry: Option<i64>) {
        self.take
            .update_state(entry, |state| state.ended_by = Some(self.ended_by));
    }

    /// Submits the question or request that ended the dictation. It was typed at
    /// a pause, which never submits, and no text came after it whose paste would
    /// have. Not needed if the user already pressed Enter.
    async fn submit_request(&self, turn: &mut TypingTurn) {
        if self.ended_by != EndedBy::Request || turn.enter_pressed() {
            return;
        }
        let app = self.take.app.clone();
        // Sending the key sleeps first.
        let submitted =
            tauri::async_runtime::spawn_blocking(move || utils::submit_typed(&app)).await;
        if let Err(e) = submitted {
            error!("Auto-submit task panicked: {e}");
        }
    }

    /// Takes the dictation off the screen without a word, as after a cancel.
    fn hide(&self) {
        utils::hide_recording_overlay(&self.take.app);
        set_tray_state(&self.take.app, TrayIconState::Idle);
    }

    /// Handy ended it, which the user may not have noticed.
    fn ended_on_its_own(&self) -> bool {
        self.ended_by != EndedBy::User
    }

    fn emit_complete(&self, outcome: TranscriptionOutcome, sample_count: usize) {
        emit_transcription_complete(&self.take.app, outcome, sample_count, self.stop_time);
    }

    /// Ends a dictation that has nothing to type. A microphone that sent only
    /// digital silence (muted, or the wrong default device) gets a notice, so it
    /// doesn't look like the model missed the speech (#1899). So does speech that
    /// was left out because it wasn't the registered voice.
    fn finish_without_text(
        &self,
        outcome: TranscriptionOutcome,
        only_other_voices: bool,
        sample_count: usize,
    ) {
        let app = &self.take.app;
        if only_other_voices {
            warn!("Only voices other than the registered one were heard");
            notices::raise(
                app,
                Notice::new(NoticeCode::OnlyOtherVoices, NoticeSource::Dictation),
            );
        } else if outcome == TranscriptionOutcome::Silent {
            warn!("The microphone sent only digital silence; nothing was transcribed");
            notices::raise(
                app,
                Notice::new(NoticeCode::MicrophoneSilent, NoticeSource::Dictation),
            );
        } else {
            utils::finish_recording_overlay(app, self.ended_on_its_own());
        }
        set_tray_state(app, TrayIconState::Idle);
        self.emit_complete(outcome, sample_count);
    }

    fn start_paste(self, result: TakeText, turn: TypingTurn, sample_count: usize) {
        // Taken before the paste thread exists, and so before the next session
        // can start.
        let session = RECORDING_SESSION.load(Ordering::SeqCst);
        let dictation = Arc::new(self);
        let paster = Arc::clone(&dictation);
        // Off the main thread: paste sleeps between steps, and a paste into
        // Handy's own windows needs the main thread free.
        let started = std::thread::Builder::new()
            .name("paste".into())
            .spawn(move || paster.paste(result, turn, sample_count, session));
        if let Err(e) = started {
            error!("Failed to start the paste thread: {e:?}");
            dictation.hide();
            dictation.emit_complete(TranscriptionOutcome::Failed, sample_count);
        }
    }

    /// `turn` lasts until the end: the next dictation waits for this paste.
    fn paste(&self, result: TakeText, mut turn: TypingTurn, sample_count: usize, session: u64) {
        let app = &self.take.app;
        if self.take.cancelled() {
            debug!("Dictation cancelled before paste");
            self.hide();
            return;
        }

        // A new session may have taken over the UI while this paste ran.
        let owns_ui = || RECORDING_SESSION.load(Ordering::SeqCst) == session;
        let started = Instant::now();
        let pasted = utils::paste(turn.spaced(result.text), app.clone());
        let outcome = if pasted == Ok(utils::PasteOutcome::Pasted) {
            debug!("Text pasted successfully in {:?}", started.elapsed());
            // Leave a newer session's notice alone.
            if owns_ui() {
                notices::clear(app, NoticeSource::Dictation);
            }
            TranscriptionOutcome::Typed
        } else {
            TranscriptionOutcome::Failed
        };
        match (owns_ui(), paste_notice(&pasted, result.post_process_failed)) {
            (true, Some(notice)) => notices::raise(app, notice),
            (true, None) => utils::finish_recording_overlay(app, self.ended_on_its_own()),
            (false, Some(notice)) => notices::raise_without_overlay(app, notice),
            (false, None) => {}
        }
        if owns_ui() {
            set_tray_state(app, TrayIconState::Idle);
        }
        self.emit_complete(outcome, sample_count);
    }
}

/// Transcribes and types one part of a dictation that is still going. The
/// tray and the overlay keep showing the recording.
async fn type_part(
    take: Take,
    mut recorded: TakenAudio,
    live: Option<LivePart>,
    mut turn: TypingTurn,
) {
    let app = &take.app;
    turn.wait().await;
    if take.cancelled() {
        return;
    }

    let samples = std::mem::take(&mut recorded.samples);
    let tm = Arc::clone(&app.state::<Arc<TranscriptionManager>>());
    let transcribe = move |samples| tm.transcribe_part(samples, live);
    let text = take.to_text(samples, transcribe, take.state(), &mut turn, || {});
    let result = match text.await {
        None => return,
        Some(Err(e)) => {
            notices::raise_without_overlay(app, transcription_failed_notice(&e));
            return;
        }
        Some(Ok(result)) if result.text.is_empty() => return,
        Some(Ok(result)) => result,
    };

    let text = turn.spaced(result.text);
    turn.listen_for_enter();
    let paste_app = app.clone();
    let paste_text = text.clone();
    // Paste sleeps between steps.
    let pasted =
        tauri::async_runtime::spawn_blocking(move || utils::paste_part(paste_text, paste_app))
            .await;
    let pasted = match pasted {
        Ok(pasted) => pasted,
        Err(e) => {
            error!("Paste task panicked: {e}");
            return;
        }
    };
    if let Some(mut notice) = paste_notice(&pasted, result.post_process_failed) {
        if let Err(e) = &pasted {
            notice = notice.with_detail(e.clone());
        }
        notices::raise_without_overlay(app, notice);
    }
    if pasted != Ok(utils::PasteOutcome::Pasted) {
        return;
    }

    turn.typed(&text);
    take.update_state(turn.last_entry(), |state| state.typed_at_pause = true);
    // Transcribing took a moment, in which the speaker may have gone on or
    // started another recording.
    if result.is_request
        && !recorded.speech_followed()
        && turn.session() == RECORDING_SESSION.load(Ordering::SeqCst)
        && get_settings(app).end_on_request
    {
        if let Some(coordinator) = app.try_state::<TranscriptionCoordinator>() {
            coordinator.notify_request_typed();
        }
    }
}

// Cancel Action
struct CancelAction;

impl ShortcutAction for CancelAction {
    fn start(&self, app: &AppHandle, _binding_id: &str, _shortcut_str: &str) {
        utils::cancel_current_operation(app);
    }

    fn stop(&self, _app: &AppHandle, _binding_id: &str, _shortcut_str: &str) {
        // Nothing to do on stop for cancel
    }
}

// Test Action
struct TestAction;

impl ShortcutAction for TestAction {
    fn start(&self, app: &AppHandle, binding_id: &str, shortcut_str: &str) {
        log::info!(
            "Shortcut ID '{}': Started - {} (App: {})", // Changed "Pressed" to "Started" for consistency
            binding_id,
            shortcut_str,
            app.package_info().name
        );
    }

    fn stop(&self, app: &AppHandle, binding_id: &str, shortcut_str: &str) {
        log::info!(
            "Shortcut ID '{}': Stopped - {} (App: {})", // Changed "Released" to "Stopped" for consistency
            binding_id,
            shortcut_str,
            app.package_info().name
        );
    }
}

// Static Action Map
pub static ACTION_MAP: Lazy<HashMap<String, Arc<dyn ShortcutAction>>> = Lazy::new(|| {
    let mut map = HashMap::new();
    map.insert(
        "transcribe".to_string(),
        Arc::new(TranscribeAction {
            post_process: false,
        }) as Arc<dyn ShortcutAction>,
    );
    map.insert(
        "transcribe_with_post_process".to_string(),
        Arc::new(TranscribeAction { post_process: true }) as Arc<dyn ShortcutAction>,
    );
    map.insert(
        "cancel".to_string(),
        Arc::new(CancelAction) as Arc<dyn ShortcutAction>,
    );
    map.insert(
        "test".to_string(),
        Arc::new(TestAction) as Arc<dyn ShortcutAction>,
    );
    map
});

#[cfg(test)]
mod tests {
    use super::*;
    use std::future;
    use std::sync::atomic::AtomicBool;
    use std::thread;

    #[test]
    fn completed_operation_returns_its_output() {
        let result = tauri::async_runtime::block_on(complete_unless_cancelled(
            future::ready("done"),
            || false,
        ));

        assert_eq!(result, Some("done"));
    }

    #[test]
    fn pending_operation_stops_after_cancellation() {
        let cancelled = Arc::new(AtomicBool::new(false));
        let cancelled_for_thread = Arc::clone(&cancelled);
        let cancel_thread = thread::spawn(move || {
            thread::sleep(Duration::from_millis(10));
            cancelled_for_thread.store(true, Ordering::Release);
        });

        let result = tauri::async_runtime::block_on(complete_unless_cancelled(
            future::pending::<()>(),
            || cancelled.load(Ordering::Acquire),
        ));

        cancel_thread.join().unwrap();
        assert_eq!(result, None);
    }

    #[test]
    fn live_overlay_uses_streaming_states_only_for_streaming_models() {
        assert!(should_use_streaming_overlay(OverlayStyle::Live, true));
        assert!(!should_use_streaming_overlay(OverlayStyle::Live, false));
        assert!(!should_use_streaming_overlay(OverlayStyle::Minimal, true));
        assert!(!should_use_streaming_overlay(OverlayStyle::None, true));
    }
}
