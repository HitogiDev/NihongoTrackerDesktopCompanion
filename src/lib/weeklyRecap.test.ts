import { describe, expect, it } from 'vitest';
import { change, weekRanges } from './weeklyRecap';

describe('weekRanges', () => {
  it('starts the week on the account weekday', () => {
    // 2026-12-03 is a Thursday.
    expect(weekRanges('2026-12-03', 1)).toEqual({
      thisWeek: { start: '2026-11-30', end: '2026-12-03' },
      lastWeek: { start: '2026-11-23', end: '2026-11-29' },
      days: 4,
    });
    expect(weekRanges('2026-12-03', 0).thisWeek.start).toBe('2026-11-29');
  });

  it('crosses a year on the first day of the week', () => {
    // 2027-01-04 is a Monday.
    expect(weekRanges('2027-01-04', 1)).toMatchObject({
      thisWeek: { start: '2027-01-04', end: '2027-01-04' },
      lastWeek: { start: '2026-12-28', end: '2027-01-03' },
      days: 1,
    });
  });
});

describe('change', () => {
  it('rounds to whole percent and needs a base', () => {
    expect(change(15, 10)).toBe(50);
    expect(change(5, 10)).toBe(-50);
    expect(change(5, 0)).toBeNull();
  });
});
