//! Short recordings, recognized behind an earlier one. In a word or two a
//! model hears too little to go on: it returns nothing, or other words in
//! another language. After a few seconds of the same speaker it gets them
//! right, so the audio runs as one clip and the earlier words are cut off by
//! their times.

use std::path::Path;
use std::sync::Arc;

use anyhow::{ensure, Result};
use log::{debug, info, warn};
use tauri::Manager;
use transcribe_cpp::{TimestampKind, Transcript};

use super::policy::ModelTraits;
use super::{echoes_vocabulary, BatchContext, TranscriptionManager};
use crate::audio_toolkit::read_wav_tail;
use crate::engine_supervisor::{CancelMark, EngineError, LoadedInfo};
use crate::managers::history::{HistoryEntry, HistoryManager};

/// The longest recording that counts as short: 3 s.
pub(super) const SHORT_SAMPLES: usize = 3 * 16_000;
/// A lead any shorter makes matters worse.
const MIN_LEAD_SAMPLES: usize = 5 * 16_000;
/// With the gap and a short recording, this stays within Whisper's 30 s window.
const MAX_LEAD_SAMPLES: usize = 20 * 16_000;
const GAP_MS: i64 = 300;
const GAP_SAMPLES: usize = GAP_MS as usize * 16;
/// How far back to look for a lead.
const LEAD_CANDIDATES: usize = 50;

/// Whether the model tells when each word or sentence was said, without which
/// the two recordings' words can't be told apart.
fn gives_times(info: &LoadedInfo) -> bool {
    info.capabilities.max_timestamp_kind != TimestampKind::None
}

/// Whether those times are of single words, as with Cohere, not of sentences.
fn times_words(info: &LoadedInfo) -> bool {
    matches!(
        info.capabilities.max_timestamp_kind,
        TimestampKind::Word | TimestampKind::Token
    )
}

impl TranscriptionManager {
    /// Transcribes a short `audio` behind the last suitable dictation from
    /// before history entry `before`. `None` if it has to run alone.
    pub(super) fn run_behind_lead(
        &self,
        mark: CancelMark,
        batch: &BatchContext,
        audio: &[f32],
        before: i64,
    ) -> Result<Option<Transcript>, EngineError> {
        if audio.len() > SHORT_SAMPLES
            || !batch.settings.join_short_recordings
            || !gives_times(&batch.info)
            || ModelTraits::of(&batch.info).streaming
        {
            return Ok(None);
        }
        let language = batch.setup.language.language.as_deref();
        let Some(Lead {
            samples: mut pcm,
            text: lead_text,
        }) = self.lead_before(before, language)
        else {
            debug!("No earlier dictation to put before a short one");
            return Ok(None);
        };
        let lead_ms = (pcm.len() / 16) as i64;
        pcm.resize(pcm.len() + GAP_SAMPLES, 0.0);
        pcm.extend_from_slice(without_padding(audio));

        let run_options = &batch.setup.run_options;
        let mut transcript = match self.run_batch(mark, pcm, run_options, &batch.active_model) {
            Ok(transcript) => transcript,
            Err(EngineError::Cancelled) => return Err(EngineError::Cancelled),
            Err(e) => {
                warn!("A short recording failed behind an earlier one ({e}); running it alone");
                return Ok(None);
            }
        };
        let Some(text) = text_after_lead(&transcript, lead_ms, &lead_text) else {
            info!(
                "Couldn't tell a short recording's words from the earlier one's; running it alone"
            );
            return Ok(None);
        };
        info!(
            "Recognized {:.1}s of audio behind {:.1}s of an earlier dictation",
            audio.len() as f64 / 16_000.0,
            lead_ms as f64 / 1000.0
        );
        // Cohere can miss a single syllable here that it hears when run alone,
        // and alone it returns nothing for noise. Whisper makes up words then.
        if text.is_empty() && times_words(&batch.info) {
            debug!("Nothing heard behind an earlier dictation; running a short one alone");
            return Ok(None);
        }
        transcript.text = if echoes_vocabulary(&text, &run_options.vocabulary) {
            String::new()
        } else {
            text
        };
        Ok(Some(transcript))
    }

    /// The end of the newest dictation before entry `before` that can lead a
    /// recording in `language`, which is `None` if the model picks it.
    fn lead_before(&self, before: i64, language: Option<&str>) -> Option<Lead> {
        let history = self.app_handle.try_state::<Arc<HistoryManager>>()?;
        let entries = history
            .dictations_before(before, LEAD_CANDIDATES)
            .inspect_err(|e| warn!("Failed to look up an earlier dictation: {e}"))
            .ok()?;
        entries
            .into_iter()
            .filter(|entry| same_language(entry, language))
            .find_map(|entry| {
                let samples = read_lead(&history.get_audio_file_path(&entry.file_name)).ok()?;
                let text = entry.raw_text.unwrap_or(entry.transcription_text);
                Some(Lead { samples, text })
            })
    }
}

/// `audio` without the digital silence that fills up a recording of less than
/// a second, which invites a model to go on with words nobody said.
fn without_padding(audio: &[f32]) -> &[f32] {
    let end = audio.iter().rposition(|&sample| sample != 0.0);
    &audio[..end.map_or(0, |last| last + 1)]
}

/// An earlier dictation to put before a short one.
struct Lead {
    samples: Vec<f32>,
    /// What a model heard in all of it, of which `samples` may be the end.
    text: String,
}

fn same_language(entry: &HistoryEntry, language: Option<&str>) -> bool {
    match (entry.language.as_deref(), language) {
        (Some(spoken), Some(language)) => spoken == language,
        _ => true,
    }
}

fn read_lead(path: &Path) -> Result<Vec<f32>> {
    let lead = read_wav_tail(path, MAX_LEAD_SAMPLES)?;
    ensure!(lead.len() >= MIN_LEAD_SAMPLES, "too short to lead");
    Ok(lead)
}

/// What `transcript` says after the first `lead_ms`, in which `lead_text` was
/// said. `None` if that can't be told.
fn text_after_lead(transcript: &Transcript, lead_ms: i64, lead_text: &str) -> Option<String> {
    if transcript.text.trim().is_empty() {
        return Some(String::new());
    }
    let words = transcript.words.iter().map(|w| (w.t0_ms, w.t1_ms, &w.text));
    let segments = transcript
        .segments
        .iter()
        .map(|s| (s.t0_ms, s.t1_ms, &s.text));
    let rows: Vec<(i64, i64, &String)> = if transcript.words.is_empty() {
        segments.collect()
    } else {
        words.collect()
    };
    if rows.is_empty() {
        return None;
    }

    // Find each row in the text, so that what is cut keeps its own spacing.
    let mut rest = transcript.text.as_str();
    for (from, to, row) in rows {
        // Whisper times whole sentences. One that reaches from the lead into the
        // recording either goes on there, if only for a syllable, or nothing was
        // said there.
        if from < lead_ms - STRADDLE_MS && to > lead_ms + GAP_MS {
            return text_after_words(&transcript.text, lead_text);
        }
        if (from + to) / 2 > lead_ms + GAP_MS / 2 {
            let start = rest.find(row.trim())?;
            return Some(rest[start..].trim().to_string());
        }
        rest = &rest[rest.find(row.trim())? + row.trim().len()..];
    }
    Some(String::new())
}

/// What `text` says after the words of `lead`, which it may spell differently.
/// It may also miss the start of `lead`. `None` if the two aren't alike.
fn text_after_words(text: &str, lead: &str) -> Option<String> {
    let letters = |s: &str| -> Vec<char> {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    };
    let lead = letters(lead);
    // The edit distance between what `text` says so far and the end of each
    // prefix of `lead`; skipping the start of `lead` is free.
    let mut distances = vec![0; lead.len() + 1];
    // The prefix of `text` with the most letters in common, as few letters
    // are never far from the end of anything.
    let (mut best, mut lead_heard, mut lead_end, mut distance) = (0, 0, 0, 0);
    let mut heard = 0;
    let mut end = 0;
    for word in split_words(text) {
        end += word.len();
        for letter in letters(word) {
            heard += 1;
            let mut diagonal = std::mem::replace(&mut distances[0], heard);
            for (i, lead_letter) in lead.iter().enumerate() {
                let substituted = diagonal + usize::from(*lead_letter != letter);
                diagonal = distances[i + 1];
                distances[i + 1] = substituted.min(diagonal + 1).min(distances[i] + 1);
            }
        }
        let score = heard.saturating_sub(2 * distances[lead.len()]);
        if score > best {
            (best, lead_heard, lead_end, distance) = (score, heard, end, distances[lead.len()]);
        }
    }
    (lead_heard > 0 && distance * MAX_LEAD_ERROR <= lead_heard)
        .then(|| text[lead_end..].trim().into())
}

/// The words of `text`, each with the punctuation and spaces after it. In a
/// script without spaces between words, every letter counts as one.
fn split_words(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let mut previous = rest.chars().next()?;
        let mut unspaced = is_unspaced(previous);
        let mut end = rest.len();
        for (at, c) in rest.char_indices().skip(1) {
            let starts = if c.is_alphanumeric() {
                previous.is_whitespace() || unspaced || is_unspaced(c)
            } else {
                previous.is_whitespace() && !c.is_whitespace()
            };
            if starts {
                end = at;
                break;
            }
            unspaced |= is_unspaced(c);
            previous = c;
        }
        let (word, after) = rest.split_at(end);
        rest = after;
        Some(word)
    })
}

/// Whether `c` is from a script that puts no spaces between words: Chinese,
/// Japanese, Thai, Lao, Burmese or Khmer.
fn is_unspaced(c: char) -> bool {
    matches!(c,
        '\u{0E00}'..='\u{0EFF}'
        | '\u{1000}'..='\u{109F}'
        | '\u{1780}'..='\u{17FF}'
        | '\u{3005}'..='\u{3007}'
        | '\u{3040}'..='\u{30FF}'
        | '\u{3400}'..='\u{4DBF}'
        | '\u{4E00}'..='\u{9FFF}'
        | '\u{F900}'..='\u{FAFF}'
        | '\u{20000}'..='\u{3FFFF}')
}

/// At most one letter in this many may differ for two texts to be alike.
const MAX_LEAD_ERROR: usize = 3;

/// How long before the end of the lead a sentence starts that belongs to it.
const STRADDLE_MS: i64 = 300;

#[cfg(test)]
mod tests {
    use super::*;
    use transcribe_cpp::{Segment, Word};

    fn words(text: &str, rows: &[(i64, i64, &str)]) -> Transcript {
        Transcript {
            text: text.to_string(),
            words: rows
                .iter()
                .map(|&(t0_ms, t1_ms, text)| Word {
                    t0_ms,
                    t1_ms,
                    text: text.to_string(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    fn segments(text: &str, rows: &[(i64, i64, &str)]) -> Transcript {
        Transcript {
            text: text.to_string(),
            segments: rows
                .iter()
                .map(|&(t0_ms, t1_ms, text)| Segment {
                    t0_ms,
                    t1_ms,
                    text: text.to_string(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn keeps_only_the_words_after_the_lead() {
        let transcript = words(
            "다시 나왔어요. 주말에 시간, 나왔어요.",
            &[
                (3000, 3900, "다시"),
                (3920, 4560, "나왔어요."),
                (5520, 6080, "주말에"),
                (6080, 6480, "시간,"),
                (6500, 7000, "나왔어요."),
            ],
        );
        let text = text_after_lead(&transcript, 5013, "");
        assert_eq!(text.as_deref(), Some("주말에 시간, 나왔어요."));
    }

    #[test]
    fn keeps_the_spacing_of_the_text() {
        let transcript = words(
            "你好。再见吧",
            &[
                (0, 4000, "你好。"),
                (5500, 5900, "再见"),
                (5900, 6100, "吧"),
            ],
        );
        let text = text_after_lead(&transcript, 5000, "");
        assert_eq!(text.as_deref(), Some("再见吧"));
    }

    #[test]
    fn is_empty_when_only_the_lead_has_words() {
        let transcript = segments("아프네.", &[(0, 5420, " 아프네.")]);
        assert_eq!(text_after_lead(&transcript, 5418, "").as_deref(), Some(""));
        assert_eq!(
            text_after_lead(&Transcript::default(), 5418, "").as_deref(),
            Some("")
        );
    }

    #[test]
    fn a_segment_starting_where_the_lead_ends_is_the_recording() {
        let transcript = segments(
            " 아프네. 회의 자료는 제가",
            &[(0, 5420, " 아프네."), (5420, 7460, " 회의 자료는 제가")],
        );
        let text = text_after_lead(&transcript, 5418, "");
        assert_eq!(text.as_deref(), Some("회의 자료는 제가"));
    }

    #[test]
    fn gives_up_without_times() {
        let untimed = segments("아프네", &[]);
        assert_eq!(text_after_lead(&untimed, 5418, "아프네"), None);
    }

    #[test]
    fn cuts_one_sentence_across_both_by_its_words() {
        let text = |said: &str, lead: &str| {
            text_after_lead(&segments(said, &[(0, 8460, said)]), 6720, lead)
        };
        // Spelled differently than when the lead ran alone.
        let lead = "새로운 모델을 도입할 때는, 정확도만 보지 말고 응답 속도와";
        let said = "새로운 모델을 도입할때는 정확도만 보지 말고 응답 속도와 메모리 사용량도.";
        assert_eq!(text(said, lead).as_deref(), Some("메모리 사용량도."));
        // Nothing was said after it.
        let lead = "냉장고에 우유가 없으니까 하나만 사다 줘.";
        let said = "냉장고에 우유가 없으니까 하나만 사다 줘";
        assert_eq!(text(said, lead).as_deref(), Some(""));
        // Only the end of a long lead ran.
        let lead = "음성 인식기를 직접 써 보니 짧은 문장은 잘 받아쓰는데, 말이";
        let said = "써보니 짧은 문장은 잘 받아쓰는데 말이 길어지거나 중간에";
        assert_eq!(text(said, lead).as_deref(), Some("길어지거나 중간에"));
        // Most of the sentence is in the recording.
        let said = "안녕하세요. 이번 배포는 내일로 미룹시다";
        let mostly_new = segments(said, &[(0, 6000, "안녕하세요."), (6100, 9500, &said[16..])]);
        let text_of_it = text_after_lead(&mostly_new, 6720, "안녕하세요. 이번");
        assert_eq!(text_of_it.as_deref(), Some("배포는 내일로 미룹시다"));
        // A syllable barely reaches into the recording.
        let said = "안녕하세요. 이번 배포는 내일입니다. 네.";
        let brief = segments(said, &[(0, 7200, said)]);
        let text_of_it = text_after_lead(&brief, 6720, "안녕하세요. 이번 배포는 내일입니다.");
        assert_eq!(text_of_it.as_deref(), Some("네."));
        // Something else altogether.
        assert_eq!(text("시청해주셔서 감사합니다", lead), None);
    }

    #[test]
    fn cuts_a_sentence_without_spaces_by_its_letters() {
        let text = |said: &str, lead: &str| {
            text_after_lead(&segments(said, &[(0, 8460, said)]), 6720, lead)
        };
        let lead = "明天上午我们先讨论项目计划然后再安排下午的工作";
        let said = |end: &str| format!("{lead}{end}");
        assert_eq!(text(&said("再见"), lead).as_deref(), Some("再见"));
        assert_eq!(text(&said("。再见。"), lead).as_deref(), Some("再见。"));
        assert_eq!(text(&said("。"), lead).as_deref(), Some(""));
        // Heard a little differently, and with Latin letters in it.
        let lead = "明日の会議の資料はGitHubに上げておきました";
        let said = "明日の会議の資料はGitHubにあげておきました、確認して";
        assert_eq!(text(said, lead).as_deref(), Some("確認して"));
    }

    #[test]
    fn splits_words_at_spaces_or_between_unspaced_letters() {
        let words = |text| split_words(text).collect::<Vec<_>>();
        assert_eq!(words("속도와,  메모리."), ["속도와,  ", "메모리."]);
        assert_eq!(words("3.5 don't"), ["3.5 ", "don't"]);
        assert_eq!(words("好。用Git吧"), ["好。", "用", "Git", "吧"]);
        assert!(words("").is_empty());
    }

    #[test]
    fn padding_is_only_the_silence_at_the_end() {
        assert_eq!(
            without_padding(&[0.0, 0.1, 0.0, 0.2, 0.0, 0.0]),
            [0.0, 0.1, 0.0, 0.2]
        );
        assert!(without_padding(&[0.0; 4]).is_empty());
    }

    #[test]
    fn a_lead_is_long_enough_and_cut_to_its_end() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lead.wav");
        let save = |samples: &[f32]| crate::audio_toolkit::save_wav_file(&path, samples).unwrap();

        save(&vec![0.5; MIN_LEAD_SAMPLES - 1]);
        assert!(read_lead(&path).is_err());

        let mut long = vec![0.5; MAX_LEAD_SAMPLES + 1000];
        long[..1000].fill(0.0);
        save(&long);
        let lead = read_lead(&path).unwrap();
        assert_eq!(lead.len(), MAX_LEAD_SAMPLES);
        assert!(lead.iter().all(|&sample| sample > 0.4));
    }

    #[test]
    fn a_lead_speaks_the_same_language_when_known() {
        let entry = |language: Option<&str>| HistoryEntry {
            language: language.map(str::to_string),
            ..Default::default()
        };
        assert!(same_language(&entry(Some("ko")), Some("ko")));
        assert!(!same_language(&entry(Some("en")), Some("ko")));
        assert!(same_language(&entry(None), Some("ko")));
        assert!(same_language(&entry(Some("en")), None));
    }
}
