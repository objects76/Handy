use super::{AudioFrameCallback, CaptureSink, CaptureVad, LevelCallback, SilenceAlert, VadPolicy};
use crate::audio_toolkit::vad::{VadFrame, VoiceActivityDetector};
use handy_recorder::{AudioChunk, Sink};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

/// Keeps frames whose first sample is non-zero, and records how the sink
/// configured it.
#[derive(Default)]
struct ScriptedVad {
    frame_samples: usize,
    hangover: Arc<Mutex<Option<usize>>>,
    resets: Arc<Mutex<usize>>,
    silent_frames: Option<usize>,
}

impl VoiceActivityDetector for ScriptedVad {
    fn push_frame<'a>(&'a mut self, frame: &'a [f32]) -> anyhow::Result<VadFrame<'a>> {
        self.silent_frames = if frame[0] != 0.0 {
            Some(0)
        } else {
            self.silent_frames.map(|n| n + 1)
        };
        Ok(if frame[0] != 0.0 {
            VadFrame::Speech(frame)
        } else {
            VadFrame::Noise
        })
    }

    fn frame_samples(&self) -> usize {
        self.frame_samples
    }

    fn set_hangover_frames(&mut self, frames: usize) {
        *self.hangover.lock().unwrap() = Some(frames);
    }

    fn silent_frames(&self) -> Option<usize> {
        self.silent_frames
    }

    fn reset(&mut self) {
        *self.resets.lock().unwrap() += 1;
    }
}

const FRAME: usize = 4;

struct Harness {
    sink: CaptureSink,
    ready: mpsc::Receiver<()>,
    fed: Arc<Mutex<Vec<f32>>>,
    hangover: Arc<Mutex<Option<usize>>>,
    resets: Arc<Mutex<usize>>,
    /// Silence alerts so far.
    alerts: Arc<Mutex<usize>>,
}

fn harness(policy: VadPolicy) -> Harness {
    harness_with_alert(policy, None)
}

fn harness_with_alert(policy: VadPolicy, alert_after: Option<Duration>) -> Harness {
    let vad = ScriptedVad {
        frame_samples: FRAME,
        ..Default::default()
    };
    let hangover = Arc::clone(&vad.hangover);
    let resets = Arc::clone(&vad.resets);
    let fed = Arc::new(Mutex::new(Vec::new()));
    let on_audio: AudioFrameCallback = {
        let fed = Arc::clone(&fed);
        Arc::new(move |frame: &[f32]| fed.lock().unwrap().extend_from_slice(frame))
    };
    let on_levels: LevelCallback = Arc::new(|_| {});
    let alerts = Arc::new(Mutex::new(0));
    let silence_alert = alert_after.map(|after| SilenceAlert {
        after,
        notify: {
            let alerts = Arc::clone(&alerts);
            Arc::new(move |_| *alerts.lock().unwrap() += 1)
        },
    });
    let (ready_tx, ready) = mpsc::channel();
    let sink = CaptureSink::new(
        CaptureVad::new(Box::new(vad), 10, 20, 15),
        policy,
        on_levels,
        on_audio,
        silence_alert,
        ready_tx,
    );
    Harness {
        sink,
        ready,
        fed,
        hangover,
        resets,
        alerts,
    }
}

fn chunk(samples: &[f32], valid_frames: usize) -> AudioChunk<'_> {
    AudioChunk {
        samples,
        sample_rate: 16_000,
        channels: 1,
        valid_frames,
    }
}

#[test]
fn readiness_fires_once_on_the_first_chunk() {
    let mut h = harness(VadPolicy::Disabled);
    assert!(h.ready.try_recv().is_err());

    h.sink.process_chunk(chunk(&[0.0; FRAME], FRAME));
    h.sink.process_chunk(chunk(&[0.0; FRAME], FRAME));

    assert!(h.ready.try_recv().is_ok());
    // The sender is gone after the first chunk, so a second signal can't come.
    assert_eq!(h.ready.try_recv(), Err(mpsc::TryRecvError::Disconnected));
}

#[test]
fn readiness_waiter_wakes_when_a_recording_ends_without_audio() {
    let h = harness(VadPolicy::Offline);
    let _ = h.sink.finish();
    assert!(h.ready.recv().is_err());
}

#[test]
fn disabled_vad_keeps_every_real_sample_and_drops_padding() {
    let mut h = harness(VadPolicy::Disabled);
    h.sink.process_chunk(chunk(&[1.0, 0.0, 2.0, 0.0], FRAME));
    // Final chunk: one real frame, three of zero padding.
    h.sink.process_chunk(chunk(&[3.0, 0.0, 0.0, 0.0], 1));

    let expected = vec![1.0, 0.0, 2.0, 0.0, 3.0];
    assert_eq!(*h.fed.lock().unwrap(), expected);
    assert_eq!(h.sink.finish().samples, expected);
    assert_eq!(
        *h.resets.lock().unwrap(),
        0,
        "a disabled policy leaves VAD alone"
    );
}

#[test]
fn a_recording_of_only_zeros_is_silent_input() {
    let mut h = harness(VadPolicy::Offline);
    h.sink.process_chunk(chunk(&[0.0; FRAME], FRAME));
    h.sink.process_chunk(chunk(&[0.0; FRAME], FRAME));
    assert!(h.sink.finish().input_silent);
}

#[test]
fn a_recording_stopped_before_any_audio_is_not_silent_input() {
    // A quick tap that ends before the device delivers its first chunk says
    // nothing about the microphone.
    let h = harness(VadPolicy::Offline);
    assert!(!h.sink.finish().input_silent);
}

#[test]
fn sound_counts_even_when_vad_drops_it() {
    let mut h = harness(VadPolicy::Offline);
    // Noise to the detector (its first sample is zero), but not silence.
    h.sink.process_chunk(chunk(&[0.0, 0.01, 0.0, 0.0], FRAME));
    let captured = h.sink.finish();
    assert!(captured.samples.is_empty());
    assert!(!captured.input_silent);
}

#[test]
fn vad_keeps_speech_frames_only() {
    let mut h = harness(VadPolicy::Offline);
    h.sink.process_chunk(chunk(&[1.0; FRAME], FRAME));
    h.sink.process_chunk(chunk(&[0.0; FRAME], FRAME));
    h.sink.process_chunk(chunk(&[2.0; FRAME], FRAME));

    let expected = [[1.0; FRAME], [2.0; FRAME]].concat();
    assert_eq!(*h.fed.lock().unwrap(), expected);
    assert_eq!(h.sink.finish().samples, expected);
}

#[test]
fn each_recording_resets_the_detector_with_its_policys_hangover() {
    let offline = harness(VadPolicy::Offline);
    assert_eq!(*offline.hangover.lock().unwrap(), Some(10));
    assert_eq!(*offline.resets.lock().unwrap(), 1);

    let streaming = harness(VadPolicy::Streaming);
    assert_eq!(*streaming.hangover.lock().unwrap(), Some(20));
    assert_eq!(*streaming.resets.lock().unwrap(), 1);
}

#[test]
fn finish_returns_the_detector_for_the_next_recording() {
    let h = harness(VadPolicy::Offline);
    let captured = h.sink.finish();
    assert_eq!(captured.vad.frame_samples(), FRAME);
    assert_eq!(captured.vad.hangover_for(VadPolicy::Streaming), 20);
}

#[test]
fn silence_alert_waits_for_a_full_pause() {
    for policy in [VadPolicy::Offline, VadPolicy::Disabled] {
        let mut h = harness_with_alert(policy, Some(Duration::from_millis(1)));
        let mut push = |value: f32, frames: usize| {
            for _ in 0..frames {
                h.sink.process_chunk(chunk(&[value; FRAME], FRAME));
            }
            *h.alerts.lock().unwrap()
        };
        // 1 ms is four frames.
        assert_eq!(push(1.0, 2), 0, "{policy:?}");
        assert_eq!(push(0.0, 3), 0, "a short pause");
        assert_eq!(push(1.0, 1), 0);
        assert_eq!(push(0.0, 3), 0, "speech restarts the count");
        assert_eq!(push(0.0, 1), 1);
        assert_eq!(push(0.0, 3), 1);
        assert_eq!(push(0.0, 1), 2, "repeats while the silence goes on");
        assert_eq!(push(1.0, 1), 2);
        assert_eq!(push(0.0, 4), 3, "a new pause counts from zero");
    }
}

#[test]
fn silence_alert_counts_from_the_start_when_nobody_speaks() {
    for policy in [VadPolicy::Offline, VadPolicy::Disabled] {
        let mut h = harness_with_alert(policy, Some(Duration::from_millis(1)));
        let mut push = |value: f32, frames: usize| {
            for _ in 0..frames {
                h.sink.process_chunk(chunk(&[value; FRAME], FRAME));
            }
            *h.alerts.lock().unwrap()
        };
        assert_eq!(push(0.0, 3), 0, "{policy:?}");
        assert_eq!(push(0.0, 1), 1);
        assert_eq!(push(0.0, 4), 2);
        assert_eq!(push(1.0, 1), 2, "speech starts a new count");
        assert_eq!(push(0.0, 3), 2);
        assert_eq!(push(0.0, 1), 3);
        assert!(h.sink.kept_audio().take(|_| {}).is_some());
    }
}

#[test]
fn silence_alert_does_not_grow_while_a_voice_is_undecided() {
    let alerts = Arc::new(Mutex::new(0));
    let alert = SilenceAlert {
        after: Duration::from_millis(1),
        notify: {
            let alerts = Arc::clone(&alerts);
            Arc::new(move |_| *alerts.lock().unwrap() += 1)
        },
    };
    let mut watch = super::SilenceWatch::new(alert, FRAME);
    (0..3).for_each(|_| watch.update(None, false));
    (0..20).for_each(|_| watch.update(None, true));
    assert_eq!(*alerts.lock().unwrap(), 0, "it may be the user starting");
    watch.update(None, false);
    assert_eq!(*alerts.lock().unwrap(), 1, "it was someone else");
}

#[test]
fn silence_alert_keeps_every_frame_when_vad_is_disabled() {
    let mut h = harness_with_alert(VadPolicy::Disabled, Some(Duration::from_millis(1)));
    h.sink.process_chunk(chunk(&[1.0; FRAME], FRAME));
    h.sink.process_chunk(chunk(&[0.0; FRAME], FRAME));
    assert_eq!(*h.resets.lock().unwrap(), 1);
    assert_eq!(
        h.sink.finish().samples,
        [[1.0; FRAME], [0.0; FRAME]].concat()
    );
}

#[test]
fn silence_alert_reports_the_silence_so_far() {
    let heard = Arc::new(Mutex::new(Vec::new()));
    let alert = SilenceAlert {
        after: Duration::from_millis(1),
        notify: {
            let heard = Arc::clone(&heard);
            Arc::new(move |silence| heard.lock().unwrap().push(silence))
        },
    };
    let mut watch = super::SilenceWatch::new(alert, FRAME);
    (0..=8).for_each(|frames| watch.update(Some(frames), false));
    assert_eq!(
        *heard.lock().unwrap(),
        [Duration::from_millis(1), Duration::from_millis(2)]
    );
}

#[test]
fn kept_audio_is_taken_once_per_stretch_of_speech() {
    for policy in [VadPolicy::Offline, VadPolicy::Disabled] {
        let mut h = harness_with_alert(policy, Some(Duration::from_millis(1)));
        let kept = h.sink.kept_audio();
        let mut push = |value: f32| h.sink.process_chunk(chunk(&[value; FRAME], FRAME));

        push(0.0);
        assert!(
            kept.take(|_| {}).is_none(),
            "nobody has spoken yet ({policy:?})"
        );
        push(1.0);
        let first = kept.take(|_| {}).unwrap();
        assert!(first.samples.ends_with(&[1.0; FRAME]));
        push(0.0);
        assert!(kept.take(|_| {}).is_none(), "only silence since");
        assert!(!first.speech_followed());
        push(2.0);
        assert!(first.speech_followed());
        let second = kept.take(|_| {}).unwrap();
        assert!(second.samples.ends_with(&[2.0; FRAME]));
        assert!(!second.samples.contains(&1.0), "no audio is taken twice");
        assert!(first.speech_followed(), "even once that is taken too");
        assert!(!second.speech_followed());

        push(0.0);
        assert!(
            h.sink.finish().samples.is_empty(),
            "silence after the last take is dropped ({policy:?})"
        );
    }
}

#[test]
fn speech_after_the_last_take_is_left_for_the_end() {
    let mut h = harness_with_alert(VadPolicy::Offline, Some(Duration::from_millis(1)));
    let kept = h.sink.kept_audio();
    h.sink.process_chunk(chunk(&[1.0; FRAME], FRAME));
    kept.take(|_| {}).unwrap();
    h.sink.process_chunk(chunk(&[2.0; FRAME], FRAME));
    assert_eq!(h.sink.finish().samples, [2.0; FRAME]);
}

#[test]
fn a_take_splits_the_audio_fed_live_at_the_same_sample() {
    let mut h = harness_with_alert(VadPolicy::Offline, Some(Duration::from_millis(1)));
    let kept = h.sink.kept_audio();
    h.sink.process_chunk(chunk(&[1.0; FRAME], FRAME));
    let mut fed_before = Vec::new();
    let taken = kept.take(|samples| {
        fed_before = h.fed.lock().unwrap().clone();
        assert_eq!(samples, fed_before);
    });
    assert_eq!(taken.unwrap().samples, fed_before);
    h.sink.process_chunk(chunk(&[2.0; FRAME], FRAME));
    assert_eq!(h.fed.lock().unwrap()[fed_before.len()..], [2.0; FRAME]);
}
