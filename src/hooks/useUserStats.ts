import { useEffect, useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { ipc } from '../lib/ipc';
import { todayKey } from '../lib/stats';
import type { StatsQuery, UserStats } from '../lib/types';
import { useAppStore } from '../store/useAppStore';

/** Shared prefix: a delivered log marks every cached period stale. */
export const USER_STATS_KEY = 'user-stats';

export function useUserStats(query: StatsQuery) {
  const online = useAppStore((s) => s.online);
  const username = useAppStore((s) => s.settings?.username ?? '');
  const server = useAppStore((s) => s.settings?.api_base_url ?? '');
  // With the offline copy there is something to ask for without a connection:
  // Rust answers from it.
  const offlineCopy = useAppStore((s) => s.settings?.offline_stats ?? false);
  const reachable = online === true;
  return useQuery({
    queryKey: [USER_STATS_KEY, server, username, query, reachable],
    queryFn: () => ipc.userStats(query),
    enabled: Boolean(username) && (reachable || (offlineCopy && online === false)),
    // Without a connection react-query would hold the call back.
    networkMode: 'always',
    // The answer carries every log's date, so it is not asked for on each visit.
    staleTime: 5 * 60_000,
    gcTime: 30 * 60_000,
    retry: false,
    // The last figures stay up while another period loads, never another account's.
    placeholderData: (previous, last) =>
      last?.queryKey[1] === server && last.queryKey[2] === username ? previous : undefined,
  });
}

/** The account's current day and first weekday. Re-read every minute, so a
 *  window left open turns over with the day. Started offline there is no
 *  account yet, so the copy's own settings stand in. */
export function useAccountDay(local?: UserStats['local']) {
  const settings = useAppStore((s) => s.user?.settings);
  const [, setMinute] = useState(0);
  useEffect(() => {
    const timer = window.setInterval(() => setMinute((value) => value + 1), 60_000);
    return () => window.clearInterval(timer);
  }, []);
  return {
    // Monday, the web's default.
    weekStartsOn: settings?.weekStartsOn ?? local?.weekStartsOn ?? 1,
    dayStartHour: settings?.dayStartHour ?? local?.dayStartHour ?? 0,
    timezone: (answerTimezone?: string) => settings?.timezone || answerTimezone || 'UTC',
    today: (answerTimezone?: string) => todayKey(
      new Date(),
      settings?.timezone || answerTimezone,
      settings?.dayStartHour ?? local?.dayStartHour ?? 0,
    ),
  };
}
