//! How audio is decoded: the one place the model's traits and the settings
//! choose between streaming, long-form chunking and a single run.

use super::short::SHORT_SAMPLES;
use crate::engine_supervisor::{tinyasr, LoadedInfo};

/// What a model can do that decides how its audio is decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelTraits {
    /// Decodes audio incrementally as it is recorded.
    pub streaming: bool,
    /// Keeps its accuracy on audio longer than its native window in one run
    /// (whisper today).
    pub long_form: bool,
}

impl ModelTraits {
    /// The loaded model's own traits: the authority once a model is loaded.
    pub fn of(info: &LoadedInfo) -> Self {
        Self {
            streaming: info.capabilities.supports_streaming,
            long_form: info.supports_long_form,
        }
    }
}

/// How a recording is decoded while it is still going.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveDecode {
    /// The model decodes the audio as it arrives.
    Stream,
    /// Long audio is cut at pauses and each chunk decoded once its cut is
    /// certain.
    Chunked,
    /// Nothing until the recording stops; then it is decoded in batch.
    None,
}

/// How a whole clip is decoded: a recording without a live result, a
/// re-transcribed history entry, or a file from the CLI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchDecode {
    /// Cut at pauses into chunks of about 30 s, each decoded in turn; a clip
    /// of 40 s or less is one chunk.
    Chunked,
    /// One run.
    Whole,
}

/// Streaming wins: a streaming model handles long audio itself. Otherwise
/// long audio is chunked unless the model keeps its accuracy on it.
pub fn live_decode(model: ModelTraits, long_form_chunking: bool) -> LiveDecode {
    if model.streaming {
        LiveDecode::Stream
    } else if long_form_chunking && !model.long_form {
        LiveDecode::Chunked
    } else {
        LiveDecode::None
    }
}

/// As live, except that a streaming model takes a whole clip in one run, as
/// it did before long-form chunking existed.
pub fn batch_decode(model: ModelTraits, long_form_chunking: bool) -> BatchDecode {
    if long_form_chunking && !model.long_form && !model.streaming {
        BatchDecode::Chunked
    } else {
        BatchDecode::Whole
    }
}

/// Up to this many samples (20 s), TinyASR runs a whole recording faster than
/// its stream decodes what is left at the end: 0.4 s against 0.9 s for a 5 s
/// sentence on 4 cores.
const TINYASR_BATCH_FINISH_SAMPLES: usize = 20 * 16_000;

/// Whether a stream only previews a recording of `samples`, whose text then
/// comes from a batch run once it ends.
pub fn finishes_in_batch(arch: &str, samples: usize) -> bool {
    arch == tinyasr::FAMILY && samples <= TINYASR_BATCH_FINISH_SAMPLES
}

/// Whether a live decode leaves a recording of `samples` to a batch run. Chunks
/// haven't decoded any of a short one yet, and in batch it can run behind an
/// earlier recording.
pub fn leaves_to_batch(mode: LiveDecode, samples: usize) -> bool {
    mode == LiveDecode::Chunked && samples <= SHORT_SAMPLES
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_short_chunked_recording_is_left_to_batch() {
        assert!(leaves_to_batch(LiveDecode::Chunked, 3 * 16_000));
        assert!(!leaves_to_batch(LiveDecode::Chunked, 3 * 16_000 + 1));
        assert!(!leaves_to_batch(LiveDecode::Stream, 16_000));
    }

    #[test]
    fn only_a_short_tinyasr_recording_finishes_in_batch() {
        assert!(finishes_in_batch(tinyasr::FAMILY, 5 * 16_000));
        assert!(!finishes_in_batch(tinyasr::FAMILY, 60 * 16_000));
        assert!(!finishes_in_batch("parakeet", 5 * 16_000));
    }
}
