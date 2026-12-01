import { Fragment, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { emit, listen } from '@tauri-apps/api/event';
import { useTranslation } from 'react-i18next';
import { ArrowLeft, Plus, Volume2, X } from 'lucide-react';
import { StructuredContent, type Glossary, type LookupRequest } from '@nihongotracker/yomitan-content';
import { Button } from './ui/Button';
import type { DictionaryEntry } from '../lib/types';
import type { DictionaryFrequency } from '../lib/bindings/DictionaryFrequency';
import type { DictionaryPitch } from '../lib/bindings/DictionaryPitch';
import { pitchShape } from '../lib/pitch';
import { ipc } from '../lib/ipc';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { Grip } from 'lucide-react';
import { miningError as formatMiningError } from '../lib/mining';

// Each dictionary keeps one accent bar so its sections are easy to tell apart.
const DICTIONARY_ACCENTS = ['border-info/60', 'border-warning/60', 'border-success/60', 'border-error/60', 'border-primary/60'] as const;

// JMdict-style frequency-list markers (ichi1, news2, P, ★, nf12...) say nothing
// about meaning, so they never reach the screen.
const NOISE_TAG = /^(P|★|ichi\d*|news\d*|spec\d*|gai\d*|nf\d+)$/;

interface TermGroup {
  key: string;
  expression: string;
  reading: string;
  entries: DictionaryEntry[];
}

function groupByTerm(entries: DictionaryEntry[]): TermGroup[] {
  const groups = new Map<string, TermGroup>();
  for (const entry of entries) {
    const key = `${entry.expression}\u0000${entry.reading}`;
    const group = groups.get(key);
    if (group) group.entries.push(entry);
    else groups.set(key, { key, expression: entry.expression, reading: entry.reading, entries: [entry] });
  }
  return [...groups.values()];
}

function groupFrequencies(group: TermGroup): DictionaryFrequency[] {
  const seen = new Set<string>();
  const result: DictionaryFrequency[] = [];
  for (const frequency of group.entries.flatMap((entry) => entry.frequencies)) {
    const key = `${frequency.dictionary}\u0000${frequency.display || frequency.value}`;
    if (seen.has(key)) continue;
    seen.add(key);
    result.push(frequency);
  }
  return result;
}

function groupPitches(group: TermGroup): DictionaryPitch[] {
  const seen = new Set<string>();
  return group.entries
    .flatMap((entry) => entry.pitches)
    .filter((pitch) => {
      const key = `${pitch.position}\u0000${pitch.pattern}`;
      if (seen.has(key)) return false;
      seen.add(key);
      return true;
    });
}

function isPlainText(entry: DictionaryEntry): boolean {
  return entry.glossaries.every(
    (glossary) => typeof glossary === 'string' || (Array.isArray(glossary) && glossary.every((item) => typeof item === 'string')),
  );
}

// Dictionaries with structured content draw their own part-of-speech badges;
// plain ones (JMdict) only have the tag string, which repeats the same tag
// several times, so show it once and quietly.
function quietTags(entry: DictionaryEntry): string[] {
  if (!isPlainText(entry)) return [];
  return [...new Set(entry.tags.split(/\s+/).filter((tag) => tag && !NOISE_TAG.test(tag)))];
}

// The reading with a line over its high morae and a hook where the pitch falls.
function PitchAccent({ reading, pitch }: { reading: string; pitch: DictionaryPitch }) {
  const shape = pitchShape(reading, pitch.position, pitch.pattern);
  return (
    <span className="inline-flex items-baseline gap-1.5" title={pitch.dictionary}>
      <span className="inline-flex text-base leading-6" lang="ja">
        {shape.morae.map((mora, index) => (
          <span
            key={index}
            className={[
              'border-primary px-px',
              shape.high[index] ? 'border-t-2' : 'border-t-2 border-t-transparent',
              shape.dropAfter === index ? 'border-r-2' : '',
            ].join(' ')}
          >
            {mora}
          </span>
        ))}
      </span>
      <span className="rounded-full bg-base-content/10 px-1.5 text-xs font-semibold tabular-nums text-primary">{pitch.position}</span>
    </span>
  );
}

function FrequencyChip({ frequency }: { frequency: DictionaryFrequency }) {
  return (
    <span className="inline-flex max-w-full items-stretch overflow-hidden rounded border border-base-content/20 text-xs leading-5">
      <span className="truncate bg-base-content/10 px-1.5 font-semibold text-base-content/70">{frequency.dictionary}</span>
      <span className="px-1.5 tabular-nums">{frequency.display || frequency.value}</span>
    </span>
  );
}

const POPUP_SIZE_KEY = 'nihongo-tracker.dictionary-popup-size';
const DEFAULT_POPUP_SIZE = { width: 560, height: 560 };
const POPUP_LEAVE_CLOSE_DELAY_MS = 500;

function readPopupSize() {
  try {
    const stored = localStorage.getItem(POPUP_SIZE_KEY);
    if (!stored) return DEFAULT_POPUP_SIZE;
    const parsed: unknown = JSON.parse(stored);
    if (!parsed || typeof parsed !== 'object') return DEFAULT_POPUP_SIZE;
    const value = parsed as { width?: unknown; height?: unknown };
    if (typeof value.width !== 'number' || typeof value.height !== 'number') return DEFAULT_POPUP_SIZE;
    return {
      width: Math.max(320, Math.min(1600, value.width)),
      height: Math.max(280, Math.min(1200, value.height)),
    };
  } catch {
    return DEFAULT_POPUP_SIZE;
  }
}

export function DictionaryPopup({
  initial,
  entries,
  loading,
  anchor,
  vertical = false,
  theme,
  onLookup,
  onClose,
  windowMode = false,
  miningContext,
  backgroundOpacity,
  closeDelayMs = POPUP_LEAVE_CLOSE_DELAY_MS,
}: {
  initial: LookupRequest;
  entries: DictionaryEntry[] | undefined;
  loading: boolean;
  anchor: DOMRect | null;
  vertical?: boolean;
  theme?: string;
  onLookup: (request: LookupRequest) => void;
  onClose: () => void;
  windowMode?: boolean;
  miningContext?: { lineId: string; contentId: string };
  backgroundOpacity?: number;
  closeDelayMs?: number;
}) {
  const { t } = useTranslation('dictionary');
  const [history, setHistory] = useState<LookupRequest[]>([initial]);
  const [size, setSize] = useState(readPopupSize);
  const [position, setPosition] = useState<{
    left: number | null;
    right: number | null;
    top: number;
    width: number;
    height: number;
  } | null>(null);
  const [mining, setMining] = useState<string | null>(null);
  const [miningError, setMiningError] = useState<string | null>(null);
  const popupRef = useRef<HTMLElement>(null);
  const resizingRef = useRef(false);
  const hasBeenEnteredRef = useRef(false);
  const onCloseRef = useRef(onClose);
  const leaveCloseTimerRef = useRef<number | null>(null);
  const current = history[history.length - 1] ?? initial;
  const groups = useMemo(() => groupByTerm(entries ?? []), [entries]);
  const dictionaryOrder = useMemo(() => {
    const order = new Map<string, number>();
    for (const entry of entries ?? []) if (!order.has(entry.dictionary)) order.set(entry.dictionary, order.size);
    return order;
  }, [entries]);

  useEffect(() => {
    setHistory([initial]);
    hasBeenEnteredRef.current = false;
  }, [initial]);

  useEffect(() => {
    onCloseRef.current = onClose;
  }, [onClose]);

  useEffect(() => {
    if (!windowMode) return;
    const listener = listen('reading-overlay-text-enter', () => {
      if (leaveCloseTimerRef.current !== null) {
        window.clearTimeout(leaveCloseTimerRef.current);
        leaveCloseTimerRef.current = null;
      }
    });
    return () => { void listener.then((stop) => stop()); };
  }, [windowMode]);

  useEffect(() => {
    const closeOnOutsidePointerDown = (event: PointerEvent) => {
      const popup = popupRef.current;
      if (popup && event.target instanceof Node && !popup.contains(event.target)) {
        if (leaveCloseTimerRef.current !== null) {
          window.clearTimeout(leaveCloseTimerRef.current);
          leaveCloseTimerRef.current = null;
        }
        onCloseRef.current();
      }
    };

    document.addEventListener('pointerdown', closeOnOutsidePointerDown);
    return () => {
      document.removeEventListener('pointerdown', closeOnOutsidePointerDown);
      if (leaveCloseTimerRef.current !== null) window.clearTimeout(leaveCloseTimerRef.current);
    };
  }, []);

  useEffect(() => {
    onLookup(current);
  }, [current, onLookup]);

  useLayoutEffect(() => {
    const reposition = () => {
      if (windowMode) {
        setPosition({ left: 0, right: null, top: 0, width: window.innerWidth, height: window.innerHeight });
        return;
      }
      const target = anchor ?? new DOMRect(window.innerWidth / 2, window.innerHeight / 2, 0, 0);
      const margin = 12;
      const gap = 12;
      const viewportWidth = document.documentElement.clientWidth;
      const viewportHeight = document.documentElement.clientHeight;
      if (!vertical) {
        const below = Math.max(0, viewportHeight - target.bottom - gap - margin);
        const above = Math.max(0, target.top - gap - margin);
        const openBelow = below >= size.height || (above < size.height && below >= above);
        const width = Math.min(size.width, Math.max(0, viewportWidth - margin * 2));
        const height = Math.min(size.height, openBelow ? below : above);
        const left = Math.max(margin, Math.min(target.left, viewportWidth - width - margin));
        const top = openBelow ? target.bottom + gap : target.top - gap - height;
        setPosition({ left, right: null, top, width, height });
        return;
      }
      const rightSpace = Math.max(0, viewportWidth - target.right - gap - margin);
      const leftSpace = Math.max(0, target.left - gap - margin);
      const openRight = rightSpace >= leftSpace;
      const sideSpace = openRight ? rightSpace : leftSpace;
      const maxWidth = Math.max(0, Math.min(viewportWidth - margin * 2, sideSpace));
      const width = Math.min(size.width, maxWidth);
      const height = Math.min(size.height, Math.max(0, viewportHeight - margin * 2));
      const left = openRight ? target.right + gap : null;
      const right = openRight ? null : viewportWidth - target.left + gap;
      const top = Math.max(margin, Math.min(target.top + (target.height - height) / 2, viewportHeight - height - margin));
      setPosition({ left, right, top, width, height });
    };

    reposition();
    window.addEventListener('resize', reposition);
    window.visualViewport?.addEventListener('resize', reposition);
    return () => {
      window.removeEventListener('resize', reposition);
      window.visualViewport?.removeEventListener('resize', reposition);
    };
  }, [anchor, size, windowMode, vertical]);

  useEffect(() => {
    const finishResize = () => {
      if (!resizingRef.current) return;
      resizingRef.current = false;
      requestAnimationFrame(() => {
        const rect = popupRef.current?.getBoundingClientRect();
        if (!rect) return;
        const nextSize = { width: Math.round(rect.width), height: Math.round(rect.height) };
        setSize(nextSize);
        try {
          localStorage.setItem(POPUP_SIZE_KEY, JSON.stringify(nextSize));
        } catch {
          // The popup still works when browser storage is unavailable.
        }
      });
    };

    window.addEventListener('pointerup', finishResize);
    window.addEventListener('pointercancel', finishResize);
    return () => {
      window.removeEventListener('pointerup', finishResize);
      window.removeEventListener('pointercancel', finishResize);
    };
  }, []);

  function push(request: LookupRequest) {
    setHistory((previous) => [...previous, request]);
  }

  function meaningText(value: unknown): string {
    if (typeof value === 'string') return value;
    if (Array.isArray(value)) return value.map(meaningText).filter(Boolean).join('; ');
    if (value && typeof value === 'object') {
      const item = value as Record<string, unknown>;
      for (const key of ['content', 'text', 'html', 'glossary']) {
        if (key in item) return meaningText(item[key]);
      }
    }
    return '';
  }

  function scheduleLeaveClose() {
    if (leaveCloseTimerRef.current !== null) window.clearTimeout(leaveCloseTimerRef.current);
    leaveCloseTimerRef.current = window.setTimeout(() => {
      if (resizingRef.current) {
        scheduleLeaveClose();
        return;
      }
      leaveCloseTimerRef.current = null;
      onCloseRef.current();
    }, closeDelayMs);
  }

  return (
    <aside
      ref={popupRef}
      role="dialog"
      aria-label={t('title')}
      data-theme={theme}
      onMouseEnter={() => {
        hasBeenEnteredRef.current = true;
        if (windowMode) void emit('reading-overlay-popup-enter');
        if (leaveCloseTimerRef.current !== null) {
          window.clearTimeout(leaveCloseTimerRef.current);
          leaveCloseTimerRef.current = null;
        }
      }}
      onMouseLeave={() => {
        if (!hasBeenEnteredRef.current) return;
        scheduleLeaveClose();
      }}
      onPointerDown={(event) => {
        const rect = event.currentTarget.getBoundingClientRect();
        resizingRef.current = event.clientX >= rect.right - 24 && event.clientY >= rect.bottom - 24;
      }}
      className="fixed z-[100] flex flex-col overflow-hidden rounded-box border border-base-content/15 border-l-2 border-l-info bg-base-100/80 text-base-content shadow-lg backdrop-blur-md [resize:both]"
      style={{
        backgroundColor: backgroundOpacity === undefined ? undefined : `color-mix(in srgb, var(--color-base-100) ${Math.max(0, Math.min(100, backgroundOpacity))}%, transparent)`,
        left: position?.left ?? 'auto',
        right: position?.right ?? 'auto',
        top: position?.top ?? 0,
        width: position?.width ?? 0,
        height: position?.height ?? 0,
        minWidth: Math.min(320, position?.width ?? 320),
        minHeight: Math.min(280, position?.height ?? 280),
        maxWidth: windowMode ? '100vw' : 'calc(100vw - 1.5rem)',
        maxHeight: windowMode ? '100vh' : 'calc(100vh - 1.5rem)',
        resize: windowMode ? 'none' : 'both',
        visibility: position ? 'visible' : 'hidden',
      }}
    >
      <header className="flex flex-none items-center gap-2 border-b border-base-content/10 px-3 py-1.5" onPointerDown={(event) => {
        if (windowMode && event.button === 0 && !(event.target as HTMLElement).closest('button')) void getCurrentWindow().startDragging();
      }}>
        {history.length > 1 ? (
          <Button
            appearance="ghost"
            size="sm"
            shape="circle"
            className="text-base-content"
            aria-label={t('back')}
            onClick={() => setHistory((previous) => previous.slice(0, -1))}
          >
            <ArrowLeft className="h-4 w-4" />
          </Button>
        ) : null}
        <span className="min-w-0 flex-1 truncate text-sm text-base-content/60">{current.query}</span>
        <Button
          appearance="ghost"
          size="sm"
          shape="square"
          className="text-base-content"
          aria-label={t('audioUnavailable')}
          disabled
        >
          <Volume2 className="h-4 w-4" />
        </Button>
        <Button
          appearance="ghost"
          size="sm"
          shape="circle"
          className="text-base-content"
          aria-label={t('close')}
          onClick={onClose}
        >
          <X className="h-4 w-4" />
        </Button>
      </header>
      {windowMode && <button type="button" className="absolute bottom-0 right-0 z-10 cursor-se-resize p-1" aria-label={t('resize')} onPointerDown={(event) => {
        event.preventDefault();
        void getCurrentWindow().startResizeDragging('SouthEast');
      }}><Grip className="h-4 w-4" /></button>}

      <div className="min-h-0 flex-1 overflow-y-auto px-4 py-3 selectable">
        {miningError ? <p role="status" className="mb-2 text-xs text-info">{miningError}</p> : null}
        {loading ? <p className="py-2 text-sm text-base-content/65">{t('loading')}</p> : null}
        {!loading && entries?.length === 0 ? (
          <p className="py-2 text-sm text-base-content/65">{t('noResults', { term: current.query })}</p>
        ) : null}

        <div className="space-y-4">
          {groups.map((group) => {
            const frequencies = groupFrequencies(group);
            const pitches = groupPitches(group);
            const lead = group.entries[0];
            const showReading = group.reading && group.reading !== group.expression;
            const miningId = group.key;
            return (
              <article key={group.key} className="border-t border-base-content/10 pt-4 first:border-t-0 first:pt-0">
                <div className="flex items-start gap-2">
                  <ruby className="min-w-0 flex-1 break-words text-3xl font-bold leading-tight text-primary">
                    {group.expression}
                    {showReading ? <rt className="text-xs font-normal text-base-content/60">{group.reading}</rt> : null}
                  </ruby>
                  <Button
                    appearance="ghost"
                    size="sm"
                    shape="circle"
                    className="flex-none text-base-content"
                    aria-label={t('mineToAnki')}
                    disabled={mining !== null}
                    onClick={() => {
                      setMining(miningId); setMiningError(null);
                      const meaning = group.entries.flatMap((entry) => entry.glossaries).map(meaningText).filter(Boolean).join('; ');
                      void ipc.mineDictionaryEntry(group.expression, group.reading, meaning, current.query, miningContext)
                        .then(() => setMiningError(t('mined'))).catch((error) => setMiningError(formatMiningError(error))).finally(() => setMining(null));
                    }}
                  ><Plus className="h-4 w-4" /></Button>
                </div>

                {frequencies.length > 0 ? (
                  <div className="mt-2 flex flex-wrap gap-1.5">
                    {frequencies.map((frequency, index) => (
                      <FrequencyChip key={`${frequency.dictionary}-${frequency.display}-${index}`} frequency={frequency} />
                    ))}
                  </div>
                ) : null}

                {pitches.length > 0 ? (
                  <div className="mt-2 flex flex-wrap gap-x-4 gap-y-1">
                    {pitches.map((pitch, index) => (
                      <PitchAccent key={`${pitch.dictionary}-${pitch.position}-${index}`} reading={group.reading || group.expression} pitch={pitch} />
                    ))}
                  </div>
                ) : null}

                {lead.deinflected && lead.deinflected !== lead.expression ? (
                  <p className="mt-1.5 text-xs text-base-content/60">
                    {t('deinflected')}: {lead.deinflected}
                    {lead.process.length > 0 ? ` · ${lead.process.join(' → ')}` : ''}
                  </p>
                ) : null}

                <div className="mt-3 space-y-3">
                  {group.entries.map((entry, entryIndex) => {
                    const tags = quietTags(entry);
                    return (
                      <section
                        key={`${entry.dictionary}-${entryIndex}`}
                        className={`border-l-2 pl-3 ${DICTIONARY_ACCENTS[(dictionaryOrder.get(entry.dictionary) ?? 0) % DICTIONARY_ACCENTS.length]}`}
                      >
                        <p className="mb-1 flex flex-wrap items-baseline gap-x-2 text-xs text-base-content/55">
                          <span className="font-semibold">{entry.dictionary || t('unknownDictionary')}</span>
                          {tags.length > 0 ? <span>{tags.join(' · ')}</span> : null}
                        </p>
                        <div className="space-y-1 text-sm leading-6">
                          {entry.glossaries.map((glossary, glossaryIndex) =>
                            Array.isArray(glossary) && glossary.length > 1 && glossary.every((item) => typeof item === 'string') ? (
                              <p key={glossaryIndex}>
                                {glossary.map((text, textIndex) => (
                                  <Fragment key={textIndex}>
                                    {textIndex > 0 ? <span aria-hidden className="mx-1.5 text-base-content/30">|</span> : null}
                                    {String(text)}
                                  </Fragment>
                                ))}
                              </p>
                            ) : (
                              <StructuredContent
                                key={`${entry.dictionary}-${entry.expression}-${glossaryIndex}`}
                                glossary={glossary as Glossary}
                                onLookup={push}
                                className="text-sm leading-6"
                              />
                            ),
                          )}
                        </div>
                      </section>
                    );
                  })}
                </div>
              </article>
            );
          })}
        </div>
      </div>
    </aside>
  );
}
