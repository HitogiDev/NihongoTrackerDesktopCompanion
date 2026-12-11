import { describe, expect, it } from 'vitest';
import { alignedRowStyle } from './alignedRows';

const row = { text: '今日は', offset: 0, vertical: false, pitch: 30, start: 100, cross: [600, 630] as [number, number] };

describe('alignedRowStyle', () => {
  it('puts each character in its cell', () => {
    const style = alignedRowStyle(row, 1);
    expect(style.fontSize).toBeCloseTo(27.6);
    expect(Number(style.fontSize) + Number(style.letterSpacing)).toBeCloseTo(30);
    expect(style.left).toBeCloseTo(101.2);
    expect(style.top).toBe(600);
  });

  it('turns capture pixels into CSS pixels', () => {
    const style = alignedRowStyle(row, 2);
    expect(Number(style.fontSize) + Number(style.letterSpacing)).toBeCloseTo(15);
    expect(style.top).toBe(300);
  });

  it('lays a column top to bottom', () => {
    const style = alignedRowStyle({ ...row, vertical: true, cross: [440, 470] }, 1);
    expect(style.writingMode).toBe('vertical-rl');
    expect(style.left).toBe(440);
    expect(style.width).toBe(30);
  });
});
