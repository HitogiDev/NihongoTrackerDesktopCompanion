import type { NotebookEntry, VnCharacter, WorkCharacters } from './types';

/** What a highlighted name stands for. */
export type NameRef =
  | { kind: 'character'; character: VnCharacter }
  | { kind: 'note'; entry: NotebookEntry };

export interface NamePattern {
  text: string;
  ref: NameRef;
}

export interface NameSpan {
  /** UTF-16 offsets in the line, like the rest of the text code. */
  start: number;
  end: number;
  ref: NameRef;
}

const JAPANESE = /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}]/u;
const HAN = /\p{Script=Han}/u;

/**
 * The texts to look for. From VNDB, only names in Japanese (the original
 * without its space and each part of it) of two characters or more:
 * one kana would light up half the line. The user's notes win over VNDB on the
 * same text, and a note of one kanji counts (they wrote it).
 */
export function namePatterns(work: WorkCharacters | null | undefined): NamePattern[] {
  if (!work) return [];
  const found = new Map<string, NamePattern>();
  const add = (text: string, ref: NameRef, minimum: number) => {
    const trimmed = text.trim();
    if ([...trimmed].length < minimum || !JAPANESE.test(trimmed)) return;
    if (found.has(trimmed) && ref.kind === 'character') return;
    found.set(trimmed, { text: trimmed, ref });
  };
  for (const character of work.characters) {
    const ref: NameRef = { kind: 'character', character };
    const original = character.original ?? '';
    add(original.replace(/\s+/g, ''), ref, 2);
    for (const part of original.split(/\s+/)) add(part, ref, 2);
  }
  for (const entry of work.notes) {
    const ref: NameRef = { kind: 'note', entry };
    for (const text of [entry.name, entry.reading]) {
      add(text, ref, HAN.test(text) ? 1 : 2);
    }
  }
  return [...found.values()].sort((a, b) => b.text.length - a.text.length);
}

/** The names in `text`, left to right, never overlapping: the longest wins. */
export function nameSpans(text: string, patterns: NamePattern[]): NameSpan[] {
  if (patterns.length === 0 || !text) return [];
  const byFirst = new Map<string, NamePattern[]>();
  for (const pattern of patterns) {
    const first = pattern.text[0];
    const list = byFirst.get(first);
    if (list) list.push(pattern);
    else byFirst.set(first, [pattern]);
  }
  const spans: NameSpan[] = [];
  let index = 0;
  while (index < text.length) {
    // Longest first: the patterns are sorted that way.
    const hit = byFirst.get(text[index])?.find((pattern) => text.startsWith(pattern.text, index));
    if (hit) {
      spans.push({ start: index, end: index + hit.text.length, ref: hit.ref });
      index += hit.text.length;
    } else {
      index += 1;
    }
  }
  return spans;
}

export function nameAt(spans: NameSpan[], offset: number): NameSpan | undefined {
  return spans.find((span) => offset >= span.start && offset < span.end);
}
