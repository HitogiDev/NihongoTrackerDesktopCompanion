import { Pie } from 'react-chartjs-2';
import { useTranslation } from 'react-i18next';
import './setup';
import { getMediaTypeColor } from '../../../constants/mediaColors';
import { useThemeColors } from '../../../hooks/useThemeColors';
import { logTypeLabel } from '../../../lib/format';

export type PieValueFormat = 'hours' | 'xp' | 'logs';

export function PieChart({ slices, valueFormat }: {
  slices: { type: string; value: number }[];
  valueFormat: PieValueFormat;
}) {
  const { t } = useTranslation('stats');
  const colors = useThemeColors(1);

  const describe = (value: number) => {
    if (valueFormat === 'xp') return `${value} XP`;
    if (valueFormat === 'logs') return t('charts.logs', { count: value });
    const minutes = Math.max(0, Math.round(value * 60));
    return `${Math.floor(minutes / 60)}h ${minutes % 60}m`;
  };
  const fill = slices.map((slice) => getMediaTypeColor(slice.type));

  return (
    <Pie
      data={{
        labels: slices.map((slice) => logTypeLabel(slice.type)),
        datasets: [{ data: slices.map((slice) => slice.value), backgroundColor: fill, borderColor: fill, borderWidth: 1 }],
      }}
      options={{
        responsive: true,
        maintainAspectRatio: false,
        plugins: {
          legend: { position: 'right', labels: { color: colors.baseContent, font: { size: 12 } } },
          tooltip: { callbacks: { label: (context) => `${context.label} ${describe(context.parsed)}` } },
        },
      }}
    />
  );
}
