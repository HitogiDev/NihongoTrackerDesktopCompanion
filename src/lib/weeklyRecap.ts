/** Day keys (`YYYY-MM-DD`) of this week so far and of the whole last week. */
export function weekRanges(today: string, weekStartsOn: number) {
  const [year, month, day] = today.split('-').map(Number);
  const date = new Date(Date.UTC(year, month - 1, day));
  const key = (value: Date) => value.toISOString().slice(0, 10);
  const shift = (days: number) => new Date(date.getTime() + days * 86_400_000);
  const intoWeek = (date.getUTCDay() - weekStartsOn + 7) % 7;
  return {
    thisWeek: { start: key(shift(-intoWeek)), end: today },
    lastWeek: { start: key(shift(-intoWeek - 7)), end: key(shift(-intoWeek - 1)) },
    /** Days of this week so far, today included. */
    days: intoWeek + 1,
  };
}

/** The change from `before` to `now` in whole percent, `null` without a base. */
export function change(now: number, before: number): number | null {
  if (!before) return null;
  return Math.round(((now - before) / before) * 100);
}
