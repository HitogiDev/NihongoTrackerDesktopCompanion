import { describe, expect, it } from 'vitest';
import type { VnApp, WorkProgress } from './types';
import { cardStatus, dayMarks, type DayMarks, filterCards, libraryCards, librarySummary, sortCards, STATUS_FILTERS } from './library';

const app = (exe: string, title: string, media_id: string, media_type = 'vn'): VnApp => ({
  exe, media_id, media_type, media_title: title, image: null, launch_path: null, hooker_path: null,
  native_hook_enabled: false, native_hook_code: null, reader_mode: 'off' as VnApp['reader_mode'], enabled: true,
  is_adult: false, is_adult_image: null, filter_chinese: null, launcher: null,
});
const work = (mediaId: string, over: Partial<WorkProgress> = {}): WorkProgress => ({
  mediaId, mediaType: 'vn', status: null, minutes: 0, firstLog: null, lastLog: null, completedAt: null,
  title: null, image: null, adult: false, chars: 0, episodes: 0, logs: 0, ...over,
});

const apps = [app('a.exe', 'Amatsutsumi', 'v1'), app('s.exe', 'Senren Banka', 'v2'), app('g.exe', 'Game 10', 'g1', 'game'), app('n.exe', 'Game 9', 'v9')];
const works = [
  work('v1', { minutes: 120, status: 'completed', lastLog: '2026-01-01T00:00:00Z' }),
  work('v2', { minutes: 300, status: 'in_progress', lastLog: '2026-03-01T00:00:00Z' }),
  work('g1', { mediaType: 'game', minutes: 30, status: 'paused', lastLog: '2026-02-01T00:00:00Z' }),
  work('v1', { mediaType: 'game', minutes: 999 }),
];

describe('library cards', () => {
  const cards = libraryCards(apps, works, 's.exe');

  it('joins works by type and ID and marks the running one', () => {
    expect(cards.map((card) => [card.minutes, card.status])).toEqual([[120, 'completed'], [300, 'reading'], [30, 'paused'], [0, 'none']]);
    expect(cards.map(cardStatus)).toEqual(['completed', 'nowReading', 'paused', 'none']);
  });

  it('sorts both ways, with never-read works last in recent and numbers in natural order', () => {
    const titles = (list: typeof cards) => list.map((card) => card.app.media_title);
    expect(titles(sortCards(cards, 'mostRead', true))).toEqual(['Senren Banka', 'Amatsutsumi', 'Game 10', 'Game 9']);
    expect(titles(sortCards(cards, 'mostRead', false))).toEqual(['Game 9', 'Game 10', 'Amatsutsumi', 'Senren Banka']);
    expect(titles(sortCards(cards, 'recent', false))).toEqual(['Amatsutsumi', 'Game 10', 'Senren Banka', 'Game 9']);
    expect(titles(sortCards(cards, 'title', true))).toEqual(['Amatsutsumi', 'Game 9', 'Game 10', 'Senren Banka']);
    expect(cards.map((card) => card.app.exe)).toEqual(['a.exe', 's.exe', 'g.exe', 'n.exe']);
  });

  it('filters by text, type and status, and sums the figures', () => {
    expect(filterCards(cards, { text: 'game', types: ['vn'], statuses: STATUS_FILTERS }).map((card) => card.app.exe)).toEqual(['n.exe']);
    expect(filterCards(cards, { text: '', types: ['vn', 'game'], statuses: ['reading'] }).map((card) => card.app.exe)).toEqual(['s.exe']);
    expect(filterCards(cards, { text: '', types: [], statuses: STATUS_FILTERS })).toEqual([]);
    expect(librarySummary(cards)).toEqual({ count: 4, minutes: 450, completed: 1 });
  });
});

describe('day marks', () => {
  it('puts starts and completions on the account day', () => {
    const marks = dayMarks([
      work('v1', { firstLog: '2026-03-01T23:30:00Z', status: 'completed', completedAt: '2026-03-05T02:00:00Z' }),
      work('m1', { mediaType: 'manga', firstLog: '2026-03-01T10:00:00Z' }),
      work('v2', { status: 'in_progress', completedAt: '2026-03-06T10:00:00Z' }),
      work('v3', { firstLog: 'bad' }),
    ], 'Asia/Tokyo', 4);
    const ids = (mark?: DayMarks) => mark && { started: mark.started.map((w) => w.mediaId), finished: mark.finished.map((w) => w.mediaId) };
    expect(ids(marks.get('2026-03-02'))).toEqual({ started: ['v1'], finished: [] });
    expect(ids(marks.get('2026-03-01'))).toEqual({ started: ['m1'], finished: [] });
    expect(ids(marks.get('2026-03-05'))).toEqual({ started: [], finished: ['v1'] });
    expect(marks.size).toBe(3);
  });
});

describe('dashboard heatmap layout', () => {
  it('fills a wide card with a year and keeps small cells in a narrow one', async () => {
    const { heatmapLayout } = await import('./stats');
    expect(heatmapLayout(1400)).toEqual({ weeks: 53, cell: 20 });
    expect(heatmapLayout(1000)).toEqual({ weeks: 53, cell: 13 });
    expect(heatmapLayout(600)).toEqual({ weeks: 31, cell: 12 });
    expect(heatmapLayout(0)).toEqual({ weeks: 12, cell: 12 });
  });
});
