import { useEffect, useMemo } from 'react';
import { create } from 'zustand';
import { listen } from '@tauri-apps/api/event';
import { events, ipc } from '../lib/ipc';
import { wordKey } from '../lib/jitenTokens';
import { parseWordStyle, type WordStyle } from '../lib/wordStyle';
import type { JitenStatus, JitenToken, JitenWord, JitenWordState } from '../lib/types';
import { useAppStore } from './useAppStore';

/** Lines kept parsed in memory per window; Rust keeps the rest on disk. */
const MAX_LINES = 4000;
const BATCH = 200;
const DEBOUNCE_MS = 120;
/** A text Jiten failed on is not asked again before this. */
const RETRY_MS = 60_000;

interface JitenStore {
  status: JitenStatus | null;
  /** Bumped whenever tokens or word states change; readers subscribe to it. */
  version: number;
  load: () => Promise<void>;
  /** Parse these texts (only the ones not parsed yet), batched. */
  request: (texts: readonly string[]) => void;
  tokens: (text: string) => JitenToken[] | undefined;
  word: (wordId: number, readingIndex: number) => JitenWord | undefined;
  applyState: (state: JitenWordState) => void;
}

// Kept outside the state on purpose: thousands of lines, read by key, and a
// new Map per change would copy them all. `version` is what React sees.
const lines = new Map<string, JitenToken[]>();
const words = new Map<string, JitenWord>();
const inFlight = new Set<string>();
const failedAt = new Map<string, number>();
let queue = new Set<string>();
let timer: number | null = null;
let loaded = false;

function remember(text: string, tokens: JitenToken[]) {
  lines.delete(text);
  lines.set(text, tokens);
  if (lines.size > MAX_LINES) {
    const oldest = lines.keys().next().value;
    if (oldest !== undefined) lines.delete(oldest);
  }
}

export const useJitenStore = create<JitenStore>((set, get) => ({
  status: null,
  version: 0,

  load: async () => {
    if (loaded) return;
    loaded = true;
    try {
      set({ status: await ipc.jitenStatus() });
    } catch {
      loaded = false;
      return;
    }
    await listen<JitenStatus>(events.jitenStatus, (event) => set({ status: event.payload }));
    await listen<JitenWordState>(events.jitenWordState, (event) => get().applyState(event.payload));
  },

  request: (texts) => {
    const now = Date.now();
    for (const text of texts) {
      if (!text.trim() || lines.has(text) || inFlight.has(text)) continue;
      if (now - (failedAt.get(text) ?? 0) < RETRY_MS) continue;
      queue.add(text);
    }
    if (queue.size === 0 || timer !== null) return;
    timer = window.setTimeout(() => {
      timer = null;
      const pending = [...queue];
      queue = new Set();
      for (let i = 0; i < pending.length; i += BATCH) {
        const batch = pending.slice(i, i + BATCH);
        batch.forEach((text) => inFlight.add(text));
        ipc
          .jitenParse(batch)
          .then((parse) => {
            batch.forEach((text, index) => remember(text, parse.lines[index] ?? []));
            for (const word of parse.words) words.set(wordKey(word.word_id, word.reading_index), word);
            set({ version: get().version + 1 });
          })
          .catch(() => {
            const at = Date.now();
            batch.forEach((text) => failedAt.set(text, at));
          })
          .finally(() => batch.forEach((text) => inFlight.delete(text)));
      }
    }, DEBOUNCE_MS);
  },

  tokens: (text) => lines.get(text),
  word: (wordId, readingIndex) => words.get(wordKey(wordId, readingIndex)),

  applyState: (state) => {
    const key = wordKey(state.word_id, state.reading_index);
    const word = words.get(key);
    if (!word) return;
    words.set(key, { ...word, known_state: state.known_state });
    set({ version: get().version + 1 });
  },
}));

/**
 * Whether the Jiten reader is on in this window: the integration switched on
 * with a key Jiten accepted, and its reader too. The one gate every surface
 * checks; off, nothing of Jiten renders.
 */
export function useJitenReader(): { reader: boolean; color: boolean } {
  const settings = useAppStore((s) => s.settings);
  const active = useJitenStore((s) => s.status?.active ?? false);
  useEffect(() => {
    if (settings?.jiten_enabled) void useJitenStore.getState().load();
  }, [settings?.jiten_enabled]);
  const reader = Boolean(settings?.jiten_enabled && settings.jiten_reader && active);
  return { reader, color: reader && Boolean(settings?.jiten_color_words) };
}

/** Ask for these texts to be parsed while the reader is on. */
export function useJitenParse(texts: readonly string[], enabled: boolean) {
  const key = texts.join('\u0001');
  useEffect(() => {
    if (enabled && texts.length > 0) useJitenStore.getState().request(texts);
    // `key` stands for `texts`, which callers rebuild on every render.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [enabled, key]);
}

/** The word style in the settings, parsed once per change. */
export function useWordStyle(): WordStyle {
  const json = useAppStore((s) => s.settings?.jiten_word_style ?? '');
  return useMemo(() => parseWordStyle(json), [json]);
}
