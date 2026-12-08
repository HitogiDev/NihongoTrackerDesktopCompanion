import { Activity, BarChart3, BookImage, BookmarkPlus, Camera, Inbox, Library, Trophy, UsersRound, type LucideIcon } from 'lucide-react';

export type NavItem = { to: string; labelKey: string; icon: LucideIcon; shortcut: string; end?: boolean; badge?: 'pending' };

// The main window's sections, shared by the sidebar and the command palette.
export const TRACKER_NAV: NavItem[] = [
  { to: '/', labelKey: 'activity', icon: Activity, shortcut: '1', end: true },
  { to: '/stats', labelKey: 'stats', icon: BarChart3, shortcut: '8' },
  { to: '/queue', labelKey: 'pending', icon: Inbox, shortcut: '2', badge: 'pending' },
  { to: '/library', labelKey: 'library', icon: Library, shortcut: '3' },
  // 7, not 4: the shortcuts people already use keep their sections.
  { to: '/manga', labelKey: 'manga', icon: BookImage, shortcut: '7' },
  { to: '/mining', labelKey: 'mining', icon: BookmarkPlus, shortcut: '4' },
  { to: '/screenshots', labelKey: 'screenshots', icon: Camera, shortcut: '9' },
];

export const COMMUNITY_NAV: NavItem[] = [
  { to: '/social', labelKey: 'social', icon: UsersRound, shortcut: '5' },
  { to: '/ranking', labelKey: 'ranking', icon: Trophy, shortcut: '6' },
];
