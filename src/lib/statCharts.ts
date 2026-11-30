// The data behind each chart of the Charts tab, shaped exactly as the web
// shapes it (`ProgressChart`, `StackedBarChart`, `SpeedChart`,
// `DifficultySpeedChart` and the pies in `StatsScreen`), so both draw the same
// figures from the same answer. A quirk here is the web's: change it there first.

import { addDays, keyToDate } from './stats';
import type { StatsByType, StatsRange, UserStats } from './types';

export type ProgressMetric = 'xp' | 'hours';
/** A custom range is drawn as all time, as on the web. */
export type ChartRange = Exclude<StatsRange, 'custom'>;

const pad = (value: number) => String(value).padStart(2, '0');

const monthLabel = (key: string, locale: string) => new Intl.DateTimeFormat(locale, {
  year: 'numeric', month: 'short', timeZone: 'UTC',
}).format(keyToDate(`${key}-01`));

function daysInMonth(month: string): string[] {
  const [year, index] = month.split('-').map(Number);
  const count = new Date(Date.UTC(year, index, 0)).getUTCDate();
  return Array.from({ length: count }, (_, i) => `${month}-${pad(i + 1)}`);
}

// ── distributions ──────────────────────────────────────────────────────

/** One slice per type, largest first. `other` is left out; empty types stay in
 *  the legend. */
export function pieSlices(stats: StatsByType[], pick: (stat: StatsByType) => number) {
  return stats
    .filter((stat) => stat.type !== 'other')
    .map((stat) => ({ type: stat.type, value: pick(stat) || 0 }))
    .sort((a, b) => b.value - a.value);
}

// ── progress, as a line ────────────────────────────────────────────────

/** One total per bucket. Only all time skips the empty buckets. */
export function progressSeries(
  stats: StatsByType[],
  { range, today, metric, locale }: { range: ChartRange; today: string; metric: ProgressMetric; locale: string },
): { labels: string[]; values: number[] } {
  const totals = new Map<string, number>();
  for (const stat of stats) {
    for (const entry of stat.dates) {
      const local = entry.localDate;
      if (entry.unknownDate || !local) continue;
      const key = range === 'today' ? String(local.hour)
        : range === 'week' ? String(keyToDate(local.dayKey).getUTCDay())
          : range === 'month' ? String(Number(local.dayKey.slice(8)))
            : range === 'year' ? String(Number(local.monthKey.slice(5)))
              : local.monthKey;
      const value = metric === 'xp' ? entry.xp ?? 0 : (entry.time || 0) / 60;
      totals.set(key, (totals.get(key) ?? 0) + value);
    }
  }
  const pick = (keys: string[]) => keys.map((key) => totals.get(key) ?? 0);
  const from = (start: number, count: number) => Array.from({ length: count }, (_, i) => String(start + i));

  if (range === 'today') {
    const keys = from(0, 24);
    return { labels: keys.map((hour) => `${hour}:00`), values: pick(keys) };
  }
  if (range === 'week') {
    // 2023-01-01 was a Sunday.
    const labels = from(0, 7).map((day) => new Intl.DateTimeFormat(locale, { weekday: 'short', timeZone: 'UTC' })
      .format(keyToDate(addDays('2023-01-01', Number(day)))));
    return { labels, values: pick(from(0, 7)) };
  }
  if (range === 'month') {
    const keys = from(1, daysInMonth(today.slice(0, 7)).length);
    return { labels: keys, values: pick(keys) };
  }
  if (range === 'year') {
    const keys = from(1, 12);
    const labels = keys.map((month) => new Intl.DateTimeFormat(locale, { month: 'short', timeZone: 'UTC' })
      .format(keyToDate(`2023-${pad(Number(month))}-01`)));
    return { labels, values: pick(keys) };
  }
  const keys = [...totals.keys()].sort();
  return { labels: keys.map((key) => monthLabel(key, locale)), values: pick(keys) };
}

// ── progress, as stacked bars ──────────────────────────────────────────

function weekStartKey(dayKey: string, weekStartsOn: number): string {
  return addDays(dayKey, -((keyToDate(dayKey).getUTCDay() - weekStartsOn + 7) % 7));
}

/** A dataset per type with anything in it, in the server's order. */
export function stackedSeries(
  stats: StatsByType[],
  { range, today, metric, weekStartsOn, locale, weekOf }: {
    range: ChartRange;
    today: string;
    metric: ProgressMetric;
    weekStartsOn: number;
    locale: string;
    weekOf: (day: string) => string;
  },
): { labels: string[]; datasets: { type: string; data: number[] }[] } | null {
  const present = stats.filter((stat) => stat.totalXp > 0 || stat.totalTimeHours > 0);
  if (!present.length) return null;

  const all = new Set<string>();
  const grouped = present.map((stat) => {
    const totals = new Map<string, number>();
    for (const entry of stat.dates) {
      const local = entry.localDate;
      if (entry.unknownDate || !local) continue;
      const key = range === 'today' || range === 'month' ? local.dayKey
        : range === 'week' ? weekStartKey(local.dayKey, weekStartsOn)
          : local.monthKey;
      all.add(key);
      const value = metric === 'xp' ? entry.xp ?? 0 : (entry.time || 0) / 60;
      totals.set(key, (totals.get(key) ?? 0) + value);
    }
    return { type: stat.type, totals };
  });

  let keys = [...all].sort();
  if (range === 'month') {
    // This month in full; the latest one logged if this one is empty.
    const current = today.slice(0, 7);
    const month = keys.some((key) => key.startsWith(current)) || !keys.length
      ? current : keys[keys.length - 1].slice(0, 7);
    keys = daysInMonth(month);
  }

  const dayLabel = (key: string) => new Intl.DateTimeFormat(locale, {
    month: 'short', day: 'numeric', timeZone: 'UTC',
  }).format(keyToDate(key));
  const labels = keys.map((key) => {
    if (range === 'today') return dayLabel(key);
    if (range === 'week') return weekOf(dayLabel(key));
    if (range === 'month') return String(Number(key.slice(8)));
    return range === 'year' ? key : monthLabel(key, locale);
  });
  return {
    labels,
    datasets: grouped.map(({ type, totals }) => ({ type, data: keys.map((key) => totals.get(key) ?? 0) })),
  };
}

// ── reading speed ──────────────────────────────────────────────────────

export const SPEED_TYPES = ['reading', 'light-novel', 'vn', 'game', 'manga'] as const;

/** A line per reading type, each point the mean of its logs' speeds. As on the
 *  web, a gap repeats the type's last value (zero before its first), and the
 *  week starts on Monday. */
export function speedLines(
  data: NonNullable<UserStats['readingSpeedData']>,
  { range, today, locale }: { range: ChartRange; today: string; locale: string },
): { labels: string[]; datasets: { type: string; data: number[] }[] } | null {
  const byMonth = range === 'year' || range === 'total';
  const sums = new Map<string, Map<string, { total: number; count: number }>>();
  const used = new Set<string>();
  for (const log of data) {
    const local = log.localDate;
    if (!local || !(SPEED_TYPES as readonly string[]).includes(log.type)) continue;
    const inside = range === 'today' ? local.dayKey === today
      : range === 'week' ? weekStartKey(local.dayKey, 1) === weekStartKey(today, 1)
        : range === 'month' ? local.monthKey === today.slice(0, 7)
          : range === 'year' ? local.monthKey.slice(0, 4) === today.slice(0, 4)
            : true;
    if (!inside) continue;
    const key = byMonth ? local.monthKey : local.dayKey;
    const speed = log.charsPerHour || (log.chars && log.time ? (log.chars * 60) / log.time : 0);
    const keys = sums.get(log.type) ?? new Map<string, { total: number; count: number }>();
    const slot = keys.get(key) ?? { total: 0, count: 0 };
    slot.total += Math.round(speed);
    slot.count += 1;
    sums.set(log.type, keys.set(key, slot));
    used.add(key);
  }
  if (!used.size) return null;
  const keys = [...used].sort();
  return {
    labels: byMonth ? keys.map((key) => monthLabel(key, locale)) : keys,
    datasets: SPEED_TYPES.map((type) => {
      let last = 0;
      return {
        type,
        data: keys.map((key) => {
          const slot = sums.get(type)?.get(key);
          if (slot) last = Math.round(slot.total / slot.count);
          return last;
        }),
      };
    }),
  };
}

// ── speed by difficulty ────────────────────────────────────────────────

export interface DifficultyPoint {
  x: number;
  y: number;
  type: string;
  mediaTitle: string;
  logCount: number;
}

/** A dot per log, or per work with the mean of its logs. */
export function difficultyPoints(
  data: NonNullable<UserStats['readingSpeedByDifficultyData']>,
  view: 'log' | 'media',
  unknownTitle: string,
): DifficultyPoint[] {
  const points = data.map((entry) => ({
    x: entry.difficulty,
    y: entry.charsPerHour,
    type: entry.type,
    mediaTitle: entry.mediaTitle || unknownTitle,
    logCount: 1,
  }));
  if (view === 'log') return points;
  const works = new Map<string, DifficultyPoint>();
  data.forEach((entry, index) => {
    const point = points[index];
    const key = `${entry.mediaId || point.mediaTitle}:${point.type}:${point.x}`;
    const work = works.get(key);
    if (work) {
      work.y += point.y;
      work.logCount += 1;
    } else works.set(key, { ...point });
  });
  return [...works.values()].map((work) => ({ ...work, y: work.y / work.logCount }));
}
