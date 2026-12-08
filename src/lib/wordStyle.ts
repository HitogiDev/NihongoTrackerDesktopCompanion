/**
 * How Jiten's words are marked in the texthooker, the reading overlay and the
 * manga reader: a list of effects per state, like JitenReader's word styles
 * (Sirush/JitenReader, `src/shared/word-style`, MIT). Its presets are copied
 * as they are; the CSS is written here for this app's `.jiten-word`.
 *
 * Each word carries one `jw-<state>` class per state it has (`JitenText`), so
 * a young word that is due gets both rules. Stored as JSON in
 * `Settings.jiten_word_style`; anything unreadable falls back to the default.
 */
import { KNOWN_STATES, type KnownStateName } from './jitenTokens';
import { splitMorae } from './pitch';

export const PITCH_STATES = ['heiban', 'atamadaka', 'nakadaka', 'odaka'] as const;
export type PitchStateName = (typeof PITCH_STATES)[number];

/** Every state a rule can target, in the order the editor lists them. */
export const STYLE_STATES = [
  'new',
  'young',
  'mature',
  'mastered',
  'due',
  'blacklisted',
  'suspended',
  'redundant',
  'frequent',
  'i-plus-one',
  ...PITCH_STATES,
] as const;
export type StyleState = (typeof STYLE_STATES)[number];

export const UNDERLINE_STYLES = ['solid', 'dashed', 'dotted', 'wavy'] as const;
export const BORDER_STYLES = ['solid', 'dashed'] as const;

export type Effect =
  | { type: 'text-colour'; colour: string }
  | { type: 'background'; colour: string; opacity: number }
  | { type: 'underline'; colour: string; style: (typeof UNDERLINE_STYLES)[number]; thickness: number }
  | { type: 'border'; colour: string; width: number; style: (typeof BORDER_STYLES)[number]; radius: number }
  | { type: 'shadow'; colour: string; blur: number; offsetX: number; offsetY: number }
  | { type: 'blur'; radius: number; hoverOnly: boolean }
  | { type: 'opacity'; value: number; hoverOnly: boolean }
  | { type: 'bold' }
  | { type: 'italic' };
export type EffectType = Effect['type'];

export const EFFECT_TYPES: EffectType[] = [
  'text-colour',
  'background',
  'underline',
  'border',
  'shadow',
  'blur',
  'opacity',
  'bold',
  'italic',
];

/** Limits of every number an effect has, for the editor and for `parseWordStyle`. */
export const BOUNDS = {
  opacity: { min: 0, max: 1, step: 0.05 },
  thickness: { min: 1, max: 10, step: 1 },
  width: { min: 0, max: 10, step: 1 },
  radius: { min: 0, max: 20, step: 1 },
  blur: { min: 0, max: 20, step: 1 },
  offset: { min: -20, max: 20, step: 1 },
} as const;

export interface WordStyle {
  /** A preset's id, or `custom` once edited. */
  theme: string;
  states: Partial<Record<StyleState, Effect[]>>;
  /** Marks `frequent` the unknown words ranked at or above this; 0 = off. */
  frequentRank: number;
}

export const CUSTOM_THEME = 'custom';

const PRESET_LIST: [string, WordStyle['states']][] = [
  [
    'default',
    {
      new: [{ type: 'text-colour', colour: '#a566ef' }],
      young: [{ type: 'underline', colour: '#d08700', style: 'solid', thickness: 2 }],
      due: [{ type: 'text-colour', colour: '#ff4500' }],
      blacklisted: [{ type: 'opacity', value: 0.5, hoverOnly: false }],
      suspended: [{ type: 'opacity', value: 0.5, hoverOnly: false }],
      redundant: [{ type: 'background', colour: '#4b9fff', opacity: 0.14 }],
      frequent: [{ type: 'underline', colour: '#4b8d7f', style: 'dotted', thickness: 2 }],
      'i-plus-one': [
        { type: 'shadow', colour: '#359eff', blur: 6, offsetX: 0, offsetY: 2 },
        { type: 'shadow', colour: '#359eff', blur: 12, offsetX: 0, offsetY: 4 },
      ],
    },
  ],
  [
    'toyBox',
    {
      new: [{ type: 'text-colour', colour: '#4b8dff' }],
      young: [{ type: 'text-colour', colour: '#4ac34a' }],
      due: [{ type: 'text-colour', colour: '#e8a735' }],
      blacklisted: [{ type: 'text-colour', colour: '#777777' }],
      suspended: [{ type: 'text-colour', colour: '#777777' }],
      redundant: [{ type: 'background', colour: '#4b8dff', opacity: 0.16 }],
      frequent: [{ type: 'underline', colour: '#4b8dff', style: 'solid', thickness: 2 }],
      'i-plus-one': [{ type: 'shadow', colour: '#4b8dff', blur: 6, offsetX: 0, offsetY: 2 }],
    },
  ],
  [
    'monochrome',
    {
      new: [{ type: 'text-colour', colour: '#cccccc' }],
      young: [{ type: 'text-colour', colour: '#999999' }],
      mature: [{ type: 'text-colour', colour: '#666666' }],
      due: [
        { type: 'text-colour', colour: '#ffffff' },
        { type: 'underline', colour: '#ffffff', style: 'solid', thickness: 1 },
      ],
      blacklisted: [{ type: 'opacity', value: 0.4, hoverOnly: false }],
      suspended: [{ type: 'opacity', value: 0.4, hoverOnly: false }],
      redundant: [{ type: 'background', colour: '#aaaaaa', opacity: 0.18 }],
      frequent: [{ type: 'underline', colour: '#999999', style: 'dotted', thickness: 1 }],
      'i-plus-one': [{ type: 'background', colour: '#cccccc', opacity: 0.1 }],
    },
  ],
  [
    'highContrast',
    {
      new: [
        { type: 'text-colour', colour: '#ff00ff' },
        { type: 'background', colour: '#ff00ff', opacity: 0.1 },
      ],
      young: [
        { type: 'text-colour', colour: '#ffaa00' },
        { type: 'background', colour: '#ffaa00', opacity: 0.1 },
      ],
      mature: [{ type: 'text-colour', colour: '#00ff00' }],
      due: [
        { type: 'text-colour', colour: '#ff0000' },
        { type: 'underline', colour: '#ff0000', style: 'wavy', thickness: 2 },
      ],
      blacklisted: [{ type: 'text-colour', colour: '#555555' }],
      redundant: [{ type: 'background', colour: '#00aaff', opacity: 0.45 }],
      frequent: [{ type: 'underline', colour: '#00ffff', style: 'solid', thickness: 2 }],
      'i-plus-one': [{ type: 'background', colour: '#4444ff', opacity: 0.5 }],
    },
  ],
  [
    'subtle',
    {
      new: [{ type: 'background', colour: '#a566ef', opacity: 0.15 }],
      young: [{ type: 'background', colour: '#d08700', opacity: 0.12 }],
      due: [{ type: 'background', colour: '#ff4500', opacity: 0.15 }],
      blacklisted: [{ type: 'opacity', value: 0.5, hoverOnly: false }],
      redundant: [{ type: 'background', colour: '#4b9fff', opacity: 0.12 }],
      frequent: [{ type: 'background', colour: '#4b8d7f', opacity: 0.1 }],
      'i-plus-one': [{ type: 'background', colour: '#359eff', opacity: 0.1 }],
    },
  ],
  [
    'underline',
    {
      new: [{ type: 'underline', colour: '#a566ef', style: 'solid', thickness: 3 }],
      young: [{ type: 'underline', colour: '#e8a020', style: 'solid', thickness: 3 }],
      due: [{ type: 'underline', colour: '#e03030', style: 'solid', thickness: 3 }],
      redundant: [{ type: 'underline', colour: '#4b9fff', style: 'dotted', thickness: 3 }],
      frequent: [{ type: 'underline', colour: '#40a840', style: 'dashed', thickness: 3 }],
      'i-plus-one': [{ type: 'underline', colour: '#40a840', style: 'solid', thickness: 3 }],
    },
  ],
  [
    // JitenReader's pitch accent colours (`pitch-accent-utils.ts`).
    'pitch',
    {
      heiban: [{ type: 'text-colour', colour: '#d20ca3' }],
      atamadaka: [{ type: 'text-colour', colour: '#ea9316' }],
      nakadaka: [{ type: 'text-colour', colour: '#27a2ff' }],
      odaka: [{ type: 'text-colour', colour: '#0cd24d' }],
      blacklisted: [{ type: 'opacity', value: 0.5, hoverOnly: false }],
    },
  ],
];

const PRESETS = new Map(PRESET_LIST);
export const PRESET_IDS = PRESET_LIST.map(([id]) => id);

/** A preset as a style, keeping the frequency threshold the user had. */
export function presetStyle(id: string, frequentRank = 0): WordStyle {
  return {
    theme: PRESETS.has(id) ? id : 'default',
    states: structuredClone(PRESETS.get(id) ?? PRESETS.get('default')!),
    frequentRank,
  };
}

const COLOUR = /^#[0-9a-fA-F]{3}(?:[0-9a-fA-F]{3})?$/;

function num(value: unknown, bound: { min: number; max: number }, fallback: number): number {
  return typeof value === 'number' && Number.isFinite(value)
    ? Math.min(bound.max, Math.max(bound.min, value))
    : fallback;
}

function pick<T extends string>(value: unknown, allowed: readonly T[]): T {
  return allowed.includes(value as T) ? (value as T) : allowed[0];
}

/** One effect read defensively: a bad colour drops it, numbers are clamped. */
export function cleanEffect(raw: unknown): Effect | null {
  if (!raw || typeof raw !== 'object') return null;
  const e = raw as Record<string, unknown>;
  const colour = typeof e.colour === 'string' && COLOUR.test(e.colour) ? e.colour : null;
  switch (e.type) {
    case 'text-colour':
      return colour ? { type: 'text-colour', colour } : null;
    case 'background':
      return colour ? { type: 'background', colour, opacity: num(e.opacity, BOUNDS.opacity, 0.15) } : null;
    case 'underline':
      return colour
        ? { type: 'underline', colour, style: pick(e.style, UNDERLINE_STYLES), thickness: num(e.thickness, BOUNDS.thickness, 2) }
        : null;
    case 'border':
      return colour
        ? {
            type: 'border',
            colour,
            width: num(e.width, BOUNDS.width, 1),
            style: pick(e.style, BORDER_STYLES),
            radius: num(e.radius, BOUNDS.radius, 3),
          }
        : null;
    case 'shadow':
      return colour
        ? {
            type: 'shadow',
            colour,
            blur: num(e.blur, BOUNDS.blur, 6),
            offsetX: num(e.offsetX, BOUNDS.offset, 0),
            offsetY: num(e.offsetY, BOUNDS.offset, 2),
          }
        : null;
    case 'blur':
      return { type: 'blur', radius: num(e.radius, BOUNDS.blur, 4), hoverOnly: e.hoverOnly !== false };
    case 'opacity':
      return { type: 'opacity', value: num(e.value, BOUNDS.opacity, 0.5), hoverOnly: e.hoverOnly === true };
    case 'bold':
      return { type: 'bold' };
    case 'italic':
      return { type: 'italic' };
    default:
      return null;
  }
}

/** The stored setting, or the default style when empty or unreadable. */
export function parseWordStyle(json: string | null | undefined): WordStyle {
  if (!json) return presetStyle('default');
  let raw: unknown;
  try {
    raw = JSON.parse(json);
  } catch {
    return presetStyle('default');
  }
  if (!raw || typeof raw !== 'object') return presetStyle('default');
  const r = raw as Record<string, unknown>;
  const rawStates = (r.states && typeof r.states === 'object' ? r.states : {}) as Record<string, unknown>;
  const states: WordStyle['states'] = {};
  for (const state of STYLE_STATES) {
    const list = rawStates[state];
    if (!Array.isArray(list)) continue;
    const effects = list.map(cleanEffect).filter((e): e is Effect => e !== null);
    if (effects.length > 0) states[state] = effects;
  }
  return {
    theme: typeof r.theme === 'string' ? r.theme : CUSTOM_THEME,
    states,
    frequentRank: Math.round(num(r.frequentRank, { min: 0, max: 1_000_000 }, 0)),
  };
}

/** A new effect of a type, with values that show at once. */
export function newEffect(type: EffectType): Effect {
  return cleanEffect({ type, colour: '#a566ef' })!;
}

function rgba(hex: string, alpha: number): string {
  let h = hex.slice(1);
  if (h.length === 3) h = [...h].map((c) => c + c).join('');
  const [r, g, b] = [0, 2, 4].map((i) => parseInt(h.slice(i, i + 2), 16));
  return `rgba(${r}, ${g}, ${b}, ${alpha})`;
}

function declarations(effects: readonly Effect[]): { normal: string[]; hover: string[] } {
  const normal: string[] = [];
  const hover: string[] = [];
  const shadows: string[] = [];
  const transitions: string[] = [];
  for (const effect of effects) {
    switch (effect.type) {
      case 'text-colour':
        normal.push(`color: ${effect.colour} !important`, `-webkit-text-fill-color: ${effect.colour} !important`);
        break;
      case 'background':
        normal.push(`background-color: ${rgba(effect.colour, effect.opacity)} !important`);
        break;
      case 'underline':
        normal.push(
          'text-decoration-line: underline !important',
          `text-decoration-style: ${effect.style} !important`,
          `text-decoration-color: ${effect.colour} !important`,
          `text-decoration-thickness: ${effect.thickness}px !important`,
          'text-underline-offset: 0.22em',
          'text-decoration-skip-ink: none',
        );
        break;
      case 'border':
        normal.push(
          `border: ${effect.width}px ${effect.style} ${effect.colour} !important`,
          `border-radius: ${effect.radius}px !important`,
        );
        break;
      case 'shadow':
        shadows.push(`${effect.offsetX}px ${effect.offsetY}px ${effect.blur}px ${effect.colour}`);
        break;
      case 'blur':
        normal.push(`filter: blur(${effect.radius}px) !important`);
        if (effect.hoverOnly) {
          hover.push('filter: none !important');
          transitions.push('filter 0.3s ease-in-out');
        }
        break;
      case 'opacity':
        normal.push(`opacity: ${effect.value} !important`);
        if (effect.hoverOnly) {
          hover.push('opacity: 1 !important');
          transitions.push('opacity 0.3s ease-in-out');
        }
        break;
      case 'bold':
        normal.push('font-weight: bold !important');
        break;
      case 'italic':
        normal.push('font-style: italic !important');
        break;
    }
  }
  if (shadows.length) normal.push(`text-shadow: ${shadows.join(', ')} !important`);
  if (transitions.length) normal.push(`transition: ${transitions.join(', ')}`);
  return { normal, hover };
}

/** Over a manga page the marks only show where the text does. */
const HIDDEN =
  ".manga-text-layer[data-mode='invisible'] *, " +
  ".manga-text-layer[data-mode='hover'] .manga-block:not(:hover, :focus-visible, :has(:focus-visible)) *";

/**
 * The stylesheet for a style. Pitch rules go first and `i-plus-one` last, so
 * a word's state wins over its accent and i+1 wins over everything.
 */
export function wordStyleCss(style: WordStyle): string {
  const pitch = PITCH_STATES as readonly string[];
  const order: StyleState[] = [
    ...PITCH_STATES,
    ...STYLE_STATES.filter((s) => !pitch.includes(s) && s !== 'i-plus-one'),
    'i-plus-one',
  ];
  const rules: string[] = [];
  for (const state of order) {
    const effects = style.states[state];
    if (!effects?.length) continue;
    const { normal, hover } = declarations(effects);
    if (normal.length) rules.push(`.jiten-word.jw-${state}:not(${HIDDEN}) { ${normal.join('; ')}; }`);
    if (hover.length) rules.push(`.jiten-word.jw-${state}:not(${HIDDEN}):hover { ${hover.join('; ')}; }`);
  }
  return rules.join('\n');
}

/** The accent class of a kana reading and Jiten's downstep position. */
export function pitchState(kana: string, position: number | undefined): PitchStateName | null {
  if (position === undefined || position < 0) return null;
  const morae = splitMorae(kana).length;
  if (morae === 0) return null;
  if (position === 0) return 'heiban';
  if (position === 1) return 'atamadaka';
  if (position === morae) return 'odaka';
  return position < morae ? 'nakadaka' : null;
}

const NEW = KNOWN_STATES.indexOf('new');

/** A word still to learn: new, or with no state at all. */
export function isUnknown(knownState: readonly number[]): boolean {
  return knownState.length === 0 || knownState.includes(NEW);
}

export interface WordFacts {
  knownState: readonly number[];
  frequencyRank: number | null;
  /** Reading in kana and first pitch accent, for the accent classes. */
  kana: string;
  pitch?: number;
}

/**
 * The classes of one word: `jw-<state>` for each state it has, plus
 * `jw-frequent`, `jw-i-plus-one` and its accent when they apply. All of them,
 * whatever the style marks: switching theme is then just a new stylesheet.
 */
export function wordClasses(facts: WordFacts, frequentRank: number, iPlusOne: boolean): string {
  const names = new Set(
    (facts.knownState.length ? facts.knownState : [NEW])
      .map((value) => KNOWN_STATES[value] as KnownStateName | undefined)
      .filter((name): name is KnownStateName => name !== undefined),
  );
  const classes = ['jiten-word', ...[...names].map((name) => `jw-${name}`)];
  const rank = facts.frequencyRank ?? 0;
  if (frequentRank > 0 && rank > 0 && rank <= frequentRank && isUnknown(facts.knownState)) {
    classes.push('jw-frequent');
  }
  if (iPlusOne) classes.push('jw-i-plus-one');
  const pitch = pitchState(facts.kana, facts.pitch);
  if (pitch) classes.push(`jw-${pitch}`);
  return classes.join(' ');
}

/**
 * JitenReader's i+1: in a line of at least 3 words, the key of its only
 * unknown word (the same word twice still counts as one).
 */
export function iPlusOneKey<T>(words: readonly T[], unknown: (word: T) => boolean, key: (word: T) => string): string | null {
  if (words.length < 3) return null;
  const unknownKeys = new Set(words.filter(unknown).map(key));
  return unknownKeys.size === 1 ? [...unknownKeys][0] : null;
}
