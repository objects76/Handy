//! How Whisper, which can't stream, decodes a recording, as in Orca: each
//! phrase as the speaker pauses, only to show it, then the phrases together
//! for the text that gets typed, so that a pause in a sentence doesn't end it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use log::{info, warn};
use transcribe_cpp::{RunOptions, TimestampKind, Transcript};

use super::chunked::ChunkSetup;
use super::short::SHORT_SAMPLES;
use super::{
    echoes_vocabulary, emit_stream_text, join_chunks, PreviewScript, RunSetup, TranscriptionManager,
};
use crate::audio_toolkit::phrases::{quiet_split, PhraseCutter, MAX_RUN_SAMPLES};
use crate::engine_supervisor::{CancelMark, EngineError};
use crate::managers::audio::{create_detector, speech_threshold};
use crate::settings::AppSettings;

/// Phrases are decoded together once this much was said since the last time,
/// so that little is left to decode at the end.
const COMMIT_AFTER_SAMPLES: usize = 20 * 16_000;
/// Whisper takes as long for a word as for 30 s. Where that is longer than
/// the speech it covers, phrases pile up behind the speaker, so after this
/// many in a row pauses no longer end one.
const MAX_SLOW_PREVIEWS: u32 = 2;
/// A clip is cut in pieces of this size, as if it were being recorded.
const CLIP_PIECE_SAMPLES: usize = 16_000;
/// Where a run that became too long with a short rest is cut in two, at the
/// latest: the second keeps enough speech for the model to go on.
const REJOIN_SPLIT_SAMPLES: usize = 25 * 16_000;

/// A phrase waiting to be decoded with the ones around it.
struct Phrase {
    audio: Vec<f32>,
    /// What the model heard in it alone.
    heard: Option<Transcript>,
}

pub(super) struct PhraseDecode<'a> {
    tm: &'a TranscriptionManager,
    /// Every run stops with one cancel.
    mark: CancelMark,
    setup: ChunkSetup,
    settings: AppSettings,
    model_id: String,
    cutter: PhraseCutter,
    /// Set once the recording is over and what it shows no longer matters.
    /// `None` shows nothing at all.
    preview_until: Option<Arc<AtomicBool>>,
    /// The phrases since the last commit.
    span: Vec<Phrase>,
    transcripts: Vec<Transcript>,
    /// The audio of the last of `transcripts`.
    last_run: Vec<f32>,
    /// Samples that `transcripts` covers, silence included.
    committed: usize,
    /// Samples the last preview reached.
    previewed: usize,
    slow_previews: u32,
    /// The first run that failed or was cancelled; nothing more is decoded
    /// after it.
    failure: Option<EngineError>,
}

impl<'a> PhraseDecode<'a> {
    pub(super) fn new(
        tm: &'a TranscriptionManager,
        mark: CancelMark,
        setup: ChunkSetup,
        settings: AppSettings,
        model_id: &str,
        preview_until: Option<Arc<AtomicBool>>,
    ) -> Self {
        let app_handle = tm.app_handle.clone();
        let backend = settings.vad_backend;
        Self {
            tm,
            mark,
            setup,
            settings,
            model_id: model_id.to_string(),
            cutter: PhraseCutter::new(
                Box::new(move || create_detector(backend, &app_handle)),
                speech_threshold(backend),
            ),
            preview_until,
            span: Vec::new(),
            transcripts: Vec::new(),
            last_run: Vec::new(),
            committed: 0,
            previewed: 0,
            slow_previews: 0,
            failure: None,
        }
    }

    /// A whole clip's transcripts, in order, and the setup they ran with.
    pub(super) fn decode_clip(
        tm: &'a TranscriptionManager,
        mark: CancelMark,
        setup: RunSetup,
        settings: AppSettings,
        audio: &[f32],
        model_id: &str,
    ) -> Result<(Vec<Transcript>, RunSetup), EngineError> {
        let setup = ChunkSetup::Ready(Box::new(setup));
        let mut decode = Self::new(tm, mark, setup, settings, model_id, None);
        for piece in audio.chunks(CLIP_PIECE_SAMPLES) {
            decode.push(piece);
        }
        decode.finish()
    }

    /// Samples pushed so far.
    pub(super) fn samples(&self) -> usize {
        self.cutter.samples()
    }

    /// Runs whose text is final so far.
    pub(super) fn decoded(&self) -> usize {
        self.transcripts.len()
    }

    /// Whether a failure already ended the decode; [`finish`](Self::finish)
    /// reports it.
    pub(super) fn failed(&self) -> bool {
        self.failure.is_some()
    }

    /// Adds audio, decoding the phrases it ended.
    pub(super) fn push(&mut self, pcm: &[f32]) {
        if self.failed() {
            return;
        }
        let at_pauses = self.slow_previews < MAX_SLOW_PREVIEWS;
        let phrases = self.cutter.push(pcm, at_pauses);
        self.add(phrases, true);
        let settled = self.cutter.settled();
        if self.span.is_empty() {
            // Nothing but silence since.
            self.committed = settled;
        } else if self.samples() - self.committed >= COMMIT_AFTER_SAMPLES {
            self.commit(settled);
        }
    }

    /// Decodes what is left. Every transcript in order and the setup they ran
    /// with, or the run that failed or was cancelled.
    pub(super) fn finish(mut self) -> Result<(Vec<Transcript>, RunSetup), EngineError> {
        if !self.failed() {
            let rest = self.cutter.finish();
            self.add(rest, false);
            self.commit(self.samples());
        }
        if let Some(failure) = self.failure {
            return Err(failure);
        }
        // Nothing said still needs a setup to finish with.
        let setup = self.setup.into_ready(self.tm);
        Ok((self.transcripts, setup))
    }

    fn add(&mut self, phrases: Vec<Vec<f32>>, preview: bool) {
        let mut waiting: usize = phrases.iter().map(Vec::len).sum();
        for audio in phrases {
            let span: usize = self.span.iter().map(|phrase| phrase.audio.len()).sum();
            if span + audio.len() > MAX_RUN_SAMPLES {
                self.commit(self.cutter.settled() - waiting);
            }
            if self.failed() {
                return;
            }
            waiting -= audio.len();
            let shown = self
                .preview_until
                .as_ref()
                .is_some_and(|over| !over.load(Ordering::Acquire));
            let heard = if preview && shown {
                self.preview(&audio, self.cutter.settled() - waiting)
            } else {
                None
            };
            let previewed = heard.is_some();
            self.span.push(Phrase { audio, heard });
            if previewed {
                self.show();
            }
        }
    }

    /// Decodes a phrase on its own, ending at sample `reached`.
    fn preview(&mut self, audio: &[f32], reached: usize) -> Option<Transcript> {
        let run_options = self
            .setup
            .with(self.tm, audio, |setup| phrase_options(&setup.run_options));
        let started = Instant::now();
        let heard = match self.run(audio.to_vec(), &run_options) {
            Ok(transcript) => Some(transcript),
            Err(EngineError::Cancelled) => {
                self.failure = Some(EngineError::Cancelled);
                return None;
            }
            // The run that counts is still to come.
            Err(e) => {
                warn!("Couldn't preview a phrase: {e}");
                None
            }
        };
        let took = started.elapsed();
        let covered = Duration::from_secs_f64((reached - self.previewed) as f64 / 16_000.0);
        self.previewed = reached;
        self.slow_previews = if took > covered {
            self.slow_previews + 1
        } else {
            0
        };
        info!(
            "Previewed a phrase of {:.1}s in {:.2}s",
            audio.len() as f64 / 16_000.0,
            took.as_secs_f64()
        );
        if self.slow_previews == MAX_SLOW_PREVIEWS {
            warn!("Previews take longer than the speech; pauses no longer end a phrase");
        }
        heard
    }

    /// Decodes the waiting phrases together. Their text is final and covers
    /// the recording up to sample `reached`.
    fn commit(&mut self, reached: usize) {
        if self.failed() || self.span.is_empty() {
            return;
        }
        self.committed = reached;
        let mut span = std::mem::take(&mut self.span);
        let heard = match &mut span[..] {
            [only] => only.heard.take(),
            _ => None,
        };
        let phrases = span.len();
        let audio: Vec<f32> = span.into_iter().flat_map(|phrase| phrase.audio).collect();
        if audio.len() <= SHORT_SAMPLES && !self.transcripts.is_empty() {
            // Nothing is typed before the decode ends, so the text of the run
            // before can still change.
            self.transcripts.pop();
            let previous = std::mem::take(&mut self.last_run);
            info!("Decoding a short rest again with the speech before it");
            for run in rejoin(previous, &audio) {
                self.commit_run(run, None, phrases);
            }
        } else {
            self.commit_run(audio, heard, phrases);
        }
        if self.failed() {
            return;
        }
        if self.preview_until.is_some() {
            self.show();
        }
    }

    /// Adds the transcript of `audio`, which is `heard` if it was already
    /// decoded just like this.
    fn commit_run(&mut self, audio: Vec<f32>, heard: Option<Transcript>, phrases: usize) {
        if self.failed() {
            return;
        }
        let run_options = phrase_options(&self.setup.resolve(self.tm, &audio).run_options);
        self.last_run = audio.clone();
        if let Some(transcript) = heard {
            self.transcripts.push(transcript);
            return;
        }
        let seconds = audio.len() as f64 / 16_000.0;
        let started = Instant::now();
        match self.run(audio, &run_options) {
            Ok(transcript) => {
                self.transcripts.push(transcript);
                info!(
                    "Decoded {phrases} phrases together ({seconds:.1}s of audio) in {:.2}s",
                    started.elapsed().as_secs_f64()
                );
            }
            Err(e) => {
                info!("Phrase decoding stopped: {e}");
                self.failure = Some(e);
            }
        }
    }

    fn run(&self, audio: Vec<f32>, run_options: &RunOptions) -> Result<Transcript, EngineError> {
        let mut transcript = self
            .tm
            .run_batch(self.mark, audio, run_options, &self.model_id)?;
        let prompted = run_options.prompt.as_deref().unwrap_or_default();
        let terms: Vec<String> = prompted.split(", ").map(str::to_string).collect();
        if echoes_vocabulary(&transcript.text, &terms) {
            info!("The model returned the custom words, not speech; dropping them");
            transcript.text.clear();
        }
        Ok(transcript)
    }

    /// Shows what was heard so far in the overlay.
    fn show(&self) {
        let (committed, _) = join_chunks(self.transcripts.clone());
        let heard: Vec<Transcript> = self
            .span
            .iter()
            .filter_map(|phrase| phrase.heard.clone())
            .collect();
        let (tentative, language) = join_chunks(heard);
        let output_language = self.setup.with(self.tm, &[], |setup| {
            setup.output_language(&self.settings, language)
        });
        let script = PreviewScript::new(self.settings.chinese_script, &output_language);
        let (committed, tentative) = script.convert(&committed, &tentative);
        emit_stream_text(&self.tm.app_handle, &committed, &tentative);
    }
}

/// The runs that decode `rest`, too short to be recognized alone, with the run
/// before it: one, or two where that is more than a run can hold.
fn rejoin(mut previous: Vec<f32>, rest: &[f32]) -> Vec<Vec<f32>> {
    previous.extend_from_slice(rest);
    if previous.len() <= MAX_RUN_SAMPLES {
        return vec![previous];
    }
    let second = previous.split_off(quiet_split(&previous, REJOIN_SPLIT_SAMPLES));
    vec![previous, second]
}

/// `options` with the custom words as a plain text before the audio, as Orca
/// passes them: as `vocabulary`, it found, they cost the period at the end of
/// a sentence. Whisper keeps the end of a long prompt, so the first words go
/// last.
///
/// Unlike Orca, with timestamps, though nothing reads them: without them
/// Whisper can leave out the start of audio that begins in the middle of a
/// sentence, as a phrase without a pause does after it is cut.
fn phrase_options(options: &RunOptions) -> RunOptions {
    let words: Vec<&str> = options
        .vocabulary
        .iter()
        .rev()
        .map(String::as_str)
        .collect();
    RunOptions {
        timestamps: TimestampKind::Segment,
        vocabulary: Vec::new(),
        prompt: (!words.is_empty()).then(|| format!("{}.", words.join(", "))),
        ..options.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_rest_runs_with_the_speech_before_it() {
        let second = 16_000;
        let rest = vec![0.5; 2 * second];
        let runs = rejoin(vec![1.0; 20 * second], &rest);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].len(), 22 * second);

        // Too long for one run: cut at the pause, with no audio lost.
        let mut previous = vec![1.0; 29 * second];
        previous[22 * second..23 * second].fill(0.0);
        let whole = [previous.clone(), rest.clone()].concat();
        let runs = rejoin(previous, &rest);
        assert_eq!(runs.len(), 2);
        assert!((22 * second..23 * second).contains(&runs[0].len()));
        assert!(runs.iter().all(|run| run.len() <= MAX_RUN_SAMPLES));
        assert_eq!(runs.concat(), whole);
    }

    #[test]
    fn custom_words_become_a_prompt_that_ends_with_the_first() {
        let options = phrase_options(&RunOptions {
            vocabulary: vec!["Handy".into(), "Orca".into()],
            language: Some("ko".into()),
            ..Default::default()
        });
        assert_eq!(options.prompt.as_deref(), Some("Orca, Handy."));
        assert!(options.vocabulary.is_empty());
        assert_eq!(options.language.as_deref(), Some("ko"));
        assert_eq!(phrase_options(&RunOptions::default()).prompt, None);
    }
}
