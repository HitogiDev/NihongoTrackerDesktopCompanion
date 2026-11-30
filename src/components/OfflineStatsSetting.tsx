import { useEffect, useState } from 'react';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { useTranslation } from 'react-i18next';
import { listen } from '@tauri-apps/api/event';
import { RefreshCw } from 'lucide-react';
import { Button } from './ui/Button';
import { Toggle } from './ui/Field';
import { events, ipc } from '../lib/ipc';
import { useAppStore } from '../store/useAppStore';
import { toast } from '../store/useToastStore';

const KEY = ['local-stats-status'];

function formatBytes(bytes: number, locale: string): string {
  const [value, unit] = bytes < 1024 * 1024
    ? [Math.max(1, Math.round(bytes / 1024)), 'kilobyte']
    : [bytes / (1024 * 1024), 'megabyte'];
  return new Intl.NumberFormat(locale, { style: 'unit', unit, maximumFractionDigits: 1 }).format(value);
}

/** The offline stats switch, with what the copy weighs and how old it is.
 *  Settings and the guided setup show the same one. */
export function OfflineStatsSetting() {
  const { t, i18n } = useTranslation('settings');
  const enabled = useAppStore((s) => s.settings?.offline_stats ?? false);
  const updateSettings = useAppStore((s) => s.updateSettings);
  const queryClient = useQueryClient();
  const [updating, setUpdating] = useState(false);
  const { data: status } = useQuery({ queryKey: KEY, queryFn: () => ipc.localStatsStatus(), networkMode: 'always' });

  useEffect(() => {
    const off = listen(events.localStats, (event) => queryClient.setQueryData(KEY, event.payload));
    return () => { void off.then((fn) => fn()); };
  }, [queryClient]);

  async function updateNow() {
    setUpdating(true);
    try {
      queryClient.setQueryData(KEY, await ipc.localStatsSync());
    } catch (error) {
      toast.error(t('offlineStats.failed', { message: String(error) }));
    } finally {
      setUpdating(false);
    }
  }

  const busy = updating || Boolean(status?.syncing);

  return (
    <div>
      <Toggle
        label={t('offlineStats.label')}
        description={t('offlineStats.hint')}
        checked={enabled}
        onChange={(value) => void updateSettings({ offline_stats: value })}
      />
      {enabled ? (
        <div className="flex flex-wrap items-center gap-x-3 gap-y-2 px-3 pb-3 text-xs text-base-content/70">
          <span className="min-w-0 flex-1" aria-live="polite">
            {busy ? t('offlineStats.downloading')
              : status?.syncedAt
                ? t('offlineStats.copy', {
                  count: status.logs,
                  size: formatBytes(status.bytes, i18n.language),
                  date: new Date(status.syncedAt).toLocaleString(i18n.language, { dateStyle: 'medium', timeStyle: 'short' }),
                })
                : t('offlineStats.none')}
            {!busy && status?.error ? <span className="block text-warning">{t('offlineStats.failed', { message: status.error })}</span> : null}
          </span>
          <Button size="xs" appearance="outline" loading={busy} onClick={() => void updateNow()}>
            <RefreshCw className="h-3.5 w-3.5" />
            {t('offlineStats.update')}
          </Button>
        </div>
      ) : null}
    </div>
  );
}
