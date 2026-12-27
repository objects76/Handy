//! Tells speakers apart: turns a stretch of speech into a voice embedding,
//! where the same person's stretches point the same way.
//!
//! The model is CAM++ from 3D-Speaker (Apache-2.0), trained on Chinese and
//! English. It was picked over WeSpeaker's ResNet34 by measuring Korean
//! speech: as accurate, at under a quarter of the CPU time.

use std::path::Path;
use std::sync::Arc;

use anyhow::{ensure, Result};
use rustfft::{num_complex::Complex, Fft, FftPlanner};
use serde::{Deserialize, Serialize};
use tract_onnx::prelude::*;

use super::constants::WHISPER_SAMPLE_RATE;

/// How much speech one embedding covers. The model is loaded for exactly this
/// much; shorter speech is repeated to fill it.
pub const WINDOW_SAMPLES: usize = 2 * WHISPER_SAMPLE_RATE as usize;

const EMBEDDING_LEN: usize = 192;

const FRAME_LEN: usize = 400; // 25 ms
const FRAME_SHIFT: usize = 160; // 10 ms
const FFT_LEN: usize = 512;
const MEL_BINS: usize = 80;
const MEL_LOW_HZ: f32 = 20.0;
const PREEMPHASIS: f32 = 0.97;
const FRAMES: usize = (WINDOW_SAMPLES - FRAME_LEN) / FRAME_SHIFT + 1;

/// The speaker's registered voice. Stays on this computer.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VoiceProfile {
    /// Which model made it: embeddings of different models don't compare.
    model: String,
    embedding: Vec<f32>,
}

impl VoiceProfile {
    /// The average voice in `speech`, which must hold only one speaker.
    pub fn from_speech(model: &SpeakerModel, model_id: &str, speech: &[f32]) -> Result<Self> {
        ensure!(speech.len() >= WINDOW_SAMPLES, "not enough speech");
        let mut sum = vec![0.0; EMBEDDING_LEN];
        for window in speech.as_chunks::<WINDOW_SAMPLES>().0 {
            for (sum, value) in sum.iter_mut().zip(model.embed(window)?) {
                *sum += value;
            }
        }
        Ok(Self {
            model: model_id.to_string(),
            embedding: normalized(sum),
        })
    }

    pub fn is_for(&self, model_id: &str) -> bool {
        self.model == model_id && self.embedding.len() == EMBEDDING_LEN
    }

    /// How alike the voice in an embedding is, from -1 to 1.
    pub fn similarity(&self, embedding: &[f32]) -> f32 {
        self.embedding
            .iter()
            .zip(embedding)
            .map(|(a, b)| a * b)
            .sum()
    }
}

pub struct SpeakerModel {
    plan: Arc<TypedRunnableModel>,
    features: Features,
}

impl SpeakerModel {
    pub fn load(path: &Path) -> Result<Self> {
        let plan = tract_onnx::onnx()
            .model_for_path(path)?
            .with_input_fact(0, f32::fact([1, FRAMES, MEL_BINS]).into())?
            .into_optimized()?
            .into_runnable()?;
        Ok(Self {
            plan,
            features: Features::new(),
        })
    }

    /// The unit-length embedding of the voice in `speech`, which holds at most
    /// [`WINDOW_SAMPLES`].
    pub fn embed(&self, speech: &[f32]) -> Result<Vec<f32>> {
        ensure!(
            !speech.is_empty() && speech.len() <= WINDOW_SAMPLES,
            "a voice embedding needs 1 to {WINDOW_SAMPLES} samples, got {}",
            speech.len()
        );
        let window: Vec<f32> = speech
            .iter()
            .copied()
            .cycle()
            .take(WINDOW_SAMPLES)
            .collect();
        let features = self.features.compute(&window);
        let input = Tensor::from_shape(&[1, FRAMES, MEL_BINS], &features)?;
        let output = self.plan.run(tvec!(input.into()))?;
        let embedding: Vec<f32> = output[0]
            .to_plain_array_view::<f32>()?
            .iter()
            .copied()
            .collect();
        ensure!(
            embedding.len() == EMBEDDING_LEN,
            "unexpected voice embedding size {}",
            embedding.len()
        );
        Ok(normalized(embedding))
    }
}

fn normalized(mut vector: Vec<f32>) -> Vec<f32> {
    let length = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
    if length > 0.0 {
        vector.iter_mut().for_each(|v| *v /= length);
    }
    vector
}

/// Kaldi's log-mel filterbank with the mean over time removed: what the model
/// was trained on.
struct Features {
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    /// Per mel bin, the first FFT bin it covers and the weights from there.
    mel: Vec<(usize, Vec<f32>)>,
}

impl Features {
    fn new() -> Self {
        let mel_of = |hz: f32| 1127.0 * (1.0 + hz / 700.0).ln();
        let low = mel_of(MEL_LOW_HZ);
        let high = mel_of(WHISPER_SAMPLE_RATE as f32 / 2.0);
        let step = (high - low) / (MEL_BINS + 1) as f32;
        let bin_hz = WHISPER_SAMPLE_RATE as f32 / FFT_LEN as f32;
        let mel = (0..MEL_BINS)
            .map(|bin| {
                let left = low + bin as f32 * step;
                let (center, right) = (left + step, left + 2.0 * step);
                let weights = (0..FFT_LEN / 2).map(|i| {
                    let mel = mel_of(i as f32 * bin_hz);
                    if mel <= left || mel >= right {
                        0.0
                    } else if mel <= center {
                        (mel - left) / step
                    } else {
                        (right - mel) / step
                    }
                });
                let first = weights.clone().take_while(|w| *w == 0.0).count();
                let weights = weights.skip(first).take_while(|w| *w > 0.0).collect();
                (first, weights)
            })
            .collect();
        // Povey's window: a Hann window to the power of 0.85.
        let window = (0..FRAME_LEN)
            .map(|i| {
                let phase = std::f32::consts::TAU * i as f32 / (FRAME_LEN - 1) as f32;
                (0.5 - 0.5 * phase.cos()).max(0.0).powf(0.85)
            })
            .collect();
        Self {
            fft: FftPlanner::new().plan_fft_forward(FFT_LEN),
            window,
            mel,
        }
    }

    /// [`MEL_BINS`] values for each whole frame in `samples`.
    fn compute(&self, samples: &[f32]) -> Vec<f32> {
        let mut features = Vec::with_capacity(FRAMES * MEL_BINS);
        let mut buffer = vec![Complex::default(); FFT_LEN];
        for frame in samples.windows(FRAME_LEN).step_by(FRAME_SHIFT) {
            let mean = frame.iter().sum::<f32>() / FRAME_LEN as f32;
            let mut previous = frame[0] - mean;
            buffer.fill(Complex::default());
            for ((slot, sample), weight) in buffer.iter_mut().zip(frame).zip(&self.window) {
                let sample = sample - mean;
                slot.re = (sample - PREEMPHASIS * previous) * weight;
                previous = sample;
            }
            self.fft.process(&mut buffer);
            features.extend(self.mel.iter().map(|(first, weights)| {
                buffer[*first..]
                    .iter()
                    .zip(weights)
                    .map(|(value, weight)| value.norm_sqr() * weight)
                    .sum::<f32>()
                    .max(f32::EPSILON)
                    .ln()
            }));
        }
        let frames = (features.len() / MEL_BINS) as f32;
        for bin in 0..MEL_BINS {
            let values = || (bin..features.len()).step_by(MEL_BINS);
            let mean = values().map(|i| features[i]).sum::<f32>() / frames;
            values().for_each(|i| features[i] -= mean);
        }
        features
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn features_cover_a_window_and_have_no_mean() {
        let samples: Vec<f32> = (0..WINDOW_SAMPLES)
            .map(|i| (i as f32 * 0.05).sin() * (i as f32 * 0.0007).cos() * 0.1)
            .collect();
        let features = Features::new().compute(&samples);
        assert_eq!(features.len(), FRAMES * MEL_BINS);
        for bin in 0..MEL_BINS {
            let sum: f32 = features.iter().skip(bin).step_by(MEL_BINS).sum();
            assert!((sum / FRAMES as f32).abs() < 1e-3);
        }
    }

    #[test]
    fn a_tone_lands_in_the_mel_bin_that_covers_it() {
        // Silence first, so the removed mean doesn't hide the tone.
        let samples: Vec<f32> = (0..WINDOW_SAMPLES)
            .map(|i| {
                let tone = (std::f32::consts::TAU * 1000.0 * i as f32 / 16_000.0).sin();
                if i < WINDOW_SAMPLES / 2 {
                    0.0
                } else {
                    tone * 0.1
                }
            })
            .collect();
        let features = Features::new().compute(&samples);
        let last = &features[features.len() - MEL_BINS..];
        let loudest = (0..MEL_BINS).max_by(|a, b| last[*a].total_cmp(&last[*b]));
        // 1000 Hz is 1000 mel; the bins' centers are 34.6 mel apart from 66.
        assert_eq!(loudest, Some(27));
    }

    #[test]
    fn similarity_follows_direction() {
        let profile = VoiceProfile {
            model: "m".into(),
            embedding: normalized(vec![3.0, 4.0]),
        };
        assert!((profile.similarity(&normalized(vec![6.0, 8.0])) - 1.0).abs() < 1e-6);
        assert!(profile.similarity(&normalized(vec![-4.0, 3.0])).abs() < 1e-6);
        assert!(!profile.is_for("m")); // Not a whole embedding.
    }
}
