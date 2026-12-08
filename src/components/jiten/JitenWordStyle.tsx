import { useEffect } from 'react';
import { wordStyleCss } from '../../lib/wordStyle';
import { useJitenReader, useWordStyle } from '../../store/useJitenStore';

/**
 * The stylesheet that marks Jiten's words, one per window (mounted in
 * `main.tsx`). Off with the reader or the colouring: then no rule exists.
 */
export function JitenWordStyle() {
  const { color } = useJitenReader();
  const style = useWordStyle();
  useEffect(() => {
    if (!color) return;
    const element = document.createElement('style');
    element.dataset.jitenWordStyle = '';
    element.textContent = wordStyleCss(style);
    document.head.appendChild(element);
    return () => element.remove();
  }, [color, style]);
  return null;
}
