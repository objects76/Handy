//! Writes spoken Korean numbers as digits: "세시 삼십분" becomes "3시 30분".
//!
//! Many short number words are also everyday words: 이 is "two" and "this", 일
//! is "one", "day" and "work", and 구분 is "nine minutes" or "distinction". So a
//! number changes only in front of a unit, and the short ones only where
//! nothing else is meant. Whatever is unclear stays as it was heard.

use super::spelling_match::is_ending;

/// A number read from the start of some text.
#[derive(Debug, Clone, PartialEq)]
struct Number {
    value: u64,
    /// Digits after the decimal point.
    decimals: String,
    /// Bytes it takes up.
    len: usize,
    syllables: usize,
}

impl Number {
    /// 십, 백, 천, 만 on their own.
    fn is_lone_scale(&self) -> bool {
        self.syllables == 1 && self.value >= 10
    }

    /// "2027", "5천" or "12만 5천".
    fn write(&self) -> String {
        const SCALES: [(u64, &str); 3] = [
            (1_000_000_000_000, "조"),
            (100_000_000, "억"),
            (10_000, "만"),
        ];
        if !self.decimals.is_empty() {
            return format!("{}.{}", self.value, self.decimals);
        }
        let mut rest = self.value;
        let mut parts = Vec::new();
        for (scale, name) in SCALES {
            if rest >= scale {
                parts.push(format!("{}{name}", rest / scale));
                rest %= scale;
            }
        }
        if rest >= 1000 && rest.is_multiple_of(1000) {
            parts.push(format!("{}천", rest / 1000));
        } else if rest > 0 {
            parts.push(rest.to_string());
        }
        parts.join(" ")
    }
}

fn sino_digit(c: char) -> Option<u64> {
    "일이삼사오육칠팔구"
        .chars()
        .position(|digit| digit == c)
        .map(|at| at as u64 + 1)
}

/// Every Sino-Korean number (일, 이, 삼) that `text` starts with, longest first.
/// Each could be the right one: 이십일 is 21, or 20 before 일 (day).
fn sino_numbers(text: &str) -> Vec<Number> {
    let mut found = Vec::new();
    // "영 점 오"
    if let Some(after) = text.strip_prefix(['영', '공']) {
        let zero = text.len() - after.len();
        found.extend(decimals(after).map(|(digits, more)| Number {
            value: 0,
            syllables: 2 + digits.len(),
            decimals: digits,
            len: zero + more,
        }));
    }
    let (mut total, mut section, mut digit) = (0, 0, None);
    let (mut last_small, mut last_big) = (u64::MAX, u64::MAX);
    let mut syllables = 0;
    let mut space_before = false;
    for (at, c) in text.char_indices() {
        if c == ' ' {
            // Spaced after a scale ("십이만 오천") or before one ("이 천").
            let next = text[at + 1..].chars().next();
            let before_scale = next.is_some_and(|c| "십백천만억조".contains(c));
            if space_before || (digit.is_some() && !before_scale) {
                break;
            }
            space_before = true;
            continue;
        }
        let small = match c {
            '십' => 10,
            '백' => 100,
            '천' => 1000,
            _ => 0,
        };
        let big = match c {
            '만' => 10_000,
            '억' => 100_000_000,
            '조' => 1_000_000_000_000,
            _ => 0,
        };
        if let Some(value) = sino_digit(c) {
            if digit.is_some() {
                break;
            }
            digit = Some(value);
        } else if small > 0 && small < last_small {
            section += digit.take().unwrap_or(1) * small;
            last_small = small;
        } else if big > 0 && big < last_big {
            let count = section + digit.take().unwrap_or(0);
            if count == 0 && syllables > 0 {
                break;
            }
            total += count.max(1) * big;
            section = 0;
            last_small = u64::MAX;
            last_big = big;
        } else {
            break;
        }
        syllables += 1;
        space_before = false;
        let value = total + section + digit.unwrap_or(0);
        // "만 이십 세" gives an age, it isn't 10,020.
        if text.starts_with("만 ") && value % 10_000 < 1000 && value > 10_000 {
            continue;
        }
        let len = at + c.len_utf8();
        found.extend(decimals(&text[len..]).map(|(digits, more)| Number {
            value,
            syllables: syllables + 1 + digits.len(),
            decimals: digits,
            len: len + more,
        }));
        found.push(Number {
            value,
            decimals: String::new(),
            len,
            syllables,
        });
    }
    found.sort_by_key(|number| std::cmp::Reverse(number.len));
    found
}

/// The digits after "점", and the bytes both take up.
fn decimals(text: &str) -> Option<(String, usize)> {
    let point = text.trim_start().strip_prefix(['점', '쩜'])?.trim_start();
    let mut digits = String::new();
    let mut len = text.len() - point.len();
    for c in point.chars() {
        let digit = match c {
            '영' | '공' => 0,
            _ => match sino_digit(c) {
                Some(digit) => digit,
                None => break,
            },
        };
        digits.push_str(&digit.to_string());
        len += c.len_utf8();
    }
    (!digits.is_empty()).then_some((digits, len))
}

/// The native number (하나, 둘, 셋) before a noun that `text` starts with.
fn native_number(text: &str) -> Option<Number> {
    const TENS: [(&str, u64); 10] = [
        ("열", 10),
        ("스물", 20),
        ("스무", 20),
        ("서른", 30),
        ("마흔", 40),
        ("쉰", 50),
        ("예순", 60),
        ("일흔", 70),
        ("여든", 80),
        ("아흔", 90),
    ];
    const ONES: [(&str, u64); 9] = [
        ("한", 1),
        ("두", 2),
        ("세", 3),
        ("네", 4),
        ("다섯", 5),
        ("여섯", 6),
        ("일곱", 7),
        ("여덟", 8),
        ("아홉", 9),
    ];
    let prefix = |text: &str, names: &[(&'static str, u64)]| {
        names
            .iter()
            .copied()
            .find(|(name, _)| text.starts_with(name))
    };
    let (tens, ten) = prefix(text, &TENS).unwrap_or_default();
    let after = &text[tens.len()..];
    // "열 두 시"
    let ones_text = if ten > 0 { after.trim_start() } else { after };
    let (ones, one) = prefix(ones_text, &ONES).unwrap_or_default();
    let len = if one > 0 {
        text.len() - ones_text.len() + ones.len()
    } else {
        tens.len()
    };
    (len > 0).then(|| Number {
        value: ten + one,
        decimals: String::new(),
        len,
        syllables: tens.chars().count() + ones.chars().count(),
    })
}

/// Units after a Sino-Korean number, longer before shorter where one starts
/// with the other.
const SINO_UNITS: &[&str] = &[
    "퍼센트포인트",
    "퍼센트",
    "프로",
    "원",
    "달러",
    "유로",
    "학년",
    "년",
    "개월",
    "월",
    "일차",
    "일",
    "주년",
    "주차",
    "주",
    "시간",
    "시",
    "분",
    "초",
    "층",
    "호선",
    "호",
    "번째",
    "번",
    "인분",
    "명",
    "개",
    "대",
    "세",
    "살",
    "회",
    "차례",
    "차",
    "도",
    "점",
    "배",
    "페이지",
    "쪽",
    "장",
    "권",
    "건",
    "킬로미터",
    "킬로그램",
    "킬로바이트",
    "킬로",
    "센티미터",
    "센티",
    "밀리미터",
    "밀리그램",
    "밀리리터",
    "미터",
    "그램",
    "리터",
    "기가바이트",
    "기가",
    "메가바이트",
    "메가",
    "테라바이트",
    "테라",
    "평",
];

/// Units after a native number.
const NATIVE_UNITS: &[&str] = &[
    "시간", "시", "개", "명", "대", "살", "마리", "권", "장", "병", "잔", "건", "번째", "번",
];

/// Units that a single Sino-Korean digit is written right in front of without
/// making another word, as 사회, 오도 or 구호 would.
const JOINED_TO_A_DIGIT: &[&str] = &[
    "퍼센트",
    "프로",
    "학년",
    "년",
    "개월",
    "월",
    "분",
    "층",
    "호선",
    "번",
    "인분",
    "페이지",
    "킬로미터",
    "킬로그램",
    "킬로",
    "센티미터",
    "센티",
    "밀리미터",
    "미터",
    "그램",
    "리터",
];

/// Units that 이 and 일 can only count: 이 분 is "this person".
const CLEAR_AFTER_ONE_AND_TWO: &[&str] = &[
    "퍼센트",
    "프로",
    "학년",
    "개월",
    "층",
    "호선",
    "인분",
    "킬로미터",
    "킬로그램",
    "킬로",
    "센티미터",
    "센티",
    "밀리미터",
];

/// What can follow a unit besides particles and 이다.
const AFTER_UNIT: &[&str] = &[
    "짜리", "어치", "씩", "쯤", "가량", "정도", "이상", "이하", "미만", "간", "전", "후", "뒤",
    "경", "반", "째", "여", "만에", "안에", "내로", "내에", "대",
];

fn may_follow_unit(rest: &str) -> bool {
    is_ending(rest)
        || AFTER_UNIT
            .iter()
            .any(|after| rest.strip_prefix(after).is_some_and(is_ending))
}

/// What stands around a number.
struct Context<'a> {
    /// The word before it, as already written.
    before: &'a str,
    /// Everything after the word with the unit.
    after: &'a str,
}

impl Context<'_> {
    /// Whether the word before is digits and `unit`, as in "3시".
    fn follows(&self, unit: char) -> bool {
        self.before
            .strip_suffix(unit)
            .is_some_and(|number| number.ends_with(|c: char| c.is_ascii_digit()))
    }

    fn next_word(&self) -> &str {
        self.after.split_whitespace().next().unwrap_or_default()
    }

    /// "팔십팔 점 구", but not "팔십 점 이하".
    fn goes_on_with_decimals(&self) -> bool {
        let next = self.next_word();
        next.starts_with(|c| c == '영' || sino_digit(c).is_some()) && !may_follow_unit(next)
    }

    /// Whether the next word is a number and `unit`.
    fn precedes(&self, unit: char) -> bool {
        let after = self.after.trim_start();
        let arabic = after.trim_start_matches(|c: char| c.is_ascii_digit());
        (arabic.len() < after.len() && arabic.starts_with(unit))
            || sino_numbers(after)
                .iter()
                .any(|number| after[number.len..].trim_start().starts_with(unit))
    }
}

fn sino_counts(number: &Number, unit: &str, joined: bool, rest: &str, around: &Context) -> bool {
    // "삼분의 일" is a third, and "일 회의" is about work.
    if matches!(unit, "분" | "회") && rest.starts_with('의') {
        return false;
    }
    // "몇 십 년" and "수 십조 원" are vague; after "점" come decimals.
    if matches!(around.before, "몇" | "수" | "점" | "쩜") {
        return false;
    }
    if !number.decimals.is_empty() {
        return !matches!(unit, "월" | "일" | "시" | "번째" | "학년");
    }
    let percent = matches!(unit, "퍼센트" | "퍼센트포인트" | "프로");
    match unit {
        "월" => {
            return match number.value {
                // Also "carried over".
                2 => around.follows('년') || around.precedes('일'),
                value => value <= 12,
            };
        }
        "일" if around.follows('월') => return number.value <= 31,
        "분" if around.follows('시') => return number.value < 60,
        // "십 일 점 오" and "팔십팔 점 구" go on.
        "일" if around.next_word().starts_with(['점', '쩜']) => return false,
        "점" if around.goes_on_with_decimals() => {
            return false;
        }
        // 일조권 is the right to sunlight.
        "권" if number.value >= 10_000 => return false,
        // 이십일 is 21 as often as the 20th.
        "일" if joined && number.value.is_multiple_of(10) => return false,
        // Up to 12 the hours are native numbers.
        "시" => return (13..=24).contains(&number.value),
        // Those from 1 to 9 as well.
        "시간" | "명" | "개" | "대" | "살" | "장" | "권" | "건" | "번째" if number.value < 10 =>
        {
            return false;
        }
        // "십분 이해합니다": fully.
        "분" if joined && number.value == 10 => {
            let idioms = ["이해", "활용", "발휘", "감안", "고려", "공감"];
            return !idioms.iter().any(|i| around.next_word().starts_with(i));
        }
        _ => {}
    }
    if number.is_lone_scale() {
        // 백 번, 천 원 and 만 명 read well as they are; 만일 means "if".
        return number.value == 10 || (number.value == 100 && percent);
    }
    if number.value >= 10 {
        return true;
    }
    match (number.value, joined) {
        // 일번, but 이번 is "this time".
        (1, _) if unit == "번" => true,
        (1 | 2, true) => CLEAR_AFTER_ONE_AND_TWO.contains(&unit),
        // "이 층" is as likely "this floor".
        (2, false) => percent && unit != "프로",
        (1, false) => CLEAR_AFTER_ONE_AND_TWO.contains(&unit),
        // 사번 is an employee number and 구분 a distinction.
        (4, true) if unit == "번" => false,
        (9, true) if unit == "분" => false,
        (_, true) => JOINED_TO_A_DIGIT.contains(&unit),
        (_, false) => true,
    }
}

fn native_counts(number: &Number, unit: &str, joined: bool, around: &Context) -> bool {
    let time_of_day = ["오전", "오후", "새벽", "아침", "점심", "저녁", "밤", "낮"];
    match (number.value, unit) {
        // "한 시" can be "one poem" or the 한시 of "한시도".
        (1, "시") => {
            time_of_day.contains(&around.before)
                || around.precedes('분')
                || around.next_word().starts_with('반')
        }
        // 한 번, 한 명: more "a" than "one".
        (1, _) => false,
        (value, "시") => value <= 12,
        (value, "번" | "번째") if value < 10 => false,
        // 세대, 열병 and 두건 are words of their own.
        _ if joined && number.syllables == 1 => matches!(unit, "시간" | "개" | "명" | "살"),
        // Opening a sentence, 네 is usually "yes".
        (4, _) if around.before.is_empty() || around.before.ends_with(['.', '?', '!']) => false,
        _ => true,
    }
}

/// Whether `word` is nothing but a number, as in "이 삼 일" or "두 세 개", where
/// two numbers side by side give a range.
fn is_bare_number(word: &str) -> bool {
    const NATIVE: [&str; 2] = ["하나", "둘"];
    !word.is_empty()
        && (NATIVE.contains(&word)
            || native_number(word).is_some_and(|n| n.len == word.len())
            || sino_numbers(word).iter().any(|n| n.len == word.len()))
}

/// The number and unit at the start of `text`: what to write, and the bytes it
/// replaces.
fn number_with_unit(text: &str, before: &str) -> Option<(String, usize)> {
    // June and October aren't written the way 육 and 십 are.
    for (name, month) in [("유월", "6월"), ("시월", "10월")] {
        if let Some(rest) = text.strip_prefix(name) {
            let ending = rest.split(char::is_whitespace).next().unwrap_or_default();
            if may_follow_unit(ending.trim_end_matches(|c: char| !c.is_alphanumeric())) {
                return Some((month.to_string(), name.len()));
            }
        }
    }
    let native = native_number(text).map(|number| (number, true));
    let sino = sino_numbers(text).into_iter().map(|number| (number, false));
    for (number, is_native) in native.into_iter().chain(sino) {
        let after_number = &text[number.len..];
        let unit_text = after_number.strip_prefix(' ').unwrap_or(after_number);
        let joined = unit_text.len() == after_number.len();
        let units = if is_native { NATIVE_UNITS } else { SINO_UNITS };
        for unit in units {
            let Some(rest) = unit_text.strip_prefix(unit) else {
                continue;
            };
            let word_end = rest.find(' ').unwrap_or(rest.len());
            let ending = rest[..word_end].trim_end_matches(|c: char| !c.is_alphanumeric());
            if !may_follow_unit(ending) {
                continue;
            }
            let around = Context {
                before,
                after: &rest[word_end..],
            };
            let counts = if is_native {
                native_counts(&number, unit, joined, &around)
            } else {
                sino_counts(&number, unit, joined, ending, &around)
            };
            if counts {
                let len = text.len() - rest.len();
                return Some((write_with_unit(&number, unit), len));
            }
            // Don't read 시간 as 시.
            break;
        }
    }
    None
}

fn write_with_unit(number: &Number, unit: &str) -> String {
    match unit {
        "년" if (1000..10_000).contains(&number.value) => format!("{}년", number.value),
        "퍼센트" | "프로" => format!("{}%", number.write()),
        "퍼센트포인트" => format!("{}%포인트", number.write()),
        _ => {
            let digits = number.write();
            // "12만 5천 원", but "30분".
            let space = if digits.ends_with(|c: char| c.is_ascii_digit()) {
                ""
            } else {
                " "
            };
            format!("{digits}{space}{unit}")
        }
    }
}

/// Tidies a number that already has digits: "125000원" and "20퍼센트".
fn arabic_with_unit(text: &str) -> Option<(String, usize)> {
    let after = text.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
    let digits = &text[..text.len() - after.len()];
    if !digits.starts_with(|c: char| c.is_ascii_digit()) || digits.ends_with('.') {
        return None;
    }
    let ends_well = |rest: &str| {
        let word = rest.split(' ').next().unwrap_or_default();
        may_follow_unit(word.trim_end_matches(|c: char| !c.is_alphanumeric()))
    };
    for name in ["퍼센트", "프로"] {
        let unit = after.strip_prefix(' ').unwrap_or(after);
        if let Some(rest) = unit.strip_prefix(name).filter(|rest| ends_well(rest)) {
            return Some((format!("{digits}%"), text.len() - rest.len()));
        }
    }
    let rest = after.strip_prefix('원').filter(|rest| ends_well(rest))?;
    let value: u64 = digits.parse().ok().filter(|value| *value >= 10_000)?;
    let number = Number {
        value,
        decimals: String::new(),
        len: digits.len(),
        syllables: 0,
    };
    Some((write_with_unit(&number, "원"), text.len() - rest.len()))
}

/// Writes the Korean numbers in `text` that count something as digits.
pub fn write_korean_numbers(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let word_len = rest.find(char::is_whitespace).unwrap_or(rest.len());
        // Opening quotes and brackets.
        let open = rest[..word_len]
            .find(char::is_alphanumeric)
            .unwrap_or(word_len);
        let word = &rest[open..];
        let before = result.split_whitespace().next_back().unwrap_or_default();
        let found = if open == word_len {
            None
        } else {
            arabic_with_unit(word)
                .or_else(|| number_with_unit(word, before))
                .filter(|(written, _)| match before {
                    // "만 20세"
                    "만" => written.ends_with(['세', '살']),
                    // The second half of a range.
                    _ => !is_bare_number(before),
                })
        };
        let used = match found {
            Some((written, len)) => {
                result.push_str(&rest[..open]);
                result.push_str(&written);
                open + len
            }
            None => 0,
        };
        // The rest of the word, and the space after it.
        let tail = &rest[used..];
        let end = tail.find(char::is_whitespace).unwrap_or(tail.len());
        let space = tail[end..]
            .find(|c: char| !c.is_whitespace())
            .unwrap_or(tail.len() - end);
        result.push_str(&tail[..end + space]);
        at += used + end + space;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::write_korean_numbers as write;

    fn assert_all(cases: &[(&str, &str)]) {
        for (text, expected) in cases {
            assert_eq!(write(text), *expected, "{text}");
        }
    }

    #[test]
    fn times_and_dates() {
        assert_all(&[
            (
                "회의는 오후 세시 삼십분에 시작합니다.",
                "회의는 오후 3시 30분에 시작합니다.",
            ),
            ("오전 열한 시 오 분 전", "오전 11시 5분 전"),
            ("열두시 반에 봐요", "12시 반에 봐요"),
            ("오후 한 시에 만나요", "오후 1시에 만나요"),
            ("한 시 이 분에", "1시 2분에"),
            (
                "다음 마감일은 이천이십칠년 일월 십오일입니다.",
                "다음 마감일은 2027년 1월 15일입니다.",
            ),
            ("이천 이십칠 년 이월 이십일에", "2027년 2월 20일에"),
            ("시월 이십일일까지", "10월 21일까지"),
            ("유월 육일", "6월 6일"),
            ("이십사시간 안에", "24시간 안에"),
            ("삼 일 동안", "3일 동안"),
            ("삼십 일 동안", "30일 동안"),
        ]);
    }

    #[test]
    fn money_and_measures() {
        assert_all(&[
            (
                "총 금액은 십이만 오천 원이고 할인율은 이십 퍼센트입니다.",
                "총 금액은 12만 5천 원이고 할인율은 20%입니다.",
            ),
            (
                "총 금액은 125000원이고 할인율은 20퍼센트입니다.",
                "총 금액은 12만 5천 원이고 할인율은 20%입니다.",
            ),
            ("십이만오천원이고", "12만 5천 원이고"),
            ("천오백 원", "1500원"),
            ("삼 점 오 퍼센트", "3.5%"),
            ("영하 십이 도", "영하 12도"),
            ("영 점 오 퍼센트", "0.5%"),
            ("팔십 점 이하는", "80점 이하는"),
            ("구십팔만 팔천구백 원", "98만 8900원"),
            ("십 이 만 팔천 원짜리", "12만 8천 원짜리"),
            ("이천칠백육십 억원의 적자", "2760억 원의 적자"),
            ("백 퍼센트 맞아요", "100% 맞아요"),
            ("삼백이 호로 오세요", "302호로 오세요"),
        ]);
    }

    #[test]
    fn counted_things() {
        assert_all(&[
            (
                "서버 스물네 대 중에서 일곱 대를 먼저 교체했습니다.",
                "서버 24대 중에서 7대를 먼저 교체했습니다.",
            ),
            ("서버 스물네대 중에서 일곱대를", "서버 24대 중에서 7대를"),
            ("(두 명이) 왔다", "(2명이) 왔다"),
            ("열두 번째 줄", "12번째 줄"),
        ]);
    }

    #[test]
    fn everyday_words_stay() {
        for text in [
            "이 분이 이번 일 때문에 오셨어요.",
            "한 번 더 해 주세요.",
            "일부 사람들은 사회 구분이 어렵다고 합니다.",
            "한시도 잊지 않았다",
            "세대가 다르다",
            "만일 비가 오면",
            "천만에요",
            "이천에서 만나요",
            "일주일만 기다려 주세요",
            "오늘 일 회의에서 말한 대로",
            "전체의 삼분의 일",
            "두세 개만 주세요",
            "이 삼 일 걸려요",
            "두 세 개",
            "네 시간 되시면 연락 주세요",
            "이 시간에는 사원이 없어요",
            "십분 이해합니다",
            "사기가 떨어졌다",
            "이 층에는 이 페이지가 없어요",
            "세 가지 방법",
            "만 원만 주세요",
            "하나 둘 셋",
            "몇 십년 동안",
            "수 십조 원이",
            "일조권 침해",
            "이 프로에 대해",
            "라디오 팔십팔 점 구에다가",
            "이월된 예산",
            "hello 3 times",
            "",
        ] {
            assert_eq!(write(text), text);
        }
        assert_eq!(write("만 이십 세 이상"), "만 20세 이상");
    }

    #[test]
    fn spacing_and_line_breaks_are_kept() {
        assert_eq!(write("첫 줄\n세  시 세 시"), "첫 줄\n세  시 3시");
    }
}
