// What the stats screens derive from `GET /api/users/:username/stats`. The
// server has already put every log on its day in the account's timezone
// (`localDate`), so nothing here converts an instant: day keys are plain
// `YYYY-MM-DD` strings and are only ever added up and compared.

import type { StatsByType, StatsEntry, UserStats } from './types';

/** Fixed stacking and legend order. A filter never reorders the survivors, and
 *  in this order neighbouring colours stay apart for colour-blind readers. */
export const STAT_TYPES = [
  'reading', 'anime', 'manga', 'game', 'vn', 'movie', 'video', 'tv show', 'book', 'audio',
  'light-novel', 'other',
] as const;

/** The types offered as filters (`other` has no filter on the web either). */
export const FILTER_TYPES = STAT_TYPES.filter((type) => type !== 'other');

export const READING_TYPES = new Set(['reading', 'light-novel', 'manga', 'vn', 'game', 'book']);
/** The web's list: TV shows are not counted there either. */
export const EPISODE_TYPES = new Set(['anime', 'video', 'movie']);

// ── day keys ───────────────────────────────────────────────────────────

/** The account's current day: its timezone, starting at `dayStartHour`. */
export function todayKey(now: Date, timezone = 'UTC', dayStartHour = 0): string {
  const shifted = new Date(now.getTime() - dayStartHour * 3_600_000);
  const format = (timeZone: string) => new Intl.DateTimeFormat('en-CA', {
    timeZone, year: 'numeric', month: '2-digit', day: '2-digit',
  }).formatToParts(shifted);
  let parts: Intl.DateTimeFormatPart[];
  try {
    parts = format(timezone || 'UTC');
  } catch {
    parts = format('UTC');
  }
  const part = (name: string) => parts.find((p) => p.type === name)?.value ?? '';
  return `${part('year')}-${part('month')}-${part('day')}`;
}

/** Noon UTC, so no daylight-saving shift can move a key to another day. */
export function keyToDate(key: string): Date {
  return new Date(`${key}T12:00:00Z`);
}

export function addDays(key: string, days: number): string {
  const date = keyToDate(key);
  date.setUTCDate(date.getUTCDate() + days);
  return date.toISOString().slice(0, 10);
}

function daysBetween(from: string, to: string): number {
  return Math.round((keyToDate(to).getTime() - keyToDate(from).getTime()) / 86_400_000);
}

// ── daily totals ───────────────────────────────────────────────────────

export interface DayTotal {
  xp: number;
  minutes: number;
  logs: number;
}

/** Minutes a log counts for: anime without a duration is 24 min an episode,
 *  the rule the server's own totals use. */
export function entryMinutes(type: string, entry: StatsEntry): number {
  if (entry.time) return entry.time;
  return type === 'anime' ? (entry.episodes ?? 0) * 24 : 0;
}

/** Logs with an unknown date sit on no day, as on the web. */
export function dailyTotals(statsByType: StatsByType[]): Map<string, DayTotal> {
  const days = new Map<string, DayTotal>();
  for (const stat of statsByType) {
    for (const entry of stat.dates) {
      const key = entry.localDate?.dayKey;
      if (entry.unknownDate || !key) continue;
      const day = days.get(key) ?? { xp: 0, minutes: 0, logs: 0 };
      day.xp += Math.max(0, entry.xp ?? 0);
      day.minutes += entryMinutes(stat.type, entry);
      day.logs += 1;
      days.set(key, day);
    }
  }
  return days;
}

// ── heatmap ────────────────────────────────────────────────────────────

/** Columns of seven day keys ending in the week that holds `end`. Days after
 *  `end`, and before `start` when given, are `null`. */
export function heatmapWeeks(
  end: string,
  weeks: number,
  weekStartsOn: number,
  start?: string,
): (string | null)[][] {
  const row = (keyToDate(end).getUTCDay() - weekStartsOn + 7) % 7;
  const first = addDays(end, -row - (weeks - 1) * 7);
  return Array.from({ length: weeks }, (_, week) =>
    Array.from({ length: 7 }, (_, day) => {
      const key = addDays(first, week * 7 + day);
      return key > end || (start !== undefined && key < start) ? null : key;
    }));
}

/** A calendar year as heatmap columns. */
export function heatmapYear(year: number, weekStartsOn: number): (string | null)[][] {
  const start = `${year}-01-01`;
  const end = `${year}-12-31`;
  const lead = (keyToDate(start).getUTCDay() - weekStartsOn + 7) % 7;
  const weeks = Math.ceil((lead + daysBetween(start, end) + 1) / 7);
  return heatmapWeeks(end, weeks, weekStartsOn, start);
}

/** The web's four steps, relative to the busiest day shown. */
export function heatLevel(value: number, max: number): 0 | 1 | 2 | 3 | 4 {
  if (value <= 0 || max <= 0) return 0;
  const ratio = value / max;
  if (ratio >= 0.8) return 4;
  if (ratio >= 0.55) return 3;
  return ratio >= 0.3 ? 2 : 1;
}

export function summarizeDays(days: Map<string, DayTotal>, keys: string[]) {
  const summary = {
    activeDays: 0,
    xp: 0,
    minutes: 0,
    best: null as { key: string; xp: number } | null,
  };
  for (const key of keys) {
    const day = days.get(key);
    if (!day) continue;
    summary.activeDays += 1;
    summary.xp += day.xp;
    summary.minutes += day.minutes;
    if (day.xp > (summary.best?.xp ?? 0)) summary.best = { key, xp: day.xp };
  }
  return summary;
}

// ── overview ───────────────────────────────────────────────────────────

/** Days with logged time; the "immersed days only" average divides by it. */
function immersedDays(stats: StatsByType[]): number {
  const days = new Set<string>();
  for (const stat of stats) {
    for (const entry of stat.dates) {
      if (entry.localDate && (entry.time ?? 0) > 0) days.add(entry.localDate.dayKey);
    }
  }
  return days.size;
}

/** The figures the web works out on the client from the same answer. */
export function overview(stats: UserStats, selected: ReadonlySet<string>) {
  const chosen = stats.statsByType.filter((stat) => selected.has(stat.type));
  const reading = chosen.filter((stat) => READING_TYPES.has(stat.type));
  const sum = (list: StatsByType[], pick: (stat: StatsByType) => number) =>
    list.reduce((total, stat) => total + (pick(stat) || 0), 0);
  const readingHours = sum(reading, (stat) => stat.totalTimeHours);
  const days = immersedDays(chosen);
  const readingDays = immersedDays(reading);
  return {
    pages: sum(chosen, (stat) => stat.totalPages),
    episodes: sum(chosen.filter((stat) => EPISODE_TYPES.has(stat.type)), (stat) => stat.totalEpisodes),
    readingSpeed: readingHours ? sum(reading, (stat) => stat.totalChars) / readingHours : 0,
    hoursPerImmersedDay: days ? stats.totals.totalTimeHours / days : 0,
    charsPerImmersedDay: readingDays ? stats.totals.totalChars / readingDays : 0,
  };
}

/** Reading to listening in tenths, simplified, as the web writes it: `2:3`. */
export function balanceRatio(reading: number, listening: number): string {
  const total = reading + listening;
  if (total <= 0) return '0:0';
  const left = Math.round((reading / total) * 10);
  const right = 10 - left;
  const gcd = (a: number, b: number): number => (b === 0 ? a : gcd(b, a % b));
  const divisor = gcd(left, right) || 1;
  return `${left / divisor}:${right / divisor}`;
}

// ── dashboard heatmap layout ───────────────────────────────────────────

export const HEATMAP_MAX_WEEKS = 53;
export const HEATMAP_GAP = 4;
const HEATMAP_MIN_WEEKS = 12;
const HEATMAP_MIN_CELL = 12;
const HEATMAP_MAX_CELL = 20;
// The weekday names, the card's padding and room for a month name over the
// last column take about 92 pixels.
const HEATMAP_CHROME = 92;

/**
 * A year of days when the card is wide enough, with cells that grow to fill
 * it up to 20 px. A narrow card keeps 12 px cells and shows fewer weeks.
 */
export function heatmapLayout(width: number): { weeks: number; cell: number } {
  const room = Math.max(0, width - HEATMAP_CHROME);
  const cell = Math.min(HEATMAP_MAX_CELL, Math.floor(room / HEATMAP_MAX_WEEKS) - HEATMAP_GAP);
  if (cell >= HEATMAP_MIN_CELL) return { weeks: HEATMAP_MAX_WEEKS, cell };
  const weeks = Math.floor(room / (HEATMAP_MIN_CELL + HEATMAP_GAP));
  return { weeks: Math.min(HEATMAP_MAX_WEEKS, Math.max(HEATMAP_MIN_WEEKS, weeks)), cell: HEATMAP_MIN_CELL };
}
