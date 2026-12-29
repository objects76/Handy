/** Room for a term and a few spellings: "Docker = 도커, 다커". */
export const MAX_CUSTOM_WORD_LENGTH = 100;

export const normalizeCustomWord = (word: string) =>
  word
    .replace(/[<>"']/g, "")
    .replace(/\s+/g, " ")
    .trim();

/**
 * Reads a list written as text, one entry per line. Blank lines and repeats are
 * dropped. `tooLongLine` is the first line (from 1) that doesn't fit an entry.
 */
export const parseCustomWordLines = (
  text: string,
): { words: string[]; tooLongLine: number | null } => {
  const lines = text.split(/\r\n|\r|\n/).map(normalizeCustomWord);
  const tooLong = lines.findIndex(
    (line) => line.length > MAX_CUSTOM_WORD_LENGTH,
  );
  return {
    words: [...new Set(lines.filter(Boolean))],
    tooLongLine: tooLong < 0 ? null : tooLong + 1,
  };
};

/** One side of an entry, where "=" and "," have a meaning of their own. */
const normalizePart = (text: string) =>
  normalizeCustomWord(text.replace(/[=,]/g, " "));

/**
 * Adds "`heard` should be written `term`" to the custom words, to the term's
 * own entry when it has one. Returns null when there is nothing to add.
 */
export const addCorrection = (
  words: string[],
  heard: string,
  term: string,
): string[] | null => {
  const spelling = normalizePart(heard);
  const written = normalizePart(term);
  if (!spelling || !written || spelling === written) return null;

  const index = words.findIndex((word) => {
    const [name] = word.split("=");
    return name.trim().toLowerCase() === written.toLowerCase();
  });
  const [, listed = ""] = index < 0 ? [] : words[index].split("=");
  const spellings = listed
    .split(",")
    .map((item) => item.trim())
    .filter(Boolean);
  if (index >= 0 && spellings.includes(spelling)) return words;

  const merged = `${written} = ${[...spellings, spelling].join(", ")}`;
  if (index >= 0 && merged.length <= MAX_CUSTOM_WORD_LENGTH) {
    return words.map((word, at) => (at === index ? merged : word));
  }
  // A full entry goes on in a second one.
  const added = `${written} = ${spelling}`;
  return added.length <= MAX_CUSTOM_WORD_LENGTH ? [...words, added] : null;
};
