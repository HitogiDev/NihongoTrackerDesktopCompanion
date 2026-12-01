import { useTranslation } from 'react-i18next';
import { HardDrive } from 'lucide-react';
import type { UserStats } from '../../lib/types';

/** Says when the figures come from the offline copy, and how old it is. */
export function LocalNotice({ local }: { local: NonNullable<UserStats['local']> }) {
  const { t, i18n } = useTranslation('stats');
  const date = new Date(local.syncedAt).toLocaleString(i18n.language, { dateStyle: 'medium', timeStyle: 'short' });
  return (
    <p role="status" className="alert alert-info alert-soft text-sm">
      <HardDrive className="h-4 w-4 shrink-0" />
      <span>
        {t('local.notice', { date })}
        {local.queued > 0 ? ` ${t('local.queued', { count: local.queued })}` : ''}
      </span>
    </p>
  );
}
