//! Cuts a recording into phrases at short pauses, for a model that can't
//! stream: each phrase is decoded as it ends, to show what was said so far.
//!
//! Ported from Orca's `stt-vad-pause-segmenter.ts` and
//! `stt-offline-audio-chunker.ts`. Unlike Orca, speech is what the recorder
//! takes for speech (its threshold), so that nothing it kept is dropped here,
//! and quiet audio isn't raised for the detector, so that distant voices stay
//! out.

use anyhow::Result;
use log::warn;

use super::chunking::MakeScorer;
use super::constants;
use super::vad::SpeechScorer;

const RATE: usize = constants::WHISPER_SAMPLE_RATE as usize;

/// A pause this long ends the phrase before it.
pub const PAUSE_MS: u64 = 600;
const PAUSE_SAMPLES: usize = PAUSE_MS as usize * RATE / 1000;
/// Silence kept ahead of speech, so a soft first syllable isn't cut off.
const PREROLL_SAMPLES: usize = 400 * RATE / 1000;
/// A click or a cough alone doesn't end a phrase; it waits for the speech
/// after it.
const MIN_SPEECH_SAMPLES: usize = 250 * RATE / 1000;
/// The most audio decoded in one run: Whisper's window.
pub const MAX_RUN_SAMPLES: usize = 30 * RATE;
/// A phrase without a pause is cut at the quietest point in this much of its
/// end.
const SPLIT_SEARCH_SAMPLES: usize = 5 * RATE;
/// How much audio that point is judged by: longer than the silence inside a
/// word.
const SPLIT_WINDOW_SAMPLES: usize = RATE / 10;

/// Cuts audio into phrases as it arrives and drops the silence between them.
///
/// If the audio can't be scored (the VAD fails to load or to run), everything
/// after that is one phrase, cut only for its length.
pub struct PhraseCutter {
    make_scorer: MakeScorer,
    scorer: Option<Box<dyn SpeechScorer>>,
    /// A frame scored above this is speech.
    threshold: f32,
    failed: bool,
    /// Audio short of a whole frame.
    unscored: Vec<f32>,
    /// The silence just before the next phrase.
    preroll: Vec<f32>,
    phrase: Vec<f32>,
    in_speech: bool,
    /// Speech in the open phrase, in samples.
    spoken: usize,
    /// Silence at the end of the open phrase, in samples.
    silent: usize,
    len: usize,
}

impl PhraseCutter {
    /// `make_scorer` must make a fresh scorer.
    pub fn new(make_scorer: MakeScorer, threshold: f32) -> Self {
        Self {
            make_scorer,
            scorer: None,
            threshold,
            failed: false,
            unscored: Vec::new(),
            preroll: Vec::new(),
            phrase: Vec::new(),
            in_speech: false,
            spoken: 0,
            silent: 0,
            len: 0,
        }
    }

    /// Samples pushed so far.
    pub fn samples(&self) -> usize {
        self.len
    }

    /// Samples up to which everything is in a phrase already returned, or was
    /// dropped as silence.
    pub fn settled(&self) -> usize {
        self.len - self.unscored.len() - self.preroll.len() - self.phrase.len()
    }

    /// Adds audio. Returns the phrases it ended, in order. Without
    /// `at_pauses` a phrase only ends at its longest.
    pub fn push(&mut self, pcm: &[f32], at_pauses: bool) -> Vec<Vec<f32>> {
        self.len += pcm.len();
        self.unscored.extend_from_slice(pcm);
        self.route(at_pauses, false)
    }

    /// Returns what is left of an open phrase. Nothing more is pushed after.
    pub fn finish(&mut self) -> Vec<Vec<f32>> {
        let mut phrases = self.route(false, true);
        self.preroll.clear();
        if !self.phrase.is_empty() {
            phrases.push(std::mem::take(&mut self.phrase));
        }
        phrases
    }

    /// Scores the whole frames that arrived, with `last` also the rest, and
    /// puts each in the open phrase or ahead of the next one.
    fn route(&mut self, at_pauses: bool, last: bool) -> Vec<Vec<f32>> {
        let mut ended = Vec::new();
        let (frame_samples, probs) = match self.score(last) {
            Ok(scored) => scored,
            Err(e) => {
                warn!("Voice activity detection failed; pauses no longer end a phrase: {e:#}");
                self.failed = true;
                (0, Vec::new())
            }
        };
        if self.failed {
            for held in [
                std::mem::take(&mut self.preroll),
                std::mem::take(&mut self.unscored),
            ] {
                self.extend_phrase(&held, &mut ended);
            }
            return ended;
        }

        let audio = std::mem::take(&mut self.unscored);
        let mut rest = audio.as_slice();
        for prob in probs {
            let (frame, after) = rest.split_at(frame_samples.min(rest.len()));
            rest = after;
            let is_speech = prob > self.threshold;
            if !self.in_speech {
                if !is_speech {
                    self.preroll.extend_from_slice(frame);
                    let excess = self.preroll.len().saturating_sub(PREROLL_SAMPLES);
                    self.preroll.drain(..excess);
                    continue;
                }
                self.in_speech = true;
                self.spoken = 0;
                let preroll = std::mem::take(&mut self.preroll);
                self.extend_phrase(&preroll, &mut ended);
            }
            self.extend_phrase(frame, &mut ended);
            if is_speech {
                self.spoken += frame.len();
                self.silent = 0;
            } else {
                self.silent += frame.len();
            }
            if at_pauses && self.silent >= PAUSE_SAMPLES && self.spoken >= MIN_SPEECH_SAMPLES {
                self.in_speech = false;
                ended.push(std::mem::take(&mut self.phrase));
            }
        }
        self.unscored = rest.to_vec();
        ended
    }

    /// The frame size and one probability per frame of `unscored`.
    fn score(&mut self, last: bool) -> Result<(usize, Vec<f32>)> {
        if self.failed || self.unscored.is_empty() {
            return Ok((0, Vec::new()));
        }
        let scorer = match &mut self.scorer {
            Some(scorer) => scorer,
            none => none.insert((self.make_scorer)()?),
        };
        let frame = scorer.frame_samples();
        let whole = self.unscored.len() / frame * frame;
        let mut probs = scorer.score(&self.unscored[..whole])?;
        if last && whole < self.unscored.len() {
            let mut tail = self.unscored[whole..].to_vec();
            tail.resize(frame, 0.0);
            probs.extend(scorer.score(&tail)?);
        }
        Ok((frame, probs))
    }

    fn extend_phrase(&mut self, audio: &[f32], ended: &mut Vec<Vec<f32>>) {
        self.phrase.extend_from_slice(audio);
        while self.phrase.len() >= MAX_RUN_SAMPLES {
            let rest = self
                .phrase
                .split_off(quiet_split(&self.phrase, MAX_RUN_SAMPLES));
            ended.push(std::mem::replace(&mut self.phrase, rest));
        }
    }
}

/// The quietest point in the 5 s of `phrase` before sample `end`.
pub fn quiet_split(phrase: &[f32], end: usize) -> usize {
    let search = end - SPLIT_SEARCH_SAMPLES..end;
    let energy = |at: usize| -> f32 {
        let window = &phrase[at..at + SPLIT_WINDOW_SAMPLES];
        window.iter().map(|sample| sample * sample).sum()
    };
    let quietest = search
        .step_by(SPLIT_WINDOW_SAMPLES / 2)
        .take_while(|at| at + SPLIT_WINDOW_SAMPLES <= end)
        .min_by(|&a, &b| energy(a).total_cmp(&energy(b)));
    quietest.map_or(end, |at| at + SPLIT_WINDOW_SAMPLES / 2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio_toolkit::vad::{VadFrame, VoiceActivityDetector};

    const FRAME: usize = 512;

    /// Scores a frame by its first sample, so the audio is its own script.
    struct Loudness;

    impl VoiceActivityDetector for Loudness {
        fn push_frame<'a>(&'a mut self, frame: &'a [f32]) -> Result<VadFrame<'a>> {
            Ok(VadFrame::Speech(frame))
        }
        fn frame_samples(&self) -> usize {
            FRAME
        }
    }

    impl SpeechScorer for Loudness {
        fn score(&mut self, frames: &[f32]) -> Result<Vec<f32>> {
            Ok(frames.chunks(FRAME).map(|frame| frame[0]).collect())
        }
    }

    fn cutter() -> PhraseCutter {
        PhraseCutter::new(Box::new(|| Ok(Box::new(Loudness))), 0.3)
    }

    fn audio(parts: &[(f32, f64)]) -> Vec<f32> {
        parts
            .iter()
            .flat_map(|&(level, seconds)| {
                let frames = (seconds * RATE as f64 / FRAME as f64).round() as usize;
                vec![level; frames * FRAME]
            })
            .collect()
    }

    /// Pushes `audio` in `piece`-sized pieces; the phrases ended before the
    /// end and the one left over, in tenths of a second.
    fn cut(audio: &[f32], piece: usize, at_pauses: bool) -> (Vec<f64>, Vec<f64>) {
        let seconds = |phrases: &[Vec<f32>]| -> Vec<f64> {
            phrases
                .iter()
                .map(|p| (p.len() as f64 / RATE as f64 * 10.0).round() / 10.0)
                .collect()
        };
        let mut cutter = cutter();
        let live: Vec<Vec<f32>> = audio
            .chunks(piece)
            .flat_map(|pcm| cutter.push(pcm, at_pauses))
            .collect();
        assert_eq!(cutter.samples(), audio.len());
        let rest = cutter.finish();
        assert_eq!(cutter.settled(), audio.len());
        (seconds(&live), seconds(&rest))
    }

    #[test]
    fn a_pause_ends_a_phrase_and_most_of_the_silence_is_dropped() {
        let said = audio(&[(0.0, 3.0), (0.9, 2.0), (0.0, 2.0), (0.9, 1.0), (0.0, 0.3)]);
        for piece in [FRAME, 700, said.len()] {
            // 0.4 s before the speech, and the 0.6 s after it that ends it.
            assert_eq!(cut(&said, piece, true), (vec![3.0], vec![1.7]), "{piece}");
        }
    }

    #[test]
    fn a_breath_or_a_click_ends_nothing() {
        let breath = audio(&[(0.9, 2.0), (0.0, 0.5), (0.9, 1.0)]);
        assert_eq!(cut(&breath, FRAME, true), (vec![], vec![3.5]));
        let click = audio(&[(0.9, 0.1), (0.0, 1.0), (0.9, 1.0), (0.0, 1.0)]);
        assert_eq!(cut(&click, FRAME, true).0, [2.7]);
        assert_eq!(cut(&audio(&[(0.0, 5.0)]), FRAME, true), (vec![], vec![]));
    }

    #[test]
    fn speech_without_a_pause_is_cut_at_its_quietest_point() {
        let said = audio(&[(0.9, 27.0), (0.5, 0.2), (0.9, 9.0)]);
        let (live, rest) = cut(&said, FRAME, true);
        assert!((27.0..=27.2).contains(&live[0]), "{live:?}");
        assert_eq!(live.len(), 1);
        assert!((live[0] + rest[0] - 36.2).abs() < 0.11, "{rest:?}");
        // Pauses are ignored when asked.
        let paused = audio(&[(0.9, 2.0), (0.0, 1.0), (0.9, 2.0)]);
        assert_eq!(cut(&paused, FRAME, false), (vec![], vec![5.0]));
    }

    #[test]
    fn a_detector_that_fails_loses_no_audio() {
        let mut cutter = PhraseCutter::new(Box::new(|| anyhow::bail!("no model")), 0.3);
        let said = audio(&[(0.0, 2.0), (0.9, 33.0)]);
        let mut phrases = cutter.push(&said, true);
        phrases.extend(cutter.finish());
        assert_eq!(phrases.len(), 2);
        assert_eq!(phrases.concat(), said);
    }
}
