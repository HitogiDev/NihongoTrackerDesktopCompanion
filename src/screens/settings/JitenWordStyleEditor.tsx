import { useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { ChevronRight, Plus, RotateCcw, X } from 'lucide-react';
import { Button } from '../../components/ui/Button';
import { Field } from '../../components/ui/Field';
import { NumberSetting } from '../manga/MangaClockSettings';
import { useAppStore } from '../../store/useAppStore';
import { useWordStyle } from '../../store/useJitenStore';
import {
  BORDER_STYLES,
  BOUNDS,
  CUSTOM_THEME,
  EFFECT_TYPES,
  PRESET_IDS,
  STYLE_STATES,
  UNDERLINE_STYLES,
  newEffect,
  presetStyle,
  wordStyleCss,
  type Effect,
  type EffectType,
  type StyleState,
  type WordStyle,
} from '../../lib/wordStyle';

/** Colour pickers and sliders fire on every step; Rust gets the last one. */
const SAVE_DELAY_MS = 400;

/**
 * Theme and per-state effects of the Jiten word marks, like JitenReader's
 * word style editor. Edits show at once (the preview has its own stylesheet)
 * and are saved a moment later.
 */
export function JitenWordStyleEditor() {
  const { t } = useTranslation('jiten');
  const saved = useWordStyle();
  const updateSettings = useAppStore((s) => s.updateSettings);
  const [style, setStyle] = useState<WordStyle>(saved);
  const [open, setOpen] = useState<StyleState | null>(null);
  const timer = useRef<number | null>(null);
  const pending = useRef<WordStyle | null>(null);

  // Follow a save from another window unless an edit here is on its way.
  useEffect(() => {
    if (pending.current === null) setStyle(saved);
  }, [saved]);

  const flush = () => {
    if (timer.current !== null) window.clearTimeout(timer.current);
    timer.current = null;
    const next = pending.current;
    pending.current = null;
    if (next) void updateSettings({ jiten_word_style: JSON.stringify(next) });
  };
  // The Settings window closes for real: a save still waiting is made now.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  useEffect(() => flush, []);

  const save = (next: WordStyle, now = false) => {
    setStyle(next);
    pending.current = next;
    if (timer.current !== null) window.clearTimeout(timer.current);
    if (now) flush();
    else timer.current = window.setTimeout(flush, SAVE_DELAY_MS);
  };

  const setEffects = (state: StyleState, effects: Effect[]) => {
    const states = { ...style.states };
    if (effects.length) states[state] = effects;
    else delete states[state];
    save({ ...style, theme: CUSTOM_THEME, states });
  };

  return (
    <div className="space-y-3 px-3">
      <style>{wordStyleCss(style)}</style>
      <Field label={t('settings.style.theme')}>
        {(id) => (
          <div className="flex gap-2">
            <select
              id={id}
              className="select flex-1"
              value={style.theme}
              onChange={(e) => save(presetStyle(e.target.value, style.frequentRank), true)}
            >
              {PRESET_IDS.map((preset) => (
                <option key={preset} value={preset}>{t(`settings.style.presets.${preset}`)}</option>
              ))}
              {style.theme === CUSTOM_THEME ? <option value={CUSTOM_THEME}>{t('settings.style.custom')}</option> : null}
            </select>
            <Button
              appearance="ghost"
              shape="square"
              aria-label={t('settings.style.reset')}
              title={t('settings.style.reset')}
              onClick={() => save(presetStyle('default', style.frequentRank), true)}
            >
              <RotateCcw className="h-4 w-4" />
            </Button>
          </div>
        )}
      </Field>

      <p className="surface-muted rounded-field px-3 py-2 text-lg leading-loose" lang="ja" aria-hidden>
        {STYLE_STATES.map((state) => (
          <span key={state} className={`jiten-word jw-${state} mr-3 inline-block`}>
            {t(`settings.style.states.${state}`)}
          </span>
        ))}
      </p>

      <NumberSetting
        label={t('settings.style.frequentRank')}
        hint={t('settings.style.frequentRankHint')}
        value={style.frequentRank}
        min={0}
        max={1_000_000}
        step={500}
        onSave={(value) => save({ ...style, frequentRank: value }, true)}
      />

      <ul className="divide-y divide-base-content/10 rounded-field border border-base-content/10">
        {STYLE_STATES.map((state) => {
          const effects = style.states[state] ?? [];
          const expanded = open === state;
          return (
            <li key={state}>
              <button
                type="button"
                className="flex w-full items-center gap-2 px-3 py-2 text-left text-sm hover:bg-base-200"
                aria-expanded={expanded}
                onClick={() => setOpen(expanded ? null : state)}
              >
                <ChevronRight className={expanded ? 'h-4 w-4 rotate-90 transition-transform' : 'h-4 w-4 transition-transform'} />
                <span className={`jiten-word jw-${state} flex-1`}>{t(`settings.style.states.${state}`)}</span>
                <span className="text-xs text-base-content/55">
                  {effects.length ? t('settings.style.effectCount', { count: effects.length }) : t('settings.style.none')}
                </span>
              </button>
              {expanded ? <StateEffects effects={effects} onChange={(next) => setEffects(state, next)} /> : null}
            </li>
          );
        })}
      </ul>
    </div>
  );
}

function StateEffects({ effects, onChange }: { effects: Effect[]; onChange: (effects: Effect[]) => void }) {
  const { t } = useTranslation('jiten');
  return (
    <div className="space-y-2 bg-base-200/40 px-3 py-3">
      {effects.map((effect, index) => (
        <div key={index} className="flex flex-wrap items-center gap-x-3 gap-y-2 rounded-field bg-base-100 px-3 py-2 text-sm shadow-sm">
          <span className="w-28 font-medium">{t(`settings.style.effects.${effect.type}`)}</span>
          <EffectControls
            effect={effect}
            onChange={(next) => onChange(effects.map((e, i) => (i === index ? next : e)))}
          />
          <Button
            appearance="ghost"
            size="xs"
            shape="circle"
            className="ml-auto"
            aria-label={t('settings.style.remove')}
            onClick={() => onChange(effects.filter((_, i) => i !== index))}
          >
            <X className="h-3.5 w-3.5" />
          </Button>
        </div>
      ))}
      <label className="flex items-center gap-2 text-sm">
        <Plus className="h-4 w-4 text-base-content/60" />
        <select
          className="select select-sm w-auto"
          value=""
          aria-label={t('settings.style.add')}
          onChange={(e) => e.target.value && onChange([...effects, newEffect(e.target.value as EffectType)])}
        >
          <option value="">{t('settings.style.add')}</option>
          {EFFECT_TYPES.map((type) => (
            <option key={type} value={type}>{t(`settings.style.effects.${type}`)}</option>
          ))}
        </select>
      </label>
    </div>
  );
}

function EffectControls({ effect, onChange }: { effect: Effect; onChange: (effect: Effect) => void }) {
  const { t } = useTranslation('jiten');
  // Each control sets one field; the effect keeps its type.
  const set = (patch: Partial<Record<string, unknown>>) => onChange({ ...effect, ...patch } as Effect);

  const colour = 'colour' in effect ? (
    <input
      type="color"
      className="h-7 w-10 cursor-pointer rounded border border-base-content/20 bg-transparent"
      aria-label={t('settings.style.colour')}
      value={expandHex(effect.colour)}
      onChange={(e) => set({ colour: e.target.value })}
    />
  ) : null;

  const range = (key: string, value: number, bound: { min: number; max: number; step: number }, label: string) => (
    <label key={key} className="flex items-center gap-2 text-xs text-base-content/70">
      {label}
      <input
        type="range"
        className="range range-xs w-24"
        min={bound.min}
        max={bound.max}
        step={bound.step}
        value={value}
        onChange={(e) => set({ [key]: Number(e.target.value) })}
      />
      <span className="w-8 tabular-nums">{value}</span>
    </label>
  );

  const hoverOnly = 'hoverOnly' in effect ? (
    <label className="flex items-center gap-1.5 text-xs text-base-content/70">
      <input
        type="checkbox"
        className="checkbox checkbox-xs"
        checked={effect.hoverOnly}
        onChange={(e) => set({ hoverOnly: e.target.checked })}
      />
      {t('settings.style.hoverOnly')}
    </label>
  ) : null;

  switch (effect.type) {
    case 'text-colour':
      return colour;
    case 'background':
      return (
        <>
          {colour}
          {range('opacity', effect.opacity, BOUNDS.opacity, t('settings.style.opacity'))}
        </>
      );
    case 'underline':
      return (
        <>
          {colour}
          <select
            className="select select-xs w-auto"
            aria-label={t('settings.style.lineStyle')}
            value={effect.style}
            onChange={(e) => set({ style: e.target.value })}
          >
            {UNDERLINE_STYLES.map((s) => (
              <option key={s} value={s}>{t(`settings.style.lines.${s}`)}</option>
            ))}
          </select>
          {range('thickness', effect.thickness, BOUNDS.thickness, t('settings.style.thickness'))}
        </>
      );
    case 'border':
      return (
        <>
          {colour}
          <select
            className="select select-xs w-auto"
            aria-label={t('settings.style.lineStyle')}
            value={effect.style}
            onChange={(e) => set({ style: e.target.value })}
          >
            {BORDER_STYLES.map((s) => (
              <option key={s} value={s}>{t(`settings.style.lines.${s}`)}</option>
            ))}
          </select>
          {range('width', effect.width, BOUNDS.width, t('settings.style.width'))}
          {range('radius', effect.radius, BOUNDS.radius, t('settings.style.radius'))}
        </>
      );
    case 'shadow':
      return (
        <>
          {colour}
          {range('blur', effect.blur, BOUNDS.blur, t('settings.style.blurRadius'))}
          {range('offsetX', effect.offsetX, BOUNDS.offset, 'X')}
          {range('offsetY', effect.offsetY, BOUNDS.offset, 'Y')}
        </>
      );
    case 'blur':
      return (
        <>
          {range('radius', effect.radius, BOUNDS.blur, t('settings.style.blurRadius'))}
          {hoverOnly}
        </>
      );
    case 'opacity':
      return (
        <>
          {range('value', effect.value, BOUNDS.opacity, t('settings.style.opacity'))}
          {hoverOnly}
        </>
      );
    default:
      return null;
  }
}

/** `<input type="color">` only takes `#rrggbb`. */
function expandHex(hex: string): string {
  return hex.length === 4 ? `#${[...hex.slice(1)].map((c) => c + c).join('')}` : hex;
}
