//! Keeps only the registered speaker's voice out of what another detector
//! calls speech.
//!
//! A voice takes about two seconds of speech to recognize, so speech is held
//! back until it's decided and comes out late but in order. People take turns
//! without pausing, so a stretch of speech isn't judged as a whole: windows of
//! two seconds are scored every half second, and each half second goes by the
//! average of the windows over it.

use std::collections::VecDeque;

use anyhow::Result;

use super::{frames_for_duration_ms, VadFrame, VadTailReport, VoiceActivityDetector};

/// Scores how alike speech is to the registered voice.
pub trait VoiceScorer: Send + Sync {
    /// Samples a full window has. Shorter speech can be scored too, less
    /// reliably.
    fn window_samples(&self) -> usize;
    fn score(&mut self, speech: &[f32]) -> Result<f32>;
}

/// Windows over one block.
const BLOCKS_PER_WINDOW: usize = 4;
/// A quiet stretch this long ends a turn, which is then decided at once.
const TURN_GAP_MS: u64 = 300;
/// Audio before a turn that goes with it: VAD notices a word a little late.
const LEAD_MS: u64 = 200;

/// Speech since the last quiet stretch, not all of it decided yet.
struct Turn {
    /// Everything from the first undecided sample on.
    samples: Vec<f32>,
    /// Where in `samples` the voice begins; before it is lead-in, which isn't
    /// scored and goes with the first block. 0 once that is decided.
    voice_from: usize,
    /// How much of `samples` was let go by as silence before the turn began.
    lead: usize,
    /// Scores of the windows over the next undecided block and later, in
    /// order. The first ones began before that block.
    scores: VecDeque<f32>,
    /// Audio already decided that the next windows still cover.
    context: Vec<f32>,
    /// The end of the last voiced frame in `samples`.
    voice_to: usize,
}

pub struct OwnVoiceVad {
    inner: Box<dyn VoiceActivityDetector>,
    scorer: Box<dyn VoiceScorer>,
    threshold: f32,
    turn: Option<Turn>,
    /// Whether the last decided block was the registered voice. The silence
    /// after it goes the same way.
    keeping: bool,
    /// The last frames that were left out, in case a turn follows.
    lead: VecDeque<Vec<f32>>,
    gap_frames: usize,
    lead_frames: usize,
    /// See [`VoiceActivityDetector::silent_frames`]: counts since the
    /// registered voice, and stands still while a voice is undecided.
    silent_frames: Option<usize>,
    /// The registered voice was found in the frame just pushed.
    heard: bool,
    /// Quiet frames at the end of the last turn, to count from the next frame:
    /// the frame that decides on the registered voice reports none.
    uncounted: usize,
    rejected: bool,
    out: Vec<f32>,
}

impl OwnVoiceVad {
    pub fn new(
        inner: Box<dyn VoiceActivityDetector>,
        scorer: Box<dyn VoiceScorer>,
        threshold: f32,
    ) -> Self {
        let frame_samples = inner.frame_samples();
        Self {
            inner,
            scorer,
            threshold,
            turn: None,
            keeping: false,
            lead: VecDeque::new(),
            gap_frames: frames_for_duration_ms(TURN_GAP_MS, frame_samples),
            lead_frames: frames_for_duration_ms(LEAD_MS, frame_samples),
            silent_frames: None,
            heard: false,
            uncounted: 0,
            rejected: false,
            out: Vec::new(),
        }
    }

    fn block_samples(&self) -> usize {
        self.scorer.window_samples() / BLOCKS_PER_WINDOW
    }

    /// A score, or one that keeps the speech if the model fails: losing what
    /// was said is worse than typing too much.
    fn score(scorer: &mut dyn VoiceScorer, speech: &[f32]) -> f32 {
        scorer.score(speech).unwrap_or_else(|e| {
            log::error!("Keeping speech whose voice couldn't be checked: {e:#}");
            f32::MAX
        })
    }

    /// Keeps or drops the first `end` samples of a turn by the average of its
    /// scores.
    fn decide(&mut self, turn: &mut Turn, end: usize) -> Vec<f32> {
        let samples: Vec<f32> = turn.samples.drain(..end).collect();
        let scores = &turn.scores;
        let average = scores.iter().sum::<f32>() / scores.len() as f32;
        self.keeping = average >= self.threshold;
        if self.keeping {
            self.out.extend_from_slice(&samples);
            self.silent_frames = Some(0);
            self.heard = true;
        } else {
            self.rejected = true;
            // The lead-in was counted when it came in.
            let frames = (end - turn.lead) / self.inner.frame_samples();
            self.silent_frames = self.silent_frames.map(|n| n + frames);
        }
        turn.lead = 0;
        turn.voice_to = turn.voice_to.saturating_sub(end);
        samples
    }

    /// Scores the windows that are complete and decides the blocks no later
    /// window covers.
    fn advance(&mut self, turn: &mut Turn) {
        let block = self.block_samples();
        let window = self.scorer.window_samples();
        // The next window starts at the first undecided block.
        while turn.voice_to >= turn.voice_from + window {
            let speech = &turn.samples[turn.voice_from..turn.voice_from + window];
            turn.scores
                .push_back(Self::score(self.scorer.as_mut(), speech));
            let decided = self.decide(turn, turn.voice_from + block);
            if turn.scores.len() == BLOCKS_PER_WINDOW {
                turn.scores.pop_front();
            }
            turn.context.extend_from_slice(&decided[turn.voice_from..]);
            let excess = turn.context.len().saturating_sub(window);
            turn.context.drain(..excess);
            turn.voice_from = 0;
        }
    }

    /// Decides what is left of a turn that is over. The last window ends where
    /// the voice does.
    fn end_turn(&mut self, mut turn: Turn) {
        self.advance(&mut turn);
        let window = self.scorer.window_samples();
        let block = self.block_samples();
        let voice = &turn.samples[turn.voice_from..turn.voice_to.max(turn.voice_from)];
        let from_context = window.saturating_sub(voice.len()).min(turn.context.len());
        let mut last = turn.context[turn.context.len() - from_context..].to_vec();
        last.extend_from_slice(voice);
        if !last.is_empty() {
            turn.scores
                .push_back(Self::score(self.scorer.as_mut(), &last));
        }
        while !turn.samples.is_empty() && !turn.scores.is_empty() {
            // The silence at the end goes with the last block of voice.
            let end = turn.voice_from + block;
            let end = if end >= turn.voice_to {
                turn.samples.len()
            } else {
                end
            };
            self.decide(&mut turn, end);
            // The last window covers every block that is left.
            if turn.scores.len() > 1 {
                turn.scores.pop_front();
            }
            turn.voice_from = 0;
        }
    }

    fn take_out(&mut self) -> VadFrame<'_> {
        // Even if another voice followed within the same frame, so that no
        // word of the registered voice goes unnoticed.
        if std::mem::take(&mut self.heard) {
            self.silent_frames = Some(0);
        }
        if self.out.is_empty() {
            VadFrame::Noise
        } else {
            VadFrame::Speech(&self.out)
        }
    }
}

impl VoiceActivityDetector for OwnVoiceVad {
    fn push_frame<'a>(&'a mut self, frame: &'a [f32]) -> Result<VadFrame<'a>> {
        self.out.clear();
        let uncounted = std::mem::take(&mut self.uncounted);
        self.silent_frames = self.silent_frames.map(|n| n + uncounted);
        let speech = match self.inner.push_frame(frame)? {
            VadFrame::Speech(samples) => Some(samples.to_vec()),
            VadFrame::Noise => None,
        };
        let quiet_frames = self.inner.silent_frames();
        let voiced = quiet_frames == Some(0) && speech.is_some();

        if let Some(mut turn) = self.turn.take() {
            if let Some(samples) = speech {
                turn.samples.extend(samples);
            }
            if voiced {
                turn.voice_to = turn.samples.len();
                self.advance(&mut turn);
            }
            if quiet_frames.is_none_or(|n| n >= self.gap_frames) {
                self.end_turn(turn);
                if self.keeping {
                    self.uncounted = quiet_frames.unwrap_or(0);
                }
            } else {
                self.turn = Some(turn);
            }
            return Ok(self.take_out());
        }

        match speech {
            Some(samples) if voiced => {
                let mut held: Vec<f32> = self.lead.drain(..).flatten().collect();
                let lead = held.len();
                // More than the frame if the inner detector adds pre-roll.
                held.extend(samples);
                let voice_from = held.len() - frame.len();
                self.turn = Some(Turn {
                    voice_to: held.len(),
                    samples: held,
                    voice_from,
                    lead,
                    scores: VecDeque::new(),
                    context: Vec::new(),
                });
            }
            speech => {
                self.silent_frames = self.silent_frames.map(|n| n + 1);
                match speech {
                    Some(samples) if self.keeping => self.out = samples,
                    Some(samples) => {
                        self.lead.push_back(samples);
                        if self.lead.len() > self.lead_frames {
                            self.lead.pop_front();
                        }
                    }
                    // The inner detector gives its own pre-roll after this.
                    None => self.lead.clear(),
                }
            }
        }
        Ok(self.take_out())
    }

    fn finish(&mut self) -> Vec<f32> {
        self.out.clear();
        if let Some(turn) = self.turn.take() {
            self.end_turn(turn);
        }
        self.take_out();
        std::mem::take(&mut self.out)
    }

    fn frame_samples(&self) -> usize {
        self.inner.frame_samples()
    }

    fn set_hangover_frames(&mut self, frames: usize) {
        self.inner.set_hangover_frames(frames);
    }

    fn tail_report(&self) -> Option<VadTailReport> {
        self.inner.tail_report()
    }

    fn silent_frames(&self) -> Option<usize> {
        self.silent_frames
    }

    fn is_undecided(&self) -> bool {
        self.turn.is_some()
    }

    fn rejected_voices(&self) -> bool {
        self.rejected
    }

    fn reset(&mut self) {
        self.inner.reset();
        self.turn = None;
        self.keeping = false;
        self.lead.clear();
        self.silent_frames = None;
        self.heard = false;
        self.uncounted = 0;
        self.rejected = false;
        self.out.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: usize = 1600; // 100 ms, so a gap is 3 frames and a lead 2.
    const OWN: f32 = 1.0;
    const OTHER: f32 = -1.0;
    const QUIET: f32 = 0.0;

    /// Non-zero frames are voiced; `hangover` more are passed on after them.
    struct FakeVad {
        hangover: usize,
        silent: Option<usize>,
    }

    impl VoiceActivityDetector for FakeVad {
        fn push_frame<'a>(&'a mut self, frame: &'a [f32]) -> Result<VadFrame<'a>> {
            self.silent = if frame[0] != QUIET {
                Some(0)
            } else {
                self.silent.map(|n| n + 1)
            };
            Ok(match self.silent {
                Some(n) if n <= self.hangover => VadFrame::Speech(frame),
                _ => VadFrame::Noise,
            })
        }
        fn frame_samples(&self) -> usize {
            FRAME
        }
        fn silent_frames(&self) -> Option<usize> {
            self.silent
        }
        fn reset(&mut self) {
            self.silent = None;
        }
    }

    /// The share of own voice, from -1 to 1.
    struct MeanScorer;

    impl VoiceScorer for MeanScorer {
        fn window_samples(&self) -> usize {
            20 * FRAME
        }
        fn score(&mut self, speech: &[f32]) -> Result<f32> {
            assert!(speech.len() <= self.window_samples());
            Ok(speech.iter().sum::<f32>() / speech.len() as f32)
        }
    }

    struct FailingScorer;

    impl VoiceScorer for FailingScorer {
        fn window_samples(&self) -> usize {
            20 * FRAME
        }
        fn score(&mut self, _speech: &[f32]) -> Result<f32> {
            anyhow::bail!("scripted failure")
        }
    }

    fn vad_with(scorer: impl VoiceScorer + 'static) -> OwnVoiceVad {
        let inner = FakeVad {
            hangover: 4,
            silent: None,
        };
        OwnVoiceVad::new(Box::new(inner), Box::new(scorer), 0.0)
    }

    /// Frames of each kind that came out while feeding `(kind, frames)` runs.
    fn feed(vad: &mut OwnVoiceVad, runs: &[(f32, usize)]) -> Vec<f32> {
        let mut out = Vec::new();
        for (kind, frames) in runs {
            for _ in 0..*frames {
                if let VadFrame::Speech(s) = vad.push_frame(&[*kind; FRAME]).unwrap() {
                    out.extend(s.iter().step_by(FRAME));
                }
            }
        }
        out
    }

    fn count(out: &[f32], kind: f32) -> usize {
        out.iter().filter(|v| **v == kind).count()
    }

    #[test]
    fn keeps_every_frame_of_the_own_voice() {
        for frames in [1, 7, 19, 20, 21, 25, 63] {
            let mut vad = vad_with(MeanScorer);
            let mut out = feed(&mut vad, &[(OWN, frames), (QUIET, 10)]);
            assert_eq!(count(&out, OWN), frames, "{frames} frames");
            // The silence after it, as much as the inner detector keeps.
            assert_eq!(count(&out, QUIET), 4, "{frames} frames");
            out.extend(vad.finish());
            assert_eq!(out.len(), frames + 4);
            assert!(!vad.rejected_voices());
        }
    }

    #[test]
    fn drops_other_voices_and_the_silence_after_them() {
        for frames in [1, 19, 20, 63] {
            let mut vad = vad_with(MeanScorer);
            let out = feed(&mut vad, &[(OTHER, frames), (QUIET, 10)]);
            assert!(out.is_empty(), "{frames} frames");
            assert!(vad.finish().is_empty());
            assert!(vad.rejected_voices());
            assert_eq!(vad.silent_frames(), None);
        }
    }

    #[test]
    fn turns_a_short_gap_apart_are_judged_separately() {
        let mut vad = vad_with(MeanScorer);
        let out = feed(
            &mut vad,
            &[(OTHER, 30), (QUIET, 3), (OWN, 8), (QUIET, 3), (OTHER, 9)],
        );
        assert_eq!(count(&out, OWN), 8);
        assert_eq!(count(&out, OTHER), 0);
        assert!(vad.finish().is_empty());
    }

    #[test]
    fn a_change_of_speaker_without_a_gap_is_found_within_a_block_or_two() {
        let mut vad = vad_with(MeanScorer);
        let mut out = feed(&mut vad, &[(OWN, 40), (OTHER, 40)]);
        out.extend(vad.finish().iter().step_by(FRAME));
        assert!(count(&out, OWN) >= 30, "{}", count(&out, OWN));
        assert!(count(&out, OTHER) <= 10, "{}", count(&out, OTHER));
    }

    #[test]
    fn the_frames_before_a_turn_come_with_it() {
        let mut vad = vad_with(MeanScorer);
        // The gap ends the turn; one more quiet frame is the next one's lead.
        let out = feed(&mut vad, &[(OTHER, 5), (QUIET, 4), (OWN, 5), (QUIET, 3)]);
        assert_eq!(out, [QUIET, OWN, OWN, OWN, OWN, OWN, QUIET, QUIET, QUIET]);
    }

    #[test]
    fn another_voice_counts_as_silence_once_it_is_decided() {
        let mut vad = vad_with(MeanScorer);
        feed(&mut vad, &[(OWN, 5), (QUIET, 3)]);
        assert_eq!(vad.silent_frames(), Some(0));
        feed(&mut vad, &[(QUIET, 2)]);
        assert_eq!(vad.silent_frames(), Some(5));
        feed(&mut vad, &[(OTHER, 6)]);
        assert!(vad.is_undecided());
        assert_eq!(vad.silent_frames(), Some(5));
        feed(&mut vad, &[(QUIET, 3)]);
        assert!(!vad.is_undecided());
        assert_eq!(vad.silent_frames(), Some(14));
    }

    #[test]
    fn a_long_talk_by_another_voice_does_not_stop_the_count() {
        let mut vad = vad_with(MeanScorer);
        feed(&mut vad, &[(OWN, 5), (QUIET, 5)]);
        feed(&mut vad, &[(OTHER, 60)]);
        assert!(vad.silent_frames() >= Some(40), "{:?}", vad.silent_frames());
    }

    #[test]
    fn finish_decides_what_was_held_back() {
        let mut vad = vad_with(MeanScorer);
        assert!(feed(&mut vad, &[(OWN, 9)]).is_empty());
        assert_eq!(vad.finish().len(), 9 * FRAME);
        assert_eq!(vad.silent_frames(), Some(0));
    }

    #[test]
    fn a_failing_model_keeps_the_speech() {
        let mut vad = vad_with(FailingScorer);
        let out = feed(&mut vad, &[(OWN, 30), (QUIET, 5)]);
        assert_eq!(count(&out, OWN), 30);
    }

    #[test]
    fn reset_forgets_the_last_recording() {
        let mut vad = vad_with(MeanScorer);
        feed(&mut vad, &[(OWN, 9), (QUIET, 5), (OTHER, 9)]);
        vad.reset();
        assert!(!vad.is_undecided());
        assert_eq!(vad.silent_frames(), None);
        assert!(vad.finish().is_empty());
    }
}
