import { useEffect, useRef, useState } from 'react';
import type { PointerEvent as ReactPointerEvent } from 'react';
import { useTranslation } from 'react-i18next';
import { save as saveFile } from '@tauri-apps/plugin-dialog';
import { Copy, Crop, Droplets, Save, Type, Undo2 } from 'lucide-react';
import { Button } from './ui/Button';
import { Modal } from './ui/Modal';
import { Spinner } from './ui/Spinner';
import DropdownSelect from './ui/DropdownSelect';
import { ipc } from '../lib/ipc';
import { blobToBase64, encodeUnder, isRect, rectBetween, renderEdits, type Edit, type ExportFormat, type Rect } from '../lib/imageEdit';
import { toast } from '../store/useToastStore';
import type { Screenshot } from '../lib/types';

type Tool = 'crop' | 'blur' | 'text';
const TOOLS: { tool: Tool; icon: typeof Crop }[] = [
  { tool: 'crop', icon: Crop },
  { tool: 'blur', icon: Droplets },
  { tool: 'text', icon: Type },
];
const MB = 1024 * 1024;
/** Upload limits of common places to share an image. */
const LIMITS = [null, 8, 10, 25] as const;
const FORMATS: ExportFormat[] = ['webp', 'jpeg', 'png'];
const MIME: Record<ExportFormat, string> = { png: 'image/png', jpeg: 'image/jpeg', webp: 'image/webp' };

function loadImage(data: string): Promise<HTMLImageElement> {
  return new Promise((resolve, reject) => {
    const image = new Image();
    image.onload = () => resolve(image);
    image.onerror = () => reject(new Error('image'));
    image.src = `data:image/png;base64,${data}`;
  });
}

export function ScreenshotEditor({ shot, onClose }: { shot: Screenshot | null; onClose: () => void }) {
  const { t } = useTranslation('screenshots');
  const canvas = useRef<HTMLCanvasElement>(null);
  const [image, setImage] = useState<HTMLImageElement | null>(null);
  const [failed, setFailed] = useState(false);
  const [tool, setTool] = useState<Tool>('crop');
  const [edits, setEdits] = useState<Edit[]>([]);
  const [crop, setCrop] = useState<Rect | null>(null);
  const [drag, setDrag] = useState<{ from: { x: number; y: number }; rect: Rect } | null>(null);
  const [text, setText] = useState('');
  const [color, setColor] = useState('#ffffff');
  const [format, setFormat] = useState<ExportFormat>('webp');
  const [limit, setLimit] = useState<(typeof LIMITS)[number]>(8);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    setImage(null);
    setFailed(false);
    setEdits([]);
    setCrop(null);
    if (!shot) return;
    let live = true;
    ipc
      .screenshotImage(shot.id, true)
      .then(loadImage)
      .then((loaded) => live && setImage(loaded))
      .catch(() => live && setFailed(true));
    return () => {
      live = false;
    };
  }, [shot]);

  // The preview shows the whole image, with the area outside the crop darkened.
  useEffect(() => {
    const node = canvas.current;
    if (!node || !image) return;
    node.width = image.width;
    node.height = image.height;
    const ctx = node.getContext('2d');
    if (!ctx) return;
    renderEdits(ctx, image, edits, null);
    const shown = drag && tool === 'crop' ? drag.rect : crop;
    if (shown) {
      ctx.save();
      ctx.fillStyle = 'rgba(0, 0, 0, 0.55)';
      ctx.beginPath();
      ctx.rect(0, 0, image.width, image.height);
      ctx.rect(shown.x, shown.y, shown.w, shown.h);
      ctx.fill('evenodd');
      ctx.restore();
    }
    if (drag && tool === 'blur') {
      ctx.save();
      ctx.setLineDash([12, 8]);
      ctx.lineWidth = Math.max(2, image.width / 600);
      ctx.strokeStyle = '#ffffff';
      ctx.strokeRect(drag.rect.x, drag.rect.y, drag.rect.w, drag.rect.h);
      ctx.restore();
    }
  }, [image, edits, crop, drag, tool]);

  const point = (event: ReactPointerEvent<HTMLCanvasElement>) => {
    const box = event.currentTarget.getBoundingClientRect();
    const scale = (image?.width ?? box.width) / box.width;
    return { x: (event.clientX - box.left) * scale, y: (event.clientY - box.top) * scale };
  };

  const onPointerDown = (event: ReactPointerEvent<HTMLCanvasElement>) => {
    if (!image) return;
    const at = point(event);
    if (tool === 'text') {
      if (!text.trim()) {
        toast.info(t('editor.typeFirst'));
        return;
      }
      const size = Math.max(16, Math.round(image.width / 24));
      setEdits((list) => [...list, { kind: 'text', x: at.x, y: at.y, text: text.trim(), size, color }]);
      return;
    }
    event.currentTarget.setPointerCapture(event.pointerId);
    setDrag({ from: at, rect: rectBetween(at, at, image.width, image.height) });
  };

  const onPointerMove = (event: ReactPointerEvent<HTMLCanvasElement>) => {
    if (!drag || !image) return;
    setDrag({ ...drag, rect: rectBetween(drag.from, point(event), image.width, image.height) });
  };

  const onPointerUp = () => {
    if (!drag) return;
    if (isRect(drag.rect)) {
      if (tool === 'crop') setCrop(drag.rect);
      else setEdits((list) => [...list, { kind: 'blur', rect: drag.rect }]);
    }
    setDrag(null);
  };

  const undo = () => {
    if (edits.length > 0) setEdits((list) => list.slice(0, -1));
    else setCrop(null);
  };

  /** The edited image, cropped and scaled, as a blob. */
  const encode = (target: ExportFormat) => (scale: number, quality: number | undefined) =>
    new Promise<Blob>((resolve, reject) => {
      if (!image) return reject(new Error('image'));
      const area = isRect(crop) ? crop : { x: 0, y: 0, w: image.width, h: image.height };
      const full = document.createElement('canvas');
      full.width = area.w;
      full.height = area.h;
      const ctx = full.getContext('2d');
      if (!ctx) return reject(new Error('canvas'));
      renderEdits(ctx, image, edits, area);
      const out = document.createElement('canvas');
      out.width = Math.max(1, Math.round(area.w * scale));
      out.height = Math.max(1, Math.round(area.h * scale));
      const small = out.getContext('2d');
      if (!small) return reject(new Error('canvas'));
      small.imageSmoothingQuality = 'high';
      small.drawImage(full, 0, 0, out.width, out.height);
      out.toBlob((blob) => (blob ? resolve(blob) : reject(new Error('encode'))), MIME[target], quality);
    });

  const exportImage = async () => {
    if (!shot) return;
    const path = await saveFile({
      defaultPath: `${shot.title.replace(/[\\/:*?"<>|]/g, '_').slice(0, 60) || 'screenshot'}.${format === 'jpeg' ? 'jpg' : format}`,
      filters: [{ name: format.toUpperCase(), extensions: format === 'jpeg' ? ['jpg', 'jpeg'] : [format] }],
    });
    if (!path) return;
    setBusy(true);
    try {
      const result = await encodeUnder(encode(format), format, limit ? limit * MB : null);
      await ipc.exportImage(path, await blobToBase64(result.blob));
      if (!result.fits) toast.warning(t('editor.tooLarge', { size: limit }));
      else toast.success(t('editor.saved'));
    } catch (error) {
      toast.error(t('editor.exportFailed', { error: String(error) }));
    } finally {
      setBusy(false);
    }
  };

  const copy = async () => {
    setBusy(true);
    try {
      const blob = await encode('png')(1, undefined);
      await navigator.clipboard.write([new ClipboardItem({ 'image/png': blob })]);
      toast.success(t('editor.copied'));
    } catch (error) {
      toast.error(t('editor.exportFailed', { error: String(error) }));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal open={shot !== null} onClose={onClose} size="xl" title={shot?.title}>
      <div className="space-y-3">
        <div className="flex flex-wrap items-center gap-2">
          <div className="join" role="group" aria-label={t('editor.tools')}>
            {TOOLS.map(({ tool: value, icon: Icon }) => (
              <button
                key={value}
                type="button"
                aria-pressed={tool === value}
                className={tool === value ? 'join-item btn btn-primary btn-sm' : 'join-item btn btn-outline btn-sm'}
                onClick={() => setTool(value)}
              >
                <Icon className="w-4 h-4" />
                {t(`editor.tool.${value}`)}
              </button>
            ))}
          </div>
          {tool === 'text' ? (
            <>
              <input
                className="input input-sm w-48 focus:input-primary"
                aria-label={t('editor.text')}
                placeholder={t('editor.textPlaceholder')}
                value={text}
                maxLength={120}
                onChange={(e) => setText(e.target.value)}
              />
              <input
                type="color"
                className="w-8 h-8 rounded-field cursor-pointer"
                aria-label={t('editor.color')}
                value={color}
                onChange={(e) => setColor(e.target.value)}
              />
            </>
          ) : null}
          <Button size="sm" appearance="ghost" disabled={edits.length === 0 && !crop} onClick={undo}>
            <Undo2 className="w-4 h-4" />
            {t('editor.undo')}
          </Button>
        </div>

        <div className="rounded-box bg-base-300 flex items-center justify-center min-h-48 overflow-hidden">
          {failed ? (
            <p className="text-sm text-error p-6">{t('errors.notFound')}</p>
          ) : image ? (
            <canvas
              ref={canvas}
              className={tool === 'text' ? 'max-w-full max-h-[60vh] cursor-text touch-none' : 'max-w-full max-h-[60vh] cursor-crosshair touch-none'}
              aria-label={t('editor.canvas')}
              onPointerDown={onPointerDown}
              onPointerMove={onPointerMove}
              onPointerUp={onPointerUp}
              onPointerCancel={() => setDrag(null)}
            />
          ) : (
            <Spinner />
          )}
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <DropdownSelect
            className="select select-sm w-28"
            aria-label={t('editor.format')}
            value={format}
            onChange={(e) => setFormat(e.target.value as ExportFormat)}
          >
            {FORMATS.map((value) => (
              <option key={value} value={value}>
                {value.toUpperCase()}
              </option>
            ))}
          </DropdownSelect>
          <DropdownSelect
            className="select select-sm w-36"
            aria-label={t('editor.limit')}
            value={limit === null ? '' : String(limit)}
            onChange={(e) => setLimit(e.target.value ? (Number(e.target.value) as (typeof LIMITS)[number]) : null)}
          >
            {LIMITS.map((value) => (
              <option key={value ?? 'none'} value={value === null ? '' : String(value)}>
                {value === null ? t('editor.noLimit') : t('editor.maxSize', { size: value })}
              </option>
            ))}
          </DropdownSelect>
          <div className="flex-1" />
          <Button size="sm" appearance="outline" disabled={!image || busy} onClick={() => void copy()}>
            <Copy className="w-4 h-4" />
            {t('editor.copy')}
          </Button>
          <Button size="sm" variant="primary" loading={busy} disabled={!image || busy} onClick={() => void exportImage()}>
            {busy ? null : <Save className="w-4 h-4" />}
            {t('editor.export')}
          </Button>
        </div>
      </div>
    </Modal>
  );
}
