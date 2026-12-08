//! Thin client over the Jiten API (`https://api.jiten.moe/api`).
//!
//! Authenticates with `X-Api-Key` (Jiten's "Smart" scheme in `Program.cs`
//! also takes `Authorization: ApiKey …`). Every call is made from Rust: the
//! key never reaches a webview, and Jiten's CORS would not let one call it.

use std::time::Duration;

use once_cell::sync::Lazy;
use serde_json::{json, Value};

static HTTP: Lazy<reqwest::Client> = Lazy::new(|| {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent(concat!("NihongoTrackerCompanion/", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("reqwest client")
});

#[derive(Debug, thiserror::Error)]
pub enum JitenError {
    #[error("network error: {0}")]
    Network(String),
    #[error("{message}")]
    Http {
        status: u16,
        message: String,
        /// Seconds from `Retry-After` on a 429.
        retry_after: Option<u64>,
    },
    #[error("jiten-not-configured")]
    NotConfigured,
}

impl JitenError {
    /// Retrying will never help for these.
    pub fn is_permanent(&self) -> bool {
        match self {
            JitenError::Http { status, .. } => (400..500).contains(status) && *status != 408 && *status != 429,
            JitenError::NotConfigured | JitenError::Network(_) => false,
        }
    }

    /// The key was refused: stop using it until the user enters another one.
    pub fn is_auth(&self) -> bool {
        matches!(self, JitenError::Http { status: 401 | 403, .. })
    }
}

pub type Result<T> = std::result::Result<T, JitenError>;

#[derive(Clone)]
pub struct JitenClient {
    root: String,
    key: String,
}

impl JitenClient {
    pub fn new(root: &str, key: &str) -> Result<Self> {
        if key.trim().is_empty() {
            return Err(JitenError::NotConfigured);
        }
        Ok(Self { root: root.trim_end_matches('/').to_string(), key: key.trim().to_string() })
    }

    fn url(&self, path: &str) -> String {
        format!("{}/{}", self.root, path.trim_start_matches('/'))
    }

    fn get(&self, path: &str) -> reqwest::RequestBuilder {
        HTTP.get(self.url(path)).header("X-Api-Key", &self.key).header("Accept", "application/json")
    }

    fn post(&self, path: &str, body: Option<Value>) -> reqwest::RequestBuilder {
        let req = HTTP.post(self.url(path)).header("X-Api-Key", &self.key).header("Accept", "application/json");
        match body {
            Some(body) => req.json(&body),
            // ASP.NET answers 415 to a POST without a content type.
            None => req.header("Content-Type", "application/json").body("{}"),
        }
    }

    fn put(&self, path: &str, body: Value) -> reqwest::RequestBuilder {
        HTTP.put(self.url(path)).header("X-Api-Key", &self.key).json(&body)
    }

    async fn send(&self, req: reqwest::RequestBuilder) -> Result<Value> {
        let res = req.send().await.map_err(|e| JitenError::Network(e.to_string()))?;
        let status = res.status();
        let retry_after = res
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<u64>().ok());
        let body = res.text().await.unwrap_or_default();
        if status.is_success() {
            if body.trim().is_empty() {
                return Ok(Value::Null);
            }
            return Ok(serde_json::from_str(&body).unwrap_or(Value::String(body)));
        }
        Err(JitenError::Http { status: status.as_u16(), message: error_message(&body, status.as_u16()), retry_after })
    }

    // ── account ────────────────────────────────────────────────────────

    /// Checks the key: a per-user endpoint, so a bad key is a 401 and not an
    /// anonymous answer.
    pub async fn verify(&self) -> Result<()> {
        self.send(self.get("user/vocabulary/known-ids/amount")).await.map(|_| ())
    }

    // ── reader ─────────────────────────────────────────────────────────

    pub async fn parse(&self, texts: &[String]) -> Result<Value> {
        self.send(self.post("reader/parse", Some(json!({ "text": texts })))).await
    }

    pub async fn reader_version(&self) -> Result<Value> {
        self.send(self.get("reader/version")).await
    }

    /// Known state of each `[wordId, readingIndex]`, in order.
    pub async fn lookup_vocabulary(&self, words: &[(i64, i64)]) -> Result<Value> {
        let words: Vec<[i64; 2]> = words.iter().map(|(w, r)| [*w, *r]).collect();
        self.send(self.post("reader/lookup-vocabulary", Some(json!({ "words": words })))).await
    }

    pub async fn review(&self, word_id: i64, reading_index: i64, rating: u8) -> Result<()> {
        let body = json!({
            "wordId": word_id,
            "readingIndex": reading_index,
            "rating": rating,
            // Lets Jiten recognise a retry after a lost response.
            "clientRequestId": uuid::Uuid::new_v4().to_string(),
        });
        self.send(self.post("srs/review", Some(body))).await.map(|_| ())
    }

    /// `state`: `neverForget-add`, `neverForget-remove`, `blacklist-add`, `blacklist-remove`.
    pub async fn set_vocabulary_state(&self, word_id: i64, reading_index: i64, state: &str) -> Result<()> {
        let body = json!({ "wordId": word_id, "readingIndex": reading_index, "state": state });
        self.send(self.post("srs/set-vocabulary-state", Some(body))).await.map(|_| ())
    }

    pub async fn study_decks(&self) -> Result<Value> {
        self.send(self.post("srs/reader-study-decks", None)).await
    }

    pub async fn add_deck_word(
        &self,
        deck_id: i64,
        word_id: i64,
        reading_index: i64,
        sentence: Option<&str>,
        source: Option<&str>,
    ) -> Result<()> {
        let body = json!({
            "wordId": word_id,
            "readingIndex": reading_index,
            "occurrences": 1,
            "sentence": sentence.map(|s| clip(s, 150)),
            "source": source.map(|s| clip(s, 150)),
        });
        self.send(self.post(&format!("srs/study-decks/{deck_id}/words"), Some(body))).await.map(|_| ())
    }

    // ── media list ─────────────────────────────────────────────────────

    pub async fn deck_ids_by_link(&self, link_type: u8, id: &str) -> Result<Value> {
        let id: String = percent_encoding::utf8_percent_encode(id, percent_encoding::NON_ALPHANUMERIC).collect();
        self.send(self.get(&format!("media-deck/by-link-id/{link_type}/{id}"))).await
    }

    pub async fn media_list_entries(&self, deck_id: i64) -> Result<Value> {
        self.send(self.get(&format!("user/media-list/entries/{deck_id}"))).await
    }

    pub async fn add_media_list_entry(&self, deck_id: i64, started_on: &str, chars: i64) -> Result<Value> {
        let body = json!({ "state": 0, "startedOn": started_on, "charactersRead": chars });
        self.send(self.post(&format!("user/media-list/entries/{deck_id}"), Some(body))).await
    }

    pub async fn set_entry_characters(&self, deck_id: i64, entry_id: i64, chars: i64) -> Result<Value> {
        self.send(self.put(&format!("user/media-list/entries/{deck_id}/{entry_id}"), json!({ "charactersRead": chars })))
            .await
    }

    pub async fn set_completed_units(&self, deck_id: i64, completed: i64, date: &str) -> Result<Value> {
        let body = json!({ "completed": completed, "date": date });
        self.send(self.post(&format!("user/media-list/units/{deck_id}"), Some(body))).await
    }

    pub async fn set_deck_status(&self, deck_id: i64, status: i64, date: &str) -> Result<Value> {
        let body = json!({ "status": status, "date": date });
        self.send(self.post(&format!("user/deck-preferences/{deck_id}/status"), Some(body))).await
    }
}

/// What Jiten said went wrong: ASP.NET problem details, JitenReader's
/// `error_message`, a `message`, or the body itself when it is short text.
fn error_message(body: &str, status: u16) -> String {
    let parsed: Option<Value> = serde_json::from_str(body).ok();
    let from_json = parsed.as_ref().and_then(|v| {
        ["message", "error_message", "error", "detail", "title"]
            .iter()
            .find_map(|key| v.get(*key).and_then(Value::as_str).map(str::to_owned))
            .or_else(|| v.as_str().map(str::to_owned))
    });
    from_json
        .or_else(|| {
            let text = body.trim();
            (!text.is_empty() && text.len() <= 200 && !text.starts_with('<')).then(|| text.to_string())
        })
        .unwrap_or_else(|| format!("Jiten answered {status}"))
}

fn clip(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_error_in_any_of_its_shapes() {
        assert_eq!(error_message(r#"{"title":"Unauthorized"}"#, 401), "Unauthorized");
        assert_eq!(error_message(r#"{"error_message":"bad"}"#, 400), "bad");
        assert_eq!(error_message(r#""Text is too long""#, 400), "Text is too long");
        assert_eq!(error_message("Maximum number reached", 400), "Maximum number reached");
        assert_eq!(error_message("<html>", 502), "Jiten answered 502");
    }

    #[test]
    fn only_client_errors_are_permanent() {
        let http = |status| JitenError::Http { status, message: String::new(), retry_after: None };
        assert!(http(400).is_permanent());
        assert!(!http(429).is_permanent());
        assert!(!http(503).is_permanent());
        assert!(http(401).is_auth());
        assert!(!JitenError::Network("x".into()).is_permanent());
    }
}
