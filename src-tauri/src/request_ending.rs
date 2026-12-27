//! Tells whether dictated text ends in a question or a request, which is when
//! a speaker hands over and waits for an answer.
//!
//! A question mark counts in any language. Models often leave it out, so
//! Korean is also judged by its last words, where the kind of sentence shows.
//! Anything unclear is not a request: the recording then just goes on.

/// Whether `text` ends in a question or a request.
pub fn ends_in_request(text: &str) -> bool {
    let text = text.trim_end_matches(|c: char| {
        c.is_whitespace() || matches!(c, '"' | '\'' | '”' | '’' | ')' | '」' | '』')
    });
    if text.ends_with(['?', '？', '؟']) {
        return true;
    }
    Sentence::last_of(text).is_some_and(|sentence| {
        !sentence.is_greeting_or_filler() && (sentence.is_question() || sentence.is_command())
    })
}

/// Final consonants, as offsets within a Hangul syllable block.
const NIEUN: u32 = 4;
const RIEUL: u32 = 8;
const BIEUP: u32 = 17;
const SSANG_SIOT: u32 = 20;

/// The final consonant of a Hangul syllable, 0 without one.
fn final_consonant(syllable: Option<char>) -> Option<u32> {
    syllable
        .filter(|c| ('가'..='힣').contains(c))
        .map(|c| (c as u32 - '가' as u32) % 28)
}

fn is_one_of(c: Option<char>, chars: &str) -> bool {
    c.is_some_and(|c| chars.contains(c))
}

fn ends_with_any(text: &str, endings: &[&str]) -> bool {
    endings.iter().any(|ending| text.ends_with(ending))
}

/// The last sentence of a text, without punctuation.
struct Sentence {
    words: Vec<String>,
    /// The words without spaces, which models place freely ("해 줘", "해줘").
    joined: String,
}

impl Sentence {
    fn last_of(text: &str) -> Option<Self> {
        let mut words = Vec::new();
        for word in text.split_whitespace().rev() {
            if !words.is_empty() && word.ends_with(['.', '?', '!', '…']) {
                break;
            }
            // "뭐, 그건 돼요": set off by a comma, it is a filler.
            let is_aside = !words.is_empty() && word.ends_with(',');
            let bare: String = word.chars().filter(|c| c.is_alphanumeric()).collect();
            if !bare.is_empty() && !is_aside {
                words.push(bare);
            }
        }
        words.reverse();
        let joined = words.concat();
        (!joined.is_empty()).then_some(Self { words, joined })
    }

    fn last_word(&self) -> &str {
        self.words.last().map_or("", String::as_str)
    }

    /// The syllable before `ending`, or `None` if the sentence ends otherwise.
    fn before(&self, ending: &str) -> Option<char> {
        self.joined.strip_suffix(ending)?.chars().next_back()
    }

    /// Sounds like a question or a request, but more is to come.
    fn is_greeting_or_filler(&self) -> bool {
        ends_with_any(&self.joined, &["안녕하세요", "안녕하십니까", "여보세요"])
            || matches!(self.joined.as_str(), "어라" | "어디보자")
            || matches!(self.last_word(), "무엇인가" | "케냐")
    }

    fn is_question(&self) -> bool {
        self.has_question_ending() || self.has_question_word()
    }

    fn has_question_ending(&self) -> bool {
        const ENDINGS: [&str; 26] = [
            "어때",
            "어때요",
            "어떻지",
            "어떻지요",
            "줄수있어",
            "줄수있어요",
            "줄수있겠어요",
            "어떡하지",
            "어떡하죠",
            "어떡해요",
            "시겠어",
            "시겠어요",
            "실래",
            "실래요",
            "줄래",
            "줄래요",
            "려나",
            "려나요",
            "없니",
            "맞니",
            "뭐니",
            "찮니",
            "떻니",
            "떠니",
            "냐",
            "냐요",
        ];
        let polite = self.joined.strip_suffix('요');
        let plain = polite.unwrap_or(&self.joined);
        let mut syllables = plain.chars().rev();
        let last = syllables.next();
        let before = syllables.next();
        let ending = match last {
            // 할까, 합니까, but not 하니까.
            Some('까') => {
                final_consonant(before) == Some(RIEUL)
                    || (before == Some('니') && final_consonant(syllables.next()) == Some(BIEUP))
            }
            // 인가요, 누군가요, but not 가요. Without 요 it can also be a
            // noun or 언젠가, so only after the common forms.
            Some('가') if polite.is_some() => final_consonant(before) == Some(NIEUN),
            Some('가') => is_one_of(before, "인건는은던한른된"),
            // 있나요, 되나요, but not 만나요, 끝나요, 일어나요.
            Some('나') if polite.is_some() => {
                final_consonant(before) == Some(SSANG_SIOT)
                    || is_one_of(before, "없하되맞많않싶같좋받주보가오쓰르리드두")
            }
            // 되는지요, 될지요.
            Some('지') if polite.is_some() => {
                matches!(final_consonant(before), Some(NIEUN | RIEUL))
            }
            // 했니, but not 하니.
            Some('니') => final_consonant(before) == Some(SSANG_SIOT),
            _ => false,
        };
        ending || ends_with_any(&self.joined, &ENDINGS)
    }

    /// Endings that make a question only together with a word like 왜.
    fn has_question_word(&self) -> bool {
        // 뭐지, 누구예요, 얼마죠.
        const WORDS: [&str; 9] = [
            "뭐", "무엇", "뭔", "누구", "어디", "언제", "얼마", "왜", "며칠",
        ];
        const COPULAS: [&str; 20] = [
            "니",
            "이니",
            "였지",
            "였지요",
            "였죠",
            "였어",
            "였어요",
            "였더라",
            "이었지",
            "야",
            "이야",
            "예요",
            "에요",
            "이에요",
            "지",
            "이지",
            "죠",
            "이죠",
            "지요",
            "이지요",
        ];
        let asks_what = COPULAS.iter().any(|copula| {
            self.joined
                .strip_suffix(copula)
                .is_some_and(|rest| ends_with_any(rest, &WORDS))
        });
        if asks_what || self.last_word() == "왜요" {
            return true;
        }

        // An embedded question: 왜 그런지 모르겠어요.
        let embeds = self.words.iter().any(|word| {
            word.rsplit_once('지').is_some_and(|(before, _)| {
                matches!(
                    final_consonant(before.chars().next_back()),
                    Some(NIEUN | RIEUL)
                )
            })
        });
        if embeds {
            return false;
        }
        let near_end = |questions: &[&str]| {
            self.words
                .iter()
                .rev()
                .take(4)
                .any(|word| questions.contains(&word.as_str()))
        };

        // 무슨 뜻이야, 어떻게 하지, 몇 시죠.
        let before = self.joined.strip_suffix('지').map(|r| r.chars().last());
        let wonders = ends_with_any(
            &self.joined,
            &["예요", "에요", "죠", "지요", "니", "했더라", "였더라"],
        ) || before.is_some_and(|c| {
            final_consonant(c) == Some(SSANG_SIOT) || is_one_of(c, "하되없맞이거가오보않렇좋같")
        }) || ["있나", "했나", "됐나", "없나", "하나", "되나"]
            .iter()
            .any(|ending| self.joined.ends_with(ending))
            // 몇 개야, but not 어떻게 해야.
            || self.before("야").is_some_and(|c| !"해어아여려".contains(c));
        if wonders
            && !self.last_word().ends_with("페이지")
            && near_end(&[
                "왜",
                "어떻게",
                "무슨",
                "어떤",
                "어느",
                "누가",
                "누구",
                "누굴",
                "어디",
                "어디서",
                "어디에",
                "어디로",
                "뭘",
                "뭐가",
                "무엇을",
                "무엇이",
                "언제",
                "얼마나",
                "몇",
                "몇시",
            ])
        {
            return true;
        }

        // 왜 안 돼요, 어떻게 해, 어디 있어요. Other question words also mean
        // "someone" or "some" with these endings.
        let explains = ends_with_any(
            &self.joined,
            &["잖아", "잖아요", "거든요", "네요", "데요", "고요", "니까요"],
        );
        !explains
            && ((ends_with_any(&self.joined, &["요", "어", "아", "해", "돼", "래"])
                && near_end(&["왜", "어떻게", "뭘", "뭐가"]))
                || ends_with_any(&self.joined, &["어디있어", "어디있어요"]))
    }

    fn is_command(&self) -> bool {
        const ENDINGS: [&str; 34] = [
            "다오",
            "주련",
            "해놔",
            "해둬",
            "시오",
            "십시요",
            "십쇼",
            "줘",
            "줘요",
            "주라",
            "지마",
            "지마요",
            "지마라",
            "지말아",
            "지말아요",
            "도록해",
            "도록해요",
            "부탁",
            "부탁해",
            "부탁해요",
            "부탁합니다",
            "부탁드려요",
            "부탁드립니다",
            "부탁드릴게요",
            "부탁드리겠습니다",
            "부탁할게",
            "부탁할게요",
            "부탁이야",
            "부탁이에요",
            "부탁입니다",
            "봐봐",
            "봐봐요",
            "좀봐",
            "좀봐요",
        ];
        if ends_with_any(&self.joined, &ENDINGS) {
            return true;
        }
        // 하세요, but not 선생님이세요, 어머니세요.
        if self
            .before("세요")
            .is_some_and(|c| c != '이' || self.joined.ends_with("보이세요"))
            && !self.joined.ends_with("머니세요")
        {
            return true;
        }
        // 해 봐, 찾아봐요, but not 그런가 봐, 갈까 봐.
        const VERB_STEMS: &str = "해아어려써켜여겨쳐져러꿔춰줘워와";
        if is_one_of(
            self.before("봐").or_else(|| self.before("봐요")),
            VERB_STEMS,
        ) || is_one_of(self.before("보자"), VERB_STEMS)
        {
            return true;
        }
        // 해라, 넣어라, 보내라, but not 하더라, 나라.
        if is_one_of(self.before("라"), "해봐줘켜써어아려쳐내와여꺼춰워쏴놔둬")
            // 해 보렴, but not 폐렴, 수렴.
            || is_one_of(self.before("렴"), "하보주가오으두이리키")
            // 합시다.
            || final_consonant(self.before("시다")) == Some(BIEUP)
            // 이렇게 하자, but not 있다고 하자.
            || self.before("하자").is_some_and(|c| c != '고')
        {
            return true;
        }
        if matches!(self.last_word(), "가자" | "꺼" | "켜") || self.is_plain_order() {
            return true;
        }
        self.wishes_for_help()
    }

    /// 일정 추가해, 이 문장 번역해. The same ending also states ("나는
    /// 운동해"), so only for what people tell a computer or a colleague to do.
    fn is_plain_order(&self) -> bool {
        const ACTIONS: [&str; 50] = [
            "추가",
            "삭제",
            "제거",
            "취소",
            "검색",
            "확인",
            "정리",
            "수정",
            "변경",
            "실행",
            "작성",
            "제출",
            "저장",
            "표시",
            "설정",
            "설명",
            "요약",
            "번역",
            "분석",
            "비교",
            "검토",
            "시작",
            "중지",
            "종료",
            "출력",
            "생성",
            "적용",
            "복사",
            "이동",
            "공유",
            "전송",
            "등록",
            "예약",
            "구현",
            "배포",
            "빌드",
            "테스트",
            "커밋",
            "푸시",
            "설치",
            "계산",
            "조사",
            "점검",
            "전달",
            "교체",
            "조심",
            "기억",
            "연락",
            "답장",
            "업데이트",
        ];
        self.joined
            .strip_suffix("해")
            .is_some_and(|rest| ends_with_any(rest, &ACTIONS))
    }

    /// 확인 바랍니다, 고쳐 줬으면 좋겠어요, 알려 주시면 됩니다.
    fn wishes_for_help(&self) -> bool {
        if let Some(wish) = ["바랍니다", "바라요", "바래요"]
            .iter()
            .find_map(|ending| self.joined.strip_suffix(ending))
        {
            // 잘되길 바랍니다 asks nobody.
            return ends_with_any(wish, &["시기", "시길", "시기를"])
                || !(wish.is_empty() || ends_with_any(wish, &["기", "길", "기를"]));
        }
        let last = self.last_word();
        let Some(favor) = self.joined.strip_suffix(last) else {
            return false;
        };
        ends_with_any(favor, &["줬으면", "주면", "주시면", "주셨으면", "주었으면"])
            && ["좋겠", "감사", "고맙", "돼", "됩", "되겠", "해", "합"]
                .iter()
                .any(|start| last.starts_with(start))
            && ends_with_any(last, &["다", "요", "어", "돼", "해", "네"])
    }
}

#[cfg(test)]
mod tests {
    use super::ends_in_request;

    #[track_caller]
    fn check(expected: bool, texts: &str) {
        let wrong: Vec<_> = texts
            .lines()
            .map(str::trim)
            .filter(|text| !text.is_empty() && ends_in_request(text) != expected)
            .collect();
        assert!(wrong.is_empty(), "should be {expected}: {wrong:#?}");
    }

    #[test]
    fn questions() {
        check(
            true,
            "이건 뭘까요?
            이건 뭘까요.
            이건 뭐지
            이게 뭐야.
            그게 뭐예요.
            그건 뭐죠
            이거 누구 거예요
            지금 몇 시예요.
            이건 얼마예요
            왜 안 되지.
            왜 안 돼요
            왜 그래
            이거 어떻게 해요.
            이거 어떻게 하지
            이제 어떡하죠.
            무슨 뜻이야.
            설정이 어디 있어요
            이거 지금 되나요.
            그 기능도 있나요
            다시 할 수 있을까요.
            한번 해 볼까
            이게 맞는 건가요.
            이게 맞는 건가
            누군가요.
            가능합니까.
            언제 오십니까
            이 방법은 어때.
            이건 어떤지요.
            밥은 먹었니
            이게 말이 되냐
            같이 해 주실래요.
            확인해 주시겠어요
            테스트는 통과했습니다. 그럼 합쳐도 될까요.
            이거 돼요?
            그치?
            그게 언제였지
            내일 날씨가 어떻지
            이름이 뭐였더라
            다음 회의가 언제니.
            일정이 어떻게 되니
            파일이 몇 개야.
            이거 줄여 줄 수 있어
            Does it work?
            これは何ですか？
            그가 물었다. \"이건 뭐예요?\"",
        );
    }

    #[test]
    fn requests() {
        check(
            true,
            "이거 고쳐 줘.
            이거 고쳐줘
            좀 도와줘요.
            테스트를 돌려 주세요.
            먼저 확인하세요
            내일 일정 추가해.
            이 문장 번역해
            불 꺼
            적어 놔라
            같이 가자
            가상 환경부터 활성화하십시오.
            현장을 더럽히지 마시오.
            아직 합치지 마.
            잊지 마라
            걱정하지 마세요.
            다시 찾아봐.
            한번 해 봐요
            이거 좀 봐
            빨리 보내라.
            창을 닫아라
            한번 해 보렴.
            내일 다시 합시다.
            이렇게 하자.
            리뷰 부탁드립니다.
            확인 부탁해요
            확인 바랍니다.
            회신해 주시기 바랍니다
            오늘까지 끝내 줬으면 좋겠어요.
            알려 주시면 감사하겠습니다.
            파일로 주면 돼
            두 개로 나누도록 해.",
        );
    }

    #[test]
    fn statements_and_unfinished_speech_go_on() {
        check(
            false,
            "안녕하세요.
            여보세요
            오늘은 비가 옵니다.
            어제 다 끝냈어요.
            이거 돼요.
            그건 제가 할게요
            이번 태풍은.
            우유가 없으니까.
            그러니까요
            아까
            검토한 뒤에 다시
            저희 어머니세요
            내일 만나요.
            수업이 끝나요
            학교에 가요.
            왜 그런지 모르겠어요.
            왜 안 되는지 알았어요
            왜냐하면 시간이 없어요.
            뭐, 그건 돼요
            뭐
            언젠가
            뭔가
            누군가
            하지만 이제는 어떻게 해야
            세 번째 페이지
            몇 페이지
            그런가 봐요.
            늦을까 봐
            비가 오더라
            우리나라
            폐렴
            하니
            비가 오니
            이렇게 하니
            나는 매일 운동해
            그 사람을 좋아해
            아니
            케냐
            맞다고 하자
            모두 잘되길 바랍니다.
            확인해 주세요 그리고
            이거 해 주세요. 아니다
            고쳐 줬으면 좋겠지만
            The build passed.

            ...",
        );
    }
}
