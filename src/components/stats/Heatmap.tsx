import { useMemo, useState, type KeyboardEvent } from 'react';
import { useTranslation } from 'react-i18next';
import { Flag } from 'lucide-react';
import { addDays, heatLevel, keyToDate, type DayTotal } from '../../lib/stats';
import { formatMinutes } from '../../lib/format';
import type { DayMarks } from '../../lib/library';
import type { WorkProgress } from '../../lib/types';
import { getMediaTypeColor } from '../../constants/mediaColors';
import { useChartTooltip } from './ChartTooltip';
import { formatDay, formatNumber } from './format';

// One hue, from the empty cell to the full accent: it shows magnitude.
const LEVELS = [0, 30, 52, 76, 100].map((share) => share === 0
  ? 'color-mix(in oklab, var(--color-base-content) 9%, var(--color-base-100))'
  : `color-mix(in oklab, var(--color-primary) ${share}%, var(--color-base-100))`);

const ARROWS: Record<string, number> = { ArrowLeft: -7, ArrowRight: 7, ArrowUp: -1, ArrowDown: 1 };

/** The color of a medium. Light novels share the reading color. */
export function markColor(type: string): string {
  return getMediaTypeColor(type === 'light-novel' ? 'reading' : type);
}

/** The most works one tooltip lists. */
const TOOLTIP_WORKS = 4;

/** The works of a day, each once, with what happened to it that day. */
function dayWorks(mark: DayMarks | undefined, showStarted: boolean, showFinished: boolean) {
  const works = new Map<string, { work: WorkProgress; started: boolean; finished: boolean }>();
  const add = (work: WorkProgress, kind: 'started' | 'finished') => {
    const key = `${work.mediaType}:${work.mediaId}`;
    const entry = works.get(key) ?? { work, started: false, finished: false };
    entry[kind] = true;
    works.set(key, entry);
  };
  if (mark && showFinished) mark.finished.forEach((work) => add(work, 'finished'));
  if (mark && showStarted) mark.started.forEach((work) => add(work, 'started'));
  return [...works.values()];
}

/**
 * Days as cells, a week to a column, shaded by the day's XP. The grid is one
 * tab stop. The arrow keys walk it. `marks` adds a dot on the days a work
 * was started and a flag on the days a work was finished, in the color of
 * its medium. A finished work wins the cell when both happen on one day.
 */
export function Heatmap({ weeks, days, today, label, cell = 12, gap = 3, marks, showStarted = true, showFinished = true }: {
  weeks: (string | null)[][];
  days: Map<string, DayTotal>;
  today: string;
  label: string;
  /** Size of a day, in pixels. */
  cell?: number;
  gap?: number;
  marks?: Map<string, DayMarks>;
  showStarted?: boolean;
  showFinished?: boolean;
}) {
  const { t } = useTranslation(['stats', 'common']);
  const tooltip = useChartTooltip();
  const keys = useMemo(() => weeks.flat().filter((key): key is string => key !== null), [weeks]);
  const [cursor, setCursor] = useState<string | null>(null);
  const active = cursor && keys.includes(cursor) ? cursor
    : keys.includes(today) ? today : keys[keys.length - 1];
  const max = useMemo(() => keys.reduce((top, key) => Math.max(top, days.get(key)?.xp ?? 0), 0), [keys, days]);

  const titleOf = (work: WorkProgress) => work.title ?? t('heatmap.untitled');
  const describe = (key: string) => {
    const day = days.get(key);
    return day
      ? t('heatmap.day', { xp: formatNumber(day.xp), time: formatMinutes(day.minutes), count: day.logs })
      : t('heatmap.noLogs');
  };
  const describeMarks = (key: string) => {
    const mark = marks?.get(key);
    const parts: string[] = [];
    const finished = showFinished ? mark?.finished ?? [] : [];
    const started = showStarted ? mark?.started ?? [] : [];
    if (finished.length) parts.push(t('heatmap.finishedOn', { works: finished.map(titleOf).join(', ') }));
    if (started.length) parts.push(t('heatmap.startedOn', { works: started.map(titleOf).join(', ') }));
    return parts;
  };
  const workStats = (work: WorkProgress) => [
    work.minutes > 0 ? formatMinutes(work.minutes) : null,
    work.chars > 0 ? t('heatmap.chars', { count: Math.round(work.chars), value: formatNumber(Math.round(work.chars)) }) : null,
    work.episodes > 0 ? t('heatmap.episodes', { count: work.episodes, value: formatNumber(work.episodes) }) : null,
    work.logs > 0 ? t('heatmap.logs', { count: work.logs }) : null,
  ].filter(Boolean).join(' · ');
  const workRow = ({ work, started, finished }: ReturnType<typeof dayWorks>[number]) => (
    <li key={`${work.mediaType}:${work.mediaId}`} className="flex items-center gap-2">
      <span className="h-12 w-8 shrink-0 overflow-hidden rounded-field bg-base-200">
        {work.image ? <img src={work.image} alt="" className={`h-full w-full object-cover ${work.adult ? 'blur-sm' : ''}`} /> : null}
      </span>
      <span className="min-w-0">
        <span className="block truncate font-semibold">{titleOf(work)}</span>
        <span className="flex items-center gap-1 text-base-content/70">
          <span aria-hidden="true" className="h-2 w-2 shrink-0 rounded-full" style={{ backgroundColor: markColor(work.mediaType) }} />
          {[finished ? t('heatmap.finishedLabel') : null, started ? t('heatmap.startedLabel') : null].filter(Boolean).join(' · ')}
        </span>
        {workStats(work) ? <span className="block text-base-content/70">{workStats(work)}</span> : null}
      </span>
    </li>
  );
  const reveal = (element: Element, key: string) => {
    const works = dayWorks(marks?.get(key), showStarted, showFinished);
    const rest = works.length - TOOLTIP_WORKS;
    tooltip.show(element, <>
      <p className="font-semibold">{formatDay(key)}{key === today ? ` · ${t('heatmap.today')}` : ''}</p>
      <p className="text-base-content/70">{describe(key)}</p>
      {works.length ? (
        <ul className="mt-2 flex flex-col gap-2 border-t border-base-content/10 pt-2">
          {works.slice(0, TOOLTIP_WORKS).map(workRow)}
          {rest > 0 ? <li className="text-base-content/70">{t('heatmap.moreWorks', { count: rest })}</li> : null}
        </ul>
      ) : null}
    </>, works.length > 0);
  };

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const step = ARROWS[event.key];
    if (!step || !active) return;
    event.preventDefault();
    const next = addDays(active, step);
    if (!keys.includes(next)) return;
    setCursor(next);
    event.currentTarget.querySelector<HTMLElement>(`[data-day="${next}"]`)?.focus();
  };

  // A month is named over its first week. The leftmost column names its own
  // month only when the next name is far enough not to sit on it.
  const startsMonth = (week: (string | null)[]) => week.find((key) => key?.endsWith('-01')) ?? null;
  const months = weeks.map((week, index) => startsMonth(week)
    ?? (index === 0 && !weeks.slice(1, 3).some(startsMonth) ? week.find((key) => key !== null) ?? null : null));
  // A full week, whose days name the rows.
  const rows = weeks.find((week) => week.every((key) => key !== null)) ?? [];
  // A name over one of the last columns runs past the grid. Leave it room, or
  // the scroller below sees overflow and shows a scrollbar for a few pixels.
  const tail = months[weeks.length - 1] ? 'pr-5' : months[weeks.length - 2] ? 'pr-2' : '';
  const rowTemplate = { gridTemplateRows: `1rem repeat(7, ${cell}px)`, rowGap: gap };
  const radius = Math.max(3, Math.round(cell / 4));

  const marker = (key: string) => {
    const mark = marks?.get(key);
    if (!mark) return null;
    if (showFinished && mark.finished.length) {
      const color = markColor(mark.finished[0].mediaType);
      return <Flag aria-hidden="true" className="pointer-events-none absolute inset-0 m-auto h-[70%] w-[70%] drop-shadow-[0_0_1px_var(--color-base-100)]" style={{ color, fill: color }} />;
    }
    if (showStarted && mark.started.length) {
      return <span aria-hidden="true" className="pointer-events-none absolute inset-0 m-auto h-[42%] w-[42%] rounded-full ring-[1.5px] ring-base-100" style={{ backgroundColor: markColor(mark.started[0].mediaType) }} />;
    }
    return null;
  };

  return (
    <div className="min-w-0">
      <div className="flex overflow-x-auto p-1" style={{ columnGap: gap * 2 }}>
        <div className="grid shrink-0 text-[10px] leading-3 text-base-content/55" style={rowTemplate} aria-hidden="true">
          <span />
          {rows.map((key, row) => (
            <span key={row} className="flex items-center">{key && row % 2 === 0 ? formatDay(key, { weekday: 'short' }) : ''}</span>
          ))}
        </div>
        <div role="group" aria-label={label} className={`flex ${tail}`} style={{ columnGap: gap }} onKeyDown={onKeyDown} onMouseLeave={tooltip.hide}>
          {weeks.map((week, column) => {
            const month = months[column];
            return (
              <div key={column} className="grid" style={rowTemplate}>
                <span className="whitespace-nowrap text-[10px] leading-4 text-base-content/55" style={{ width: cell }} aria-hidden="true">
                  {month ? formatDay(month, keyToDate(month).getUTCMonth() === 0
                    ? { month: 'short', year: '2-digit' } : { month: 'short' }) : ''}
                </span>
                {week.map((key, row) => key === null ? <span key={row} style={{ width: cell, height: cell }} /> : (
                  <button
                    key={row}
                    type="button"
                    data-day={key}
                    tabIndex={key === active ? 0 : -1}
                    aria-label={[`${formatDay(key)}: ${describe(key)}`, ...describeMarks(key)].join('. ')}
                    className={`relative block focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-base-content ${key === today ? 'ring-1 ring-base-content/70' : ''}`}
                    style={{ width: cell, height: cell, borderRadius: radius, backgroundColor: LEVELS[heatLevel(days.get(key)?.xp ?? 0, max)] }}
                    onMouseEnter={(event) => reveal(event.currentTarget, key)}
                    onFocus={(event) => { setCursor(key); reveal(event.currentTarget, key); }}
                    onBlur={tooltip.hide}
                  >
                    {marker(key)}
                  </button>
                ))}
              </div>
            );
          })}
        </div>
      </div>
      <div className="mt-2 flex items-center justify-end gap-1 text-[11px] text-base-content/70">
        <span className="mr-1">{t('heatmap.less')}</span>
        {LEVELS.map((color) => <span key={color} className="h-3 w-3 rounded-[3px]" style={{ backgroundColor: color }} />)}
        <span className="ml-1">{t('heatmap.more')}</span>
      </div>
      {tooltip.node}
    </div>
  );
}
