import { useTranslation } from 'react-i18next';
import { Clock, Languages, Sparkles, TrendingDown, TrendingUp } from 'lucide-react';
import { SectionTitle, StatTile } from '../ui/Page';
import { useAccountDay, useUserStats } from '../../hooks/useUserStats';
import { formatDuration, numberWithCommas } from '../../lib/format';
import { change, weekRanges } from '../../lib/weeklyRecap';

/** This week so far next to the whole last week, from the same stats as the web. */
export function WeeklyRecap() {
  const { t } = useTranslation('stats');
  const total = useUserStats({ timeRange: 'total' });
  const account = useAccountDay(total.data?.local);
  const ranges = weekRanges(account.today(total.data?.timezone), account.weekStartsOn);
  const now = useUserStats({ timeRange: 'custom', ...ranges.thisWeek });
  const before = useUserStats({ timeRange: 'custom', ...ranges.lastWeek });
  if (!now.data || !before.data) return null;

  const a = now.data.totals;
  const b = before.data.totals;
  const delta = (current: number, previous: number) => {
    const percent = change(current, previous);
    if (percent === null) return t('recap.noBase');
    const Icon = percent >= 0 ? TrendingUp : TrendingDown;
    return (
      <span className={percent >= 0 ? 'inline-flex items-center gap-1 text-success' : 'inline-flex items-center gap-1 text-base-content/70'}>
        <Icon className="w-3 h-3" aria-hidden="true" />
        {t('recap.vsLast', { percent: percent > 0 ? `+${percent}` : String(percent) })}
      </span>
    );
  };

  return (
    <section className="space-y-3" aria-labelledby="weekly-recap">
      <SectionTitle aside={<span className="text-xs text-base-content/70">{t('recap.days', { count: ranges.days })}</span>}>
        <span id="weekly-recap">{t('recap.title')}</span>
      </SectionTitle>
      <div className="grid gap-3 grid-cols-1 sm:grid-cols-3">
        <StatTile
          label={t('recap.time')}
          icon={Clock}
          value={formatDuration(Math.round(a.totalTimeHours * 3600))}
          hint={delta(a.totalTimeHours, b.totalTimeHours)}
        />
        <StatTile
          label={t('recap.chars')}
          icon={Languages}
          value={numberWithCommas(a.totalChars)}
          hint={delta(a.totalChars, b.totalChars)}
        />
        <StatTile
          label={t('recap.xp')}
          icon={Sparkles}
          value={numberWithCommas(a.totalXp)}
          hint={delta(a.totalXp, b.totalXp)}
        />
      </div>
    </section>
  );
}
