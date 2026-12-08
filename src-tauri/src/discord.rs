//! Optional Discord Rich Presence.
//!
//! Off by default and opt-in: nothing here runs, and no IPC socket is touched,
//! until the user turns it on. What gets published is decided by [`decide`],
//! which is a pure function precisely so the settings screen can show the user
//! the exact same thing Discord will show everyone else.
//!
//! Privacy rules, in the order they apply:
//! 1. Blacklisted media or process → nothing at all.
//! 2. Adult VN covers, adult non-VN media, unresolved media, or generic mode use generic
//!    presence: no title, no cover.
//! 3. Otherwise the full thing.
//!
//! Sessions are taken in this order: a detected VN or game, the manga reader
//! (where an unlinked series counts as unresolved), then a video.
//!
//! The connection lives on its own OS thread because the crate's IPC is
//! blocking. Discord may not be running, may be started later, or may quit
//! mid-session; the thread reconnects with backoff and an IPC failure can never
//! reach the detection loop.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::config::Settings;
use crate::db::BlacklistEntry;
use crate::state::{AppState, TrackerSnapshot};

pub const EVT_STATUS: &str = "discord://status";

pub fn request_vn_image_rating(app: &AppHandle, content_id: String, force: bool) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let settings = state.settings_snapshot().await;
        if !settings.discord_rpc {
            return;
        }
        if !force && state.db.list_vn_apps().unwrap_or_default().iter()
            .any(|entry| entry.media_id == content_id && entry.is_adult_image.is_some()) {
            return;
        }
        let key = format!("discord-image:{}:{content_id}", settings.api_root());
        if !state.text_cache_tasks.write().await.insert(key.clone()) {
            return;
        }
        let client = crate::api::ApiClient::new(settings.api_root(), settings.api_key.clone());
        if let Ok(media) = client.media_detail("vn", &content_id).await {
            let current = state.settings_snapshot().await;
            if current.api_root() == settings.api_root() {
                if let Some(rating) = media.get("isAdultImage").and_then(serde_json::Value::as_bool) {
                    let _ = state.db.set_vn_image_rating(&content_id, rating);
                    let snapshot = {
                        let mut tracker = state.tracker.write().await;
                        if let Some(session) = tracker.vn.as_mut().filter(|session| session.content_id == content_id) {
                            session.is_adult_image = Some(rating);
                        }
                        tracker.clone()
                    };
                    let _ = app.emit(crate::watcher::EVT_TRACKER, &snapshot);
                    update(&app, &snapshot, &current).await;
                }
            }
        }
        state.text_cache_tasks.write().await.remove(&key);
    });
}

/// Discord rate-limits presence updates to roughly one per 15 s. Updates that
/// arrive inside the window replace the pending one instead of queueing, so
/// what finally goes out is the newest state, never a backlog of stale ones.
const MIN_INTERVAL: Duration = Duration::from_secs(15);
const BACKOFF_START: Duration = Duration::from_secs(2);
const BACKOFF_MAX: Duration = Duration::from_secs(60);
/// How often the thread wakes to flush a throttled update or retry a connection.
const TICK: Duration = Duration::from_millis(500);

/// Exactly what the outside world would see.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export, rename = "DiscordPresence"))]
pub struct Presence {
    pub details: String,
    pub state: String,
    /// Cover URL or an asset key uploaded to the Discord application.
    #[serde(rename = "largeImage")]
    pub large_image: String,
    #[serde(rename = "largeText")]
    pub large_text: String,
    /// Session start, in epoch seconds. Discord counts the time itself — the
    /// app never pushes a ticking counter.
    #[serde(rename = "startEpoch")]
    pub start_epoch: i64,
    /// When the episode would end at the current position, in epoch seconds.
    /// Set only when the player reports a real position and duration; with
    /// `start_epoch` backdated by the position, Discord draws a time bar.
    #[serde(rename = "endEpoch")]
    #[cfg_attr(test, ts(type = "number | null"))]
    pub end_epoch: Option<i64>,
    /// Published as a "Watching" activity, the only kind with a time bar.
    pub watching: bool,
    pub button: Option<PresenceButton>,
    /// True when every identifying detail was stripped.
    pub generic: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export, rename = "DiscordPresenceButton"))]
pub struct PresenceButton {
    pub label: String,
    pub url: String,
}

/// What should be published right now, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "lowercase")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export, rename = "DiscordDecision"))]
pub enum Decision {
    /// The feature is switched off.
    Off,
    /// Nothing is being watched or read, or it is paused.
    Idle,
    /// Blacklisted by the user: not even a generic presence.
    Blocked { label: String },
    Show { presence: Presence, reason: Reason },
}

/// Why the presence looks the way it does. Shown in the settings preview so the
/// stripping is visible rather than mysterious.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export, rename = "DiscordReason"))]
pub enum Reason {
    Full,
    /// The work is flagged `isAdult` on NihongoTracker.
    Adult,
    AdultImage,
    /// The media could not be resolved, so the title is just a file name.
    Unresolved,
    /// The user asked for activity only, with no titles anywhere.
    Generic,
}

// ── deciding what to publish ───────────────────────────────────────────

fn epoch_of(iso: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(iso)
        .map(|dt| dt.timestamp())
        .unwrap_or_else(|_| chrono::Utc::now().timestamp())
}

/// The privacy entry of a work: `Err` when it blocks the presence, `Ok(true)`
/// when it asks for the generic presence.
fn listed(entry: Option<&BlacklistEntry>) -> Result<bool, &BlacklistEntry> {
    match entry {
        Some(entry) if entry.mode == "generic" => Ok(true),
        Some(entry) => Err(entry),
        None => Ok(false),
    }
}

/// Applies the presence builder of the settings. A generic presence stays fixed.
fn templated(mut presence: Presence, settings: &Settings, extra: crate::presence_template::Vars) -> Presence {
    let template = &settings.discord_template;
    if presence.generic || !template.enabled {
        return presence;
    }
    let mut vars: crate::presence_template::Vars = vec![
        ("activity", presence.details.clone()),
        ("title", presence.large_text.clone()),
        ("progress", presence.state.clone()),
    ];
    for name in crate::presence_template::VARIABLES {
        if !vars.iter().any(|(key, _)| *key == name) {
            let value = extra.iter().find(|(key, _)| *key == name).map(|(_, v)| v.clone());
            vars.push((name, value.unwrap_or_default()));
        }
    }
    let fallback = crate::presence_template::FilledLines {
        details: presence.details.clone(),
        state: presence.state.clone(),
        large_text: presence.large_text.clone(),
    };
    let lines = crate::presence_template::fill_lines(template, &vars, &fallback);
    presence.details = lines.details;
    presence.state = lines.state;
    presence.large_text = lines.large_text;
    presence
}

fn blacklisted<'a>(list: &'a [BlacklistEntry], key: &str) -> Option<&'a BlacklistEntry> {
    let needle = key.trim().to_lowercase();
    if needle.is_empty() {
        return None;
    }
    list.iter().find(|entry| entry.key == needle)
}

/// What may be said about a manga session: the blacklist entry that silences
/// it, or why its title shows or not. The same rules for Discord and for the
/// friends who see what one is immersed in (`sync::immersion_presence`).
pub fn manga_privacy<'a>(
    manga: &crate::manga::session::MangaSession,
    settings: &Settings,
    blacklist: &'a [BlacklistEntry],
) -> Result<Reason, &'a BlacklistEntry> {
    let series_key = format!("manga:{}", manga.series_id);
    let private = listed(
        manga
            .media_id
            .as_deref()
            .and_then(|id| blacklisted(blacklist, id))
            .or_else(|| blacklisted(blacklist, &series_key)),
    )?;
    Ok(if manga.is_adult {
        Reason::Adult
    } else if manga.media_id.is_none() {
        Reason::Unresolved
    } else if settings.discord_generic_mode || private {
        Reason::Generic
    } else {
        Reason::Full
    })
}

/// Same as [`manga_privacy`], for a detected novel or game: the blacklist
/// entry (by work or by executable) that silences it, or why its title shows.
pub fn vn_privacy<'a>(
    vn: &crate::state::VnSession,
    settings: &Settings,
    blacklist: &'a [BlacklistEntry],
) -> Result<Reason, &'a BlacklistEntry> {
    let private =
        listed(blacklisted(blacklist, &vn.content_id).or_else(|| blacklisted(blacklist, &vn.exe)))?;
    Ok(if vn.media_type == "vn" && vn.is_adult_image == Some(true) {
        Reason::AdultImage
    } else if (vn.media_type != "vn" || vn.is_adult_image.is_none()) && vn.is_adult {
        Reason::Adult
    } else if settings.discord_generic_mode || private {
        Reason::Generic
    } else {
        Reason::Full
    })
}

/// Same as [`manga_privacy`], for an episode in a player: the blacklist entry
/// (by show or by player) that silences it, or why its title shows.
pub fn anime_privacy<'a>(
    anime: &crate::state::AnimeSession,
    settings: &Settings,
    blacklist: &'a [BlacklistEntry],
) -> Result<Reason, &'a BlacklistEntry> {
    let media = anime.media.as_ref();
    let content_id = media.map(|m| m.content_id.as_str()).unwrap_or_default();
    let private =
        listed(blacklisted(blacklist, content_id).or_else(|| blacklisted(blacklist, &anime.player)))?;
    // An unresolved episode only has the release file name to go on, which
    // is exactly the kind of string nobody wants broadcast.
    Ok(match media {
        Some(m) if m.is_adult => Reason::Adult,
        None => Reason::Unresolved,
        Some(_) if settings.discord_generic_mode || private => Reason::Generic,
        Some(_) => Reason::Full,
    })
}

/// The whole policy, as a pure function: same inputs, same answer, whether it
/// is the watcher publishing or the settings screen previewing.
///
/// `now` (epoch seconds) is only used to place the video time bar, and is a
/// parameter so the function stays pure.
pub fn decide(
    snapshot: &TrackerSnapshot,
    settings: &Settings,
    blacklist: &[BlacklistEntry],
    now: i64,
) -> Decision {
    if !settings.discord_rpc {
        return Decision::Off;
    }
    let lang = settings.language.as_str();

    let button = match (settings.discord_profile_button, settings.username.as_deref()) {
        (true, Some(username)) if !username.trim().is_empty() => Some(PresenceButton {
            label: crate::i18n::discord_profile(lang).to_string(),
            url: format!(
                "{}/user/{}",
                settings.api_base_url.trim_end_matches('/'),
                username.trim()
            ),
        }),
        _ => None,
    };

    // A reading session wins over a video: if both are somehow live, the one
    // the user is actually interacting with is the novel in the foreground.
    if let Some(vn) = snapshot.vn.as_ref() {
        let counting = vn.counting;
        let show_session = counting || settings.discord_show_idle;
        if show_session {
            let reason = match vn_privacy(vn, settings, blacklist) {
                Ok(reason) => reason,
                Err(entry) => {
                    return Decision::Blocked {
                        label: entry.label.clone(),
                    }
                }
            };
            let hide = reason != Reason::Full;
            return Decision::Show {
                presence: templated(Presence {
                    details: if hide {
                        crate::i18n::discord_generic(lang).to_string()
                    } else if counting {
                        crate::i18n::discord_reading(lang, &vn.media_title)
                    } else {
                        crate::i18n::discord_idling(lang, &vn.media_title)
                    },
                    // A section can name a heroine, so only a full presence shows it.
                    state: match vn.section.as_deref() {
                        Some(section) if !hide => {
                            let line = format!("{section} · {}", crate::i18n::discord_chars(lang, vn.session_chars));
                            line.chars().take(128).collect()
                        }
                        _ => crate::i18n::discord_chars(lang, vn.session_chars),
                    },
                    large_image: match (hide, vn.image.as_deref()) {
                        (false, Some(image)) if !image.is_empty() => image.to_string(),
                        _ => settings.discord_large_image.clone(),
                    },
                    large_text: if hide {
                        crate::i18n::discord_generic(lang).to_string()
                    } else {
                        vn.media_title.clone()
                    },
                    start_epoch: epoch_of(&vn.started_at),
                    end_epoch: None,
                    watching: false,
                    button,
                    generic: hide,
                }, settings, vec![
                    ("section", vn.section.clone().unwrap_or_default()),
                    ("chars", crate::i18n::discord_chars(lang, vn.session_chars)),
                    ("lines", vn.session_lines.to_string()),
                ]),
                reason,
            };
        }
        // Out of focus and "idling" turned off: fall through. The presence
        // goes empty, exactly as if nothing was being read.
    }

    // The manga reader, under the same rules. A series not linked to
    // NihongoTracker only has its folder's name, which is as unresolved as a
    // release file name: generic. `is_adult` comes with the session (linked
    // from the media, or set for an adult source), never looked up here.
    if let Some(manga) = snapshot.manga.as_ref() {
        if manga.counting || settings.discord_show_idle {
            let reason = match manga_privacy(manga, settings, blacklist) {
                Err(entry) => return Decision::Blocked { label: entry.label.clone() },
                Ok(reason) => reason,
            };
            let hide = reason != Reason::Full;
            let title = manga.title().to_string();
            return Decision::Show {
                presence: templated(Presence {
                    details: if hide {
                        crate::i18n::discord_generic(lang).to_string()
                    } else if manga.counting {
                        crate::i18n::discord_reading(lang, &title)
                    } else {
                        crate::i18n::discord_idling(lang, &title)
                    },
                    // Counts only: they identify nothing, like a VN's characters.
                    state: crate::i18n::discord_manga_state(lang, manga.pages_read, manga.chars_read),
                    large_image: settings.discord_large_image.clone(),
                    large_text: if hide { crate::i18n::discord_generic(lang).to_string() } else { title },
                    start_epoch: epoch_of(&manga.started_at),
                    end_epoch: None,
                    watching: false,
                    button,
                    generic: hide,
                }, settings, vec![
                    ("chars", crate::i18n::discord_chars(lang, manga.chars_read)),
                    ("pages", manga.pages_read.to_string()),
                ]),
                reason,
            };
        }
    }

    if let Some(anime) = snapshot.anime.as_ref().filter(|anime| !anime.paused) {
        let media = anime.media.as_ref();
        let reason = match anime_privacy(anime, settings, blacklist) {
            Ok(reason) => reason,
            Err(entry) => {
                return Decision::Blocked {
                    label: entry.label.clone(),
                }
            }
        };
        let hide = reason != Reason::Full;
        let title = media.map(|m| m.title.clone()).unwrap_or_default();
        // The real position, when the player gives one: the time bar is the
        // episode, not the session. A position is not identifying, so it stays
        // in the generic presence like the episode number does.
        let (start_epoch, end_epoch) = match (anime.position_secs, anime.duration_secs) {
            (Some(position), Some(duration)) if duration > 0.0 && position >= 0.0 => {
                let start = now - position.min(duration).round() as i64;
                (start, Some(start + duration.round() as i64))
            }
            _ => (epoch_of(&anime.started_at), None),
        };
        return Decision::Show {
            presence: templated(Presence {
                details: if hide {
                    crate::i18n::discord_generic(lang).to_string()
                } else {
                    crate::i18n::discord_watching(lang, &title)
                },
                state: crate::i18n::discord_episode_state(lang, anime.parsed.episode),
                large_image: match (hide, media.and_then(|m| m.image.as_deref())) {
                    (false, Some(image)) if !image.is_empty() => image.to_string(),
                    _ => settings.discord_large_image.clone(),
                },
                large_text: if hide {
                    crate::i18n::discord_generic(lang).to_string()
                } else {
                    title
                },
                start_epoch,
                end_epoch,
                watching: true,
                button,
                generic: hide,
            }, settings, vec![
                ("episode", anime.parsed.episode.map(|e| e.to_string()).unwrap_or_default()),
            ]),
            reason,
        };
    }

    Decision::Idle
}

// ── the connection thread ──────────────────────────────────────────────

pub enum Command {
    /// Publish this presence, subject to the rate limit.
    Set(Box<Presence>),
    /// Wipe the presence. Never throttled: a stale presence is a privacy leak.
    Clear,
    /// The application id changed (or the feature was toggled).
    Reconnect(String),
    Shutdown,
}

pub struct Discord {
    tx: Sender<Command>,
    pub connected: Arc<AtomicBool>,
}

impl Discord {
    pub fn send(&self, command: Command) {
        // A dead thread must never take the caller down with it.
        let _ = self.tx.send(command);
    }
}

pub fn spawn(app: AppHandle, app_id: String) -> Discord {
    let (tx, rx) = std::sync::mpsc::channel::<Command>();
    let connected = Arc::new(AtomicBool::new(false));
    let flag = connected.clone();

    // A plain OS thread: the IPC in `discord-rich-presence` is blocking, and it
    // has no business sitting on a tokio worker.
    std::thread::Builder::new()
        .name("discord-rpc".into())
        .spawn(move || run(app, rx, flag, app_id))
        .expect("spawn discord thread");

    Discord { tx, connected }
}

struct Connection {
    client: Option<discord_rich_presence::DiscordIpcClient>,
    app_id: String,
    /// Never before this instant; moves out on every failed attempt.
    next_attempt: Instant,
    backoff: Duration,
}

impl Connection {
    fn new(app_id: String) -> Self {
        Self {
            client: None,
            app_id,
            next_attempt: Instant::now(),
            backoff: BACKOFF_START,
        }
    }

    fn drop_client(&mut self) {
        use discord_rich_presence::DiscordIpc;
        if let Some(client) = self.client.as_mut() {
            let _ = client.close();
        }
        self.client = None;
        self.next_attempt = Instant::now() + self.backoff;
        self.backoff = (self.backoff * 2).min(BACKOFF_MAX);
    }

    /// `true` once there is a live client. Never blocks for long: a missing
    /// Discord fails immediately and is retried later.
    fn ensure(&mut self) -> bool {
        use discord_rich_presence::DiscordIpc;
        if self.client.is_some() {
            return true;
        }
        if self.app_id.trim().is_empty() || Instant::now() < self.next_attempt {
            return false;
        }
        let mut client = discord_rich_presence::DiscordIpcClient::new(self.app_id.trim());
        match client.connect() {
            Ok(()) => {
                self.client = Some(client);
                self.backoff = BACKOFF_START;
                true
            }
            Err(_) => {
                // Discord simply isn't running yet. Not an error worth shouting
                // about; try again a little later.
                self.next_attempt = Instant::now() + self.backoff;
                self.backoff = (self.backoff * 2).min(BACKOFF_MAX);
                false
            }
        }
    }
}

fn run(app: AppHandle, rx: Receiver<Command>, connected: Arc<AtomicBool>, app_id: String) {
    let mut conn = Connection::new(app_id);
    // `Some(None)` means "a clear is pending", `Some(Some(p))` a presence.
    let mut pending: Option<Option<Presence>> = None;
    let mut published: Option<Presence> = None;
    let mut last_send = Instant::now() - MIN_INTERVAL;

    loop {
        match rx.recv_timeout(TICK) {
            Ok(Command::Set(presence)) => {
                // Replaces whatever was waiting: intermediate states are
                // dropped, not queued.
                pending = Some(Some(*presence));
            }
            Ok(Command::Clear) => pending = Some(None),
            Ok(Command::Reconnect(id)) => {
                if let Some(client) = conn.client.as_mut() {
                    use discord_rich_presence::DiscordIpc;
                    let _ = client.clear_activity();
                }
                conn.client = None;
                conn.app_id = id;
                conn.backoff = BACKOFF_START;
                conn.next_attempt = Instant::now();
                published = None;
            }
            Ok(Command::Shutdown) => {
                use discord_rich_presence::DiscordIpc;
                if let Some(client) = conn.client.as_mut() {
                    let _ = client.clear_activity();
                    let _ = client.close();
                }
                return;
            }
            Err(RecvTimeoutError::Timeout) => {}
            // The app is going away and took the sender with it.
            Err(RecvTimeoutError::Disconnected) => {
                use discord_rich_presence::DiscordIpc;
                if let Some(client) = conn.client.as_mut() {
                    let _ = client.clear_activity();
                    let _ = client.close();
                }
                return;
            }
        }

        let Some(target) = pending.clone() else {
            report(&app, &connected, conn.client.is_some());
            continue;
        };

        // Nothing changed since the last successful publish.
        if same_presence(target.as_ref(), published.as_ref()) {
            pending = None;
            report(&app, &connected, conn.client.is_some());
            continue;
        }

        // Clearing is a privacy action, so it skips the rate limit; publishing
        // waits for the window.
        let clearing = target.is_none();
        if !clearing && last_send.elapsed() < MIN_INTERVAL {
            report(&app, &connected, conn.client.is_some());
            continue;
        }

        if !conn.ensure() {
            report(&app, &connected, false);
            continue;
        }

        let outcome = {
            use discord_rich_presence::DiscordIpc;
            let client = conn.client.as_mut().expect("ensured above");
            match &target {
                None => client.clear_activity(),
                Some(presence) => client.set_activity(to_activity(presence)),
            }
        };

        match outcome {
            Ok(()) => {
                published = target;
                pending = None;
                last_send = Instant::now();
                report(&app, &connected, true);
            }
            Err(_) => {
                // Discord went away mid-session: keep `pending` so the state is
                // republished once it comes back.
                conn.drop_client();
                published = None;
                report(&app, &connected, false);
            }
        }
    }
}

/// How far a backdated video start may wander before it is worth an update.
/// The position and the clock are sampled at slightly different moments, so
/// the derived start jitters by a second either way during normal playback; a
/// seek moves it by much more.
const TIMESTAMP_SLACK: i64 = 3;

/// Equal, except that a time bar that moved by a mere tick of jitter does not
/// count as a change: otherwise every tick would spend the rate limit.
fn same_presence(a: Option<&Presence>, b: Option<&Presence>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            let close = |x: i64, y: i64| (x - y).abs() <= TIMESTAMP_SLACK;
            let timestamps = match (a.end_epoch, b.end_epoch) {
                (Some(x), Some(y)) => close(a.start_epoch, b.start_epoch) && close(x, y),
                (None, None) => a.start_epoch == b.start_epoch,
                _ => false,
            };
            let rest = |p: &Presence| Presence {
                start_epoch: 0,
                end_epoch: None,
                ..p.clone()
            };
            timestamps && rest(a) == rest(b)
        }
        _ => false,
    }
}

fn report(app: &AppHandle, connected: &Arc<AtomicBool>, now: bool) {
    if connected.swap(now, Ordering::AcqRel) != now {
        let _ = app.emit(EVT_STATUS, serde_json::json!({ "connected": now }));
    }
}

fn to_activity(presence: &Presence) -> discord_rich_presence::activity::Activity<'_> {
    use discord_rich_presence::activity::{Activity, ActivityType, Assets, Button, Timestamps};

    let mut timestamps = Timestamps::new().start(presence.start_epoch);
    if let Some(end) = presence.end_epoch {
        timestamps = timestamps.end(end);
    }
    let mut activity = Activity::new()
        .details(presence.details.as_str())
        .state(presence.state.as_str())
        .timestamps(timestamps);
    if presence.watching {
        activity = activity.activity_type(ActivityType::Watching);
    }

    let mut assets = Assets::new();
    if !presence.large_image.is_empty() {
        assets = assets.large_image(presence.large_image.as_str());
    }
    if !presence.large_text.is_empty() {
        assets = assets.large_text(presence.large_text.as_str());
    }
    activity = activity.assets(assets);

    if let Some(button) = presence.button.as_ref() {
        activity = activity.buttons(vec![Button::new(
            button.label.as_str(),
            button.url.as_str(),
        )]);
    }
    activity
}

// ── what the watcher calls ─────────────────────────────────────────────

/// Publish (or withdraw) the presence for the current tick. Cheap: it only
/// hands a message to the thread, which owns the rate limit and the socket.
pub async fn update(app: &AppHandle, snapshot: &TrackerSnapshot, settings: &Settings) {
    let state = app.state::<AppState>();
    let Some(discord) = state.discord.read().await.as_ref().map(|d| d.tx.clone()) else {
        return;
    };
    let blacklist = if settings.discord_rpc {
        state.db.discord_blacklist().unwrap_or_default()
    } else {
        Vec::new()
    };
    let now = chrono::Utc::now().timestamp();
    let command = match decide(snapshot, settings, &blacklist, now) {
        Decision::Show { presence, .. } => Command::Set(Box::new(presence)),
        _ => Command::Clear,
    };
    let _ = discord.send(command);
}

/// Start, restart or stop the connection thread after a settings change.
pub async fn apply_settings(app: &AppHandle, settings: &Settings) {
    let state = app.state::<AppState>();
    let mut slot = state.discord.write().await;

    if !settings.discord_rpc {
        if let Some(discord) = slot.take() {
            // Leaving last night's reading on someone's profile is exactly the
            // failure this feature must not have.
            discord.send(Command::Clear);
            discord.send(Command::Shutdown);
        }
        let _ = app.emit(EVT_STATUS, serde_json::json!({ "connected": false }));
        return;
    }

    match slot.as_ref() {
        Some(discord) => discord.send(Command::Reconnect(settings.discord_app_id.clone())),
        None => *slot = Some(spawn(app.clone(), settings.discord_app_id.clone())),
    }
    drop(slot);
    let session = state.tracker.read().await.vn.clone();
    if let Some(session) = session.filter(|session| session.media_type == "vn") {
        request_vn_image_rating(app, session.content_id, false);
    }
}

/// Wipe the presence on the way out. Called from the exit handler, where there
/// is no async runtime left to await on.
pub fn shutdown(app: &AppHandle) {
    let state = app.state::<AppState>();
    let Ok(slot) = state.discord.try_read() else {
        return;
    };
    if let Some(discord) = slot.as_ref() {
        discord.send(Command::Clear);
        discord.send(Command::Shutdown);
        // The write is one small blocking call on the other thread; give it a
        // moment to land before the process disappears.
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::parser::ParsedAnime;
    use crate::playback::PlaybackSource;
    use crate::state::{AnimeSession, MediaMatch, VnSession};

    const NOW: i64 = 1_786_565_000;

    fn settings() -> Settings {
        Settings {
            discord_rpc: true,
            discord_app_id: "123".into(),
            username: Some("hitogi".into()),
            api_base_url: "https://nihongotracker.app".into(),
            ..Default::default()
        }
    }

    pub(crate) fn vn(is_adult: bool) -> VnSession {
        VnSession {
            exe: "aokana.exe".into(),
            pid: 1,
            content_id: "v18".into(),
            media_title: "蒼の彼方のフォーリズム".into(),
            media_type: "vn".into(),
            image: Some("https://img/cover.jpg".into()),
            is_adult,
            is_adult_image: None,
            elapsed_secs: 600,
            elapsed_carry_ms: 0,
            counting: true,
            paused_by_user: false,
            started_at: "2026-08-12T20:00:00Z".into(),
            session_chars: 12_400,
            session_lines: 300,
            section: None,
            last_section: None,
            route_hint: None,
            title_seen: String::new(),
        }
    }

    #[test]
    fn a_template_changes_only_a_full_presence() {
        let mut settings = settings();
        settings.discord_template = crate::presence_template::PresenceTemplate {
            enabled: true,
            details: "{title} · {section}".into(),
            state: "{lines} lines".into(),
            large_text: "{title}".into(),
        };
        let mut session = vn(false);
        session.section = Some("Asuka Route".into());
        let snap = TrackerSnapshot { vn: Some(session.clone()), ..Default::default() };
        let Decision::Show { presence, .. } = decide(&snap, &settings, &[], NOW) else { panic!("shown") };
        assert_eq!(presence.details, format!("{} · Asuka Route", session.media_title));
        assert_eq!(presence.state, "300 lines");

        session.is_adult = true;
        let snap = TrackerSnapshot { vn: Some(session.clone()), ..Default::default() };
        let Decision::Show { presence, .. } = decide(&snap, &settings, &[], NOW) else { panic!("shown") };
        assert!(presence.generic);
        assert!(![&presence.details, &presence.state, &presence.large_text].iter().any(|t| t.contains(&vn(false).media_title)));
    }

    #[test]
    fn a_private_work_shows_the_generic_presence() {
        let session = vn(false);
        let mut private = entry(&session.content_id, "media");
        private.mode = "generic".into();
        let snap = TrackerSnapshot { vn: Some(session), ..Default::default() };
        let Decision::Show { presence, reason } = decide(&snap, &settings(), &[private], NOW) else {
            panic!("a private work still shows a generic presence")
        };
        assert_eq!(reason, Reason::Generic);
        assert!(![&presence.details, &presence.state, &presence.large_text].iter().any(|t| t.contains(&vn(false).media_title)));
    }

    #[test]
    fn the_section_shows_only_in_a_full_presence() {
        let mut session = vn(false);
        session.section = Some("Asuka Route".into());
        let snap = TrackerSnapshot { vn: Some(session.clone()), ..Default::default() };
        let Decision::Show { presence, .. } = decide(&snap, &settings(), &[], NOW) else { panic!("shown") };
        assert!(presence.state.starts_with("Asuka Route · "), "{}", presence.state);

        session.is_adult = true;
        let snap = TrackerSnapshot { vn: Some(session), ..Default::default() };
        let Decision::Show { presence, .. } = decide(&snap, &settings(), &[], NOW) else { panic!("shown") };
        assert!(!presence.state.contains("Asuka"), "a generic presence never names the route");
    }

    fn anime(media: Option<MediaMatch>) -> AnimeSession {
        AnimeSession {
            key: "k".into(),
            player: "mpv".into(),
            file_name: "[Group] Show - 03 [1080p].mkv".into(),
            parsed: ParsedAnime {
                title: "Show".into(),
                episode: Some(3),
                episode_end: None,
                season: None,
                group: None,
                file_name: "[Group] Show - 03 [1080p].mkv".into(),
            },
            media,
            resolved: true,
            unmatched: false,
            elapsed_secs: 300,
            elapsed_carry_ms: 0,
            threshold_secs: 900,
            threshold_percent: 70,
            position_secs: None,
            duration_secs: None,
            paused: false,
            source: PlaybackSource::Elapsed,
            progress: 0.3,
            logged: false,
            pending: false,
            started_at: "2026-08-12T20:00:00Z".into(),
        }
    }

    fn media(is_adult: bool) -> MediaMatch {
        MediaMatch {
            content_id: "21".into(),
            title: "One Piece".into(),
            media_type: "anime".into(),
            image: Some("https://img/op.jpg".into()),
            episode_duration: Some(24),
            is_adult,
            manual: false,
        }
    }

    fn snapshot_vn(session: VnSession) -> TrackerSnapshot {
        TrackerSnapshot {
            vn: Some(session),
            ..Default::default()
        }
    }

    #[test]
    fn adult_vn_with_non_adult_cover_shows_title_and_image() {
        let mut session = vn(true);
        session.is_adult_image = Some(false);
        let Decision::Show { presence, reason } = decide(&snapshot_vn(session), &settings(), &[], NOW) else {
            panic!("expected a presence");
        };
        assert_eq!(reason, Reason::Full);
        assert!(!presence.generic);
        assert!(presence.details.contains("蒼"));
        assert_eq!(presence.large_image, "https://img/cover.jpg");
    }

    #[test]
    fn adult_vn_cover_hides_title_and_image() {
        let mut session = vn(false);
        session.is_adult_image = Some(true);
        let Decision::Show { presence, reason } = decide(&snapshot_vn(session), &settings(), &[], NOW) else {
            panic!("expected a presence");
        };
        assert_eq!(reason, Reason::AdultImage);
        assert!(presence.generic);
        assert!(!presence.details.contains("蒼"));
        assert_ne!(presence.large_image, "https://img/cover.jpg");
    }

    pub(crate) fn manga(media_id: Option<&str>, is_adult: bool) -> crate::manga::session::MangaSession {
        serde_json::from_value(serde_json::json!({
            "volume_id": "vol-1", "series_id": "ser-1",
            "series_title": "[Scans] Yotsuba (raw)", "volume_title": "第1巻",
            "media_id": media_id, "media_title": media_id.map(|_| "Yotsuba&!"),
            "is_adult": is_adult, "has_text": true, "page": 4, "page_count": 200,
            "pages_read": 12, "chars_read": 3400, "elapsed_secs": 600, "counting": true,
            "pause": null, "inactive_secs": 0, "started_at": "2026-08-12T20:00:00Z"
        }))
        .unwrap()
    }

    fn snapshot_manga(session: crate::manga::session::MangaSession) -> TrackerSnapshot {
        TrackerSnapshot { manga: Some(session), ..Default::default() }
    }

    fn says_nothing_about_the_work(presence: &Presence) {
        for text in [&presence.details, &presence.state, &presence.large_text, &presence.large_image] {
            assert!(!text.contains("Yotsuba") && !text.contains("第1巻"), "{text}");
        }
    }

    #[test]
    fn a_linked_manga_shows_reading_its_title_and_the_counts() {
        let Decision::Show { presence, reason } = decide(&snapshot_manga(manga(Some("30104"), false)), &settings(), &[], NOW) else {
            panic!("expected a presence");
        };
        assert_eq!(reason, Reason::Full);
        assert_eq!(presence.details, "Reading Yotsuba&!");
        assert_eq!(presence.state, "12 pages · 3.4k characters");
        assert_eq!(presence.large_image, settings().discord_large_image, "a local cover is never uploaded");
        assert!(!presence.watching);
    }

    #[test]
    fn an_adult_or_unlinked_manga_is_generic() {
        let Decision::Show { presence, reason } = decide(&snapshot_manga(manga(Some("30104"), true)), &settings(), &[], NOW) else {
            panic!("expected a presence");
        };
        assert_eq!(reason, Reason::Adult);
        assert!(presence.generic);
        says_nothing_about_the_work(&presence);

        let Decision::Show { presence, reason } = decide(&snapshot_manga(manga(None, false)), &settings(), &[], NOW) else {
            panic!("expected a presence");
        };
        assert_eq!(reason, Reason::Unresolved, "a folder name is not a resolved title");
        says_nothing_about_the_work(&presence);

        let generic = Settings { discord_generic_mode: true, ..settings() };
        let Decision::Show { reason, presence } = decide(&snapshot_manga(manga(Some("30104"), false)), &generic, &[], NOW) else {
            panic!("expected a presence");
        };
        assert_eq!(reason, Reason::Generic);
        says_nothing_about_the_work(&presence);
    }

    #[test]
    fn a_blacklisted_manga_publishes_nothing_even_when_adult() {
        let list = [entry("30104", "media")];
        for adult in [false, true] {
            assert!(matches!(decide(&snapshot_manga(manga(Some("30104"), adult)), &settings(), &list, NOW), Decision::Blocked { .. }));
        }
        let by_series = [entry("manga:ser-1", "media")];
        assert!(matches!(decide(&snapshot_manga(manga(None, false)), &settings(), &by_series, NOW), Decision::Blocked { .. }));
    }

    #[test]
    fn a_paused_manga_idles_or_clears() {
        let mut paused = manga(Some("30104"), false);
        paused.counting = false;
        let Decision::Show { presence, .. } = decide(&snapshot_manga(paused.clone()), &settings(), &[], NOW) else {
            panic!("idling is on by default");
        };
        assert_eq!(presence.details, "Idling in Yotsuba&!");
        let no_idle = Settings { discord_show_idle: false, ..settings() };
        assert_eq!(decide(&snapshot_manga(paused), &no_idle, &[], NOW), Decision::Idle);
    }

    #[test]
    fn a_detected_vn_wins_over_the_manga_reader() {
        let snapshot = TrackerSnapshot { vn: Some(vn(false)), manga: Some(manga(Some("30104"), false)), ..Default::default() };
        let Decision::Show { presence, .. } = decide(&snapshot, &settings(), &[], NOW) else {
            panic!("expected a presence");
        };
        assert!(presence.details.contains("蒼"));
    }

    fn snapshot_anime(session: AnimeSession) -> TrackerSnapshot {
        TrackerSnapshot {
            anime: Some(session),
            ..Default::default()
        }
    }

    pub(crate) fn entry(key: &str, kind: &str) -> BlacklistEntry {
        BlacklistEntry {
            key: key.into(),
            kind: kind.into(),
            label: "hidden".into(),
            mode: "block".into(),
        }
    }

    #[test]
    fn off_by_default() {
        let mut s = settings();
        s.discord_rpc = false;
        assert_eq!(decide(&snapshot_vn(vn(false)), &s, &[], NOW), Decision::Off);
        // And the default settings really do have it off.
        assert!(!Settings::default().discord_rpc);
    }

    #[test]
    fn a_reading_session_publishes_title_and_progress() {
        let Decision::Show { presence, reason } = decide(&snapshot_vn(vn(false)), &settings(), &[], NOW)
        else {
            panic!("expected a presence");
        };
        assert_eq!(reason, Reason::Full);
        assert!(presence.details.contains("蒼の彼方のフォーリズム"));
        assert!(presence.details.starts_with("Reading"));
        assert_eq!(presence.state, "12.4k characters");
        assert_eq!(presence.large_image, "https://img/cover.jpg");
        // The session start, so Discord runs the clock itself.
        assert_eq!(presence.start_epoch, 1786564800);
        assert_eq!(
            presence.button.unwrap().url,
            "https://nihongotracker.app/user/hitogi"
        );
        assert!(!presence.generic);
    }

    #[test]
    fn an_unfocused_vn_stays_as_idling_when_enabled() {
        // On by default: losing focus swaps "reading" for "idling" instead of
        // wiping the presence, and the cover and blacklist still apply.
        let mut idle = vn(false);
        idle.counting = false;
        let Decision::Show { presence, reason } = decide(&snapshot_vn(idle.clone()), &settings(), &[], NOW)
        else {
            panic!("expected a presence");
        };
        assert_eq!(reason, Reason::Full);
        assert!(presence.details.contains("Idling"));
        assert!(presence.details.contains("蒼の彼方のフォーリズム"));
        assert_eq!(presence.state, "12.4k characters");
        assert_eq!(presence.large_image, "https://img/cover.jpg");
        assert!(!presence.generic);

        let blocked = decide(&snapshot_vn(idle), &settings(), &[entry("v18", "media")], NOW);
        assert!(matches!(blocked, Decision::Blocked { .. }));
    }

    #[test]
    fn idling_never_leaks_an_adult_title() {
        let mut idle = vn(true);
        idle.counting = false;
        let Decision::Show { presence, .. } = decide(&snapshot_vn(idle), &settings(), &[], NOW) else {
            panic!("expected a presence");
        };
        assert!(presence.generic);
        assert!(!presence.details.contains("蒼"));
        assert_eq!(presence.details, "Japanese immersion");
    }

    #[test]
    fn adult_media_never_leaks_its_title_or_cover() {
        let Decision::Show { presence, reason } = decide(&snapshot_vn(vn(true)), &settings(), &[], NOW)
        else {
            panic!("expected a presence");
        };
        assert_eq!(reason, Reason::Adult);
        assert!(presence.generic);
        assert!(!presence.details.contains("蒼"));
        assert!(!presence.large_text.contains("蒼"));
        assert_ne!(presence.large_image, "https://img/cover.jpg");
        // The progress is not identifying, so it stays.
        assert_eq!(presence.state, "12.4k characters");
    }

    #[test]
    fn an_unresolved_episode_falls_back_to_generic() {
        let Decision::Show { presence, reason } =
            decide(&snapshot_anime(anime(None)), &settings(), &[], NOW)
        else {
            panic!("expected a presence");
        };
        assert_eq!(reason, Reason::Unresolved);
        // The release file name is the last thing anyone wants broadcast.
        assert!(!presence.details.contains("Group"));
        assert!(!presence.large_text.contains("Group"));
        assert_eq!(presence.state, "Episode 3");
    }

    #[test]
    fn adult_anime_is_stripped_too() {
        let Decision::Show { reason, presence } =
            decide(&snapshot_anime(anime(Some(media(true)))), &settings(), &[], NOW)
        else {
            panic!("expected a presence");
        };
        assert_eq!(reason, Reason::Adult);
        assert!(!presence.details.contains("One Piece"));
    }

    #[test]
    fn generic_mode_hides_every_title() {
        let mut s = settings();
        s.discord_generic_mode = true;
        let Decision::Show { presence, reason } =
            decide(&snapshot_anime(anime(Some(media(false)))), &s, &[], NOW)
        else {
            panic!("expected a presence");
        };
        assert_eq!(reason, Reason::Generic);
        assert_eq!(presence.details, "Japanese immersion");
        assert!(!presence.details.contains("One Piece"));
    }

    #[test]
    fn the_blacklist_publishes_nothing_at_all() {
        let by_media = decide(&snapshot_vn(vn(false)), &settings(), &[entry("v18", "media")], NOW);
        assert!(matches!(by_media, Decision::Blocked { .. }));

        let by_process = decide(
            &snapshot_vn(vn(false)),
            &settings(),
            &[entry("aokana.exe", "process")],
            NOW,
        );
        assert!(matches!(by_process, Decision::Blocked { .. }));

        let unrelated = decide(&snapshot_vn(vn(false)), &settings(), &[entry("v99", "media")], NOW);
        assert!(matches!(unrelated, Decision::Show { .. }));
    }

    #[test]
    fn a_paused_session_shows_nothing() {
        // The "idling" presence is a setting: with it off, an unfocused VN
        // clears the presence exactly like before.
        let mut s = settings();
        s.discord_show_idle = false;
        let mut paused = vn(false);
        paused.counting = false;
        assert_eq!(decide(&snapshot_vn(paused), &s, &[], NOW), Decision::Idle);

        // A paused video always clears, whatever the setting.
        let mut stopped = anime(Some(media(false)));
        stopped.paused = true;
        assert_eq!(
            decide(&snapshot_anime(stopped), &settings(), &[], NOW),
            Decision::Idle
        );
    }

    #[test]
    fn a_known_position_draws_the_episode_time_bar() {
        let mut playing = anime(Some(media(false)));
        playing.position_secs = Some(330.4);
        playing.duration_secs = Some(1440.0);
        let Decision::Show { presence, .. } = decide(&snapshot_anime(playing), &settings(), &[], NOW)
        else {
            panic!("expected a presence");
        };
        assert!(presence.watching);
        assert_eq!(presence.start_epoch, NOW - 330);
        assert_eq!(presence.end_epoch, Some(NOW - 330 + 1440));
        assert_eq!(presence.state, "Episode 3");

        // Without a real position there is no bar, just the session clock.
        let Decision::Show { presence, .. } =
            decide(&snapshot_anime(anime(Some(media(false)))), &settings(), &[], NOW)
        else {
            panic!("expected a presence");
        };
        assert_eq!(presence.end_epoch, None);
        assert_eq!(presence.start_epoch, 1786564800);
    }

    #[test]
    fn time_bar_jitter_is_not_an_update_but_a_seek_is() {
        let mut playing = anime(Some(media(false)));
        playing.duration_secs = Some(1440.0);
        let at = |now: i64, position: f64| {
            let mut s = playing.clone();
            s.position_secs = Some(position);
            match decide(&snapshot_anime(s), &settings(), &[], now) {
                Decision::Show { presence, .. } => presence,
                _ => panic!("expected a presence"),
            }
        };
        let first = at(NOW, 100.0);
        // A tick later, sampled a little off.
        assert!(same_presence(Some(&first), Some(&at(NOW + 2, 101.0))));
        // A seek of a minute.
        assert!(!same_presence(Some(&first), Some(&at(NOW + 2, 160.0))));
        // Other fields still count.
        let mut other = first.clone();
        other.state = "Episode 4".into();
        assert!(!same_presence(Some(&first), Some(&other)));
    }

    #[test]
    fn the_profile_button_can_be_turned_off() {
        let mut s = settings();
        s.discord_profile_button = false;
        let Decision::Show { presence, .. } = decide(&snapshot_vn(vn(false)), &s, &[], NOW) else {
            panic!("expected a presence");
        };
        assert!(presence.button.is_none());

        // And it is absent anyway when there is no username to point at.
        let mut anonymous = settings();
        anonymous.username = None;
        let Decision::Show { presence, .. } = decide(&snapshot_vn(vn(false)), &anonymous, &[], NOW)
        else {
            panic!("expected a presence");
        };
        assert!(presence.button.is_none());
    }
}
