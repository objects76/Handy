use std::sync::{mpsc, Arc, Mutex, PoisonError};
use std::time::Duration;

use handy_recorder::{AudioChunk, Sink};

use crate::audio_toolkit::{
    audio::AudioVisualiser,
    constants,
    vad::{frames_for_duration_ms, VadFrame, VoiceActivityDetector},
};

/// How 16 kHz mono frames should be filtered for one recording session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VadPolicy {
    /// Bypass VAD and forward every frame.
    Disabled,
    /// Current offline-tuned VAD profile.
    Offline,
    /// VAD profile with a longer post-speech tail for streaming-capable models.
    Streaming,
    /// VAD profile for models decoded phrase by phrase.
    Phrases,
}

/// A single VAD engine plus the hangover-tail lengths its smoothing wrapper
/// should use. Only one policy is active at a time, so one detector is
/// reconfigured per recording rather than kept as several resident engines.
pub struct CaptureVad {
    detector: Box<dyn VoiceActivityDetector>,
    offline_hangover_frames: usize,
    streaming_hangover_frames: usize,
    phrase_hangover_frames: usize,
}

impl CaptureVad {
    pub fn new(
        detector: Box<dyn VoiceActivityDetector>,
        offline_hangover_frames: usize,
        streaming_hangover_frames: usize,
        phrase_hangover_frames: usize,
    ) -> Self {
        assert!(
            detector.frame_samples() > 0,
            "VAD frame size must be non-zero"
        );
        Self {
            detector,
            offline_hangover_frames,
            streaming_hangover_frames,
            phrase_hangover_frames,
        }
    }

    /// Samples per detector frame; the recorder delivers chunks of this size.
    pub fn frame_samples(&self) -> usize {
        self.detector.frame_samples()
    }

    /// Post-speech hangover tail (in detector frames) for the given policy.
    /// `Disabled` never reaches the detector, so it maps to the offline value.
    fn hangover_for(&self, policy: VadPolicy) -> usize {
        match policy {
            VadPolicy::Streaming => self.streaming_hangover_frames,
            VadPolicy::Phrases => self.phrase_hangover_frames,
            VadPolicy::Offline | VadPolicy::Disabled => self.offline_hangover_frames,
        }
    }
}

/// Receives spectrum levels for the recording overlay.
pub type LevelCallback = Arc<dyn Fn(Vec<f32>) + Send + Sync + 'static>;
/// Receives each 16 kHz mono frame that passes the recording's VAD policy, in
/// order. Used to feed live streaming transcription as audio arrives.
pub type AudioFrameCallback = Arc<dyn Fn(&[f32]) + Send + Sync + 'static>;

/// Reports that the speaker has stopped talking.
#[derive(Clone)]
pub struct SilenceAlert {
    /// How long the pause must last.
    pub after: Duration,
    /// Called with the silence so far once the pause has lasted `after`, and
    /// again each time that much more passes. Before the first speech the
    /// silence counts from the start of the recording.
    pub notify: Arc<dyn Fn(Duration) + Send + Sync + 'static>,
}

/// A [`SilenceAlert`] in detector frames.
struct SilenceWatch {
    alert: SilenceAlert,
    frame_samples: usize,
    every_frames: usize,
    next_at: usize,
    /// Frames before the recording's first speech.
    unspoken_frames: usize,
}

impl SilenceWatch {
    fn new(alert: SilenceAlert, frame_samples: usize) -> Self {
        let every_frames =
            frames_for_duration_ms(alert.after.as_millis() as u64, frame_samples).max(1);
        Self {
            alert,
            frame_samples,
            every_frames,
            next_at: every_frames,
            unspoken_frames: 0,
        }
    }

    /// `silent_frames` is `None` until someone has spoken. While that is
    /// `undecided`, the silence isn't over but doesn't grow either.
    fn update(&mut self, silent_frames: Option<usize>, undecided: bool) {
        let silent_frames = silent_frames.unwrap_or_else(|| {
            self.unspoken_frames += usize::from(!undecided);
            self.unspoken_frames
        });
        if silent_frames < self.every_frames {
            self.next_at = self.every_frames;
        } else if silent_frames >= self.next_at {
            self.next_at += self.every_frames;
            let samples = silent_frames * self.frame_samples;
            (self.alert.notify)(Duration::from_secs_f64(
                samples as f64 / f64::from(constants::WHISPER_SAMPLE_RATE),
            ));
        }
    }
}

#[derive(Default)]
struct Kept {
    samples: Vec<f32>,
    /// Speech was heard since the last [`KeptAudio::take`]. Only tracked with
    /// a [`SilenceAlert`].
    has_speech: bool,
    /// How often speech began after a take or the start.
    stretches: u32,
    /// Someone is talking, and it isn't decided yet whether that counts.
    undecided: bool,
    taken: bool,
}

/// Audio taken from a recording that goes on.
pub struct TakenAudio {
    pub samples: Vec<f32>,
    kept: KeptAudio,
    stretch: u32,
}

impl TakenAudio {
    /// Whether anything was said since this was taken, or may have been.
    pub fn speech_followed(&self) -> bool {
        let kept = self.kept.lock();
        kept.undecided || kept.stretches != self.stretch
    }
}

/// The audio a recording has kept so far, which can be taken out while the
/// recording goes on.
#[derive(Clone, Default)]
pub struct KeptAudio(Arc<Mutex<Kept>>);

impl KeptAudio {
    fn lock(&self) -> std::sync::MutexGuard<'_, Kept> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The audio since the last take, or since the recording began. `None`
    /// without speech in it; it then stays for the next take.
    ///
    /// `on_take` gets the samples taken. No audio reaches the recording's
    /// [`AudioFrameCallback`] during it: all before it was taken, and nothing
    /// after it was.
    pub fn take(&self, on_take: impl FnOnce(&[f32])) -> Option<TakenAudio> {
        let mut kept = self.lock();
        if !kept.has_speech {
            return None;
        }
        kept.has_speech = false;
        kept.taken = true;
        on_take(&kept.samples);
        Some(TakenAudio {
            samples: std::mem::take(&mut kept.samples),
            kept: self.clone(),
            stretch: kept.stretches,
        })
    }

    /// What is left when the recording ends. After a take, only silence can
    /// be left, which isn't worth transcribing.
    fn finish(&self) -> Vec<f32> {
        let mut kept = self.lock();
        if kept.taken && !kept.has_speech {
            return Vec::new();
        }
        std::mem::take(&mut kept.samples)
    }
}

/// What a finished recording hands back.
pub struct CapturedAudio {
    /// 16 kHz mono samples that passed the VAD policy.
    pub samples: Vec<f32>,
    /// Every sample received (pre-VAD) was exactly zero, e.g. a muted mic.
    /// False when no audio arrived at all.
    pub input_silent: bool,
    /// People talked, but nobody with the registered voice.
    pub only_other_voices: bool,
    /// The detector the recording borrowed, for the next one.
    pub vad: CaptureVad,
}

/// One recording's consumer of 16 kHz mono audio from handy-recorder. Runs on
/// the recorder's delivery thread, never the real-time audio thread, so it
/// can run VAD inline. Chunks are exactly one VAD frame long.
pub struct CaptureSink {
    vad: CaptureVad,
    policy: VadPolicy,
    visualizer: AudioVisualiser,
    on_levels: LevelCallback,
    on_audio: AudioFrameCallback,
    silence: Option<SilenceWatch>,
    /// Signalled on the first chunk: the device is delivering audio. Silence
    /// counts; readiness is not speech.
    ready: Option<mpsc::Sender<()>>,
    kept: KeptAudio,
    heard_sound: bool,
}

/// Spectrum window at 16 kHz: 32 ms, near the overlay's ~30 Hz refresh.
const VISUALIZER_WINDOW: usize = 512;
const VISUALIZER_BUCKETS: usize = 16;

impl CaptureSink {
    /// A sink for one recording. Resets the detector and applies the policy's
    /// hangover tail, so no state carries over from the previous recording.
    /// With a `silence_alert` the detector also runs under
    /// [`VadPolicy::Disabled`], only to listen: every frame is still kept.
    pub fn new(
        mut vad: CaptureVad,
        policy: VadPolicy,
        on_levels: LevelCallback,
        on_audio: AudioFrameCallback,
        silence_alert: Option<SilenceAlert>,
        ready: mpsc::Sender<()>,
    ) -> Self {
        let silence = silence_alert.map(|alert| SilenceWatch::new(alert, vad.frame_samples()));
        if policy != VadPolicy::Disabled || silence.is_some() {
            let hangover = vad.hangover_for(policy);
            vad.detector.set_hangover_frames(hangover);
            vad.detector.reset();
        }
        Self {
            vad,
            policy,
            visualizer: AudioVisualiser::new(
                constants::WHISPER_SAMPLE_RATE,
                VISUALIZER_WINDOW,
                VISUALIZER_BUCKETS,
                400.0,
                4000.0,
            ),
            on_levels,
            on_audio,
            silence,
            ready: Some(ready),
            kept: KeptAudio::default(),
            heard_sound: false,
        }
    }

    /// A handle to the audio kept so far.
    pub fn kept_audio(&self) -> KeptAudio {
        self.kept.clone()
    }

    /// The detector, from a sink that never recorded (its start failed).
    pub fn into_vad(self) -> CaptureVad {
        self.vad
    }

    /// Hands back the recording and the detector. Logs what VAD still held
    /// back when the recording stopped.
    pub fn finish(mut self) -> CapturedAudio {
        // Diagnostic for audio still withheld when capture stopped; it is not
        // conclusive in either direction.
        if self.policy != VadPolicy::Disabled {
            if let Some(report) = self.vad.detector.tail_report() {
                log::debug!(
                    "VAD at stop: withheld tail {} frames (~{}ms, {} voiced), in_speech={}, onset_counter={}, hangover_counter={}",
                    report.withheld_frames,
                    report.withheld_frames * self.vad.frame_samples() * 1000
                        / constants::WHISPER_SAMPLE_RATE as usize,
                    report.withheld_voiced_frames,
                    report.in_speech,
                    report.onset_counter,
                    report.hangover_counter
                );
            }
        }
        let mut only_other_voices = false;
        if self.policy != VadPolicy::Disabled {
            let held_back = self.vad.detector.finish();
            if !held_back.is_empty() {
                Self::emit(&self.kept, &self.on_audio, &held_back);
                self.kept.lock().has_speech = true;
            }
            only_other_voices =
                self.vad.detector.rejected_voices() && self.vad.detector.silent_frames().is_none();
        }
        CapturedAudio {
            only_other_voices,
            samples: self.kept.finish(),
            // `ready` is spent on the first chunk, so `None` means audio came.
            input_silent: self.ready.is_none() && !self.heard_sound,
            vad: self.vad,
        }
    }

    fn emit(kept: &KeptAudio, on_audio: &AudioFrameCallback, frame: &[f32]) {
        // Both under the lock; see `KeptAudio::take`.
        let mut kept = kept.lock();
        kept.samples.extend_from_slice(frame);
        on_audio(frame);
    }

    /// After each frame the detector judged.
    fn watch_silence(&mut self) {
        let Some(silence) = &mut self.silence else {
            return;
        };
        let silent_frames = self.vad.detector.silent_frames();
        let undecided = self.vad.detector.is_undecided();
        let mut kept = self.kept.lock();
        kept.undecided = undecided;
        if silent_frames == Some(0) && !kept.has_speech {
            kept.has_speech = true;
            kept.stretches += 1;
        }
        drop(kept);
        silence.update(silent_frames, undecided);
    }
}

impl Sink for CaptureSink {
    fn process_chunk(&mut self, chunk: AudioChunk<'_>) {
        if let Some(ready) = self.ready.take() {
            let _ = ready.send(());
        }
        if !self.heard_sound && !chunk.is_digital_silence() {
            self.heard_sound = true;
        }

        // Mono by construction: the recorder mixes down or picks one channel.
        let real = &chunk.samples[..chunk.valid_frames];
        if let Some(levels) = self.visualizer.feed(real) {
            (self.on_levels)(levels);
        }

        if self.policy == VadPolicy::Disabled {
            Self::emit(&self.kept, &self.on_audio, real);
            if self.silence.is_some() && self.vad.detector.push_frame(chunk.samples).is_ok() {
                self.watch_silence();
            }
            return;
        }

        // The detector needs whole frames, so the final chunk goes in with its
        // zero padding; at most one frame of silence reaches the recording.
        match self
            .vad
            .detector
            .push_frame(chunk.samples)
            .unwrap_or(VadFrame::Speech(chunk.samples))
        {
            VadFrame::Speech(frame) => Self::emit(&self.kept, &self.on_audio, frame),
            VadFrame::Noise => {}
        }
        self.watch_silence();
    }
}

#[cfg(test)]
mod tests;
