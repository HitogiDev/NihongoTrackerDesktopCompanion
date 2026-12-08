import { useEffect, useMemo, useState } from 'react';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { listen } from '@tauri-apps/api/event';
import { useTranslation } from 'react-i18next';
import { Camera, Images, Trash2 } from 'lucide-react';
import { Button } from '../components/ui/Button';
import { EmptyState, ErrorState, ListSkeleton } from '../components/ui/Empty';
import { Field } from '../components/ui/Field';
import { Page, SectionTitle } from '../components/ui/Page';
import DropdownSelect from '../components/ui/DropdownSelect';
import { ScreenshotEditor } from '../components/ScreenshotEditor';
import { events, ipc } from '../lib/ipc';
import { useAppStore } from '../store/useAppStore';
import { toast } from '../store/useToastStore';
import type { Screenshot } from '../lib/types';

/** Time to switch to the game after "Capture in 3 s". */
const DELAY_SECONDS = 3;

/** The local day of a capture, `YYYY-MM-DD`, for grouping. */
function dayKey(iso: string): string {
  const date = new Date(iso);
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

function Thumbnail({ shot, onOpen, onDelete }: { shot: Screenshot; onOpen: () => void; onDelete: () => void }) {
  const { t, i18n } = useTranslation('screenshots');
  const thumb = useQuery({
    queryKey: ['screenshot-thumb', shot.id],
    queryFn: () => ipc.screenshotImage(shot.id, false),
    staleTime: Infinity,
  });
  const time = new Date(shot.takenAt).toLocaleTimeString(i18n.language, { hour: '2-digit', minute: '2-digit' });
  return (
    <li className="surface overflow-hidden group">
      <button type="button" className="block w-full aspect-video bg-base-300" onClick={onOpen} aria-label={t('open', { title: shot.title, time })}>
        {thumb.data ? (
          <img src={`data:image/jpeg;base64,${thumb.data}`} alt="" className="w-full h-full object-cover" loading="lazy" />
        ) : null}
      </button>
      <div className="flex items-center gap-2 px-2.5 py-1.5">
        <span className="min-w-0 flex-1">
          <span className="block text-xs font-medium truncate" title={shot.title}>{shot.title}</span>
          <span className="block text-xs text-base-content/70 tabular-nums">
            {time} · {shot.width}×{shot.height}
          </span>
        </span>
        <Button size="xs" appearance="ghost" aria-label={t('delete')} onClick={onDelete}>
          <Trash2 className="w-3 h-3" />
        </Button>
      </div>
    </li>
  );
}

export default function ScreenshotsScreen() {
  const { t, i18n } = useTranslation('screenshots');
  const settings = useAppStore((s) => s.settings);
  const updateSettings = useAppStore((s) => s.updateSettings);
  const queryClient = useQueryClient();
  const [work, setWork] = useState('');
  const [editing, setEditing] = useState<Screenshot | null>(null);
  const [countdown, setCountdown] = useState<number | null>(null);
  const [shortcut, setShortcut] = useState(settings?.screenshot_shortcut ?? '');
  const shots = useQuery({ queryKey: ['screenshots'], queryFn: ipc.listScreenshots });

  useEffect(() => setShortcut(settings?.screenshot_shortcut ?? ''), [settings?.screenshot_shortcut]);
  useEffect(() => {
    const unlisten = listen(events.screenshots, () => {
      void queryClient.invalidateQueries({ queryKey: ['screenshots'] });
    });
    return () => {
      void unlisten.then((fn) => fn());
    };
  }, [queryClient]);

  useEffect(() => {
    if (countdown === null) return;
    if (countdown > 0) {
      const id = setTimeout(() => setCountdown(countdown - 1), 1000);
      return () => clearTimeout(id);
    }
    setCountdown(null);
    ipc
      .takeScreenshot()
      .then(() => toast.success(t('taken')))
      .catch((error) => toast.error(t(String(error).replace(/^screenshots:/, ''), { defaultValue: String(error) })));
  }, [countdown, t]);

  const works = useMemo(() => {
    const titles = new Map<string, string>();
    for (const shot of shots.data ?? []) titles.set(shot.contentId ?? `title:${shot.title}`, shot.title);
    return [...titles.entries()].sort((a, b) => a[1].localeCompare(b[1]));
  }, [shots.data]);

  const days = useMemo(() => {
    const groups = new Map<string, Screenshot[]>();
    for (const shot of shots.data ?? []) {
      if (work && (shot.contentId ?? `title:${shot.title}`) !== work) continue;
      const key = dayKey(shot.takenAt);
      groups.set(key, [...(groups.get(key) ?? []), shot]);
    }
    return [...groups.entries()];
  }, [shots.data, work]);

  const saveShortcut = async () => {
    const value = shortcut.trim();
    if (value === (settings?.screenshot_shortcut ?? '')) return;
    try {
      await updateSettings({ screenshot_shortcut: value });
    } catch {
      toast.error(t('errors.shortcut', { shortcut: value }));
    }
  };

  const remove = async (id: string) => {
    await ipc.deleteScreenshot(id);
    await queryClient.invalidateQueries({ queryKey: ['screenshots'] });
  };

  const dayLabel = (key: string) =>
    new Date(`${key}T12:00:00`).toLocaleDateString(i18n.language, { weekday: 'long', day: 'numeric', month: 'long', year: 'numeric' });

  return (
    <Page
      title={t('title')}
      actions={
        <Button size="sm" variant="primary" disabled={countdown !== null} onClick={() => setCountdown(DELAY_SECONDS)}>
          <Camera className="w-4 h-4" />
          {countdown !== null ? t('countdown', { count: countdown }) : t('captureIn', { count: DELAY_SECONDS })}
        </Button>
      }
    >
      <div className="surface p-4 grid gap-3 sm:grid-cols-2">
        <Field label={t('shortcut')} hint={t('shortcutHint')}>
          {(id) => (
            <input
              id={id}
              className="input w-full font-mono focus:input-primary"
              placeholder="Ctrl+Shift+S"
              value={shortcut}
              onChange={(e) => setShortcut(e.target.value)}
              onBlur={() => void saveShortcut()}
            />
          )}
        </Field>
        {works.length > 1 ? (
          <Field label={t('work')}>
            {(id) => (
              <DropdownSelect id={id} className="select w-full" value={work} onChange={(e) => setWork(e.target.value)}>
                <option value="">{t('allWorks')}</option>
                {works.map(([key, title]) => (
                  <option key={key} value={key}>{title}</option>
                ))}
              </DropdownSelect>
            )}
          </Field>
        ) : null}
      </div>

      {shots.isLoading ? (
        <ListSkeleton />
      ) : shots.isError ? (
        <ErrorState title={t('loadFailed')} error={shots.error} onRetry={() => void shots.refetch()} />
      ) : days.length === 0 ? (
        <EmptyState icon={Images} title={t('empty')} description={t('emptyHint')} />
      ) : (
        days.map(([key, list]) => (
          <section key={key} className="space-y-2">
            <SectionTitle>{dayLabel(key)}</SectionTitle>
            <ul className="grid gap-3 grid-cols-[repeat(auto-fill,minmax(14rem,1fr))]">
              {list.map((shot) => (
                <Thumbnail key={shot.id} shot={shot} onOpen={() => setEditing(shot)} onDelete={() => void remove(shot.id)} />
              ))}
            </ul>
          </section>
        ))
      )}

      <ScreenshotEditor shot={editing} onClose={() => setEditing(null)} />
    </Page>
  );
}
