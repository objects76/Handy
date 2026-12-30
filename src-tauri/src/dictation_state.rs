//! What a dictation ran with and how it ended, kept with its history entry.

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::settings::{AppSettings, AutoSubmitKey};

/// What ended a recording.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum EndedBy {
    /// The shortcut, or a command such as `--toggle-transcription`.
    User,
    /// Its last words were a question or a request.
    Request,
    /// Nobody spoke for a while.
    Silence,
}

/// Stored as JSON in one column, so that `history.db` stays readable with other
/// tools and a new field needs no migration. Transcribing the entry again
/// leaves it alone.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, Type)]
#[serde(default)]
pub struct DictationState {
    /// Typed at a pause, while the recording went on.
    pub typed_at_pause: bool,
    /// The words end in a question or a request, whether or not that ended the
    /// recording.
    pub is_request: bool,
    /// Set on the last entry of a recording. If that one came out empty, also
    /// on the one before it, whose words ended the recording.
    pub ended_by: Option<EndedBy>,

    // The settings it ran with.
    pub model: String,
    pub type_on_pause_ms: u64,
    pub end_on_request: bool,
    pub own_voice_only: bool,
    pub vad_enabled: bool,
    /// The key pressed after the text; `None` when that was off.
    pub auto_submit: Option<AutoSubmitKey>,
    pub korean_numbers_as_digits: bool,
    pub filler_word_removal_enabled: bool,
    pub translate_to_english: bool,
}

/// The settings a recording reads once, when it starts. Changing them later
/// doesn't affect it.
#[derive(Clone, Copy, Default)]
pub struct RecordingSettings {
    pub type_on_pause_ms: u64,
    pub own_voice_only: bool,
    pub vad_enabled: bool,
}

impl RecordingSettings {
    pub fn new(settings: &AppSettings) -> Self {
        Self {
            type_on_pause_ms: settings.type_on_pause_ms,
            own_voice_only: settings.own_voice_only,
            vad_enabled: settings.vad_enabled,
        }
    }
}

impl DictationState {
    pub fn new(recording: RecordingSettings, settings: &AppSettings) -> Self {
        Self {
            typed_at_pause: false,
            is_request: false,
            ended_by: None,
            model: settings.selected_model.clone(),
            type_on_pause_ms: recording.type_on_pause_ms,
            end_on_request: settings.end_on_request,
            own_voice_only: recording.own_voice_only,
            vad_enabled: recording.vad_enabled,
            auto_submit: settings.auto_submit.then_some(settings.auto_submit_key),
            korean_numbers_as_digits: settings.korean_numbers_as_digits,
            filler_word_removal_enabled: settings.filler_word_removal_enabled,
            translate_to_english: settings.translate_to_english,
        }
    }
}
