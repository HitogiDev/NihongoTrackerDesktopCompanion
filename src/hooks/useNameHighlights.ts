import { useEffect, type RefObject } from 'react';
import { nameSpans, type NamePattern } from '../lib/nameMatch';

const HIGHLIGHT = 'vn-name';

/** CSS Custom Highlights where the webview has them (WebView2, WebKitGTK ≥ 2.42, Safari ≥ 17.2). */
type Highlights = { set(name: string, value: unknown): void; delete(name: string): void };
const registry = (): Highlights | undefined => (globalThis.CSS as unknown as { highlights?: Highlights } | undefined)?.highlights;
const HighlightClass = (globalThis as unknown as { Highlight?: new (...ranges: Range[]) => unknown }).Highlight;

/**
 * Underlines the names (`::highlight(vn-name)` in index.css) in every element
 * matching `selector` under `root`, without touching the DOM: the Jiten words
 * and the hover offsets stay as they are. Re-done when the lines change.
 */
export function useNameHighlights(root: RefObject<HTMLElement | null>, selector: string, patterns: NamePattern[]) {
  useEffect(() => {
    const highlights = registry();
    const element = root.current;
    if (!highlights || !HighlightClass || !element) return;
    if (patterns.length === 0) {
      highlights.delete(HIGHLIGHT);
      return;
    }
    let frame = 0;
    const paint = () => {
      frame = 0;
      const ranges: Range[] = [];
      for (const line of element.querySelectorAll<HTMLElement>(selector)) {
        const nodes: { node: Text; start: number }[] = [];
        let text = '';
        const walker = document.createTreeWalker(line, NodeFilter.SHOW_TEXT);
        for (let node = walker.nextNode(); node; node = walker.nextNode()) {
          nodes.push({ node: node as Text, start: text.length });
          text += node.nodeValue ?? '';
        }
        const at = (offset: number) => {
          let found = nodes[0];
          for (const entry of nodes) if (entry.start <= offset) found = entry;
          return { node: found.node, offset: offset - found.start };
        };
        for (const span of nameSpans(text, patterns)) {
          const range = document.createRange();
          const start = at(span.start);
          // The end belongs to the node holding its last character.
          const end = at(span.end - 1);
          range.setStart(start.node, start.offset);
          range.setEnd(end.node, end.offset + 1);
          ranges.push(range);
        }
      }
      highlights.set(HIGHLIGHT, new HighlightClass(...ranges));
    };
    const schedule = () => { if (!frame) frame = requestAnimationFrame(paint); };
    schedule();
    const observer = new MutationObserver(schedule);
    observer.observe(element, { childList: true, subtree: true, characterData: true });
    return () => {
      observer.disconnect();
      if (frame) cancelAnimationFrame(frame);
      highlights.delete(HIGHLIGHT);
    };
  }, [root, selector, patterns]);
}
