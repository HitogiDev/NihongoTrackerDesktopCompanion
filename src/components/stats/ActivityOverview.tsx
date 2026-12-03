import { useMemo } from 'react';
import { useTranslation } from 'react-i18next';
import { Link } from 'react-router-dom';
import { ArrowRight } from 'lucide-react';
import { ErrorState, ListSkeleton } from '../ui/Empty';
import { useElementWidth } from '../../hooks/useElementWidth';
import { useAccountDay, useUserStats } from '../../hooks/useUserStats';
import { formatMinutes } from '../../lib/format';
import { dailyTotals, heatmapWeeks, summarizeDays } from '../../lib/stats';
import { Heatmap } from './Heatmap';
import { formatDay, formatNumber } from './format';

const MIN_WEEKS = 12;
const MAX_WEEKS = 53;

/** The home screen's heatmap, with figures for exactly the weeks it shows. */
export function ActivityOverview() {
  const { t } = useTranslation('stats');
  const query = useUserStats({ timeRange: 'total' });
  const account = useAccountDay(query.data?.local);
  const [ref, width] = useElementWidth<HTMLElement>();
  const days = useMemo(() => dailyTotals(query.data?.statsByType ?? []), [query.data]);
  const today = account.today(query.data?.timezone);
  // A column is 15 px; the weekday names, the card's padding and room for a
  // month name over the last column take about 96.
  const count = Math.min(MAX_WEEKS, Math.max(MIN_WEEKS, Math.floor((width - 96) / 15)));
  const weeks = useMemo(() => heatmapWeeks(today, count, account.weekStartsOn), [today, count, account.weekStartsOn]);
  const summary = useMemo(
    () => summarizeDays(days, weeks.flat().filter((key): key is string => key !== null)),
    [days, weeks],
  );

  // Offline with nothing cached: the dashboard's own notice already says why.
  if (!query.data && !query.isLoading && !query.isError) return null;

  const figures = [
    { label: t('home.activeDays'), value: formatNumber(summary.activeDays) },
    { label: t('home.time'), value: formatMinutes(summary.minutes) },
    { label: t('home.xp'), value: formatNumber(summary.xp) },
    {
      label: t('home.bestDay'),
      value: summary.best ? formatNumber(summary.best.xp) : '—',
      hint: summary.best ? formatDay(summary.best.key, { day: 'numeric', month: 'short', year: 'numeric' }) : undefined,
    },
  ];

  return (
    <section ref={ref} className="space-y-3" aria-labelledby="dashboard-activity">
      <div className="flex items-center justify-between gap-3">
        <div className="flex flex-wrap items-baseline gap-x-2">
          <h2 id="dashboard-activity" className="text-base font-semibold">{t('home.title')}</h2>
          <span className="text-xs text-base-content/60">
            {t('home.scope', { count })}{query.data?.local ? ` · ${t('local.badge')}` : ''}
          </span>
        </div>
        <Link to="/stats" className="btn btn-ghost btn-xs">{t('home.more')}<ArrowRight className="h-3.5 w-3.5" /></Link>
      </div>
      <div className="surface p-4">
        {query.isError && !query.data ? (
          <ErrorState compact title={t('loadFailed')} error={query.error} retrying={query.isFetching} onRetry={() => void query.refetch()} />
        ) : !query.data ? <ListSkeleton rows={3} className="h-8" /> : (
          <div className="space-y-4">
            <div className="flex justify-center">
              <Heatmap weeks={weeks} days={days} today={today} label={t('heatmap.label')} />
            </div>
            <dl className="grid grid-cols-2 gap-3 border-t border-base-300/60 pt-3 sm:grid-cols-4">
              {figures.map((figure) => (
                <div key={figure.label} className="min-w-0">
                  <dt className="text-xs text-base-content/60">{figure.label}</dt>
                  <dd className="text-lg font-bold tabular-nums">{figure.value}</dd>
                  {figure.hint ? <dd className="text-xs text-base-content/60">{figure.hint}</dd> : null}
                </div>
              ))}
            </dl>
          </div>
        )}
      </div>
    </section>
  );
}
