// Types Rust sends to the UI are generated from the Rust structs by ts-rs
// (`cargo test` rewrites src/lib/bindings/). Don't copy them here: change the
// Rust type and re-run the tests. What stays in this file is what Rust passes
// through untyped (API responses) or builds with `json!`.
import type { AnimeSession } from './bindings/AnimeSession';
import type { BlacklistEntry } from './bindings/BlacklistEntry';
import type { Capabilities } from './bindings/Capabilities';
import type { MouseAction } from './bindings/MouseAction';
import type { MouseBindings } from './bindings/MouseBindings';
import type { DictionaryEntry } from './bindings/DictionaryEntry';
import type { DownloadProgress } from './bindings/DownloadProgress';
import type { DictionaryLookupResponse } from './bindings/DictionaryLookupResponse';
import type { DictionarySummary } from './bindings/DictionarySummary';
import type { DiscordDecision } from './bindings/DiscordDecision';
import type { DiscordPresence } from './bindings/DiscordPresence';
import type { DiscordReason } from './bindings/DiscordReason';
import type { ExtAction } from './bindings/ExtAction';
import type { ExtBrowse } from './bindings/ExtBrowse';
import type { ExtBrowseKind } from './bindings/ExtBrowseKind';
import type { ExtChapter } from './bindings/ExtChapter';
import type { ExtComponent } from './bindings/ExtComponent';
import type { ExtExtension } from './bindings/ExtExtension';
import type { ExtInstall } from './bindings/ExtInstall';
import type { ExtManga } from './bindings/ExtManga';
import type { ExtMangaDetail } from './bindings/ExtMangaDetail';
import type { ExtMode } from './bindings/ExtMode';
import type { ExtSource } from './bindings/ExtSource';
import type { ExtStatus } from './bindings/ExtStatus';
import type { FilterPreview } from './bindings/FilterPreview';
import type { HookerState } from './bindings/HookerState';
import type { HookerStatus } from './bindings/HookerStatus';
import type { MediaMatch } from './bindings/MediaMatch';
import type { MangaContinue } from './bindings/MangaContinue';
import type { MangaLibrary } from './bindings/MangaLibrary';
import type { MangaPause } from './bindings/MangaPause';
import type { MangaClock } from './bindings/MangaClock';
import type { ClockStatus } from './bindings/ClockStatus';
import type { MangaSeries } from './bindings/MangaSeries';
import type { MangaLinkSuggestion } from './bindings/MangaLinkSuggestion';
import type { MangaSeriesDetail } from './bindings/MangaSeriesDetail';
import type { MangaSession } from './bindings/MangaSession';
import type { MangaSource } from './bindings/MangaSource';
import type { MangaVolume } from './bindings/MangaVolume';
import type { MokuroBlock } from './bindings/MokuroBlock';
import type { MokuroPage } from './bindings/MokuroPage';
import type { EditedBlock } from './bindings/EditedBlock';
import type { OcrComponent } from './bindings/OcrComponent';
import type { OcrDownload } from './bindings/OcrDownload';
import type { OcrExport } from './bindings/OcrExport';
import type { OcrPage } from './bindings/OcrPage';
import type { OcrEngine } from './bindings/OcrEngine';
import type { OcrStatus } from './bindings/OcrStatus';
import type { OcrVariant } from './bindings/OcrVariant';
import type { OcrVolumeRun } from './bindings/OcrVolumeRun';
import type { ScanSummary } from './bindings/ScanSummary';
import type { MinedSentence } from './bindings/MinedSentence';
import type { MpvSetup } from './bindings/MpvSetup';
import type { NativeGameHookPhase } from './bindings/NativeGameHookPhase';
import type { NativeGameHookStatus } from './bindings/NativeGameHookStatus';
import type { NativeHookCandidate } from './bindings/NativeHookCandidate';
import type { NativeHookTextFilters } from './bindings/NativeHookTextFilters';
import type { ParsedAnime } from './bindings/ParsedAnime';
import type { ProcessEntry } from './bindings/ProcessEntry';
import type { ProgramGuess } from './bindings/ProgramGuess';
import type { PageFit } from './bindings/PageFit';
import type { ReaderBackground } from './bindings/ReaderBackground';
import type { ReaderLayout } from './bindings/ReaderLayout';
import type { ReaderPrefs } from './bindings/ReaderPrefs';
import type { ReaderTarget } from './bindings/ReaderTarget';
import type { ReaderVolume } from './bindings/ReaderVolume';
import type { ReadingDirection } from './bindings/ReadingDirection';
import type { TextLayerMode } from './bindings/TextLayerMode';
import type { PageTransition } from './bindings/PageTransition';
import type { ReadingOverlaySettings } from './bindings/ReadingOverlaySettings';
import type { ReadingOverlayState } from './bindings/ReadingOverlayState';
import type { NotebookEntry } from './bindings/NotebookEntry';
import type { NotebookKind } from './bindings/NotebookKind';
import type { VnCharacter } from './bindings/VnCharacter';
import type { WorkCharacters } from './bindings/WorkCharacters';
import type { AlignedPlacement } from './bindings/AlignedPlacement';
import type { AlignedRow } from './bindings/AlignedRow';
import type { OverlayAppearance } from './bindings/OverlayAppearance';
import type { OverlayPlacement } from './bindings/OverlayPlacement';
import type { Settings } from './bindings/Settings';
import type { StreakStatus } from './bindings/StreakStatus';
import type { TextLine } from './bindings/TextLine';
import type { TodaySummary } from './bindings/TodaySummary';
import type { TrackerSnapshot } from './bindings/TrackerSnapshot';
import type { UpdateInfo } from './bindings/UpdateInfo';
import type { VnApp } from './bindings/VnApp';
import type { VnSession } from './bindings/VnSession';
import type { WebdavAuth } from './bindings/WebdavAuth';
import type { WebdavCacheUsage } from './bindings/WebdavCacheUsage';
import type { OwocrProbe } from './bindings/OwocrProbe';
import type { WebdavProbe } from './bindings/WebdavProbe';
import type { WebdavSyncProgress } from './bindings/WebdavSyncProgress';

export type {
  AnimeSession,
  ExtAction,
  ExtBrowse,
  ExtBrowseKind,
  ExtChapter,
  ExtComponent,
  ExtExtension,
  ExtInstall,
  ExtManga,
  ExtMangaDetail,
  ExtMode,
  ExtSource,
  ExtStatus,
  BlacklistEntry,
  Capabilities,
  MouseAction,
  MouseBindings,
  DictionaryEntry,
  DownloadProgress,
  DictionaryLookupResponse,
  DictionarySummary,
  DiscordDecision,
  DiscordPresence,
  DiscordReason,
  FilterPreview,
  HookerState,
  HookerStatus,
  MediaMatch,
  MangaContinue,
  MangaLibrary,
  MangaPause,
  MangaClock,
  ClockStatus,
  MangaSeries,
  MangaLinkSuggestion,
  MangaSeriesDetail,
  MangaSession,
  MangaSource,
  MangaVolume,
  MokuroBlock,
  MokuroPage,
  EditedBlock,
  OcrComponent,
  OcrDownload,
  OcrExport,
  OcrEngine,
  OcrPage,
  OcrStatus,
  OcrVariant,
  OcrVolumeRun,
  OwocrProbe,
  ScanSummary,
  MinedSentence,
  MpvSetup,
  NativeGameHookPhase,
  NativeGameHookStatus,
  NativeHookCandidate,
  NativeHookTextFilters,
  ParsedAnime,
  ProcessEntry,
  ProgramGuess,
  PageFit,
  ReaderBackground,
  ReaderLayout,
  ReaderPrefs,
  ReaderTarget,
  ReaderVolume,
  ReadingDirection,
  TextLayerMode,
  PageTransition,
  ReadingOverlaySettings,
  ReadingOverlayState,
  NotebookEntry,
  NotebookKind,
  VnCharacter,
  WorkCharacters,
  AlignedPlacement,
  AlignedRow,
  OverlayAppearance,
  OverlayPlacement,
  Settings,
  StreakStatus,
  TextLine,
  TodaySummary,
  TrackerSnapshot,
  UpdateInfo,
  VnApp,
  VnSession,
  WebdavAuth,
  WebdavCacheUsage,
  WebdavProbe,
  WebdavSyncProgress,
};

/** Log types accepted by the NihongoTracker backend (`Backend/src/models/log.model.ts`). */
export type LogType =
  | 'reading'
  | 'anime'
  | 'vn'
  | 'video'
  | 'manga'
  | 'audio'
  | 'movie'
  | 'tv show'
  | 'other'
  | 'game'
  | 'book';

export interface UpdateProgress {
  downloaded?: number;
  total?: number | null;
  done?: boolean;
}

/** `celebration` from the `POST /api/logs` response (`ILogCelebration`). */
export interface LogCelebration {
  xpGained: number;
  streak: number;
  levelUp?: { from: number; to: number };
  xp: {
    current: number;
    toCurrentLevel: number;
    toNextLevel: number;
    level: number;
  };
  rank?: {
    timeframe: string;
    rank: number;
    previousRank: number;
    overtaken: { username: string; avatar?: string; xp?: number }[];
  };
}

/** One row of `GET /api/users/ranking`. */
export interface RankingRow {
  username: string;
  avatar?: string;
  stats: Record<string, number>;
  xp?: number;
  hours?: number;
  episodes?: number;
  chars?: number;
  pages?: number;
  patreon?: { isActive?: boolean; tier?: string | null; customBadgeText?: string; badgeColor?: string; badgeTextColor?: string; hideBadge?: boolean };
  customization?: { nameEffect?: 'none' | 'gradient' | 'glow' | 'shimmer'; nameColor1?: string; nameColor2?: string; avatarFrame?: 'none' | 'bronze' | 'silver' | 'gold' | 'sakura' | 'neon' | 'rainbow' | 'aura' };
}

export interface SocialActivity {
  _id: string;
  actor: { _id?: string; username: string; avatar?: string };
  type: string;
  targetType: string;
  targetId: string;
  metadata?: Record<string, unknown>;
  occurredAt: string;
  importance?: 'normal' | 'important';
}

export interface ActivityFeedPage {
  activities: SocialActivity[];
  nextCursor: string | null;
}

export interface FriendImmersionPresence {
  username: string;
  avatar?: string;
  mediaTitle: string;
  mediaType: string;
  startedAt: string;
  elapsedSeconds: number;
  customization?: RankingRow['customization'];
  patreon?: RankingRow['patreon'];
}

/** One row of `GET /api/users/:username/logs`, which answers a bare array. */
export interface RecentLog {
  _id: string;
  type: LogType | string;
  description: string;
  mediaTitle?: string;
  episodes?: number;
  time?: number;
  chars?: number;
  pages?: number;
  xp: number;
  date: string;
  media?: {
    contentImage?: string | null;
    coverImage?: string | null;
    title?: {
      contentTitleNative?: string;
      contentTitleEnglish?: string;
      contentTitleRomaji?: string;
    };
  } | null;
}

/** Subset of the user returned by `GET /api/auth/verify`. */
export interface UserSummary {
  _id?: string;
  username?: string;
  avatar?: string;
  stats?: {
    userLevel?: number;
    userXp?: number;
    userXpToNextLevel?: number;
    userXpToCurrentLevel?: number;
    readingLevel?: number;
    readingXp?: number;
    readingXpToCurrentLevel?: number;
    readingXpToNextLevel?: number;
    listeningLevel?: number;
    listeningXp?: number;
    listeningXpToCurrentLevel?: number;
    listeningXpToNextLevel?: number;
    currentStreak?: number;
    longestStreak?: number;
  };
  settings?: {
    timezone?: string;
    dayStartHour?: number;
    weekStartsOn?: number;
  };
}

export type StatsRange = 'today' | 'week' | 'month' | 'year' | 'total' | 'custom';

export interface StatsQuery {
  timeRange: StatsRange;
  /** Omitted means every type. */
  types?: string[];
  /** `YYYY-MM-DD`, only with the `custom` range. */
  start?: string;
  end?: string;
}

/** One log's instant inside `statsByType`, with its day in the account's timezone. */
export interface StatsEntry {
  unknownDate?: boolean;
  xp?: number;
  time?: number | null;
  episodes?: number | null;
  localDate?: { dayKey: string; monthKey: string; hour: number };
}

export interface StatsByType {
  type: string;
  count: number;
  totalXp: number;
  totalChars: number;
  totalPages: number;
  totalEpisodes: number;
  totalTimeHours: number;
  dates: StatsEntry[];
}

/** `GET /api/users/:username/stats`; only what the app reads. */
export interface UserStats {
  totals: {
    totalLogs: number;
    totalXp: number;
    totalTimeHours: number;
    readingHours: number;
    listeningHours: number;
    untrackedCount: number;
    totalChars: number;
    dailyAverageHours: number;
    dailyAverageChars: number;
    dayCount: number;
  };
  streaks: { currentStreak: number; longestStreak: number };
  statsByType: StatsByType[];
  readingSpeedData?: Array<{
    type: string;
    time: number;
    chars?: number;
    charsPerHour?: number | null;
    localDate?: { dayKey: string; monthKey: string; hour: number };
  }>;
  readingSpeedByDifficultyData?: Array<{
    type: string;
    mediaId: string;
    mediaTitle: string;
    difficulty: number;
    charsPerHour: number;
  }>;
  timezone: string;
  /** Present when the figures come from the offline copy, not the server. */
  local?: {
    syncedAt: string;
    /** Logs still waiting to be sent; counted, without XP. */
    queued: number;
    dayStartHour: number;
    weekStartsOn: number;
  };
}

export type { LocalStatsStatus } from './bindings/LocalStatsStatus';
export type { DetectedWork } from './bindings/DetectedWork';
export type { LinkMedia } from './bindings/LinkMedia';
export type { RouteChoices } from './bindings/RouteChoices';
export type { RouteView } from './bindings/RouteView';
export type { PresenceTemplate } from './bindings/PresenceTemplate';
export type { FilledLines } from './bindings/FilledLines';
export type { Screenshot } from './bindings/Screenshot';
export type { LocaleTools } from './bindings/LocaleTools';
export type { LibraryProgress } from './bindings/LibraryProgress';
export type { WorkProgress } from './bindings/WorkProgress';
export type { WhatsNew } from './bindings/WhatsNew';
export type { JitenAction } from './bindings/JitenAction';
export type { JitenMeaning } from './bindings/JitenMeaning';
export type { JitenParse } from './bindings/JitenParse';
export type { JitenStatus } from './bindings/JitenStatus';
export type { JitenStudyDeck } from './bindings/JitenStudyDeck';
export type { JitenToken } from './bindings/JitenToken';
export type { JitenWord } from './bindings/JitenWord';
export type { JitenWordState } from './bindings/JitenWordState';

export interface ConnectionStatus {
  ok: boolean;
  reason?: string;
  user?: UserSummary;
}

export interface MediaHit {
  contentId: string;
  title: {
    contentTitleNative: string;
    contentTitleRomaji?: string;
    contentTitleEnglish?: string;
  };
  contentImage: string | null;
  coverImage: string | null;
  isAdult: boolean;
  isAdultImage?: boolean | null;
  synonyms?: string[] | null;
  type?: string;
  episodes?: number | null;
  episodeDuration?: number | null;
}

export interface DiscordPreview {
  decision: DiscordDecision;
  connected: boolean;
}

/** The body sent to `POST /api/logs`, plus the local-only `_detected` block. */
export interface LogPayload {
  type: LogType | string;
  description: string;
  mediaTitle?: string;
  mediaId?: string;
  episodes?: number;
  time?: number;
  chars?: number;
  pages?: number;
  date?: string;
  /** The ID of a route of the VN (`/api/vn-routes`). */
  vnRoute?: string;
  /**
   * Local only: the route read from the window title (`vn_routes::hint_to_payload`),
   * resolved when the log is sent. `null` from the UI drops it.
   */
  _route?: { kind: 'common' | 'true' | 'named'; name?: string } | null;
  _detected?: {
    episode?: number | null;
    /** Every episode a merged queue row covers (`sync::merge_anime_episode`). */
    episodes?: number[];
    season?: number | null;
    file?: string;
    player?: string;
    image?: string | null;
    source?: string;
    exe?: string;
    lines?: number;
    seconds?: number;
    /** Manga reader sessions (`manga::session::log_payload`). */
    seriesId?: string;
    volumeId?: string;
    volume?: string;
  };
}

/** `manga://session-ended`, built with `json!` in `manga::session::log_session`. */
export interface MangaSessionEnded {
  volumeId: string;
  title: string;
  pages: number;
  chars: number;
  minutes: number;
  outcome: 'logged' | 'pending' | 'discarded';
}

export interface PendingItem {
  id: string;
  createdAt: string;
  source: string;
  payload: LogPayload;
}

export interface OutboxItem {
  id: string;
  kind: string;
  status: 'queued' | 'sent' | 'failed';
  attempts: number;
  lastError: string | null;
  createdAt: string;
  payload: LogPayload | Record<string, unknown>;
}

/** Mirrors the server's `sessionHistory` rows, stored locally too. */
export interface TextHistoryEntry {
  id: string;
  contentId: string;
  loggedAt: string;
  charactersLogged: number;
  linesLogged: number;
  sessionSeconds: number;
  readingSpeed: number;
  intelligence?: SessionIntelligence;
}

export interface SessionIntelligence {
  detectionMode: 'automatic' | 'manual' | 'off';
  baselineIntervalSeconds: number | null;
  distractionThresholdSeconds: number | null;
  afkThresholdSeconds: number;
  focusedSeconds: number;
  distractedSeconds: number;
  afkSeconds: number;
  distractionCount: number;
  longestDistractionSeconds: number;
  focusPercentage: number;
  charactersPerMinute: number[];
}

export interface HookerTotals {
  lines: number;
  chars: number;
  timerSeconds: number;
  baselineChars: number;
  baselineLines: number;
  sessionChars: number;
  sessionLines: number;
  mediaTitle: string | null;
  mediaType: string | null;
}

export interface HookerContext {
  cover: string | null;
  totalCharacters: number | null;
  loggedCharacters: number;
  lines: number;
  characters: number;
  history: TextHistoryEntry[];
  updatedAt: string | null;
}

export interface TextSessionSummary {
  contentId: string;
  mediaTitle: string | null;
  mediaType: string | null;
  timerSeconds: number;
  lines: number;
  chars: number;
  sessionChars: number;
  sessionLines: number;
}
