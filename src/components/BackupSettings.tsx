import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { open as openFile, save as saveFile } from '@tauri-apps/plugin-dialog';
import { DatabaseBackup, FileText, Upload } from 'lucide-react';
import { Button } from './ui/Button';
import { Modal } from './ui/Modal';
import { ipc } from '../lib/ipc';
import { toast } from '../store/useToastStore';

const FILTERS = [{ name: 'SQLite', extensions: ['sqlite3', 'sqlite', 'db'] }];
const LINE_FILTERS = [
  { name: 'exSTATic (CSV)', extensions: ['csv'] },
  { name: 'JSON', extensions: ['json'] },
];

/**
 * Settings → App: copy the local database out, or replace it with a copy. A
 * restore restarts the app, so nothing keeps running on the old data.
 */
export function BackupSettings() {
  const { t } = useTranslation(['settings', 'common']);
  const [busy, setBusy] = useState(false);
  const [restoring, setRestoring] = useState<string | null>(null);

  const exportBackup = async () => {
    const day = new Date().toISOString().slice(0, 10);
    const path = await saveFile({ defaultPath: `nihongotracker-companion-${day}.sqlite3`, filters: FILTERS });
    if (!path) return;
    setBusy(true);
    try {
      await ipc.exportDatabase(path);
      toast.success(t('backup.exported', { path }));
    } catch (cause) {
      toast.error(String(cause));
    } finally {
      setBusy(false);
    }
  };

  const exportLines = async () => {
    const day = new Date().toISOString().slice(0, 10);
    const path = await saveFile({ defaultPath: `nihongotracker-lines-${day}.csv`, filters: LINE_FILTERS });
    if (!path) return;
    setBusy(true);
    try {
      const count = await ipc.exportLines(path);
      toast.success(t('lineExport.exported', { count, path }));
    } catch (cause) {
      const message = String(cause);
      toast.error(message.startsWith('settings:') ? t(message) : message);
    } finally {
      setBusy(false);
    }
  };

  const pickRestore = async () => {
    const path = await openFile({ multiple: false, directory: false, filters: FILTERS });
    if (typeof path === 'string') setRestoring(path);
  };

  const restore = async () => {
    if (!restoring) return;
    setBusy(true);
    try {
      // Resolves only when the restore fails: on success the app restarts.
      await ipc.restoreDatabase(restoring);
    } catch (cause) {
      toast.error(String(cause));
      setRestoring(null);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="surface p-2">
      <div className="flex flex-wrap items-center gap-3 p-3">
        <div className="min-w-0 flex-1">
          <p className="font-medium">{t('backup.title')}</p>
          <p className="text-xs text-base-content/60">{t('backup.hint')}</p>
        </div>
        <Button size="sm" appearance="outline" disabled={busy} onClick={() => void exportBackup()}>
          <DatabaseBackup className="h-4 w-4" />
          {t('backup.export')}
        </Button>
        <Button size="sm" appearance="outline" disabled={busy} onClick={() => void pickRestore()}>
          <Upload className="h-4 w-4" />
          {t('backup.restore')}
        </Button>
      </div>
      <div className="flex flex-wrap items-center gap-3 border-t border-base-content/10 p-3">
        <p className="min-w-0 flex-1 font-medium">{t('lineExport.title')}</p>
        <Button size="sm" appearance="outline" disabled={busy} onClick={() => void exportLines()}>
          <FileText className="h-4 w-4" />
          {t('lineExport.export')}
        </Button>
      </div>

      <Modal
        open={restoring !== null}
        onClose={() => !busy && setRestoring(null)}
        title={t('backup.confirmTitle')}
        actions={
          <>
            <Button appearance="ghost" disabled={busy} onClick={() => setRestoring(null)}>
              {t('common:cancel')}
            </Button>
            <Button variant="error" loading={busy} onClick={() => void restore()}>
              {t('backup.confirm')}
            </Button>
          </>
        }
      >
        <p className="text-sm">{t('backup.confirmBody')}</p>
        <p className="mt-2 text-xs font-mono break-all text-base-content/60">{restoring}</p>
      </Modal>
    </div>
  );
}
