// The two stat cards of the web's stats screen (`StatsScreen.tsx`): same
// layout, icons and colours, so both apps read alike.

import type { ComponentType, ReactNode } from 'react';

export type Tone = 'primary' | 'secondary' | 'accent' | 'info' | 'success' | 'warning';

// Whole class names: Tailwind cannot see an interpolated one.
const TEXT: Record<Tone, string> = {
  primary: 'text-primary',
  secondary: 'text-secondary',
  accent: 'text-accent',
  info: 'text-info',
  success: 'text-success',
  warning: 'text-warning',
};
const TINT: Record<Tone, string> = {
  primary: 'bg-primary/10',
  secondary: 'bg-secondary/10',
  accent: 'bg-accent/10',
  info: 'bg-info/10',
  success: 'bg-success/10',
  warning: 'bg-warning/10',
};

type Icon = ComponentType<{ className?: string }>;

/** The web draws the character itself where an icon would go. */
export function CharsIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <text x="12" y="12" textAnchor="middle" dominantBaseline="central" fill="currentColor" fontSize="20" fontWeight="700">字</text>
    </svg>
  );
}

function Unit({ children, large }: { children?: string; large?: boolean }) {
  if (!children) return null;
  return <span className={large ? 'text-lg text-base-content/70' : 'text-sm font-normal text-base-content/70'}> {children}</span>;
}

/** Totals and streaks: a big coloured figure with its icon on the right. */
export function HeadlineCard({ label, value, unit, hint, badge, icon: IconMark, tone }: {
  label: string;
  value: ReactNode;
  unit?: string;
  hint: string;
  badge?: string;
  icon: Icon;
  tone: Tone;
}) {
  return (
    <div className="surface min-w-0 p-5">
      <div className="flex items-center justify-between gap-3">
        <div className="min-w-0">
          <h3 className="text-sm font-medium uppercase tracking-wide text-base-content/70">{label}</h3>
          <p className={`mt-1 text-3xl font-bold tabular-nums ${TEXT[tone]}`}>{value}<Unit large>{unit}</Unit></p>
        </div>
        <div className={`grid h-12 w-12 shrink-0 place-items-center rounded-field ${TINT[tone]}`}>
          <IconMark className={`h-6 w-6 ${TEXT[tone]}`} />
        </div>
      </div>
      <div className="mt-2 flex items-center justify-between gap-2">
        <p className="text-xs text-base-content/70">{hint}</p>
        {badge ? <span className="badge badge-warning badge-xs shrink-0">{badge}</span> : null}
      </div>
    </div>
  );
}

/** Everything else: a small icon and a coloured title over the figure. */
export function MetricCard({ title, value, unit, hint, icon: IconMark, tone }: {
  title: string;
  value: ReactNode;
  unit?: string;
  hint: string;
  icon: Icon;
  tone: Tone;
}) {
  return (
    <div className="surface min-w-0 p-5">
      <div className="mb-2 flex items-center gap-3">
        <div className={`grid h-8 w-8 shrink-0 place-items-center rounded-field ${TINT[tone]}`}>
          <IconMark className={`h-4 w-4 ${TEXT[tone]}`} />
        </div>
        <h3 className={`font-semibold ${TEXT[tone]}`}>{title}</h3>
      </div>
      <p className="text-2xl font-bold tabular-nums">{value}<Unit>{unit}</Unit></p>
      <p className="mt-1 text-xs text-base-content/70">{hint}</p>
    </div>
  );
}
