import { describe, expect, it } from 'vitest';
import { furiganaParts, kanaReading, primaryState, segments, splitByLines, tokenAt } from './jitenTokens';
import type { JitenToken } from './types';

const token = (start: number, end: number, wordId = start): JitenToken => ({
  word_id: wordId,
  reading_index: 0,
  start,
  end,
  conjugations: [],
});

describe('segments', () => {
  it('rebuilds the text with words and gaps', () => {
    const parts = segments('私は猫だ', [token(0, 1), token(2, 3)]);
    expect(parts.map((part) => part.text)).toEqual(['私', 'は', '猫', 'だ']);
    expect(parts.map((part) => part.token !== null)).toEqual([true, false, true, false]);
  });

  it('drops overlapping and out-of-range tokens', () => {
    const parts = segments('あいう', [token(0, 2), token(1, 3), token(2, 9)]);
    expect(parts.map((part) => part.text).join('')).toBe('あいう');
    expect(parts.filter((part) => part.token)).toHaveLength(1);
  });

  it('keeps surrogate pairs whole when Jiten counts UTF-16', () => {
    const text = '𠮟る';
    const parts = segments(text, [token(0, 3)]);
    expect(parts).toHaveLength(1);
    expect(parts[0].text).toBe(text);
  });

  it('is the plain text without tokens', () => {
    expect(segments('abc', undefined)).toEqual([{ text: 'abc', token: null }]);
  });
});

describe('tokenAt', () => {
  it('finds the word under an offset', () => {
    expect(tokenAt([token(0, 2), token(2, 4)], 3)?.start).toBe(2);
    expect(tokenAt([token(0, 2)], 2)).toBeUndefined();
  });
});

describe('splitByLines', () => {
  it('cuts a word that crosses a line break', () => {
    const lines = splitByLines(['あい', 'うえ'], [token(1, 3, 7)]);
    expect(lines[0]).toEqual([token(1, 2, 7)]);
    expect(lines[1]).toEqual([token(0, 1, 7)]);
  });
});

describe('furigana', () => {
  it('reads bracket furigana as ruby over each kanji run', () => {
    expect(furiganaParts('引[ひ]き戻[もど]す')).toEqual([
      { text: '引', ruby: 'ひ' },
      { text: 'き' },
      { text: '戻', ruby: 'もど' },
      { text: 'す' },
    ]);
    expect(kanaReading('引[ひ]き戻[もど]す')).toBe('ひきもどす');
  });

  it('keeps a whole kanji compound under one reading', () => {
    expect(furiganaParts('時々[ときどき]')).toEqual([{ text: '時々', ruby: 'ときどき' }]);
  });

  it('is plain text without brackets', () => {
    expect(furiganaParts('たべる')).toEqual([{ text: 'たべる' }]);
    expect(kanaReading('たべる')).toBe('たべる');
  });
});

describe('primaryState', () => {
  it('colours by the state that asks most', () => {
    expect(primaryState([1, 4])).toBe('due');
    expect(primaryState([2])).toBe('mature');
    expect(primaryState(undefined)).toBe('new');
  });
});
