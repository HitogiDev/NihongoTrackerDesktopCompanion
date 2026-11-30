import { Line } from 'react-chartjs-2';
import type { ChartData } from 'chart.js';
import { ZOOM } from './setup';
import { useThemeColors } from '../../../hooks/useThemeColors';

/** A filled line, styled like the web's. */
export function lineDataset(label: string, data: number[], color: string, fill: string) {
  return {
    label,
    data,
    fill: true,
    spanGaps: true,
    pointRadius: 3,
    pointHoverRadius: 4,
    pointBorderWidth: 0,
    pointHitRadius: 12,
    pointBackgroundColor: color,
    pointBorderColor: color,
    pointHoverBackgroundColor: color,
    pointHoverBorderColor: color,
    borderColor: color,
    borderWidth: 3,
    backgroundColor: fill,
    tension: 0.35,
    cubicInterpolationMode: 'monotone' as const,
  };
}

export function LineChart({ data }: { data: ChartData<'line', number[]> }) {
  const colors = useThemeColors(1);
  const faded = useThemeColors(0.16);
  return (
    <div className="relative h-full w-full">
      <Line
        data={data}
        options={{
          responsive: true,
          maintainAspectRatio: false,
          interaction: { mode: 'index', intersect: false, axis: 'xy' },
          plugins: {
            legend: { position: 'right', labels: { color: colors.baseContent, font: { size: 12 } } },
            zoom: { pan: { enabled: true, mode: 'x' }, zoom: { ...ZOOM, mode: 'x' } },
          },
          scales: {
            x: { grid: { display: false }, ticks: { color: colors.baseContent, maxTicksLimit: 10 } },
            y: { grid: { color: faded.baseContent }, ticks: { color: colors.baseContent } },
          },
        }}
      />
    </div>
  );
}
