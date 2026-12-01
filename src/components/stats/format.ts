import i18n from '../../i18n';
import { keyToDate } from '../../lib/stats';

export function formatNumber(value: number, digits = 0): string {
  return new Intl.NumberFormat(i18n.language, { maximumFractionDigits: digits }).format(value);
}

export function formatDay(key: string, options: Intl.DateTimeFormatOptions = {
  weekday: 'short', year: 'numeric', month: 'short', day: 'numeric',
}): string {
  return new Intl.DateTimeFormat(i18n.language, { ...options, timeZone: 'UTC' }).format(keyToDate(key));
}

