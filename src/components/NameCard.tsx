import { useCallback, useEffect, useRef, useState, type MouseEvent } from 'react';
import { useTranslation } from 'react-i18next';
import { textHitAtPoint } from '../lib/textHit';
import { nameAt, nameSpans, type NamePattern, type NameRef } from '../lib/nameMatch';

const HOVER_MS = 250;

/**
 * A card for the name under the pointer: VNDB's picture and names, or the
 * user's note. Plain hover (the dictionary is Shift/Alt), after a short pause.
 */
export function useNameCard(patterns: NamePattern[]) {
  const [card, setCard] = useState<{ ref: NameRef; x: number; y: number } | null>(null);
  const timer = useRef<number | null>(null);
  const current = useRef<string | null>(null);
  const clear = useCallback(() => {
    if (timer.current !== null) window.clearTimeout(timer.current);
    timer.current = null;
    current.current = null;
    setCard(null);
  }, []);
  useEffect(() => clear, [clear]);
  const onPointer = useCallback((event: MouseEvent<HTMLElement>, text: string) => {
    if (patterns.length === 0 || event.shiftKey || event.altKey) return;
    const hit = textHitAtPoint(event.currentTarget, event.clientX, event.clientY);
    const span = hit ? nameAt(nameSpans(text, patterns), hit.offset) : undefined;
    if (!span) {
      if (current.current) clear();
      return;
    }
    const key = `${text}:${span.start}`;
    if (current.current === key) return;
    current.current = key;
    if (timer.current !== null) window.clearTimeout(timer.current);
    const { clientX: x, clientY: y } = event;
    timer.current = window.setTimeout(() => setCard({ ref: span.ref, x, y }), HOVER_MS);
  }, [patterns, clear]);
  return { card, onPointer, onLeave: clear };
}

export function NameCard({ card }: { card: { ref: NameRef; x: number; y: number } | null }) {
  const { t } = useTranslation('texthooker');
  if (!card) return null;
  const width = 288;
  const left = Math.min(card.x + 12, window.innerWidth - width - 8);
  const below = card.y + 20 + 140 < window.innerHeight;
  const style = below ? { left, top: card.y + 20 } : { left, bottom: window.innerHeight - card.y + 12 };
  const { ref } = card;
  return (
    <div role="tooltip" className="surface-raised pointer-events-none fixed z-50 flex gap-3 p-3 text-sm shadow-lg" style={{ ...style, width }}>
      {ref.kind === 'character' ? <>
        {ref.character.image_url && <img src={ref.character.image_url} alt="" referrerPolicy="no-referrer"
          className={`h-24 w-16 shrink-0 rounded object-cover ${ref.character.adult_image ? 'blur-md' : ''}`} />}
        <div className="min-w-0">
          {ref.character.original && <p lang="ja" className="text-base font-semibold">{ref.character.original}</p>}
          <p className="text-base-content/70">{ref.character.name}</p>
        </div>
      </> : <div className="min-w-0">
        <p className="text-xs text-base-content/60">{t(`characters.kinds.${ref.entry.kind}`)}</p>
        <p lang="ja" className="text-base font-semibold">{ref.entry.name}</p>
        {ref.entry.reading && <p lang="ja" className="text-base-content/70">{ref.entry.reading}</p>}
        {ref.entry.note && <p className="mt-1 whitespace-pre-wrap break-words">{ref.entry.note}</p>}
      </div>}
    </div>
  );
}
