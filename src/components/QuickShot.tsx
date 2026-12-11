import { useCallback, useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { listen } from '@tauri-apps/api/event';
import { ipc } from '../lib/ipc';
import { toast } from '../store/useToastStore';

type Point = { x: number; y: number };

/** A dragged box, normalised so the first corner is the top left. */
function boxOf(a: Point, b: Point) {
  return { left: Math.min(a.x, b.x), top: Math.min(a.y, b.y), width: Math.abs(a.x - b.x), height: Math.abs(a.y - b.y) };
}

/**
 * The `quick-shot` window: the game as it was when Quick Shot opened, frozen
 * over the real one. Dragging a box reads it (Rust crops the capture itself,
 * so the box goes in the capture's pixels); Esc closes.
 */
export function QuickShot() {
  const { t } = useTranslation('quickShot');
  const [src, setSrc] = useState<string | null>(null);
  const [start, setStart] = useState<Point | null>(null);
  const [end, setEnd] = useState<Point | null>(null);
  const [reading, setReading] = useState(false);
  const image = useRef<HTMLImageElement>(null);

  const load = useCallback(() => {
    setStart(null);
    setEnd(null);
    void ipc.quickShotImage().then(setSrc);
  }, []);

  useEffect(() => {
    load();
    const unlisten = listen('quick-shot://captured', load);
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') void ipc.quickShotClose();
    };
    window.addEventListener('keydown', onKey);
    return () => {
      window.removeEventListener('keydown', onKey);
      void unlisten.then((stop) => stop());
    };
  }, [load]);

  const read = async (a: Point, b: Point) => {
    const img = image.current;
    if (!img || !img.naturalWidth) return;
    const rect = img.getBoundingClientRect();
    const sx = img.naturalWidth / rect.width;
    const sy = img.naturalHeight / rect.height;
    const box = boxOf(a, b);
    if (box.width < 4 || box.height < 4) {
      setStart(null);
      setEnd(null);
      return;
    }
    setReading(true);
    try {
      // Rust closes this window once the line is sent.
      await ipc.quickShotRead([
        (box.left - rect.left) * sx,
        (box.top - rect.top) * sy,
        (box.left + box.width - rect.left) * sx,
        (box.top + box.height - rect.top) * sy,
      ]);
    } catch (cause) {
      const message = String(cause);
      toast.error(message.startsWith('quickShot:') ? t(message) : message);
      setStart(null);
      setEnd(null);
    } finally {
      setReading(false);
    }
  };

  const box = start && end ? boxOf(start, end) : null;

  return (
    <div
      className="fixed inset-0 cursor-crosshair select-none bg-black"
      onPointerDown={(event) => {
        if (reading || event.button !== 0) return;
        event.currentTarget.setPointerCapture(event.pointerId);
        setStart({ x: event.clientX, y: event.clientY });
        setEnd({ x: event.clientX, y: event.clientY });
      }}
      onPointerMove={(event) => {
        if (start && !reading) setEnd({ x: event.clientX, y: event.clientY });
      }}
      onPointerUp={(event) => {
        if (start && !reading) void read(start, { x: event.clientX, y: event.clientY });
      }}
      onContextMenu={(event) => {
        event.preventDefault();
        void ipc.quickShotClose();
      }}
    >
      {src && <img ref={image} src={src} alt="" draggable={false} className="h-full w-full object-fill" />}
      <div className="pointer-events-none absolute inset-0 bg-black/30" />
      {box && (
        <div
          className="pointer-events-none absolute border-2 border-primary bg-primary/10"
          style={{ left: box.left, top: box.top, width: box.width, height: box.height }}
        />
      )}
      <div className="pointer-events-none absolute left-1/2 top-3 -translate-x-1/2 rounded-box bg-base-100/90 px-3 py-1.5 text-sm text-base-content shadow-lg">
        {reading ? t('reading') : t('hint')}
      </div>
    </div>
  );
}
