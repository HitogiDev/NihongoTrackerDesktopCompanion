import { useMemo, useState, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { openUrl } from '@tauri-apps/plugin-opener';
import {
  Book, BookOpen, Clapperboard, Clock3, CloudOff, ExternalLink, Flame, Gauge, Headphones,
  Layers, LineChart, RefreshCw, Scale, Star, Timer, Zap,
} from 'lucide-react';
import { Button } from '../components/ui/Button';
import DropdownSelect from '../components/ui/DropdownSelect';
import { EmptyState, ErrorState, ListSkeleton } from '../components/ui/Empty';
import { Page } from '../components/ui/Page';
import { ChartCard } from '../components/stats/ChartCard';
import { ChartsTab } from '../components/stats/ChartsTab';
import { Heatmap } from '../components/stats/Heatmap';
import { LocalNotice } from '../components/stats/LocalNotice';
import { CharsIcon, HeadlineCard, MetricCard } from '../components/stats/StatCards';
import { getMediaTypeColor } from '../constants/mediaColors';
import { useAccountDay, useUserStats } from '../hooks/useUserStats';
import { logTypeLabel, numberWithCommas } from '../lib/format';
import {
  balanceRatio, dailyTotals, EPISODE_TYPES, FILTER_TYPES, heatmapYear, overview, READING_TYPES, STAT_TYPES,
} from '../lib/stats';
import type { StatsRange, UserStats } from '../lib/types';
import { ipc } from '../lib/ipc';
import { useAppStore } from '../store/useAppStore';

const RANGES: StatsRange[] = ['today', 'week', 'month', 'year', 'total', 'custom'];
const TABS = [
  { id: 'overview', icon: Gauge },
  { id: 'charts', icon: LineChart },
] as const;
type Tab = (typeof TABS)[number]['id'];

/** A figure as the web writes it: at most `digits` decimals, comma thousands. */
const figure = (value: number, digits = 0) => numberWithCommas(Number((value || 0).toFixed(digits)));

export default function StatsScreen() {
  const { t } = useTranslation('stats');
  const online = useAppStore((s) => s.online);
  const server = useAppStore((s) => s.settings?.api_base_url ?? '');
  const username = useAppStore((s) => s.settings?.username ?? '');
  const [tab, setTab] = useState<Tab>('overview');
  const [range, setRange] = useState<StatsRange>('total');
  const [start, setStart] = useState('');
  const [end, setEnd] = useState('');
  /** Empty means every type. */
  const [types, setTypes] = useState<string[]>([]);
  const [immersedOnly, setImmersedOnly] = useState(false);

  const selected = useMemo(() => new Set<string>(types.length ? types : STAT_TYPES), [types]);
  const custom = range === 'custom';
  const query = useUserStats({
    timeRange: range,
    // In a fixed order, so the same choice is the same cache entry.
    ...(types.length ? { types: FILTER_TYPES.filter((type) => types.includes(type)) } : {}),
    ...(custom ? { start: start || undefined, end: end || undefined } : {}),
  });
  const data = query.data;
  const offlineCopy = useAppStore((s) => s.settings?.offline_stats ?? false);
  const account = useAccountDay(data?.local);
  const today = account.today(data?.timezone);

  const toggleType = (type: string) => setTypes((current) =>
    current.includes(type) ? current.filter((item) => item !== type) : [...current, type]);

  return (
    <Page
      title={t('title')}
      description={t('subtitle')}
      actions={
        <>
          <Button appearance="outline" size="sm" loading={query.isFetching} disabled={online !== true && !offlineCopy} onClick={() => void query.refetch()}>
            <RefreshCw className="h-4 w-4" />
            {t('refresh')}
          </Button>
          <Button appearance="outline" size="sm" onClick={() => void openUrl(`${server.replace(/\/$/, '')}/user/${encodeURIComponent(username)}/stats`)}>
            <ExternalLink className="h-4 w-4" />
            {t('openWeb')}
          </Button>
        </>
      }
    >
      <div className="space-y-3">
        <div className="flex flex-wrap items-center gap-3">
          <div role="tablist" className="join">
            {TABS.map(({ id, icon: Icon }) => (
              <button
                key={id}
                type="button"
                role="tab"
                aria-selected={tab === id}
                className={`join-item btn btn-sm ${tab === id ? 'btn-primary' : 'btn-outline'}`}
                onClick={() => setTab(id)}
              >
                <Icon className="h-4 w-4" />
                {t(`tabs.${id}`)}
              </button>
            ))}
          </div>
          <DropdownSelect className="select select-sm w-auto" aria-label={t('range.label')} value={range} onChange={(event) => setRange(event.target.value as StatsRange)}>
            {RANGES.map((value) => <option key={value} value={value}>{t(`range.${value}`)}</option>)}
          </DropdownSelect>
          {custom ? (
            <div className="flex flex-wrap items-center gap-2">
              <input type="date" className="input input-sm w-auto" aria-label={t('range.from')} value={start} max={end || today} onChange={(event) => setStart(event.target.value)} />
              <span className="text-base-content/50">–</span>
              <input type="date" className="input input-sm w-auto" aria-label={t('range.to')} value={end} min={start || undefined} max={today} onChange={(event) => setEnd(event.target.value)} />
            </div>
          ) : null}
          {tab === 'overview' ? (
            <label className="ml-auto flex cursor-pointer items-center gap-2 text-sm">
              {t('immersedOnly')}
              <input type="checkbox" className="checkbox checkbox-sm checkbox-secondary rounded-sm" checked={immersedOnly} onChange={(event) => setImmersedOnly(event.target.checked)} />
            </label>
          ) : null}
        </div>
        <div className="flex flex-wrap gap-1.5" role="group" aria-label={t('types.label')}>
          <button type="button" aria-pressed={!types.length} className={`btn btn-xs ${types.length ? 'btn-ghost' : 'btn-neutral'}`} onClick={() => setTypes([])}>
            {t('types.all')}
          </button>
          {FILTER_TYPES.map((type) => (
            <button
              key={type}
              type="button"
              aria-pressed={types.includes(type)}
              className={`btn btn-xs gap-1.5 ${types.includes(type) ? 'btn-neutral' : 'btn-ghost'}`}
              onClick={() => toggleType(type)}
            >
              <span className="h-2 w-2 rounded-full" style={{ backgroundColor: getMediaTypeColor(type) }} />
              {logTypeLabel(type)}
            </button>
          ))}
        </div>
      </div>

      {!data ? (
        online === false && (!offlineCopy || query.isError) ? (
          <div className="surface">
            <EmptyState
              icon={CloudOff}
              title={t('offline')}
              description={offlineCopy ? t('local.missing') : t('local.enable')}
              action={offlineCopy ? undefined : (
                <Button size="sm" onClick={() => void ipc.openAuxWindow('settings')}>{t('local.openSettings')}</Button>
              )}
            />
          </div>
        )
          : query.isError ? <div className="surface"><ErrorState title={t('loadFailed')} error={query.error} retrying={query.isFetching} onRetry={() => void query.refetch()} /></div>
            : <ListSkeleton rows={5} className="h-24" />
      ) : (
        <div className={`space-y-6 ${query.isPlaceholderData ? 'opacity-60' : ''}`} aria-busy={query.isPlaceholderData}>
          {query.isError ? <p role="alert" className="alert alert-warning text-sm">{t('stale')}</p> : null}
          {data.local ? <LocalNotice local={data.local} /> : null}
          {tab === 'overview'
            ? <Overview stats={data} selected={selected} types={types} range={range} immersedOnly={immersedOnly} today={today} weekStartsOn={account.weekStartsOn} />
            : <ChartsTab stats={data} selected={selected} types={types} range={range} today={today} weekStartsOn={account.weekStartsOn} />}
        </div>
      )}
    </Page>
  );
}

function Group({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="@container space-y-4">
      <h2 className="text-xs font-semibold uppercase tracking-[0.2em] text-base-content/70">{title}</h2>
      <div className="grid gap-4 @xl:grid-cols-2 @4xl:grid-cols-3">{children}</div>
    </section>
  );
}

/** The web's cards, in its groups and under its conditions. */
function Overview({ stats, selected, types, range, immersedOnly, today, weekStartsOn }: {
  stats: UserStats;
  selected: ReadonlySet<string>;
  types: string[];
  range: StatsRange;
  immersedOnly: boolean;
  today: string;
  weekStartsOn: number;
}) {
  const { t } = useTranslation('stats');
  const { totals, streaks } = stats;
  const extra = overview(stats, selected);
  const all = types.length === 0;
  const period = t(`period.${range}`);
  // How the hints name the chosen types.
  const descriptor = types.length === 1 ? logTypeLabel(types[0]).toLowerCase() : t('typeDescriptor.multiple');
  const named = types.length === 1 ? logTypeLabel(types[0]) : t('types.count', { count: types.length });

  const showReading = all || types.some((type) => READING_TYPES.has(type));
  const showPages = all || selected.has('manga') || selected.has('book');
  const episodeTypes = [...EPISODE_TYPES].filter((type) => selected.has(type));
  const showEpisodes = episodeTypes.length > 0;
  const only = episodeTypes.length === 1 ? episodeTypes[0] : null;
  const episodeUnit = only === 'movie' ? 'movies' : only === 'video' ? 'videos' : 'episodes';
  const episodeHint = episodeUnit === 'movies' ? 'hints.watchedMovies'
    : episodeUnit === 'videos' ? 'hints.watchedVideos' : 'hints.watchedEpisodes';

  return (
    <>
      <Group title={t('groups.totals')}>
        <HeadlineCard
          icon={Zap} tone="primary" label={t('cards.totalXp')} value={figure(totals.totalXp)}
          hint={all ? t('hints.xpAll', { period }) : t('hints.xp', { period, types: descriptor })}
        />
        <HeadlineCard
          icon={Clock3} tone="secondary" label={t('cards.timeSpent')} value={figure(totals.totalTimeHours, 1)} unit={t('units.hours')}
          hint={all ? t('hints.timeAll', { period }) : t('hints.time', { period, types: descriptor })}
        />
        <HeadlineCard
          icon={Layers} tone="accent" label={t('cards.logCount')} value={figure(totals.totalLogs)}
          hint={all ? t('hints.logCountAll') : t('hints.logCount', { types: named })}
          badge={all && totals.untrackedCount > 0 ? t('hints.untracked', { count: totals.untrackedCount }) : undefined}
        />
        <HeadlineCard
          icon={Timer} tone="secondary" label={t('cards.dailyAverage')} unit={t('units.hours')}
          value={figure(immersedOnly ? extra.hoursPerImmersedDay : totals.dailyAverageHours, 2)}
          hint={all ? t('hints.dailyAverageAll', { period }) : t('hints.dailyAverage', { period, types: descriptor })}
        />
      </Group>

      <Group title={t('groups.streaks')}>
        <HeadlineCard icon={Flame} tone="warning" label={t('cards.currentStreak')} value={figure(streaks.currentStreak)} unit={t('units.days')} hint={t('cards.currentStreakHint')} />
        <HeadlineCard icon={Star} tone="info" label={t('cards.longestStreak')} value={figure(streaks.longestStreak)} unit={t('units.days')} hint={t('cards.longestStreakHint')} />
      </Group>

      {all || showEpisodes ? (
        <Group title={t('groups.timeBreakdown')}>
          {all ? (
            <>
              <MetricCard icon={BookOpen} tone="info" title={t('cards.reading')} value={figure(totals.readingHours, 1)} unit={t('units.hours')} hint={t('cards.readingHint')} />
              <MetricCard icon={Headphones} tone="success" title={t('cards.listening')} value={figure(totals.listeningHours, 1)} unit={t('units.hours')} hint={t('cards.listeningHint')} />
              <MetricCard icon={Scale} tone="warning" title={t('cards.balance')} value={balanceRatio(totals.readingHours, totals.listeningHours)} hint={t('cards.balanceHint')} />
            </>
          ) : null}
          {showEpisodes ? (
            <MetricCard icon={Clapperboard} tone="accent" title={t(`episodeLabel.${episodeUnit}`)} value={figure(extra.episodes)} hint={t(episodeHint)} />
          ) : null}
        </Group>
      ) : null}

      {showReading || showPages ? (
        <Group title={t('groups.readingMetrics')}>
          {showReading ? (
            <>
              <MetricCard icon={Gauge} tone="primary" title={t('cards.avgReadingSpeed')} value={figure(extra.readingSpeed)} unit={t('units.charsPerHour')} hint={t('cards.avgReadingSpeedHint')} />
              <MetricCard
                icon={CharsIcon} tone="primary" title={t('cards.dailyAvgChars')} unit={t('units.chars')}
                value={figure(immersedOnly ? extra.charsPerImmersedDay : totals.dailyAverageChars)}
                hint={all ? t('hints.dailyCharsAll', { period }) : t('hints.dailyChars', { period, types: descriptor })}
              />
              <MetricCard icon={CharsIcon} tone="primary" title={t('cards.charsRead')} value={figure(totals.totalChars)} hint={all ? t('hints.charsAll') : t('hints.chars', { types: descriptor })} />
            </>
          ) : null}
          {showPages ? (
            <MetricCard icon={Book} tone="info" title={t('cards.pages')} value={figure(extra.pages)} hint={all ? t('hints.pagesAll') : t('hints.pages', { types: descriptor })} />
          ) : null}
        </Group>
      ) : null}

      <YearHeatmap types={types} today={today} weekStartsOn={weekStartsOn} />
    </>
  );
}

/** Any year of logs. It follows the type filter but not the period. */
function YearHeatmap({ types, today, weekStartsOn }: { types: string[]; today: string; weekStartsOn: number }) {
  const { t } = useTranslation('stats');
  const query = useUserStats({ timeRange: 'total' });
  const thisYear = Number(today.slice(0, 4));
  const [year, setYear] = useState(thisYear);
  const days = useMemo(
    () => dailyTotals((query.data?.statsByType ?? []).filter((stat) => !types.length || types.includes(stat.type))),
    [query.data, types],
  );
  const years = useMemo(() => {
    const logged = new Set([thisYear, year, ...[...days.keys()].map((key) => Number(key.slice(0, 4)))]);
    return [...logged].sort((a, b) => b - a);
  }, [days, thisYear, year]);
  const weeks = useMemo(() => heatmapYear(year, weekStartsOn), [year, weekStartsOn]);
  if (!query.data) return query.isLoading ? <ListSkeleton rows={1} className="h-40" /> : null;

  return (
    <ChartCard
      title={t('heatmap.yearTitle')}
      hint={t('heatmap.yearHint')}
      actions={
        <DropdownSelect className="select select-sm w-auto" aria-label={t('heatmap.year')} value={year} onChange={(event) => setYear(Number(event.target.value))}>
          {years.map((value) => <option key={value} value={value}>{value}</option>)}
        </DropdownSelect>
      }
    >
      <div className="flex">
        {/* Centred when it fits; a narrow window scrolls from January. */}
        <div className="mx-auto min-w-0"><Heatmap weeks={weeks} days={days} today={today} label={t('heatmap.label')} /></div>
      </div>
    </ChartCard>
  );
}
