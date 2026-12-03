import { useMemo, useState, type KeyboardEvent } from 'react';
import { useTranslation } from 'react-i18next';
import { addDays, heatLevel, keyToDate, type DayTotal } from '../../lib/stats';
import { formatMinutes } from '../../lib/format';
import { useChartTooltip } from './ChartTooltip';
import { formatDay, formatNumber } from './format';

// One hue, from the empty cell to the full accent: it shows magnitude.
const LEVELS = [0, 30, 52, 76, 100].map((share) => share === 0
  ? 'color-mix(in oklab, var(--color-base-content) 9%, var(--color-base-100))'
  : `color-mix(in oklab, var(--color-primary) ${share}%, var(--color-base-100))`);

const ARROWS: Record<string, number> = { ArrowLeft: -7, ArrowRight: 7, ArrowUp: -1, ArrowDown: 1 };

/** Days as cells, a week to a column, shaded by the day's XP. The grid is one
 *  tab stop; the arrow keys walk it. */
export function Heatmap({ weeks, days, today, label }: {
  weeks: (string | null)[][];
  days: Map<string, DayTotal>;
  today: string;
  label: string;
}) {
  const { t } = useTranslation('stats');
  const tooltip = useChartTooltip();
  const keys = useMemo(() => weeks.flat().filter((key): key is string => key !== null), [weeks]);
  const [cursor, setCursor] = useState<string | null>(null);
  const active = cursor && keys.includes(cursor) ? cursor
    : keys.includes(today) ? today : keys[keys.length - 1];
  const max = useMemo(() => keys.reduce((top, key) => Math.max(top, days.get(key)?.xp ?? 0), 0), [keys, days]);

  const describe = (key: string) => {
    const day = days.get(key);
    return day
      ? t('heatmap.day', { xp: formatNumber(day.xp), time: formatMinutes(day.minutes), count: day.logs })
      : t('heatmap.noLogs');
  };
  const reveal = (cell: Element, key: string) => tooltip.show(cell, <>
    <p className="font-semibold">{formatDay(key)}{key === today ? ` · ${t('heatmap.today')}` : ''}</p>
    <p className="text-base-content/70">{describe(key)}</p>
  </>);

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
  // A name over one of the last columns runs past the grid; leave it room, or
  // the scroller below sees overflow and shows a scrollbar for a few pixels.
  const tail = months[weeks.length - 1] ? 'pr-5' : months[weeks.length - 2] ? 'pr-2' : '';

  return (
    <div className="min-w-0">
      <div className="flex gap-1.5 overflow-x-auto p-1">
        <div className="grid shrink-0 grid-rows-[1rem_repeat(7,0.75rem)] gap-[3px] text-[10px] leading-3 text-base-content/55" aria-hidden="true">
          <span />
          {rows.map((key, row) => (
            <span key={row}>{key && row % 2 === 0 ? formatDay(key, { weekday: 'short' }) : ''}</span>
          ))}
        </div>
        <div role="group" aria-label={label} className={`flex gap-[3px] ${tail}`} onKeyDown={onKeyDown} onMouseLeave={tooltip.hide}>
          {weeks.map((week, column) => {
            const month = months[column];
            return (
              <div key={column} className="grid grid-rows-[1rem_repeat(7,0.75rem)] gap-[3px]">
                <span className="w-3 whitespace-nowrap text-[10px] leading-4 text-base-content/55" aria-hidden="true">
                  {month ? formatDay(month, keyToDate(month).getUTCMonth() === 0
                    ? { month: 'short', year: '2-digit' } : { month: 'short' }) : ''}
                </span>
                {week.map((key, row) => key === null ? <span key={row} className="h-3 w-3" /> : (
                  <button
                    key={row}
                    type="button"
                    data-day={key}
                    tabIndex={key === active ? 0 : -1}
                    aria-label={`${formatDay(key)}: ${describe(key)}`}
                    className={`block h-3 w-3 rounded-[3px] focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-base-content ${key === today ? 'ring-1 ring-base-content/70' : ''}`}
                    style={{ backgroundColor: LEVELS[heatLevel(days.get(key)?.xp ?? 0, max)] }}
                    onMouseEnter={(event) => reveal(event.currentTarget, key)}
                    onFocus={(event) => { setCursor(key); reveal(event.currentTarget, key); }}
                    onBlur={tooltip.hide}
                  />
                ))}
              </div>
            );
          })}
        </div>
      </div>
      <div className="mt-2 flex items-center justify-end gap-1 text-[11px] text-base-content/60">
        <span className="mr-1">{t('heatmap.less')}</span>
        {LEVELS.map((color) => <span key={color} className="h-3 w-3 rounded-[3px]" style={{ backgroundColor: color }} />)}
        <span className="ml-1">{t('heatmap.more')}</span>
      </div>
      {tooltip.node}
    </div>
  );
}
