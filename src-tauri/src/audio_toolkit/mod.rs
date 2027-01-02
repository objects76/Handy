pub mod audio;
pub mod chunking;
pub mod constants;
pub(crate) mod cpu_engine;
pub mod korean_numbers;
pub mod lang_id;
pub mod phrases;
pub mod speaker;
pub mod spelling_match;
pub mod text;
pub mod utils;
pub mod vad;

pub use audio::{
    decode_audio_file, list_output_devices, read_wav_samples, read_wav_tail, save_wav_file,
    verify_wav_file, CaptureSink, CaptureVad, KeptAudio, SilenceAlert, TakenAudio, VadPolicy,
};
pub use korean_numbers::write_korean_numbers;
pub use lang_id::detect_output_language;
pub use spelling_match::{apply_spellings, parse_custom_word};
pub use text::{
    apply_custom_words, normalize_transcription_output, remove_filler_words, OutputLanguageEvidence,
};
pub use utils::get_cpal_host;
pub use vad::{EarshotVad, SileroVad, SpeechScorer, VoiceActivityDetector};
