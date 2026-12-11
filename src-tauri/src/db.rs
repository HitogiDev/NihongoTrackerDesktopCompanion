//! Local SQLite store: settings, VN registry, the offline outbox and the
//! texthooker line buffer. Everything the app needs to keep working with no
//! network, and to catch up once it comes back.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::config::Settings;

pub type Result<T> = std::result::Result<T, rusqlite::Error>;

pub struct Db {
    conn: Mutex<Connection>,
    /// `vn_apps` as the detector reads it on every tick. Filled and cleared
    /// only while `conn` is held (lock order: `conn`, then this), so a reader
    /// can never store a list older than the last write. Every write to the
    /// table goes through [`Db::writing_vn_apps`], which clears it.
    vn_apps: Mutex<Option<Arc<[VnApp]>>>,
    /// `(lines, chars)` per content id, kept in step by the line writes
    /// (write-through) so the tick does not re-aggregate a whole work every
    /// second. Same locking rule as `vn_apps`.
    text_totals: Mutex<HashMap<String, (i64, i64)>>,
    /// `text_state` rows as last read or written. Same locking rule.
    text_states: Mutex<HashMap<String, TextState>>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum ReaderMode {
    #[default]
    Integrated,
    Browser,
    Overlay,
}

impl ReaderMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::Integrated => "integrated",
            Self::Browser => "browser",
            Self::Overlay => "overlay",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct VnApp {
    /// Executable file name, lowercased. Primary key.
    pub exe: String,
    pub media_id: String,
    pub media_type: String,
    pub media_title: String,
    pub image: Option<String>,
    #[serde(default)]
    pub launch_path: Option<String>,
    #[serde(default)]
    pub hooker_path: Option<String>,
    /// Attach LunaHook directly to this registered game when it starts.
    #[serde(default)]
    pub native_hook_enabled: bool,
    /// Hook code selected for this executable, if the user chose one.
    #[serde(default)]
    pub native_hook_code: Option<String>,
    #[serde(default)]
    pub reader_mode: ReaderMode,
    pub enabled: bool,
    /// Use the work rating for games and VNs with no cached cover rating.
    #[serde(default)]
    pub is_adult: bool,
    /// Use the VN cover rating for Discord, including while offline.
    #[serde(default)]
    pub is_adult_image: Option<bool>,
    /// Chinese filter for this work's lines; `None` follows the global setting.
    #[serde(default)]
    pub filter_chinese: Option<bool>,
    /// How Play starts the game: `None` for a normal start, `le` for Locale
    /// Emulator or `ntlea` for NTLEA (see `launcher.rs`).
    #[serde(default)]
    pub launcher: Option<String>,
}

/// One entry of the Discord presence blacklist: a media contentId or an
/// executable the user never wants published.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct BlacklistEntry {
    /// contentId or executable, lowercased.
    pub key: String,
    /// `media` | `process`
    pub kind: String,
    /// What to call it in the settings list.
    pub label: String,
    /// `block` publishes nothing, `generic` publishes the generic presence.
    #[serde(default = "d_block")]
    pub mode: String,
}

fn d_block() -> String {
    "block".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutboxItem {
    pub id: String,
    /// `log` | `texthooker_lines` | `texthooker_timer` | `texthooker_history`
    pub kind: String,
    pub payload: String,
    pub created_at: String,
    pub attempts: i64,
    pub last_error: Option<String>,
    /// `queued` | `sent` | `failed`
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingLog {
    pub id: String,
    pub payload: String,
    pub created_at: String,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TextLine {
    pub id: String,
    pub content_id: String,
    pub text: String,
    pub chars: i64,
    pub created_at: String,
    pub synced: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct MinedSentence {
    pub id: String,
    pub line_id: String,
    pub content_id: String,
    pub text: String,
    pub media_title: Option<String>,
    pub created_at: String,
    pub anki_note_id: Option<i64>,
    pub screenshot_path: Option<String>,
}

/// One "log session" event, kept locally so the reader can show its history
/// with no network — the server has the same rows under `sessionHistory`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextHistoryEntry {
    pub id: String,
    #[serde(rename = "contentId")]
    pub content_id: String,
    #[serde(rename = "loggedAt")]
    pub logged_at: String,
    #[serde(rename = "charactersLogged")]
    pub chars: i64,
    #[serde(rename = "linesLogged")]
    pub lines: i64,
    #[serde(rename = "sessionSeconds")]
    pub seconds: i64,
    #[serde(rename = "readingSpeed")]
    pub speed: i64,
    #[serde(default)]
    pub intelligence: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TextState {
    pub content_id: String,
    pub timer_seconds: i64,
    pub baseline_chars: i64,
    pub baseline_lines: i64,
    pub media_type: Option<String>,
    pub media_title: Option<String>,
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS kv (
    k TEXT PRIMARY KEY,
    v TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS vn_apps (
    exe TEXT PRIMARY KEY,
    media_id TEXT NOT NULL,
    media_type TEXT NOT NULL DEFAULT 'vn',
    media_title TEXT NOT NULL,
    image TEXT,
    texthooker_url TEXT,
    enabled INTEGER NOT NULL DEFAULT 1
);
CREATE TABLE IF NOT EXISTS outbox (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    payload TEXT NOT NULL,
    created_at TEXT NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    last_error TEXT,
    status TEXT NOT NULL DEFAULT 'queued'
);
CREATE INDEX IF NOT EXISTS outbox_status ON outbox(status, created_at);
CREATE TABLE IF NOT EXISTS pending_logs (
    id TEXT PRIMARY KEY,
    payload TEXT NOT NULL,
    created_at TEXT NOT NULL,
    source TEXT NOT NULL DEFAULT 'anime'
);
CREATE TABLE IF NOT EXISTS text_lines (
    id TEXT PRIMARY KEY,
    content_id TEXT NOT NULL,
    text TEXT NOT NULL,
    chars INTEGER NOT NULL,
    created_at TEXT NOT NULL,
    synced INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS text_lines_content ON text_lines(content_id, created_at);
CREATE TABLE IF NOT EXISTS mined_sentences (
    id TEXT PRIMARY KEY,
    line_id TEXT NOT NULL UNIQUE,
    content_id TEXT NOT NULL,
    text TEXT NOT NULL,
    media_title TEXT,
    created_at TEXT NOT NULL,
    anki_note_id INTEGER,
    screenshot_path TEXT
);
CREATE INDEX IF NOT EXISTS mined_sentences_created ON mined_sentences(created_at DESC);
CREATE TABLE IF NOT EXISTS text_state (
    content_id TEXT PRIMARY KEY,
    timer_seconds INTEGER NOT NULL DEFAULT 0,
    baseline_chars INTEGER NOT NULL DEFAULT 0,
    baseline_lines INTEGER NOT NULL DEFAULT 0,
    media_type TEXT,
    media_title TEXT
);
CREATE TABLE IF NOT EXISTS text_history (
    id TEXT PRIMARY KEY,
    content_id TEXT NOT NULL,
    logged_at TEXT NOT NULL,
    chars INTEGER NOT NULL,
    lines INTEGER NOT NULL,
    seconds INTEGER NOT NULL,
    speed INTEGER NOT NULL,
    intelligence TEXT
);
CREATE INDEX IF NOT EXISTS text_history_content ON text_history(content_id, logged_at);
CREATE TABLE IF NOT EXISTS watch_history (
    key TEXT PRIMARY KEY,
    logged_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS discord_blacklist (
    key TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    label TEXT NOT NULL
);
-- Manga reader (see `manga::store`). `auth_json` never leaves Rust.
CREATE TABLE IF NOT EXISTS manga_sources (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    name TEXT NOT NULL,
    url TEXT NOT NULL,
    auth_json TEXT,
    created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS manga_series (
    id TEXT PRIMARY KEY,
    source TEXT NOT NULL,
    source_id TEXT NOT NULL,
    source_ref TEXT NOT NULL,
    title TEXT NOT NULL,
    cover TEXT,
    media_id TEXT,
    media_title TEXT,
    is_adult INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS manga_series_ref ON manga_series(source_id, source_ref);
CREATE TABLE IF NOT EXISTS manga_volumes (
    id TEXT PRIMARY KEY,
    series_id TEXT NOT NULL REFERENCES manga_series(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    source_ref TEXT NOT NULL,
    format TEXT NOT NULL,
    position INTEGER NOT NULL DEFAULT 0,
    page_count INTEGER NOT NULL DEFAULT 0,
    pages_json TEXT NOT NULL DEFAULT '[]',
    signature TEXT,
    mokuro_path TEXT,
    ocr_state TEXT NOT NULL DEFAULT 'none',
    added_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS manga_volumes_series ON manga_volumes(series_id, position);
-- No foreign key: progress outlives a volume that is gone for a while (an
-- unplugged drive) and comes back with the same id.
CREATE TABLE IF NOT EXISTS manga_progress (
    volume_id TEXT PRIMARY KEY,
    page INTEGER NOT NULL DEFAULT 0,
    finished INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS manga_progress_updated ON manga_progress(updated_at DESC);
CREATE TABLE IF NOT EXISTS manga_page_text (
    volume_id TEXT NOT NULL,
    page INTEGER NOT NULL,
    blocks_json TEXT NOT NULL,
    engine TEXT NOT NULL,
    PRIMARY KEY (volume_id, page)
);
-- Remote volumes downloaded for offline reading (`manga::webdav::remote`),
-- in `app_data_dir/manga/offline/<volume_id>/`.
CREATE TABLE IF NOT EXISTS manga_offline (
    volume_id TEXT PRIMARY KEY,
    bytes INTEGER NOT NULL DEFAULT 0,
    downloaded_at TEXT NOT NULL
);
-- Link suggestions (see `manga::suggest`): what the background search of an
-- unlinked series found, never a link. `media_id` NULL: looked up, nothing
-- good enough.
CREATE TABLE IF NOT EXISTS manga_link_suggestions (
    series_id TEXT PRIMARY KEY REFERENCES manga_series(id) ON DELETE CASCADE,
    query TEXT NOT NULL,
    media_id TEXT,
    media_title TEXT,
    media_subtitle TEXT,
    media_image TEXT,
    is_adult INTEGER NOT NULL DEFAULT 0,
    score REAL NOT NULL DEFAULT 0,
    checked_at TEXT NOT NULL
);
-- Media the user said a series is not. No foreign key, like progress: it
-- outlives a series that goes away for a while and comes back.
CREATE TABLE IF NOT EXISTS manga_link_dismissed (
    series_id TEXT NOT NULL,
    media_id TEXT NOT NULL,
    dismissed_at TEXT NOT NULL,
    PRIMARY KEY (series_id, media_id)
);
-- Hits of each cleaned title (normalised), so one series in two folders,
-- or a rescan, never searches twice.
CREATE TABLE IF NOT EXISTS manga_title_search (
    query TEXT PRIMARY KEY,
    hits_json TEXT NOT NULL,
    searched_at TEXT NOT NULL
);
-- "My library": the series the user added to it. No foreign key, like
-- progress: a series on a drive that is not plugged in, or a server that is
-- down, comes back with the same id and is still in it.
CREATE TABLE IF NOT EXISTS manga_shelf (
    series_id TEXT PRIMARY KEY,
    added_at TEXT NOT NULL
);
-- Series taken off "Continue reading" by hand. Until they are read again:
-- progress newer than `hidden_at` puts them back. No foreign key, as above.
CREATE TABLE IF NOT EXISTS manga_continue_hidden (
    series_id TEXT PRIMARY KEY,
    hidden_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS manga_page_read (
    volume_id TEXT NOT NULL,
    page INTEGER NOT NULL,
    chars INTEGER NOT NULL DEFAULT 0,
    read_at TEXT NOT NULL,
    PRIMARY KEY (volume_id, page)
);
-- Logs NihongoTracker accepted, waiting to be mirrored to Jiten (see `jiten::mirror`).
-- `id` is the outbox id. `target_chars` is written before the PUT, so a retry
-- after a lost response can tell the count was already raised.
CREATE TABLE IF NOT EXISTS jiten_outbox (
    id TEXT PRIMARY KEY,
    payload TEXT NOT NULL,
    created_at TEXT NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    last_error TEXT,
    status TEXT NOT NULL DEFAULT 'queued',
    target_chars INTEGER
);
-- `<type>:<mediaId>` → Jiten deck; `deck_id NULL` = looked up, none found.
CREATE TABLE IF NOT EXISTS jiten_decks (
    media_key TEXT PRIMARY KEY,
    deck_id INTEGER,
    resolved_at TEXT NOT NULL
);
-- Windows without a library entry that look like a visual novel or an
-- emulated game (`detect.rs`). They wait in Pending until the user links
-- them (the row is deleted) or ignores them (`ignored = 1`, kept so the
-- program is not suggested again). `key` is the executable, or
-- `<exe>#<game id>` for an emulated game.
CREATE TABLE IF NOT EXISTS detected_works (
    key TEXT PRIMARY KEY,
    exe_path TEXT,
    window_title TEXT NOT NULL,
    query TEXT NOT NULL,
    source TEXT NOT NULL,
    media_type TEXT NOT NULL,
    seconds INTEGER NOT NULL DEFAULT 0,
    first_seen TEXT NOT NULL,
    last_seen TEXT NOT NULL,
    media_id TEXT,
    media_title TEXT,
    image TEXT,
    is_adult INTEGER NOT NULL DEFAULT 0,
    is_adult_image INTEGER,
    searched INTEGER NOT NULL DEFAULT 0,
    ignored INTEGER NOT NULL DEFAULT 0
);
-- Captures of game windows (`screenshots.rs`). The files live under the app
-- data folder; deleting a row deletes them.
CREATE TABLE IF NOT EXISTS screenshots (
    id TEXT PRIMARY KEY,
    path TEXT NOT NULL,
    thumb_path TEXT NOT NULL,
    content_id TEXT,
    title TEXT NOT NULL,
    media_type TEXT,
    taken_at TEXT NOT NULL,
    width INTEGER NOT NULL,
    height INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS screenshots_taken_at ON screenshots (taken_at DESC);
-- `reader/parse` answers per line of text (SHA-256 of it).
CREATE TABLE IF NOT EXISTS jiten_parse_cache (
    hash TEXT PRIMARY KEY,
    version TEXT NOT NULL,
    tokens TEXT NOT NULL,
    words TEXT NOT NULL,
    used_at INTEGER NOT NULL
);
-- The characters of a visual novel from NihongoTracker (`characters.rs`), JSON, refreshed after a day.
CREATE TABLE IF NOT EXISTS vn_characters (
    vn_id TEXT PRIMARY KEY,
    characters TEXT NOT NULL,
    fetched_at INTEGER NOT NULL
);
-- The user's own people, places and things of a work (`characters.rs`).
CREATE TABLE IF NOT EXISTS notebook_entries (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    content_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    name TEXT NOT NULL,
    reading TEXT NOT NULL DEFAULT '',
    note TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS notebook_entries_content ON notebook_entries (content_id);
"#;

/// Columns added after the first release. SQLite has no `ADD COLUMN IF NOT
/// EXISTS`, so a duplicate-column error simply means the database is already
/// up to date.
const MIGRATIONS: &[&str] = &[
    "ALTER TABLE vn_apps ADD COLUMN is_adult_image INTEGER",
    "ALTER TABLE vn_apps ADD COLUMN is_adult INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE vn_apps ADD COLUMN launch_path TEXT",
    "ALTER TABLE vn_apps ADD COLUMN hooker_path TEXT",
    "ALTER TABLE vn_apps ADD COLUMN native_hook_enabled INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE vn_apps ADD COLUMN native_hook_code TEXT",
    "ALTER TABLE text_history ADD COLUMN intelligence TEXT",
    "ALTER TABLE mined_sentences ADD COLUMN screenshot_path TEXT",
    "ALTER TABLE vn_apps ADD COLUMN filter_chinese INTEGER",
    // WebDAV manga sources (see `manga::webdav`).
    "ALTER TABLE manga_sources ADD COLUMN last_sync_at TEXT",
    "ALTER TABLE manga_sources ADD COLUMN last_error TEXT",
    "ALTER TABLE manga_series ADD COLUMN signature TEXT",
    "ALTER TABLE manga_volumes ADD COLUMN cover TEXT",
    "ALTER TABLE manga_volumes ADD COLUMN layers_json TEXT",
    "ALTER TABLE manga_volumes ADD COLUMN size INTEGER",
    // Series from extensions (see `manga::suwayomi`): adult by their source.
    "ALTER TABLE manga_series ADD COLUMN source_adult INTEGER NOT NULL DEFAULT 0",
    // Locale Emulator or NTLEA for Play (see `launcher.rs`).
    "ALTER TABLE vn_apps ADD COLUMN launcher TEXT",
    "ALTER TABLE discord_blacklist ADD COLUMN mode TEXT NOT NULL DEFAULT 'block'",
];

#[derive(Debug, thiserror::Error)]
pub enum RestoreError {
    #[error("not a NihongoTracker Companion backup")]
    NotABackup,
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
}

/// Bring any database, new or restored from an old backup, to the current schema.
fn migrate(conn: &Connection) -> Result<()> {
    conn.execute_batch(SCHEMA)?;
    for statement in MIGRATIONS {
        add_column(conn, statement);
    }
    if add_column(conn, "ALTER TABLE vn_apps ADD COLUMN browser_texthooker INTEGER NOT NULL DEFAULT 0") {
        conn.execute("UPDATE vn_apps SET browser_texthooker = 1 WHERE texthooker_url IS NOT NULL AND TRIM(texthooker_url) != ''", [])?;
    }
    if add_column(conn, "ALTER TABLE vn_apps ADD COLUMN reader_mode TEXT NOT NULL DEFAULT 'integrated'") {
        conn.execute("UPDATE vn_apps SET reader_mode = CASE WHEN browser_texthooker = 1 THEN 'browser' ELSE 'integrated' END", [])?;
    }
    Ok(())
}

/// Runs one `ADD COLUMN`; `true` when the column is new. A duplicate column is
/// the expected answer on an up-to-date database; anything else is logged
/// rather than hidden, and the app carries on as before.
fn add_column(conn: &Connection, statement: &str) -> bool {
    match conn.execute(statement, []) {
        Ok(_) => true,
        Err(error) if is_duplicate_column(&error) => false,
        Err(error) => {
            log::warn!("database migration failed: {statement}: {error}");
            false
        }
    }
}

fn is_duplicate_column(error: &rusqlite::Error) -> bool {
    matches!(error, rusqlite::Error::SqliteFailure(_, Some(message)) if message.starts_with("duplicate column name"))
}

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        // Safe with WAL (a crash can lose the last commits, never corrupt the
        // file) and one fsync less per ingested line.
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        migrate(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            vn_apps: Mutex::new(None),
            text_totals: Mutex::new(HashMap::new()),
            text_states: Mutex::new(HashMap::new()),
        })
    }

    // ── backups ────────────────────────────────────────────────────────

    /// A consistent copy of the whole database, whatever is still in the WAL
    /// included. `VACUUM INTO` refuses to overwrite, so an old file goes first.
    pub fn export_to(&self, dest: &Path) -> Result<()> {
        let _ = std::fs::remove_file(dest);
        self.with(|c| {
            c.execute("VACUUM INTO ?1", params![dest.to_string_lossy()])
                .map(|_| ())
        })
    }

    /// Replace everything with `source`'s contents, in place: the connection
    /// other threads hold stays valid. A backup from an older version is
    /// migrated like any database on open.
    pub fn restore_from(&self, source: &Path) -> std::result::Result<(), RestoreError> {
        let backup = Connection::open_with_flags(source, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|_| RestoreError::NotABackup)?;
        let ours: i64 = backup
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('kv', 'vn_apps', 'outbox')",
                [],
                |r| r.get(0),
            )
            .map_err(|_| RestoreError::NotABackup)?;
        if ours < 3 {
            return Err(RestoreError::NotABackup);
        }

        let mut conn = self.conn.lock().expect("db mutex poisoned");
        rusqlite::backup::Backup::new(&backup, &mut conn)?
            .run_to_completion(256, std::time::Duration::ZERO, None)?;
        let migrated = migrate(&conn);
        self.invalidate_caches();
        migrated?;
        Ok(())
    }

    pub(crate) fn with<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        f(&guard)
    }

    /// Like [`Db::with`], for anything that writes to `vn_apps`: the cached
    /// list is dropped before the connection is released.
    fn writing_vn_apps<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let result = f(&guard);
        *self.vn_apps.lock().expect("vn_apps cache poisoned") = None;
        result
    }

    /// Drops every in-memory copy of the tables. The caller holds `conn`.
    fn invalidate_caches(&self) {
        *self.vn_apps.lock().expect("vn_apps cache poisoned") = None;
        self.totals_cache().clear();
        self.states_cache().clear();
    }

    fn totals_cache(&self) -> std::sync::MutexGuard<'_, HashMap<String, (i64, i64)>> {
        self.text_totals.lock().expect("text totals cache poisoned")
    }

    fn states_cache(&self) -> std::sync::MutexGuard<'_, HashMap<String, TextState>> {
        self.text_states.lock().expect("text state cache poisoned")
    }

    // ── settings ───────────────────────────────────────────────────────

    pub fn load_settings(&self) -> Settings {
        let raw: Option<String> = self
            .with(|c| {
                c.query_row("SELECT v FROM kv WHERE k = 'settings'", [], |r| r.get(0))
                    .optional()
            })
            .unwrap_or(None);
        let mut settings: Settings = raw.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        settings.discord_app_id = "1378024719672016977".into();
        settings.discord_large_image = "nihongotracker".into();
        settings
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<()> {
        let json = serde_json::to_string(settings).unwrap_or_else(|_| "{}".into());
        self.with(|c| {
            c.execute(
                "INSERT INTO kv (k, v) VALUES ('settings', ?1)
                 ON CONFLICT(k) DO UPDATE SET v = excluded.v",
                params![json],
            )
            .map(|_| ())
        })
    }

    // ── generic key/value ──────────────────────────────────────────────

    pub fn get_kv(&self, key: &str) -> Option<String> {
        self.with(|c| {
            c.query_row("SELECT v FROM kv WHERE k = ?1", params![key], |r| r.get(0))
                .optional()
        })
        .ok()
        .flatten()
    }

    pub fn set_kv(&self, key: &str, value: &str) -> Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT INTO kv (k, v) VALUES (?1, ?2)
                 ON CONFLICT(k) DO UPDATE SET v = excluded.v",
                params![key, value],
            )
            .map(|_| ())
        })
    }

    pub fn delete_kv(&self, key: &str) -> Result<()> {
        self.with(|c| {
            c.execute("DELETE FROM kv WHERE k = ?1", params![key])
                .map(|_| ())
        })
    }

    /// Every stored `title_map:*` entry, as `(title, json)`.
    pub fn list_title_map(&self) -> Result<Vec<(String, String)>> {
        self.with(|c| {
            let mut stmt = c.prepare("SELECT k, v FROM kv WHERE k LIKE 'title_map:%'")?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?
                        .trim_start_matches("title_map:")
                        .to_string(),
                    r.get::<_, String>(1)?,
                ))
            })?;
            rows.collect()
        })
    }

    // ── VN registry ────────────────────────────────────────────────────

    /// Straight from the table, for the UI. The detector uses
    /// [`Db::vn_apps_cached`].
    pub fn list_vn_apps(&self) -> Result<Vec<VnApp>> {
        self.with(query_vn_apps)
    }

    /// The same list as [`Db::list_vn_apps`], kept in memory until something
    /// writes to `vn_apps`: the detector asks for it on every tick and the
    /// texthooker on every line.
    pub fn vn_apps_cached(&self) -> Result<Arc<[VnApp]>> {
        if let Some(apps) = self.vn_apps.lock().expect("vn_apps cache poisoned").as_ref() {
            return Ok(apps.clone());
        }
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut cache = self.vn_apps.lock().expect("vn_apps cache poisoned");
        if let Some(apps) = cache.as_ref() {
            return Ok(apps.clone());
        }
        let apps: Arc<[VnApp]> = query_vn_apps(&guard)?.into();
        *cache = Some(apps.clone());
        Ok(apps)
    }

    pub fn upsert_vn_app(&self, app: &VnApp) -> Result<()> {
        self.writing_vn_apps(|c| {
            c.execute(
                "INSERT INTO vn_apps (exe, media_id, media_type, media_title, image, reader_mode, enabled, is_adult, launch_path, hooker_path, native_hook_enabled, native_hook_code, is_adult_image, filter_chinese, launcher)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
                 ON CONFLICT(exe) DO UPDATE SET
                    media_id = excluded.media_id,
                    media_type = excluded.media_type,
                    media_title = excluded.media_title,
                    image = excluded.image,
                    reader_mode = excluded.reader_mode,
                    enabled = excluded.enabled,
                    is_adult = excluded.is_adult,
                    is_adult_image = CASE WHEN vn_apps.media_id = excluded.media_id THEN COALESCE(excluded.is_adult_image, vn_apps.is_adult_image) ELSE excluded.is_adult_image END,
                    launch_path = excluded.launch_path,
                    hooker_path = excluded.hooker_path,
                    native_hook_enabled = excluded.native_hook_enabled,
                    native_hook_code = COALESCE(excluded.native_hook_code, vn_apps.native_hook_code),
                    filter_chinese = excluded.filter_chinese,
                    launcher = excluded.launcher",
                params![
                    app.exe.to_lowercase(),
                    app.media_id,
                    app.media_type,
                    app.media_title,
                    app.image,
                    app.reader_mode.as_str(),
                    app.enabled as i64,
                    app.is_adult as i64,
                    app.launch_path,
                    app.hooker_path,
                    app.native_hook_enabled as i64,
                    app.native_hook_code,
                    app.is_adult_image.map(i64::from),
                    app.filter_chinese.map(i64::from),
                    app.launcher.as_deref().filter(|value| !value.is_empty())
                ],
            )
            .map(|_| ())
        })
    }

    /// The per-work Chinese filter, if any executable of `content_id` sets
    /// one; an enabled executable wins over a disabled one. Read on every
    /// ingested line, so it comes from the cached list.
    pub fn chinese_filter_for(&self, content_id: &str) -> Option<bool> {
        let apps = self.vn_apps_cached().ok()?;
        let setting = |enabled: bool| {
            apps.iter()
                .filter(|app| app.media_id == content_id && app.enabled == enabled)
                .find_map(|app| app.filter_chinese)
        };
        setting(true).or_else(|| setting(false))
    }

    pub fn set_native_hook_code(&self, exe: &str, hook_code: &str) -> Result<()> {
        self.writing_vn_apps(|c| {
            c.execute(
                "UPDATE vn_apps SET native_hook_code = ?2 WHERE exe = ?1",
                params![exe.to_lowercase(), hook_code],
            )
            .map(|_| ())
        })
    }

    pub fn clear_native_hook_code(&self, exe: &str) -> Result<()> {
        self.writing_vn_apps(|c| {
            c.execute("UPDATE vn_apps SET native_hook_code = NULL WHERE exe = ?1", params![exe.to_lowercase()])
                .map(|_| ())
        })
    }

    pub fn set_vn_image_rating(&self, content_id: &str, is_adult_image: bool) -> Result<()> {
        self.writing_vn_apps(|connection| connection.execute(
            "UPDATE vn_apps SET is_adult_image = ?2 WHERE media_id = ?1 AND media_type = 'vn'",
            params![content_id, i64::from(is_adult_image)],
        ).map(|_| ()))
    }

    // ── Discord blacklist ──────────────────────────────────────────────

    pub fn discord_blacklist(&self) -> Result<Vec<BlacklistEntry>> {
        self.with(|c| {
            let mut stmt = c.prepare(
                "SELECT key, kind, label, mode FROM discord_blacklist ORDER BY label COLLATE NOCASE",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(BlacklistEntry {
                    key: r.get(0)?,
                    kind: r.get(1)?,
                    label: r.get(2)?,
                    mode: r.get(3)?,
                })
            })?;
            rows.collect()
        })
    }

    pub fn add_discord_blacklist(&self, entry: &BlacklistEntry) -> Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT INTO discord_blacklist (key, kind, label, mode) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(key) DO UPDATE SET kind = excluded.kind, label = excluded.label, mode = excluded.mode",
                params![
                    entry.key.trim().to_lowercase(),
                    entry.kind,
                    entry.label,
                    if entry.mode == "generic" { "generic" } else { "block" }
                ],
            )
            .map(|_| ())
        })
    }

    pub fn delete_discord_blacklist(&self, key: &str) -> Result<()> {
        self.with(|c| {
            c.execute(
                "DELETE FROM discord_blacklist WHERE key = ?1",
                params![key.trim().to_lowercase()],
            )
            .map(|_| ())
        })
    }

    pub fn delete_vn_app(&self, exe: &str) -> Result<()> {
        self.writing_vn_apps(|c| {
            c.execute("DELETE FROM vn_apps WHERE exe = ?1", params![exe.to_lowercase()])
                .map(|_| ())
        })
    }

    // ── outbox ─────────────────────────────────────────────────────────

    pub fn enqueue(&self, id: &str, kind: &str, payload: &str) -> Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT OR REPLACE INTO outbox (id, kind, payload, created_at, attempts, status)
                 VALUES (?1, ?2, ?3, ?4, 0, 'queued')",
                params![id, kind, payload, now_iso()],
            )
            .map(|_| ())
        })
    }

    pub fn queued(&self, limit: i64) -> Result<Vec<OutboxItem>> {
        self.with(|c| {
            let mut stmt = c.prepare(
                "SELECT id, kind, payload, created_at, attempts, last_error, status
                 FROM outbox WHERE status = 'queued' ORDER BY created_at LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![limit], map_outbox)?;
            rows.collect()
        })
    }

    pub fn outbox_all(&self, limit: i64) -> Result<Vec<OutboxItem>> {
        self.with(|c| {
            let mut stmt = c.prepare(
                "SELECT id, kind, payload, created_at, attempts, last_error, status
                 FROM outbox ORDER BY created_at DESC LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![limit], map_outbox)?;
            rows.collect()
        })
    }

    pub fn mark_sent(&self, id: &str) -> Result<()> {
        self.with(|c| {
            c.execute("UPDATE outbox SET status = 'sent' WHERE id = ?1", params![id])
                .map(|_| ())
        })
    }

    pub fn mark_failed(&self, id: &str, error: &str, permanent: bool) -> Result<()> {
        let status = if permanent { "failed" } else { "queued" };
        self.with(|c| {
            c.execute(
                "UPDATE outbox SET attempts = attempts + 1, last_error = ?2, status = ?3 WHERE id = ?1",
                params![id, error, status],
            )
            .map(|_| ())
        })
    }

    pub fn requeue(&self, id: &str) -> Result<()> {
        self.with(|c| {
            c.execute(
                "UPDATE outbox SET status = 'queued', last_error = NULL WHERE id = ?1",
                params![id],
            )
            .map(|_| ())
        })
    }

    /// The stored payload of an outbox row.
    pub fn outbox_payload(&self, id: &str) -> Result<Option<String>> {
        self.with(|c| {
            c.query_row("SELECT payload FROM outbox WHERE id = ?1", params![id], |row| row.get(0))
                .optional()
        })
    }

    /// Replace a log that hasn't left yet and queue it again. `false` when it
    /// was already sent (or isn't a log), so the edit would be lost.
    pub fn update_outbox_log(&self, id: &str, payload: &str) -> Result<bool> {
        self.with(|c| {
            c.execute(
                "UPDATE outbox SET payload = ?2, status = 'queued', last_error = NULL, attempts = 0
                 WHERE id = ?1 AND kind = 'log' AND status != 'sent'",
                params![id, payload],
            )
            .map(|changed| changed > 0)
        })
    }

    pub fn delete_outbox(&self, id: &str) -> Result<()> {
        self.with(|c| {
            c.execute("DELETE FROM outbox WHERE id = ?1", params![id])
                .map(|_| ())
        })
    }

    /// `(payload, created_at)` of the logs queued or delivered since `since`
    /// (RFC 3339, UTC). Failed rows never reached the site, so they are left out.
    pub fn outbox_logs_since(&self, since: &str) -> Result<Vec<(String, String)>> {
        self.with(|c| {
            let mut stmt = c.prepare_cached(
                "SELECT payload, created_at FROM outbox
                 WHERE kind = 'log' AND status IN ('queued', 'sent') AND created_at >= ?1",
            )?;
            let rows = stmt.query_map(params![since], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect()
        })
    }

    pub fn queued_count(&self) -> i64 {
        self.with(|c| {
            c.prepare_cached("SELECT COUNT(*) FROM outbox WHERE status = 'queued'")?
                .query_row([], |r| r.get(0))
        })
        .unwrap_or(0)
    }

    /// Logs waiting for the user to confirm them.
    pub fn pending_count(&self) -> i64 {
        self.with(|c| c.prepare_cached("SELECT COUNT(*) FROM pending_logs")?.query_row([], |r| r.get(0)))
            .unwrap_or(0)
    }

    /// Drop delivered outbox rows and stale dedup keys so the file stays small.
    pub fn prune(&self, days: i64) -> Result<()> {
        let cutoff = (chrono::Utc::now() - chrono::Duration::days(days)).to_rfc3339();
        self.with(|c| {
            c.execute(
                "DELETE FROM outbox WHERE status = 'sent' AND created_at < ?1",
                params![cutoff],
            )?;
            c.execute("DELETE FROM watch_history WHERE logged_at < ?1", params![cutoff])?;
            Ok(())
        })
    }

    // ── detected works (`detect.rs`) ─────────────────────────────────

    /// Adds `seconds` to a candidate, creating it when new. A row that the
    /// user ignored stays ignored. Returns true for a new candidate.
    pub fn record_detected_work(&self, sighting: &crate::detect::Sighting, exe_path: Option<&str>, title: &str, seconds: i64) -> Result<bool> {
        self.with(|c| {
            let now = now_iso();
            let existed = c
                .query_row("SELECT 1 FROM detected_works WHERE key = ?1", params![sighting.key], |r| r.get::<_, i64>(0))
                .optional()?
                .is_some();
            c.execute(
                "INSERT INTO detected_works (key, exe_path, window_title, query, source, media_type, seconds, first_seen, last_seen)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)
                 ON CONFLICT(key) DO UPDATE SET
                    exe_path = COALESCE(excluded.exe_path, detected_works.exe_path),
                    window_title = excluded.window_title,
                    seconds = detected_works.seconds + excluded.seconds,
                    last_seen = excluded.last_seen",
                params![sighting.key, exe_path, title, sighting.query, sighting.source, sighting.media_type, seconds.max(0), now],
            )?;
            Ok(!existed)
        })
    }

    /// Stores the best search hit of a candidate. `None` means "searched,
    /// nothing found".
    pub fn save_detected_match(&self, key: &str, hit: Option<&crate::api::MediaHit>) -> Result<()> {
        self.with(|c| {
            c.execute(
                "UPDATE detected_works SET searched = 1, media_id = ?2, media_title = ?3, image = ?4, is_adult = ?5, is_adult_image = ?6 WHERE key = ?1",
                params![
                    key,
                    hit.map(|h| h.content_id.clone()),
                    hit.map(|h| h.title.preferred()),
                    hit.and_then(|h| h.content_image.clone().or_else(|| h.cover_image.clone())),
                    hit.is_some_and(|h| h.is_adult) as i64,
                    hit.and_then(|h| h.is_adult_image).map(i64::from)
                ],
            )
            .map(|_| ())
        })
    }

    pub fn detected_work_searched(&self, key: &str) -> bool {
        self.with(|c| c.query_row("SELECT searched FROM detected_works WHERE key = ?1", params![key], |r| r.get::<_, i64>(0)).optional())
            .ok()
            .flatten()
            .is_some_and(|searched| searched != 0)
    }

    /// The candidates waiting in Pending, newest first.
    pub fn list_detected_works(&self) -> Result<Vec<crate::detect::DetectedWork>> {
        self.with(|c| {
            let mut stmt = c.prepare(&format!("SELECT {DETECTED_WORK_COLUMNS} FROM detected_works WHERE ignored = 0 ORDER BY last_seen DESC"))?;
            let rows = stmt.query_map([], map_detected_work)?;
            rows.collect()
        })
    }

    pub fn get_detected_work(&self, key: &str) -> Result<Option<crate::detect::DetectedWork>> {
        self.with(|c| {
            c.query_row(&format!("SELECT {DETECTED_WORK_COLUMNS} FROM detected_works WHERE key = ?1"), params![key], map_detected_work)
                .optional()
        })
    }

    pub fn delete_detected_work(&self, key: &str) -> Result<()> {
        self.with(|c| c.execute("DELETE FROM detected_works WHERE key = ?1", params![key]).map(|_| ()))
    }

    pub fn ignore_detected_work(&self, key: &str) -> Result<()> {
        self.with(|c| c.execute("UPDATE detected_works SET ignored = 1 WHERE key = ?1", params![key]).map(|_| ()))
    }

    /// The keys that the user ignored.
    pub fn ignored_detected_works(&self) -> Result<std::collections::HashSet<String>> {
        self.with(|c| {
            let mut stmt = c.prepare("SELECT key FROM detected_works WHERE ignored = 1")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            rows.collect()
        })
    }

    /// Forgets every ignored program, so they can be suggested again.
    pub fn clear_ignored_detected_works(&self) -> Result<usize> {
        self.with(|c| c.execute("DELETE FROM detected_works WHERE ignored = 1", []))
    }

    /// The candidates waiting in Pending, for the sidebar badge.
    pub fn detected_work_count(&self) -> i64 {
        self.with(|c| c.query_row("SELECT COUNT(*) FROM detected_works WHERE ignored = 0", [], |r| r.get(0))).unwrap_or(0)
    }

    // ── screenshots ────────────────────────────────────────────────────

    pub fn insert_screenshot(&self, shot: &crate::screenshots::Screenshot) -> Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT INTO screenshots (id, path, thumb_path, content_id, title, media_type, taken_at, width, height)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    shot.id,
                    shot.path,
                    shot.thumb_path,
                    shot.content_id,
                    shot.title,
                    shot.media_type,
                    shot.taken_at,
                    shot.width,
                    shot.height
                ],
            )
            .map(|_| ())
        })
    }

    fn map_screenshot(r: &rusqlite::Row<'_>) -> rusqlite::Result<crate::screenshots::Screenshot> {
        Ok(crate::screenshots::Screenshot {
            id: r.get(0)?,
            path: r.get(1)?,
            thumb_path: r.get(2)?,
            content_id: r.get(3)?,
            title: r.get(4)?,
            media_type: r.get(5)?,
            taken_at: r.get(6)?,
            width: r.get(7)?,
            height: r.get(8)?,
        })
    }

    /// The newest captures first.
    pub fn list_screenshots(&self, limit: i64) -> Result<Vec<crate::screenshots::Screenshot>> {
        self.with(|c| {
            let mut stmt = c.prepare(
                "SELECT id, path, thumb_path, content_id, title, media_type, taken_at, width, height
                 FROM screenshots ORDER BY taken_at DESC LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![limit], Self::map_screenshot)?;
            rows.collect()
        })
    }

    pub fn get_screenshot(&self, id: &str) -> Result<Option<crate::screenshots::Screenshot>> {
        self.with(|c| {
            c.query_row(
                "SELECT id, path, thumb_path, content_id, title, media_type, taken_at, width, height
                 FROM screenshots WHERE id = ?1",
                params![id],
                Self::map_screenshot,
            )
            .optional()
        })
    }

    pub fn vn_characters(&self, vn_id: &str) -> Result<Option<(Vec<crate::characters::VnCharacter>, i64)>> {
        let row: Option<(String, i64)> = self.with(|c| {
            c.query_row("SELECT characters, fetched_at FROM vn_characters WHERE vn_id = ?1", params![vn_id], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()
        })?;
        Ok(row.and_then(|(json, at)| serde_json::from_str(&json).ok().map(|characters| (characters, at))))
    }

    pub fn save_vn_characters(&self, vn_id: &str, characters: &[crate::characters::VnCharacter], fetched_at: i64) -> Result<()> {
        let json = serde_json::to_string(characters).unwrap_or_else(|_| "[]".into());
        self.with(|c| {
            c.execute(
                "INSERT INTO vn_characters (vn_id, characters, fetched_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(vn_id) DO UPDATE SET characters = excluded.characters, fetched_at = excluded.fetched_at",
                params![vn_id, json, fetched_at],
            )
            .map(|_| ())
        })
    }

    pub fn notebook_entries(&self, content_id: &str) -> Result<Vec<crate::characters::NotebookEntry>> {
        self.with(|c| {
            let mut stmt = c.prepare(
                "SELECT id, content_id, kind, name, reading, note FROM notebook_entries
                 WHERE content_id = ?1 ORDER BY name COLLATE NOCASE",
            )?;
            let rows = stmt.query_map(params![content_id], |row| {
                Ok(crate::characters::NotebookEntry {
                    id: row.get(0)?,
                    content_id: row.get(1)?,
                    kind: crate::characters::NotebookKind::parse(&row.get::<_, String>(2)?),
                    name: row.get(3)?,
                    reading: row.get(4)?,
                    note: row.get(5)?,
                })
            })?;
            rows.collect()
        })
    }

    /// Adds the entry (`id` 0) or replaces the one with its id.
    pub fn save_notebook_entry(&self, entry: &crate::characters::NotebookEntry) -> Result<()> {
        self.with(|c| {
            if entry.id == 0 {
                c.execute(
                    "INSERT INTO notebook_entries (content_id, kind, name, reading, note) VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![entry.content_id, entry.kind.as_str(), entry.name, entry.reading, entry.note],
                )
            } else {
                c.execute(
                    "UPDATE notebook_entries SET kind = ?2, name = ?3, reading = ?4, note = ?5 WHERE id = ?1",
                    params![entry.id, entry.kind.as_str(), entry.name, entry.reading, entry.note],
                )
            }
            .map(|_| ())
        })
    }

    pub fn delete_notebook_entry(&self, id: i64) -> Result<()> {
        self.with(|c| c.execute("DELETE FROM notebook_entries WHERE id = ?1", params![id]).map(|_| ()))
    }

    pub fn delete_screenshot(&self, id: &str) -> Result<()> {
        self.with(|c| c.execute("DELETE FROM screenshots WHERE id = ?1", params![id]).map(|_| ()))
    }

    // ── pending confirmations ──────────────────────────────────────────

    pub fn add_pending(&self, id: &str, payload: &str, source: &str) -> Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT OR REPLACE INTO pending_logs (id, payload, created_at, source)
                 VALUES (?1, ?2, ?3, ?4)",
                params![id, payload, now_iso(), source],
            )
            .map(|_| ())
        })
    }

    pub fn list_pending(&self) -> Result<Vec<PendingLog>> {
        self.with(|c| {
            let mut stmt = c.prepare(
                "SELECT id, payload, created_at, source FROM pending_logs ORDER BY created_at",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(PendingLog {
                    id: r.get(0)?,
                    payload: r.get(1)?,
                    created_at: r.get(2)?,
                    source: r.get(3)?,
                })
            })?;
            rows.collect()
        })
    }

    pub fn get_pending(&self, id: &str) -> Result<Option<PendingLog>> {
        self.with(|c| {
            c.query_row(
                "SELECT id, payload, created_at, source FROM pending_logs WHERE id = ?1",
                params![id],
                |r| {
                    Ok(PendingLog {
                        id: r.get(0)?,
                        payload: r.get(1)?,
                        created_at: r.get(2)?,
                        source: r.get(3)?,
                    })
                },
            )
            .optional()
        })
    }

    /// Replace a waiting row's payload. `false` when the row is gone.
    pub fn update_pending_payload(&self, id: &str, payload: &str) -> Result<bool> {
        self.with(|c| {
            c.execute("UPDATE pending_logs SET payload = ?2 WHERE id = ?1", params![id, payload])
                .map(|changed| changed > 0)
        })
    }

    pub fn delete_pending(&self, id: &str) -> Result<()> {
        self.with(|c| {
            c.execute("DELETE FROM pending_logs WHERE id = ?1", params![id])
                .map(|_| ())
        })
    }

    // ── watch history (double-log guard) ───────────────────────────────

    pub fn was_logged(&self, key: &str) -> bool {
        self.with(|c| {
            c.query_row(
                "SELECT 1 FROM watch_history WHERE key = ?1",
                params![key],
                |r| r.get::<_, i64>(0),
            )
            .optional()
        })
        .ok()
        .flatten()
        .is_some()
    }

    pub fn remember_logged(&self, key: &str) -> Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT OR REPLACE INTO watch_history (key, logged_at) VALUES (?1, ?2)",
                params![key, now_iso()],
            )
            .map(|_| ())
        })
    }

    // ── texthooker ─────────────────────────────────────────────────────

    pub fn insert_line(&self, line: &TextLine) -> Result<bool> {
        self.with(|c| {
            let changed = c.prepare_cached(
                "INSERT OR IGNORE INTO text_lines (id, content_id, text, chars, created_at, synced)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?.execute(params![
                line.id,
                line.content_id,
                line.text,
                line.chars,
                line.created_at,
                line.synced as i64
            ])?;
            if changed > 0 {
                if let Some((lines, chars)) = self.totals_cache().get_mut(&line.content_id) {
                    *lines += 1;
                    *chars += line.chars;
                }
            }
            Ok(changed > 0)
        })
    }

    pub fn lines_for(&self, content_id: &str, limit: i64) -> Result<Vec<TextLine>> {
        self.with(|c| {
            let mut stmt = c.prepare(
                // The newest `limit` lines, returned oldest first: a reader with
                // more history than the limit must still show what just came in.
                "SELECT id, content_id, text, chars, created_at, synced FROM (
                     SELECT rowid AS rid, id, content_id, text, chars, created_at, synced
                     FROM text_lines WHERE content_id = ?1
                     ORDER BY created_at DESC, rowid DESC LIMIT ?2
                 ) ORDER BY created_at, rid",
            )?;
            let rows = stmt.query_map(params![content_id, limit], map_line)?;
            rows.collect()
        })
    }

    /// Every hooked line, oldest first, with its work's executable and title. Manga
    /// blocks are left out: they are pages, not lines read in a game.
    pub fn export_lines(&self) -> Result<Vec<crate::line_export::ExportLine>> {
        self.with(|c| {
            let mut stmt = c.prepare(
                "SELECT l.content_id, v.exe, COALESCE(v.media_title, s.media_title), l.text, l.created_at
                 FROM text_lines l
                 LEFT JOIN text_state s ON s.content_id = l.content_id
                 LEFT JOIN (SELECT media_id, MIN(exe) AS exe, MAX(media_title) AS media_title
                            FROM vn_apps GROUP BY media_id) v ON v.media_id = l.content_id
                 WHERE l.id NOT LIKE 'manga:%'
                 ORDER BY l.created_at, l.rowid",
            )?;
            let rows = stmt.query_map([], |row| Ok(crate::line_export::ExportLine {
                content_id: row.get(0)?,
                exe: row.get(1)?,
                title: row.get(2)?,
                text: row.get(3)?,
                created_at: row.get(4)?,
            }))?;
            rows.collect()
        })
    }

    pub fn line_by_id(&self, id: &str) -> Result<Option<TextLine>> {
        self.with(|c| c.query_row(
            "SELECT id, content_id, text, chars, created_at, synced FROM text_lines WHERE id = ?1",
            params![id], map_line,
        ).optional())
    }

    pub fn latest_line(&self, content_id: &str) -> Result<Option<TextLine>> {
        self.with(|c| c.prepare_cached(
            "SELECT id, content_id, text, chars, created_at, synced FROM text_lines WHERE content_id = ?1 ORDER BY created_at DESC, rowid DESC LIMIT 1",
        )?.query_row(params![content_id], map_line).optional())
    }

    pub fn mine_line(&self, line: &TextLine, media_title: Option<&str>) -> Result<MinedSentence> {
        let id = uuid::Uuid::new_v4().to_string();
        let created_at = now_iso();
        self.with(|c| {
            c.execute(
                "INSERT OR IGNORE INTO mined_sentences (id, line_id, content_id, text, media_title, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![id, line.id, line.content_id, line.text, media_title, created_at],
            )?;
            c.query_row(
                "SELECT id, line_id, content_id, text, media_title, created_at, anki_note_id, screenshot_path FROM mined_sentences WHERE line_id = ?1",
                params![line.id], map_mined,
            )
        })
    }

    pub fn mined_sentences(&self) -> Result<Vec<MinedSentence>> {
        self.with(|c| {
            let mut stmt = c.prepare("SELECT id, line_id, content_id, text, media_title, created_at, anki_note_id, screenshot_path FROM mined_sentences ORDER BY created_at DESC LIMIT 500")?;
            let rows = stmt.query_map([], map_mined)?;
            rows.collect()
        })
    }

    pub fn mined_by_id(&self, id: &str) -> Result<Option<MinedSentence>> {
        self.with(|c| c.query_row(
            "SELECT id, line_id, content_id, text, media_title, created_at, anki_note_id, screenshot_path FROM mined_sentences WHERE id = ?1",
            params![id], map_mined,
        ).optional())
    }

    pub fn mark_mined_exported(&self, id: &str, note_id: i64) -> Result<()> {
        self.with(|c| c.execute("UPDATE mined_sentences SET anki_note_id = ?2 WHERE id = ?1", params![id, note_id]).map(|_| ()))
    }

    pub fn set_mined_screenshot(&self, id: &str, path: &str) -> Result<()> {
        self.with(|c| c.execute("UPDATE mined_sentences SET screenshot_path = ?2 WHERE id = ?1", params![id, path]).map(|_| ()))
    }

    pub fn delete_mined(&self, id: &str) -> Result<()> {
        self.with(|c| c.execute("DELETE FROM mined_sentences WHERE id = ?1", params![id]).map(|_| ()))
    }

    pub fn unsynced_lines(&self, limit: i64) -> Result<Vec<TextLine>> {
        self.with(|c| {
            let mut stmt = c.prepare(
                "SELECT id, content_id, text, chars, created_at, synced FROM text_lines
                 WHERE synced = 0 ORDER BY created_at LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![limit], map_line)?;
            rows.collect()
        })
    }

    pub fn mark_lines_synced(&self, ids: &[String]) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        self.with(|c| {
            let tx_sql = format!(
                "UPDATE text_lines SET synced = 1 WHERE id IN ({})",
                ids.iter().map(|_| "?").collect::<Vec<_>>().join(",")
            );
            let params: Vec<&dyn rusqlite::ToSql> =
                ids.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
            c.execute(&tx_sql, params.as_slice()).map(|_| ())
        })
    }

    pub fn delete_line(&self, id: &str) -> Result<()> {
        self.with(|c| {
            let result = c.execute("DELETE FROM text_lines WHERE id = ?1", params![id]).map(|_| ());
            // Which work the line belonged to is not known here, and deleting
            // is rare: start the totals over.
            self.totals_cache().clear();
            result
        })
    }

    pub fn clear_lines(&self, content_id: &str) -> Result<()> {
        self.with(|c| {
            let result = c
                .execute("DELETE FROM text_lines WHERE content_id = ?1", params![content_id])
                .map(|_| ());
            self.totals_cache().remove(content_id);
            result
        })
    }

    /// `(lines, chars)` currently stored for a session.
    pub fn text_totals(&self, content_id: &str) -> (i64, i64) {
        self.with(|c| {
            if let Some(totals) = self.totals_cache().get(content_id) {
                return Ok(*totals);
            }
            let totals: (i64, i64) = c.query_row(
                "SELECT COUNT(*), COALESCE(SUM(chars), 0) FROM text_lines WHERE content_id = ?1",
                params![content_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            self.totals_cache().insert(content_id.to_string(), totals);
            Ok(totals)
        })
        .unwrap_or((0, 0))
    }

    pub fn get_text_state(&self, content_id: &str) -> TextState {
        self.with(|c| {
            if let Some(state) = self.states_cache().get(content_id) {
                return Ok(state.clone());
            }
            let state = c
                .query_row(
                    "SELECT content_id, timer_seconds, baseline_chars, baseline_lines, media_type, media_title
                     FROM text_state WHERE content_id = ?1",
                    params![content_id],
                    |r| {
                        Ok(TextState {
                            content_id: r.get(0)?,
                            timer_seconds: r.get(1)?,
                            baseline_chars: r.get(2)?,
                            baseline_lines: r.get(3)?,
                            media_type: r.get(4)?,
                            media_title: r.get(5)?,
                        })
                    },
                )
                .optional()?
                .unwrap_or(TextState {
                    content_id: content_id.to_string(),
                    ..Default::default()
                });
            self.states_cache().insert(content_id.to_string(), state.clone());
            Ok(state)
        })
        .unwrap_or(TextState {
            content_id: content_id.to_string(),
            ..Default::default()
        })
    }

    pub fn save_text_state(&self, state: &TextState) -> Result<()> {
        self.with(|c| {
            let result = c.execute(
                "INSERT INTO text_state (content_id, timer_seconds, baseline_chars, baseline_lines, media_type, media_title)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(content_id) DO UPDATE SET
                    timer_seconds = excluded.timer_seconds,
                    baseline_chars = excluded.baseline_chars,
                    baseline_lines = excluded.baseline_lines,
                    media_type = COALESCE(excluded.media_type, text_state.media_type),
                    media_title = COALESCE(excluded.media_title, text_state.media_title)",
                params![
                    state.content_id,
                    state.timer_seconds,
                    state.baseline_chars,
                    state.baseline_lines,
                    state.media_type,
                    state.media_title
                ],
            );
            let mut cache = self.states_cache();
            match (&result, cache.get_mut(&state.content_id)) {
                // The same COALESCE as the statement: a missing title keeps the stored one.
                (Ok(_), Some(cached)) => {
                    *cached = TextState {
                        media_type: state.media_type.clone().or_else(|| cached.media_type.take()),
                        media_title: state.media_title.clone().or_else(|| cached.media_title.take()),
                        ..state.clone()
                    };
                }
                (Ok(_), None) => {}
                (Err(_), _) => {
                    cache.remove(&state.content_id);
                }
            }
            result.map(|_| ())
        })
    }

    pub fn add_text_history(&self, entry: &TextHistoryEntry) -> Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT OR REPLACE INTO text_history (id, content_id, logged_at, chars, lines, seconds, speed, intelligence)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    entry.id,
                    entry.content_id,
                    entry.logged_at,
                    entry.chars,
                    entry.lines,
                    entry.seconds,
                    entry.speed,
                    entry.intelligence.as_ref().and_then(|value| serde_json::to_string(value).ok())
                ],
            )
            .map(|_| ())
        })
    }

    pub fn text_history(&self, content_id: &str) -> Result<Vec<TextHistoryEntry>> {
        self.with(|c| {
            let mut stmt = c.prepare(
                "SELECT id, content_id, logged_at, chars, lines, seconds, speed, intelligence
                 FROM text_history WHERE content_id = ?1 ORDER BY logged_at DESC LIMIT 100",
            )?;
            let rows = stmt.query_map(params![content_id], |r| {
                Ok(TextHistoryEntry {
                    id: r.get(0)?,
                    content_id: r.get(1)?,
                    logged_at: r.get(2)?,
                    chars: r.get(3)?,
                    lines: r.get(4)?,
                    seconds: r.get(5)?,
                    speed: r.get(6)?,
                    intelligence: r.get::<_, Option<String>>(7)?
                        .and_then(|raw| serde_json::from_str(&raw).ok()),
                })
            })?;
            rows.collect()
        })
    }

    pub fn text_line_counts(&self, content_id: &str) -> Result<Vec<(String, i64)>> {
        self.with(|c| {
            let mut stmt = c.prepare("SELECT id, chars FROM text_lines WHERE content_id = ?1")?;
            let rows = stmt.query_map(params![content_id], |row| Ok((row.get(0)?, row.get(1)?)))?;
            rows.collect()
        })
    }

    pub fn queued_log_chars(&self, content_id: &str) -> i64 {
        self.with(|c| {
            let mut stmt = c.prepare("SELECT payload FROM outbox WHERE kind = 'log' AND status = 'queued'")?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            Ok(rows.filter_map(|row| row.ok()).filter_map(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
                .filter(|payload| payload.get("mediaId").and_then(|id| id.as_str()) == Some(content_id))
                .filter_map(|payload| payload.get("chars").and_then(|chars| chars.as_i64())).sum())
        }).unwrap_or(0)
    }

    pub fn list_text_states(&self) -> Result<Vec<TextState>> {
        self.with(|c| {
            let mut stmt = c.prepare(
                "SELECT content_id, timer_seconds, baseline_chars, baseline_lines, media_type, media_title
                 FROM text_state ORDER BY media_title COLLATE NOCASE",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(TextState {
                    content_id: r.get(0)?,
                    timer_seconds: r.get(1)?,
                    baseline_chars: r.get(2)?,
                    baseline_lines: r.get(3)?,
                    media_type: r.get(4)?,
                    media_title: r.get(5)?,
                })
            })?;
            rows.collect()
        })
    }
}

fn query_vn_apps(c: &Connection) -> Result<Vec<VnApp>> {
    let mut stmt = c.prepare(
        "SELECT exe, media_id, media_type, media_title, image, reader_mode, enabled, is_adult, launch_path, hooker_path, native_hook_enabled, native_hook_code, is_adult_image, filter_chinese, launcher
         FROM vn_apps ORDER BY media_title COLLATE NOCASE",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(VnApp {
            exe: r.get(0)?,
            media_id: r.get(1)?,
            media_type: r.get(2)?,
            media_title: r.get(3)?,
            image: r.get(4)?,
            reader_mode: match r.get::<_, String>(5)?.as_str() {
                "browser" => ReaderMode::Browser,
                "overlay" => ReaderMode::Overlay,
                _ => ReaderMode::Integrated,
            },
            enabled: r.get::<_, i64>(6)? != 0,
            is_adult: r.get::<_, i64>(7)? != 0,
            is_adult_image: r.get::<_, Option<i64>>(12)?.map(|value| value != 0),
            launch_path: r.get(8)?,
            hooker_path: r.get(9)?,
            native_hook_enabled: r.get::<_, i64>(10)? != 0,
            native_hook_code: r.get(11)?,
            filter_chinese: r.get::<_, Option<i64>>(13)?.map(|value| value != 0),
            launcher: r.get(14)?,
        })
    })?;
    rows.collect()
}

fn map_detected_work(r: &rusqlite::Row<'_>) -> Result<crate::detect::DetectedWork> {
    Ok(crate::detect::DetectedWork {
        key: r.get(0)?,
        exe_path: r.get(1)?,
        window_title: r.get(2)?,
        query: r.get(3)?,
        source: r.get(4)?,
        media_type: r.get(5)?,
        seconds: r.get(6)?,
        first_seen: r.get(7)?,
        last_seen: r.get(8)?,
        media_id: r.get(9)?,
        media_title: r.get(10)?,
        image: r.get(11)?,
        is_adult: r.get::<_, i64>(12)? != 0,
        is_adult_image: r.get::<_, Option<i64>>(13)?.map(|value| value != 0),
        searched: r.get::<_, i64>(14)? != 0,
    })
}

const DETECTED_WORK_COLUMNS: &str = "key, exe_path, window_title, query, source, media_type, seconds, first_seen, last_seen, media_id, media_title, image, is_adult, is_adult_image, searched";

fn map_outbox(r: &rusqlite::Row<'_>) -> Result<OutboxItem> {
    Ok(OutboxItem {
        id: r.get(0)?,
        kind: r.get(1)?,
        payload: r.get(2)?,
        created_at: r.get(3)?,
        attempts: r.get(4)?,
        last_error: r.get(5)?,
        status: r.get(6)?,
    })
}

fn map_line(r: &rusqlite::Row<'_>) -> Result<TextLine> {
    Ok(TextLine {
        id: r.get(0)?,
        content_id: r.get(1)?,
        text: r.get(2)?,
        chars: r.get(3)?,
        created_at: r.get(4)?,
        synced: r.get::<_, i64>(5)? != 0,
    })
}

fn map_mined(r: &rusqlite::Row<'_>) -> Result<MinedSentence> {
    Ok(MinedSentence {
        id: r.get(0)?,
        line_id: r.get(1)?,
        content_id: r.get(2)?,
        text: r.get(3)?,
        media_title: r.get(4)?,
        created_at: r.get(5)?,
        anki_note_id: r.get(6)?,
        screenshot_path: r.get(7)?,
    })
}

pub fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339()
}

#[cfg(test)]
mod mining_tests {
    use std::path::Path;
    use super::{Db, ReaderMode, TextLine, VnApp};

    #[test]
    fn browser_texthooker_migrates_existing_url_once_and_preserves_disabled_choice() {
        let path = std::env::temp_dir().join(format!("ntdc-browser-{}.sqlite3", uuid::Uuid::new_v4()));
        {
            let connection = rusqlite::Connection::open(&path).unwrap();
            connection.execute_batch(super::SCHEMA).unwrap();
            connection.execute("INSERT INTO vn_apps (exe, media_id, media_type, media_title, texthooker_url) VALUES ('game.exe','v17','vn','VN','https://nihongotracker.app/texthooker/v17')", []).unwrap();
        }
        {
            let db = Db::open(&path).unwrap();
            let mut entry = db.list_vn_apps().unwrap().remove(0);
            assert_eq!(entry.reader_mode, ReaderMode::Browser);
            entry.reader_mode = ReaderMode::Integrated;
            db.upsert_vn_app(&entry).unwrap();
        }
        {
            let db = Db::open(&path).unwrap();
            assert_eq!(db.list_vn_apps().unwrap()[0].reader_mode, ReaderMode::Integrated);
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn reader_mode_migrates_browser_choice_and_preserves_overlay_after_reopen() {
        let path = std::env::temp_dir().join(format!("ntdc-reader-{}.sqlite3", uuid::Uuid::new_v4()));
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute_batch(super::SCHEMA).unwrap();
            conn.execute("ALTER TABLE vn_apps ADD COLUMN browser_texthooker INTEGER NOT NULL DEFAULT 0", []).unwrap();
            conn.execute("INSERT INTO vn_apps (exe, media_id, media_title, browser_texthooker) VALUES ('browser.exe','v1','Browser VN',1), ('desktop.exe','v2','Desktop VN',0)", []).unwrap();
        }
        {
            let db = Db::open(&path).unwrap();
            let mut entries = db.list_vn_apps().unwrap();
            assert_eq!(entries[0].reader_mode, ReaderMode::Browser);
            assert_eq!(entries[1].reader_mode, ReaderMode::Integrated);
            entries[0].reader_mode = ReaderMode::Overlay;
            db.upsert_vn_app(&entries[0]).unwrap();
        }
        assert_eq!(Db::open(&path).unwrap().list_vn_apps().unwrap()[0].reader_mode, ReaderMode::Overlay);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn backup_round_trips_and_rejects_foreign_files() {
        let dir = std::env::temp_dir().join(format!("ntdc-backup-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let backup = dir.join("backup.sqlite3");

        let source = Db::open(&dir.join("source.sqlite3")).unwrap();
        source.enqueue("log-1", "log", r#"{"type":"anime"}"#).unwrap();
        source.export_to(&backup).unwrap();
        // A second export over the first must not fail on the existing file.
        source.export_to(&backup).unwrap();

        let target = Db::open(&dir.join("target.sqlite3")).unwrap();
        target.enqueue("other", "log", "{}").unwrap();
        target.restore_from(&backup).unwrap();
        let ids: Vec<String> = target.outbox_all(10).unwrap().into_iter().map(|i| i.id).collect();
        assert_eq!(ids, vec!["log-1".to_string()], "restore replaces, it does not merge");

        let foreign = dir.join("notes.txt");
        std::fs::write(&foreign, "not sqlite").unwrap();
        assert!(matches!(target.restore_from(&foreign), Err(super::RestoreError::NotABackup)));
        let other_db = dir.join("other.sqlite3");
        rusqlite::Connection::open(&other_db).unwrap().execute("CREATE TABLE t (x)", []).unwrap();
        assert!(matches!(target.restore_from(&other_db), Err(super::RestoreError::NotABackup)));
        assert_eq!(target.outbox_all(10).unwrap().len(), 1, "a rejected file changes nothing");

        drop((source, target));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn outbox_logs_since_skips_failed_rows_and_other_kinds() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        db.enqueue("queued", "log", "{\"chars\":1}").unwrap();
        db.enqueue("sent", "log", "{\"chars\":2}").unwrap();
        db.mark_sent("sent").unwrap();
        db.enqueue("failed", "log", "{\"chars\":3}").unwrap();
        db.mark_failed("failed", "rejected", true).unwrap();
        db.enqueue("lines", "texthooker_lines", "{}").unwrap();
        let mut payloads: Vec<String> = db.outbox_logs_since("2000-01-01T00:00:00+00:00").unwrap()
            .into_iter().map(|(payload, _)| payload).collect();
        payloads.sort();
        assert_eq!(payloads, vec!["{\"chars\":1}", "{\"chars\":2}"]);
        assert!(db.outbox_logs_since("2999-01-01T00:00:00+00:00").unwrap().is_empty());
    }

    #[test]
    fn detected_works_add_up_time_and_stay_ignored() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let sighting = crate::detect::Sighting {
            key: "senrenbanka.exe".into(),
            query: "千恋＊万花".into(),
            source: "KiriKiri".into(),
            media_type: "vn",
        };
        assert!(db.record_detected_work(&sighting, Some("C:/Games/SenrenBanka.exe"), "千恋＊万花", 60).unwrap());
        assert!(!db.record_detected_work(&sighting, None, "千恋＊万花 - 共通ルート", 30).unwrap());
        let work = db.get_detected_work("senrenbanka.exe").unwrap().unwrap();
        assert_eq!(work.seconds, 90);
        assert_eq!(work.exe_path.as_deref(), Some("C:/Games/SenrenBanka.exe"));
        assert_eq!(work.window_title, "千恋＊万花 - 共通ルート");
        assert!(!db.detected_work_searched("senrenbanka.exe"));

        db.save_detected_match("senrenbanka.exe", None).unwrap();
        assert!(db.detected_work_searched("senrenbanka.exe"));
        assert_eq!(db.detected_work_count(), 1);

        db.ignore_detected_work("senrenbanka.exe").unwrap();
        assert!(db.list_detected_works().unwrap().is_empty());
        assert!(db.ignored_detected_works().unwrap().contains("senrenbanka.exe"));
        // More time on an ignored program does not bring it back.
        db.record_detected_work(&sighting, None, "千恋＊万花", 30).unwrap();
        assert!(db.list_detected_works().unwrap().is_empty());
        assert_eq!(db.clear_ignored_detected_works().unwrap(), 1);
        assert!(db.ignored_detected_works().unwrap().is_empty());
    }

    #[test]
    fn the_launcher_choice_round_trips() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let mut app = VnApp {
            exe: "air.exe".into(),
            media_id: "v36".into(),
            media_type: "vn".into(),
            media_title: "AIR".into(),
            image: None,
            launch_path: None,
            hooker_path: None,
            native_hook_enabled: false,
            native_hook_code: None,
            reader_mode: ReaderMode::Integrated,
            enabled: true,
            is_adult: false,
            is_adult_image: None,
            filter_chinese: None,
            launcher: Some("le".into()),
        };
        db.upsert_vn_app(&app).unwrap();
        assert_eq!(db.list_vn_apps().unwrap()[0].launcher.as_deref(), Some("le"));
        app.launcher = Some(String::new());
        db.upsert_vn_app(&app).unwrap();
        assert_eq!(db.list_vn_apps().unwrap()[0].launcher, None, "an empty choice is a normal start");
    }

    #[test]
    fn chinese_filter_is_per_work_and_falls_back_to_global() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let mut app = VnApp {
            exe: "air.exe".into(),
            media_id: "v36".into(),
            media_type: "vn".into(),
            media_title: "AIR".into(),
            image: None,
            launch_path: None,
            hooker_path: None,
            native_hook_enabled: false,
            native_hook_code: None,
            reader_mode: ReaderMode::Integrated,
            enabled: true,
            is_adult: false,
            is_adult_image: None,
            filter_chinese: None,
            launcher: None,
        };
        db.upsert_vn_app(&app).unwrap();
        assert_eq!(db.chinese_filter_for("v36"), None, "unset follows the global toggle");

        app.filter_chinese = Some(true);
        db.upsert_vn_app(&app).unwrap();
        assert_eq!(db.chinese_filter_for("v36"), Some(true));
        assert_eq!(db.list_vn_apps().unwrap()[0].filter_chinese, Some(true));

        app.filter_chinese = Some(false);
        db.upsert_vn_app(&app).unwrap();
        assert_eq!(db.chinese_filter_for("v36"), Some(false), "off overrides a global on");
        assert_eq!(db.chinese_filter_for("v1"), None);
    }

    #[test]
    fn every_write_to_the_library_refreshes_the_cached_list() {
        let dir = std::env::temp_dir().join(format!("ntdc-vn-cache-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open(&dir.join("db.sqlite3")).unwrap();
        let mut app: VnApp = serde_json::from_value(serde_json::json!({
            "exe": "air.exe", "media_id": "v36", "media_type": "vn",
            "media_title": "AIR", "enabled": true
        })).unwrap();
        db.upsert_vn_app(&app).unwrap();
        assert_eq!(db.vn_apps_cached().unwrap().len(), 1);
        assert_eq!(db.chinese_filter_for("v36"), None);

        // Editing a work while the cached list is warm.
        app.filter_chinese = Some(true);
        db.upsert_vn_app(&app).unwrap();
        assert_eq!(db.chinese_filter_for("v36"), Some(true));
        assert_eq!(db.vn_apps_cached().unwrap()[0].filter_chinese, Some(true));

        db.set_native_hook_code("AIR.EXE", "/HSN-4@1234").unwrap();
        assert_eq!(db.vn_apps_cached().unwrap()[0].native_hook_code.as_deref(), Some("/HSN-4@1234"));

        db.set_vn_image_rating("v36", true).unwrap();
        assert_eq!(db.vn_apps_cached().unwrap()[0].is_adult_image, Some(true));

        let backup = dir.join("backup.sqlite3");
        db.export_to(&backup).unwrap();

        db.delete_vn_app("air.exe").unwrap();
        assert!(db.vn_apps_cached().unwrap().is_empty());
        assert_eq!(db.chinese_filter_for("v36"), None);

        db.restore_from(&backup).unwrap();
        let restored = db.vn_apps_cached().unwrap();
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].filter_chinese, Some(true));
        assert_eq!(restored.to_vec().len(), db.list_vn_apps().unwrap().len());

        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn lines_for_returns_the_newest_lines_oldest_first() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        for index in 0..10 {
            db.insert_line(&TextLine {
                id: format!("l{index}"), content_id: "v1".into(), text: "日本語".into(), chars: 3,
                created_at: format!("2026-01-01T00:00:{index:02}Z"), synced: false,
            }).unwrap();
        }
        // Same instant: insertion order decides, as in `latest_line`.
        db.insert_line(&TextLine {
            id: "tie".into(), content_id: "v1".into(), text: "日本語".into(), chars: 3,
            created_at: "2026-01-01T00:00:09Z".into(), synced: false,
        }).unwrap();
        db.insert_line(&TextLine {
            id: "other".into(), content_id: "v2".into(), text: "日本語".into(), chars: 3,
            created_at: "2026-01-01T00:00:30Z".into(), synced: false,
        }).unwrap();

        let ids = |limit| db.lines_for("v1", limit).unwrap().into_iter().map(|line| line.id).collect::<Vec<_>>();
        assert_eq!(ids(3), vec!["l8", "l9", "tie"]);
        assert_eq!(ids(100).len(), 11);
        assert_eq!(ids(100).first().map(String::as_str), Some("l0"));
        assert_eq!(db.latest_line("v1").unwrap().map(|line| line.id), Some("tie".into()));
    }

    #[test]
    fn cached_text_totals_and_state_match_the_tables() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let direct = |db: &Db, content_id: &str| -> (i64, i64) {
            db.with(|c| c.query_row(
                "SELECT COUNT(*), COALESCE(SUM(chars), 0) FROM text_lines WHERE content_id = ?1",
                rusqlite::params![content_id], |r| Ok((r.get(0)?, r.get(1)?)),
            )).unwrap()
        };
        let line = |id: &str, content_id: &str, chars: i64| TextLine {
            id: id.into(), content_id: content_id.into(), text: "日本語".into(), chars,
            created_at: super::now_iso(), synced: false,
        };
        let check = |db: &Db| for id in ["v1", "v2"] {
            assert_eq!(db.text_totals(id), direct(db, id), "{id}");
        };

        check(&db);
        db.insert_line(&line("a", "v1", 3)).unwrap();
        db.insert_line(&line("b", "v1", 5)).unwrap();
        db.insert_line(&line("c", "v2", 7)).unwrap();
        check(&db);
        // A repeated id is ignored by the table, and by the totals.
        assert!(!db.insert_line(&line("a", "v1", 3)).unwrap());
        check(&db);
        assert_eq!(db.text_totals("v1"), (2, 8));

        db.delete_line("a").unwrap();
        check(&db);
        // The reader's undo puts it back.
        db.insert_line(&line("a", "v1", 3)).unwrap();
        check(&db);
        db.clear_lines("v1").unwrap();
        check(&db);
        assert_eq!(db.text_totals("v1"), (0, 0));
        assert_eq!(db.text_totals("v2"), (1, 7));

        // The state cache follows the statement's COALESCE on the title.
        let stored = |db: &Db| db.with(|c| c.query_row(
            "SELECT timer_seconds, baseline_chars, media_title FROM text_state WHERE content_id = 'v1'",
            [], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, Option<String>>(2)?)),
        )).unwrap();
        assert_eq!(db.get_text_state("v1").timer_seconds, 0);
        db.save_text_state(&super::TextState {
            content_id: "v1".into(), timer_seconds: 60, baseline_chars: 8,
            media_title: Some("AIR".into()), ..Default::default()
        }).unwrap();
        db.save_text_state(&super::TextState {
            content_id: "v1".into(), timer_seconds: 90, baseline_chars: 8, ..Default::default()
        }).unwrap();
        let cached = db.get_text_state("v1");
        assert_eq!((cached.timer_seconds, cached.baseline_chars, cached.media_title), stored(&db));
        assert_eq!(stored(&db), (90, 8, Some("AIR".into())));
    }

    #[test]
    fn only_a_duplicate_column_counts_as_already_migrated() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(super::SCHEMA).unwrap();
        let statement = "ALTER TABLE vn_apps ADD COLUMN filter_chinese INTEGER";
        assert!(super::add_column(&conn, statement));
        let again = conn.execute(statement, []).unwrap_err();
        assert!(super::is_duplicate_column(&again), "{again}");
        assert!(!super::add_column(&conn, statement));
        let missing = conn.execute("ALTER TABLE nope ADD COLUMN x INTEGER", []).unwrap_err();
        assert!(!super::is_duplicate_column(&missing), "{missing}");
        // Migrating twice is a no-op.
        super::migrate(&conn).unwrap();
        super::migrate(&conn).unwrap();
    }

    #[test]
    fn selected_native_hook_is_saved_per_executable() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let app = VnApp {
            exe: "game.exe".into(),
            media_id: "v1".into(),
            media_type: "vn".into(),
            media_title: "Test VN".into(),
            image: None,
            launch_path: None,
            hooker_path: None,
            native_hook_enabled: true,
            native_hook_code: None,
            reader_mode: ReaderMode::Integrated,
            enabled: true,
            is_adult: false,
            is_adult_image: None,
            filter_chinese: None,
            launcher: None,
        };

        db.upsert_vn_app(&app).unwrap();
        db.set_native_hook_code("GAME.EXE", "/HSN-4@1234").unwrap();
        db.upsert_vn_app(&app).unwrap();

        let saved = db.list_vn_apps().unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].native_hook_code.as_deref(), Some("/HSN-4@1234"));
    }

    #[test]
    fn vn_cover_rating_is_cached_without_changing_other_library_fields() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let mut entry: VnApp = serde_json::from_value(serde_json::json!({
            "exe": "game.exe", "media_id": "v1143", "media_type": "vn",
            "media_title": "Majikoi", "enabled": true, "is_adult": true
        })).unwrap();
        assert!(entry.is_adult_image.is_none());
        db.upsert_vn_app(&entry).unwrap();
        db.set_vn_image_rating("v1143", false).unwrap();
        db.upsert_vn_app(&entry).unwrap();
        let cached = db.list_vn_apps().unwrap().remove(0);
        assert_eq!(cached.is_adult_image, Some(false));
        assert!(cached.is_adult);
        assert_eq!(cached.media_title, "Majikoi");
        entry.media_id = "v2".into();
        db.upsert_vn_app(&entry).unwrap();
        assert!(db.list_vn_apps().unwrap()[0].is_adult_image.is_none());
    }

    #[test]
    fn pending_count_matches_the_pending_rows() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        assert_eq!(db.pending_count(), 0);
        db.add_pending("a", "{}", "anime").unwrap();
        db.add_pending("b", "{}", "vn").unwrap();
        db.add_pending("b", "{}", "vn").unwrap();
        assert_eq!(db.pending_count(), 2);
        db.delete_pending("a").unwrap();
        assert_eq!(db.pending_count(), db.list_pending().unwrap().len() as i64);
        assert_eq!(db.pending_count(), 1);
    }

    #[test]
    fn mined_sentence_survives_source_deletion_and_repeated_save() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let line = TextLine {
            id: "line-1".into(),
            content_id: "v1".into(),
            text: "今日は楽しい。".into(),
            chars: 7,
            created_at: super::now_iso(),
            synced: false,
        };
        db.insert_line(&line).unwrap();
        let first = db.mine_line(&line, Some("Game title")).unwrap();
        let second = db.mine_line(&line, Some("Game title")).unwrap();
        assert_eq!(first.id, second.id);
        db.delete_line(&line.id).unwrap();
        assert_eq!(db.mined_sentences().unwrap()[0].text, line.text);
        db.mark_mined_exported(&first.id, 42).unwrap();
        assert_eq!(db.mined_by_id(&first.id).unwrap().unwrap().anki_note_id, Some(42));
    }
}
