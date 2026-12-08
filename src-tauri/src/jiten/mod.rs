//! Optional Jiten (jiten.moe) integration: logs mirrored to the user's Jiten
//! media list (`mirror`) and a JitenReader-style reader in the texthooker, the
//! reading overlay and the manga reader (`reader`).
//!
//! Everything goes through [`active`]: with `jiten_enabled` off (the default),
//! no key, or a key Jiten refused, nothing here runs or reaches the network.
//! The key lives in `kv` and never goes to the UI, which only sees
//! [`JitenStatus`].

pub mod client;
pub mod deck;
pub mod mirror;
pub mod reader;
pub mod store;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::config::Settings;
use crate::state::AppState;
use client::{JitenClient, JitenError};

pub const EVT_STATUS: &str = "jiten://status";
pub const EVT_WORD_STATE: &str = "jiten://word-state";

#[derive(Default)]
pub struct Runtime {
    /// Set when Jiten answers 401/403. Only a new key clears it.
    pub auth_failed: AtomicBool,
    /// Held for a whole mirror drain, like `AppState::outbox_flush`.
    pub mirror_flush: tokio::sync::Mutex<()>,
    pub mirror_wake: tokio::sync::Notify,
    /// The `parseVersion` Jiten parses with now, once known.
    pub parse_version: std::sync::Mutex<Option<String>>,
    /// Known state of each word and when it was read, so a cached parse
    /// only asks `lookup-vocabulary` for states older than a few minutes.
    pub states: std::sync::Mutex<HashMap<(i64, i64), (Vec<i64>, Instant)>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct JitenStatus {
    pub enabled: bool,
    pub has_key: bool,
    /// Jiten refused the key: nothing is sent until a new one is entered.
    pub auth_failed: bool,
    /// `enabled && has_key && !auth_failed`: whether anything of Jiten shows.
    pub active: bool,
    pub mirror_queued: i64,
    pub mirror_failed: i64,
}

/// The one gate every Jiten path checks.
pub fn active(app: &AppHandle, settings: &Settings) -> bool {
    let state = app.state::<AppState>();
    settings.jiten_enabled && !state.jiten.auth_failed.load(Ordering::Acquire) && state.db.jiten_key().is_some()
}

pub fn status(app: &AppHandle, settings: &Settings) -> JitenStatus {
    let state = app.state::<AppState>();
    let has_key = state.db.jiten_key().is_some();
    let auth_failed = state.jiten.auth_failed.load(Ordering::Acquire);
    let (mirror_queued, mirror_failed) = state.db.jiten_counts();
    JitenStatus {
        enabled: settings.jiten_enabled,
        has_key,
        auth_failed,
        active: settings.jiten_enabled && has_key && !auth_failed,
        mirror_queued,
        mirror_failed,
    }
}

pub async fn emit_status(app: &AppHandle) {
    let settings = app.state::<AppState>().settings_snapshot().await;
    let _ = app.emit(EVT_STATUS, status(app, &settings));
}

/// A client for the stored key, or `None` when Jiten is not active.
pub async fn client(app: &AppHandle) -> Option<JitenClient> {
    let state = app.state::<AppState>();
    let settings = state.settings_snapshot().await;
    if !active(app, &settings) {
        return None;
    }
    JitenClient::new(&settings.jiten_api_base_url, &state.db.jiten_key()?).ok()
}

/// Every caller passes its errors through here: a refused key switches the
/// whole integration off until the user enters another one.
pub fn note_error(app: &AppHandle, error: &JitenError) {
    if error.is_auth() {
        let state = app.state::<AppState>();
        if !state.jiten.auth_failed.swap(true, Ordering::AcqRel) {
            log::warn!("Jiten refused the API key: {error}");
            let app = app.clone();
            tauri::async_runtime::spawn(async move { emit_status(&app).await });
        }
    }
}

/// Check `key` against Jiten and keep it. The old key's cache goes with it.
pub async fn set_key(app: &AppHandle, key: &str) -> Result<JitenStatus, String> {
    let state = app.state::<AppState>();
    let settings = state.settings_snapshot().await;
    let client = JitenClient::new(&settings.jiten_api_base_url, key).map_err(|e| e.to_string())?;
    client.verify().await.map_err(|e| match e {
        e if e.is_auth() => "jiten-key-rejected".to_string(),
        e => e.to_string(),
    })?;
    if state.db.jiten_key().as_deref() != Some(key.trim()) {
        let _ = state.db.jiten_forget_account();
        state.jiten.states.lock().unwrap().clear();
    }
    state.db.set_jiten_key(Some(key)).map_err(|e| e.to_string())?;
    state.jiten.auth_failed.store(false, Ordering::Release);
    state.jiten.mirror_wake.notify_one();
    emit_status(app).await;
    Ok(status(app, &settings))
}

pub async fn clear_key(app: &AppHandle) -> Result<JitenStatus, String> {
    let state = app.state::<AppState>();
    state.db.set_jiten_key(None).map_err(|e| e.to_string())?;
    let _ = state.db.jiten_forget_account();
    state.jiten.states.lock().unwrap().clear();
    state.jiten.auth_failed.store(false, Ordering::Release);
    emit_status(app).await;
    let settings = state.settings_snapshot().await;
    Ok(status(app, &settings))
}
