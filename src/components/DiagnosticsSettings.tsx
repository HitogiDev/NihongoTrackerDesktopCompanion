import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { save as saveFile } from '@tauri-apps/plugin-dialog';
import { Archive, ClipboardCopy } from 'lucide-react';
import { Button } from './ui/Button';
import { ipc } from '../lib/ipc';
import { toast } from '../store/useToastStore';

/** Settings → Advanced: the report and log for a bug report, already redacted in Rust. */
export function DiagnosticsSettings() {
  const { t } = useTranslation('settings');
  const [busy, setBusy] = useState(false);

  const run = async (task: () => Promise<void>) => {
    setBusy(true);
    try {
      await task();
    } catch (cause) {
      toast.error(String(cause));
    } finally {
      setBusy(false);
    }
  };

  const copy = () => run(async () => {
    await navigator.clipboard.writeText(await ipc.debugReport());
    toast.success(t('diagnostics.copied'));
  });

  const saveBundle = () => run(async () => {
    const day = new Date().toISOString().slice(0, 10);
    const path = await saveFile({
      defaultPath: `nihongotracker-companion-debug-${day}.zip`,
      filters: [{ name: 'ZIP', extensions: ['zip'] }],
    });
    if (!path) return;
    await ipc.debugBundleSave(path);
    toast.success(t('diagnostics.saved', { path }));
  });

  return (
    <div className="surface flex flex-wrap items-center gap-3 p-5">
      <p className="min-w-0 flex-1 text-xs text-base-content/60">{t('diagnostics.hint')}</p>
      <Button size="sm" appearance="outline" disabled={busy} onClick={() => void copy()}>
        <ClipboardCopy className="h-4 w-4" />
        {t('diagnostics.copy')}
      </Button>
      <Button size="sm" appearance="outline" disabled={busy} onClick={() => void saveBundle()}>
        <Archive className="h-4 w-4" />
        {t('diagnostics.save')}
      </Button>
    </div>
  );
}
