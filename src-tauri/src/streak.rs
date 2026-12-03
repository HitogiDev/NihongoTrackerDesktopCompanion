//! "Streak at risk" reminders.
//!
//! The feature lives or dies on not being annoying: at most one notification per
//! day, only inside the window before the day ends, and always re-checked
//! against the server right before firing — the log may have come from the web
//! or the phone a minute ago.
//!
//! The day is the **user's** day. The backend derives a `YYYY-MM-DD` key with
//! `Intl` in `settings.timezone`, after moving the instant back
//! `settings.dayStartHour` hours (`Backend/src/services/streaks.ts`), so the same
//! key has to come out of here or we would warn the wrong person on the wrong
//! day. `lastStreakDate` is a *UTC midnight anchor* for one of those keys, which
//! is why it is read back in UTC, neither in the user's timezone nor shifted —
//! the backend does exactly that in `getDayKeyFromUTCDate`.
//!
//! Note that a log with `unknownDate: true` is excluded from the streak, so
//! "the app sent a log today" proves nothing: only `lastStreakDate` does.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use chrono::offset::LocalResult;
use chrono::{DateTime, Duration as ChronoDuration, TimeZone, Timelike, Utc};
use chrono_tz::{Tz, UTC};
use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::api::ApiError;
use crate::state::AppState;

pub const EVT_REMINDER: &str = "streak://reminder";
pub const EVT_OPEN_LOG: &str = "streak://open-log";
pub const EVT_AUTH_REQUIRED: &str = "streak://auth-required";

/// Day key of the last reminder we showed. One notification per day, and it has
/// to survive a restart, so it goes to SQLite rather than memory.
const KV_NOTIFIED: &str = "streak:notified_day";

const FALLBACK_TZ: &str = "UTC";
/// The latest hour an account can start its day at (`MAX_DAY_START_HOUR`).
const MAX_DAY_START_HOUR: u8 = 12;
/// How long the fixed-hour reminder stays valid. Without it, an app that was
/// closed at that hour would shout the moment it opens, hours late.
const FIXED_GRACE_MINUTES: i64 = 10;
/// Poll budget: inside the risk window and outside it.
const POLL_IN_WINDOW: Duration = Duration::from_secs(5 * 60);
const POLL_IDLE: Duration = Duration::from_secs(60 * 60);
/// A cached answer younger than this counts as "just checked".
const FRESH: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct StreakStatus {
    #[serde(rename = "currentStreak")]
    pub current_streak: i64,
    /// Day key of `lastStreakDate`, or `None` when the user never logged.
    #[serde(rename = "lastDayKey")]
    pub last_day_key: Option<String>,
    #[serde(rename = "todayKey")]
    pub today_key: String,
    pub timezone: String,
    /// The local hour the user's day starts at (0–12).
    #[serde(rename = "dayStartHour")]
    pub day_start_hour: u8,
    /// A streak is running and today has nothing on it yet.
    #[serde(rename = "atRisk")]
    pub at_risk: bool,
    /// Minutes until the user's day ends, which is not midnight when the day
    /// starts later.
    #[serde(rename = "minutesLeft")]
    pub minutes_left: i64,
}

#[derive(Default)]
pub struct StreakCache {
    pub status: Option<StreakStatus>,
    pub fetched_at: Option<Instant>,
}

// ── day maths ──────────────────────────────────────────────────────────

pub fn parse_tz(name: &str) -> Tz {
    name.trim().parse::<Tz>().unwrap_or(UTC)
}

/// The backend's `resolveDayStartHour`: anything but a whole number is 0, and a
/// whole number is clamped to 0–12.
pub fn resolve_day_start_hour(value: Option<&Value>) -> u8 {
    value
        .and_then(Value::as_f64)
        .filter(|hour| hour.fract() == 0.0)
        .map_or(0, |hour| hour.clamp(0.0, f64::from(MAX_DAY_START_HOUR)) as u8)
}

/// The backend's `shiftByDayStart`: moves an instant back by the day start hour,
/// so its calendar day is the user's day. It takes away elapsed hours, not wall
/// clock ones, so on the night the clocks change the day can turn an hour of wall
/// clock early or late. The server does the same, so this must too.
fn shift_by_day_start(instant: DateTime<Utc>, day_start_hour: u8) -> DateTime<Utc> {
    instant - ChronoDuration::hours(i64::from(day_start_hour.min(MAX_DAY_START_HOUR)))
}

/// `YYYY-MM-DD` of the user's day — the backend's `getUserDayKey`.
pub fn day_key(instant: DateTime<Utc>, tz: Tz, day_start_hour: u8) -> String {
    shift_by_day_start(instant, day_start_hour).with_timezone(&tz).format("%Y-%m-%d").to_string()
}

/// The day key `lastStreakDate` anchors. Read in UTC on purpose: the backend
/// stores UTC midnight of the key and reads it back the same way, so converting
/// to the user's timezone would move the day for everyone west of Greenwich.
pub fn day_key_from_anchor(value: &str) -> Option<String> {
    if let Ok(parsed) = DateTime::parse_from_rfc3339(value) {
        return Some(parsed.with_timezone(&Utc).format("%Y-%m-%d").to_string());
    }
    // Tolerate a bare date, in case the field is ever serialised that way.
    let head = value.get(..10)?;
    chrono::NaiveDate::parse_from_str(head, "%Y-%m-%d")
        .ok()
        .map(|d| d.format("%Y-%m-%d").to_string())
}

/// Minutes until the user's day ends: until midnight in their timezone, counted
/// from the shifted instant that `day_key` reads.
pub fn minutes_to_day_end(now: DateTime<Utc>, tz: Tz, day_start_hour: u8) -> i64 {
    minutes_to_midnight(shift_by_day_start(now, day_start_hour), tz)
}

fn minutes_to_midnight(now: DateTime<Utc>, tz: Tz) -> i64 {
    let local = now.with_timezone(&tz);
    let Some(next_day) = local.date_naive().succ_opt() else {
        return 0;
    };
    let Some(mut candidate) = next_day.and_hms_opt(0, 0, 0) else {
        return 0;
    };
    // DST can delete local midnight outright (it happens in Chile, Brazil,
    // Iran…). When it does, the day starts at the first wall clock that exists.
    for _ in 0..180 {
        match tz.from_local_datetime(&candidate) {
            LocalResult::Single(dt) | LocalResult::Ambiguous(dt, _) => {
                return (dt.with_timezone(&Utc) - now).num_minutes();
            }
            LocalResult::None => candidate += ChronoDuration::minutes(1),
        }
    }
    0
}

pub fn in_risk_window(minutes_left: i64, hours: u8) -> bool {
    minutes_left <= i64::from(hours) * 60
}

fn parse_hhmm(value: &str) -> Option<(i64, i64)> {
    let (h, m) = value.trim().split_once(':')?;
    let h: i64 = h.trim().parse().ok()?;
    let m: i64 = m.trim().parse().ok()?;
    if (0..24).contains(&h) && (0..60).contains(&m) {
        Some((h, m))
    } else {
        None
    }
}

/// `HH:MM` in the user's timezone, with a grace period so the reminder is not
/// fired hours late by an app that was closed at that time. It is a wall clock
/// time, so the day start hour does not move it, but its grace period ends with
/// the user's day: it never spills into the next one.
pub fn fixed_time_hit(now: DateTime<Utc>, tz: Tz, day_start_hour: u8, at: &str) -> bool {
    let Some((hour, minute)) = parse_hhmm(at) else {
        return false;
    };
    let local = now.with_timezone(&tz);
    let current = i64::from(local.hour()) * 60 + i64::from(local.minute());
    let target = hour * 60 + minute;
    let late = current - target;
    if !(0..FIXED_GRACE_MINUTES).contains(&late) {
        return false;
    }
    let due_at = now - ChronoDuration::minutes(late);
    day_key(due_at, tz, day_start_hour) == day_key(now, tz, day_start_hour)
}

/// Build the status out of an `/api/auth/verify` body.
pub fn status_from_verify(body: &Value, now: DateTime<Utc>) -> StreakStatus {
    let user = body.get("user").unwrap_or(body);
    let stats = user.get("stats");
    let timezone = user
        .get("settings")
        .and_then(|s| s.get("timezone"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(FALLBACK_TZ)
        .to_string();
    let tz = parse_tz(&timezone);
    let day_start_hour = resolve_day_start_hour(user.get("settings").and_then(|s| s.get("dayStartHour")));

    let current_streak = stats
        .and_then(|s| s.get("currentStreak"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let last_day_key = stats
        .and_then(|s| s.get("lastStreakDate"))
        .and_then(Value::as_str)
        .and_then(day_key_from_anchor);
    let today_key = day_key(now, tz, day_start_hour);
    let at_risk = current_streak > 0 && last_day_key.as_deref() != Some(today_key.as_str());

    StreakStatus {
        current_streak,
        last_day_key,
        today_key,
        timezone,
        day_start_hour,
        at_risk,
        minutes_left: minutes_to_day_end(now, tz, day_start_hour),
    }
}

// ── today on this computer ─────────────────────────────────────────────

/// What the logs sent from this computer add up to today, in the user's day.
/// Logs made on the web or the phone are not in the outbox, so this is a lower
/// bound, and the UI says so.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TodaySummary {
    /// `YYYY-MM-DD` of the user's day in `timezone`.
    pub day: String,
    pub timezone: String,
    pub logs: i64,
    pub minutes: i64,
    pub chars: i64,
    pub episodes: i64,
    pub pages: i64,
    /// Current streak, when the server has answered at least once.
    pub streak: Option<i64>,
    /// Today already counts for the streak (from `lastStreakDate`, not from the
    /// logs above: a log with `unknownDate` does not count).
    pub streak_today: bool,
}

/// The day a queued log belongs to: its `date`, or when it was queued. `None`
/// for a log without a date (`unknownDate`), which belongs to no day.
pub fn log_day_key(payload: &Value, created_at: &str, tz: Tz, day_start_hour: u8) -> Option<String> {
    if payload.get("unknownDate").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let when = payload
        .get("date")
        .and_then(Value::as_str)
        .and_then(|date| DateTime::parse_from_rfc3339(date).ok())
        .or_else(|| DateTime::parse_from_rfc3339(created_at).ok())?;
    Some(day_key(when.with_timezone(&Utc), tz, day_start_hour))
}

/// Add up the outbox rows `(payload, created_at)` that fall on `now`'s day.
pub fn summarize_today(
    rows: &[(String, String)],
    now: DateTime<Utc>,
    tz: Tz,
    day_start_hour: u8,
) -> TodaySummary {
    let today = day_key(now, tz, day_start_hour);
    let mut summary = TodaySummary { day: today.clone(), timezone: tz.name().to_string(), ..Default::default() };
    let number = |payload: &Value, key: &str| payload.get(key).and_then(Value::as_f64).unwrap_or(0.0);
    for (raw, created_at) in rows {
        let Ok(payload) = serde_json::from_str::<Value>(raw) else { continue };
        if log_day_key(&payload, created_at, tz, day_start_hour).as_deref() != Some(today.as_str()) {
            continue;
        }
        summary.logs += 1;
        summary.minutes += number(&payload, "time").round() as i64;
        summary.chars += number(&payload, "chars").round() as i64;
        summary.episodes += number(&payload, "episodes").round() as i64;
        summary.pages += number(&payload, "pages").round() as i64;
    }
    summary
}

// ── fetching ───────────────────────────────────────────────────────────

/// Return the streak status, hitting the network only when the cached answer is
/// older than `max_age`. Every caller goes through here, so the polling budget
/// holds no matter who asks.
pub async fn refresh(app: &AppHandle, max_age: Duration) -> Result<Option<StreakStatus>, ApiError> {
    let state = app.state::<AppState>();
    if !state.settings_snapshot().await.is_authenticated() {
        return Ok(None);
    }

    let (cached, fetched_at) = {
        let cache = state.streak.read().await;
        (cache.status.clone(), cache.fetched_at)
    };
    if let (Some(status), Some(at)) = (&cached, fetched_at) {
        if at.elapsed() < max_age {
            return Ok(Some(status.clone()));
        }
    }

    let client = state.client().await;
    match client.verify().await {
        Ok(body) => Ok(Some(store(&state, &body).await)),
        Err(err) => {
            // A revoked key never fixes itself: stop the loop and send the user
            // to re-authenticate instead of retrying for the rest of the day.
            if matches!(&err, ApiError::Http { status, .. } if *status == 401) {
                state.streak_auth_failed.store(true, Ordering::Release);
                let _ = app.emit(EVT_AUTH_REQUIRED, json!({ "reason": err.to_string() }));
            }
            Err(err)
        }
    }
}

/// Keep an `auth/verify` answer as the current streak, whoever asked for it.
pub async fn store(state: &AppState, body: &Value) -> StreakStatus {
    let status = status_from_verify(body, Utc::now());
    let mut cache = state.streak.write().await;
    cache.status = Some(status.clone());
    cache.fetched_at = Some(Instant::now());
    status
}

/// A log just reached the server, so the cached streak may be behind: the next
/// `refresh` asks again whatever the budget says. The old answer stays as a
/// fallback until then.
pub async fn mark_stale(app: &AppHandle) {
    app.state::<AppState>().streak.write().await.fetched_at = None;
}

/// How stale an answer may be right now: tight inside the risk window, lazy
/// outside it. Every caller shares it, so opening the dashboard doesn't turn
/// into an extra request every five minutes at three in the afternoon.
pub async fn budget(app: &AppHandle) -> Duration {
    let state = app.state::<AppState>();
    let hours = state.settings_snapshot().await.streak_reminder_hours;
    let now = Utc::now();
    let cache = state.streak.read().await;
    let in_window = cache.status.as_ref().is_some_and(|status| {
        let tz = parse_tz(&status.timezone);
        in_risk_window(minutes_to_day_end(now, tz, status.day_start_hour), hours)
    });
    if in_window {
        POLL_IN_WINDOW
    } else {
        POLL_IDLE
    }
}

// ── the loop ───────────────────────────────────────────────────────────

pub fn spawn(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        // Let the app finish starting before the first request.
        tokio::time::sleep(Duration::from_secs(15)).await;
        loop {
            tick(&app).await;
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
    });
}

async fn tick(app: &AppHandle) {
    let state = app.state::<AppState>();
    let settings = state.settings_snapshot().await;
    if !settings.notifications || !settings.streak_reminder || !settings.is_authenticated() {
        return;
    }
    if state.streak_auth_failed.load(Ordering::Acquire) {
        return;
    }

    let now = Utc::now();
    // Until the first answer arrives the timezone is unknown, so `budget` says
    // "outside the window" and the loop starts on the cheap cadence.
    let allowed_age = budget(app).await;
    let status = match refresh(app, allowed_age).await {
        Ok(Some(status)) => status,
        _ => return,
    };

    let tz = parse_tz(&status.timezone);
    let minutes_left = minutes_to_day_end(now, tz, status.day_start_hour);
    let due = in_risk_window(minutes_left, settings.streak_reminder_hours)
        || fixed_time_hit(now, tz, status.day_start_hour, &settings.streak_reminder_at);
    if !due || !status.at_risk {
        return;
    }
    // Only ever notify for today: an app that was closed through the window
    // never fires yesterday's reminder on the way in.
    if state.db.get_kv(KV_NOTIFIED).as_deref() == Some(status.today_key.as_str()) {
        return;
    }

    // Last look before making noise.
    let fresh = match refresh(app, FRESH).await {
        Ok(Some(fresh)) => fresh,
        _ => return,
    };
    if !fresh.at_risk {
        return;
    }

    let _ = state.db.set_kv(KV_NOTIFIED, &fresh.today_key);
    let _ = app.emit(EVT_REMINDER, &fresh);
    show(app, &settings.language, &fresh);
}

// ── the notification ───────────────────────────────────────────────────

fn show(app: &AppHandle, lang: &str, status: &StreakStatus) {
    let title = crate::i18n::streak_title(lang);
    let body = crate::i18n::streak_body(lang, status.current_streak, status.minutes_left);

    // On Windows the toast is built directly so it can carry a button and an
    // activation callback; the plugin's desktop path has neither.
    #[cfg(windows)]
    if show_windows(app, lang, title, &body) {
        return;
    }
    // Linux notification servers take actions over D-Bus; notify-rust is the
    // same library the plugin uses underneath, here with a button.
    #[cfg(target_os = "linux")]
    if show_linux(app, lang, title, &body) {
        return;
    }

    crate::notifications::show(app, title, &body);
}

#[cfg(target_os = "linux")]
fn show_linux(app: &AppHandle, lang: &str, title: &str, body: &str) -> bool {
    let shown = notify_rust::Notification::new()
        .appname("NihongoTracker Companion")
        .summary(title)
        .body(body)
        // "default" is a click on the notification itself.
        .action("default", crate::i18n::streak_action(lang))
        .action("log", crate::i18n::streak_action(lang))
        .show();
    let Ok(handle) = shown else { return false };
    let app = app.clone();
    // Blocks until the notification is clicked or dismissed.
    std::thread::spawn(move || {
        handle.wait_for_action(|action| {
            if matches!(action, "default" | "log") {
                open_log_form(&app);
            }
        });
    });
    true
}

#[cfg(windows)]
fn show_windows(app: &AppHandle, lang: &str, title: &str, body: &str) -> bool {
    use tauri_winrt_notification::Toast;

    let handle = app.clone();
    let build = |app_id: &str| {
        let handle = handle.clone();
        Toast::new(app_id)
            .title(title)
            .text1(body)
            .add_button(crate::i18n::streak_action(lang), "log")
            .on_activated(move |_action| {
                open_log_form(&handle);
                Ok(())
            })
    };

    let identifier = app.config().identifier.clone();
    build(&identifier).show().is_ok()
}

/// Bring the window up and ask the UI for its log form.
pub fn open_log_form(app: &AppHandle) {
    crate::open_main_with(app, EVT_OPEN_LOG, "/log:streak");
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn at(iso: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(iso).unwrap().with_timezone(&Utc)
    }

    fn row(payload: Value, created_at: &str) -> (String, String) {
        (payload.to_string(), created_at.to_string())
    }

    #[test]
    fn today_summary_uses_the_users_day_across_utc_midnight() {
        // 01:00 on the 17th in Los Angeles is 09:00 UTC: everything after
        // 08:00 UTC is today there, and 07:30 UTC was still the 16th.
        let now = at("2026-11-17T09:00:00Z");
        let tz = parse_tz("America/Los_Angeles");
        let rows = vec![
            row(json!({ "type": "vn", "chars": 1200, "time": 30, "date": "2026-11-17T08:30:00Z" }), "2026-11-17T08:31:00+00:00"),
            row(json!({ "type": "anime", "episodes": 2, "date": "2026-11-17T07:30:00Z" }), "2026-11-17T07:31:00+00:00"),
            row(json!({ "type": "reading", "pages": 12, "time": 15.4 }), "2026-11-17T08:45:00+00:00"),
            row(json!({ "type": "vn", "chars": 999, "unknownDate": true }), "2026-11-17T08:50:00+00:00"),
            row(json!({ "type": "vn", "chars": 50, "date": "2026-11-16T20:00:00Z" }), "2026-11-16T20:00:00+00:00"),
            ("not json".to_string(), "2026-11-17T08:55:00+00:00".to_string()),
        ];
        let summary = summarize_today(&rows, now, tz, 0);
        assert_eq!(summary.day, "2026-11-17");
        assert_eq!(summary.timezone, "America/Los_Angeles");
        assert_eq!((summary.logs, summary.minutes, summary.chars, summary.episodes, summary.pages), (2, 45, 1200, 0, 12));

        // In UTC the 07:30 episode is today too: the zone is what decides.
        let utc = summarize_today(&rows, now, UTC, 0);
        assert_eq!((utc.logs, utc.episodes), (3, 2));
    }

    #[test]
    fn log_day_key_falls_back_to_when_it_was_queued() {
        let tz = parse_tz("America/Los_Angeles");
        assert_eq!(log_day_key(&json!({}), "2026-11-17T07:30:00+00:00", tz, 0).as_deref(), Some("2026-11-16"));
        assert_eq!(log_day_key(&json!({ "date": "garbage" }), "2026-11-17T09:00:00+00:00", tz, 0).as_deref(), Some("2026-11-17"));
        assert_eq!(log_day_key(&json!({ "unknownDate": true }), "2026-11-17T09:00:00+00:00", tz, 0), None);
        // 09:00 UTC is 01:00 there: with the day starting at 4 it is still the 16th.
        assert_eq!(log_day_key(&json!({}), "2026-11-17T09:00:00+00:00", tz, 4).as_deref(), Some("2026-11-16"));
    }

    #[test]
    fn day_key_follows_the_users_timezone_not_the_machine() {
        // 22:30 in Buenos Aires is already the next day in UTC.
        let instant = at("2026-08-13T01:30:00Z");
        assert_eq!(day_key(instant, parse_tz("America/Buenos_Aires"), 0), "2026-08-12");
        assert_eq!(day_key(instant, parse_tz("UTC"), 0), "2026-08-13");
        assert_eq!(day_key(instant, parse_tz("Asia/Tokyo"), 0), "2026-08-13");
    }

    /// Golden values taken from the backend's own `getUserDayKey` (Intl with
    /// `timeZone`) — if this drifts, the reminder fires on the wrong day.
    #[test]
    fn day_keys_match_the_backends_intl_output() {
        let cases = [
            ("2026-08-13T01:30:00Z", "UTC", "2026-08-13"),
            ("2026-08-13T01:30:00Z", "America/Buenos_Aires", "2026-08-12"),
            ("2026-08-13T01:30:00Z", "America/Santiago", "2026-08-12"),
            ("2026-08-12T20:00:00Z", "Asia/Tokyo", "2026-08-13"),
            ("2026-08-12T20:00:00Z", "Asia/Kolkata", "2026-08-13"),
            ("2026-08-12T20:00:00Z", "Pacific/Auckland", "2026-08-13"),
            ("2026-01-01T18:45:00Z", "Asia/Kolkata", "2026-01-02"),
            ("2026-01-01T18:45:00Z", "America/Santiago", "2026-01-01"),
        ];
        for (iso, tz, expected) in cases {
            assert_eq!(day_key(at(iso), parse_tz(tz), 0), expected, "{iso} in {tz}");
        }
    }

    #[test]
    fn unknown_timezone_falls_back_to_utc() {
        assert_eq!(parse_tz("Mars/Olympus"), UTC);
        assert_eq!(parse_tz(""), UTC);
    }

    #[test]
    fn last_streak_date_is_read_as_a_utc_anchor() {
        // The backend stores UTC midnight of the day key; reading it in the
        // user's timezone would slide it to the day before.
        assert_eq!(
            day_key_from_anchor("2026-08-12T00:00:00.000Z").as_deref(),
            Some("2026-08-12")
        );
        assert_eq!(day_key_from_anchor("2026-08-12").as_deref(), Some("2026-08-12"));
        assert_eq!(day_key_from_anchor("nonsense"), None);
    }

    #[test]
    fn at_risk_needs_a_running_streak_and_an_empty_day() {
        let now = at("2026-08-12T20:00:00Z");
        let body = |streak: i64, last: &str| {
            json!({ "valid": true, "user": {
                "stats": { "currentStreak": streak, "lastStreakDate": last },
                "settings": { "timezone": "UTC" }
            }})
        };

        let logged_today = status_from_verify(&body(7, "2026-08-12T00:00:00.000Z"), now);
        assert!(!logged_today.at_risk);

        let logged_yesterday = status_from_verify(&body(7, "2026-08-11T00:00:00.000Z"), now);
        assert!(logged_yesterday.at_risk);
        assert_eq!(logged_yesterday.current_streak, 7);

        let no_streak = status_from_verify(&body(0, "2026-08-01T00:00:00.000Z"), now);
        assert!(!no_streak.at_risk);
    }

    #[test]
    fn missing_timezone_is_utc_like_the_backend() {
        let now = at("2026-08-12T20:00:00Z");
        let status = status_from_verify(
            &json!({ "user": { "stats": { "currentStreak": 3 } } }),
            now,
        );
        assert_eq!(status.timezone, "UTC");
        assert!(status.at_risk);
        assert_eq!(status.last_day_key, None);
    }

    #[test]
    fn the_window_is_measured_against_the_users_midnight() {
        let now = at("2026-08-12T20:00:00Z");
        // 20:00 UTC leaves 4 h, but it is only 16:00 in New York, so 8 h there.
        assert_eq!(minutes_to_day_end(now, parse_tz("UTC"), 0), 240);
        assert_eq!(minutes_to_day_end(now, parse_tz("America/New_York"), 0), 480);

        assert!(!in_risk_window(240, 3));
        assert!(in_risk_window(179, 3));
        assert!(in_risk_window(0, 3));
    }

    #[test]
    fn a_deleted_local_midnight_still_yields_a_day_end() {
        // Chile skips 00:00 on the spring-forward night: the day starts at 01:00.
        let now = at("2026-09-06T02:00:00Z"); // 2026-09-05 23:00 in Santiago
        let minutes = minutes_to_day_end(now, parse_tz("America/Santiago"), 0);
        assert!(minutes > 0 && minutes <= 120, "got {minutes}");
    }

    #[test]
    fn the_fixed_hour_only_fires_inside_its_grace_period() {
        let tz = parse_tz("UTC");
        assert!(fixed_time_hit(at("2026-08-12T21:00:00Z"), tz, 0, "21:00"));
        assert!(fixed_time_hit(at("2026-08-12T21:09:00Z"), tz, 0, "21:00"));
        // Opening the app an hour late must not fire the missed reminder.
        assert!(!fixed_time_hit(at("2026-08-12T22:00:00Z"), tz, 0, "21:00"));
        assert!(!fixed_time_hit(at("2026-08-12T20:59:00Z"), tz, 0, "21:00"));
        assert!(!fixed_time_hit(at("2026-08-12T21:00:00Z"), tz, 0, ""));
        assert!(!fixed_time_hit(at("2026-08-12T21:00:00Z"), tz, 0, "25:00"));
    }

    /// Golden values from the backend's `getUserDayKey` with a day start hour.
    /// The minutes are how long until that function's answer changes, found by
    /// asking it minute by minute.
    #[test]
    fn the_shifted_day_matches_the_backend_through_clock_changes() {
        let cases = [
            ("2026-03-10T03:59:00Z", "UTC", 4, "2026-03-09", 1),
            ("2026-03-10T04:00:00Z", "UTC", 4, "2026-03-10", 1440),
            ("2026-03-09T17:00:00Z", "Asia/Tokyo", 5, "2026-03-09", 180),
            ("2026-08-12T20:00:00Z", "Asia/Kolkata", 3, "2026-08-12", 90),
            ("2026-01-01T02:00:00Z", "UTC", 12, "2025-12-31", 600),
            // New York springs forward: the new day starts at 05:00 wall clock…
            ("2026-03-08T07:30:00Z", "America/New_York", 4, "2026-03-07", 90),
            ("2026-03-08T08:30:00Z", "America/New_York", 4, "2026-03-07", 30),
            ("2026-03-08T08:59:00Z", "America/New_York", 4, "2026-03-07", 1),
            ("2026-03-08T09:00:00Z", "America/New_York", 4, "2026-03-08", 1380),
            // …and when it falls back, at 03:00.
            ("2026-11-01T07:30:00Z", "America/New_York", 4, "2026-10-31", 30),
            ("2026-11-01T08:30:00Z", "America/New_York", 4, "2026-11-01", 1470),
            ("2026-11-01T08:59:00Z", "America/New_York", 4, "2026-11-01", 1441),
            ("2026-11-01T09:00:00Z", "America/New_York", 4, "2026-11-01", 1440),
            ("2026-03-29T01:30:00Z", "Europe/Madrid", 3, "2026-03-28", 30),
            ("2026-03-29T02:00:00Z", "Europe/Madrid", 3, "2026-03-29", 1380),
            ("2026-10-25T01:30:00Z", "Europe/Madrid", 3, "2026-10-25", 1470),
            ("2026-10-25T02:00:00Z", "Europe/Madrid", 3, "2026-10-25", 1440),
            // Santiago skips midnight itself.
            ("2026-09-06T02:00:00Z", "America/Santiago", 0, "2026-09-05", 120),
            ("2026-09-06T02:00:00Z", "America/Santiago", 4, "2026-09-05", 360),
            ("2026-09-06T05:00:00Z", "America/Santiago", 4, "2026-09-05", 180),
            ("2026-04-05T02:30:00Z", "America/Santiago", 4, "2026-04-04", 330),
        ];
        for (iso, name, hour, day, minutes) in cases {
            let tz = parse_tz(name);
            assert_eq!(day_key(at(iso), tz, hour), day, "day of {iso} in {name} from {hour}");
            assert_eq!(minutes_to_day_end(at(iso), tz, hour), minutes, "end of {iso} in {name} from {hour}");
        }
    }

    /// Same answers as the backend's `resolveDayStartHour`.
    #[test]
    fn the_day_start_hour_is_resolved_like_the_backend() {
        assert_eq!(resolve_day_start_hour(None), 0);
        let cases = [
            (json!(null), 0),
            (json!(-3), 0),
            (json!(30), 12),
            (json!(13), 12),
            (json!(12), 12),
            (json!(2.5), 0),
            (json!("4"), 0),
            (json!(4), 4),
            (json!(4.0), 4),
        ];
        for (value, expected) in cases {
            assert_eq!(resolve_day_start_hour(Some(&value)), expected, "{value}");
        }
    }

    #[test]
    fn the_status_follows_the_day_start_hour() {
        // 02:00 on the 13th in UTC, with the day starting at 4: still the 12th.
        let now = at("2026-08-13T02:00:00Z");
        let body = |last: &str| {
            json!({ "user": {
                "stats": { "currentStreak": 7, "lastStreakDate": last },
                "settings": { "timezone": "UTC", "dayStartHour": 4 }
            }})
        };

        let logged = status_from_verify(&body("2026-08-12T00:00:00.000Z"), now);
        assert_eq!((logged.today_key.as_str(), logged.day_start_hour), ("2026-08-12", 4));
        // The anchor is a day key already: it is not shifted again.
        assert_eq!(logged.last_day_key.as_deref(), Some("2026-08-12"));
        assert!(!logged.at_risk);
        assert_eq!(logged.minutes_left, 120);

        let pending = status_from_verify(&body("2026-08-11T00:00:00.000Z"), now);
        assert!(pending.at_risk);
        assert!(in_risk_window(pending.minutes_left, 3));
    }

    #[test]
    fn today_summary_starts_at_the_day_start_hour() {
        // 02:00 on the 13th, day starting at 4: "today" began on the 12th at 04:00.
        let now = at("2026-08-13T02:00:00Z");
        let rows = vec![
            row(json!({ "chars": 1, "date": "2026-08-12T03:59:00Z" }), "2026-08-12T03:59:00+00:00"),
            row(json!({ "chars": 20, "date": "2026-08-12T04:00:00Z" }), "2026-08-12T04:00:00+00:00"),
            row(json!({ "chars": 300 }), "2026-08-13T01:00:00+00:00"),
        ];
        let summary = summarize_today(&rows, now, UTC, 4);
        assert_eq!((summary.day.as_str(), summary.logs, summary.chars), ("2026-08-12", 2, 320));
    }

    #[test]
    fn the_fixed_hour_is_wall_clock_and_stops_at_the_end_of_the_users_day() {
        let tz = parse_tz("UTC");
        // The day start hour does not move the time the user typed.
        assert!(fixed_time_hit(at("2026-08-12T21:00:00Z"), tz, 4, "21:00"));
        assert!(!fixed_time_hit(at("2026-08-13T01:00:00Z"), tz, 4, "21:00"));
        // 03:55 belongs to the day that ends at 04:00, and so does its grace.
        assert!(fixed_time_hit(at("2026-08-13T03:59:59Z"), tz, 4, "03:55"));
        assert!(!fixed_time_hit(at("2026-08-13T04:00:00Z"), tz, 4, "03:55"));
        // A time on the boundary belongs to the new day.
        assert!(fixed_time_hit(at("2026-08-13T04:00:30Z"), tz, 4, "04:00"));
    }
}
