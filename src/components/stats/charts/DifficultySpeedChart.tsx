import { useState } from 'react';
import { Scatter } from 'react-chartjs-2';
import { useTranslation } from 'react-i18next';
import { ZOOM } from './setup';
import { getMediaTypeColor } from '../../../constants/mediaColors';
import { useThemeColors } from '../../../hooks/useThemeColors';
import { logTypeLabel, numberWithCommas } from '../../../lib/format';
import { difficultyPoints, type DifficultyPoint } from '../../../lib/statCharts';
import type { UserStats } from '../../../lib/types';

const TYPES = ['light-novel', 'reading', 'manga', 'vn', 'game', 'book'];

export function DifficultySpeedChart({ data }: {
  data: NonNullable<UserStats['readingSpeedByDifficultyData']>;
}) {
  const { t } = useTranslation('stats');
  const [view, setView] = useState<'log' | 'media'>('log');
  const colors = useThemeColors(1);
  const faded = useThemeColors(0.16);
  const points = difficultyPoints(data, view, t('charts.unknownMedia'));

  const datasets = TYPES.map((type) => {
    const color = getMediaTypeColor(type);
    return {
      label: logTypeLabel(type),
      data: points.filter((point) => point.type === type),
      backgroundColor: color,
      borderColor: color,
      pointRadius: 4,
      pointHoverRadius: 6,
      pointBorderWidth: 1,
      pointHitRadius: 12,
    };
  }).filter((dataset) => dataset.data.length > 0);

  return (
    <div className="flex h-full w-full flex-col">
      <div className="join mb-4">
        {(['log', 'media'] as const).map((mode) => (
          <button
            key={mode}
            type="button"
            className={`join-item btn btn-sm ${view === mode ? 'btn-primary' : ''}`}
            aria-pressed={view === mode}
            onClick={() => setView(mode)}
          >
            {t(mode === 'log' ? 'charts.byLog' : 'charts.byMediaAverage')}
          </button>
        ))}
      </div>
      <div className="relative min-h-0 flex-1">
        <Scatter
          data={{ datasets }}
          options={{
            responsive: true,
            maintainAspectRatio: false,
            interaction: { mode: 'nearest', intersect: true },
            plugins: {
              legend: { position: 'right', labels: { color: colors.baseContent, font: { size: 12 } } },
              tooltip: {
                callbacks: {
                  label: (context) => {
                    const point = context.raw as DifficultyPoint;
                    const count = view === 'media' && point.logCount > 1
                      ? ` (${t('charts.tooltipLogCount', { count: point.logCount })})`
                      : '';
                    return `${t('charts.tooltipMedia', { value: point.mediaTitle })}${count}: ${t('charts.tooltipDifficulty', { value: point.x.toFixed(1) })}, ${t('charts.tooltipSpeed', { value: numberWithCommas(Math.round(point.y)) })}`;
                  },
                },
              },
              zoom: {
                limits: { x: { min: 0, max: 100 }, y: { min: 0, max: 'original' } },
                pan: { enabled: true, mode: 'xy' },
                zoom: { ...ZOOM, mode: 'xy' },
              },
            },
            scales: {
              x: {
                type: 'linear',
                min: 0,
                max: 100,
                title: { display: true, text: t('charts.difficultyAxis'), color: colors.baseContent },
                ticks: { color: colors.baseContent, precision: 0, callback: (value) => `${Math.round(Number(value))}%` },
                grid: { color: faded.baseContent },
              },
              y: {
                min: 0,
                beginAtZero: true,
                title: { display: true, text: t('charts.readingSpeedAxis'), color: colors.baseContent },
                ticks: { color: colors.baseContent, callback: (value) => numberWithCommas(Math.round(Number(value))) },
                grid: { color: faded.baseContent },
              },
            },
          }}
        />
      </div>
    </div>
  );
}
