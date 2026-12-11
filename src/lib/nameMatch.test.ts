import { describe, expect, it } from 'vitest';
import { nameAt, namePatterns, nameSpans } from './nameMatch';
import type { NotebookEntry, VnCharacter, WorkCharacters } from './types';

const yoshino: VnCharacter = {
  id: 'c1', name: 'Yoshino Tomotake', original: '朝武 芳乃', image_url: null, adult_image: false,
};
const murasame: VnCharacter = {
  id: 'c2', name: 'Murasame', original: 'ムラサメ', image_url: null, adult_image: false,
};
const note = (name: string, reading = ''): NotebookEntry => ({ id: 1, content_id: 'v1', kind: 'place', name, reading, note: '' });
const work = (characters: VnCharacter[], notes: NotebookEntry[] = []): WorkCharacters => ({ characters, notes });

describe('namePatterns', () => {
  it('takes the Japanese names, whole and in parts', () => {
    const texts = namePatterns(work([yoshino])).map((pattern) => pattern.text);
    expect(texts).toEqual(['朝武芳乃', '朝武', '芳乃']);
  });

  it('keeps one-kanji notes but not one-kana ones', () => {
    const texts = namePatterns(work([], [note('町'), note('あ')])).map((pattern) => pattern.text);
    expect(texts).toEqual(['町']);
  });

  it('lets a note win over a character on the same text', () => {
    const pattern = namePatterns(work([yoshino], [note('芳乃')])).find((p) => p.text === '芳乃');
    expect(pattern?.ref.kind).toBe('note');
  });
});

describe('nameSpans', () => {
  const patterns = namePatterns(work([yoshino, murasame], [note('穂織', 'ほおり')]));

  it('finds every name, the longest first', () => {
    const text = '「ムラサメ様、芳乃は穂織にいる」';
    const spans = nameSpans(text, patterns);
    expect(spans.map((span) => text.slice(span.start, span.end))).toEqual(['ムラサメ', '芳乃', '穂織']);
  });

  it('says which name is under an offset', () => {
    const text = '朝武芳乃です';
    const spans = nameSpans(text, patterns);
    expect(spans).toHaveLength(1);
    expect(nameAt(spans, 2)?.ref.kind).toBe('character');
    expect(nameAt(spans, 4)).toBeUndefined();
  });

  it('finds nothing without names', () => {
    expect(nameSpans('こんにちは', [])).toEqual([]);
  });
});
