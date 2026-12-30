/** A stretch of the corrected text, and what the model had written there. */
export interface TextPiece {
  text: string;
  /** Empty where nothing was corrected. */
  raw: string;
}

interface Change<T> {
  before: T[];
  after: T[];
  same: boolean;
}

/** The search is done in steps of this many differences, to bound it. */
const MAX_EDITS = 300;
/** A longer changed stretch was rewritten, so its letters say little. */
const MAX_LETTERS = 300;

/**
 * The pairs that stayed the same on the way through the first `MAX_EDITS`
 * differences, and how far into both lists that way leads (Myers' algorithm).
 */
const step = <T>(before: T[], after: T[]) => {
  // How far into `before` each diagonal reaches, for each number of edits.
  const reached: Map<number, number>[] = [];
  let reach = new Map([[1, 0]]);
  let end = { x: 0, y: 0 };
  let edits = 0;
  search: for (; ; edits++) {
    reached.push(reach);
    const next = new Map<number, number>();
    for (let k = -edits; k <= edits; k += 2) {
      const down = reach.get(k + 1) ?? -1;
      const right = (reach.get(k - 1) ?? -1) + 1;
      let x = k === -edits || (k !== edits && right <= down) ? down : right;
      // Off the edge of either list.
      if (x > before.length || x - k > after.length) continue;
      while (
        x < before.length &&
        x - k < after.length &&
        before[x] === after[x - k]
      )
        x++;
      next.set(k, x);
      if (edits === MAX_EDITS && 2 * x - k > end.x + end.y)
        end = { x, y: x - k };
      if (x === before.length && x - k === after.length) {
        end = { x, y: x - k };
        break search;
      }
    }
    if (edits === MAX_EDITS) break;
    reach = next;
  }

  // Walk back from the end, collecting the pairs that stayed the same.
  const kept: [number, number][] = [];
  let { x, y } = end;
  for (let d = edits; d >= 0; d--) {
    const k = x - y;
    const from = reached[d];
    const down = from.get(k + 1) ?? -1;
    const right = (from.get(k - 1) ?? -1) + 1;
    const start = k === -d || (k !== d && right <= down) ? down : right;
    while (x > start) kept.push([--x, --y]);
    if (d > 0) {
      if (start === down) y--;
      else x--;
    }
  }
  return { kept: kept.reverse(), end };
};

/** The changes from `before` to `after`, as few as possible. */
const diff = <T>(before: T[], after: T[]): Change<T>[] => {
  const kept: [number, number][] = [];
  let x0 = 0;
  let y0 = 0;
  while (x0 < before.length && y0 < after.length) {
    const found = step(before.slice(x0), after.slice(y0));
    for (const [x, y] of found.kept) kept.push([x0 + x, y0 + y]);
    x0 += found.end.x;
    y0 += found.end.y;
  }

  const changes: Change<T>[] = [];
  let i = 0;
  let j = 0;
  const changedUntil = (x: number, y: number) => {
    if (x > i || y > j)
      changes.push({
        before: before.slice(i, x),
        after: after.slice(j, y),
        same: false,
      });
  };
  for (const [x, y] of kept) {
    changedUntil(x, y);
    const last = changes[changes.length - 1];
    if (last?.same) {
      last.before.push(before[x]);
      last.after.push(after[y]);
    } else {
      changes.push({ before: [before[x]], after: [after[y]], same: true });
    }
    i = x + 1;
    j = y + 1;
  }
  changedUntil(before.length, after.length);
  return changes;
};

const words = (text: string) => text.split(/\s+/).filter(Boolean);

/**
 * Pairs a changed stretch word by word when it has as many words as before.
 * Otherwise nothing says which word became which, so it stays one piece.
 */
const pair = (raw: string, text: string): TextPiece[] => {
  const rawWords = words(raw);
  const count = words(text).length;
  if (count === 0) {
    const removed = { text: "", raw: rawWords.join(" ") };
    return text ? [removed, { text, raw: "" }] : [removed];
  }
  // Moving a space changes no letters.
  if (rawWords.join("") === words(text).join("")) return [{ text, raw: "" }];
  if (count !== rawWords.length) return [{ text, raw: rawWords.join(" ") }];
  return text
    .split(/(\s+)/)
    .filter(Boolean)
    .map((part) => {
      const rawWord = part.trim() ? (rawWords.shift() ?? "") : "";
      return { text: part, raw: rawWord === part ? "" : rawWord };
    });
};

/**
 * Scripts whose letters can be drawn one by one. Others join them or stack
 * marks on them, so there whole words are compared.
 */
const SEPARATE_LETTERS =
  /^(?!.*\p{M})[\p{scx=Hangul}\p{scx=Han}\p{scx=Hiragana}\p{scx=Katakana}\p{scx=Latin}\p{scx=Cyrillic}\p{scx=Greek}\p{N}\p{P}\p{S}\s]*$/su;

/** How long the stretch is between what both texts start and end with. */
const changedLength = (before: string, after: string) => {
  const shorter = Math.min(before.length, after.length);
  let start = 0;
  while (start < shorter && before[start] === after[start]) start++;
  let end = 0;
  while (
    end < shorter - start &&
    before[before.length - 1 - end] === after[after.length - 1 - end]
  )
    end++;
  return Math.max(before.length, after.length) - start - end;
};

/** Letter changes, joined across a space that is all they have in common. */
const diffLetters = (before: string, after: string): Change<string>[] => {
  const joined: Change<string>[] = [];
  const changes = diff(Array.from(before), Array.from(after));
  changes.forEach((change, i) => {
    const between = i > 0 && i < changes.length - 1;
    const blank = change.same && !change.after.join("").trim();
    const last = joined[joined.length - 1];
    if (last && !last.same && (!change.same || (between && blank))) {
      last.before.push(...change.before);
      last.after.push(...change.after);
    } else {
      joined.push(change);
    }
  });
  return joined;
};

/**
 * Splits the corrected text into pieces, each with the raw letters it
 * replaced. Whole words are matched first, so that letters which happen to
 * recur elsewhere don't break up the comparison.
 */
export const compareWithRaw = (raw: string, text: string): TextPiece[] => {
  const pieces: TextPiece[] = [];
  const add = (piece: TextPiece) => {
    const last = pieces[pieces.length - 1];
    if (last && !last.raw && !piece.raw) last.text += piece.text;
    else pieces.push(piece);
  };
  // Each word keeps the space after it, which isn't compared.
  const spaced = text.match(/\s*\S+\s*/g) ?? [];
  let next = 0;
  for (const block of diff(words(raw), words(text))) {
    const after = spaced.slice(next, next + block.after.length).join("");
    next += block.after.length;
    if (block.same) {
      add({ text: after, raw: "" });
      continue;
    }
    const before = block.before.join(" ");
    const trimmed = after.trimEnd();
    const byLetter =
      changedLength(before, trimmed) <= MAX_LETTERS &&
      SEPARATE_LETTERS.test(before + trimmed);
    const changes = byLetter
      ? diffLetters(before, trimmed)
      : [{ before: [before], after: [trimmed], same: false }];
    for (const change of changes) {
      const changed = change.after.join("");
      if (change.same) add({ text: changed, raw: "" });
      else pair(change.before.join(""), changed).forEach(add);
    }
    add({ text: after.slice(trimmed.length), raw: "" });
  }
  return pieces;
};
