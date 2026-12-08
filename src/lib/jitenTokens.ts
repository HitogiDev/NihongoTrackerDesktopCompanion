import type { JitenToken } from './types';

/** Jiten's `KnownState` values, by the name the UI uses. */
export const KNOWN_STATES = ['new', 'young', 'mature', 'blacklisted', 'due', 'mastered', 'redundant', 'suspended'] as const;
export type KnownStateName = (typeof KNOWN_STATES)[number];

export function wordKey(wordId: number, readingIndex: number): string {
  return `${wordId}:${readingIndex}`;
}

/**
 * The one state a word is coloured by. A word can carry several (due and
 * young); the one that asks most of the reader wins.
 */
export function primaryState(knownState: readonly number[] | undefined): KnownStateName {
  const names = (knownState ?? [0]).map((value) => KNOWN_STATES[value] ?? 'new');
  for (const name of ['blacklisted', 'suspended', 'due', 'new', 'young', 'mature', 'mastered', 'redundant'] as const) {
    if (names.includes(name)) return name;
  }
  return 'new';
}

export interface RubyPart {
  text: string;
  /** Furigana over `text`, when it has some. */
  ruby?: string;
}

// The kanji run a `[reading]` belongs to.
const FURIGANA = /([\p{Script=Han}々〆ヵヶ]+)\[([^\]]*)\]/gu;

/**
 * Jiten's `reading` comes as bracket furigana (`引[ひ]き戻[もど]す`): each
 * `[…]` reads the kanji just before it. Cut into parts for a `<ruby>`.
 * A reading with no brackets is a single plain part.
 */
export function furiganaParts(reading: string): RubyPart[] {
  const parts: RubyPart[] = [];
  let at = 0;
  for (const match of reading.matchAll(FURIGANA)) {
    const start = match.index ?? 0;
    if (start > at) parts.push({ text: reading.slice(at, start) });
    parts.push(match[2] ? { text: match[1], ruby: match[2] } : { text: match[1] });
    at = start + match[0].length;
  }
  if (at < reading.length) parts.push({ text: reading.slice(at) });
  return parts;
}

/** The reading in kana only (`ひきもどす`), for the accent and Anki. */
export function kanaReading(reading: string): string {
  return furiganaParts(reading).map((part) => part.ruby ?? part.text).join('');
}

/** The token covering a UTF-16 offset of its line. */
export function tokenAt(tokens: readonly JitenToken[] | undefined, offset: number): JitenToken | undefined {
  return tokens?.find((token) => token.start <= offset && offset < token.end);
}

export interface Segment {
  text: string;
  token: JitenToken | null;
}

/** `text` cut into words and the gaps between them, in order. Overlapping or
 *  out-of-range tokens are dropped, so the segments always rebuild `text`. */
export function segments(text: string, tokens: readonly JitenToken[] | undefined): Segment[] {
  const out: Segment[] = [];
  let at = 0;
  const sorted = [...(tokens ?? [])].sort((a, b) => a.start - b.start);
  for (const token of sorted) {
    if (token.start < at || token.end > text.length || token.end <= token.start) continue;
    if (token.start > at) out.push({ text: text.slice(at, token.start), token: null });
    out.push({ text: text.slice(token.start, token.end), token });
    at = token.end;
  }
  if (at < text.length) out.push({ text: text.slice(at), token: null });
  return out;
}

/**
 * Tokens of `lines.join('')` given back per line, with offsets in that line.
 * A word that runs over a line break (manga columns) is cut in two, each part
 * still pointing at the same word.
 */
export function splitByLines(lines: readonly string[], tokens: readonly JitenToken[] | undefined): JitenToken[][] {
  const out: JitenToken[][] = lines.map(() => []);
  let base = 0;
  lines.forEach((line, index) => {
    const end = base + line.length;
    for (const token of tokens ?? []) {
      const start = Math.max(token.start, base);
      const stop = Math.min(token.end, end);
      if (stop > start) out[index].push({ ...token, start: start - base, end: stop - base });
    }
    base = end;
  });
  return out;
}
