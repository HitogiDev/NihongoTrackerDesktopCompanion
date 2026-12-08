import { describe, expect, it } from 'vitest';
import { blurRadius, encodeUnder, isRect, rectBetween } from './imageEdit';

describe('rectBetween', () => {
  it('orders the corners and stays inside the image', () => {
    expect(rectBetween({ x: 50, y: 80 }, { x: 10, y: 20 }, 100, 100)).toEqual({ x: 10, y: 20, w: 40, h: 60 });
    expect(rectBetween({ x: -5, y: 90 }, { x: 120, y: 130 }, 100, 100)).toEqual({ x: 0, y: 90, w: 100, h: 10 });
  });

  it('treats a tiny drag as a click', () => {
    expect(isRect({ x: 0, y: 0, w: 2, h: 30 })).toBe(false);
    expect(isRect({ x: 0, y: 0, w: 10, h: 10 })).toBe(true);
    expect(isRect(null)).toBe(false);
  });
});

describe('blurRadius', () => {
  it('grows with the image', () => {
    expect(blurRadius(320, 240)).toBe(8);
    expect(blurRadius(3840, 2160)).toBe(48);
  });
});

describe('encodeUnder', () => {
  // A fake encoder: the size follows the scale and the quality.
  const encode = async (scale: number, quality: number | undefined) =>
    new Blob([new Uint8Array(Math.round(1000 * scale * scale * (quality ?? 1)))]);

  it('lowers the quality before the size', async () => {
    const result = await encodeUnder(encode, 'jpeg', 700);
    expect(result.fits).toBe(true);
    expect(result.scale).toBe(1);
    expect(result.blob.size).toBeLessThanOrEqual(700);
  });

  it('shrinks a png, which has no quality', async () => {
    const result = await encodeUnder(encode, 'png', 600);
    expect(result).toMatchObject({ fits: true, scale: 0.7 });
  });

  it('returns the smallest try when nothing fits', async () => {
    const result = await encodeUnder(encode, 'webp', 10);
    expect(result.fits).toBe(false);
    expect(result.scale).toBe(0.4);
  });

  it('encodes once without a limit', async () => {
    let calls = 0;
    await encodeUnder(async (s, q) => { calls += 1; return encode(s, q); }, 'webp', null);
    expect(calls).toBe(1);
  });
});
