//! The people, places and things of a work: the characters of a visual novel,
//! from NihongoTracker (`GET /api/vn-routes/media/:mediaId`, which copies them
//! from VNDB), and the user's own notes, for any work. The frontend highlights
//! their names in the lines (`lib/nameMatch.ts`). The idea is kimochi's
//! (hamstu/kimochi, GPL-3.0); the code is ours.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::db::Db;

/// How long a VN's characters are kept before asking again.
const CACHE_SECS: i64 = 24 * 3600;
/// VNDB's "major spoiler": such a character is not shown at all.
const MAJOR_SPOILER: i64 = 2;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct VnCharacter {
    /// VNDB's id (`c478`).
    pub id: String,
    /// Romanised.
    pub name: String,
    /// In the original script (`朝武 芳乃`).
    pub original: Option<String>,
    pub image_url: Option<String>,
    /// The picture is suggestive or explicit: shown blurred, as adult covers are.
    pub adult_image: bool,
}

/// A visual novel's `mediaId` (`v17`), or `None` for any other work.
pub fn vn_id(content_id: &str) -> Option<&str> {
    let digits = content_id.strip_prefix('v')?;
    (!digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())).then_some(content_id)
}

/// The `characters` of NihongoTracker's answer, without major spoilers.
pub fn parse(body: &Value) -> Vec<VnCharacter> {
    let text = |value: &Value| value.as_str().map(str::trim).filter(|value| !value.is_empty()).map(str::to_string);
    body["characters"]
        .as_array()
        .map(|characters| {
            characters
                .iter()
                .filter(|item| item["spoiler"].as_i64().unwrap_or(0) < MAJOR_SPOILER)
                .filter_map(|item| {
                    Some(VnCharacter {
                        id: text(&item["characterId"])?,
                        name: text(&item["name"]).unwrap_or_default(),
                        original: text(&item["original"]),
                        image_url: text(&item["image"]),
                        adult_image: item["isAdultImage"].as_bool().unwrap_or(false),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum NotebookKind {
    Person,
    Place,
    Thing,
}

impl NotebookKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Person => "person",
            Self::Place => "place",
            Self::Thing => "thing",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "place" => Self::Place,
            "thing" => Self::Thing,
            _ => Self::Person,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct NotebookEntry {
    /// 0 for a new one.
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    pub content_id: String,
    pub kind: NotebookKind,
    pub name: String,
    pub reading: String,
    pub note: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct WorkCharacters {
    pub characters: Vec<VnCharacter>,
    pub notes: Vec<NotebookEntry>,
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or_default()
}

/// Characters and notes of `content_id`. NihongoTracker is asked only for a
/// visual novel whose copy is missing or older than a day; offline, the old copy.
pub async fn for_work(client: &crate::api::ApiClient, db: &Db, content_id: &str) -> WorkCharacters {
    let notes = db.notebook_entries(content_id).unwrap_or_default();
    let Some(vn) = vn_id(content_id) else {
        return WorkCharacters { characters: Vec::new(), notes };
    };
    let cached = db.vn_characters(vn).ok().flatten();
    let fresh = cached.as_ref().is_some_and(|(_, fetched_at)| now() - fetched_at < CACHE_SECS);
    let characters = if fresh {
        cached.map(|(characters, _)| characters).unwrap_or_default()
    } else {
        match client.vn_routes(vn).await {
            Ok(body) => {
                let characters = parse(&body);
                if let Err(error) = db.save_vn_characters(vn, &characters, now()) {
                    log::warn!("Could not cache the characters of {vn}: {error}");
                }
                characters
            }
            Err(error) => {
                log::info!("Characters of {vn} unavailable: {error}");
                cached.map(|(characters, _)| characters).unwrap_or_default()
            }
        }
    };
    WorkCharacters { characters, notes }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_visual_novels_have_characters() {
        assert_eq!(vn_id("v17"), Some("v17"));
        assert_eq!(vn_id("v"), None);
        assert_eq!(vn_id("21"), None);
        assert_eq!(vn_id("igdb-12"), None);
    }

    #[test]
    fn the_answer_becomes_characters_without_major_spoilers() {
        let body = json!({
            "routes": [],
            "characters": [
                { "characterId": "c1", "name": "Yoshino Tomotake", "original": "朝武 芳乃", "image": "https://t.vndb.org/ch/1.jpg",
                  "isAdultImage": false, "role": "main", "spoiler": 0 },
                { "characterId": "c2", "name": "Murasame", "original": "", "image": "https://t.vndb.org/ch/2.jpg", "isAdultImage": true, "spoiler": 1 },
                { "characterId": "c3", "name": "Hidden", "original": "秘密", "image": null, "spoiler": 2 },
                { "characterId": "c4", "name": "No picture", "original": null, "image": null },
                { "name": "No id" },
            ],
        });
        let characters = parse(&body);
        assert_eq!(characters.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["c1", "c2", "c4"]);
        assert_eq!(characters[0].original.as_deref(), Some("朝武 芳乃"));
        assert!(!characters[0].adult_image);
        assert_eq!(characters[1].original, None);
        assert!(characters[1].adult_image);
        assert_eq!(characters[2].image_url, None);
        assert!(parse(&json!({})).is_empty());
    }
}
