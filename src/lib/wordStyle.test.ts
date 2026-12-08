import { describe, expect, it } from 'vitest';
import {
  iPlusOneKey,
  parseWordStyle,
  pitchState,
  presetStyle,
  wordClasses,
  wordStyleCss,
} from './wordStyle';

describe('parseWordStyle', () => {
  it('falls back to the default preset', () => {
    expect(parseWordStyle('').theme).toBe('default');
    expect(parseWordStyle('{nope').theme).toBe('default');
  });

  it('drops bad effects and clamps numbers', () => {
    const style = parseWordStyle(
      JSON.stringify({
        theme: 'custom',
        frequentRank: 5000,
        states: {
          new: [
            { type: 'text-colour', colour: 'red' },
            { type: 'underline', colour: '#fff', style: 'zigzag', thickness: 99 },
          ],
          bogus: [{ type: 'bold' }],
        },
      }),
    );
    expect(style.states.new).toEqual([{ type: 'underline', colour: '#fff', style: 'solid', thickness: 10 }]);
    expect(style.frequentRank).toBe(5000);
    expect(Object.keys(style.states)).toEqual(['new']);
  });

  it('reads back what a preset writes', () => {
    const style = presetStyle('highContrast', 10000);
    expect(parseWordStyle(JSON.stringify(style))).toEqual(style);
  });
});

describe('wordStyleCss', () => {
  it('writes a rule per marked state, i+1 last', () => {
    const css = wordStyleCss(presetStyle('default'));
    expect(css).toMatch(/^\.jiten-word\.jw-new:not\([^{]+\) \{ color: #a566ef !important/m);
    expect(css).toContain('rgba(75, 159, 255, 0.14)');
    const rules = css.trim().split('\n');
    expect(rules[rules.length - 1]).toContain('jw-i-plus-one');
    expect(css).not.toContain('jw-mature');
  });

  it('reveals a hover-only blur', () => {
    const css = wordStyleCss({ theme: 'custom', frequentRank: 0, states: { new: [{ type: 'blur', radius: 4, hoverOnly: true }] } });
    expect(css).toMatch(/\.jiten-word\.jw-new:not\([^{]+\):hover \{ filter: none !important; \}/);
  });

  it('never marks text hidden over a manga page', () => {
    expect(wordStyleCss(presetStyle('default'))).toContain(".manga-text-layer[data-mode='invisible'] *");
  });
});

describe('wordClasses', () => {
  it('marks every state, frequency, i+1 and accent', () => {
    expect(wordClasses({ knownState: [0], frequencyRank: 120, kana: 'はし', pitch: 2 }, 1000, true)).toBe(
      'jiten-word jw-new jw-frequent jw-i-plus-one jw-odaka',
    );
    expect(wordClasses({ knownState: [1, 4], frequencyRank: 120, kana: 'はし' }, 1000, false)).toBe(
      'jiten-word jw-young jw-due',
    );
  });
});

describe('pitchState', () => {
  it('names the accent by its downstep', () => {
    expect(pitchState('さくら', 0)).toBe('heiban');
    expect(pitchState('いのち', 1)).toBe('atamadaka');
    expect(pitchState('おとうと', 3)).toBe('nakadaka');
    expect(pitchState('おとうと', 4)).toBe('odaka');
    expect(pitchState('きょう', 1)).toBe('atamadaka');
    expect(pitchState('はし', undefined)).toBeNull();
  });
});

describe('iPlusOneKey', () => {
  const key = (w: { k: string }) => w.k;
  const unknown = (w: { u: boolean }) => w.u;
  it('finds the only unknown word of a long enough line', () => {
    expect(iPlusOneKey([{ k: 'a', u: false }, { k: 'b', u: true }, { k: 'c', u: false }], unknown, key)).toBe('b');
    expect(iPlusOneKey([{ k: 'a', u: true }, { k: 'b', u: true }, { k: 'c', u: false }], unknown, key)).toBeNull();
    expect(iPlusOneKey([{ k: 'a', u: false }, { k: 'b', u: true }], unknown, key)).toBeNull();
  });
});
