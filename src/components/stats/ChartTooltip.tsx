import { useCallback, useEffect, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';

interface Tip {
  x: number;
  y: number;
  content: ReactNode;
}

/** One floating tooltip per chart, placed over the mark that is hovered or
 *  focused. Fixed to the window, so a scrolling chart cannot clip it. */
export function useChartTooltip() {
  const [tip, setTip] = useState<Tip | null>(null);
  const show = useCallback((mark: Element, content: ReactNode) => {
    const box = mark.getBoundingClientRect();
    setTip({ x: box.left + box.width / 2, y: box.top, content });
  }, []);
  const hide = useCallback(() => setTip(null), []);
  useEffect(() => {
    if (!tip) return undefined;
    window.addEventListener('scroll', hide, true);
    return () => window.removeEventListener('scroll', hide, true);
  }, [tip, hide]);

  const below = tip !== null && tip.y < 140;
  const node = tip ? createPortal(
    <div
      role="tooltip"
      className="surface-raised pointer-events-none fixed z-[1000] w-max max-w-64 px-3 py-2 text-xs"
      // Kept inside the window: centred over the mark, below it near the top.
      style={{
        left: Math.min(window.innerWidth - 136, Math.max(136, tip.x)),
        top: below ? tip.y + 20 : tip.y - 8,
        transform: below ? 'translateX(-50%)' : 'translate(-50%, -100%)',
      }}
    >
      {tip.content}
    </div>,
    document.body,
  ) : null;

  return { show, hide, node };
}
