//! The detection loop: reads the window list once a second, keeps an anime and
//! a visual-novel session in sync with what is actually on screen, and turns a
//! finished session into a log (queued or parked for confirmation).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::json;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use tauri::{AppHandle, Emitter, Manager};

use crate::config::Settings;
use crate::db::{TextState, VnApp};
use crate::parser;
use crate::platform;
use crate::players;
use crate::playback::{Playback, PlaybackSource};
use crate::state::{
    AnimeSession, AppState, MediaMatch, PlaybackSnapshot, TrackerSnapshot, VnSession,
};
use crate::sync;

pub const EVT_TRACKER: &str = "tracker://state";
pub const EVT_VN_STARTED: &str = "vn://started";
pub const EVT_VN_ENDED: &str = "vn://ended";

pub fn spawn(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut processes = ProcessWatch::new();
        let mut last_emitted: Option<TrackerSnapshot> = None;
        let mut persist_countdown: u64 = 0;
        let mut detector = crate::detect::Detector::default();
        let mut last_tick = Instant::now();
        loop {
            let settings = {
                let state = app.state::<AppState>();
                state.settings_snapshot().await
            };
            let interval = settings.poll_interval_ms.clamp(250, 10_000);

            let now = Instant::now();
            let elapsed = credited_elapsed(now.duration_since(last_tick), interval);
            last_tick = now;

            tick(&app, &mut processes, &mut detector, &mut last_emitted, &settings, elapsed, &mut persist_countdown).await;
            tokio::time::sleep(Duration::from_millis(interval)).await;
        }
    });
}

/// Real time between two ticks, which is what sessions are credited with: the
/// sleep comes after the tick, so the period is the interval plus however long
/// the tick took, and an interval like 750 ms is not a whole second. Capped so a
/// suspended machine or a stalled loop does not turn the gap into reading time.
fn credited_elapsed(since_last_tick: Duration, interval_ms: u64) -> Duration {
    let cap = Duration::from_millis(interval_ms.saturating_mul(3)).max(Duration::from_secs(5));
    since_last_tick.min(cap)
}

struct Observed {
    windows: Vec<platform::WindowInfo>,
    foreground_process: Option<String>,
    foreground_title: Option<String>,
    idle_seconds: u64,
    foreground_pid: Option<u32>,
    /// Shared with [`ProcessWatch`], which only rebuilds it when the process
    /// list changed.
    running: Arc<HashMap<String, Vec<ObservedProcess>>>,
    /// Players on the desktop's media bus (MPRIS on Linux), for when their
    /// window titles cannot be read.
    media: Vec<platform::MediaPlayer>,
}

struct ObservedProcess {
    pid: u32,
    image_path: Option<PathBuf>,
}

impl Observed {
    /// The focused window of another program, with its class and executable,
    /// for `detect::tick`.
    fn focused_window(&self) -> Option<crate::detect::FocusedWindow<'_>> {
        let pid = self.foreground_pid?;
        if pid == std::process::id() {
            return None;
        }
        let process = self.foreground_process.as_deref()?;
        let title = self.foreground_title.as_deref()?;
        let class = self
            .windows
            .iter()
            .find(|w| w.pid == pid && w.title == title)
            .or_else(|| self.windows.iter().find(|w| w.pid == pid))
            .map(|w| w.class.as_str())
            .unwrap_or("");
        let exe_path = self
            .running
            .get(process)
            .and_then(|found| found.iter().find(|p| p.pid == pid))
            .and_then(|p| p.image_path.as_deref());
        Some(crate::detect::FocusedWindow { process, title, class, exe_path })
    }

    /// Whether a library key runs now. An emulator key (`<exe>#<id>`) also
    /// needs a window of that emulator that shows its game.
    fn runs(&self, key: &str) -> bool {
        let (exe, game) = crate::emulators::split_key(key);
        let exe = exe.to_ascii_lowercase();
        if !self.running.contains_key(&exe) {
            return false;
        }
        let Some(game) = game else { return true };
        self.windows.iter().any(|w| {
            w.process == exe && crate::emulators::game_in_window(&w.process, &w.title).is_some_and(|found| found.id == game)
        })
    }

    fn active_window_summary(&self) -> (Option<String>, Option<String>) {
        if self.foreground_pid == Some(std::process::id()) {
            return (None, None);
        }
        (self.foreground_process.clone(), self.foreground_title.clone())
    }
}

/// How often every process on the machine is scanned. The poll interval is
/// configurable, so this is measured in time, not in ticks.
const FULL_REFRESH_EVERY: Duration = Duration::from_secs(5);

fn process_refresh_kind() -> ProcessRefreshKind {
    let refresh = ProcessRefreshKind::new().with_exe(UpdateKind::OnlyIfNotSet);
    // Outside Windows the command line names Wine / Proton games (see
    // `platform::process_key`).
    #[cfg(not(windows))]
    let refresh = refresh.with_cmd(UpdateKind::OnlyIfNotSet);
    refresh
}

/// The process list the detector matches against. Scanning every process is
/// the expensive part of a tick and the list barely changes, so the full scan
/// runs every [`FULL_REFRESH_EVERY`]; in between only the processes that can
/// change what is detected right now are refreshed (see `observe`).
struct ProcessWatch {
    sys: System,
    last_full: Option<Instant>,
    running: Arc<HashMap<String, Vec<ObservedProcess>>>,
}

impl ProcessWatch {
    fn new() -> Self {
        Self { sys: System::new(), last_full: None, running: Arc::default() }
    }

    fn knows(&self, pid: u32) -> bool {
        self.sys.process(Pid::from_u32(pid)).is_some()
    }

    /// Full scan on the first call and every [`FULL_REFRESH_EVERY`]; otherwise
    /// only `watched`, so a process that starts or exits among them is seen on
    /// this same tick (dead ones are dropped: `remove_dead = true` only touches
    /// the pids that were asked for).
    fn refresh(&mut self, now: Instant, watched: &[u32]) {
        let full = self
            .last_full
            .is_none_or(|last| now.saturating_duration_since(last) >= FULL_REFRESH_EVERY);
        let changed = if full {
            self.sys.refresh_processes_specifics(ProcessesToUpdate::All, true, process_refresh_kind());
            self.last_full = Some(now);
            true
        } else {
            let mut pids: Vec<Pid> = watched.iter().copied().map(Pid::from_u32).collect();
            pids.sort_unstable();
            pids.dedup();
            if pids.is_empty() {
                false
            } else {
                let known = |sys: &System| pids.iter().map(|pid| sys.process(*pid).is_some()).collect::<Vec<_>>();
                let before = known(&self.sys);
                self.sys.refresh_processes_specifics(ProcessesToUpdate::Some(&pids), true, process_refresh_kind());
                before != known(&self.sys)
            }
        };
        if changed {
            let mut running: HashMap<String, Vec<ObservedProcess>> = HashMap::new();
            for (pid, process) in self.sys.processes() {
                running.entry(platform::process_key(process)).or_default().push(ObservedProcess {
                    pid: pid.as_u32(),
                    image_path: process.exe().map(PathBuf::from),
                });
            }
            self.running = Arc::new(running);
        }
    }
}

fn is_fushi(process_key: &str) -> bool {
    process_key.trim_end_matches(".exe") == crate::fushi::PROCESS
}

/// `session_pids`: the processes of the sessions in progress, whose exit must
/// end them on this tick.
fn observe(processes: &mut ProcessWatch, now: Instant, session_pids: &[u32]) -> Observed {
    let windows = platform::visible_windows();
    let fg = platform::foreground_window();

    // Between full scans: the focused process, the sessions' own, any window
    // whose process is new (a game or a player that just opened) and Fushi,
    // which is detected by its process rather than by a window title.
    let mut watched: Vec<u32> = session_pids.to_vec();
    watched.extend(fg.as_ref().map(|w| w.pid));
    watched.extend(windows.iter().map(|w| w.pid).filter(|pid| !processes.knows(*pid)));
    watched.extend(
        processes
            .running
            .iter()
            .filter(|(key, _)| is_fushi(key))
            .flat_map(|(_, found)| found.iter().map(|process| process.pid)),
    );
    processes.refresh(now, &watched);

    let sys = &processes.sys;
    let name_of = |pid: u32| -> String {
        sys.process(Pid::from_u32(pid))
            .map(platform::process_key)
            .unwrap_or_default()
    };

    let windows = windows
        .into_iter()
        .map(|mut w| {
            w.process = name_of(w.pid);
            w
        })
        .collect();

    Observed {
        windows,
        foreground_process: fg.as_ref().map(|w| name_of(w.pid)),
        foreground_pid: fg.as_ref().map(|w| w.pid),
        foreground_title: fg.map(|w| w.title),
        idle_seconds: platform::idle_seconds(),
        running: processes.running.clone(),
        media: platform::media_players(),
    }
}

async fn tick(
    app: &AppHandle,
    processes: &mut ProcessWatch,
    detector: &mut crate::detect::Detector,
    last_emitted: &mut Option<TrackerSnapshot>,
    settings: &Settings,
    elapsed: Duration,
    persist_countdown: &mut u64,
) {
    let state = app.state::<AppState>();

    let mut snapshot = state.tracker.read().await.clone();
    let session_pids: Vec<u32> = snapshot.vn.iter().map(|session| session.pid).collect();
    let observed = observe(processes, Instant::now(), &session_pids);
    apply_vn_timer_edit(&state, &mut snapshot);
    snapshot.capabilities = platform::capabilities();
    snapshot.platform_supported = snapshot.capabilities.window_titles
        || snapshot.capabilities.media_sessions
        || snapshot.capabilities.foreground;
    snapshot.enabled = settings.detect_players || settings.detect_visual_novels || settings.detect_games;
    (snapshot.active_process, snapshot.active_window) = observed.active_window_summary();
    snapshot.idle_seconds = observed.idle_seconds;

    // Read once per tick; the list only changes when the library is edited.
    let vn_apps = state.db.vn_apps_cached().unwrap_or_else(|_| Arc::from(Vec::new()));

    if settings.detect_players {
        update_anime(app, &mut snapshot, &observed, settings, elapsed).await;
    } else {
        snapshot.anime = None;
    }

    if settings.detect_visual_novels || settings.detect_games {
        update_vn(app, &mut snapshot, &observed, &vn_apps, settings, elapsed, persist_countdown).await;
    } else if snapshot.vn.is_some() {
        finish_vn(app, &mut snapshot, settings).await;
    }

    // Unregistered works are suggested only while no library session runs.
    if snapshot.vn.is_none() {
        let afk = settings.afk_timeout_secs > 0 && observed.idle_seconds >= settings.afk_timeout_secs;
        crate::detect::tick(app, detector, settings, &vn_apps, observed.focused_window(), !afk, elapsed);
    }

    snapshot.manga = crate::manga::session::tick(app, settings, elapsed, observed.idle_seconds);

    crate::reading_overlay::sync_session(app, &snapshot, &vn_apps, settings);
    update_native_game_hook(app, &mut snapshot, &observed, &vn_apps);
    crate::reading_overlay::sync_hook(app, &snapshot.game_hook);
    crate::platform::watch_mouse_buttons(
        settings.mouse_bindings.mask(),
        snapshot.vn.as_ref().map_or(0, |session| session.pid),
    );

    snapshot.queued_count = state.db.queued_count();
    snapshot.pending_count = state.db.pending_count() + state.db.detected_work_count();

    let mut current = state.tracker.write().await;
    apply_vn_timer_edit(&state, &mut snapshot);
    *current = snapshot.clone();
    drop(current);
    // New windows ask for the state with `get_tracker_state` when they open,
    // so an unchanged snapshot needs no event.
    if should_emit(last_emitted.as_ref(), &snapshot) {
        let _ = app.emit(EVT_TRACKER, &snapshot);
    }
    // A reader that connects gets the current status on its own (see
    // `native_bridge::serve`); the broadcast is only for changes.
    if last_emitted.as_ref().is_none_or(|last| last.game_hook != snapshot.game_hook) {
        crate::native_bridge::publish_status(app, &snapshot.game_hook).await;
    }
    // Hands the presence to its own thread, which owns the rate limit and the
    // socket and drops a presence equal to the one published; nothing here can
    // block on Discord. Called every tick: a blacklist edit must still apply.
    crate::discord::update(app, &snapshot, settings).await;
    *last_emitted = Some(snapshot);
}

/// Whether the UI, last sent `prev`, needs `next`. The idle time only shows on
/// the VN card, so without a VN session it changing alone is not news; neither
/// is the sub-second remainder of a timer, which is never serialized.
fn should_emit(prev: Option<&TrackerSnapshot>, next: &TrackerSnapshot) -> bool {
    fn visible(snapshot: &TrackerSnapshot) -> TrackerSnapshot {
        let mut snapshot = snapshot.clone();
        if snapshot.vn.is_none() {
            snapshot.idle_seconds = 0;
        }
        if let Some(anime) = snapshot.anime.as_mut() {
            anime.elapsed_carry_ms = 0;
        }
        if let Some(vn) = snapshot.vn.as_mut() {
            vn.elapsed_carry_ms = 0;
        }
        snapshot
    }
    prev.is_none_or(|prev| visible(prev) != visible(next))
}

fn apply_vn_timer_edit(state: &AppState, snapshot: &mut TrackerSnapshot) {
    let Some(edit) = state.vn_timer_edit.lock().unwrap().take() else { return; };
    let Some(session) = snapshot.vn.as_mut() else { return; };
    if !edit.apply(session) { return; }
    let mut stored = state.db.get_text_state(&session.content_id);
    stored.timer_seconds = session.elapsed_secs as i64;
    let _ = state.db.save_text_state(&stored);
}

fn update_native_game_hook(
    app: &AppHandle,
    snapshot: &mut TrackerSnapshot,
    observed: &Observed,
    vn_apps: &[VnApp],
) {
    let state = app.state::<AppState>();
    let target = snapshot.vn.as_ref().and_then(|session| {
        if session.media_type != "game" && session.media_type != "vn" {
            return None;
        }
        let entry = vn_apps
            .iter()
            .find(|entry| entry.enabled && entry.native_hook_enabled && entry.exe == session.exe)?;
        let processes = observed.running.get(&entry.exe)?;
        let process = processes
            .iter()
            .find(|process| process.pid == session.pid)
            .or_else(|| processes.first())?;
        Some(crate::native_hook::GameHookTarget {
            content_id: session.content_id.clone(),
            exe: entry.exe.clone(),
            pid: process.pid,
            image_path: process.image_path.clone(),
            selected_hook_code: entry.native_hook_code.clone(),
        })
    });
    state.game_hook.reconcile(app, target);
    snapshot.game_hook = state.game_hook.status();
}

// ── anime ──────────────────────────────────────────────────────────────

async fn update_anime(
    app: &AppHandle,
    snapshot: &mut TrackerSnapshot,
    observed: &Observed,
    settings: &Settings,
    elapsed: Duration,
) {
    // Fushi's window never names the file; its database does (`fushi.rs`), so
    // it joins the media bus. A paused row is also what any old one looks like:
    // it keeps a Fushi session going but never starts one.
    let fushi = observed
        .running
        .keys()
        .any(|key| is_fushi(key))
        .then(crate::fushi::now_playing)
        .flatten()
        .filter(|media| !media.paused || snapshot.anime.as_ref().is_some_and(|s| s.player == "Fushi"));

    // Window titles first, as on Windows; then the media bus, which is all a
    // Wayland session or a macOS install without Screen Recording offers.
    let detected = observed.windows.iter().find_map(|w| {
        let player = players::lookup(&w.process)?;
        let file = player.extract_file_name(&w.title)?;
        Some((player.name.to_string(), file, None))
    }).or_else(|| observed.media.iter().chain(fushi.iter()).find_map(|media| {
        let player = players::lookup(&media.name)?;
        let file = players::media_file_name(media.url.as_deref(), media.title.as_deref())?;
        let file = player.extract_file_name(&file)?;
        Some((player.name.to_string(), file, Some(media)))
    }));

    let Some((player_name, file_name, media)) = detected else {
        // Player closed or went idle: drop the session (an unfinished episode
        // is simply not logged).
        snapshot.anime = None;
        let state = app.state::<AppState>();
        *state.playback.write().await = None;
        return;
    };

    let parsed = parser::parse(&file_name);
    let key = format!(
        "{}|s{}|e{}",
        parsed.title.to_lowercase(),
        parsed.season.unwrap_or(1),
        parsed.episode.map(|e| e.to_string()).unwrap_or_else(|| "?".into())
    );

    let is_new = snapshot
        .anime
        .as_ref()
        .map(|s| s.key != key)
        .unwrap_or(true);

    if is_new {
        let title = parsed.title.clone();
        snapshot.anime = Some(AnimeSession {
            key: key.clone(),
            player: player_name.clone(),
            file_name: file_name.clone(),
            resolved: false,
            unmatched: false,
            parsed,
            media: None,
            elapsed_secs: 0,
            elapsed_carry_ms: 0,
            threshold_secs: threshold_for(settings, None),
            threshold_percent: settings.anime_threshold_percent.clamp(1, 100),
            position_secs: None,
            duration_secs: None,
            paused: false,
            source: PlaybackSource::Elapsed,
            progress: 0.0,
            logged: false,
            pending: false,
            started_at: crate::db::now_iso(),
        });
        // The lookup runs off the tick so a slow network never stalls detection.
        request_media(app, &title, "anime");
    }

    let Some(session) = snapshot.anime.as_mut() else {
        return;
    };

    if !session.resolved {
        if let Some(result) = peek_media(app, &session.parsed.title, "anime").await {
            session.threshold_secs = threshold_for(settings, result.as_ref());
            session.unmatched = result.is_none();
            session.media = result;
            session.resolved = true;
        }
    }

    // Where the player said it was on the previous tick. Probing runs off the
    // tick (see `request_playback`), so this is at most one second stale — which
    // does not matter over a 24-minute episode.
    let reported = match media {
        // The media bus already carries the position; no probe needed.
        Some(media) => media_playback(media).filter(|_| settings.use_player_position),
        None => {
            let reported = {
                let state = app.state::<AppState>();
                let cell = state.playback.read().await;
                cell.as_ref()
                    .filter(|snapshot| snapshot.player == player_name)
                    .map(|snapshot| snapshot.playback.clone())
            };
            request_playback(app, &player_name);
            reported
        }
    };

    match reported {
        Some(playback) => {
            session.position_secs = Some(playback.position_secs);
            session.duration_secs = Some(playback.duration_secs);
            session.paused = playback.paused;
            session.source = PlaybackSource::Player;
            if !playback.paused {
                session.credit_elapsed(elapsed);
            }
        }
        None => {
            session.position_secs = None;
            session.duration_secs = None;
            session.paused = false;
            session.source = PlaybackSource::Elapsed;
            session.credit_elapsed(elapsed);
        }
    }
    session.progress = session.compute_progress();

    if session.ready() && !session.logged {
        session.logged = true;
        let snapshot = session.clone();
        session.pending =
            commit_anime(app, &snapshot, settings, false, "").await == AnimeCommit::Pending;
    }
}

/// Where `commit_anime` put the episode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimeCommit {
    /// Straight to the outbox.
    Sent,
    /// Parked in the pending queue until the user confirms it.
    Pending,
    /// Already logged today, or nothing to log it as.
    Skipped,
}

fn media_playback(media: &platform::MediaPlayer) -> Option<Playback> {
    let duration = media.duration_secs.filter(|duration| *duration > 0.0)?;
    Some(Playback {
        position_secs: media.position_secs.unwrap_or(0.0),
        duration_secs: duration,
        paused: media.paused,
        file: media.url.clone(),
    })
}

fn threshold_for(settings: &Settings, media: Option<&MediaMatch>) -> u64 {
    let minutes = media
        .and_then(|m| m.episode_duration)
        .filter(|d| *d > 0)
        .unwrap_or(settings.anime_episode_minutes);
    let secs = (minutes as u64 * 60)
        .saturating_mul(settings.anime_threshold_percent.clamp(1, 100) as u64)
        / 100;
    secs.max(30)
}

/// Turn a finished (or manually accepted) episode into a log.
/// `forced` comes from the user pressing "log now", which also means the
/// confirmation step is redundant.
pub async fn commit_anime(
    app: &AppHandle,
    session: &AnimeSession,
    settings: &Settings,
    forced: bool,
    comment: &str,
) -> AnimeCommit {
    let state = app.state::<AppState>();
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let dedup_key = format!("anime:{}:{today}", session.key);
    if state.db.was_logged(&dedup_key) {
        return AnimeCommit::Skipped;
    }

    let title = session
        .media
        .as_ref()
        .map(|m| m.title.clone())
        .unwrap_or_else(|| session.parsed.title.clone());
    if title.trim().is_empty() {
        return AnimeCommit::Skipped;
    }

    let mut payload = json!({
        "type": "anime",
        "description": title,
        "mediaTitle": title,
        "episodes": session.parsed.episode_count(),
        "date": chrono::Utc::now().to_rfc3339(),
    });
    if forced && !comment.trim().is_empty() {
        payload["description"] = json!(comment.trim());
    }
    if let Some(media) = &session.media {
        payload["mediaId"] = json!(media.content_id);
    }
    if settings.anime_log_time {
        let minutes = (session.elapsed_secs / 60).max(1);
        payload["time"] = json!(minutes);
    }
    // Extra context the UI shows while the log waits for confirmation.
    payload["_detected"] = json!({
        "episode": session.parsed.episode,
        "season": session.parsed.season,
        "file": session.file_name,
        "player": session.player,
        "image": session.media.as_ref().and_then(|m| m.image.clone()),
    });

    let _ = state.db.remember_logged(&dedup_key);

    let lang = settings.language.as_str();
    let episode_label = crate::i18n::episode_label(lang, session.parsed.episode);

    // Pressing "log now" is itself the confirmation, so it skips the queue.
    let send_now = forced || (settings.anime_auto_log && session.media.is_some());

    if send_now {
        sync::enqueue_log(app, &payload);
        notify(
            app,
            settings,
            crate::i18n::episode_logged(lang),
            &format!("{title} — {episode_label}"),
        );
        flush_later(app);
        AnimeCommit::Sent
    } else {
        sync::add_anime_pending(app, &payload);
        notify(
            app,
            settings,
            crate::i18n::ready_to_log(lang),
            &format!("{title} — {episode_label}"),
        );
        AnimeCommit::Pending
    }
}

// ── visual novels ──────────────────────────────────────────────────────

async fn update_vn(
    app: &AppHandle,
    snapshot: &mut TrackerSnapshot,
    observed: &Observed,
    apps: &[VnApp],
    settings: &Settings,
    elapsed: Duration,
    persist_countdown: &mut u64,
) {
    let state = app.state::<AppState>();

    let eligible = apps
        .iter()
        .filter(|a| a.enabled && if a.media_type == "game" { settings.detect_games } else { settings.detect_visual_novels })
        .filter(|a| observed.runs(&a.exe))
        .collect::<Vec<_>>();
    // Prefer the foreground work. If focus moves elsewhere, retain the current
    // session rather than switching to another background process each tick.
    let running = eligible.iter().copied()
        .find(|a| observed.foreground_process.as_deref() == Some(crate::emulators::split_key(&a.exe).0))
        .or_else(|| eligible.iter().copied().find(|a| snapshot.vn.as_ref().is_some_and(|s| s.exe == a.exe)))
        .or_else(|| eligible.first().copied());

    match (running, snapshot.vn.is_some()) {
        (None, true) => {
            finish_vn(app, snapshot, settings).await;
            return;
        }
        (None, false) => return,
        (Some(_), _) => {}
    }

    let vn_app = running.expect("checked above");
    let processes = observed
        .running
        .get(&crate::emulators::split_key(&vn_app.exe).0.to_ascii_lowercase())
        .expect("eligible VN app has a running process");
    let process = processes
        .iter()
        .find(|process| Some(process.pid) == observed.foreground_pid)
        .or_else(|| {
            snapshot
                .vn
                .as_ref()
                .filter(|session| session.exe == vn_app.exe)
                .and_then(|session| processes.iter().find(|process| process.pid == session.pid))
        })
        .or_else(|| processes.first())
        .expect("eligible VN app has a running process");
    let pid = process.pid;
    let restart = snapshot
        .vn
        .as_ref()
        .map(|s| s.exe != vn_app.exe || s.pid != pid)
        .unwrap_or(true);

    if restart {
        if snapshot.vn.is_some() {
            finish_vn(app, snapshot, settings).await;
        }
        state.session_paused.store(false, std::sync::atomic::Ordering::Release);
        let stored = state.db.get_text_state(&vn_app.media_id);
        let resumed = resume_text_state(&stored, state.db.text_totals(&vn_app.media_id));
        let _ = state.db.save_text_state(&TextState {
            media_type: Some(vn_app.media_type.clone()),
            media_title: Some(vn_app.media_title.clone()),
            ..resumed.clone()
        });

        snapshot.vn = Some(VnSession {
            exe: vn_app.exe.clone(),
            pid,
            content_id: vn_app.media_id.clone(),
            media_title: vn_app.media_title.clone(),
            media_type: vn_app.media_type.clone(),
            image: vn_app.image.clone(),
            is_adult: vn_app.is_adult,
            is_adult_image: vn_app.is_adult_image,
            elapsed_secs: resumed.timer_seconds as u64,
            elapsed_carry_ms: 0,
            counting: false,
            paused_by_user: false,
            started_at: crate::db::now_iso(),
            session_chars: 0,
            session_lines: 0,
            section: None,
            last_section: None,
            route_hint: None,
            title_seen: String::new(),
        });

        // Keep the reader and mining context on the detected work, even if a
        // game does not open or connect the reader automatically.
        if vn_app.media_type == "vn" {
            crate::discord::request_vn_image_rating(app, vn_app.media_id.clone(), true);
        }
        {
            let mut hooker = state.hooker.write().await;
            hooker.content_id = Some(vn_app.media_id.clone());
            hooker.content_title = Some(vn_app.media_title.clone());
        }
        if settings.texthooker_autoconnect && !vn_app.native_hook_enabled {
            let _ = state.hooker_tx.send(crate::state::HookerCommand::Connect(settings.texthooker_ws_url.clone()));
        }
        let hooker_snapshot = state.hooker.read().await.clone();
        let _ = app.emit(crate::texthooker::EVT_STATUS, &hooker_snapshot);

        let _ = app.emit(
            EVT_VN_STARTED,
            json!({
                "contentId": vn_app.media_id,
                "title": vn_app.media_title,
                "type": vn_app.media_type,
                "image": vn_app.image,
            }),
        );
        // Opened from here, not from the main window's listener: that window
        // may not exist at all while the app lives in the tray.
        if settings.vn_open_texthooker {
            let app = app.clone();
            let content_id = vn_app.media_id.clone();
            tauri::async_runtime::spawn(async move {
                let _ = crate::commands::open_work_texthooker(app, Some(content_id), true).await;
            });
        }
        notify(
            app,
            settings,
            crate::i18n::session_started(&settings.language),
            &crate::i18n::detected(&settings.language, &vn_app.media_title),
        );
    }

    // Where the focused window cannot be known (Wayland), focus is assumed:
    // otherwise a game, which only counts while focused, would never count.
    let focused = !snapshot.capabilities.foreground || observed.foreground_pid == Some(pid);
    let afk = settings.afk_timeout_secs > 0 && observed.idle_seconds >= settings.afk_timeout_secs;
    let paused_by_user = state.session_paused.load(std::sync::atomic::Ordering::Acquire);
    let counting = (if vn_app.media_type == "game" { focused } else { !settings.vn_require_focus || focused }) && !afk && !paused_by_user;

    let content_id = vn_app.media_id.clone();
    let (lines, chars) = state.db.text_totals(&content_id);
    let baseline = state.db.get_text_state(&content_id);

    if let Some(session) = snapshot.vn.as_mut() {
        // Emulated games keep the emulator name in their title: no sections.
        if vn_app.media_type == "vn" {
            if let Some(window) = observed.windows.iter().find(|w| w.pid == pid) {
                session.observe_title(&window.title);
            }
        }
        session.is_adult_image = vn_app.is_adult_image;
        session.counting = counting;
        session.paused_by_user = paused_by_user;
        if counting {
            session.credit_elapsed(elapsed);
        }
        session.session_chars = (chars - baseline.baseline_chars).max(0);
        session.session_lines = (lines - baseline.baseline_lines).max(0);
    }

    // Keep the on-disk timer close to reality without hammering SQLite.
    *persist_countdown += 1;
    if *persist_countdown >= 15 {
        *persist_countdown = 0;
        if let Some(session) = snapshot.vn.as_ref() {
            let _ = state.db.save_text_state(&TextState {
                content_id: content_id.clone(),
                timer_seconds: session.elapsed_secs as i64,
                baseline_chars: baseline.baseline_chars,
                baseline_lines: baseline.baseline_lines,
                media_type: Some(session.media_type.clone()),
                media_title: Some(session.media_title.clone()),
            });
        }
    }
}

/// Where a new session of a work starts from. Whatever the stored state has
/// not logged yet — time and the lines past the baseline — carries over: a
/// session that ended normally left both at zero (`finish_vn`), so anything
/// still there was interrupted (the app closed, crashed or updated with the
/// game open) or read on the manual timer before the game was detected.
/// Resetting the baseline here used to drop those characters without a log.
fn resume_text_state(stored: &TextState, (lines, chars): (i64, i64)) -> TextState {
    TextState {
        content_id: stored.content_id.clone(),
        timer_seconds: stored.timer_seconds.max(0),
        // Lines deleted since leave the baseline above the total.
        baseline_chars: stored.baseline_chars.clamp(0, chars.max(0)),
        baseline_lines: stored.baseline_lines.clamp(0, lines.max(0)),
        media_type: stored.media_type.clone(),
        media_title: stored.media_title.clone(),
    }
}

/// Close the current VN session and turn it into a log.
async fn finish_vn(app: &AppHandle, snapshot: &mut TrackerSnapshot, settings: &Settings) {
    apply_vn_timer_edit(&app.state::<AppState>(), snapshot);
    let Some(session) = snapshot.vn.take() else {
        return;
    };
    let state = app.state::<AppState>();
    let minutes = session.elapsed_secs / 60;
    if state.hooker.read().await.content_id.as_deref() == Some(session.content_id.as_str()) {
        let _ = state.hooker_tx.send(crate::state::HookerCommand::Disconnect);
    }

    let loggable = minutes > 0 || (session.media_type != "game" && session.session_chars > 0);
    let needs_confirmation = settings.vn_confirm_before_log || session.media_type == "game";
    // The reader's counters drop to zero right after this; the event says
    // where the session went so the reader can tell the user.
    let _ = app.emit(
        EVT_VN_ENDED,
        json!({
            "contentId": session.content_id,
            "title": session.media_title,
            "minutes": minutes,
            "chars": session.session_chars,
            "outcome": if !loggable { "discarded" } else if needs_confirmation { "pending" } else { "logged" },
        }),
    );

    if !loggable {
        return;
    }

    let description = match session.last_section.as_deref() {
        Some(section) => format!("{} · {section}", session.media_title),
        None => session.media_title.clone(),
    };
    let mut payload = json!({
        "type": session.media_type,
        "mediaId": session.content_id,
        "description": description,
        "date": chrono::Utc::now().to_rfc3339(),
    });
    // Resolved to a `vnRoute` when the log is sent (`sync::deliver`).
    if let Some(hint) = session.route_hint.as_ref().filter(|_| session.media_type == "vn") {
        payload["_route"] = crate::vn_routes::hint_to_payload(hint);
    }
    if minutes > 0 {
        payload["time"] = json!(minutes);
    }
    if session.media_type != "game" && session.session_chars > 0 {
        payload["chars"] = json!(session.session_chars);
    }
    payload["_detected"] = json!({
        "source": if session.media_type == "game" { "game" } else { "vn" },
        "exe": session.exe,
        "lines": session.session_lines,
        "seconds": session.elapsed_secs,
        "image": session.image,
    });

    let lang = settings.language.as_str();
    let summary = format!(
        "{} — {}",
        session.media_title,
        crate::i18n::session_summary(lang, minutes, session.session_chars)
    );

    if needs_confirmation {
        sync::add_pending(app, &payload, if session.media_type == "game" { "game" } else { "vn" });
        notify(app, settings, crate::i18n::session_awaiting_confirmation(lang), &summary);
    } else {
        sync::enqueue_log(app, &payload);
        if session.media_type != "game" {
            queue_history(app, &session.content_id, &session, minutes);
        }
        notify(app, settings, crate::i18n::session_logged(lang), &summary);
        flush_later(app);
    }

    // The session baseline moves forward so the next run starts from zero.
    let (lines, chars) = state.db.text_totals(&session.content_id);
    let _ = state.db.save_text_state(&TextState {
        content_id: session.content_id.clone(),
        timer_seconds: 0,
        baseline_chars: chars,
        baseline_lines: lines,
        media_type: Some(session.media_type.clone()),
        media_title: Some(session.media_title.clone()),
    });
}

pub fn queue_history(app: &AppHandle, content_id: &str, session: &VnSession, minutes: u64) {
    let state = app.state::<AppState>();
    let speed = if session.elapsed_secs > 0 {
        (session.session_chars as f64 * 3600.0 / session.elapsed_secs as f64).round() as i64
    } else {
        0
    };
    let logged_at = crate::db::now_iso();
    let payload = json!({
        "contentId": content_id,
        "entry": {
            "isShared": false,
            "connectedUsersCount": 0,
            "linesLogged": session.session_lines,
            "charactersLogged": session.session_chars,
            "readingSpeed": speed,
            "sessionSeconds": session.elapsed_secs,
            "loggedAt": logged_at,
        },
        "minutes": minutes,
    });
    let _ = state
        .db
        .enqueue(&sync::new_id(), "texthooker_history", &payload.to_string());
    let _ = state.db.add_text_history(&crate::db::TextHistoryEntry {
        id: sync::new_id(), content_id: content_id.to_string(), logged_at,
        chars: session.session_chars, lines: session.session_lines,
        seconds: session.elapsed_secs as i64, speed, intelligence: None,
    });
}

// ── helpers ────────────────────────────────────────────────────────────

/// Ask the player where it is, off the tick. A named pipe or a local HTTP call
/// is fast but not instant, and a hung player must not freeze detection.
fn request_playback(app: &AppHandle, player: &str) {
    let player = player.to_string();
    let app = app.clone();

    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        // One probe in flight at a time.
        if state
            .playback_probing
            .swap(true, std::sync::atomic::Ordering::AcqRel)
        {
            return;
        }

        let settings = state.settings_snapshot().await;
        let result = crate::playback::probe(&player, &settings).await;
        *state.playback.write().await = result.map(|playback| PlaybackSnapshot {
            player: player.clone(),
            playback,
        });

        state
            .playback_probing
            .store(false, std::sync::atomic::Ordering::Release);
    });
}

/// Push the outbox without blocking the detection tick.
fn flush_later(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        sync::flush(&app).await;
    });
}

fn cache_key(title: &str, media_type: &str) -> String {
    format!("{media_type}:{}", title.to_lowercase())
}

/// Read the resolution cache. `None` means "still unknown"; `Some(None)` means
/// the search finished and found nothing.
pub async fn peek_media(
    app: &AppHandle,
    title: &str,
    media_type: &str,
) -> Option<Option<MediaMatch>> {
    let state = app.state::<AppState>();
    let cache = state.media_cache.read().await;
    let found = cache.get(&cache_key(title, media_type)).cloned();
    found
}

/// Resolve a detected title in the background: manual override first, then the
/// search API. The result lands in `media_cache` for the next tick to pick up.
pub fn request_media(app: &AppHandle, title: &str, media_type: &str) {
    let title = title.trim().to_string();
    if title.is_empty() {
        return;
    }
    let media_type = media_type.to_string();
    let app = app.clone();

    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let key = cache_key(&title, &media_type);
        if state.media_cache.read().await.contains_key(&key) {
            return;
        }

        // A manual mapping wins over search.
        if let Some(raw) = state.db.get_kv(&format!("title_map:{}", title.to_lowercase())) {
            if let Ok(m) = serde_json::from_str::<MediaMatch>(&raw) {
                state.media_cache.write().await.insert(key, Some(m));
                return;
            }
        }

        let client = state.client().await;
        let found = client
            .search_media(&title, crate::api::search_type_for(&media_type), 5)
            .await;

        match found {
            Ok(hits) => {
                let matched = hits.into_iter().next().map(MediaMatch::from);
                state.media_cache.write().await.insert(key, matched);
            }
            // Network failure: leave it unknown so the next session retries.
            Err(_) => {}
        }
    });
}

fn notify(app: &AppHandle, settings: &Settings, title: &str, body: &str) {
    if !settings.notifications {
        return;
    }
    crate::notifications::show(app, title, body);
}

#[cfg(test)]
mod observation_tests {
    use super::*;

    fn text_state(timer: i64, chars: i64, lines: i64) -> TextState {
        TextState {
            content_id: "v1".into(),
            timer_seconds: timer,
            baseline_chars: chars,
            baseline_lines: lines,
            ..Default::default()
        }
    }

    #[test]
    fn a_session_that_ended_normally_starts_the_next_one_from_zero() {
        let next = resume_text_state(&text_state(0, 10_751, 557), (557, 10_751));
        assert_eq!((next.timer_seconds, next.baseline_chars, next.baseline_lines), (0, 10_751, 557));
    }

    #[test]
    fn an_interrupted_session_keeps_its_unlogged_time_and_characters() {
        // The app closed mid-session: 20 min and 1,750 characters past the baseline.
        let next = resume_text_state(&text_state(1_200, 9_000, 400), (557, 10_751));
        assert_eq!((next.timer_seconds, next.baseline_chars, next.baseline_lines), (1_200, 9_000, 400));
    }

    #[test]
    fn a_baseline_above_the_stored_lines_is_clamped() {
        let next = resume_text_state(&text_state(-5, 5_000, 300), (100, 2_000));
        assert_eq!((next.timer_seconds, next.baseline_chars, next.baseline_lines), (0, 2_000, 100));
    }

    #[test]
    fn active_window_summary_excludes_companion_windows_and_preserves_focus() {
        let own_pid = std::process::id();
        let mut observed = Observed {
            windows: Vec::new(),
            foreground_process: Some("renamed-companion.exe".into()),
            foreground_title: Some("Settings".into()),
            idle_seconds: 0,
            foreground_pid: Some(own_pid),
            running: Arc::default(),
            media: Vec::new(),
        };
        assert_eq!(observed.active_window_summary(), (None, None));
        assert_eq!(observed.foreground_pid, Some(own_pid));

        observed.foreground_pid = Some(own_pid + 1);
        observed.foreground_process = Some("game.exe".into());
        observed.foreground_title = Some("Game".into());
        assert_eq!(observed.active_window_summary(), (Some("game.exe".into()), Some("Game".into())));

        observed.foreground_pid = None;
        observed.foreground_process = None;
        observed.foreground_title = None;
        assert_eq!(observed.active_window_summary(), (None, None));
    }

    #[test]
    fn the_state_is_emitted_only_when_something_visible_changed() {
        let idle = TrackerSnapshot { enabled: true, idle_seconds: 3, ..Default::default() };
        assert!(should_emit(None, &idle), "the first tick always goes out");
        assert!(!should_emit(Some(&idle), &idle.clone()));

        // Idle time alone is news only on the VN card.
        let later = TrackerSnapshot { idle_seconds: 4, ..idle.clone() };
        assert!(!should_emit(Some(&idle), &later));

        let vn: VnSession = serde_json::from_value(json!({
            "exe": "game.exe", "content_id": "v1", "media_title": "VN", "media_type": "vn",
            "elapsed_secs": 10, "counting": true, "started_at": "launch",
            "session_chars": 0, "session_lines": 0
        })).unwrap();
        let reading = TrackerSnapshot { vn: Some(vn.clone()), ..idle.clone() };
        assert!(should_emit(Some(&idle), &reading), "a session started");
        let reading_idle = TrackerSnapshot { idle_seconds: 30, ..reading.clone() };
        assert!(should_emit(Some(&reading), &reading_idle), "the VN card shows idle time");

        // A sub-second remainder is not serialized; a whole second is.
        let mut carry = reading.clone();
        carry.vn.as_mut().unwrap().elapsed_carry_ms = 500;
        assert!(!should_emit(Some(&reading), &carry));
        let mut second = reading.clone();
        second.vn.as_mut().unwrap().elapsed_secs = 11;
        assert!(should_emit(Some(&reading), &second));

        let counts = TrackerSnapshot { pending_count: 1, ..idle.clone() };
        assert!(should_emit(Some(&idle), &counts));
        assert!(should_emit(Some(&reading), &idle), "a session ended");
    }

    #[test]
    fn credited_time_is_the_real_gap_between_ticks_up_to_a_cap() {
        assert_eq!(credited_elapsed(Duration::from_millis(1030), 1000), Duration::from_millis(1030));
        assert_eq!(credited_elapsed(Duration::from_millis(760), 750), Duration::from_millis(760));
        // Suspend, or a tick stuck behind something slow.
        assert_eq!(credited_elapsed(Duration::from_secs(3600), 1000), Duration::from_secs(5));
        assert_eq!(credited_elapsed(Duration::from_secs(3600), 5000), Duration::from_secs(15));
    }

    #[test]
    fn sub_second_ticks_add_up_to_wall_clock_time() {
        let mut session: VnSession = serde_json::from_value(json!({
            "exe": "game.exe", "content_id": "v1", "media_title": "VN", "media_type": "vn",
            "elapsed_secs": 0, "counting": true, "started_at": "launch",
            "session_chars": 0, "session_lines": 0
        })).unwrap();
        // One minute at the slider's 500 ms and 750 ms steps, which the old
        // per-tick rounding credited as two minutes and 80 seconds.
        for _ in 0..120 { session.credit_elapsed(Duration::from_millis(500)); }
        assert_eq!(session.elapsed_secs, 60);
        for _ in 0..80 { session.credit_elapsed(Duration::from_millis(750)); }
        assert_eq!(session.elapsed_secs, 120);
        // 1250 ms used to round down to a single second.
        for _ in 0..48 { session.credit_elapsed(Duration::from_millis(1250)); }
        assert_eq!(session.elapsed_secs, 180);
        assert_eq!(session.elapsed_carry_ms, 0);
    }

    #[test]
    fn observation_includes_the_running_executable_path() {
        let expected = std::env::current_exe().unwrap();
        let mut processes = ProcessWatch::new();
        let observed = observe(&mut processes, Instant::now(), &[]);
        let process = observed.running.values().flatten()
            .find(|process| process.pid == std::process::id())
            .expect("The current process must be observed");
        assert_eq!(process.image_path.as_ref(), Some(&expected));
    }

    /// Not a test: the long-lived child process of the one below.
    #[test]
    #[ignore]
    fn child_process_that_stays_alive() {
        std::thread::sleep(Duration::from_secs(30));
    }

    #[test]
    fn a_process_started_between_full_scans_is_seen_on_the_next_tick() {
        let start = Instant::now();
        let mut processes = ProcessWatch::new();
        processes.refresh(start, &[]);

        // This same test binary, running only the ignored sleeper above.
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "watcher::observation_tests::child_process_that_stays_alive"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        let visible = |processes: &ProcessWatch| {
            processes.running.values().flatten().any(|process| process.pid == pid)
        };

        // Not due for a full scan, and nobody asked about the pid: unchanged.
        processes.refresh(start + Duration::from_secs(1), &[]);
        assert!(!visible(&processes));

        // Its window appeared: the pid is refreshed on its own.
        processes.refresh(start + Duration::from_secs(2), &[pid]);
        assert!(visible(&processes), "a new pid is picked up without a full scan");

        child.kill().unwrap();
        child.wait().unwrap();
        processes.refresh(start + Duration::from_secs(3), &[pid]);
        assert!(!visible(&processes), "an exited session process is dropped on the same tick");
    }
}
