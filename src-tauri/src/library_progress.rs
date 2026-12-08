//! Time, status and dates of each work of the account, from its immersion
//! list (`GET /api/users/:username/immersionlist`). The library sorts and
//! labels its VN and game cards with them. The heatmap marks the days a work
//! of any type was started or finished, in the color of its type.
//!
//! The list leaves out private logs, as the web list does. The last answer
//! is kept in the KV store, so the library keeps its figures offline.

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const KV_KEY: &str = "library:progress";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct WorkProgress {
    pub media_id: String,
    pub media_type: String,
    /// `completed`, `in_progress`, `paused`, `dropped`, `planning`, or none.
    pub status: Option<String>,
    pub minutes: f64,
    /// ISO instants.
    pub first_log: Option<String>,
    pub last_log: Option<String>,
    pub completed_at: Option<String>,
    /// Romaji title, else the native or English one. Older copies lack the
    /// fields below, so they default.
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub image: Option<String>,
    /// The cover is adult: its VNDB image rating, else the work rating.
    #[serde(default)]
    pub adult: bool,
    #[serde(default)]
    pub chars: f64,
    #[serde(default)]
    pub episodes: f64,
    #[serde(default)]
    pub logs: u32,
}

/// The answer, and whether it is the copy kept from an earlier answer.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct LibraryProgress {
    pub works: Vec<WorkProgress>,
    pub cached: bool,
}

fn text(item: &Value, key: &str) -> Option<String> {
    item.get(key).and_then(Value::as_str).filter(|value| !value.is_empty()).map(str::to_string)
}

fn number(item: &Value, key: &str) -> f64 {
    item.get(key).and_then(Value::as_f64).unwrap_or(0.0).max(0.0)
}

fn title(item: &Value) -> Option<String> {
    let titles = item.get("title")?;
    ["contentTitleRomaji", "contentTitleNative", "contentTitleEnglish"].iter().find_map(|key| text(titles, key))
}

/// Reads the entries of every type in the list. Entries without an ID are
/// skipped. A legacy completion without a status counts as `completed`.
pub fn parse(list: &Value) -> Vec<WorkProgress> {
    let mut works = Vec::new();
    let Some(groups) = list.as_object() else { return works };
    for (kind, items) in groups {
        let Some(items) = items.as_array() else { continue };
        for item in items {
            let Some(media_id) = text(item, "contentId") else { continue };
            let status = text(item, "mediaStatus")
                .or_else(|| item.get("isCompleted").and_then(Value::as_bool).filter(|done| *done).map(|_| "completed".to_string()));
            works.push(WorkProgress {
                media_id,
                media_type: kind.clone(),
                status,
                minutes: number(item, "totalTime"),
                first_log: text(item, "firstLogDate"),
                last_log: text(item, "lastLogDate"),
                completed_at: text(item, "completedAt"),
                title: title(item),
                image: text(item, "contentImage"),
                adult: item
                    .get("isAdultImage")
                    .and_then(Value::as_bool)
                    .or_else(|| item.get("isAdult").and_then(Value::as_bool))
                    .unwrap_or(false),
                chars: number(item, "totalChars"),
                episodes: number(item, "totalEpisodes"),
                logs: item.get("logCount").and_then(Value::as_u64).unwrap_or(0).min(u64::from(u32::MAX)) as u32,
            });
        }
    }
    works
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_every_type() {
        let list = json!({
            "vn": [
                { "contentId": "v17", "totalTime": 125.5, "totalChars": 9000, "logCount": 3, "title": { "contentTitleNative": "千恋＊万花", "contentTitleRomaji": "Senren Banka" }, "contentImage": "https://t.vndb.org/cv/1.jpg", "isAdult": true, "isAdultImage": false, "mediaStatus": "in_progress", "firstLogDate": "2026-01-02T10:00:00.000Z", "lastLogDate": "2026-03-01T10:00:00.000Z" },
                { "contentId": "v2", "totalTime": 0, "isCompleted": true, "completedAt": "2025-12-24T00:00:00.000Z" },
                { "totalTime": 30 }
            ],
            "game": [{ "contentId": "g9", "mediaStatus": null, "totalTime": -4 }],
            "anime": [{ "contentId": "a1", "totalTime": 999 }]
        });
        let mut works = parse(&list);
        assert_eq!(works.len(), 4);
        assert_eq!(works.iter().find(|work| work.media_type == "anime").map(|work| work.minutes), Some(999.0));
        works.retain(|work| work.media_type != "anime");
        works.sort_by_key(|work| work.media_type != "vn");
        assert_eq!(works[0].status.as_deref(), Some("in_progress"));
        assert_eq!(works[0].minutes, 125.5);
        assert_eq!(works[0].title.as_deref(), Some("Senren Banka"));
        assert_eq!(works[0].image.as_deref(), Some("https://t.vndb.org/cv/1.jpg"));
        assert!(!works[0].adult);
        assert_eq!((works[0].chars, works[0].logs), (9000.0, 3));
        assert_eq!(works[0].first_log.as_deref(), Some("2026-01-02T10:00:00.000Z"));
        assert_eq!(works[1].status.as_deref(), Some("completed"));
        assert_eq!(works[1].completed_at.as_deref(), Some("2025-12-24T00:00:00.000Z"));
        assert_eq!(works[2].media_type, "game");
        assert_eq!(works[2].status, None);
        assert_eq!(works[2].minutes, 0.0);
    }

    #[test]
    fn an_unexpected_answer_gives_no_works() {
        assert!(parse(&json!([])).is_empty());
        assert!(parse(&json!({ "vn": "x" })).is_empty());
    }

    #[test]
    fn a_copy_from_before_the_new_fields_still_loads() {
        let old = r#"[{"mediaId":"v1","mediaType":"vn","status":null,"minutes":5,"firstLog":null,"lastLog":null,"completedAt":null}]"#;
        let works: Vec<WorkProgress> = serde_json::from_str(old).unwrap();
        assert_eq!(works[0].title, None);
        assert_eq!(works[0].logs, 0);
    }
}
