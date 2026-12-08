//! Works that run without a library entry: a visual novel engine, an emulated
//! game or (opt-in) a Steam game in the focused window.
//!
//! The detector never starts a session or a log by itself. It counts the time
//! that the window was focused, searches NihongoTracker for the title and puts
//! the result in Pending (`detected_works`). The user links it, which creates
//! the library entry and a pending log for the counted time, or ignores it.
//! Library entries are not touched: a program that is already registered is
//! never a candidate.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::config::Settings;
use crate::db::VnApp;
use crate::state::AppState;

/// Focused time before a window becomes a candidate. Short visits (a game
/// opened to change a setting) do not fill Pending.
const CANDIDATE_AFTER: Duration = Duration::from_secs(60);
/// Focused time between two writes of the counter to SQLite.
const PERSIST_EVERY: Duration = Duration::from_secs(30);
/// How long a folder listing stays valid.
const LISTING_TTL: Duration = Duration::from_secs(10 * 60);
/// Wait time before a failed search (no connection) runs again.
const SEARCH_RETRY: Duration = Duration::from_secs(10 * 60);

/// Changes when the user ignores a candidate or clears the ignore list, so the
/// watcher loop reloads its copy.
static IGNORED_GENERATION: AtomicU64 = AtomicU64::new(0);

/// Tells the detector that the ignore list changed.
pub fn ignored_changed() {
    IGNORED_GENERATION.fetch_add(1, Ordering::Relaxed);
}

/// One candidate, as Pending shows it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct DetectedWork {
    /// The executable, or `<exe>#<game id>` for an emulated game.
    pub key: String,
    pub exe_path: Option<String>,
    pub window_title: String,
    /// The text that was searched.
    pub query: String,
    /// Engine, emulator or `Steam`.
    pub source: String,
    /// `vn` or `game`.
    pub media_type: String,
    /// Focused seconds counted before the user decided.
    #[cfg_attr(test, ts(type = "number"))]
    pub seconds: i64,
    pub first_seen: String,
    pub last_seen: String,
    /// The best search result. `None` while unsearched or when nothing matched.
    pub media_id: Option<String>,
    pub media_title: Option<String>,
    pub image: Option<String>,
    pub is_adult: bool,
    pub is_adult_image: Option<bool>,
    pub searched: bool,
}

/// The work that the user links a candidate to: the stored search hit or one
/// picked in the search dialog.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct LinkMedia {
    pub content_id: String,
    pub title: String,
    /// `vn` or `game`.
    pub media_type: String,
    pub image: Option<String>,
    pub is_adult: bool,
    pub is_adult_image: Option<bool>,
}

/// The library entry for a linked candidate. An emulated game has no
/// executable of its own to start, so it gets no launch path.
pub fn library_entry(work: &DetectedWork, media: &LinkMedia) -> VnApp {
    let emulated = crate::emulators::split_key(&work.key).1.is_some();
    VnApp {
        exe: work.key.to_lowercase(),
        media_id: media.content_id.clone(),
        media_type: if media.media_type == "game" { "game".into() } else { "vn".into() },
        media_title: media.title.clone(),
        image: media.image.clone(),
        launch_path: if emulated { None } else { work.exe_path.clone() },
        hooker_path: None,
        native_hook_enabled: false,
        native_hook_code: None,
        reader_mode: Default::default(),
        enabled: true,
        is_adult: media.is_adult,
        is_adult_image: media.is_adult_image,
        filter_chinese: None,
        launcher: None,
    }
}

/// The pending log for the time counted before the user linked the
/// candidate, or `None` under one minute.
pub fn pending_payload(work: &DetectedWork, entry: &VnApp) -> Option<serde_json::Value> {
    let minutes = work.seconds / 60;
    if minutes < 1 {
        return None;
    }
    Some(serde_json::json!({
        "type": entry.media_type,
        "mediaId": entry.media_id,
        "description": entry.media_title,
        "date": work.last_seen,
        "time": minutes,
        "_detected": {
            "source": if entry.media_type == "game" { "game" } else { "vn" },
            "exe": entry.exe,
            "seconds": work.seconds,
            "image": entry.image,
        },
    }))
}

/// What a focused window is, before it is a candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sighting {
    pub key: String,
    pub query: String,
    pub source: String,
    pub media_type: &'static str,
}

/// The facts about the focused window that classification needs.
pub struct FocusedWindow<'a> {
    pub process: &'a str,
    pub title: &'a str,
    pub class: &'a str,
    pub exe_path: Option<&'a Path>,
}

/// Which kinds of candidate the settings allow.
#[derive(Debug, Clone, Copy)]
pub struct Allowed {
    pub visual_novels: bool,
    pub games: bool,
    pub steam_games: bool,
}

impl Allowed {
    pub fn from(settings: &Settings) -> Self {
        Allowed {
            visual_novels: settings.detect_visual_novels && settings.vn_auto_detect,
            games: settings.detect_games && settings.vn_auto_detect,
            steam_games: settings.detect_games && settings.vn_auto_detect && settings.auto_detect_steam_games,
        }
    }

    fn any(&self) -> bool {
        self.visual_novels || self.games
    }
}

/// Classifies a focused window. Pure apart from the Steam manifest lookup,
/// which `steam_name` provides, so the rules are testable.
pub fn classify(
    window: &FocusedWindow<'_>,
    listing: &[String],
    allowed: Allowed,
    steam_name: impl FnOnce() -> Option<String>,
) -> Option<Sighting> {
    let process = window.process.to_ascii_lowercase();
    if process.is_empty()
        || crate::engines::is_blacklisted(&process)
        || crate::engines::is_helper_exe(&process)
        || crate::players::lookup(&process).is_some()
        || window.exe_path.is_some_and(|path| crate::engines::is_system_app(&path.to_string_lossy()))
    {
        return None;
    }

    if let Some(game) = crate::emulators::game_in_window(&process, window.title) {
        return allowed.games.then(|| Sighting {
            key: crate::emulators::entry_key(&process, &game.id),
            query: game.display_name(),
            source: game.emulator.to_string(),
            media_type: "game",
        });
    }
    // An emulator without a running game is not a candidate of any kind.
    if crate::emulators::emulator_name(&process).is_some() {
        return None;
    }

    let engine = crate::engines::detect(&process, window.class, window.exe_path, listing);
    let wants_steam = engine.is_some() || allowed.steam_games;
    let steam = if wants_steam { steam_name() } else { None };
    let cleaned = crate::engines::clean_title(window.title);
    let query = steam.clone().unwrap_or_else(|| crate::engines::search_query(&cleaned));
    if query.trim().is_empty() {
        return None;
    }
    match (engine, steam) {
        (Some((name, _)), _) if allowed.visual_novels => {
            Some(Sighting { key: process, query, source: name.to_string(), media_type: "vn" })
        }
        (None, Some(_)) if allowed.steam_games => Some(Sighting { key: process, query, source: "Steam".into(), media_type: "game" }),
        _ => None,
    }
}

struct Seen {
    since_persist: Duration,
    total: Duration,
    written: bool,
}

/// In-memory state of the detector, owned by the watcher loop.
#[derive(Default)]
pub struct Detector {
    seen: HashMap<String, Seen>,
    listings: HashMap<PathBuf, (Instant, Vec<String>)>,
    /// When each key was last searched, so a failed search waits for
    /// [`SEARCH_RETRY`] instead of repeating on every tick.
    searched: HashMap<String, Instant>,
    /// The ignore list and the generation that it was read at.
    ignored: Option<(u64, HashSet<String>)>,
}

impl Detector {
    fn ignored(&mut self, app: &AppHandle) -> &HashSet<String> {
        let generation = IGNORED_GENERATION.load(Ordering::Relaxed);
        if self.ignored.as_ref().is_none_or(|(read_at, _)| *read_at != generation) {
            let list = app.state::<AppState>().db.ignored_detected_works().unwrap_or_default();
            self.ignored = Some((generation, list));
        }
        &self.ignored.as_ref().expect("set above").1
    }

    fn should_search(&mut self, key: &str) -> bool {
        let now = Instant::now();
        match self.searched.get(key) {
            Some(at) if now.duration_since(*at) < SEARCH_RETRY => false,
            _ => {
                self.searched.insert(key.to_string(), now);
                true
            }
        }
    }

    fn listing(&mut self, exe_path: &Path) -> Vec<String> {
        let now = Instant::now();
        if let Some((at, listing)) = self.listings.get(exe_path) {
            if now.duration_since(*at) < LISTING_TTL {
                return listing.clone();
            }
        }
        let listing = crate::engines::folder_listing(exe_path);
        self.listings.insert(exe_path.to_path_buf(), (now, listing.clone()));
        listing
    }
}

/// Whether a library entry already covers a sighting key. An emulator key is
/// covered only by its own entry, never by an entry of the plain emulator.
pub fn is_registered(apps: &[VnApp], key: &str) -> bool {
    apps.iter().any(|app| app.exe.eq_ignore_ascii_case(key))
}

/// One watcher tick. `counting` is false while the user is away. Runs only
/// when no library session is active.
#[allow(clippy::too_many_arguments)]
pub fn tick(
    app: &AppHandle,
    detector: &mut Detector,
    settings: &Settings,
    apps: &[VnApp],
    window: Option<FocusedWindow<'_>>,
    counting: bool,
    elapsed: Duration,
) {
    let allowed = Allowed::from(settings);
    let Some(window) = window else { return };
    if !allowed.any() || !counting {
        return;
    }
    let state = app.state::<AppState>();
    if detector.ignored(app).contains(&window.process.to_ascii_lowercase()) {
        return;
    }
    let listing = window.exe_path.map(|path| detector.listing(path)).unwrap_or_default();
    let exe_path = window.exe_path.map(Path::to_path_buf);
    let Some(sighting) = classify(&window, &listing, allowed, || {
        exe_path.as_deref().and_then(crate::steam::app_for_exe).map(|app| app.name)
    }) else {
        return;
    };
    if detector.ignored(app).contains(&sighting.key) || is_registered(apps, &sighting.key) {
        return;
    }

    let seen = detector.seen.entry(sighting.key.clone()).or_insert(Seen {
        since_persist: Duration::ZERO,
        total: Duration::ZERO,
        written: false,
    });
    seen.total += elapsed;
    seen.since_persist += elapsed;
    if seen.total < CANDIDATE_AFTER {
        return;
    }
    let first_write = !seen.written;
    if !first_write && seen.since_persist < PERSIST_EVERY {
        return;
    }
    let delta = if first_write { seen.total } else { seen.since_persist };
    seen.since_persist = Duration::ZERO;
    seen.written = true;

    let path = window.exe_path.map(|p| p.to_string_lossy().to_string());
    let is_new = match state.db.record_detected_work(&sighting, path.as_deref(), window.title, delta.as_secs() as i64) {
        Ok(new) => new,
        Err(_) => return,
    };
    if is_new {
        let _ = app.emit(crate::sync::EVT_PENDING, ());
        if settings.notifications {
            crate::notifications::show(
                app,
                crate::i18n::work_detected_title(&settings.language),
                &crate::i18n::work_detected_body(&settings.language, &sighting.query),
            );
        }
    }
    if detector.should_search(&sighting.key) {
        search_later(app, sighting);
    }
}

/// Searches NihongoTracker for a candidate in the background. The tick never
/// waits for the network.
fn search_later(app: &AppHandle, sighting: Sighting) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        if state.db.detected_work_searched(&sighting.key) {
            return;
        }
        let client = state.client().await;
        let Ok(hits) = client.search_media(&sighting.query, sighting.media_type, 5).await else { return };
        let best = hits.into_iter().next();
        if state.db.save_detected_match(&sighting.key, best.as_ref()).is_ok() {
            let _ = app.emit(crate::sync::EVT_PENDING, ());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: Allowed = Allowed { visual_novels: true, games: true, steam_games: false };

    fn window<'a>(process: &'a str, title: &'a str, class: &'a str) -> FocusedWindow<'a> {
        FocusedWindow { process, title, class, exe_path: None }
    }

    fn names(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn an_engine_window_is_a_visual_novel_candidate() {
        let found = classify(&window("SenrenBanka.exe", "千恋＊万花 ver1.02", "TVPMainWindow"), &names(&["data.xp3"]), ALL, || None).unwrap();
        assert_eq!(found.key, "senrenbanka.exe");
        assert_eq!(found.query, "千恋＊万花");
        assert_eq!(found.source, "KiriKiri");
        assert_eq!(found.media_type, "vn");
    }

    #[test]
    fn the_steam_name_is_the_search_text() {
        let found = classify(&window("SenrenBanka.exe", "Senren Banka", ""), &names(&["data.xp3"]), ALL, || Some("Senren * Banka".into())).unwrap();
        assert_eq!(found.query, "Senren * Banka");
        assert_eq!(found.media_type, "vn");
    }

    #[test]
    fn steam_games_without_an_engine_need_their_own_switch() {
        let w = window("eldenring.exe", "ELDEN RING", "");
        assert_eq!(classify(&w, &[], ALL, || Some("ELDEN RING".into())), None);
        let with_steam = Allowed { steam_games: true, ..ALL };
        let found = classify(&w, &[], with_steam, || Some("ELDEN RING".into())).unwrap();
        assert_eq!((found.source.as_str(), found.media_type), ("Steam", "game"));
    }

    #[test]
    fn emulated_games_are_keyed_by_game_id() {
        let w = window("Ryujinx.exe", "Ryujinx 1.1.1376 - Famicom Detective Club v1.0.0 (0100D5C00F0A2000) (64-bit)", "");
        let found = classify(&w, &[], ALL, || None).unwrap();
        assert_eq!(found.key, "ryujinx.exe#0100d5c00f0a2000");
        assert_eq!(found.media_type, "game");
        assert_eq!(classify(&window("Ryujinx.exe", "Ryujinx 1.3.272", ""), &[], ALL, || None), None);
        let no_games = Allowed { games: false, ..ALL };
        assert_eq!(classify(&w, &[], no_games, || None), None);
    }

    #[test]
    fn players_browsers_and_helpers_are_never_candidates() {
        assert_eq!(classify(&window("mpv.exe", "[Group] Show - 01.mkv", ""), &names(&["data.xp3"]), ALL, || None), None);
        assert_eq!(classify(&window("chrome.exe", "Something", ""), &names(&["data.xp3"]), ALL, || None), None);
        assert_eq!(classify(&window("config.exe", "Settings", ""), &names(&["data.xp3"]), ALL, || None), None);
        assert_eq!(classify(&window("notes.exe", "Notes", ""), &[], ALL, || None), None);
    }

    fn work(key: &str, seconds: i64) -> DetectedWork {
        DetectedWork {
            key: key.into(),
            exe_path: Some(r"C:\Games\Senren\SenrenBanka.exe".into()),
            window_title: "千恋＊万花".into(),
            query: "千恋＊万花".into(),
            source: "KiriKiri".into(),
            media_type: "vn".into(),
            seconds,
            first_seen: "2026-12-05T10:00:00Z".into(),
            last_seen: "2026-12-05T11:00:00Z".into(),
            media_id: None,
            media_title: None,
            image: None,
            is_adult: false,
            is_adult_image: None,
            searched: true,
        }
    }

    fn media(media_type: &str) -> LinkMedia {
        LinkMedia {
            content_id: "v19073".into(),
            title: "千恋＊万花".into(),
            media_type: media_type.into(),
            image: Some("https://example.test/cover.jpg".into()),
            is_adult: true,
            is_adult_image: Some(false),
        }
    }

    #[test]
    fn linking_keeps_the_adult_flags_and_the_launch_path() {
        let entry = library_entry(&work("SenrenBanka.exe", 0), &media("vn"));
        assert_eq!(entry.exe, "senrenbanka.exe");
        assert_eq!(entry.media_type, "vn");
        assert!(entry.is_adult);
        assert_eq!(entry.is_adult_image, Some(false));
        assert!(entry.launch_path.is_some());
        let emulated = library_entry(&work("ryujinx.exe#0100d5c00f0a2000", 0), &media("game"));
        assert_eq!(emulated.launch_path, None);
        assert_eq!(emulated.media_type, "game");
    }

    #[test]
    fn counted_time_becomes_a_pending_log_from_one_minute() {
        let entry = library_entry(&work("SenrenBanka.exe", 59), &media("vn"));
        assert_eq!(pending_payload(&work("SenrenBanka.exe", 59), &entry), None);
        let payload = pending_payload(&work("SenrenBanka.exe", 3_700), &entry).unwrap();
        assert_eq!(payload["time"], 61);
        assert_eq!(payload["mediaId"], "v19073");
        assert_eq!(payload["description"], "千恋＊万花");
        assert_eq!(payload["_detected"]["source"], "vn");
    }

    #[test]
    fn registered_keys_are_skipped_exactly() {
        let app = |exe: &str| VnApp {
            exe: exe.into(),
            media_id: "v1".into(),
            media_type: "vn".into(),
            media_title: "T".into(),
            image: None,
            launch_path: None,
            hooker_path: None,
            native_hook_enabled: false,
            native_hook_code: None,
            reader_mode: Default::default(),
            enabled: true,
            is_adult: false,
            is_adult_image: None,
            filter_chinese: None,
            launcher: None,
        };
        let apps = vec![app("aokana.exe"), app("ryujinx.exe#0100aaaa00000000")];
        assert!(is_registered(&apps, "aokana.exe"));
        assert!(is_registered(&apps, "ryujinx.exe#0100aaaa00000000"));
        assert!(!is_registered(&apps, "ryujinx.exe#0100bbbb00000000"));
    }
}
