// The web's Charts tab: the same groups, cards, sizes and controls.

import { useState, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { Activity, BarChart3, Clock3, LineChart as LineIcon, PieChart as PieIcon, TrendingUp, Zap, type LucideIcon } from 'lucide-react';
import { DifficultySpeedChart } from './charts/DifficultySpeedChart';
import { LineChart, lineDataset } from './charts/LineChart';
import { PieChart } from './charts/PieChart';
import { StackedBarChart } from './charts/StackedBarChart';
import { getMediaTypeColor } from '../../constants/mediaColors';
import { useThemeColors, withAlpha } from '../../hooks/useThemeColors';
import { logTypeLabel } from '../../lib/format';
import {
  pieSlices, progressSeries, speedLines, stackedSeries, type ChartRange, type ProgressMetric,
} from '../../lib/statCharts';
import { READING_TYPES } from '../../lib/stats';
import type { StatsRange, UserStats } from '../../lib/types';

export function ChartsTab({ stats, selected, types, range, today, weekStartsOn }: {
  stats: UserStats;
  selected: ReadonlySet<string>;
  /** The chosen types; empty means every type. */
  types: string[];
  range: StatsRange;
  today: string;
  weekStartsOn: number;
}) {
  const { t, i18n } = useTranslation('stats');
  const [metric, setMetric] = useState<ProgressMetric>('xp');
  const [view, setView] = useState<'line' | 'bar'>('line');
  const colors = useThemeColors(1);
  const locale = i18n.language;
  const chartRange: ChartRange = range === 'custom' ? 'total' : range;
  const chosen = stats.statsByType.filter((stat) => selected.has(stat.type));

  const showPies = chosen.filter((stat) => stat.count > 0).length > 1;
  const showReading = !types.length || types.some((type) => READING_TYPES.has(type));
  const speed = showReading
    ? speedLines(stats.readingSpeedData ?? [], { range: chartRange, today, locale })
    : null;
  const hasSpeed = showReading && Boolean(stats.readingSpeedData?.length);
  const difficulty = showReading ? stats.readingSpeedByDifficultyData ?? [] : [];

  const progress = progressSeries(chosen, { range: chartRange, today, metric, locale });
  const progressColor = types.length === 1 ? getMediaTypeColor(types[0]) : colors.primary;
  const stacked = view === 'bar'
    ? stackedSeries(chosen, {
      range: chartRange, today, metric, weekStartsOn, locale,
      weekOf: (day) => t('charts.weekOf', { day }),
    })
    : null;

  return (
    <div className="space-y-8">
      {showPies ? (
        <Group title={t('groups.chartDistribution')}>
          <div className="grid gap-4 @2xl:grid-cols-2 @4xl:grid-cols-3">
            <Card icon={PieIcon} title={t('cards.logCount')} height="h-64">
              <PieChart slices={pieSlices(chosen, (stat) => stat.count)} valueFormat="logs" />
            </Card>
            <Card icon={Clock3} title={t('charts.timeDistribution')} height="h-64">
              <PieChart slices={pieSlices(chosen, (stat) => stat.totalTimeHours)} valueFormat="hours" />
            </Card>
            <Card icon={Zap} title={t('charts.xpDistribution')} height="h-64">
              <PieChart slices={pieSlices(chosen, (stat) => stat.totalXp)} valueFormat="xp" />
            </Card>
          </div>
        </Group>
      ) : null}

      {hasSpeed || difficulty.length ? (
        <Group title={t('groups.chartReading')}>
          {hasSpeed ? (
            <Card icon={TrendingUp} title={t('charts.readingSpeedOverTime')} height="h-[400px]" large>
              {speed ? (
                <LineChart data={{
                  labels: speed.labels,
                  datasets: speed.datasets.map((line) => {
                    const color = getMediaTypeColor(line.type);
                    return lineDataset(logTypeLabel(line.type), line.data, color, withAlpha(color, 0.16));
                  }),
                }} />
              ) : <div className="alert alert-info">{t('speed.empty')}</div>}
            </Card>
          ) : null}
          {difficulty.length ? (
            <Card icon={TrendingUp} title={t('charts.readingSpeedByDifficulty')} height="h-[400px]" large>
              <DifficultySpeedChart data={difficulty} />
            </Card>
          ) : null}
        </Group>
      ) : null}

      <Group title={t('groups.chartProgress')}>
        <Card
          icon={Activity}
          title={t('charts.progressTimeline')}
          height="h-[450px]"
          large
          actions={
            <>
              <Toggle
                label={t('charts.metric')} value={metric} onChange={setMetric}
                options={[{ value: 'xp', label: 'XP', icon: Zap }, { value: 'hours', label: t('charts.hours'), icon: Clock3 }]}
              />
              <Toggle
                label={t('charts.view')} value={view} onChange={setView}
                options={[{ value: 'line', label: t('charts.line'), icon: LineIcon }, { value: 'bar', label: t('charts.bar'), icon: BarChart3 }]}
              />
            </>
          }
        >
          {view === 'line' ? (
            <LineChart data={{
              labels: progress.labels,
              datasets: [lineDataset(
                t(metric === 'xp' ? 'charts.xpEarned' : 'charts.hoursSpent'),
                progress.values, progressColor, withAlpha(progressColor, 0.16),
              )],
            }} />
          ) : stacked ? <StackedBarChart series={stacked} metric={metric} />
            : <div className="alert alert-info">{t('stacked.noData')}</div>}
        </Card>
      </Group>
    </div>
  );
}

function Group({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="@container space-y-4">
      <h2 className="text-xs font-semibold uppercase tracking-[0.2em] text-base-content/70">{title}</h2>
      {children}
    </section>
  );
}

function Card({ icon: Icon, title, height, large = false, actions, children }: {
  icon: LucideIcon;
  title: string;
  height: string;
  large?: boolean;
  actions?: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className="surface min-w-0 p-5 sm:p-6">
      <div className="mb-4 flex flex-wrap items-center justify-between gap-3">
        <h3 className={`flex items-center gap-2 font-semibold ${large ? 'text-xl' : 'text-lg'}`}>
          <Icon className={`shrink-0 text-primary ${large ? 'h-6 w-6' : 'h-5 w-5'}`} />
          {title}
        </h3>
        {actions ? <div className="flex flex-wrap items-center gap-3">{actions}</div> : null}
      </div>
      <div className={`relative w-full ${height}`}>{children}</div>
    </div>
  );
}

function Toggle<T extends string>({ label, value, options, onChange }: {
  label: string;
  value: T;
  options: { value: T; label: string; icon: LucideIcon }[];
  onChange: (value: T) => void;
}) {
  return (
    <div className="flex items-center gap-2">
      <span className="text-sm text-base-content/70">{label}</span>
      <div className="join" role="group" aria-label={label}>
        {options.map((option) => (
          <button
            key={option.value}
            type="button"
            aria-pressed={value === option.value}
            className={`join-item btn btn-sm ${value === option.value ? 'btn-primary' : 'btn-outline'}`}
            onClick={() => onChange(option.value)}
          >
            <option.icon className="h-4 w-4" />
            {option.label}
          </button>
        ))}
      </div>
    </div>
  );
}
