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

// However the two differ, the corrected text itself comes out unchanged.
const text = "Docker 이미지 3개를\n\n다시 빌드해 주세요.";
for (const raw of ["", "전혀 다른 말", text.split("").reverse().join("")]) {
  const pieces = compareWithRaw(raw, text);
  assert.equal(pieces.map((piece) => piece.text).join(""), text);
}

console.log("rawText: all assertions passed");
