//! Which Jiten deck a NihongoTracker media is.
//!
//! NihongoTracker already matches its media to Jiten (`services/jiten.ts` in
//! the backend, with a manual `jitenDeckId` override), and `GET /api/media/…`
//! returns the result. That answer wins; Jiten's own `by-link-id` lookup, with
//! the same link types the backend uses, is the fallback.

use serde_json::Value;
use tauri::{AppHandle, Manager};

use super::client::{JitenClient, JitenError};
use crate::state::AppState;

/// Jiten's `LinkType` and the id it stores at the end of the link, for a
/// NihongoTracker log type and `mediaId`. Same table as the backend's
/// `JitenLinkTypeByMediaType`.
pub fn link_for(media_type: &str, media_id: &str) -> Option<(u8, String)> {
    match media_type {
        "vn" => media_id.starts_with('v').then(|| (2, media_id.to_string())),
        "anime" | "manga" | "reading" | "movie" | "light novel" | "light-novel" | "tv show" => {
            media_id.chars().all(|c| c.is_ascii_digit()).then(|| (4, media_id.to_string()))
        }
        "book" => media_id.strip_prefix("gbooks-").map(|id| (6, id.to_string())),
        _ => None,
    }
}

/// The deck in a NihongoTracker media document: the manual override first.
pub fn deck_in_media(media: &Value) -> Option<i64> {
    media
        .get("jitenDeckId")
        .and_then(Value::as_i64)
        .or_else(|| media.pointer("/jiten/mainDeck/deckId").and_then(Value::as_i64))
        .filter(|id| *id > 0)
}

/// `Ok(None)` when the media has no deck on Jiten.
pub async fn deck_for(
    app: &AppHandle,
    client: &JitenClient,
    media_type: &str,
    media_id: &str,
) -> Result<Option<i64>, JitenError> {
    let state = app.state::<AppState>();
    let key = format!("{media_type}:{media_id}");
    if let Some(cached) = state.db.jiten_cached_deck(&key) {
        return Ok(cached);
    }

    let nt = state.client().await;
    let from_nt = nt
        .media_detail(crate::api::search_type_for(media_type), media_id)
        .await
        .ok()
        .as_ref()
        .and_then(deck_in_media);

    let deck = match from_nt {
        Some(deck) => Some(deck),
        None => match link_for(media_type, media_id) {
            Some((link_type, id)) => client
                .deck_ids_by_link(link_type, &id)
                .await?
                .as_array()
                .and_then(|ids| ids.iter().find_map(Value::as_i64)),
            None => None,
        },
    };
    let _ = state.db.jiten_store_deck(&key, deck);
    Ok(deck)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn maps_media_ids_to_jiten_links() {
        assert_eq!(link_for("vn", "v17"), Some((2, "v17".into())));
        assert_eq!(link_for("anime", "21"), Some((4, "21".into())));
        assert_eq!(link_for("manga", "manga:abc"), None);
        assert_eq!(link_for("book", "gbooks-XyZ"), Some((6, "XyZ".into())));
        assert_eq!(link_for("game", "igdb-1"), None);
    }

    #[test]
    fn the_manual_override_wins() {
        let media = json!({ "jitenDeckId": 9, "jiten": { "mainDeck": { "deckId": 3 } } });
        assert_eq!(deck_in_media(&media), Some(9));
        assert_eq!(deck_in_media(&json!({ "jiten": { "mainDeck": { "deckId": 3 } } })), Some(3));
        assert_eq!(deck_in_media(&json!({ "jiten": null })), None);
    }
}
