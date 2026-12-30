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

/** More differences than this are shown as one, to bound the search. */
const MAX_EDITS = 1000;

/** The shortest list of changes from `before` to `after` (Myers' algorithm). */
const diff = <T>(before: T[], after: T[]): Change<T>[] => {
  const limit = Math.min(before.length + after.length, MAX_EDITS);
  // How far into `before` each diagonal reaches, for each number of edits.
  const reached: Map<number, number>[] = [];
  let reach = new Map([[1, 0]]);
  let edits = 0;
  search: for (; edits <= limit; edits++) {
    reached.push(reach);
    const next = new Map<number, number>();
    for (let k = -edits; k <= edits; k += 2) {
      const down = reach.get(k + 1) ?? -1;
      const right = (reach.get(k - 1) ?? -1) + 1;
      let x = k === -edits || (k !== edits && right <= down) ? down : right;
      while (
        x < before.length &&
        x - k < after.length &&
        before[x] === after[x - k]
      )
        x++;
      next.set(k, x);
      if (x >= before.length && x - k >= after.length) break search;
    }
    reach = next;
  }
  if (edits > limit) return [{ before, after, same: false }];

  // Walk back from the end, collecting the pairs that stayed the same.
  const kept: [number, number][] = [];
  let x = before.length;
  let y = after.length;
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
  for (const [x, y] of kept.reverse()) {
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

/** Pairs a changed stretch word by word, so that each piece fits on a line. */
const pair = (raw: string, text: string): TextPiece[] => {
  const rawWords = words(raw);
  const parts = text.split(/(\s+)/).filter(Boolean);
  const count = words(text).length;
  if (count === 0) return [{ text, raw: rawWords.join(" ") }];
  let seen = 0;
  return parts.map((part) => {
    if (!part.trim()) return { text: part, raw: "" };
    seen++;
    // The last word takes whatever is left.
    const taken = rawWords.splice(0, seen === count ? rawWords.length : 1);
    return { text: part, raw: taken.join(" ") };
  });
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
    const letters = diff(
      Array.from(block.before.join(" ")),
      Array.from(after.trimEnd()),
    );
    for (const change of letters) {
      const changed = change.after.join("");
      if (change.same) add({ text: changed, raw: "" });
      else pair(change.before.join(""), changed).forEach(add);
    }
    add({ text: after.slice(after.trimEnd().length), raw: "" });
  }
  return pieces;
};
