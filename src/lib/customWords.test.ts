import { strict as assert } from "node:assert";
import { addCorrection } from "./customWords";

assert.deepEqual(addCorrection([], "다커", "Docker"), ["Docker = 다커"]);
assert.deepEqual(addCorrection(["Docker"], "다커", "docker"), [
  "docker = 다커",
]);
assert.deepEqual(addCorrection(["Jira", "Docker = 도커"], "다커", "Docker"), [
  "Jira",
  "Docker = 도커, 다커",
]);
// Already known.
const known = ["Docker = 다커"];
assert.equal(addCorrection(known, " 다커 ", "Docker"), known);
// Characters that would split the entry.
assert.deepEqual(addCorrection([], "풀, 리퀘스트", "pull=request"), [
  "pull request = 풀 리퀘스트",
]);
assert.equal(addCorrection([], "", "Docker"), null);
assert.equal(addCorrection([], "Docker", "Docker"), null);
assert.equal(addCorrection([], "가".repeat(100), "Docker"), null);
// A full entry goes on in a second one.
const full = `Docker = ${"도".repeat(88)}`;
assert.deepEqual(addCorrection([full], "다커", "Docker"), [
  full,
  "Docker = 다커",
]);

console.log("custom words: all passed");
