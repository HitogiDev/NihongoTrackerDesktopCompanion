import { useMemo, useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { useTranslation } from 'react-i18next';
import { Link } from 'react-router-dom';
import { ArrowRight, Flag } from 'lucide-react';
import { ErrorState, ListSkeleton } from '../ui/Empty';
import { useElementWidth } from '../../hooks/useElementWidth';
import { useAccountDay, useUserStats } from '../../hooks/useUserStats';
import { ipc } from '../../lib/ipc';
import { formatMinutes } from '../../lib/format';
import { dayMarks } from '../../lib/library';
import { dailyTotals, heatmapLayout, heatmapWeeks, summarizeDays, HEATMAP_GAP, HEATMAP_MAX_WEEKS } from '../../lib/stats';
import { Heatmap, markColor } from './Heatmap';

const MARKS_KEY = 'dashboard:heatmap-marks';

function storedMarks(): { started: boolean; finished: boolean } {
  try {
    const raw = JSON.parse(localStorage.getItem(MARKS_KEY) ?? 'null') as { started?: unknown; finished?: unknown } | null;
    return { started: raw?.started !== false, finished: raw?.finished !== false };
  } catch {
    return { started: true, finished: true };
  }
}

/** The home screen's heatmap, with figures for exactly the weeks it shows. */
export function ActivityOverview() {
  const { t } = useTranslation(['stats', 'common']);
  const query = useUserStats({ timeRange: 'total' });
  const account = useAccountDay(query.data?.local);
  const progress = useQuery({ queryKey: ['library-progress'], queryFn: ipc.libraryProgress, retry: false, staleTime: 60_000 });
  const [ref, width] = useElementWidth<HTMLElement>();
  const [shown, setShown] = useState(storedMarks);
  const days = useMemo(() => dailyTotals(query.data?.statsByType ?? []), [query.data]);
  const today = account.today(query.data?.timezone);
  const timezone = account.timezone(query.data?.timezone);
  const layout = heatmapLayout(width);
  const weeks = useMemo(() => heatmapWeeks(today, layout.weeks, account.weekStartsOn), [today, layout.weeks, account.weekStartsOn]);
  const visible = useMemo(() => new Set(weeks.flat().filter((key): key is string => key !== null)), [weeks]);
  const summary = useMemo(() => summarizeDays(days, [...visible]), [days, visible]);
  const marks = useMemo(
    () => dayMarks(progress.data?.works ?? [], timezone, account.dayStartHour),
    [progress.data, timezone, account.dayStartHour],
  );
  // The media of the marks in view, for the color legend.
  const markTypes = useMemo(() => {
    const types = new Set<string>();
    for (const [key, mark] of marks) {
      if (!visible.has(key)) continue;
      if (shown.started) mark.started.forEach((work) => types.add(work.mediaType));
      if (shown.finished) mark.finished.forEach((work) => types.add(work.mediaType));
    }
    return [...types];
  }, [marks, visible, shown]);
  const anyMarks = useMemo(() => [...marks.keys()].some((key) => visible.has(key)), [marks, visible]);

  const toggle = (kind: 'started' | 'finished') => {
    setShown((current) => {
      const next = { ...current, [kind]: !current[kind] };
      try {
        localStorage.setItem(MARKS_KEY, JSON.stringify(next));
      } catch {
        // Without storage both marks come back next time.
      }
      return next;
    });
  };

  // Offline with nothing cached: the dashboard's own notice already says why.
  if (!query.data && !query.isLoading && !query.isError) return null;

  const streaks = query.data?.streaks;
  const figures = [
    layout.weeks === HEATMAP_MAX_WEEKS
      ? t('home.daysYear', { count: summary.activeDays })
      : t('home.daysWeeks', { count: summary.activeDays, weeks: layout.weeks }),
    formatMinutes(summary.minutes),
    streaks ? t('home.streak', { count: streaks.currentStreak }) : null,
    streaks ? t('home.best', { count: streaks.longestStreak }) : null,
  ].filter(Boolean).join(' · ');

  return (
    <section ref={ref} className="space-y-3" aria-labelledby="dashboard-activity">
      <div className="flex items-center justify-between gap-3">
        <div className="flex flex-wrap items-baseline gap-x-2">
          <h2 id="dashboard-activity" className="text-base font-semibold">{t('home.title')}</h2>
          {query.data?.local ? <span className="text-xs text-base-content/60">{t('local.badge')}</span> : null}
        </div>
        <Link to="/stats" className="btn btn-ghost btn-xs">{t('home.more')}<ArrowRight className="h-3.5 w-3.5" /></Link>
      </div>
      <div className="surface p-4">
        {query.isError && !query.data ? (
          <ErrorState compact title={t('loadFailed')} error={query.error} retrying={query.isFetching} onRetry={() => void query.refetch()} />
        ) : !query.data ? <ListSkeleton rows={3} className="h-8" /> : (
          <div className="space-y-3">
            <p className="text-right text-xs text-base-content/70">{figures}</p>
            <div className="flex justify-center">
              <Heatmap
                weeks={weeks}
                days={days}
                today={today}
                label={t('heatmap.label')}
                cell={layout.cell}
                gap={HEATMAP_GAP}
                marks={marks}
                showStarted={shown.started}
                showFinished={shown.finished}
              />
            </div>
            {anyMarks ? (
              <div className="flex flex-wrap items-center justify-between gap-3 border-t border-base-300/60 pt-3 text-xs text-base-content/70">
                <ul className="flex flex-wrap items-center gap-x-3 gap-y-1" aria-label={t('heatmap.markColors')}>
                  {markTypes.map((type) => (
                    <li key={type} className="flex items-center gap-1.5">
                      <span className="h-2.5 w-2.5 rounded-full" style={{ backgroundColor: markColor(type) }} aria-hidden="true" />
                      {t(`common:logType.${type}`, { defaultValue: type })}
                    </li>
                  ))}
                </ul>
                <div className="flex flex-wrap items-center gap-4">
                  <label className="flex cursor-pointer items-center gap-1.5">
                    <input type="checkbox" className="checkbox checkbox-primary checkbox-xs" checked={shown.started} onChange={() => toggle('started')} />
                    <span className="h-2 w-2 rounded-full bg-base-content/70" aria-hidden="true" />
                    {t('heatmap.started')}
                  </label>
                  <label className="flex cursor-pointer items-center gap-1.5">
                    <input type="checkbox" className="checkbox checkbox-primary checkbox-xs" checked={shown.finished} onChange={() => toggle('finished')} />
                    <Flag className="h-3 w-3 fill-current" aria-hidden="true" />
                    {t('heatmap.finished')}
                  </label>
                </div>
              </div>
            ) : null}
          </div>
        )}
      </div>
    </section>
  );
}
