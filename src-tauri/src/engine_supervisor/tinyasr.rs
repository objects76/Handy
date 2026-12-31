//! Telegram's TinyASR models, the one kind transcribe.cpp can't load. Runs in
//! the worker like every other model, always on the CPU.
//!
//! The crate is vendored (`vendor/tinyasr`): its repository also carries over
//! a gigabyte of model files, and the crates.io release is older than the
//! model files we download. It is GPL-3.0-or-later; see the README's License.

use super::protocol::{BatchRun, LoadedInfo};
use flate2::read::MultiGzDecoder;
use log::info;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use tinyasr::{Event, Files, Models, Options, Session, Transcription, Word, DEFAULT_BEAM};
use transcribe_cpp::{
    Capabilities, RunOptions, StreamText, StreamUpdate, TimestampKind, Transcript,
};

/// `family` in the catalog and `arch` once loaded.
pub const FAMILY: &str = "tinyasr";

/// Silero VAD (MIT), which the engine needs to find the speech. It comes from
/// the models' own repository, so it matches the version they were built with.
const VAD_GZ: &[u8] = include_bytes!("../../vendor/tinyasr/silero_vad.onnx.gz");

/// A model is ~42 MB unpacked; a file that claims far more is broken.
const MAX_UNPACKED_BYTES: u64 = 512 * 1024 * 1024;

/// More threads than this don't help a model this small.
const MAX_THREADS: usize = 4;

/// How much likelier than trained a retry makes words over silence. Enough to
/// bring back speech that was lost to a voice behind it; at twice this, plain
/// background noise turns into words too often.
const RETRY_BLANK_PENALTY: f32 = 0.5;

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
                supports_streaming: true,
                supports_spec_decode: false,
                max_audio_ms: 0,
            },
            supports_initial_prompt: false,
            supports_long_form: false,
            supports_vocabulary: false,
        };
        Ok((Self { models }, info))
    }

    /// The language to run in. The engine takes exactly one, so without a
    /// usable one the model's first stands in.
    fn language(&self, options: &RunOptions) -> Result<&str, String> {
        let languages = self.models.langs();
        let wanted = options.language.as_deref();
        let chosen = languages.iter().find(|&&language| Some(language) == wanted);
        let chosen = chosen.or(languages.first()).copied();
        chosen.ok_or_else(|| "the model names no language".to_string())
    }

    pub fn run(&self, pcm: &[f32], run: &BatchRun) -> Result<Transcript, String> {
        let language = self.language(&run.options)?;
        let mut text = self.decode(pcm, language, 0.0)?;
        if text.is_empty() && run.retry_empty {
            text = self.decode(pcm, language, RETRY_BLANK_PENALTY)?;
            info!(
                "TinyASR wrote nothing; decoding again gave {} characters",
                text.chars().count()
            );
        }
        Ok(Transcript {
            raw_text: text.clone(),
            text,
            ..Default::default()
        })
    }

    fn decode(&self, pcm: &[f32], language: &str, blank_penalty: f32) -> Result<String, String> {
        let mut transcription = Transcription::new(&self.models, language, DEFAULT_BEAM)?;
        transcription.set_blank_penalty(blank_penalty);
        transcription.push(pcm);
        transcription.finish();
        let mut text = String::new();
        append_words(&mut text, transcription.flatten());
        Ok(text)
    }

    /// Begins recognizing audio as it arrives.
    pub fn stream(&self, options: &RunOptions) -> Result<TinyStream<'_>, String> {
        let session = Session::new(&self.models, self.language(options)?, Options::default())?;
        Ok(TinyStream {
            session,
            text: LiveText::default(),
            samples: 0,
        })
    }
}

/// Audio being recognized as it arrives.
pub struct TinyStream<'m> {
    session: Session<'m>,
    text: LiveText,
    samples: usize,
}

impl TinyStream<'_> {
    pub fn feed(&mut self, pcm: &[f32]) -> StreamUpdate {
        self.samples += pcm.len();
        let events = self.session.push(pcm);
        self.apply(events)
    }

    /// Makes every word final.
    pub fn finalize(&mut self) -> StreamUpdate {
        let events = self.session.finish();
        StreamUpdate {
            is_final: true,
            ..self.apply(events)
        }
    }

    pub fn text(&self) -> StreamText {
        self.text.snapshot()
    }

    fn apply(&mut self, events: Vec<Event>) -> StreamUpdate {
        let before = self.text.clone();
        events.into_iter().for_each(|event| self.text.apply(event));
        let committed_changed = self.text.committed != before.committed;
        let tentative_changed = self.text.tentative != before.tentative;
        let changed = committed_changed || tentative_changed;
        self.text.revision += i32::from(changed);
        // The session decodes all it is given before it returns.
        let received_ms = (self.samples / 16) as i64;
        StreamUpdate {
            result_changed: changed,
            is_final: false,
            revision: self.text.revision,
            input_received_ms: received_ms,
            audio_committed_ms: received_ms,
            buffered_ms: 0,
            committed_changed,
            tentative_changed,
        }
    }
}

/// The words a session has reported so far.
#[derive(Clone, Default)]
struct LiveText {
    committed: String,
    /// Follows `committed` as is, so it begins with any space between them.
    tentative: String,
    revision: i32,
}

impl LiveText {
    fn apply(&mut self, event: Event) {
        match event {
            Event::Commit(words) => {
                append_words(&mut self.committed, words);
                // The session reports what is still open after every commit
                // that leaves something open.
                self.tentative.clear();
            }
            Event::Replace(words) => {
                self.committed.clear();
                append_words(&mut self.committed, words);
            }
            Event::Partial { open, tail } => {
                let mut all = self.committed.clone();
                append_words(&mut all, open.into_iter().chain(tail));
                self.tentative = all.split_off(self.committed.len());
            }
            Event::Eou { .. } => {}
        }
    }

    fn snapshot(&self) -> StreamText {
        StreamText {
            full: format!("{}{}", self.committed, self.tentative),
            committed: self.committed.clone(),
            tentative: self.tentative.clone(),
        }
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
fn append_words(text: &mut String, words: impl IntoIterator<Item = Word>) {
    for word in words {
        if !word.join && !text.is_empty() {
            text.push(' ');
        }
        text.push_str(&word.text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, join: bool) -> Word {
        Word {
            text: text.to_string(),
            start: 0.0,
            end: 0.0,
            join,
        }
    }

    #[test]
    fn joins_syllables_into_words() {
        let mut text = String::new();
        append_words(&mut text, []);
        assert_eq!(text, "");
        append_words(&mut text, [word("오", false), word("늘", true)]);
        append_words(&mut text, [word("저녁에", false), word(".", true)]);
        assert_eq!(text, "오늘 저녁에.");
    }

    #[test]
    fn live_text_keeps_final_words_and_rewrites_the_rest() {
        let mut text = LiveText::default();
        let mut after = |event| {
            text.apply(event);
            let shown = text.snapshot();
            assert_eq!(shown.full, shown.display());
            (shown.committed, shown.tentative)
        };
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());

        let partial = |open, tail| Event::Partial { open, tail };
        assert_eq!(
            after(partial(vec![word("음성인", false)], vec![word("식", true)])),
            pair("", "음성인식")
        );
        assert_eq!(
            after(partial(
                vec![word("음성", false), word("인식", false)],
                vec![]
            )),
            pair("", "음성 인식")
        );
        assert_eq!(
            after(Event::Commit(vec![
                word("음성", false),
                word("인식기.", false)
            ])),
            pair("음성 인식기.", "")
        );
        assert_eq!(
            after(partial(vec![], vec![word("다음", false)])),
            pair("음성 인식기.", " 다음")
        );
        assert_eq!(
            after(Event::Commit(vec![word("다음.", false)])),
            pair("음성 인식기. 다음.", "")
        );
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
