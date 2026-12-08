//! Logs NihongoTracker accepted, mirrored to the user's Jiten media list.
//!
//! Jiten has no per-session log. What it has is a media list per deck: one
//! in-progress entry with a running `charactersRead`, the deck's status and,
//! for series, how many units (episodes, volumes) are done. So a log here
//! becomes: its characters added to the in-progress entry (opened if there is
//! none), the deck marked Ongoing, and the episode raised when it is known.
//!
//! The PUT replaces the count, so it is not idempotent by itself: the target
//! is stored in `jiten_outbox.target_chars` before sending it, and a retry
//! that finds the entry already at that count takes the step as done.
//!
//! Rows wait in their own table and loop: a Jiten outage never holds up the
//! NihongoTracker outbox, and the Queue screen never sees them.

use std::time::Duration;

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use super::client::{JitenClient, JitenError};
use crate::state::AppState;

/// `MediaListEntryHelper.MaxCharactersRead` on Jiten.
const MAX_CHARS: i64 = 100_000_000;

// DeckStatus on Jiten.
const STATUS_NONE: i64 = 0;
const STATUS_PLANNING: i64 = 1;
const STATUS_ONGOING: i64 = 2;
const STATUS_COMPLETED: i64 = 3;
const STATUS_DROPPED: i64 = 4;
const STATUS_PAUSED: i64 = 5;
const DECK_STATUS: &[&str] = &["none", "planning", "ongoing", "completed", "dropped", "paused"];
const ENTRY_STATE: &[&str] = &["inprogress", "completed", "dropped"];

/// What a log says that Jiten cares about.
#[derive(Debug, Clone, PartialEq)]
pub struct LogFacts {
    pub media_type: String,
    pub media_id: String,
    pub chars: i64,
    /// `YYYY-MM-DD`, the log's local day.
    pub date: String,
    /// Episode (or volume) number, when the log knows it.
    pub unit: Option<i64>,
}

/// The parts of `GET user/media-list/entries/{deck}` the mirror reads.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ListState {
    pub status: i64,
    /// `(entry id, charactersRead)` of the in-progress entry.
    pub in_progress: Option<(i64, i64)>,
    pub completed_units: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Progress {
    Nothing,
    /// The count already is what this log set it to (a retry).
    AlreadyDone,
    Open { chars: i64 },
    Set { entry_id: i64, chars: i64 },
}

#[derive(Debug, Clone, PartialEq)]
pub enum FollowUp {
    Status(i64),
    Units(i64),
}

/// An enum Jiten may send as its number or as its (camelCase) name.
fn enum_value(value: Option<&Value>, names: &[&str]) -> Option<i64> {
    let value = value?;
    value.as_i64().or_else(|| {
        let name = value.as_str()?.to_ascii_lowercase().replace(['_', '-'], "");
        names.iter().position(|n| *n == name).map(|i| i as i64)
    })
}

/// The hint `confirm_pending` keeps from `_detected` before dropping it.
pub fn unit_hint(payload: &Value) -> Option<i64> {
    if let Some(unit) = payload.pointer("/_jiten/unit").and_then(Value::as_i64) {
        return Some(unit).filter(|u| *u > 0);
    }
    if payload.get("type").and_then(Value::as_str) != Some("anime") {
        return None;
    }
    let detected = payload.get("_detected")?;
    let listed = detected.get("episodes").and_then(Value::as_array).and_then(|list| list.iter().filter_map(Value::as_i64).max());
    listed.or_else(|| detected.get("episode").and_then(Value::as_i64)).filter(|u| *u > 0)
}

pub fn facts(payload: &Value) -> Option<LogFacts> {
    let media_id = payload.get("mediaId").and_then(Value::as_str).filter(|id| !id.trim().is_empty())?;
    let media_type = payload.get("type").and_then(Value::as_str)?;
    let date = payload
        .get("date")
        .and_then(Value::as_str)
        .and_then(|d| chrono::DateTime::parse_from_rfc3339(d).ok())
        .map(|d| d.with_timezone(&chrono::Local).date_naive())
        .unwrap_or_else(|| chrono::Local::now().date_naive());
    Some(LogFacts {
        media_type: media_type.to_string(),
        media_id: media_id.to_string(),
        chars: payload.get("chars").and_then(Value::as_i64).unwrap_or(0).max(0),
        date: date.format("%Y-%m-%d").to_string(),
        unit: unit_hint(payload),
    })
}

pub fn list_state(value: &Value) -> ListState {
    let in_progress = value
        .get("entries")
        .and_then(Value::as_array)
        .and_then(|entries| {
            entries.iter().find(|e| enum_value(e.get("state"), ENTRY_STATE) == Some(0))
        })
        .and_then(|e| Some((e.get("id")?.as_i64()?, e.get("charactersRead").and_then(Value::as_i64).unwrap_or(0))))
        .or_else(|| {
            let summary = value.get("summary")?;
            (enum_value(summary.get("state"), ENTRY_STATE) == Some(0)).then_some(())?;
            Some((summary.get("entryId")?.as_i64()?, summary.get("charactersRead").and_then(Value::as_i64).unwrap_or(0)))
        });
    ListState {
        status: enum_value(value.get("status"), DECK_STATUS).unwrap_or(STATUS_NONE),
        in_progress,
        completed_units: value.pointer("/summary/completedUnits").and_then(Value::as_i64).unwrap_or(0),
    }
}

/// What to do with the characters. `stored` is the target a previous try wrote.
pub fn progress(list: &ListState, facts: &LogFacts, stored: Option<i64>) -> Progress {
    if facts.chars <= 0 {
        return Progress::Nothing;
    }
    match list.in_progress {
        Some((_, current)) if stored == Some(current) => Progress::AlreadyDone,
        Some((entry_id, current)) => Progress::Set { entry_id, chars: (current + facts.chars).min(MAX_CHARS) },
        // A finished or dropped title with no pass open: reading it again is
        // ambiguous (a reread? a late log?), so no new pass is opened for it.
        None if matches!(list.status, STATUS_COMPLETED | STATUS_DROPPED) => Progress::Nothing,
        None => Progress::Open { chars: facts.chars.min(MAX_CHARS) },
    }
}

/// Status and units, read after the characters went in. Never lowers a status.
pub fn follow_up(list: &ListState, facts: &LogFacts) -> Vec<FollowUp> {
    let mut steps = Vec::new();
    if matches!(list.status, STATUS_NONE | STATUS_PLANNING | STATUS_PAUSED) {
        steps.push(FollowUp::Status(STATUS_ONGOING));
    }
    if let Some(unit) = facts.unit {
        if unit > list.completed_units && list.status != STATUS_COMPLETED {
            steps.push(FollowUp::Units(unit));
        }
    }
    steps
}

/// Queue a log NihongoTracker just accepted, when mirroring is on.
pub async fn enqueue(app: &AppHandle, outbox_id: &str, payload: &str) {
    let state = app.state::<AppState>();
    let settings = state.settings_snapshot().await;
    if !settings.jiten_enabled || !settings.jiten_mirror_logs || state.db.jiten_key().is_none() {
        return;
    }
    let Ok(value) = serde_json::from_str::<Value>(payload) else { return };
    if facts(&value).is_none() {
        return;
    }
    if state.db.jiten_enqueue(outbox_id, payload).is_ok() {
        state.jiten.mirror_wake.notify_one();
    }
}

/// `done` or `skipped`.
async fn deliver(app: &AppHandle, client: &JitenClient, row: &super::store::MirrorRow) -> Result<&'static str, JitenError> {
    let state = app.state::<AppState>();
    let Some(facts) = serde_json::from_str::<Value>(&row.payload).ok().as_ref().and_then(facts) else {
        return Ok("skipped");
    };
    let Some(deck) = super::deck::deck_for(app, client, &facts.media_type, &facts.media_id).await? else {
        return Ok("skipped");
    };

    let mut list = list_state(&client.media_list_entries(deck).await?);
    let wrote = match progress(&list, &facts, row.target_chars) {
        Progress::Open { chars } => {
            let _ = state.db.jiten_set_target(&row.id, Some(chars));
            client.add_media_list_entry(deck, &facts.date, chars).await?;
            true
        }
        Progress::Set { entry_id, chars } => {
            let _ = state.db.jiten_set_target(&row.id, Some(chars));
            client.set_entry_characters(deck, entry_id, chars).await?;
            true
        }
        Progress::Nothing | Progress::AlreadyDone => false,
    };
    if wrote {
        // Opening a pass may already have moved the status.
        list = list_state(&client.media_list_entries(deck).await?);
    }
    for step in follow_up(&list, &facts) {
        match step {
            FollowUp::Status(status) => {
                client.set_deck_status(deck, status, &facts.date).await?;
            }
            // Units only exist on series; a single deck answers 400. Best effort.
            FollowUp::Units(units) => match client.set_completed_units(deck, units, &facts.date).await {
                Err(error) if !error.is_permanent() => return Err(error),
                Err(error) => log::info!("Jiten units for deck {deck}: {error}"),
                Ok(_) => {}
            },
        }
    }
    Ok("done")
}

/// Drain the mirror queue once. Stops at the first error worth retrying.
pub async fn flush(app: &AppHandle) {
    let state = app.state::<AppState>();
    let settings = state.settings_snapshot().await;
    if !settings.jiten_mirror_logs {
        return;
    }
    let Some(client) = super::client(app).await else { return };
    let _drain = state.jiten.mirror_flush.lock().await;
    let rows = state.db.jiten_queued(20).unwrap_or_default();
    if rows.is_empty() {
        return;
    }
    for row in rows {
        match deliver(app, &client, &row).await {
            Ok(status) => {
                let _ = state.db.jiten_mark(&row.id, status, None);
            }
            Err(error) => {
                super::note_error(app, &error);
                let permanent = !error.is_auth() && (error.is_permanent() || row.attempts >= 9);
                let _ = state.db.jiten_mark(&row.id, if permanent { "failed" } else { "queued" }, Some(&error.to_string()));
                if !permanent {
                    break;
                }
            }
        }
    }
    super::emit_status(app).await;
}

/// Background loop: every 30 s, or as soon as a log is queued or a key saved.
pub fn spawn(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut sweeps = 0u32;
        loop {
            flush(&app).await;
            sweeps = sweeps.wrapping_add(1);
            if sweeps % 120 == 1 {
                let _ = app.state::<AppState>().db.jiten_prune();
            }
            let state = app.state::<AppState>();
            let wake = state.jiten.mirror_wake.notified();
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(30)) => {}
                _ = wake => {}
            }
        }
    });
}

/// `confirm_pending` drops `_detected`; the episode Jiten wants survives as `_jiten`.
pub fn keep_hint(payload: &mut Value) {
    if let Some(unit) = unit_hint(payload) {
        payload["_jiten"] = json!({ "unit": unit });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log(chars: i64) -> LogFacts {
        LogFacts { media_type: "vn".into(), media_id: "v17".into(), chars, date: "2026-12-03".into(), unit: None }
    }

    #[test]
    fn reads_a_log() {
        let payload = json!({
            "type": "anime", "mediaId": "21", "episodes": 2, "date": "2026-12-03T10:00:00Z",
            "_detected": { "episode": 5, "episodes": [5, 6] },
        });
        let facts = facts(&payload).unwrap();
        assert_eq!(facts.unit, Some(6));
        assert_eq!(facts.chars, 0);
        assert!(super::facts(&json!({ "type": "vn", "chars": 10 })).is_none());
    }

    #[test]
    fn keeps_the_episode_once_detected_is_gone() {
        let mut payload = json!({ "type": "anime", "_detected": { "episode": 3 } });
        keep_hint(&mut payload);
        payload.as_object_mut().unwrap().remove("_detected");
        assert_eq!(unit_hint(&payload), Some(3));
    }

    #[test]
    fn reads_the_media_list_by_number_or_name() {
        let list = list_state(&json!({
            "status": "ongoing",
            "summary": { "completedUnits": 4 },
            "entries": [
                { "id": 1, "state": 1, "charactersRead": 50 },
                { "id": 2, "state": "inProgress", "charactersRead": 120 },
            ],
        }));
        assert_eq!(list, ListState { status: STATUS_ONGOING, in_progress: Some((2, 120)), completed_units: 4 });
        assert_eq!(list_state(&json!({ "status": null, "entries": [] })), ListState::default());
    }

    #[test]
    fn adds_to_the_pass_in_progress() {
        let list = ListState { status: STATUS_ONGOING, in_progress: Some((7, 1000)), completed_units: 0 };
        assert_eq!(progress(&list, &log(250), None), Progress::Set { entry_id: 7, chars: 1250 });
    }

    #[test]
    fn opens_a_pass_when_there_is_none() {
        assert_eq!(progress(&ListState::default(), &log(250), None), Progress::Open { chars: 250 });
    }

    #[test]
    fn a_retry_after_a_lost_answer_adds_nothing() {
        let list = ListState { status: STATUS_ONGOING, in_progress: Some((7, 1250)), completed_units: 0 };
        assert_eq!(progress(&list, &log(250), Some(1250)), Progress::AlreadyDone);
        // The POST went through but its answer was lost.
        let opened = ListState { status: STATUS_ONGOING, in_progress: Some((8, 250)), completed_units: 0 };
        assert_eq!(progress(&opened, &log(250), Some(250)), Progress::AlreadyDone);
    }

    #[test]
    fn never_reopens_a_finished_title() {
        let done = ListState { status: STATUS_COMPLETED, in_progress: None, completed_units: 0 };
        assert_eq!(progress(&done, &log(250), None), Progress::Nothing);
        assert!(follow_up(&done, &log(250)).is_empty());
    }

    #[test]
    fn logs_without_characters_only_move_the_status() {
        assert_eq!(progress(&ListState::default(), &log(0), None), Progress::Nothing);
        assert_eq!(follow_up(&ListState::default(), &log(0)), vec![FollowUp::Status(STATUS_ONGOING)]);
    }

    #[test]
    fn raises_units_only_upwards() {
        let mut facts = log(0);
        facts.unit = Some(5);
        let list = ListState { status: STATUS_ONGOING, in_progress: None, completed_units: 4 };
        assert_eq!(follow_up(&list, &facts), vec![FollowUp::Units(5)]);
        let ahead = ListState { completed_units: 9, ..list };
        assert!(follow_up(&ahead, &facts).is_empty());
    }
}
