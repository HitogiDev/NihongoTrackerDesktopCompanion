import type { VnApp, WorkProgress } from './types';
import { todayKey } from './stats';

export type LibrarySort = 'mostRead' | 'recent' | 'title';
export const LIBRARY_SORTS: LibrarySort[] = ['mostRead', 'recent', 'title'];

/** The label of a card. `reading` is the account status `in_progress`. */
export type CardStatus = 'nowReading' | 'reading' | 'completed' | 'paused' | 'dropped' | 'planning' | 'none';
export type StatusFilter = 'all' | Exclude<CardStatus, 'nowReading'>;
export const STATUS_FILTERS: StatusFilter[] = ['all', 'reading', 'completed', 'paused', 'dropped', 'planning', 'none'];

export interface LibraryCard {
  app: VnApp;
  minutes: number;
  lastLog: string | null;
  /** The account status, without "now reading". */
  status: Exclude<CardStatus, 'nowReading'>;
  nowReading: boolean;
}

const STATUS_OF: Record<string, LibraryCard['status']> = {
  in_progress: 'reading',
  completed: 'completed',
  paused: 'paused',
  dropped: 'dropped',
  planning: 'planning',
};

const workKey = (type: string, id: string) => `${type}:${id}`;

/** Joins the registered works with their account figures. */
export function libraryCards(apps: VnApp[], works: WorkProgress[], nowExe: string | null): LibraryCard[] {
  const byWork = new Map(works.map((work) => [workKey(work.mediaType, work.mediaId), work]));
  return apps.map((app) => {
    const work = byWork.get(workKey(app.media_type, app.media_id));
    return {
      app,
      minutes: work?.minutes ?? 0,
      lastLog: work?.lastLog ?? null,
      status: (work?.status && STATUS_OF[work.status]) || 'none',
      nowReading: nowExe !== null && app.exe === nowExe,
    };
  });
}

/** What the badge on a card says: the session wins over the status. */
export function cardStatus(card: LibraryCard): CardStatus {
  return card.nowReading ? 'nowReading' : card.status;
}

export function filterCards(
  cards: LibraryCard[],
  { text, type, status }: { text: string; type: 'all' | 'vn' | 'game'; status: StatusFilter },
): LibraryCard[] {
  const needle = text.trim().toLowerCase();
  return cards.filter((card) => (type === 'all' || card.app.media_type === type)
    && (status === 'all' || card.status === status)
    && (!needle || `${card.app.media_title} ${card.app.exe}`.toLowerCase().includes(needle)));
}

const byTitle = (a: LibraryCard, b: LibraryCard) => a.app.media_title.localeCompare(b.app.media_title, undefined, { numeric: true, sensitivity: 'base' });

/**
 * A new list in the chosen order. "Descending" is the natural direction of
 * each sort: most minutes, latest log, A to Z. Never-read works go last in
 * "recent", whatever the direction. Ties go by title.
 */
export function sortCards(cards: LibraryCard[], sort: LibrarySort, descending: boolean): LibraryCard[] {
  const sign = descending ? 1 : -1;
  const compare = (a: LibraryCard, b: LibraryCard): number => {
    if (sort === 'mostRead') return sign * (b.minutes - a.minutes) || byTitle(a, b);
    if (sort === 'recent') {
      if (!a.lastLog || !b.lastLog) return a.lastLog === b.lastLog ? byTitle(a, b) : a.lastLog ? -1 : 1;
      return sign * (Date.parse(b.lastLog) - Date.parse(a.lastLog)) || byTitle(a, b);
    }
    return sign * byTitle(a, b);
  };
  return [...cards].sort(compare);
}

export function librarySummary(cards: LibraryCard[]) {
  return {
    count: cards.length,
    minutes: cards.reduce((total, card) => total + card.minutes, 0),
    completed: cards.filter((card) => card.status === 'completed').length,
  };
}

/** The works started and finished on a day. */
export interface DayMarks {
  started: WorkProgress[];
  finished: WorkProgress[];
}

/**
 * Marks for the heatmap, keyed by account day. A work is started on the day
 * of its first log and finished on the day of its completion. Works without
 * a date are left out.
 */
export function dayMarks(works: WorkProgress[], timezone: string, dayStartHour: number): Map<string, DayMarks> {
  const marks = new Map<string, DayMarks>();
  const add = (instant: string | null, kind: keyof DayMarks, work: WorkProgress) => {
    const time = instant ? Date.parse(instant) : Number.NaN;
    if (Number.isNaN(time)) return;
    const key = todayKey(new Date(time), timezone, dayStartHour);
    const day = marks.get(key) ?? { started: [], finished: [] };
    day[kind].push(work);
    marks.set(key, day);
  };
  for (const work of works) {
    add(work.firstLog, 'started', work);
    if (work.status === 'completed') add(work.completedAt, 'finished', work);
  }
  return marks;
}
