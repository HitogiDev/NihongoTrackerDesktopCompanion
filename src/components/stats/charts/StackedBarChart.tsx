import { Bar } from 'react-chartjs-2';
import { useTranslation } from 'react-i18next';
import { ZOOM } from './setup';
import { getMediaTypeColor } from '../../../constants/mediaColors';
import { useThemeColors } from '../../../hooks/useThemeColors';
import { logTypeLabel } from '../../../lib/format';
import type { ProgressMetric, stackedSeries } from '../../../lib/statCharts';

export function StackedBarChart({ series, metric }: {
  series: NonNullable<ReturnType<typeof stackedSeries>>;
  metric: ProgressMetric;
}) {
  const { t, i18n } = useTranslation('stats');
  const colors = useThemeColors(1);
  const faded = useThemeColors(0.16);
  const number = (value: number) => value.toLocaleString(i18n.language);

  return (
    <div className="relative h-full w-full">
      <Bar
        data={{
          labels: series.labels,
          datasets: series.datasets.map((dataset) => ({
            label: logTypeLabel(dataset.type),
            data: dataset.data,
            backgroundColor: getMediaTypeColor(dataset.type),
          })),
        }}
        options={{
          responsive: true,
          maintainAspectRatio: false,
          interaction: { mode: 'index', axis: 'xy', intersect: false },
          plugins: {
            legend: {
              position: 'right',
              labels: { color: colors.baseContent, font: { size: 12 }, boxWidth: 28, boxHeight: 10 },
            },
            tooltip: {
              mode: 'index',
              intersect: false,
              backgroundColor: colors.base100,
              titleColor: colors.baseContent,
              bodyColor: colors.baseContent,
              borderColor: faded.baseContent,
              borderWidth: 1,
              callbacks: {
                label: (context) => {
                  const value = context.parsed.y ?? 0;
                  const amount = metric === 'xp'
                    ? `${number(value)} XP`
                    : t('charts.hoursValue', { value: value.toFixed(1) });
                  return `${context.dataset.label}: ${amount}`;
                },
              },
            },
            zoom: { pan: { enabled: true, mode: 'x' }, zoom: { ...ZOOM, mode: 'x' } },
          },
          scales: {
            x: {
              stacked: true,
              grid: { display: false },
              ticks: { color: colors.baseContent, autoSkip: true, maxTicksLimit: 10, maxRotation: 0, minRotation: 0 },
            },
            y: {
              stacked: true,
              beginAtZero: true,
              grid: { color: faded.baseContent },
              ticks: {
                color: colors.baseContent,
                callback: (value) => (metric === 'xp' ? number(Number(value)) : `${Number(value).toFixed(1)}h`),
              },
            },
          },
        }}
      />
    </div>
  );
}
