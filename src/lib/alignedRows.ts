import type { CSSProperties } from 'react';
import type { AlignedRow } from './types';

/**
 * Where an aligned row of the reading overlay goes and how big its characters
 * are, so each one sits on the game's own: Rust gives the row in capture
 * pixels (the window's physical pixels), CSS wants logical ones. Every cell is
 * `pitch` long; a full-width character is 1em, so the rest of the cell is
 * letter spacing, half of it before the first character.
 */
export function alignedRowStyle(row: AlignedRow, dpr: number): CSSProperties {
  const pitch = row.pitch / dpr;
  const thickness = Math.max(1, (row.cross[1] - row.cross[0]) / dpr);
  const font = Math.max(6, Math.min(pitch * 0.92, thickness));
  const spacing = pitch - font;
  const along = row.start / dpr + spacing / 2;
  const across = row.cross[0] / dpr;
  const common: CSSProperties = {
    position: 'absolute',
    fontSize: font,
    letterSpacing: spacing,
    lineHeight: `${thickness}px`,
    whiteSpace: 'nowrap',
    fontVariantEastAsian: 'full-width',
  };
  return row.vertical
    ? { ...common, writingMode: 'vertical-rl', top: along, left: across, width: thickness }
    : { ...common, left: along, top: across, height: thickness };
}
