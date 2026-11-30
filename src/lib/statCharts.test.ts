import { describe, expect, it } from 'vitest';
import { difficultyPoints, pieSlices, progressSeries, speedLines, stackedSeries } from './statCharts';
import type { StatsByType, StatsEntry } from './types';

const at = (dayKey: string, hour = 9) => ({ dayKey, monthKey: dayKey.slice(0, 7), hour });
const entry = (dayKey: string, extra: Partial<StatsEntry> = {}): StatsEntry => ({
  localDate: at(dayKey), xp: 10, ...extra,
});
const stat = (type: string, dates: StatsEntry[], totalXp = 10): StatsByType => ({
  type, dates, totalXp, count: dates.length,
  totalChars: 0, totalPages: 0, totalEpisodes: 0, totalTimeHours: 0,
});

// 2026-08-12 is a Wednesday.
const today = '2026-08-12';
const locale = 'en';

describe('pieSlices', () => {
  it('sorts by size, drops "other" and keeps empty types', () => {
    const slices = pieSlices([stat('vn', [], 0), stat('other', [], 90), stat('anime', [], 40)], (s) => s.totalXp);
    expect(slices).toEqual([{ type: 'anime', value: 40 }, { type: 'vn', value: 0 }]);
  });
});

describe('progressSeries', () => {
  const stats = [stat('vn', [entry('2026-01-15', { time: 90 }), entry('2026-03-02')])];

  it('lists only the logged months over all time', () => {
    expect(progressSeries(stats, { range: 'total', today, metric: 'hours', locale }))
      .toEqual({ labels: ['Jan 2026', 'Mar 2026'], values: [1.5, 0] });
  });

  it('draws every bucket of a fixed period', () => {
    const week = progressSeries([stat('vn', [entry('2026-08-11')])], { range: 'week', today, metric: 'xp', locale });
    expect(week.labels).toEqual(['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat']);
    expect(week.values).toEqual([0, 0, 10, 0, 0, 0, 0]);
    expect(progressSeries([], { range: 'month', today, metric: 'xp', locale }).labels).toHaveLength(31);
    expect(progressSeries([], { range: 'year', today, metric: 'xp', locale }).labels).toHaveLength(12);
    expect(progressSeries([], { range: 'today', today, metric: 'xp', locale }).labels).toHaveLength(24);
  });
});

describe('stackedSeries', () => {
  const options = { today, metric: 'xp' as const, weekStartsOn: 1, locale, weekOf: (day: string) => `Week of ${day}` };

  it('keeps a dataset per type with something in it', () => {
    const result = stackedSeries(
      [stat('anime', [entry('2026-08-11')]), stat('vn', [], 0), stat('manga', [entry('2026-08-04')])],
      { ...options, range: 'week' },
    );
    expect(result).toEqual({
      labels: ['Week of Aug 3', 'Week of Aug 10'],
      datasets: [{ type: 'anime', data: [0, 10] }, { type: 'manga', data: [10, 0] }],
    });
    expect(stackedSeries([stat('vn', [], 0)], { ...options, range: 'total' })).toBeNull();
  });

  it('fills the month, or the latest logged one', () => {
    const result = stackedSeries([stat('vn', [entry('2026-06-02')])], { ...options, range: 'month' });
    expect(result?.labels).toHaveLength(30);
    expect(result?.datasets[0].data[1]).toBe(10);
  });
});

describe('speedLines', () => {
  const log = (type: string, dayKey: string, charsPerHour: number) => ({
    type, time: 60, chars: charsPerHour, charsPerHour, localDate: at(dayKey),
  });

  it('repeats the last value over a gap and starts at zero, like the web', () => {
    const result = speedLines(
      [log('vn', '2026-01-15', 1000), log('vn', '2026-01-20', 2000), log('manga', '2026-03-02', 500)],
      { range: 'total', today, locale },
    );
    expect(result?.labels).toEqual(['Jan 2026', 'Mar 2026']);
    const line = (type: string) => result?.datasets.find((d) => d.type === type)?.data;
    expect(line('vn')).toEqual([1500, 1500]);
    expect(line('manga')).toEqual([0, 500]);
    expect(line('game')).toEqual([0, 0]);
  });

  it('filters a week that starts on Monday', () => {
    const result = speedLines([log('vn', '2026-08-09', 1), log('vn', '2026-08-10', 2)], { range: 'week', today, locale });
    expect(result?.labels).toEqual(['2026-08-10']);
    expect(speedLines([], { range: 'total', today, locale })).toBeNull();
  });
});

describe('difficultyPoints', () => {
  const log = (mediaId: string, charsPerHour: number) => ({
    type: 'vn', mediaId, mediaTitle: mediaId, difficulty: 40, charsPerHour,
  });

  it('averages a work when asked to', () => {
    const data = [log('a', 1000), log('a', 3000), log('b', 500)];
    expect(difficultyPoints(data, 'log', '?')).toHaveLength(3);
    expect(difficultyPoints(data, 'media', '?').map((p) => [p.y, p.logCount])).toEqual([[2000, 2], [500, 1]]);
  });
});
