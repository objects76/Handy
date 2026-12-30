import assert from "node:assert/strict";
import { compareWithRaw } from "./rawText";

const show = (raw: string, text: string) =>
  compareWithRaw(raw, text)
    .map((piece) => (piece.raw ? `[${piece.text}|${piece.raw}]` : piece.text))
    .join("");

assert.equal(
  show(
    "음 도커 이미지 세 개를 빌드해 주세요.",
    "Docker 이미지 3개를 빌드해 주세요.",
  ),
  "[Docker|음 도커] 이미지 [3|세]개를 빌드해 주세요.",
);
assert.equal(
  show("오후 세 시 삼십 분에 시작합니다.", "오후 3시 30분에 시작합니다."),
  "오후 [3|세]시 [30|삼십]분에 시작합니다.",
);
assert.equal(
  show("박흔수 씨가 음 왔어요", "박현수 씨가 왔어요"),
  "박[현|흔]수 씨가 [|음]왔어요",
);
assert.equal(show("다 같아요.", "다 같아요."), "다 같아요.");
assert.equal(show("가 나", "가\n\n나"), "가\n\n나");

assert.equal(
  show("깃 허브 액션즈 를", "GitHub Actions를"),
  "[GitHub Actions|깃 허브 액션즈]를",
);
assert.equal(show("한번 더해 볼게요", "한 번더 해볼게요"), "한 번더 해볼게요");
assert.equal(
  show("コーヒーを三つください", "コーヒーを3つください"),
  "コーヒーを[3|三]つください",
);
const long = "会议记录".repeat(100);
assert.equal(show(`${long}三个`, `${long}3个`), `${long}[3|三]个`);
// A space that replaced letters stays a plain space.
assert.equal(
  show("백엔드하고 프론트", "백엔드 프론트"),
  "백엔드[|하고] 프론트",
);
assert.equal(show("foo-bar baz", "foo bar baz"), "foo[|-] bar baz");
assert.equal(show("cafe\u0300", "cafe\u0301"), "[cafe\u0301|cafe\u0300]");
// Marks and joined letters are never separated from their word.
assert.equal(show("घर मे है", "घर में है"), "घर [में|मे] है");

// However many corrections there are, only they show raw letters.
const many = Array.from({ length: 12000 }, (_, i) => `w${i}`);
const fixed = many.map((word, i) => (i % 8 === 0 ? `${word}x` : word));
assert.equal(
  compareWithRaw(["음", ...many].join(" "), fixed.join(" ")).filter(
    (piece) => piece.raw,
  ).length,
  1,
);

// However the two differ, the corrected text itself comes out unchanged.
const text = "Docker 이미지 3개를\n\n다시 빌드해 주세요.";
for (const raw of ["", "전혀 다른 말", text.split("").reverse().join("")]) {
  const pieces = compareWithRaw(raw, text);
  assert.equal(pieces.map((piece) => piece.text).join(""), text);
}

console.log("rawText: all assertions passed");
