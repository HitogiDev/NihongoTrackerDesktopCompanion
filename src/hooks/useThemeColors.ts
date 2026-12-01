// The web's `useThemeColors`: a canvas cannot use CSS variables, so the charts
// read the active daisyUI theme's colours at a given opacity.

import { useEffect, useState } from 'react';

const VARIABLES = {
  baseContent: '--color-base-content',
  base100: '--color-base-100',
  primary: '--color-primary',
} as const;

type ThemeColors = Record<keyof typeof VARIABLES, string>;

const FALLBACKS: ThemeColors = { baseContent: '#000000', base100: '#ffffff', primary: '#3b82f6' };

export function withAlpha(color: string, alpha: number): string {
  const value = color.trim();
  if (value.startsWith('oklch(')) {
    return value.includes('/')
      ? value.replace(/\/\s*[\d.]+%?\)$/, `/ ${alpha})`)
      : value.replace(')', ` / ${alpha})`);
  }
  if (/^(rgb|hsl)a\(/.test(value)) return value.replace(/,\s*[\d.]+\)$/, `, ${alpha})`);
  if (/^(rgb|hsl)\(/.test(value)) return value.replace('(', 'a(').replace(')', `, ${alpha})`);
  const hex = /^#([0-9a-f]{6})$/i.exec(value)?.[1];
  if (!hex) return value;
  const channel = (from: number) => parseInt(hex.slice(from, from + 2), 16);
  return `rgba(${channel(0)}, ${channel(2)}, ${channel(4)}, ${alpha})`;
}

export function useThemeColors(alpha = 1): ThemeColors {
  const [colors, setColors] = useState<ThemeColors>(FALLBACKS);

  useEffect(() => {
    const update = () => {
      const style = getComputedStyle(document.documentElement);
      const read = (key: keyof typeof VARIABLES) =>
        withAlpha(style.getPropertyValue(VARIABLES[key]).trim() || FALLBACKS[key], alpha);
      setColors({ baseContent: read('baseContent'), base100: read('base100'), primary: read('primary') });
    };
    update();
    const observer = new MutationObserver(update);
    observer.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme', 'style'] });
    return () => observer.disconnect();
  }, [alpha]);

  return colors;
}
