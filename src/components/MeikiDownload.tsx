import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Download } from 'lucide-react';
import { Button } from './ui/Button';
import { ipc } from '../lib/ipc';
import { formatBytes } from '../lib/manga';
import { isDownloading, ocrErrorText, useOcrStatus } from '../screens/manga/ocr/useOcr';

/**
 * A button that downloads meikiocr, with its size, and its progress after.
 * Nothing once it is installed or the OCR cannot run here.
 */
export function MeikiDownload() {
  const { t, i18n } = useTranslation('readingOverlay');
  const status = useOcrStatus().data;
  const [error, setError] = useState<string | null>(null);
  if (!status || status.meiki_installed || !status.supported) return null;
  const download = status.download;
  if (isDownloading(status) && download) {
    const total = Number(download.total);
    const percent = total > 0 ? Math.min(100, Math.round((Number(download.received) / total) * 100)) : 0;
    return <div className="space-y-1" aria-live="polite">
      <div className="flex justify-between text-xs text-base-content/70"><span>{t('meiki.downloading')}</span><span className="tabular-nums">{percent}%</span></div>
      <progress className="progress progress-primary h-2 w-full" value={percent} max={100} aria-label={t('meiki.downloading')} />
    </div>;
  }
  const failed = error ?? (download?.phase === 'failed' ? download.error : null);
  const start = () => {
    setError(null);
    ipc.mangaOcrInstall('meiki').catch((reason) => setError(String(reason)));
  };
  return <div className="flex flex-wrap items-center gap-3">
    <Button size="sm" variant="primary" onClick={start}><Download className="h-4 w-4" />{t('meiki.download', { size: formatBytes(Number(status.meiki_download_bytes), i18n.language) })}</Button>
    {failed ? <span role="alert" className="text-xs text-error">{ocrErrorText(failed)}</span> : null}
  </div>;
}
