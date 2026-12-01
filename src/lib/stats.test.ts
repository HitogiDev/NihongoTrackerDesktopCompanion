import { describe, expect, it } from 'vitest';
import {
  balanceRatio, dailyTotals, heatLevel, heatmapWeeks, heatmapYear, summarizeDays, todayKey,
} from './stats';
import type { StatsByType, StatsEntry } from './types';

const entry = (dayKey: string, extra: Partial<StatsEntry> = {}): StatsEntry => ({
  localDate: { dayKey, monthKey: dayKey.slice(0, 7), hour: 9 },
  xp: 10,
  ...extra,
});

const stat = (type: string, dates: StatsEntry[]): StatsByType => ({
  type, dates, count: dates.length,
  totalXp: 0, totalChars: 0, totalPages: 0, totalEpisodes: 0, totalTimeHours: 0,
});

describe('todayKey', () => {
  it('uses the account timezone and day start', () => {
    const now = new Date('2026-08-12T02:00:00Z');
    expect(todayKey(now, 'UTC')).toBe('2026-08-12');
    expect(todayKey(now, 'America/New_York')).toBe('2026-08-11');
    expect(todayKey(now, 'UTC', 4)).toBe('2026-08-11');
    expect(todayKey(now, 'Not/AZone')).toBe('2026-08-12');
  });
});

describe('dailyTotals', () => {
  it('skips unknown dates and times anime by the episode', () => {
    const days = dailyTotals([
      stat('anime', [entry('2026-03-01', { episodes: 2 }), entry('2026-03-01', { unknownDate: true })]),
      stat('vn', [entry('2026-03-01', { time: 30 })]),
    ]);
    expect(days.get('2026-03-01')).toEqual({ xp: 20, minutes: 78, logs: 2 });
    expect(summarizeDays(days, ['2026-02-28', '2026-03-01'])).toEqual({
      activeDays: 1, xp: 20, minutes: 78, best: { key: '2026-03-01', xp: 20 },
    });
  });
});

describe('heatmap', () => {
  it('ends on the given day and leaves the rest of its week empty', () => {
    // 2026-08-12 is a Wednesday.
    const weeks = heatmapWeeks('2026-08-12', 2, 1);
    expect(weeks[0][0]).toBe('2026-08-03');
    expect(weeks[1]).toEqual(['2026-08-10', '2026-08-11', '2026-08-12', null, null, null, null]);
    expect(heatmapWeeks('2026-08-12', 1, 0)[0][0]).toBe('2026-08-09');
  });

  it('covers a whole year and nothing outside it', () => {
    const keys = heatmapYear(2026, 1).flat().filter(Boolean);
    expect(keys).toHaveLength(365);
    expect(keys[0]).toBe('2026-01-01');
    expect(keys[keys.length - 1]).toBe('2026-12-31');
  });

  it('steps relative to the busiest day', () => {
    expect([0, 1, 30, 55, 80].map((v) => heatLevel(v, 100))).toEqual([0, 1, 2, 3, 4]);
    expect(heatLevel(5, 0)).toBe(0);
  });
});

describe('balanceRatio', () => {
  it('writes the share in tenths, simplified like the web', () => {
    expect(balanceRatio(40, 60)).toBe('2:3');
    expect(balanceRatio(1, 1)).toBe('1:1');
    expect(balanceRatio(5, 0)).toBe('1:0');
    expect(balanceRatio(0, 0)).toBe('0:0');
  });
});
