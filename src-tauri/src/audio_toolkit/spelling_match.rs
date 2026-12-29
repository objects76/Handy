//! Custom words as they come out in Hangul.
//!
//! Korean speech recognition writes English terms the way they sound, often
//! slightly wrong: "Docker" comes back as "도커" or "다커". The fuzzy matcher in
//! [`super::text`] compares ASCII spellings and can't reach those, so a custom
//! word can list the spellings to look for: `Docker = 도커, 다커`. Those of common
//! terms (`term_spellings.txt`) and of acronyms read letter by letter are known.
//!
//! Hangul is compared letter by letter (jamo) with similar sounds costing less.
//! Short spellings sit one letter away from everyday words, so those are
//! replaced only on an exact match.

use once_cell::sync::Lazy;
use std::collections::HashMap;

/// How common English terms sound, by the lowercase term.
static TERM_SPELLINGS: Lazy<HashMap<&str, Vec<&str>>> = Lazy::new(|| {
    include_str!("term_spellings.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(parse_custom_word)
        .collect()
});

/// The names of the letters A to Z in Hangul, the usual one first.
const LETTER_NAMES: [&[&str]; 26] = [
    &["에이"],
    &["비"],
    &["씨", "시"],
    &["디"],
    &["이"],
    &["에프"],
    &["지", "쥐"],
    &["에이치", "에이취"],
    &["아이"],
    &["제이"],
    &["케이"],
    &["엘"],
    &["엠"],
    &["엔"],
    &["오"],
    &["피"],
    &["큐"],
    &["알", "아르"],
    &["에스"],
    &["티"],
    &["유"],
    &["브이", "비"],
    &["더블유"],
    &["엑스"],
    &["와이"],
    &["제트", "지"],
];

/// The most letters an acronym is read out with.
const MAX_ACRONYM_LEN: usize = 6;

/// Everyday words that two letters read out can sound like: "GC" is 지시, an order.
const NOT_ACRONYMS: &[&str] = &["지시", "지지", "비지", "피지", "비시", "시시", "비비"];

/// A spelling with fewer letters than this is replaced only on an exact match.
const MIN_FUZZY_LETTERS: usize = 8;

/// Particles that can follow a term, alone or in a row: 에서도, 까지는.
const PARTICLES: &[&str] = &[
    "을",
    "를",
    "이",
    "가",
    "은",
    "는",
    "과",
    "와",
    "으로",
    "로",
    "에",
    "에서",
    "에게",
    "한테",
    "의",
    "도",
    "만",
    "부터",
    "까지",
    "보다",
    "처럼",
    "마다",
    "밖에",
    "조차",
    "마저",
    "이랑",
    "랑",
    "이나",
    "나",
    "이든",
    "든",
    "용",
    "들",
    "에다",
    "에다가",
];

/// Korean stacks no more than a few. The limit also bounds the work: "이나" reads
/// as one particle or two, so a long repetition has countless splits.
const MAX_PARTICLES: usize = 3;

/// How 하다, 되다, 시키다 and 이다 begin when they follow a noun: 푸시했어요,
/// 배포된, 도커인데. The conjugation after them is not checked. 인 and 일 alone
/// are left out, or 로그인 would read as 로그 + 인.
const VERB_STARTS: &[&str] = &[
    "하",
    "한",
    "할",
    "함",
    "합",
    "해",
    "했",
    "되",
    "된",
    "될",
    "됨",
    "됩",
    "돼",
    "됐",
    "시키",
    "시켜",
    "시켰",
    "시킨",
    "시킬",
    "인데",
    "인지",
    "인가",
    "이에요",
    "예요",
    "이었",
    "였",
    "이라",
    "이니",
    "이면",
    "이며",
    "이고",
    "이지",
    "이죠",
    "이야",
    "입니",
    "라고",
    "라는",
    "라서",
    "라면",
    "니까",
    "지만",
    "죠",
];

/// Whether `text`, the rest of a word after a term, is something Korean
/// attaches to a noun rather than part of a longer word.
pub(super) fn is_ending(text: &str) -> bool {
    // 요 makes any of them polite: 도커는요, 도커요.
    let text = text.strip_suffix('요').unwrap_or(text);
    text.is_empty()
        || VERB_STARTS.iter().any(|v| text.starts_with(v))
        || is_particles(text, MAX_PARTICLES)
}

fn is_particles(text: &str, most: usize) -> bool {
    most > 0
        && PARTICLES.iter().any(|p| {
            text.strip_prefix(p)
                .is_some_and(|rest| rest.is_empty() || is_particles(rest, most - 1))
        })
}

/// Splits a custom word entry into the term to write and the spellings to look
/// for. An entry without spellings is just the term.
pub fn parse_custom_word(entry: &str) -> (&str, Vec<&str>) {
    if let Some((term, spellings)) = entry.split_once('=') {
        let term = term.trim();
        let spellings: Vec<&str> = spellings
            .split(',')
            .map(str::trim)
            .filter(|spelling| spelling.chars().any(char::is_alphanumeric))
            .collect();
        if !term.is_empty() && !spellings.is_empty() {
            return (term, spellings);
        }
    }
    (entry, Vec::new())
}

/// How an acronym sounds read letter by letter: "API" is 에이피아이. Empty for
/// other terms, and for ones that read as an everyday word ("EO", 이오).
fn acronym_spellings(term: &str) -> Vec<String> {
    let len = term.len();
    if !(2..=MAX_ACRONYM_LEN).contains(&len) || !term.bytes().all(|b| b.is_ascii_uppercase()) {
        return Vec::new();
    }
    let names = term.bytes().map(|b| LETTER_NAMES[usize::from(b - b'A')]);
    let mut spellings = every_way(names, "");
    spellings.retain(|spelling| {
        let sounded = letters(spelling);
        let silent = sounded.iter().filter(|&&l| l == SILENT_INITIAL).count();
        let long_enough = spelling.chars().count() > 2 || sounded.len() - silent > 3;
        long_enough && !NOT_ACRONYMS.contains(&spelling.as_str())
    });
    spellings
}

/// How a term from [`TERM_SPELLINGS`], or one made of several, sounds:
/// "pull request" is 풀 리퀘스트.
fn known_spellings(term: &str) -> Vec<String> {
    // Every word multiplies the ways to spell the whole.
    let words: Vec<&str> = term.split([' ', '-']).collect();
    if words.len() > 4 {
        return Vec::new();
    }
    let known: Option<Vec<&[&str]>> = words
        .iter()
        .map(|word| TERM_SPELLINGS.get(word.to_lowercase().as_str()))
        .map(|spellings| spellings.map(Vec::as_slice))
        .collect();
    known.map_or_else(Vec::new, |known| every_way(known, " "))
}

/// Every way to write one of each of `parts` in a row.
fn every_way<'a>(parts: impl IntoIterator<Item = &'a [&'a str]>, separator: &str) -> Vec<String> {
    parts
        .into_iter()
        .map(|part| part.iter().map(|s| s.to_string()).collect::<Vec<_>>())
        .reduce(|starts, part| {
            starts
                .iter()
                .flat_map(|start| part.iter().map(move |s| format!("{start}{separator}{s}")))
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Letter {
    Initial(u8),
    Vowel(u8),
    Final(u8),
    Other(char),
}

const SILENT_INITIAL: Letter = Letter::Initial(11);
const INITIAL_H: Letter = Letter::Initial(18);
const FINAL_S: Letter = Letter::Final(19);

pub(super) fn is_hangul_syllable(c: char) -> bool {
    ('가'..='힣').contains(&c)
}

/// The number of the final consonant of a Hangul syllable, 0 for none.
pub fn final_consonant(c: char) -> Option<u32> {
    is_hangul_syllable(c).then(|| (c as u32 - '가' as u32) % 28)
}

/// The letters of `text`, ignoring case, spaces and punctuation.
fn letters(text: &str) -> Vec<Letter> {
    let mut result = Vec::new();
    for c in text.chars().filter(|c| c.is_alphanumeric()) {
        if is_hangul_syllable(c) {
            let index = c as u32 - '가' as u32;
            result.push(Letter::Initial((index / 588) as u8));
            result.push(Letter::Vowel((index % 588 / 28) as u8));
            if !index.is_multiple_of(28) {
                result.push(Letter::Final((index % 28) as u8));
            }
        } else {
            result.extend(c.to_lowercase().map(Letter::Other));
        }
    }
    result
}

/// `letters` as they are spoken: a final consonant moves over to a syllable that
/// opens with the silent ㅇ, so 일안 is 이란.
fn as_spoken(letters: &[Letter]) -> Vec<Letter> {
    /// The initial for each final consonant; 0 where none moves whole.
    const INITIALS: [u8; 28] = [
        0, 0, 1, 0, 2, 0, 0, 3, 5, 0, 0, 0, 0, 0, 0, 0, 6, 7, 0, 9, 10, 0, 12, 14, 15, 16, 17, 0,
    ];
    let mut spoken: Vec<Letter> = Vec::with_capacity(letters.len());
    for &letter in letters {
        if letter == SILENT_INITIAL {
            if let Some(&Letter::Final(last)) = spoken.last() {
                let initial = INITIALS[usize::from(last)];
                if initial > 0 || last == 1 {
                    spoken.pop();
                    spoken.push(Letter::Initial(initial));
                    continue;
                }
            }
        }
        spoken.push(letter);
    }
    spoken
}

/// Groups consonants that are easily heard as each other, whether they open or
/// close the syllable: ㄱ ㄷ ㅂ ㅅ/ㅈ ㄴ/ㅁ/ㅇ ㄹ ㅎ.
fn consonant_group(letter: Letter) -> Option<u8> {
    let group = match letter {
        Letter::Initial(0 | 1 | 15) | Letter::Final(1..=3 | 24) => 1,
        Letter::Initial(3 | 4 | 16) | Letter::Final(7 | 25) => 2,
        Letter::Initial(7 | 8 | 17) | Letter::Final(17 | 18 | 26) => 3,
        Letter::Initial(9 | 10 | 12..=14) | Letter::Final(19 | 20 | 22 | 23) => 4,
        Letter::Initial(2 | 6) | Letter::Final(4 | 16 | 21) => 5,
        Letter::Initial(5) | Letter::Final(8) => 6,
        Letter::Initial(18) | Letter::Final(27) => 7,
        _ => return None,
    };
    Some(group)
}

/// Vowels that sound the same to most speakers: ㅐ/ㅔ, ㅒ/ㅖ, ㅙ/ㅚ/ㅞ.
const SAME_VOWELS: &[&[u8]] = &[&[1, 5], &[3, 7], &[10, 11, 15]];

/// Vowel pairs that are close: ㅗㅜ ㅗㅓ ㅓㅏ ㅓㅡ ㅜㅡ ㅡㅣ ㅏㅐ ㅣㅔ ㅢㅣ ㅏㅑ ㅓㅕ ㅗㅛ ㅜㅠ ㅐㅒ ㅔㅖ.
const CLOSE_VOWELS: &[&[u8]] = &[
    &[8, 13],
    &[8, 4],
    &[4, 0],
    &[4, 18],
    &[13, 18],
    &[18, 20],
    &[0, 1],
    &[20, 5],
    &[19, 20],
    &[0, 2],
    &[4, 6],
    &[8, 12],
    &[13, 17],
    &[1, 3],
    &[5, 7],
];

fn substitution_cost(a: Letter, b: Letter) -> f64 {
    if a == b {
        return 0.0;
    }
    if let (Letter::Vowel(a), Letter::Vowel(b)) = (a, b) {
        let paired = |groups: &[&[u8]]| groups.iter().any(|g| g.contains(&a) && g.contains(&b));
        return if paired(SAME_VOWELS) {
            0.1
        } else if paired(CLOSE_VOWELS) {
            0.4
        } else {
            0.7
        };
    }
    // ㅎ between vowels is barely heard: 테헤란 / 테에란.
    if matches!(
        (a, b),
        (INITIAL_H, SILENT_INITIAL) | (SILENT_INITIAL, INITIAL_H)
    ) {
        return 0.4;
    }
    match (consonant_group(a), consonant_group(b)) {
        (Some(a), Some(b)) if a == b => 0.4,
        _ => 1.0,
    }
}

/// An initial ㅇ is silent and an initial ㅎ nearly so, and a final ㅅ comes and
/// goes in loanwords ("레잇" / "레이트").
fn gap_cost(letter: Letter) -> f64 {
    if matches!(letter, SILENT_INITIAL | INITIAL_H | FINAL_S) {
        0.5
    } else {
        1.0
    }
}

/// Weighted edit distance divided by the longer length.
fn distance(a: &[Letter], b: &[Letter]) -> f64 {
    let mut row = vec![0.0; b.len() + 1];
    for (j, &y) in b.iter().enumerate() {
        row[j + 1] = row[j] + gap_cost(y);
    }
    for &x in a {
        let mut diagonal = row[0];
        row[0] += gap_cost(x);
        for (j, &y) in b.iter().enumerate() {
            let cost = (diagonal + substitution_cost(x, y))
                .min(row[j + 1] + gap_cost(x))
                .min(row[j] + gap_cost(y));
            diagonal = std::mem::replace(&mut row[j + 1], cost);
        }
    }
    row[b.len()] / a.len().max(b.len()).max(1) as f64
}

struct Spelling<'a> {
    term: &'a str,
    letters: Vec<Letter>,
    spoken: Vec<Letter>,
    /// The most words it may be split into.
    words: usize,
    /// Whether a near miss counts.
    fuzzy: bool,
    /// Whether this is the term in Latin letters, looked for only to give it
    /// the particle that fits its sound: "rate을" is "rate를".
    is_term: bool,
    /// The final consonant it ends in (0 for none), or `None` when it doesn't
    /// end in Hangul. Decides which form of a particle follows.
    final_consonant: Option<u32>,
}

impl<'a> Spelling<'a> {
    fn new(term: &'a str, spelling: &str) -> Self {
        let letters = letters(spelling);
        let fuzzy = letters.len() >= MIN_FUZZY_LETTERS;
        Self {
            term,
            spoken: as_spoken(&letters),
            // A long spelling may be split into one more word than it was listed with.
            words: spelling.split_whitespace().count() + usize::from(fuzzy),
            letters,
            fuzzy,
            is_term: false,
            final_consonant: spelling.chars().last().and_then(final_consonant),
        }
    }

    /// An acronym read out letter by letter, which may come out as a word for
    /// each. One letter off is another acronym, so only exact matches count.
    fn of_acronym(term: &'a str, spelling: &str) -> Self {
        Self {
            // Two letters may be two words: 아이 피 is a child's blood, not "IP".
            words: if term.len() > 2 { term.len() } else { 1 },
            fuzzy: false,
            ..Self::new(term, spelling)
        }
    }

    /// The term as it is written, ending in the sound `spelling` ends in.
    fn of_term(term: &'a str, spelling: &str) -> Self {
        Self {
            letters: letters(term),
            words: term.split_whitespace().count(),
            fuzzy: false,
            is_term: true,
            ..Self::new(term, spelling)
        }
    }

    /// How far `candidate`, written as `words` words, is from this spelling;
    /// `None` when it isn't a match.
    fn score(&self, candidate: &[Letter], words: usize, threshold: Option<f64>) -> Option<f64> {
        if words > self.words {
            return None;
        }
        if candidate == self.letters {
            return Some(0.0);
        }
        let threshold = threshold.filter(|_| self.fuzzy)?;
        // Each letter one side lacks costs at least half: skip the hopeless ones.
        let (a, b) = (candidate.len(), self.letters.len());
        if a.abs_diff(b) as f64 * 0.5 >= threshold * a.max(b) as f64 {
            return None;
        }
        let score = distance(&as_spoken(candidate), &self.spoken);
        (score < threshold).then_some(score)
    }

    /// The form of `particle` that follows this spelling: "파이프라인을" but "레이트를".
    fn particle<'t>(&self, particle: &'t str) -> &'t str {
        let Some(consonant) = self.final_consonant else {
            return particle;
        };
        let (closed, open) = match particle {
            "을" | "를" => ("을", "를"),
            "이" | "가" => ("이", "가"),
            "은" | "는" => ("은", "는"),
            "과" | "와" => ("과", "와"),
            // ㄹ takes 로 as an open syllable does.
            "으로" | "로" if consonant == 8 => return "로",
            "으로" | "로" => ("으로", "로"),
            _ => return particle,
        };
        if consonant == 0 {
            open
        } else {
            closed
        }
    }
}

/// Replaces the spellings of custom words, listed or known, and near misses of longer
/// ones, with the term. A term that is itself Hangul, such as a name, is looked
/// for as it is written, and one in Latin letters only gets the right particle.
///
/// `threshold` is the highest score a near miss may have; `None` replaces exact
/// matches only.
pub fn apply_spellings(text: &str, custom_words: &[String], threshold: Option<f64>) -> String {
    let entries: Vec<_> = custom_words.iter().map(|e| parse_custom_word(e)).collect();
    let mut spellings = Vec::new();
    for (term, listed) in &entries {
        if term.chars().any(is_hangul_syllable) {
            spellings.push(Spelling::new(term, term));
        }
        spellings.extend(listed.iter().map(|s| Spelling::new(term, s)));
    }
    // After every listed one, which win when a word could be either.
    for (term, listed) in &entries {
        let known = known_spellings(term);
        let read_out = acronym_spellings(term);
        let sound = listed
            .first()
            .copied()
            .or(known.first().map(String::as_str))
            .or(read_out.first().map(String::as_str));
        if let Some(sound) = sound.filter(|_| term.is_ascii()) {
            spellings.push(Spelling::of_term(term, sound));
        }
        spellings.extend(known.iter().map(|s| Spelling::new(term, s)));
        spellings.extend(read_out.iter().map(|s| Spelling::of_acronym(term, s)));
    }
    if spellings.is_empty() {
        return text.to_string();
    }

    let words: Vec<&str> = text.split_whitespace().collect();
    // Where each word starts, so everything outside a match, line breaks
    // included, is copied as it was.
    let start = |word: &str| word.as_ptr() as usize - text.as_ptr() as usize;
    let mut result = String::with_capacity(text.len());
    let mut copied = 0;
    let mut i = 0;
    while i < words.len() {
        // A near miss can take in the word in front of a term ("그 파이프라인").
        // Leave that word alone when a closer match starts right after it.
        let found = best_match(&words[i..], &spellings, threshold).filter(|found| {
            (i + 1..i + found.words).all(|next| {
                best_match(&words[next..], &spellings, threshold)
                    .is_none_or(|later| later.score >= found.score)
            })
        });
        let Some(found) = found else {
            i += 1;
            continue;
        };
        result.push_str(&text[copied..start(words[i])]);
        result.push_str(&found.replacement);
        i += found.words;
        copied = start(words[i - 1]) + words[i - 1].len();
    }
    result.push_str(&text[copied..]);
    result
}

struct Match {
    score: f64,
    /// How many words it takes up.
    words: usize,
    /// What to write instead, with punctuation and particle kept.
    replacement: String,
}

/// The closest spelling at the start of `words`. Of equally close ones the
/// longest wins, so "배치 사이즈" isn't read as "배치".
fn best_match(words: &[&str], spellings: &[Spelling], threshold: Option<f64>) -> Option<Match> {
    let is_mark = |c: char| !c.is_alphanumeric();
    let longest = spellings.iter().map(|s| s.words).max().unwrap_or(1);
    let first = words[0].trim_start_matches(is_mark);
    let prefix = &words[0][..words[0].len() - first.len()];

    let mut best: Option<Match> = None;
    for count in 1..=longest.min(words.len()) {
        // Don't join words across punctuation.
        if count > 1
            && (words[count - 2].ends_with(is_mark) || words[count - 1].starts_with(is_mark))
        {
            break;
        }
        let last = if count == 1 { first } else { words[count - 1] };
        let core = last.trim_end_matches(is_mark);
        let suffix = &last[core.len()..];
        let leading = letters(&words[..count - 1].concat());
        // Longest term first, so an equally close match keeps the shorter ending.
        let ends = core.char_indices().map(|(at, c)| at + c.len_utf8()).rev();
        for (stem, ending) in ends.map(|at| core.split_at(at)) {
            if !is_ending(ending) {
                continue;
            }
            let candidate = [leading.as_slice(), &letters(stem)].concat();
            for spelling in spellings {
                let Some(score) = spelling.score(&candidate, count, threshold) else {
                    continue;
                };
                if best.as_ref().is_none_or(|best| {
                    score < best.score || (score == best.score && count > best.words)
                }) {
                    let ending = spelling.particle(ending);
                    let written = if spelling.is_term {
                        // `words[0]` still has the opening punctuation.
                        let written = [&words[..count - 1], &[stem]].concat().join(" ");
                        written.trim_start_matches(is_mark).to_string()
                    } else {
                        spelling.term.to_string()
                    };
                    let replacement = format!("{prefix}{written}{ending}{suffix}");
                    best = Some(Match {
                        score,
                        words: count,
                        replacement,
                    });
                }
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fix(text: &str, entries: &[&str]) -> String {
        let entries: Vec<String> = entries.iter().map(|e| e.to_string()).collect();
        apply_spellings(text, &entries, Some(0.18))
    }

    #[test]
    fn entries_split_into_term_and_spellings() {
        assert_eq!(
            parse_custom_word("Docker = 도커, 다커"),
            ("Docker", vec!["도커", "다커"])
        );
        assert_eq!(
            parse_custom_word("pull request=풀 리퀘스트,"),
            ("pull request", vec!["풀 리퀘스트"])
        );
        // Not a term with spellings: kept as written.
        for entry in ["Docker", "=", "Docker =", "= 도커", "a = ,"] {
            assert_eq!(parse_custom_word(entry), (entry, vec![]));
        }
    }

    #[test]
    fn every_listed_spelling_becomes_the_term() {
        let words = ["Docker = 도커, 다커"];
        assert_eq!(fix("도커 이미지를 빌드", &words), "Docker 이미지를 빌드");
        assert_eq!(fix("다커 이미지를 빌드", &words), "Docker 이미지를 빌드");
        assert_eq!(fix("(다커를) 켰어요.", &words), "(Docker를) 켰어요.");
    }

    #[test]
    fn endings_after_a_spelling_are_kept() {
        let words = ["Docker = 도커", "push = 푸시", "log = 로그", "Jira = 지라"];
        for (text, expected) in [
            ("푸시했어요", "push했어요"),
            ("푸시하고", "push하고"),
            ("도커인데", "Docker인데"),
            ("도커에서도", "Docker에서도"),
            ("도커까지는요", "Docker까지는요"),
            ("도커스럽게", "도커스럽게"),
            ("도커입니다.", "Docker입니다."),
        ] {
            assert_eq!(fix(text, &words), expected);
        }
        // Longer words that only start like a spelling.
        for text in ["로그인을", "푸시킨의", "의무를 지라고"] {
            assert_eq!(fix(text, &words), text);
        }
    }

    #[test]
    fn common_terms_and_acronyms_need_no_listed_spelling() {
        let words = ["Docker", "API", "GPU", "pull request", "learning rate"];
        for (text, expected) in [
            ("다커 이미지를", "Docker 이미지를"),
            ("에이피아이 서버", "API 서버"),
            ("에이 피 아이를", "API를"),
            ("지피유가", "GPU가"),
            // Another acronym.
            ("씨피유가", "씨피유가"),
            ("풀 리퀘스트를 올렸다", "pull request를 올렸다"),
            ("(러닝 레이스를)", "(learning rate를)"),
        ] {
            assert_eq!(fix(text, &words), expected);
        }
        // Not registered, or the everyday word 이오.
        assert_eq!(fix("파이썬 이오", &["Docker", "EO"]), "파이썬 이오");
        assert_eq!(
            fix("지시를 아이 피가 지씨를 아이피가", &["GC", "IP"]),
            "지시를 아이 피가 GC를 IP가"
        );
        // Punctuation that belongs to a term stays.
        assert_eq!(fix("(닷넷을)", &[".NET = 닷넷"]), "(.NET을)");
        // A listed spelling wins over a known one.
        assert_eq!(fix("도커", &["Docker", "Dockr = 도커"]), "Dockr");
    }

    #[test]
    fn a_term_in_latin_letters_gets_its_particle() {
        let words = ["learning rate", "API", "Docker = 도커"];
        for (text, expected) in [
            ("(Learning rate을 낮추니", "(Learning rate를 낮추니"),
            ("API은 Docker과", "API는 Docker와"),
            ("Docker는 API로", "Docker는 API로"),
        ] {
            assert_eq!(fix(text, &words), expected);
        }
    }

    #[test]
    fn weak_sounds_and_moved_consonants_are_close() {
        for text in ["테일안로에", "태일안로에", "테이란로에"] {
            assert_eq!(fix(text, &["테헤란로"]), "테헤란로에");
        }
    }

    #[test]
    fn every_known_spelling_is_hangul() {
        for (term, spellings) in TERM_SPELLINGS.iter() {
            assert_eq!(*term, term.to_lowercase());
            assert!(!spellings.is_empty(), "{term}");
            for spelling in spellings {
                assert!(spelling.chars().all(is_hangul_syllable), "{spelling}");
            }
        }
    }

    #[test]
    fn repeated_particles_are_not_an_ending() {
        // Took seconds when every way to split it was tried.
        let text = format!("도커{}끝", "이나".repeat(100));
        assert_eq!(fix(&text, &["Docker = 도커"]), text);
    }

    #[test]
    fn short_spellings_need_an_exact_match() {
        let words = ["Docker = 도커", "push = 푸시"];
        for text in ["닥터 이미지", "도쿄에 갔다", "표시를 무시했다"] {
            assert_eq!(fix(text, &words), text);
        }
        assert_eq!(
            fix("푸시하고 도커로 실행", &words),
            "push하고 Docker로 실행"
        );
    }

    #[test]
    fn long_spellings_match_near_misses() {
        let words = [
            "learning rate = 러닝 레이트",
            "validation loss = 밸리데이션 로스",
        ];
        assert_eq!(
            fix(
                "러닝 레이스를 낮추니까 벨리데이션 로스가 내려갑니다.",
                &words
            ),
            "learning rate를 낮추니까 validation loss가 내려갑니다."
        );
        // The particle follows the spelling, not what was heard.
        assert_eq!(
            fix("파이프라이를 고쳤다", &["pipeline = 파이프라인"]),
            "pipeline을 고쳤다"
        );
        assert_eq!(fix("러닝, 레이트", &words), "러닝, 레이트");
    }

    #[test]
    fn neighbouring_words_are_kept() {
        let words = ["pipeline = 파이프라인", "learning rate = 러닝 레이트"];
        assert_eq!(
            fix("그 파이프라인을 고쳤다", &words),
            "그 pipeline을 고쳤다"
        );
        assert_eq!(
            fix("이 러닝 레이스를 낮춰", &words),
            "이 learning rate를 낮춰"
        );
        assert_eq!(fix("파이프라인 더 줘", &words), "pipeline 더 줘");
    }

    #[test]
    fn the_longer_of_two_exact_matches_wins() {
        let words = ["batch = 배치", "batch size = 배치 사이즈"];
        assert_eq!(fix("배치 사이즈를 줄여", &words), "batch size를 줄여");
        assert_eq!(fix("배치를 줄여", &words), "batch를 줄여");
    }

    #[test]
    fn hangul_terms_are_looked_for_as_written() {
        assert_eq!(fix("박서현 씨가", &["박서연"]), "박서연 씨가");
        // Listing the other name too keeps both apart.
        assert_eq!(fix("박서현 씨가", &["박서연", "박서현"]), "박서현 씨가");
    }

    #[test]
    fn without_a_threshold_only_exact_matches_change() {
        let words = [
            "Docker = 다커".to_string(),
            "learning rate = 러닝 레이트".to_string(),
        ];
        assert_eq!(
            apply_spellings("다커 러닝 레이스 러닝 레이트", &words, None),
            "Docker 러닝 레이스 learning rate"
        );
    }

    #[test]
    fn line_breaks_outside_a_match_are_kept() {
        let words = ["Docker = 도커"];
        assert_eq!(
            fix("첫 문장.\n둘째  문장.", &words),
            "첫 문장.\n둘째  문장."
        );
        assert_eq!(
            fix("첫 문장.\n도커를 켰다.\n끝", &words),
            "첫 문장.\nDocker를 켰다.\n끝"
        );
    }

    #[test]
    fn words_without_spellings_leave_text_alone() {
        assert_eq!(fix("두  칸\n그대로", &["Docker"]), "두  칸\n그대로");
    }
}
