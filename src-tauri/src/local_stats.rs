//! Offline stats: an optional local copy of the user's logs, and the same
//! figures `GET /api/users/:username/stats` would give, worked out from it.
//!
//! On by default and optional (`offline_stats`): it takes disk space. The copy is a file of
//! its own rather than a table, so switching the option off really frees it and
//! it never travels inside a database backup.
//!
//! The arithmetic mirrors `getUserStats` in the backend's `logs.controller.ts`.
//! The server is always preferred; this answers only when it cannot.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, Datelike, Duration as ChronoDuration, NaiveDate, Timelike, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::config::Settings;
use crate::state::AppState;
use crate::streak::{day_key, parse_tz, status_from_verify};

pub const EVT_LOCAL_STATS: &str = "stats://local-copy";

const FILE: &str = "stats-copy.json";
/// A copy written in another shape is thrown away and downloaded again.
const VERSION: u32 = 1;
/// Logs made on the web or the phone only reach the copy by asking again.
const MAX_AGE_HOURS: i64 = 6;

const LOG_TYPES: [&str; 12] = [
    "light-novel", "reading", "anime", "vn", "game", "video", "tv show", "movie", "manga",
    "audio", "book", "other",
];
const READING: [&str; 6] = ["light-novel", "reading", "manga", "vn", "game", "book"];
const LISTENING: [&str; 5] = ["anime", "video", "tv show", "movie", "audio"];
/// The types in the reading-speed series (the server leaves books out).
const SPEED: [&str; 5] = ["light-novel", "reading", "manga", "vn", "game"];

// ── the copy ───────────────────────────────────────────────────────────

/// One log, with only what the stats need. Short names keep the file small.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LocalLog {
    #[serde(rename = "t")]
    pub kind: String,
    /// The instant, in milliseconds since the epoch.
    #[serde(rename = "d")]
    pub at: i64,
    #[serde(rename = "u", default, skip_serializing_if = "std::ops::Not::not")]
    pub unknown_date: bool,
    #[serde(rename = "x", default)]
    pub xp: f64,
    #[serde(rename = "m", default, skip_serializing_if = "Option::is_none")]
    pub time: Option<f64>,
    #[serde(rename = "c", default, skip_serializing_if = "Option::is_none")]
    pub chars: Option<f64>,
    #[serde(rename = "p", default, skip_serializing_if = "Option::is_none")]
    pub pages: Option<f64>,
    #[serde(rename = "e", default, skip_serializing_if = "Option::is_none")]
    pub episodes: Option<f64>,
    #[serde(rename = "w", default, skip_serializing_if = "Option::is_none")]
    pub media_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Difficulty {
    pub value: f64,
    pub title: String,
}

/// Immersion entered by hand in the account, which no log carries. The server
/// adds it to the all-time totals only.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Manual {
    pub reading_hours: f64,
    pub listening_hours: f64,
    pub total_hours: f64,
    pub chars: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Snapshot {
    pub version: u32,
    pub server: String,
    pub username: String,
    pub synced_at: String,
    pub timezone: String,
    pub day_start_hour: u8,
    pub week_starts_on: u8,
    pub current_streak: i64,
    pub longest_streak: i64,
    /// Day of the account's last log that counted for the streak.
    pub last_streak_day: Option<String>,
    pub manual: Manual,
    pub logs: Vec<LocalLog>,
    /// jiten difficulty per work, which the log list does not carry.
    pub difficulty: HashMap<String, Difficulty>,
}

fn number(value: &Value, key: &str) -> Option<f64> {
    value.get(key).and_then(Value::as_f64)
}

fn instant(value: &Value, key: &str) -> Option<i64> {
    let text = value.get(key)?.as_str()?;
    DateTime::parse_from_rfc3339(text).ok().map(|d| d.timestamp_millis())
}

fn parse_log(value: &Value) -> Option<LocalLog> {
    Some(LocalLog {
        kind: value.get("type")?.as_str()?.to_string(),
        at: instant(value, "date")?,
        unknown_date: value.get("unknownDate").and_then(Value::as_bool) == Some(true),
        xp: number(value, "xp").unwrap_or(0.0),
        time: number(value, "time"),
        chars: number(value, "chars"),
        pages: number(value, "pages"),
        episodes: number(value, "episodes"),
        media_id: value
            .get("mediaId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_string),
    })
}

/// The log list includes private logs and does not say which they are; the
/// stats answer leaves them out. So a log is kept only if the stats counted one
/// with the same type, instant and XP, as many times as they did.
fn public_logs(logs: &Value, stats: &Value) -> Vec<LocalLog> {
    let key = |kind: &str, at: i64, xp: f64| (kind.to_string(), at, xp.round() as i64);
    let mut counted: HashMap<(String, i64, i64), usize> = HashMap::new();
    for stat in stats["statsByType"].as_array().into_iter().flatten() {
        let kind = stat["type"].as_str().unwrap_or_default();
        for entry in stat["dates"].as_array().into_iter().flatten() {
            if let Some(at) = instant(entry, "date") {
                *counted.entry(key(kind, at, number(entry, "xp").unwrap_or(0.0))).or_default() += 1;
            }
        }
    }
    logs.as_array()
        .into_iter()
        .flatten()
        .filter_map(parse_log)
        .filter(|log| match counted.get_mut(&key(&log.kind, log.at, log.xp)) {
            Some(left) if *left > 0 => {
                *left -= 1;
                true
            }
            _ => false,
        })
        .collect()
}

/// Build the copy from the all-time stats, the full log list and `users/me`.
pub fn build(
    server: &str,
    username: &str,
    stats: &Value,
    logs: &Value,
    me: &Value,
    now: DateTime<Utc>,
) -> Snapshot {
    let status = status_from_verify(me, now);
    let user = me.get("user").unwrap_or(me);
    let difficulty = stats["readingSpeedByDifficultyData"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            Some((
                entry["mediaId"].as_str()?.to_string(),
                Difficulty {
                    value: entry["difficulty"].as_f64()?,
                    title: entry["mediaTitle"].as_str().unwrap_or_default().to_string(),
                },
            ))
        })
        .collect();
    let mut snapshot = Snapshot {
        version: VERSION,
        server: server.to_string(),
        username: username.to_string(),
        synced_at: now.to_rfc3339(),
        timezone: status.timezone,
        day_start_hour: status.day_start_hour,
        week_starts_on: user["settings"]["weekStartsOn"].as_u64().unwrap_or(1).min(6) as u8,
        current_streak: stats["streaks"]["currentStreak"].as_i64().unwrap_or(0),
        longest_streak: stats["streaks"]["longestStreak"].as_i64().unwrap_or(0),
        last_streak_day: status.last_day_key,
        manual: Manual::default(),
        logs: public_logs(logs, stats),
        difficulty,
    };
    // What the server's all-time totals hold beyond the logs is the manual part.
    let own = compute(&snapshot, &[], &Query::default(), now);
    let extra = |key: &str| {
        let theirs = stats["totals"][key].as_f64().unwrap_or(0.0);
        let ours = own["totals"][key].as_f64().unwrap_or(0.0);
        // Below this it is rounding, not something entered by hand.
        Some(theirs - ours).filter(|d| *d > 0.001).unwrap_or(0.0)
    };
    snapshot.manual = Manual {
        reading_hours: extra("readingHours"),
        listening_hours: extra("listeningHours"),
        total_hours: extra("totalTimeHours"),
        chars: extra("totalChars"),
    };
    snapshot
}

// ── the figures ────────────────────────────────────────────────────────

/// The filters of the stats screen, as the command receives them.
#[derive(Debug, Clone, Default)]
pub struct Query {
    /// `today` | `week` | `month` | `year` | `total` | `custom`; empty is total.
    pub time_range: String,
    /// Empty means every type.
    pub types: Vec<String>,
    pub start: Option<String>,
    pub end: Option<String>,
}

/// A log waiting in the outbox: it counts offline too, but has no XP until the
/// server has seen it.
pub fn queued_log(payload: &str, created_at: &str) -> Option<LocalLog> {
    let mut value: Value = serde_json::from_str(payload).ok()?;
    if value.get("date").and_then(Value::as_str).is_none() {
        value["date"] = json!(created_at);
    }
    value["xp"] = json!(0);
    parse_log(&value)
}

struct Placed<'a> {
    log: &'a LocalLog,
    day: NaiveDate,
    day_key: String,
    hour: u32,
}

impl Placed<'_> {
    fn local_date(&self) -> Value {
        json!({ "dayKey": self.day_key, "monthKey": &self.day_key[..7], "hour": self.hour })
    }

    fn iso(&self) -> Option<String> {
        DateTime::<Utc>::from_timestamp_millis(self.log.at).map(|d| d.to_rfc3339())
    }
}

fn place(log: &LocalLog, tz: Tz, day_start_hour: u8) -> Option<Placed<'_>> {
    let at = DateTime::<Utc>::from_timestamp_millis(log.at)?;
    // The day follows the account's day start; the hour is the real one.
    let key = day_key(at, tz, day_start_hour);
    let day = NaiveDate::parse_from_str(&key, "%Y-%m-%d").ok()?;
    Some(Placed { log, day, day_key: key, hour: at.with_timezone(&tz).hour() })
}

/// First and last day of the period, and the days the averages divide by.
fn period(
    query: &Query,
    today: NaiveDate,
    first_log: Option<NaiveDate>,
) -> (Option<NaiveDate>, Option<NaiveDate>, i64) {
    let parse = |text: &Option<String>| {
        text.as_deref().and_then(|t| NaiveDate::parse_from_str(t, "%Y-%m-%d").ok())
    };
    let days = |from: NaiveDate, to: NaiveDate| (to - from).num_days() + 1;
    match query.time_range.as_str() {
        "custom" => {
            let (start, end) = (parse(&query.start), parse(&query.end));
            let count = start.map_or(1, |s| days(s, end.unwrap_or(today)).max(1));
            (start, end, count)
        }
        "today" => (Some(today), None, 1),
        // The server's week starts on Sunday.
        "week" => {
            let back = i64::from(today.weekday().num_days_from_sunday());
            (Some(today - ChronoDuration::days(back)), None, back + 1)
        }
        "month" => (today.with_day(1), None, i64::from(today.day())),
        "year" => (NaiveDate::from_ymd_opt(today.year(), 1, 1), None, i64::from(today.ordinal())),
        _ => (None, None, first_log.map_or(1, |first| days(first, today).max(1))),
    }
}

fn minutes(log: &LocalLog) -> f64 {
    match log.time.filter(|t| *t != 0.0) {
        Some(time) => time,
        None if log.kind == "anime" => log.episodes.unwrap_or(0.0) * 24.0,
        None => 0.0,
    }
}

fn untracked(log: &LocalLog) -> bool {
    log.time.is_none() && (log.kind != "anime" || log.episodes.is_none())
}

/// The shape of the server's answer, as far as the app reads it.
pub fn compute(snapshot: &Snapshot, queued: &[LocalLog], query: &Query, now: DateTime<Utc>) -> Value {
    let tz = parse_tz(&snapshot.timezone);
    let hour = snapshot.day_start_hour;
    let today_text = day_key(now, tz, hour);
    let today = NaiveDate::parse_from_str(&today_text, "%Y-%m-%d").unwrap_or_else(|_| now.date_naive());

    let all: Vec<Placed> = snapshot.logs.iter().chain(queued).filter_map(|l| place(l, tz, hour)).collect();
    let first_log = all.iter().map(|p| p.day).min();
    let (from, to, day_count) = period(query, today, first_log);
    let inside: Vec<&Placed> = all
        .iter()
        .filter(|p| from.is_none_or(|f| p.day >= f) && to.is_none_or(|t| p.day <= t))
        .collect();

    let types: HashSet<&str> = query.types.iter().map(String::as_str).collect();
    let chosen = |kind: &str| types.is_empty() || types.contains(kind);

    let (mut logs, mut xp, mut time, mut reading, mut listening, mut chars, mut missing) =
        (0u64, 0.0, 0.0, 0.0, 0.0, 0.0, 0u64);
    let stats_by_type: Vec<Value> = LOG_TYPES
        .iter()
        .map(|kind| {
            let own: Vec<&&Placed> = inside.iter().filter(|p| p.log.kind == *kind).collect();
            let sum = |pick: &dyn Fn(&LocalLog) -> f64| own.iter().map(|p| pick(p.log)).sum::<f64>();
            let type_xp = sum(&|l| l.xp);
            let type_minutes = sum(&minutes);
            let type_chars = sum(&|l| l.chars.unwrap_or(0.0));
            if chosen(kind) {
                let hours = type_minutes / 60.0;
                logs += own.len() as u64;
                xp += type_xp;
                time += hours;
                chars += type_chars;
                missing += own.iter().filter(|p| untracked(p.log)).count() as u64;
                if READING.contains(kind) {
                    reading += hours;
                } else if LISTENING.contains(kind) {
                    listening += hours;
                }
            }
            json!({
                "type": kind,
                "count": own.len(),
                "totalXp": type_xp,
                "totalChars": type_chars,
                "totalPages": sum(&|l| l.pages.unwrap_or(0.0)),
                "totalEpisodes": sum(&|l| l.episodes.unwrap_or(0.0)),
                "totalTimeHours": type_minutes / 60.0,
                "dates": own.iter().map(|p| json!({
                    "unknownDate": p.log.unknown_date,
                    "xp": p.log.xp,
                    "time": p.log.time,
                    "episodes": p.log.episodes,
                    "localDate": p.local_date(),
                })).collect::<Vec<_>>(),
            })
        })
        .collect();

    // By hand-entered immersion, only the unfiltered all-time view.
    if matches!(query.time_range.as_str(), "" | "total") && types.is_empty() {
        reading += snapshot.manual.reading_hours;
        listening += snapshot.manual.listening_hours;
        time += snapshot.manual.total_hours;
        chars += snapshot.manual.chars;
    }

    let mut timed: Vec<&&Placed> = inside
        .iter()
        .filter(|p| !p.log.unknown_date && p.log.time.is_some_and(|t| t > 0.0))
        .collect();
    timed.sort_by_key(|p| p.log.at);
    let positive = |value: Option<f64>| value.filter(|v| *v > 0.0);
    // Like the server, the speed series ignores the type filter, but is only
    // sent when a type with a speed is among the chosen ones.
    let wants_speed = types.is_empty() || SPEED.iter().any(|kind| types.contains(kind));
    let speed: Vec<Value> = timed
        .iter()
        .filter(|p| wants_speed && SPEED.contains(&p.log.kind.as_str()))
        .filter(|p| positive(p.log.chars).is_some() || positive(p.log.pages).is_some())
        .map(|p| {
            let per_hour = positive(p.log.chars).zip(p.log.time).map(|(c, t)| c * 60.0 / t);
            json!({
                "type": p.log.kind, "time": p.log.time, "chars": p.log.chars,
                "charsPerHour": per_hour, "localDate": p.local_date(), "date": p.iso(),
            })
        })
        .collect();
    let by_difficulty: Vec<Value> = timed
        .iter()
        .filter(|p| READING.contains(&p.log.kind.as_str()) && chosen(&p.log.kind))
        .filter_map(|p| {
            let media_id = p.log.media_id.as_ref()?;
            let work = snapshot.difficulty.get(media_id)?;
            let chars = positive(p.log.chars)?;
            Some(json!({
                "date": p.iso(), "type": p.log.kind, "mediaId": media_id,
                "mediaTitle": work.title, "difficulty": work.value,
                "charsPerHour": chars * 60.0 / p.log.time?,
            }))
        })
        .collect();

    // A streak the copy last saw alive is over once a whole day has passed.
    let alive = snapshot
        .last_streak_day
        .as_deref()
        .and_then(|day| NaiveDate::parse_from_str(day, "%Y-%m-%d").ok())
        .is_some_and(|last| (today - last).num_days() <= 1);

    json!({
        "totals": {
            "totalLogs": logs,
            "totalXp": xp,
            "totalTimeHours": time,
            "readingHours": reading,
            "listeningHours": listening,
            "untrackedCount": missing,
            "totalChars": chars,
            "dailyAverageHours": time / day_count as f64,
            "dailyAverageChars": chars / day_count as f64,
            "dayCount": day_count,
        },
        "streaks": {
            "currentStreak": if alive { snapshot.current_streak } else { 0 },
            "longestStreak": snapshot.longest_streak,
        },
        "statsByType": stats_by_type,
        "readingSpeedData": speed,
        "readingSpeedByDifficultyData": by_difficulty,
        "timezone": snapshot.timezone,
    })
}

// ── runtime ────────────────────────────────────────────────────────────

#[derive(Default)]
pub struct Runtime {
    /// One download at a time.
    syncing_lock: tokio::sync::Mutex<()>,
    syncing: AtomicBool,
    /// A log left the outbox since the copy was written.
    dirty: AtomicBool,
    wake: tokio::sync::Notify,
    error: Mutex<Option<String>>,
    /// The parsed file, so filtering does not re-read it.
    cached: Mutex<Option<Arc<Snapshot>>>,
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct LocalStatsStatus {
    pub enabled: bool,
    pub syncing: bool,
    /// Size of the copy on disk, 0 without one.
    #[cfg_attr(test, ts(type = "number"))]
    pub bytes: u64,
    #[cfg_attr(test, ts(type = "number"))]
    pub logs: u64,
    #[serde(rename = "syncedAt")]
    pub synced_at: Option<String>,
    /// Why the last download failed.
    pub error: Option<String>,
}

fn path(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_data_dir().ok().map(|dir| dir.join(FILE))
}

fn read(path: &Path) -> Option<Snapshot> {
    let bytes = std::fs::read(path).ok()?;
    serde_json::from_slice::<Snapshot>(&bytes).ok().filter(|s| s.version == VERSION)
}

/// Written aside and renamed, so a cut write never leaves half a copy.
fn write(path: &Path, snapshot: &Snapshot) -> std::io::Result<()> {
    let partial = path.with_extension("part");
    std::fs::write(&partial, serde_json::to_vec(snapshot)?)?;
    std::fs::rename(&partial, path)
}

fn belongs(snapshot: &Snapshot, settings: &Settings) -> bool {
    snapshot.server == settings.api_root()
        && Some(snapshot.username.as_str()) == settings.username.as_deref()
}

fn load(app: &AppHandle) -> Option<Arc<Snapshot>> {
    let state = app.state::<AppState>();
    let mut cached = state.local_stats.cached.lock().unwrap();
    if cached.is_none() {
        *cached = path(app).and_then(|p| read(&p)).map(Arc::new);
    }
    let copy = cached.clone();
    drop(cached);
    copy
}

/// The copy of this account, if the option is on and there is one.
pub fn snapshot_for(app: &AppHandle, settings: &Settings) -> Option<Arc<Snapshot>> {
    if !settings.offline_stats {
        return None;
    }
    load(app).filter(|s| belongs(s, settings))
}

/// The offline answer: the server's shape plus a `local` block that tells the
/// UI where the figures come from.
pub fn answer(app: &AppHandle, snapshot: &Snapshot, query: &Query) -> Value {
    let state = app.state::<AppState>();
    // Queued, or delivered after the copy was made: neither is in it.
    let since = DateTime::parse_from_rfc3339(&snapshot.synced_at).ok();
    let queued: Vec<LocalLog> = state
        .db
        .outbox_all(i64::MAX)
        .unwrap_or_default()
        .into_iter()
        .filter(|row| row.kind == "log")
        .filter(|row| {
            row.status == "queued"
                || (row.status == "sent"
                    && DateTime::parse_from_rfc3339(&row.created_at).ok() > since)
        })
        .filter_map(|row| queued_log(&row.payload, &row.created_at))
        .collect();
    let mut value = compute(snapshot, &queued, query, Utc::now());
    value["local"] = json!({
        "syncedAt": snapshot.synced_at,
        "queued": queued.len(),
        "dayStartHour": snapshot.day_start_hour,
        "weekStartsOn": snapshot.week_starts_on,
    });
    value
}

pub async fn status(app: &AppHandle) -> LocalStatsStatus {
    let state = app.state::<AppState>();
    let settings = state.settings_snapshot().await;
    let snapshot = snapshot_for(app, &settings);
    let error = state.local_stats.error.lock().unwrap().clone();
    LocalStatsStatus {
        enabled: settings.offline_stats,
        syncing: state.local_stats.syncing.load(Ordering::Acquire),
        bytes: snapshot
            .as_ref()
            .and_then(|_| path(app))
            .and_then(|p| std::fs::metadata(p).ok())
            .map_or(0, |m| m.len()),
        logs: snapshot.as_ref().map_or(0, |s| s.logs.len() as u64),
        synced_at: snapshot.map(|s| s.synced_at.clone()),
        error,
    }
}

async fn announce(app: &AppHandle) {
    let _ = app.emit(EVT_LOCAL_STATS, status(app).await);
}

fn delete(app: &AppHandle) {
    let state = app.state::<AppState>();
    *state.local_stats.cached.lock().unwrap() = None;
    *state.local_stats.error.lock().unwrap() = None;
    if let Some(path) = path(app) {
        let _ = std::fs::remove_file(path);
    }
}

/// Follow a settings change: switching the option off or changing account
/// removes the copy at once; switching it on downloads one.
pub async fn settings_changed(app: &AppHandle, enabled: bool, account_changed: bool, switched_on: bool) {
    if !enabled || account_changed {
        delete(app);
    }
    if enabled && (switched_on || account_changed) {
        let state = app.state::<AppState>();
        state.local_stats.dirty.store(true, Ordering::Release);
        state.local_stats.wake.notify_one();
    }
    announce(app).await;
}

/// A log reached the server: the copy is behind.
pub fn log_delivered(app: &AppHandle) {
    let state = app.state::<AppState>();
    state.local_stats.dirty.store(true, Ordering::Release);
    state.local_stats.wake.notify_one();
}

/// The server is reachable again.
pub fn wake(app: &AppHandle) {
    app.state::<AppState>().local_stats.wake.notify_one();
}

fn stale(snapshot: &Snapshot, now: DateTime<Utc>) -> bool {
    DateTime::parse_from_rfc3339(&snapshot.synced_at)
        .map_or(true, |at| now.signed_duration_since(at) >= ChronoDuration::hours(MAX_AGE_HOURS))
}

/// Download the account's logs and replace the copy.
pub async fn sync(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    let _one = state.local_stats.syncing_lock.lock().await;
    let settings = state.settings_snapshot().await;
    let Some(username) = settings.username.clone() else { return Ok(()) };
    if !settings.offline_stats || !settings.is_authenticated() {
        return Ok(());
    }
    state.local_stats.syncing.store(true, Ordering::Release);
    announce(app).await;
    // Cleared first: a log delivered during the download marks it again.
    state.local_stats.dirty.store(false, Ordering::Release);
    let result = download(app, &settings, &username).await;
    if result.is_err() {
        state.local_stats.dirty.store(true, Ordering::Release);
    }
    *state.local_stats.error.lock().unwrap() = result.clone().err();
    state.local_stats.syncing.store(false, Ordering::Release);
    announce(app).await;
    result
}

async fn download(app: &AppHandle, settings: &Settings, username: &str) -> Result<(), String> {
    let state = app.state::<AppState>();
    let client = crate::api::ApiClient::new(settings.api_root(), settings.api_key.clone());
    let fail = |e: crate::api::ApiError| e.to_string();
    let me = client.verify().await.map_err(fail)?;
    // Stats before logs: a log made in between is not counted by the stats, so
    // it is simply left for the next copy.
    let stats = client
        .user_stats(username, &[("timeRange", "total".to_string())])
        .await
        .map_err(fail)?;
    let logs = client.all_logs(username).await.map_err(fail)?;
    let snapshot = build(&settings.api_root(), username, &stats, &logs, &me, Utc::now());
    // Held while writing, so the option cannot be switched off under the write.
    let current = state.settings.read().await;
    if !current.offline_stats || !belongs(&snapshot, &current) {
        return Ok(());
    }
    let path = path(app).ok_or("no data directory")?;
    write(&path, &snapshot).map_err(|e| e.to_string())?;
    *state.local_stats.cached.lock().unwrap() = Some(Arc::new(snapshot));
    Ok(())
}

pub fn spawn(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            let state = app.state::<AppState>();
            tokio::select! {
                // A pause after a wake, so a drain of many logs is one download.
                () = state.local_stats.wake.notified() => tokio::time::sleep(Duration::from_secs(5)).await,
                () = tokio::time::sleep(Duration::from_secs(5 * 60)) => {}
            }
            let settings = state.settings_snapshot().await;
            if !settings.offline_stats
                || !settings.is_authenticated()
                || !state.connection_online.load(Ordering::Acquire)
            {
                continue;
            }
            let due = state.local_stats.dirty.load(Ordering::Acquire)
                || snapshot_for(&app, &settings).is_none_or(|s| stale(&s, Utc::now()));
            if due {
                if let Err(error) = sync(&app).await {
                    eprintln!("Offline stats copy failed: {error}");
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text).unwrap().with_timezone(&Utc)
    }

    fn log(kind: &str, date: &str, xp: f64) -> Value {
        json!({ "type": kind, "date": date, "xp": xp })
    }

    /// What the server would answer for these logs, as far as `build` reads it.
    fn server_stats(public: &[Value], totals: Value) -> Value {
        let by_type: Vec<Value> = LOG_TYPES
            .iter()
            .map(|kind| json!({ "type": kind, "dates": public.iter().filter(|l| l["type"] == *kind).collect::<Vec<_>>() }))
            .collect();
        json!({
            "statsByType": by_type,
            "totals": totals,
            "streaks": { "currentStreak": 4, "longestStreak": 9 },
            "readingSpeedByDifficultyData": [{ "mediaId": "v1", "difficulty": 42.0, "mediaTitle": "作品" }],
        })
    }

    fn me() -> Value {
        json!({ "user": {
            "settings": { "timezone": "UTC", "dayStartHour": 4, "weekStartsOn": 0 },
            "stats": { "currentStreak": 4, "lastStreakDate": "2026-08-11T00:00:00.000Z" },
        }})
    }

    fn snapshot(logs: Vec<Value>) -> Snapshot {
        let stats = server_stats(&logs, json!({}));
        build("https://s/api", "u", &stats, &Value::Array(logs), &me(), at("2026-08-12T12:00:00Z"))
    }

    #[test]
    fn private_logs_are_left_out_as_the_stats_leave_them() {
        let public = log("vn", "2026-08-10T10:00:00.000Z", 10.0);
        let private = log("vn", "2026-08-11T10:00:00.000Z", 99.0);
        // The same log twice, counted once by the server.
        let logs = json!([public, private, public]);
        let stats = server_stats(std::slice::from_ref(&public), json!({}));
        let copy = build("s", "u", &stats, &logs, &me(), at("2026-08-12T12:00:00Z"));
        assert_eq!(copy.logs.len(), 1);
        assert_eq!(copy.logs[0].xp, 10.0);
        assert_eq!((copy.day_start_hour, copy.week_starts_on), (4, 0));
        assert_eq!(copy.difficulty["v1"].value, 42.0);
    }

    #[test]
    fn hand_entered_immersion_is_only_in_the_unfiltered_all_time_totals() {
        let logs = vec![json!({ "type": "vn", "date": "2026-08-10T10:00:00.000Z", "xp": 5, "time": 60, "chars": 1000 })];
        let totals = json!({ "totalTimeHours": 11.0, "readingHours": 11.0, "listeningHours": 0.0, "totalChars": 1500 });
        let stats = server_stats(&logs, totals);
        let now = at("2026-08-12T12:00:00Z");
        let copy = build("s", "u", &stats, &Value::Array(logs), &me(), now);

        let all = compute(&copy, &[], &Query::default(), now);
        assert_eq!(all["totals"]["readingHours"], json!(11.0));
        assert_eq!(all["totals"]["totalChars"], json!(1500.0));

        let week = Query { time_range: "week".into(), ..Default::default() };
        assert_eq!(compute(&copy, &[], &week, now)["totals"]["readingHours"], json!(1.0));
        let vn = Query { types: vec!["vn".into()], ..Default::default() };
        assert_eq!(compute(&copy, &[], &vn, now)["totals"]["totalChars"], json!(1000.0));
    }

    #[test]
    fn days_follow_the_day_start_and_periods_follow_the_server() {
        let copy = snapshot(vec![
            // 02:00 with a day starting at 4 still belongs to the 8th, a Saturday.
            log("anime", "2026-08-09T02:00:00.000Z", 1.0),
            log("anime", "2026-08-09T12:00:00.000Z", 2.0),
            log("vn", "2026-07-31T12:00:00.000Z", 4.0),
        ]);
        // Wednesday the 12th.
        let now = at("2026-08-12T12:00:00Z");
        let ask = |range: &str| {
            let query = Query { time_range: range.into(), ..Default::default() };
            let value = compute(&copy, &[], &query, now);
            (value["totals"]["totalXp"].as_f64().unwrap(), value["totals"]["dayCount"].as_i64().unwrap())
        };
        assert_eq!(ask("week"), (2.0, 4));
        assert_eq!(ask("month"), (3.0, 12));
        assert_eq!(ask("year"), (7.0, 224));
        assert_eq!(ask("total"), (7.0, 13));
        assert_eq!(ask("today"), (0.0, 1));

        let custom = Query {
            time_range: "custom".into(),
            start: Some("2026-08-01".into()),
            end: Some("2026-08-08".into()),
            ..Default::default()
        };
        let value = compute(&copy, &[], &custom, now);
        assert_eq!(value["totals"]["totalXp"], json!(1.0));
        assert_eq!(value["totals"]["dayCount"], json!(8));
        let dates = &value["statsByType"][2]["dates"][0]["localDate"];
        assert_eq!(dates, &json!({ "dayKey": "2026-08-08", "monthKey": "2026-08", "hour": 2 }));
    }

    #[test]
    fn times_speeds_and_untracked_logs_match_the_server_rules() {
        let copy = snapshot(vec![
            json!({ "type": "anime", "date": "2026-08-10T10:00:00.000Z", "xp": 1, "episodes": 2 }),
            json!({ "type": "vn", "date": "2026-08-10T11:00:00.000Z", "xp": 2, "time": 30, "chars": 5000, "mediaId": "v1" }),
            json!({ "type": "book", "date": "2026-08-10T12:00:00.000Z", "xp": 3, "time": 60, "chars": 8000, "mediaId": "v1" }),
            json!({ "type": "manga", "date": "2026-08-10T13:00:00.000Z", "xp": 4, "pages": 20 }),
        ]);
        let now = at("2026-08-12T12:00:00Z");
        let value = compute(&copy, &[], &Query::default(), now);
        assert_eq!(value["totals"]["untrackedCount"], json!(1));
        assert_eq!(value["totals"]["listeningHours"], json!(0.8));
        assert_eq!(value["totals"]["readingHours"], json!(1.5));
        // Books are in the difficulty chart but not in the speed series.
        assert_eq!(value["readingSpeedData"].as_array().unwrap().len(), 1);
        assert_eq!(value["readingSpeedData"][0]["charsPerHour"], json!(10000.0));
        assert_eq!(value["readingSpeedByDifficultyData"].as_array().unwrap().len(), 2);

        let anime = Query { types: vec!["anime".into()], ..Default::default() };
        let value = compute(&copy, &[], &anime, now);
        assert_eq!(value["totals"]["totalLogs"], json!(1));
        // Every type stays listed whatever the filter, as the server sends it.
        assert_eq!(value["statsByType"][3]["count"], json!(1));
        assert!(value["readingSpeedData"].as_array().unwrap().is_empty());
    }

    #[test]
    fn queued_logs_count_without_xp_and_an_old_streak_ends() {
        let copy = snapshot(vec![]);
        let queued = queued_log(r#"{"type":"anime","episodes":1,"xp":500}"#, "2026-08-12T09:00:00Z").unwrap();
        assert_eq!(queued.xp, 0.0);
        let value = compute(&copy, &[queued], &Query::default(), at("2026-08-12T12:00:00Z"));
        assert_eq!(value["totals"]["totalLogs"], json!(1));
        assert_eq!(value["streaks"]["currentStreak"], json!(4));
        let later = compute(&copy, &[], &Query::default(), at("2026-08-14T12:00:00Z"));
        assert_eq!(later["streaks"], json!({ "currentStreak": 0, "longestStreak": 9 }));
    }

    #[test]
    fn the_copy_is_on_by_default_also_for_older_settings() {
        assert!(Settings::default().offline_stats);
        let mut stored = serde_json::to_value(Settings::default()).unwrap();
        stored.as_object_mut().unwrap().remove("offline_stats");
        assert!(serde_json::from_value::<Settings>(stored).unwrap().offline_stats);
    }

    #[test]
    fn the_copy_survives_the_file_and_an_older_shape_is_dropped() {
        let dir = std::env::temp_dir().join(format!("ntdc-stats-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE);
        let copy = snapshot(vec![log("vn", "2026-08-10T10:00:00.000Z", 10.0)]);
        write(&path, &copy).unwrap();
        assert_eq!(read(&path).unwrap().logs, copy.logs);
        write(&path, &Snapshot { version: VERSION + 1, ..copy }).unwrap();
        assert!(read(&path).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
