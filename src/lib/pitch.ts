// Pitch accent as drawn in the dictionary popup. Pure: the component only paints.
//
// `position` is the Yomitan/NHK downstep: 0 = flat (heiban), 1 = the first mora
// is high and the pitch drops after it, n = it drops after the n-th mora.

const SMALL_KANA = new Set([...'ゃゅょぁぃぅぇぉゎャュョァィゥェォヮ']);

/** Splits a kana reading into morae: small ゃゅょ and ぁぃぅぇぉ join the mora before them. */
export function splitMorae(reading: string): string[] {
  const morae: string[] = [];
  for (const character of reading) {
    if (SMALL_KANA.has(character) && morae.length > 0) morae[morae.length - 1] += character;
    else morae.push(character);
  }
  return morae;
}

export interface PitchShape {
  morae: string[];
  /** `high[i]` is true when mora i is pronounced high. */
  high: boolean[];
  /** Index of the mora after which the pitch falls, or null when it never does. */
  dropAfter: number | null;
}

/**
 * The pitch contour of `reading`. A dictionary may give the downstep number or
 * an H/L pattern with one letter per mora; the pattern wins when it fits.
 */
export function pitchShape(reading: string, position: number, pattern = ''): PitchShape {
  const morae = splitMorae(reading);
  const count = morae.length;

  if (count > 0 && pattern.length === count && /^[HLhl]+$/.test(pattern)) {
    const high = [...pattern].map((letter) => letter === 'H' || letter === 'h');
    const fall = high.findIndex((value, index) => value && index + 1 < count && !high[index + 1]);
    return { morae, high, dropAfter: fall === -1 ? null : fall };
  }

  const drop = position > 0 ? Math.min(position, count) : 0;
  const high = morae.map((_, index) => {
    if (drop === 0) return index > 0;
    if (drop === 1) return index === 0;
    return index > 0 && index < drop;
  });
  return { morae, high, dropAfter: drop > 0 ? drop - 1 : null };
}
