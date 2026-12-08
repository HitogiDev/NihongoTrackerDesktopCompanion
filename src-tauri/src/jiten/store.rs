//! The Jiten tables: mirror queue, deck matches and the parse cache.

use rusqlite::{params, OptionalExtension};

use crate::db::{now_iso, Db, Result};

const KEY: &str = "jiten:api_key";
/// Rows of `jiten_parse_cache` kept; the least recently used go first.
const PARSE_CACHE_ROWS: i64 = 20_000;

#[derive(Debug, Clone)]
pub struct MirrorRow {
    pub id: String,
    pub payload: String,
    pub attempts: i64,
    pub target_chars: Option<i64>,
}

impl Db {
    pub fn jiten_key(&self) -> Option<String> {
        self.get_kv(KEY).filter(|key| !key.trim().is_empty())
    }

    pub fn set_jiten_key(&self, key: Option<&str>) -> Result<()> {
        match key {
            Some(key) => self.set_kv(KEY, key.trim()),
            None => self.delete_kv(KEY),
        }
    }

    // ── mirror queue ───────────────────────────────────────────────────

    pub fn jiten_enqueue(&self, id: &str, payload: &str) -> Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT OR IGNORE INTO jiten_outbox (id, payload, created_at) VALUES (?1, ?2, ?3)",
                params![id, payload, now_iso()],
            )
            .map(|_| ())
        })
    }

    pub fn jiten_queued(&self, limit: i64) -> Result<Vec<MirrorRow>> {
        self.with(|c| {
            let mut stmt = c.prepare(
                "SELECT id, payload, attempts, target_chars FROM jiten_outbox
                 WHERE status = 'queued' ORDER BY created_at LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![limit], |r| {
                Ok(MirrorRow { id: r.get(0)?, payload: r.get(1)?, attempts: r.get(2)?, target_chars: r.get(3)? })
            })?;
            rows.collect()
        })
    }

    /// `done` | `skipped` | `failed` (permanent) | `queued` (try again).
    pub fn jiten_mark(&self, id: &str, status: &str, error: Option<&str>) -> Result<()> {
        let attempt = i64::from(status == "queued" || status == "failed");
        self.with(|c| {
            c.execute(
                "UPDATE jiten_outbox SET status = ?2, last_error = ?3, attempts = attempts + ?4 WHERE id = ?1",
                params![id, status, error, attempt],
            )
            .map(|_| ())
        })
    }

    pub fn jiten_set_target(&self, id: &str, target: Option<i64>) -> Result<()> {
        self.with(|c| {
            c.execute("UPDATE jiten_outbox SET target_chars = ?2 WHERE id = ?1", params![id, target]).map(|_| ())
        })
    }

    /// `(queued, failed)`.
    pub fn jiten_counts(&self) -> (i64, i64) {
        self.with(|c| {
            c.query_row(
                "SELECT COALESCE(SUM(status = 'queued'), 0), COALESCE(SUM(status = 'failed'), 0) FROM jiten_outbox",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
        })
        .unwrap_or((0, 0))
    }

    pub fn jiten_retry_failed(&self) -> Result<()> {
        self.with(|c| {
            c.execute(
                "UPDATE jiten_outbox SET status = 'queued', attempts = 0, last_error = NULL WHERE status = 'failed'",
                [],
            )
            .map(|_| ())
        })
    }

    /// Finished rows older than a week go.
    pub fn jiten_prune(&self) -> Result<()> {
        let cutoff = (chrono::Utc::now() - chrono::Duration::days(7)).to_rfc3339();
        self.with(|c| {
            c.execute(
                "DELETE FROM jiten_outbox WHERE status IN ('done', 'skipped') AND created_at < ?1",
                params![cutoff],
            )
            .map(|_| ())
        })
    }

    // ── deck matches ───────────────────────────────────────────────────

    /// `Some(deck)` when a match (or a known miss, `Some(None)`) is fresh.
    pub fn jiten_cached_deck(&self, media_key: &str) -> Option<Option<i64>> {
        let row: Option<(Option<i64>, String)> = self
            .with(|c| {
                c.query_row(
                    "SELECT deck_id, resolved_at FROM jiten_decks WHERE media_key = ?1",
                    params![media_key],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
            })
            .ok()
            .flatten();
        let (deck, at) = row?;
        let at = chrono::DateTime::parse_from_rfc3339(&at).ok()?;
        let age = chrono::Utc::now().signed_duration_since(at);
        let fresh = if deck.is_some() { age < chrono::Duration::days(30) } else { age < chrono::Duration::days(1) };
        fresh.then_some(deck)
    }

    pub fn jiten_store_deck(&self, media_key: &str, deck: Option<i64>) -> Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT INTO jiten_decks (media_key, deck_id, resolved_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(media_key) DO UPDATE SET deck_id = excluded.deck_id, resolved_at = excluded.resolved_at",
                params![media_key, deck, now_iso()],
            )
            .map(|_| ())
        })
    }

    // ── parse cache ────────────────────────────────────────────────────

    /// `(version, tokens, words)` for each hash found.
    pub fn jiten_cached_parses(&self, hashes: &[String]) -> Result<Vec<(String, String, String, String)>> {
        let now = chrono::Utc::now().timestamp();
        self.with(|c| {
            let mut found = Vec::new();
            let mut stmt = c.prepare_cached("SELECT version, tokens, words FROM jiten_parse_cache WHERE hash = ?1")?;
            let mut touch = c.prepare_cached("UPDATE jiten_parse_cache SET used_at = ?2 WHERE hash = ?1")?;
            for hash in hashes {
                let row: Option<(String, String, String)> =
                    stmt.query_row(params![hash], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
                if let Some((version, tokens, words)) = row {
                    touch.execute(params![hash, now])?;
                    found.push((hash.clone(), version, tokens, words));
                }
            }
            Ok(found)
        })
    }

    pub fn jiten_store_parses(&self, rows: &[(String, String, String, String)]) -> Result<()> {
        let now = chrono::Utc::now().timestamp();
        self.with(|c| {
            let mut stmt = c.prepare_cached(
                "INSERT INTO jiten_parse_cache (hash, version, tokens, words, used_at) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(hash) DO UPDATE SET version = excluded.version, tokens = excluded.tokens,
                   words = excluded.words, used_at = excluded.used_at",
            )?;
            for (hash, version, tokens, words) in rows {
                stmt.execute(params![hash, version, tokens, words, now])?;
            }
            c.execute(
                "DELETE FROM jiten_parse_cache WHERE hash IN (
                   SELECT hash FROM jiten_parse_cache ORDER BY used_at DESC LIMIT -1 OFFSET ?1)",
                params![PARSE_CACHE_ROWS],
            )?;
            Ok(())
        })
    }

    /// A new key or server: the cache was another account's word states.
    pub fn jiten_forget_account(&self) -> Result<()> {
        self.with(|c| c.execute_batch("DELETE FROM jiten_parse_cache; DELETE FROM jiten_decks;"))
    }
}
