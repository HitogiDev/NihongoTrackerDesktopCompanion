import { describe, expect, it } from 'vitest';
import { pitchShape, splitMorae } from './pitch';

describe('splitMorae', () => {
  it('keeps small kana with the mora before them', () => {
    expect(splitMorae('きょう')).toEqual(['きょ', 'う']);
    expect(splitMorae('ファイル')).toEqual(['ファ', 'イ', 'ル']);
  });

  it('counts ん, っ and ー as morae of their own', () => {
    expect(splitMorae('にほん')).toEqual(['に', 'ほ', 'ん']);
    expect(splitMorae('がっこう')).toEqual(['が', 'っ', 'こ', 'う']);
    expect(splitMorae('コーヒー')).toEqual(['コ', 'ー', 'ヒ', 'ー']);
  });
});

describe('pitchShape', () => {
  it('draws heiban: low first, then high, never falling', () => {
    const shape = pitchShape('にほん', 0);
    expect(shape.high).toEqual([false, true, true]);
    expect(shape.dropAfter).toBeNull();
  });

  it('draws atamadaka: only the first mora is high', () => {
    const shape = pitchShape('よむ', 1);
    expect(shape.high).toEqual([true, false]);
    expect(shape.dropAfter).toBe(0);
  });

  it('draws nakadaka and odaka', () => {
    expect(pitchShape('せんせい', 3).high).toEqual([false, true, true, false]);
    expect(pitchShape('せんせい', 3).dropAfter).toBe(2);
    expect(pitchShape('はな', 2).high).toEqual([false, true]);
    expect(pitchShape('はな', 2).dropAfter).toBe(1);
  });

  it('never runs past the word', () => {
    expect(pitchShape('はな', 9).dropAfter).toBe(1);
  });

  it('reads an H/L pattern when it has one letter per mora', () => {
    const shape = pitchShape('せんせい', 0, 'LHHL');
    expect(shape.high).toEqual([false, true, true, false]);
    expect(shape.dropAfter).toBe(2);
  });

  it('falls back to the number when the pattern does not fit', () => {
    expect(pitchShape('よむ', 1, 'LHHL').high).toEqual([true, false]);
  });
});
