//! Telegram's TinyASR models, the one kind transcribe.cpp can't load. Runs in
//! the worker like every other model, always on the CPU.
//!
//! The crate is vendored (`vendor/tinyasr`): its repository also carries over
//! a gigabyte of model files, and the crates.io release is older than the
//! model files we download. It is GPL-3.0-or-later; see the README's License.

use super::protocol::LoadedInfo;
use flate2::read::MultiGzDecoder;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use tinyasr::{Files, Models, Transcription, Word, DEFAULT_BEAM};
use transcribe_cpp::{Capabilities, RunOptions, TimestampKind, Transcript};

/// `family` in the catalog and `arch` once loaded.
pub const FAMILY: &str = "tinyasr";

/// Silero VAD (MIT), which the engine needs to find the speech. It comes from
/// the models' own repository, so it matches the version they were built with.
const VAD_GZ: &[u8] = include_bytes!("../../vendor/tinyasr/silero_vad.onnx.gz");

/// A model is ~42 MB unpacked; a file that claims far more is broken.
const MAX_UNPACKED_BYTES: u64 = 512 * 1024 * 1024;

/// More threads than this don't help a model this small.
const MAX_THREADS: usize = 4;

/// Whether `path` is a TinyASR model file rather than one for transcribe.cpp.
pub fn is_model_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.ends_with(".tzf.gz"))
}

pub struct TinyAsr {
    models: Models,
}

impl TinyAsr {
    pub fn load(path: &Path) -> Result<(Self, LoadedInfo), String> {
        let failed = |e: &dyn std::fmt::Display| format!("Failed to load model: {e}");
        let file = File::open(path).map_err(|e| failed(&e))?;
        let asr = unpack(file).map_err(|e| failed(&e))?;
        let vad = unpack(VAD_GZ).map_err(|e| failed(&e))?;
        let mut models = Models::load(Files {
            asr: &asr,
            vad: &vad,
        })
        .map_err(|e| failed(&e))?;
        let threads = std::thread::available_parallelism().map_or(1, usize::from);
        models.set_threads(threads.min(MAX_THREADS));

        let languages: Vec<String> = models.langs().into_iter().map(String::from).collect();
        let info = LoadedInfo {
            arch: FAMILY.to_string(),
            variant: languages.join("-"),
            backend: "cpu".to_string(),
            device: "CPU".to_string(),
            device_uuid: None,
            on_gpu: false,
            capabilities: Capabilities {
                native_sample_rate: 16_000,
                languages,
                translate_target_languages: Vec::new(),
                max_timestamp_kind: TimestampKind::None,
                supports_language_detect: false,
                supports_translate: false,
                supports_streaming: false,
                supports_spec_decode: false,
                max_audio_ms: 0,
            },
            supports_initial_prompt: false,
            // It could take long audio whole, but chunking it like Cohere's
            // keeps the text coming at pauses while the user still speaks.
            supports_long_form: false,
            supports_vocabulary: false,
        };
        Ok((Self { models }, info))
    }

    pub fn run(&self, pcm: &[f32], options: &RunOptions) -> Result<Transcript, String> {
        // The engine takes exactly one language, so without a usable one the
        // model's first stands in.
        let languages = self.models.langs();
        let language = options
            .language
            .as_deref()
            .filter(|wanted| languages.contains(wanted))
            .or_else(|| languages.first().copied())
            .ok_or("the model names no language")?;
        let mut transcription = Transcription::new(&self.models, language, DEFAULT_BEAM)?;
        transcription.push(pcm);
        transcription.finish();
        let text = join_words(transcription.flatten());
        Ok(Transcript {
            raw_text: text.clone(),
            text,
            ..Default::default()
        })
    }
}

fn unpack(gz: impl Read) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    MultiGzDecoder::new(gz)
        .take(MAX_UNPACKED_BYTES)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Words marked `join` continue the one before: Korean comes in syllables.
fn join_words(words: impl Iterator<Item = Word>) -> String {
    let mut text = String::new();
    for word in words {
        if !word.join && !text.is_empty() {
            text.push(' ');
        }
        text.push_str(&word.text);
    }
    text.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_syllables_into_words() {
        let word = |text: &str, join| Word {
            text: text.to_string(),
            start: 0.0,
            end: 0.0,
            join,
        };
        let words = [
            word("오", false),
            word("늘", true),
            word("저녁에", false),
            word(".", true),
        ];
        assert_eq!(join_words(words.into_iter()), "오늘 저녁에.");
        assert_eq!(join_words(std::iter::empty()), "");
    }

    #[test]
    fn a_broken_model_file_is_an_error() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("ko.tzf.gz");
        assert!(TinyAsr::load(&path).is_err(), "missing file");
        std::fs::write(&path, b"not gzip").unwrap();
        assert!(TinyAsr::load(&path).is_err(), "not a gzip file");
        // Unpacks fine, but it's the VAD, not a recognizer.
        std::fs::write(&path, VAD_GZ).unwrap();
        assert!(TinyAsr::load(&path).is_err(), "not a model");
    }
}
