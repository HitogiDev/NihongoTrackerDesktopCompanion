use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::api::MediaHit;
use crate::config::Settings;
use crate::db::{BlacklistEntry, MinedSentence, PendingLog, TextHistoryEntry, TextLine, TextState, VnApp};
use crate::state::{AppState, HookerCommand, HookerState, MediaMatch, NativeGameHookStatus, TrackerSnapshot};
use crate::sync;
use crate::texthooker;

pub type CmdResult<T> = Result<T, String>;

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

// ── settings & auth ────────────────────────────────────────────────────

#[tauri::command]
pub async fn get_settings(state: State<'_, AppState>) -> CmdResult<Settings> {
    Ok(state.settings_snapshot().await)
}

#[tauri::command]
pub fn preview_native_hook_filters(
    filters: crate::text_filters::NativeHookTextFilters,
    text: String,
    reduce_repetitions: Option<bool>,
    filter_chinese: Option<bool>,
) -> crate::text_filters::FilterPreview {
    crate::text_filters::preview(&filters, &text, reduce_repetitions.unwrap_or(false), filter_chinese.unwrap_or(false))
}

#[tauri::command]
pub async fn save_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    mut settings: Settings,
) -> CmdResult<Settings> {
    crate::text_filters::CompiledFilters::compile(&settings.native_hook_text_filters)
        .map_err(|error| crate::i18n::native_filter_error(&settings.language, error.line, &error.message))?;
    settings.discord_app_id = "1378024719672016977".into();
    settings.discord_large_image = "nihongotracker".into();
    settings.reading_overlay.font_size = settings.reading_overlay.font_size.clamp(12, 80);
    settings.reading_overlay.normalize_text_style();
    settings.reading_overlay.opacity = settings.reading_overlay.opacity.min(100);
    settings.reading_overlay.idle_opacity = settings.reading_overlay.idle_opacity.min(100);
    settings.reading_overlay.lookup_delay_ms = settings.reading_overlay.lookup_delay_ms.min(2000);
    if !matches!(settings.reading_overlay.font_weight, 400 | 500 | 600 | 700) {
        settings.reading_overlay.font_weight = 400;
    }
    let previous = state.settings_snapshot().await;
    if settings.manga_owocr_port == 0 {
        settings.manga_owocr_port = crate::manga::ocr::owocr::DEFAULT_PORT;
    }
    let ocr_variant_changed = previous.manga_ocr_variant != settings.manga_ocr_variant;
    let ext_mode_changed = previous.manga_ext_mode != settings.manga_ext_mode;
    let ocr_engine_changed = previous.manga_ocr_engine != settings.manga_ocr_engine || previous.manga_owocr_port != settings.manga_owocr_port;
    let previous_overlay = previous.reading_overlay;
    let shortcuts_changed = previous_overlay.toggle_shortcut != settings.reading_overlay.toggle_shortcut
        || previous_overlay.interaction_shortcut != settings.reading_overlay.interaction_shortcut;
    let topmost_changed = previous_overlay.always_on_top != settings.reading_overlay.always_on_top;
    let screenshot_shortcut_changed = previous.screenshot_shortcut != settings.screenshot_shortcut;
    let previous_screenshot_shortcut = previous.screenshot_shortcut.clone();
    let quick_shot_shortcut_changed = previous.quick_shot_shortcut != settings.quick_shot_shortcut;
    let previous_quick_shot_shortcut = previous.quick_shot_shortcut.clone();
    state.db.save_settings(&settings).map_err(err)?;
    // Suggestions turned on, or a new key: the loop looks again now.
    state.manga.suggest_wake.notify_one();
    if let Some(remote) = state.manga.remote() {
        remote.cache.set_limit(settings.manga_webdav_cache_mb.saturating_mul(1024 * 1024));
    }
    if ocr_variant_changed || ocr_engine_changed {
        if let Some(ocr) = state.manga.ocr() {
            ocr.reload();
        }
    }
    if ext_mode_changed {
        // The other server: the managed one stops if it was running.
        if let Some(suwayomi) = state.manga.suwayomi() {
            tauri::async_runtime::spawn_blocking(move || suwayomi.stop_blocking());
        }
    }
    let (reconnect, language_changed, auth_changed, auto_reconnect_enabled, theme_changed) = {
        let mut current = state.settings.write().await;
        let reconnect = current.texthooker_ws_url != settings.texthooker_ws_url
            || current.texthooker_autoconnect != settings.texthooker_autoconnect;
        let language_changed = current.language != settings.language;
        let auth_changed = current.api_base_url != settings.api_base_url || current.api_key != settings.api_key;
        let auto_reconnect_enabled = !current.auto_reconnect && settings.auto_reconnect;
        let theme_changed = current.theme != settings.theme;
        *current = settings.clone();
        (reconnect, language_changed, auth_changed, auto_reconnect_enabled, theme_changed)
    };

    if theme_changed {
        crate::window_chrome::sync_theme(&app, &settings.theme);
    }

    // The tray menu is built in Rust, so it has to be redrawn by hand.
    if language_changed {
        if let Some(tray) = app.tray_by_id("main-tray") {
            if let Ok(menu) = crate::tray_menu(&app, &settings.language) {
                let _ = tray.set_menu(Some(menu));
            }
        }
    }

    // The settings are in place now: the OCR's status follows the engine.
    if ocr_variant_changed || ocr_engine_changed {
        crate::manga::ocr::emit_status(&app);
    }

    // A new server or key invalidates whatever we matched before.
    state.media_cache.write().await.clear();
    if auth_changed {
        crate::connection::forget(&app);
    }
    crate::local_stats::settings_changed(
        &app,
        settings.offline_stats,
        auth_changed,
        !previous.offline_stats && settings.offline_stats,
    )
    .await;
    // Saving is the only way back from a revoked key, so let the streak
    // reminder try again and drop the streak it read with the old one.
    state
        .streak_auth_failed
        .store(false, std::sync::atomic::Ordering::Release);
    *state.streak.write().await = Default::default();

    if reconnect {
        let session_active = state.tracker.read().await.vn.is_some();
        let reader_visible = app.get_webview_window("texthooker")
            .is_some_and(|window| window.is_visible().unwrap_or(false));
        let cmd = if settings.texthooker_autoconnect && (session_active || reader_visible) {
            HookerCommand::Connect(settings.texthooker_ws_url.clone())
        } else {
            HookerCommand::Disconnect
        };
        let _ = state.hooker_tx.send(cmd);
    }

    #[cfg(desktop)]
    {
        use tauri_plugin_autostart::ManagerExt;
        let manager = app.autolaunch();
        let _ = if settings.autostart {
            manager.enable()
        } else {
            manager.disable()
        };
    }
    // Starts, restarts or tears down the presence — including wiping it when
    // the toggle goes off.
    crate::discord::apply_settings(&app, &settings).await;

    crate::set_overlay_enabled(&app, settings.overlay_enabled);

    if previous.jiten_enabled != settings.jiten_enabled
        || previous.jiten_mirror_logs != settings.jiten_mirror_logs
        || previous.jiten_api_base_url != settings.jiten_api_base_url
    {
        if previous.jiten_api_base_url != settings.jiten_api_base_url {
            let _ = state.db.jiten_forget_account();
            state.jiten.states.lock().unwrap().clear();
            *state.jiten.parse_version.lock().unwrap() = None;
        }
        state.jiten.mirror_wake.notify_one();
        crate::jiten::emit_status(&app).await;
    }

    let _ = app.emit("settings://changed", &settings);
    if !settings.reading_overlay.popup_enabled {
        if crate::reading_overlay::snapshot(&app).popup.is_some_and(|popup| popup.mode == "dictionary") {
            crate::reading_overlay::close_popup(&app);
        }
    }
    if shortcuts_changed { crate::reading_overlay::apply_shortcuts(&app, &settings); }
    // A shortcut that cannot be registered goes back to the previous one, so the
    // saved settings match what works. The error comes after the rest of the save.
    let mut shortcut_failed = false;
    if screenshot_shortcut_changed && !crate::screenshots::apply_shortcut(&app, &settings.screenshot_shortcut) {
        shortcut_failed = true;
        settings.screenshot_shortcut = previous_screenshot_shortcut.clone();
        state.db.save_settings(&settings).map_err(err)?;
        *state.settings.write().await = settings.clone();
        crate::screenshots::apply_shortcut(&app, &settings.screenshot_shortcut);
    }
    if quick_shot_shortcut_changed && !crate::quick_shot::apply_shortcut(&app, &settings.quick_shot_shortcut) {
        shortcut_failed = true;
        settings.quick_shot_shortcut = previous_quick_shot_shortcut;
        state.db.save_settings(&settings).map_err(err)?;
        *state.settings.write().await = settings.clone();
        crate::quick_shot::apply_shortcut(&app, &settings.quick_shot_shortcut);
    }
    if topmost_changed {
        for label in [crate::reading_overlay::LABEL, crate::reading_overlay::POPUP_LABEL,
            crate::reading_overlay::SETTINGS_LABEL] {
            if let Some(window) = app.get_webview_window(label) {
                window.set_always_on_top(settings.reading_overlay.always_on_top).map_err(err)?;
            }
        }
    }
    if auth_changed || auto_reconnect_enabled {
        let handle = app.clone();
        let base_url = settings.api_base_url.clone();
        let api_key = settings.api_key.clone();
        tauri::async_runtime::spawn(async move {
            // Settings saves each keystroke in the URL field. Only verify the
            // final value after typing settles.
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            let latest = handle.state::<AppState>().settings_snapshot().await;
            if latest.api_base_url == base_url && latest.api_key == api_key {
                let _ = crate::connection::check(&handle).await;
            }
        });
    }
    if shortcut_failed {
        return Err("screenshots:errors.shortcut".into());
    }
    Ok(settings)
}

#[tauri::command]
pub async fn verify_api_key(base_url: String, api_key: String) -> CmdResult<Value> {
    let client = crate::api::ApiClient::new(
        format!("{}/api", base_url.trim_end_matches('/')),
        Some(api_key),
    );
    let user = client.verify().await.map_err(err)?;
    if crate::connection::username(&user).is_none() {
        return Err("invalid-user-response".into());
    }
    Ok(user)
}

#[tauri::command]
pub async fn connection_status(app: AppHandle, cached: Option<bool>) -> CmdResult<Value> {
    if cached.unwrap_or(false) {
        if let Some(status) = crate::connection::cached(&app) {
            return Ok(status);
        }
    }
    Ok(crate::connection::check(&app).await)
}

// ── tracker ────────────────────────────────────────────────────────────

#[tauri::command]
pub async fn get_tracker_state(state: State<'_, AppState>) -> CmdResult<TrackerSnapshot> {
    Ok(state.tracker.read().await.clone())
}

/// Log the episode currently on screen without waiting for the threshold.
#[tauri::command]
pub async fn log_current_anime(
    app: AppHandle,
    state: State<'_, AppState>,
    comment: String,
) -> CmdResult<Value> {
    let session = state
        .tracker
        .read()
        .await
        .anime
        .clone()
        .ok_or_else(|| "no anime session detected".to_string())?;
    if session.logged {
        return Err("this episode was already logged".into());
    }

    let settings = state.settings_snapshot().await;
    let outcome = crate::watcher::commit_anime(&app, &session, &settings, true, &comment).await;
    let pending = outcome == crate::watcher::AnimeCommit::Pending;

    // Keep the snapshot honest so the UI stops offering the button.
    if let Some(current) = state.tracker.write().await.anime.as_mut() {
        if current.key == session.key {
            current.logged = true;
            current.pending = pending;
        }
    }
    Ok(json!({ "pending": pending }))
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ProcessEntry {
    pub name: String,
    pub pid: u32,
    pub title: Option<String>,
    /// The novel engine of a program with a window, as the automatic
    /// detection sees it.
    pub engine: Option<String>,
}

/// Visible windows first (that's what the user recognises), then the rest.
/// Among the windows, programs with a novel engine come first.
#[tauri::command]
pub fn list_processes() -> CmdResult<Vec<ProcessEntry>> {
    let mut sys = System::new();
    let refresh = ProcessRefreshKind::new().with_exe(sysinfo::UpdateKind::OnlyIfNotSet);
    #[cfg(not(windows))]
    let refresh = refresh.with_cmd(sysinfo::UpdateKind::OnlyIfNotSet);
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, refresh);

    // The same names the watcher matches the library against.
    let windows = crate::platform::visible_windows();
    let mut entries: Vec<ProcessEntry> = Vec::new();
    let mut seen: std::collections::HashSet<String> = Default::default();

    for w in windows {
        if let Some(process) = sys.process(sysinfo::Pid::from_u32(w.pid)) {
            let name = crate::platform::process_key(process);
            if seen.insert(name.clone()) {
                let exe_path = process.exe();
                let listing = exe_path.map(crate::engines::folder_listing).unwrap_or_default();
                let engine = crate::engines::detect(&name, &w.class, exe_path, &listing).map(|(engine, _)| engine.to_string());
                entries.push(ProcessEntry {
                    name,
                    pid: w.pid,
                    title: Some(w.title),
                    engine,
                });
            }
        }
    }
    // A stable sort keeps the window order inside each group.
    entries.sort_by_key(|entry| entry.engine.is_none());

    for (pid, process) in sys.processes() {
        let name = crate::platform::process_key(process);
        if seen.insert(name.clone()) {
            entries.push(ProcessEntry {
                name,
                pid: pid.as_u32(),
                title: None,
                engine: None,
            });
        }
    }
    Ok(entries)
}

/// Reads one program for the manual add form: a file the user chose (`path`)
/// or a running process (`pid`). A running copy of the file gives its window
/// title too.
#[tauri::command]
pub fn inspect_program(path: Option<String>, pid: Option<u32>) -> CmdResult<crate::program_guess::ProgramGuess> {
    let mut sys = System::new();
    let refresh = ProcessRefreshKind::new().with_exe(sysinfo::UpdateKind::OnlyIfNotSet);
    #[cfg(not(windows))]
    let refresh = refresh.with_cmd(sysinfo::UpdateKind::OnlyIfNotSet);
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, refresh);

    let chosen = path.as_deref().map(str::trim).filter(|text| !text.is_empty()).map(std::path::PathBuf::from);
    let process = match (pid, &chosen) {
        (Some(pid), _) => sys.process(sysinfo::Pid::from_u32(pid)),
        (None, Some(file)) => sys.processes().values().find(|process| process.exe().is_some_and(|exe| exe == file.as_path())),
        (None, None) => return Err("errors.noProgram".into()),
    };
    if pid.is_some() && process.is_none() {
        return Err("errors.programClosed".into());
    }
    let exe_path = chosen.or_else(|| process.and_then(|p| p.exe()).map(|exe| exe.to_path_buf()));
    let exe = match process {
        Some(process) => crate::platform::process_key(process),
        None => exe_path
            .as_ref()
            .and_then(|file| file.file_name())
            .map(|name| name.to_string_lossy().trim_end_matches(".app").to_ascii_lowercase())
            .unwrap_or_default(),
    };
    let window = process.and_then(|process| {
        let pid = process.pid().as_u32();
        crate::platform::visible_windows().into_iter().find(|window| window.pid == pid)
    });
    let listing = exe_path.as_deref().map(crate::engines::folder_listing).unwrap_or_default();
    let steam = exe_path.as_deref().and_then(crate::steam::app_for_exe).map(|app| app.name);
    Ok(crate::program_guess::guess(
        &exe,
        exe_path.as_deref(),
        window.as_ref().map(|w| (w.title.as_str(), w.class.as_str())),
        &listing,
        steam,
    ))
}

// ── mpv setup ──────────────────────────────────────────────────────────

/// The running `player`'s executable, for its `portable_config`.
fn player_exe(player: &str) -> Option<std::path::PathBuf> {
    let mut sys = System::new();
    let refresh = ProcessRefreshKind::new().with_exe(sysinfo::UpdateKind::OnlyIfNotSet);
    #[cfg(not(windows))]
    let refresh = refresh.with_cmd(sysinfo::UpdateKind::OnlyIfNotSet);
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, refresh);
    sys.processes().values().find_map(|process| {
        let key = crate::platform::process_key(process);
        (crate::players::lookup(&key)?.name == player).then(|| process.exe().map(|exe| exe.to_path_buf()))?
    })
}

fn mpv_player(player: &str) -> CmdResult<&str> {
    match player {
        "mpv" | "mpv.net" => Ok(player),
        _ => Err(format!("{player} is not mpv")),
    }
}

/// What enabling mpv's IPC would change, without changing it.
#[tauri::command]
pub async fn mpv_setup_plan(state: State<'_, AppState>, player: String) -> CmdResult<crate::mpv_config::MpvSetup> {
    let player = mpv_player(&player)?.to_string();
    let configured = state.settings_snapshot().await.mpv_ipc_path;
    let env = crate::mpv_config::Env::current(player_exe(&player));
    crate::mpv_config::plan(&env, &player, &configured)
}

/// Adds `input-ipc-server` to `mpv.conf` (or adopts the one there) and points
/// the companion at it. Only ever called after the user said yes.
#[tauri::command]
pub async fn mpv_setup_apply(
    app: AppHandle,
    state: State<'_, AppState>,
    player: String,
) -> CmdResult<crate::mpv_config::MpvSetup> {
    let player = mpv_player(&player)?.to_string();
    let configured = state.settings_snapshot().await.mpv_ipc_path;
    let env = crate::mpv_config::Env::current(player_exe(&player));
    let setup = crate::mpv_config::apply(&env, &player, &configured)?;

    let mut current = state.settings.write().await;
    if current.mpv_ipc_path != setup.ipc_path || !current.use_player_position {
        let mut updated = current.clone();
        updated.mpv_ipc_path = setup.ipc_path.clone();
        updated.use_player_position = true;
        state.db.save_settings(&updated).map_err(err)?;
        *current = updated.clone();
        drop(current);
        let _ = app.emit("settings://changed", updated);
    }
    Ok(setup)
}

// ── pending confirmations ──────────────────────────────────────────────

#[tauri::command]
pub async fn list_pending(state: State<'_, AppState>) -> CmdResult<Vec<Value>> {
    let rows = state.db.list_pending().map_err(err)?;
    Ok(rows.into_iter().map(pending_to_value).collect())
}

fn pending_to_value(p: PendingLog) -> Value {
    json!({
        "id": p.id,
        "createdAt": p.created_at,
        "source": p.source,
        "payload": serde_json::from_str::<Value>(&p.payload).unwrap_or(Value::Null),
    })
}

/// Accept a parked log — optionally with edits made in the UI.
#[tauri::command]
pub async fn confirm_pending(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    payload: Option<Value>,
) -> CmdResult<Value> {
    let stored = state
        .db
        .get_pending(&id)
        .map_err(err)?
        .ok_or_else(|| "pending log not found".to_string())?;

    let mut body = payload
        .unwrap_or_else(|| serde_json::from_str(&stored.payload).unwrap_or(Value::Null));
    if body.get("_detected").is_none() {
        // The UI sends its edited copy without it; the stored one still has it.
        if let Ok(stored) = serde_json::from_str::<Value>(&stored.payload) {
            if let Some(detected) = stored.get("_detected") {
                body["_detected"] = detected.clone();
            }
        }
    }
    keep_route_hint(&mut body, &stored.payload);
    if body.is_object() {
        crate::jiten::mirror::keep_hint(&mut body);
    }
    if let Some(obj) = body.as_object_mut() {
        obj.remove("_detected");
    }

    state.db.delete_pending(&id).map_err(err)?;
    let outbox_id = sync::enqueue_log(&app, &body);
    sync::flush(&app).await;
    let _ = app.emit(sync::EVT_PENDING, json!({ "removed": id }));
    Ok(json!({ "outboxId": outbox_id }))
}

#[tauri::command]
pub async fn discard_pending(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> CmdResult<()> {
    state.db.delete_pending(&id).map_err(err)?;
    let _ = app.emit(sync::EVT_PENDING, json!({ "removed": id }));
    Ok(())
}

// ── outbox ─────────────────────────────────────────────────────────────

#[tauri::command]
pub async fn list_outbox(state: State<'_, AppState>) -> CmdResult<Vec<Value>> {
    let rows = state.db.outbox_all(100).map_err(err)?;
    Ok(rows
        .into_iter()
        .map(|item| {
            json!({
                "id": item.id,
                "kind": item.kind,
                "status": item.status,
                "attempts": item.attempts,
                "lastError": item.last_error,
                "createdAt": item.created_at,
                "payload": serde_json::from_str::<Value>(&item.payload).unwrap_or(Value::Null),
            })
        })
        .collect())
}

#[tauri::command]
pub async fn retry_outbox(app: AppHandle, state: State<'_, AppState>, id: String) -> CmdResult<()> {
    state.db.requeue(&id).map_err(err)?;
    sync::flush(&app).await;
    Ok(())
}

/// Copy the whole local database to `path`. Includes the API key.
#[tauri::command]
pub async fn export_database(state: State<'_, AppState>, path: String) -> CmdResult<()> {
    state.db.export_to(std::path::Path::new(&path)).map_err(err)
}

/// Write every hooked line to `path`: exSTATic's CSV for `.csv`, JSON for `.json`.
/// Returns how many lines went out.
#[tauri::command]
pub async fn export_lines(app: AppHandle, path: String) -> CmdResult<usize> {
    let target = std::path::PathBuf::from(&path);
    let format = crate::line_export::Format::for_path(&target).ok_or("settings:lineExport.badType")?;
    tauri::async_runtime::spawn_blocking(move || {
        let lines = app.state::<AppState>().db.export_lines().map_err(err)?;
        std::fs::write(&target, crate::line_export::render(&lines, format)).map_err(err)?;
        Ok(lines.len())
    })
    .await
    .map_err(err)?
}

/// Replace the local database with a backup and restart, so every loop and
/// cache starts again from what was restored. The current database is kept
/// next to it first, in case the wrong file was picked.
#[tauri::command]
pub async fn restore_database(app: AppHandle, state: State<'_, AppState>, path: String) -> CmdResult<()> {
    let data_dir = app.path().app_data_dir().map_err(err)?;
    {
        let _drain = state.outbox_flush.lock().await;
        state
            .db
            .export_to(&data_dir.join("companion.before-restore.sqlite3"))
            .map_err(err)?;
        state.db.restore_from(std::path::Path::new(&path)).map_err(err)?;
    }
    app.restart();
}

/// Edit a queued or failed log before it goes out.
/// Keeps the `_route` hint of a stored payload in an edited one, unless the
/// UI chose a route (`vnRoute`) or none (`_route: null`).
fn keep_route_hint(body: &mut Value, stored: &str) {
    if body.get("_route").is_none() && body.get("vnRoute").is_none() {
        if let Ok(stored) = serde_json::from_str::<Value>(stored) {
            if let Some(route) = stored.get("_route") {
                body["_route"] = route.clone();
            }
        }
    }
    if body.get("_route").is_some_and(Value::is_null) {
        if let Some(obj) = body.as_object_mut() {
            obj.remove("_route");
        }
    }
}

#[cfg(test)]
mod route_hint_tests {
    use super::keep_route_hint;
    use serde_json::json;

    #[test]
    fn an_edit_keeps_the_hint_unless_it_chose() {
        let stored = r#"{"type":"vn","_route":{"kind":"common"}}"#;
        let mut kept = json!({ "type": "vn" });
        keep_route_hint(&mut kept, stored);
        assert_eq!(kept["_route"], json!({ "kind": "common" }));

        let mut chosen = json!({ "type": "vn", "vnRoute": "r1" });
        keep_route_hint(&mut chosen, stored);
        assert!(chosen.get("_route").is_none());

        let mut none = json!({ "type": "vn", "_route": null });
        keep_route_hint(&mut none, stored);
        assert!(none.get("_route").is_none());
    }
}

#[tauri::command]
pub async fn update_outbox(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    mut payload: Value,
) -> CmdResult<()> {
    if let Some(obj) = payload.as_object_mut() {
        obj.remove("_detected");
    }
    {
        // A drain in flight holds the old payload in memory and would mark the
        // row sent after delivering it, so the edit waits for it to finish.
        let _drain = state.outbox_flush.lock().await;
        if let Some(stored) = state.db.outbox_payload(&id).map_err(err)? {
            keep_route_hint(&mut payload, &stored);
        }
        let updated = state
            .db
            .update_outbox_log(&id, &payload.to_string())
            .map_err(err)?;
        if !updated {
            return Err("this log was already sent".into());
        }
    }
    let _ = app.emit(sync::EVT_OUTBOX, json!({ "queued": state.db.queued_count() }));
    sync::flush(&app).await;
    Ok(())
}

#[tauri::command]
pub async fn delete_outbox(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    state.db.delete_outbox(&id).map_err(err)
}

#[tauri::command]
pub async fn flush_outbox(app: AppHandle) -> CmdResult<()> {
    sync::flush(&app).await;
    sync::sync_text_lines(&app).await;
    Ok(())
}

// ── logs ───────────────────────────────────────────────────────────────

#[tauri::command]
pub async fn create_log(app: AppHandle, payload: Value) -> CmdResult<Value> {
    let id = sync::enqueue_log(&app, &payload);
    sync::flush(&app).await;
    Ok(json!({ "outboxId": id }))
}

#[tauri::command]
pub async fn preview_xp(state: State<'_, AppState>, payload: Value) -> CmdResult<Value> {
    state.client().await.preview_xp(&payload).await.map_err(err)
}

#[tauri::command]
pub async fn recent_logs(state: State<'_, AppState>, limit: Option<u32>) -> CmdResult<Value> {
    let settings = state.settings_snapshot().await;
    let username = settings
        .username
        .clone()
        .ok_or_else(|| "no username configured".to_string())?;
    state
        .client()
        .await
        .recent_logs(&username, limit.unwrap_or(10))
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn ranking(
    state: State<'_, AppState>,
    page: Option<u32>,
    limit: Option<u32>,
    filter: Option<String>,
    time_filter: Option<String>,
    timezone: Option<String>,
    audience: Option<String>,
    medium_type: Option<String>,
    medium_metric: Option<String>,
) -> CmdResult<Value> {
    state
        .client()
        .await
        .ranking(
            page.unwrap_or(1),
            limit.unwrap_or(25),
            filter.as_deref().unwrap_or("userXp"),
            time_filter.as_deref().unwrap_or("all-time"),
            // The server buckets by day in the caller's timezone; the webview
            // knows it (Intl), Rust would have to guess.
            timezone.as_deref().unwrap_or("UTC"),
            audience.as_deref().unwrap_or("all"),
            medium_type.as_deref(),
            medium_metric.as_deref(),
        )
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn activity_feed(
    state: State<'_, AppState>,
    scope: Option<String>,
    before: Option<String>,
    limit: Option<u32>,
) -> CmdResult<Value> {
    state
        .client()
        .await
        .activity_feed(
            scope.as_deref().unwrap_or("following"),
            before.as_deref(),
            limit.unwrap_or(10).clamp(1, 50),
        )
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn friends_immersion_presence(state: State<'_, AppState>) -> CmdResult<Value> {
    state.client().await.friends_immersion_presence().await.map_err(err)
}

/// Whether the streak is about to be lost, for the in-app warning. Shares the
/// reminder loop's cache, so opening the screen repeatedly costs no requests.
#[tauri::command]
pub async fn streak_status(app: AppHandle) -> CmdResult<Option<crate::streak::StreakStatus>> {
    let allowed_age = crate::streak::budget(&app).await;
    crate::streak::refresh(&app, allowed_age).await.map_err(err)
}

/// Today's totals from the logs this computer queued or sent. The day is the
/// account's (`streak.rs`), so the streak answer is asked for through the
/// shared budget; offline, the last known timezone and day start hour are used
/// (UTC and midnight before the first answer).
#[tauri::command]
pub async fn today_summary(app: AppHandle) -> CmdResult<crate::streak::TodaySummary> {
    let allowed_age = crate::streak::budget(&app).await;
    let fresh = crate::streak::refresh(&app, allowed_age).await.ok().flatten();
    let state = app.state::<AppState>();
    let status = match fresh {
        Some(status) => Some(status),
        None => state.streak.read().await.status.clone(),
    };
    let tz = crate::streak::parse_tz(status.as_ref().map_or("UTC", |s| s.timezone.as_str()));
    let day_start_hour = status.as_ref().map_or(0, |s| s.day_start_hour);
    let now = chrono::Utc::now();
    // Two days back covers every timezone's "today"; older rows cannot match.
    let since = (now - chrono::Duration::hours(48)).to_rfc3339();
    let rows = state.db.outbox_logs_since(&since).map_err(err)?;
    let mut summary = crate::streak::summarize_today(&rows, now, tz, day_start_hour);
    if let Some(status) = status {
        summary.streak = Some(status.current_streak);
        summary.streak_today = status.last_day_key.as_deref() == Some(summary.day.as_str());
    }
    Ok(summary)
}

#[tauri::command]
pub async fn user_stats(
    app: AppHandle,
    time_range: Option<String>,
    types: Option<Vec<String>>,
    start: Option<String>,
    end: Option<String>,
) -> CmdResult<Value> {
    let state = app.state::<AppState>();
    let local = crate::local_stats::Query {
        time_range: time_range.unwrap_or_else(|| "total".into()),
        types: types.unwrap_or_default(),
        start,
        end,
    };
    let query = crate::api::stats_query(
        &local.time_range,
        &local.types,
        local.start.as_deref(),
        local.end.as_deref(),
    );
    let settings = state.settings_snapshot().await;
    let username = settings
        .username
        .clone()
        .ok_or_else(|| "no username configured".to_string())?;
    let copy = crate::local_stats::snapshot_for(&app, &settings);
    // Known to be offline: the copy answers without waiting out a timeout.
    if !state.connection_online.load(std::sync::atomic::Ordering::Acquire) {
        if let Some(copy) = &copy {
            return Ok(crate::local_stats::answer(&app, copy, &local));
        }
    }
    match state.client().await.user_stats(&username, &query).await {
        Ok(value) => Ok(value),
        // A rejected key or a bad request is not "offline": only these are.
        Err(error) => match copy {
            Some(copy) if !error.is_permanent() => {
                Ok(crate::local_stats::answer(&app, &copy, &local))
            }
            _ => Err(err(error)),
        },
    }
}

#[tauri::command]
pub async fn local_stats_status(app: AppHandle) -> CmdResult<crate::local_stats::LocalStatsStatus> {
    Ok(crate::local_stats::status(&app).await)
}

/// Download the offline copy now.
#[tauri::command]
pub async fn local_stats_sync(app: AppHandle) -> CmdResult<crate::local_stats::LocalStatsStatus> {
    crate::local_stats::sync(&app).await?;
    Ok(crate::local_stats::status(&app).await)
}

// ── Discord Rich Presence ──────────────────────────────────────────────

/// Exactly what Discord would show right now, decided by the same function the
/// watcher uses — the settings preview is the real thing, not a mock-up.
#[tauri::command]
pub async fn discord_preview(state: State<'_, AppState>) -> CmdResult<Value> {
    let settings = state.settings_snapshot().await;
    let blacklist = state.db.discord_blacklist().unwrap_or_default();
    let snapshot = state.tracker.read().await.clone();
    let decision = crate::discord::decide(&snapshot, &settings, &blacklist, chrono::Utc::now().timestamp());
    let connected = state
        .discord
        .read()
        .await
        .as_ref()
        .is_some_and(|d| d.connected.load(std::sync::atomic::Ordering::Acquire));
    Ok(json!({
        "decision": decision,
        "connected": connected,
    }))
}

#[tauri::command]
pub async fn discord_blacklist(state: State<'_, AppState>) -> CmdResult<Vec<BlacklistEntry>> {
    state.db.discord_blacklist().map_err(err)
}

#[tauri::command]
pub async fn add_discord_blacklist(
    state: State<'_, AppState>,
    entry: BlacklistEntry,
) -> CmdResult<Vec<BlacklistEntry>> {
    if entry.key.trim().is_empty() {
        return Err("an entry needs a media id or an executable".into());
    }
    state.db.add_discord_blacklist(&entry).map_err(err)?;
    state.db.discord_blacklist().map_err(err)
}

#[tauri::command]
pub async fn remove_discord_blacklist(
    state: State<'_, AppState>,
    key: String,
) -> CmdResult<Vec<BlacklistEntry>> {
    state.db.delete_discord_blacklist(&key).map_err(err)?;
    state.db.discord_blacklist().map_err(err)
}

// ── media ──────────────────────────────────────────────────────────────

#[tauri::command]
pub async fn search_media(
    state: State<'_, AppState>,
    query: String,
    media_type: String,
) -> CmdResult<Vec<MediaHit>> {
    state
        .client()
        .await
        .search_media(&query, crate::api::search_type_for(&media_type), 15)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn multi_search_media(
    state: State<'_, AppState>,
    query: String,
) -> CmdResult<Vec<MediaHit>> {
    state.client().await.multi_search(&query, 15).await.map_err(err)
}

/// Pin a detected release title to a specific media entry, so the fuzzy search
/// is skipped from now on.
#[tauri::command]
pub async fn set_title_mapping(
    state: State<'_, AppState>,
    title: String,
    media: MediaMatch,
) -> CmdResult<()> {
    let mut media = media;
    media.manual = true;
    state
        .db
        .set_kv(
            &format!("title_map:{}", title.to_lowercase()),
            &serde_json::to_string(&media).map_err(err)?,
        )
        .map_err(err)?;
    state.media_cache.write().await.clear();
    Ok(())
}

#[tauri::command]
pub async fn list_title_mappings(state: State<'_, AppState>) -> CmdResult<Vec<Value>> {
    let rows = state.db.list_title_map().map_err(err)?;
    Ok(rows
        .into_iter()
        .map(|(title, raw)| {
            json!({
                "title": title,
                "media": serde_json::from_str::<Value>(&raw).unwrap_or(Value::Null),
            })
        })
        .collect())
}

#[tauri::command]
pub async fn delete_title_mapping(state: State<'_, AppState>, title: String) -> CmdResult<()> {
    state
        .db
        .delete_kv(&format!("title_map:{}", title.to_lowercase()))
        .map_err(err)?;
    state.media_cache.write().await.clear();
    Ok(())
}

// ── VN registry ────────────────────────────────────────────────────────

#[tauri::command]
pub async fn list_vn_apps(state: State<'_, AppState>) -> CmdResult<Vec<VnApp>> {
    state.db.list_vn_apps().map_err(err)
}

#[tauri::command]
pub async fn upsert_vn_app(state: State<'_, AppState>, mut app_entry: VnApp) -> CmdResult<Vec<VnApp>> {
    if app_entry.reader_mode == crate::db::ReaderMode::Overlay && app_entry.media_type != "vn" { app_entry.reader_mode = crate::db::ReaderMode::Integrated; }
    if app_entry.reader_mode == crate::db::ReaderMode::Overlay { app_entry.native_hook_enabled = true; }
    state.db.upsert_vn_app(&app_entry).map_err(err)?;
    state.db.list_vn_apps().map_err(err)
}

#[tauri::command]
pub async fn delete_vn_app(state: State<'_, AppState>, exe: String) -> CmdResult<Vec<VnApp>> {
    state.db.delete_vn_app(&exe).map_err(err)?;
    state.db.list_vn_apps().map_err(err)
}

#[tauri::command]
pub async fn select_native_hook(
    app: AppHandle,
    state: State<'_, AppState>,
    exe: String,
    hook_code: String,
) -> CmdResult<()> {
    state.game_hook.select_hook(&exe, &hook_code)?;
    crate::reading_overlay::sync_hook(&app, &state.game_hook.status());
    state.db.set_native_hook_code(&exe, &hook_code).map_err(err)
}

/// Forgets the thread saved for a game: the hook offers every thread again.
#[tauri::command]
pub async fn forget_native_hook(app: AppHandle, state: State<'_, AppState>, exe: String) -> CmdResult<()> {
    state.db.clear_native_hook_code(&exe).map_err(err)?;
    state.game_hook.forget_hook(&exe);
    crate::reading_overlay::sync_hook(&app, &state.game_hook.status());
    Ok(())
}

#[tauri::command]
pub fn launch_program(path: String) -> CmdResult<()> {
    let path = std::path::PathBuf::from(path.trim());
    let has_extension = |wanted: &[&str]| path.extension()
        .is_some_and(|ext| wanted.iter().any(|w| ext.eq_ignore_ascii_case(w)));
    // A macOS app is a folder (`Novel.app`); everything else must be a file.
    let is_app_bundle = cfg!(target_os = "macos") && path.is_dir() && has_extension(&["app"]);
    if !path.is_file() && !is_app_bundle { return Err("errors.programNotFound".into()); }
    // A game runs in its own folder, as from its icon: many engines read
    // their files and write their saves relative to the working directory,
    // which would otherwise be the app's.
    let spawn = |mut command: std::process::Command| {
        if let Some(dir) = path.parent().filter(|dir| dir.is_dir()) {
            command.current_dir(dir);
        }
        command.spawn()
    };
    #[cfg(windows)]
    let result = {
        if has_extension(&["bat", "cmd"]) {
            let mut command = std::process::Command::new("cmd");
            command.args(["/C", path.to_string_lossy().as_ref()]);
            spawn(command)
        } else { spawn(std::process::Command::new(&path)) }
    };
    // `open` launches bundles the way Finder does (and keeps them out of our
    // process group).
    #[cfg(target_os = "macos")]
    let result = if is_app_bundle { std::process::Command::new("open").arg(&path).spawn() }
        else { spawn(std::process::Command::new(&path)) };
    // Desktop entries describe how to start the program rather than being it.
    #[cfg(target_os = "linux")]
    let result = if has_extension(&["desktop"]) { std::process::Command::new("gio").arg("launch").arg(&path).spawn() }
        else { spawn(std::process::Command::new(&path)) };
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    let result = spawn(std::process::Command::new(&path));
    result.map(|_| ()).map_err(err)
}

/// Play from the library: the chosen locale tool, Steam for a Steam game, or
/// a direct start. Errors are i18n keys under `library:`.
#[tauri::command]
pub async fn launch_work(app: AppHandle, state: State<'_, AppState>, exe: String) -> CmdResult<()> {
    let entry = state
        .db
        .list_vn_apps()
        .map_err(err)?
        .into_iter()
        .find(|entry| entry.exe.eq_ignore_ascii_case(&exe))
        .ok_or_else(|| "errors.programNotFound".to_string())?;
    let settings = state.settings_snapshot().await;
    let launch = crate::launcher::plan(
        entry.launch_path.as_deref(),
        entry.launcher.as_deref(),
        settings.locale_emulator_path.as_deref(),
        settings.ntlea_path.as_deref(),
        crate::steam::app_for_exe,
        |path| path.is_file(),
    )
    .map_err(String::from)?;
    match launch {
        crate::launcher::Launch::Direct(path) => launch_program(path.to_string_lossy().to_string()),
        crate::launcher::Launch::Url(url) => {
            use tauri_plugin_opener::OpenerExt;
            app.opener().open_url(url, None::<&str>).map_err(err)
        }
        crate::launcher::Launch::Tool { program, args, dir } => {
            let mut command = std::process::Command::new(program);
            command.args(args);
            if dir.is_dir() {
                command.current_dir(dir);
            }
            command.spawn().map(|_| ()).map_err(err)
        }
    }
}

// ── texthooker ─────────────────────────────────────────────────────────

#[tauri::command]
pub async fn hooker_state(state: State<'_, AppState>) -> CmdResult<HookerState> {
    Ok(state.hooker.read().await.clone())
}

#[tauri::command]
pub async fn hooker_connect(state: State<'_, AppState>, url: Option<String>) -> CmdResult<()> {
    let url = match url {
        Some(u) if !u.trim().is_empty() => u,
        _ => state.settings_snapshot().await.texthooker_ws_url,
    };
    state
        .hooker_tx
        .send(HookerCommand::Connect(url))
        .map_err(err)
}

#[tauri::command]
pub async fn hooker_disconnect(state: State<'_, AppState>) -> CmdResult<()> {
    state.hooker_tx.send(HookerCommand::Disconnect).map_err(err)
}

pub async fn change_native_input_source(app: &AppHandle, content_id: &str, source: &str) -> CmdResult<NativeGameHookStatus> {
    let state = app.state::<AppState>();
    match source {
        "websocket" => state.game_hook.set_websocket(content_id, true),
        "lunahook" => {
            if state.game_hook.status().content_id.as_deref() != Some(content_id) {
                return Err("No active LunaHook session.".into());
            }
            state.game_hook.set_websocket(content_id, false);
            state.hooker_tx.send(HookerCommand::Disconnect).map_err(err)?;
        },
        _ => return Err("Unknown text input source.".into()),
    }
    let status = state.game_hook.status();
    crate::reading_overlay::sync_hook(app, &status);
    let snapshot = {
        let mut tracker = state.tracker.write().await;
        tracker.game_hook = status.clone();
        tracker.clone()
    };
    let _ = app.emit(crate::watcher::EVT_TRACKER, &snapshot);
    crate::native_bridge::publish_status(app, &status).await;
    Ok(status)
}

#[tauri::command]
pub async fn set_hooker_input_source(app: AppHandle, content_id: String, source: String) -> CmdResult<NativeGameHookStatus> {
    let status = change_native_input_source(&app, &content_id, &source).await?;
    if source == "websocket" {
        let state = app.state::<AppState>();
        let url = state.settings_snapshot().await.texthooker_ws_url;
        state.hooker_tx.send(HookerCommand::Connect(url)).map_err(err)?;
    }
    Ok(status)
}

/// Point incoming lines at a session (a media contentId, or a local blank one).
#[tauri::command]
pub async fn set_hooker_session(
    app: AppHandle,
    state: State<'_, AppState>,
    content_id: String,
    title: Option<String>,
    media_type: Option<String>,
) -> CmdResult<HookerState> {
    {
        let mut hooker = state.hooker.write().await;
        hooker.content_id = Some(content_id.clone());
        hooker.content_title = title.clone();
    }
    let existing = state.db.get_text_state(&content_id);
    let (lines, chars) = state.db.text_totals(&content_id);
    state
        .db
        .save_text_state(&TextState {
            content_id: content_id.clone(),
            timer_seconds: existing.timer_seconds,
            baseline_chars: if content_id == "local"
                || existing.baseline_chars != 0
                || existing.baseline_lines != 0
            {
                existing.baseline_chars
            } else {
                chars
            },
            baseline_lines: if content_id == "local"
                || existing.baseline_lines != 0
                || existing.baseline_chars != 0
            {
                existing.baseline_lines
            } else {
                lines
            },
            media_type,
            media_title: title,
        })
        .map_err(err)?;

    let snapshot = state.hooker.read().await.clone();
    let _ = app.emit(texthooker::EVT_STATUS, &snapshot);
    Ok(snapshot)
}

#[tauri::command]
pub async fn hooker_lines(
    state: State<'_, AppState>,
    content_id: String,
    limit: Option<i64>,
) -> CmdResult<Vec<TextLine>> {
    state
        .db
        .lines_for(&content_id, limit.unwrap_or(2000))
        .map_err(err)
}

#[tauri::command]
pub fn mine_line(app: AppHandle, line_id: String) -> CmdResult<MinedSentence> {
    crate::mining::mine_line(&app, &line_id)
}

#[tauri::command]
pub async fn mine_latest_line(app: AppHandle) -> CmdResult<MinedSentence> {
    crate::mining::mine_latest(&app).await
}

#[tauri::command]
pub fn mined_sentences(state: State<'_, AppState>) -> CmdResult<Vec<MinedSentence>> {
    state.db.mined_sentences().map_err(err)
}

#[tauri::command]
pub fn delete_mined_sentence(app: AppHandle, state: State<'_, AppState>, id: String) -> CmdResult<()> {
    let image = state.db.mined_by_id(&id).map_err(err)?.and_then(|sentence| sentence.screenshot_path);
    state.db.delete_mined(&id).map_err(err)?;
    if let (Some(path), Ok(folder)) = (image, app.path().app_data_dir()) {
        let image_path = std::path::Path::new(&path);
        if image_path.parent() == Some(folder.join("mined").as_path()) {
            let _ = std::fs::remove_file(image_path);
        }
    }
    let _ = app.emit(crate::mining::EVT_MINED, json!({ "id": id }));
    Ok(())
}

#[tauri::command]
pub fn mined_screenshot(state: State<'_, AppState>, id: String) -> CmdResult<Option<String>> {
    use base64::Engine;
    let path = state.db.mined_by_id(&id).map_err(err)?.and_then(|sentence| sentence.screenshot_path);
    path.map(|path| std::fs::read(path).map(|bytes| base64::engine::general_purpose::STANDARD.encode(bytes)).map_err(err)).transpose()
}

#[tauri::command]
pub async fn export_mined_to_anki(app: AppHandle, id: String) -> CmdResult<i64> {
    sync::export_mined_to_anki(&app, &id).await
}

#[tauri::command]
pub async fn anki_models(state: State<'_, AppState>) -> CmdResult<Value> {
    sync::anki_models(&state.settings_snapshot().await).await
}

#[tauri::command]
pub async fn anki_model_fields(state: State<'_, AppState>, model: String) -> CmdResult<Value> {
    let settings = state.settings_snapshot().await;
    sync::anki_model_fields(&settings, &model).await
}

#[tauri::command]
pub async fn mine_dictionary_entry(app: AppHandle, state: State<'_, AppState>, word: String, reading: String, meaning: String, sentence: String, line_id: Option<String>, content_id: Option<String>) -> CmdResult<i64> {
    let settings = state.settings_snapshot().await;
    // A manga block is a line once its page is read; looked up before that,
    // it becomes one now, so the card still has its sentence and its work.
    if let Some(id) = line_id.clone().filter(|id| crate::manga::session::parse_line_id(id).is_some()) {
        let found = tauri::async_runtime::spawn_blocking(move || crate::manga::session::ensure_line(&app, &id))
            .await
            .map_err(err)?;
        if let Some(found) = found {
            let (line, title) = found?;
            return sync::add_dictionary_note(&settings, &word, &reading, &meaning, &line.text, &title).await;
        }
    }
    if let Some(line_id) = line_id {
        let (sentence, title) = dictionary_line_context(&state.db, &line_id, content_id.as_deref())?;
        return sync::add_dictionary_note(&settings, &word, &reading, &meaning, &sentence, &title).await;
    }
    let hooker = state.hooker.read().await.clone();
    let latest_sentence = hooker.content_id.as_deref().and_then(|content_id| state.db.latest_line(content_id).ok().flatten()).map(|line| line.text).unwrap_or(sentence);
    sync::add_dictionary_note(&settings, &word, &reading, &meaning, &latest_sentence, hooker.content_title.as_deref().unwrap_or("")).await
}

#[tauri::command]
pub fn hooker_latest_line(state: State<'_, AppState>, content_id: String) -> CmdResult<Option<TextLine>> {
    state.db.latest_line(&content_id).map_err(err)
}

fn dictionary_line_context(db: &crate::db::Db, line_id: &str, content_id: Option<&str>) -> CmdResult<(String, String)> {
    let line = db.line_by_id(line_id).map_err(err)?.ok_or("errors.lineNotFound")?;
    if content_id.is_some_and(|id| id != line.content_id) { return Err("Line belongs to another work".into()); }
    let title = db.get_text_state(&line.content_id).media_title.unwrap_or_default();
    Ok((line.text, title))
}

#[cfg(test)]
mod dictionary_context_tests {
    use super::*;

    #[test]
    fn mining_keeps_the_consulted_sentence_and_work_after_new_lines() {
        let db = crate::db::Db::open(std::path::Path::new(":memory:")).unwrap();
        db.save_text_state(&TextState { content_id: "v1".into(), media_title: Some("First VN".into()), ..Default::default() }).unwrap();
        let original = TextLine { id: "first".into(), content_id: "v1".into(), text: "最初の文章。".into(), chars: 5, created_at: "2026-10-03T12:00:00Z".into(), synced: false };
        db.insert_line(&original).unwrap();
        db.insert_line(&TextLine { id: "next".into(), text: "次の文章。".into(), created_at: "2026-10-03T12:00:01Z".into(), ..original.clone() }).unwrap();
        db.insert_line(&TextLine { id: "other".into(), content_id: "v2".into(), ..original.clone() }).unwrap();
        assert_eq!(dictionary_line_context(&db, "first", Some("v1")).unwrap(), (original.text, "First VN".into()));
        assert!(dictionary_line_context(&db, "first", Some("v2")).is_err());
        assert!(dictionary_line_context(&db, "missing", Some("v1")).is_err());
    }
}

#[tauri::command]
pub fn reading_overlay_state(app: AppHandle) -> crate::reading_overlay::OverlayState {
    crate::reading_overlay::snapshot(&app)
}

#[tauri::command]
pub async fn reading_overlay_action(app: AppHandle, action: String, popup: bool) -> CmdResult<()> {
    match action.as_str() {
        "ready" => crate::reading_overlay::ready(&app, popup),
        "toggle" => crate::reading_overlay::toggle(&app),
        "show" => crate::reading_overlay::show(&app),
        "hide" => crate::reading_overlay::hide(&app),
        "interaction" => crate::reading_overlay::toggle_interaction(&app)?,
        "close-popup" => crate::reading_overlay::close_popup(&app),
        "settings" => {
            crate::reading_overlay::opening_settings(&app);
            if let Err(error) = open_aux_window_inner(&app, crate::reading_overlay::SETTINGS_LABEL).await {
                crate::reading_overlay::settings_closed(&app);
                return Err(error);
            }
        }
        _ => return Err("Unknown overlay action".into()),
    }
    Ok(())
}

#[tauri::command]
pub async fn reading_overlay_popup(app: AppHandle, mode: String, line_id: Option<String>, offset: usize, x: f64, y: f64, vertical: Option<bool>, anchor: Option<crate::reading_overlay::PopupAnchor>) -> CmdResult<()> {
    if mode == "dictionary" && !app.state::<AppState>().settings_snapshot().await.reading_overlay.popup_enabled {
        return Err("Dictionary popup disabled".into());
    }
    crate::reading_overlay::open_popup(&app, &mode, line_id.as_deref(), offset, x, y, vertical.unwrap_or(false), anchor)
}

#[tauri::command]
pub async fn reading_overlay_select_hook(app: AppHandle, pid: u32, content_id: String, started_at: String, hook_code: String) -> CmdResult<()> {
    let view = crate::reading_overlay::snapshot(&app);
    let target = view.target.ok_or("No active VN")?;
    let state = app.state::<AppState>();
    let tracker = state.tracker.read().await.clone();
    if target.pid != pid || target.content_id != content_id || target.started_at != started_at || crate::reading_overlay::selected_session(&tracker, &target).is_none() {
        return Err("Session changed".into());
    }
    state.game_hook.select_hook(&target.exe, &hook_code)?;
    crate::reading_overlay::sync_hook(&app, &state.game_hook.status());
    state.db.set_native_hook_code(&target.exe, &hook_code).map_err(err)
}

#[tauri::command]
pub async fn overlay_open_main(app: AppHandle, destination: String) -> CmdResult<()> {
    if destination == "/texthooker" {
        return open_work_texthooker(app, None, false).await;
    }
    crate::open_main_with(&app, "overlay://navigate", &destination);
    Ok(())
}

/// What a freshly built main window was opened for (a route, or `/log`), if
/// anything. Taken once: the page asks right after attaching its listeners.
#[tauri::command]
pub fn take_main_intent(state: State<'_, AppState>) -> Option<String> {
    state.main_intent.lock().unwrap().take()
}

#[tauri::command]
pub async fn open_aux_window(app: AppHandle, kind: String) -> CmdResult<()> {
    open_aux_window_inner(&app, &kind).await
}

#[tauri::command]
pub async fn open_work_texthooker(
    app: AppHandle,
    content_id: Option<String>,
    allow_starting_session: bool,
) -> CmdResult<()> {
    let state = app.state::<AppState>();
    let active_content_id = state.tracker.read().await.vn.as_ref().map(|session| session.content_id.clone());
    let requested_content_id = if allow_starting_session {
        content_id.as_deref()
    } else {
        browser_reader_content(content_id.as_deref(), active_content_id.as_deref())
    };
    let Some(content_id) = requested_content_id.map(str::to_string) else {
        return open_aux_window_inner(&app, "texthooker").await;
    };
    let entry = state.db.list_vn_apps().map_err(err)?.into_iter().find(|entry| entry.media_id == content_id);
    if allow_starting_session && entry.as_ref().is_some_and(|entry| entry.reader_mode == crate::db::ReaderMode::Overlay) {
        return Ok(());
    }
    if let Some(entry) = entry.filter(|entry| entry.reader_mode == crate::db::ReaderMode::Browser) {
        use tauri_plugin_opener::OpenerExt;
        let settings = state.settings_snapshot().await;
        let bridge = if entry.native_hook_enabled {
            Some(crate::native_bridge::endpoint(&app, &content_id).await?)
        } else { None };
        let url = crate::native_bridge::reader_url(&settings.api_base_url, &content_id, bridge.as_deref())?;
        app.opener().open_url(url, None::<&str>).map_err(err)
    } else {
        open_aux_window_inner(&app, "texthooker").await
    }
}

fn browser_reader_content<'a>(requested: Option<&str>, active: Option<&'a str>) -> Option<&'a str> {
    active.filter(|active| requested.is_none_or(|requested| requested == *active))
}

#[cfg(test)]
mod reader_tests {
    use super::browser_reader_content;

    #[test]
    fn closed_game_opens_integrated_reader_even_with_a_previous_session() {
        assert_eq!(browser_reader_content(None, None), None);
        assert_eq!(browser_reader_content(Some("v17"), None), None);
        assert_eq!(browser_reader_content(None, Some("v17")), Some("v17"));
        assert_eq!(browser_reader_content(Some("v17"), Some("v18")), None);
    }
}

// WebView2 window creation must run outside the synchronous IPC callback so
// its initialization can keep processing messages on the UI thread.
pub(crate) async fn open_aux_window_inner(app: &AppHandle, kind: &str) -> CmdResult<()> {
    let (label, width, height, min_width, min_height) = match kind {
        "settings" => ("settings", 900.0, 760.0, 560.0, 480.0),
        "reading-overlay-settings" => ("reading-overlay-settings", 680.0, 720.0, 420.0, 440.0),
        "texthooker" => ("texthooker", 1100.0, 760.0, 760.0, 480.0),
        crate::manga::reader::LABEL => (crate::manga::reader::LABEL, 1180.0, 860.0, 520.0, 420.0),
        _ => return Err("unknown companion window".to_string()),
    };

    if let Some(window) = app.get_webview_window(label) {
        // A Settings window built by an older version (hidden, not closed)
        // may still be on top.
        if kind == "settings" {
            let _ = window.set_always_on_top(false);
        }
        window.show().map_err(err)?;
        window.unminimize().map_err(err)?;
        window.set_focus().map_err(err)?;
        if kind == "texthooker" {
            texthooker::autoconnect(app).await;
        }
        return Ok(());
    }

    let settings = app.state::<AppState>().settings_snapshot().await;
    let builder = tauri::WebviewWindowBuilder::new(app, label, tauri::WebviewUrl::default())
        .title(crate::i18n::aux_window_title(&settings.language, kind))
        .inner_size(width, height)
        .min_inner_size(min_width, min_height)
        .resizable(true)
        .center();
    let builder = crate::window_chrome::themed(builder, &settings.theme);
    // Only the reading overlay's own settings sit above its dictionary
    // popup. The app's Settings is an ordinary window: never on top.
    let builder = if kind == crate::reading_overlay::SETTINGS_LABEL {
        let builder = builder.always_on_top(settings.reading_overlay.always_on_top);
        if let Some(popup) = app.get_webview_window(crate::reading_overlay::POPUP_LABEL) {
            // Owned settings stay above the dictionary without changing the overlay's visibility.
            builder.parent(&popup).map_err(err)?
        } else { builder }
    } else { builder };
    builder.build().map_err(err)?;
    if kind == "texthooker" {
        texthooker::autoconnect(app).await;
    }
    Ok(())
}

#[tauri::command]
pub fn set_session_paused(state: State<'_, AppState>, paused: bool) -> CmdResult<()> {
    state.session_paused.store(paused, std::sync::atomic::Ordering::Release);
    Ok(())
}

#[tauri::command]
pub async fn hooker_totals(state: State<'_, AppState>, content_id: String) -> CmdResult<Value> {
    let (lines, chars) = state.db.text_totals(&content_id);
    let st = state.db.get_text_state(&content_id);
    Ok(json!({
        "lines": lines,
        "chars": chars,
        "timerSeconds": st.timer_seconds,
        "baselineChars": st.baseline_chars,
        "baselineLines": st.baseline_lines,
        "sessionChars": (chars - st.baseline_chars).max(0),
        "sessionLines": (lines - st.baseline_lines).max(0),
        "mediaTitle": st.media_title,
        "mediaType": st.media_type,
    }))
}

#[tauri::command]
pub async fn hooker_context(state: State<'_, AppState>, content_id: String) -> CmdResult<Value> {
    Ok(crate::text_cache::context(&state, &content_id).await)
}

#[tauri::command]
pub fn refresh_hooker_context(app: AppHandle, content_id: String) {
    crate::text_cache::request_refresh(&app, content_id, true);
}

#[tauri::command]
pub async fn hooker_ingest(app: AppHandle, text: String) -> CmdResult<()> {
    texthooker::ingest(&app, &text, texthooker::IngestSource::Socket).await;
    Ok(())
}

/// The reader owns its clock; ingestion needs to know whether it is running to
/// honour the "allow during pause" and autostart settings.
#[tauri::command]
pub async fn hooker_set_timer_active(state: State<'_, AppState>, active: bool) -> CmdResult<()> {
    state
        .hooker_timer_active
        .store(active, std::sync::atomic::Ordering::Release);
    Ok(())
}

/// Start or switch to a real media session without moving lines out of the
/// free-form session. Each session keeps its own text buffer and timer.
#[tauri::command]
pub async fn hooker_attach_media(
    app: AppHandle,
    state: State<'_, AppState>,
    content_id: String,
    title: String,
    media_type: String,
) -> CmdResult<HookerState> {
    let target = state.db.get_text_state(&content_id);
    state
        .db
        .save_text_state(&TextState {
            content_id: content_id.clone(),
            timer_seconds: target.timer_seconds,
            baseline_chars: target.baseline_chars,
            baseline_lines: target.baseline_lines,
            media_type: Some(media_type),
            media_title: Some(title.clone()),
        })
        .map_err(err)?;

    {
        let mut hooker = state.hooker.write().await;
        hooker.content_id = Some(content_id.clone());
        hooker.content_title = Some(title);
    }
    let snapshot = state.hooker.read().await.clone();
    let _ = app.emit(texthooker::EVT_STATUS, &snapshot);
    Ok(snapshot)
}

/// Put a deleted line back (the reader's undo).
#[tauri::command]
pub async fn hooker_restore_line(state: State<'_, AppState>, line: TextLine) -> CmdResult<()> {
    state.db.insert_line(&line).map_err(err)?;
    Ok(())
}

#[tauri::command]
pub async fn hooker_history(
    state: State<'_, AppState>,
    content_id: String,
) -> CmdResult<Vec<TextHistoryEntry>> {
    state.db.text_history(&content_id).map_err(err)
}

#[tauri::command]
pub async fn hooker_delete_line(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    state.db.delete_line(&id).map_err(err)
}

#[tauri::command]
pub async fn hooker_clear(state: State<'_, AppState>, content_id: String) -> CmdResult<()> {
    state.db.clear_lines(&content_id).map_err(err)?;
    let mut st = state.db.get_text_state(&content_id);
    st.baseline_chars = 0;
    st.baseline_lines = 0;
    state.db.save_text_state(&st).map_err(err)
}

#[tauri::command]
pub async fn hooker_set_timer(
    app: AppHandle,
    state: State<'_, AppState>,
    content_id: String,
    seconds: i64,
    update_detected_session: Option<bool>,
) -> CmdResult<()> {
    let mut tracker = state.tracker.write().await;
    let mut st = state.db.get_text_state(&content_id);
    st.timer_seconds = seconds.max(0);
    state.db.save_text_state(&st).map_err(err)?;
    let changed = if update_detected_session == Some(true) {
        tracker.vn.as_mut().filter(|session| session.content_id == content_id).map(|session| {
            let edit = crate::state::VnTimerEdit {
                pid: session.pid, content_id: session.content_id.clone(), started_at: session.started_at.clone(), seconds: st.timer_seconds as u64,
            };
            edit.apply(session);
            *state.vn_timer_edit.lock().unwrap() = Some(edit);
        }).is_some()
    } else { false };
    let snapshot = tracker.clone();
    drop(tracker);
    if changed { let _ = app.emit(crate::watcher::EVT_TRACKER, snapshot); }
    Ok(())
}

#[tauri::command]
pub async fn list_text_sessions(state: State<'_, AppState>) -> CmdResult<Vec<Value>> {
    let mut states = state.db.list_text_states().map_err(err)?;
    if !states.iter().any(|session| session.content_id == "local") {
        states.push(state.db.get_text_state("local"));
    }
    states.sort_by_key(|session| session.content_id != "local");
    Ok(states
        .into_iter()
        .map(|s| {
            let (lines, chars) = state.db.text_totals(&s.content_id);
            json!({
                "contentId": s.content_id,
                "mediaTitle": s.media_title,
                "mediaType": s.media_type,
                "timerSeconds": s.timer_seconds,
                "lines": lines,
                "chars": chars,
                "sessionChars": (chars - s.baseline_chars).max(0),
                "sessionLines": (lines - s.baseline_lines).max(0),
            })
        })
        .collect())
}

/// Turn the accumulated texthooker session into a log and reset the baseline —
/// the same flow as `handleLogSession` in the web client.
#[derive(Deserialize)]
pub struct LogSessionArgs {
    pub content_id: String,
    pub media_type: String,
    pub description: String,
    #[serde(default)]
    pub comment: String,
    pub chars: i64,
    pub seconds: i64,
    pub intelligence: Option<Value>,
}

#[tauri::command]
pub async fn log_text_session(
    app: AppHandle,
    state: State<'_, AppState>,
    args: LogSessionArgs,
) -> CmdResult<Value> {
    let minutes = (args.seconds / 60).max(0);
    if minutes == 0 && args.chars == 0 {
        return Err("nothing to log yet".into());
    }

    let mut payload = json!({
        "type": args.media_type,
        "mediaId": args.content_id,
        "mediaTitle": args.description,
        "description": if args.comment.trim().is_empty() { args.description.as_str() } else { args.comment.trim() },
        "date": chrono::Utc::now().to_rfc3339(),
    });
    if minutes > 0 {
        payload["time"] = json!(minutes);
    }
    if args.chars > 0 {
        payload["chars"] = json!(args.chars);
    }

    let outbox_id = sync::enqueue_log(&app, &payload);

    let speed = if args.seconds > 0 {
        (args.chars as f64 * 3600.0 / args.seconds as f64).round() as i64
    } else {
        0
    };
    let logged_at = crate::db::now_iso();
    let previous = state.db.get_text_state(&args.content_id);
    let (lines, chars) = state.db.text_totals(&args.content_id);
    let history = json!({
        "contentId": args.content_id,
        "entry": {
            "isShared": false,
            "connectedUsersCount": 0,
            "charactersLogged": args.chars,
            "readingSpeed": speed,
            "sessionSeconds": args.seconds,
            "linesLogged": (lines - previous.baseline_lines).max(0),
            "loggedAt": logged_at,
        }
    });
    let _ = state
        .db
        .enqueue(&sync::new_id(), "texthooker_history", &history.to_string());

    let _ = state.db.add_text_history(&TextHistoryEntry {
        id: sync::new_id(),
        content_id: args.content_id.clone(),
        logged_at,
        chars: args.chars,
        lines: (lines - previous.baseline_lines).max(0),
        seconds: args.seconds,
        speed,
        intelligence: args.intelligence,
    });
    let mut st = state.db.get_text_state(&args.content_id);
    st.baseline_chars = chars;
    st.baseline_lines = lines;
    st.timer_seconds = 0;
    let _ = state.db.save_text_state(&st);

    sync::flush(&app).await;
    Ok(json!({ "outboxId": outbox_id }))
}

// ── misc ───────────────────────────────────────────────────────────────

#[tauri::command]
pub async fn media_detail(
    state: State<'_, AppState>,
    media_type: String,
    content_id: String,
) -> CmdResult<Value> {
    state
        .client()
        .await
        .media_detail(crate::api::search_type_for(&media_type), &content_id)
        .await
        .map_err(err)
}

/// Pull the server-side texthooker session (lines + timer) for a media entry.
#[tauri::command]
pub async fn remote_text_session(
    state: State<'_, AppState>,
    content_id: String,
) -> CmdResult<Value> {
    state.client().await.get_session(&content_id).await.map_err(err)
}

// ── offline dictionary ────────────────────────────────────────────────

#[tauri::command]
pub fn dictionary_list(state: State<'_, AppState>) -> CmdResult<Vec<crate::dictionary::DictionarySummary>> {
    Ok(state.dictionaries.list())
}

#[tauri::command]
pub async fn dictionary_import(
    state: State<'_, AppState>,
    path: String,
) -> CmdResult<crate::dictionary::DictionarySummary> {
    let dictionaries = state.dictionaries.clone();
    tauri::async_runtime::spawn_blocking(move || {
        dictionaries.import_zip(std::path::Path::new(&path))
    })
    .await
    .map_err(err)?
}

#[tauri::command]
pub fn dictionary_remove(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    state.dictionaries.remove(&id)
}

#[tauri::command]
pub async fn dictionary_lookup(
    state: State<'_, AppState>,
    text: String,
    offset: Option<usize>,
    max_results: Option<usize>,
) -> CmdResult<crate::dictionary::LookupResponse> {
    let dictionaries = state.dictionaries.clone();
    tauri::async_runtime::spawn_blocking(move || {
        dictionaries.lookup(&text, offset.unwrap_or(0), max_results.unwrap_or(12))
    })
    .await
    .map_err(err)?
}

// ── Jiten ──────────────────────────────────────────────────────────────

#[tauri::command]
pub async fn jiten_status(app: AppHandle, state: State<'_, AppState>) -> CmdResult<crate::jiten::JitenStatus> {
    let settings = state.settings_snapshot().await;
    Ok(crate::jiten::status(&app, &settings))
}

/// Checks the key against Jiten before keeping it. The key never comes back.
#[tauri::command]
pub async fn jiten_set_key(app: AppHandle, key: String) -> CmdResult<crate::jiten::JitenStatus> {
    crate::jiten::set_key(&app, &key).await
}

#[tauri::command]
pub async fn jiten_clear_key(app: AppHandle) -> CmdResult<crate::jiten::JitenStatus> {
    crate::jiten::clear_key(&app).await
}

#[tauri::command]
pub async fn jiten_parse(app: AppHandle, texts: Vec<String>) -> CmdResult<crate::jiten::reader::JitenParse> {
    crate::jiten::reader::parse(&app, texts).await
}

#[tauri::command]
pub async fn jiten_word_action(
    app: AppHandle,
    word_id: i64,
    reading_index: i64,
    action: crate::jiten::reader::JitenAction,
    sentence: Option<String>,
    content_id: Option<String>,
) -> CmdResult<crate::jiten::reader::JitenWordState> {
    crate::jiten::reader::word_action(&app, word_id, reading_index, action, sentence, content_id).await
}

#[tauri::command]
pub async fn jiten_study_decks(app: AppHandle) -> CmdResult<Vec<crate::jiten::reader::JitenStudyDeck>> {
    crate::jiten::reader::study_decks(&app).await
}

#[tauri::command]
pub async fn jiten_retry_mirror(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    state.db.jiten_retry_failed().map_err(err)?;
    state.jiten.mirror_wake.notify_one();
    crate::jiten::emit_status(&app).await;
    Ok(())
}

#[tauri::command]
pub fn platform_supported() -> bool {
    crate::platform::supported()
}

/// The update found by the last check, if any. No network.
#[tauri::command]
pub fn pending_update(app: AppHandle) -> Option<crate::updater::UpdateInfo> {
    crate::updater::pending(&app)
}

/// Asks GitHub for a newer release now, whatever the background schedule.
#[tauri::command]
pub async fn check_for_update(app: AppHandle) -> CmdResult<Option<crate::updater::UpdateInfo>> {
    crate::updater::check(&app).await
}

/// Installs the release found by the last check and restarts. Progress goes out
/// as `updater://progress`.
#[tauri::command]
pub async fn install_update(app: AppHandle) -> CmdResult<()> {
    crate::updater::install(&app).await
}

#[tauri::command]
pub fn platform_capabilities() -> crate::platform::Capabilities {
    crate::platform::capabilities()
}

/// macOS: shows the Screen Recording prompt that unlocks window titles. Returns
/// whether titles are readable now (macOS only applies a grant after restart).
#[tauri::command]
pub fn request_window_titles_permission() -> bool {
    crate::platform::request_window_titles_permission()
}

#[tauri::command]
pub fn parse_release_name(name: String) -> Value {
    serde_json::to_value(crate::parser::parse(&name)).unwrap_or(Value::Null)
}

// ── manga ──────────────────────────────────────────────────────────────

#[tauri::command]
pub fn manga_sources(state: State<'_, AppState>) -> CmdResult<Vec<crate::manga::store::MangaSource>> {
    state.db.manga_sources().map_err(err)
}

/// Adds a folder to the manga library and scans it. Errors are codes the UI
/// translates: `not-a-folder`, `already-added`.
#[tauri::command]
pub async fn manga_add_local_root(app: AppHandle, path: String) -> CmdResult<crate::manga::library::ScanSummary> {
    let root = std::path::PathBuf::from(&path);
    {
        let state = app.state::<AppState>();
        let existing: Vec<std::path::PathBuf> = state
            .db
            .manga_sources()
            .map_err(err)?
            .into_iter()
            .filter(|source| source.kind == crate::manga::store::SOURCE_LOCAL)
            .map(|source| source.url.into())
            .collect();
        crate::manga::library::check_new_root(&root, &existing).map_err(str::to_string)?;
        let name = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.clone());
        state
            .db
            .add_manga_source(&uuid::Uuid::new_v4().to_string(), crate::manga::store::SOURCE_LOCAL, &name, &path)
            .map_err(err)?;
    }
    crate::manga::library::rescan(&app, true).await
}

/// Forgets a library root and its series. The files are not touched.
#[tauri::command]
pub async fn manga_remove_source(app: AppHandle, id: String) -> CmdResult<()> {
    let state = app.state::<AppState>();
    let volumes = state.db.delete_manga_source(&id).map_err(err)?;
    if let Some(remote) = state.manga.remote() {
        remote.remove_offline(&volumes);
    }
    if let Ok(cache_dir) = app.path().app_cache_dir() {
        let db = state.db.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || {
            crate::manga::thumbs::purge(&cache_dir, &volumes);
            crate::manga::thumbs::sweep_library_covers(&db, &cache_dir);
        })
        .await;
    }
    let _ = app.emit(crate::manga::library::LIBRARY_CHANGED, ());
    Ok(())
}

/// Rescans the local roots. `force` is the user's button; opening the screen
/// passes `false` and is skipped if a scan ran a moment ago.
#[tauri::command]
pub async fn manga_rescan(app: AppHandle, force: Option<bool>) -> CmdResult<crate::manga::library::ScanSummary> {
    let force = force.unwrap_or(false);
    // Servers sync in the background: a slow one does not hold the folders up.
    crate::manga::webdav::sync::sync_all_later(&app, false, !force);
    crate::manga::library::rescan(&app, force).await
}

/// Marks the sources being synced right now.
fn with_sync_state(state: &AppState, mut sources: Vec<crate::manga::store::MangaSource>) -> Vec<crate::manga::store::MangaSource> {
    let syncing = state.manga.webdav_syncing.lock().unwrap();
    for source in &mut sources {
        source.syncing = syncing.contains(&source.id);
    }
    sources
}

/// The credentials a WebDAV form sends: new ones, or `None` to keep what the
/// source has (the form never sees them, so it cannot send them back).
fn webdav_client_for(
    state: &AppState,
    url: &str,
    auth: Option<crate::manga::webdav::client::Auth>,
    source_id: Option<&str>,
) -> Result<(reqwest::Url, crate::manga::webdav::client::Auth), String> {
    use crate::manga::webdav::client::{parse_base_url, Auth};
    let (url, from_url) = parse_base_url(url).map_err(|e| e.code().to_string())?;
    let auth = match auth {
        Some(auth) => auth,
        None => from_url
            .or_else(|| {
                let id = source_id?;
                let row = state.db.manga_source_row(id).ok()??;
                Some(Auth::from_json(row.auth_json.as_deref()))
            })
            .unwrap_or_default(),
    };
    Ok((url, auth))
}

/// "Test connection": lists the server and counts the series it would add.
/// Errors are codes (`offline`, `unauthorized`, `not-webdav`, `invalid-url`…).
#[tauri::command]
pub async fn manga_webdav_test(
    state: State<'_, AppState>,
    url: String,
    auth: Option<crate::manga::webdav::client::Auth>,
    source_id: Option<String>,
) -> CmdResult<crate::manga::webdav::sync::WebdavProbe> {
    let (url, auth) = webdav_client_for(&state, &url, auth, source_id.as_deref())?;
    let client = crate::manga::webdav::client::Client::new(url, auth);
    crate::manga::webdav::sync::probe(&client).await.map_err(|e| e.code().to_string())
}

/// Adds a WebDAV source, or edits one (`source_id`), after checking that the
/// server answers; then syncs it in the background. Returns its id.
#[tauri::command]
pub async fn manga_webdav_save(
    app: AppHandle,
    source_id: Option<String>,
    name: String,
    url: String,
    auth: Option<crate::manga::webdav::client::Auth>,
) -> CmdResult<String> {
    use crate::manga::store::SOURCE_WEBDAV;
    let state = app.state::<AppState>();
    let (url, auth) = webdav_client_for(&state, &url, auth, source_id.as_deref())?;
    let client = crate::manga::webdav::client::Client::new(url.clone(), auth.clone());
    crate::manga::webdav::sync::probe(&client).await.map_err(|e| e.code().to_string())?;
    let name = Some(name.trim().to_string()).filter(|name| !name.is_empty()).unwrap_or_else(|| url.host_str().unwrap_or("WebDAV").to_string());
    let id = match source_id {
        Some(id) => {
            let row = state.db.manga_source_row(&id).map_err(err)?.filter(|row| row.kind == SOURCE_WEBDAV).ok_or("not-found")?;
            if !state.db.update_manga_source(&row.id, &name, url.as_str()).map_err(err)? {
                return Err("not-found".into());
            }
            row.id
        }
        None => {
            let id = uuid::Uuid::new_v4().to_string();
            state.db.add_manga_source(&id, SOURCE_WEBDAV, &name, url.as_str()).map_err(err)?;
            id
        }
    };
    state.db.set_manga_source_auth(&id, auth.to_json().as_deref()).map_err(err)?;
    let _ = state.db.set_manga_source_status(&id, None, false);
    let _ = app.emit(crate::manga::library::LIBRARY_CHANGED, ());
    let background = app.clone();
    let sync_id = id.clone();
    tauri::async_runtime::spawn(async move {
        let _ = crate::manga::webdav::sync::sync_source(&background, &sync_id, true, false).await;
    });
    Ok(id)
}

/// Lists a WebDAV source again. `force` lists every series, not only the
/// folders that changed. Errors are codes, like `manga_webdav_test`.
#[tauri::command]
pub async fn manga_webdav_sync(app: AppHandle, source_id: String, force: Option<bool>) -> CmdResult<()> {
    crate::manga::webdav::sync::sync_source(&app, &source_id, force.unwrap_or(false), false).await
}

/// The Manga screen: roots, series and the "continue reading" shelf.
#[tauri::command]
pub fn manga_library(state: State<'_, AppState>) -> CmdResult<crate::manga::store::MangaLibrary> {
    Ok(crate::manga::store::MangaLibrary {
        sources: with_sync_state(&state, state.db.manga_sources().map_err(err)?),
        series: state.db.manga_series_list().map_err(err)?,
        continue_reading: state.db.manga_continue_reading(12).map_err(err)?,
    })
}

#[tauri::command]
pub fn manga_series_detail(state: State<'_, AppState>, series_id: String) -> CmdResult<Option<crate::manga::store::MangaSeriesDetail>> {
    let Some(series) = state.db.manga_series(&series_id).map_err(err)? else { return Ok(None) };
    let volumes = state.db.manga_volumes(&series_id).map_err(err)?;
    let source = state
        .db
        .manga_series_source(&series_id)
        .map_err(err)?
        .and_then(|source_id| with_sync_state(&state, state.db.manga_sources().ok()?).into_iter().find(|s| s.id == source_id))
        .filter(|source| source.kind != crate::manga::store::SOURCE_LOCAL);
    Ok(Some(crate::manga::store::MangaSeriesDetail { series, volumes, source }))
}

/// Links a series to its NihongoTracker media (or unlinks it with `None`).
/// `is_adult` travels with the link, as it does for VNs, so Discord never has
/// to ask.
#[tauri::command]
pub fn manga_link_series(
    app: AppHandle,
    state: State<'_, AppState>,
    series_id: String,
    media_id: Option<String>,
    media_title: Option<String>,
    is_adult: Option<bool>,
) -> CmdResult<()> {
    if !link_series(&app, &state, &series_id, media_id, media_title, is_adult.unwrap_or(false))? {
        return Err("Unknown series".into());
    }
    let _ = app.emit(crate::manga::library::LIBRARY_CHANGED, ());
    Ok(())
}

/// Links (or unlinks) a series and tells the session: the one path for a
/// link picked by hand and for a confirmed suggestion. `false` if the series
/// is not in the library.
fn link_series(app: &AppHandle, state: &AppState, series_id: &str, media_id: Option<String>, media_title: Option<String>, is_adult: bool) -> CmdResult<bool> {
    let media_id = media_id.filter(|id| !id.trim().is_empty());
    let media_title = media_title.filter(|_| media_id.is_some());
    let is_adult = media_id.is_some() && is_adult;
    if !state.db.link_manga_series(series_id, media_id.as_deref(), media_title.as_deref(), is_adult).map_err(err)? {
        return Ok(false);
    }
    // A series from an adult source stays adult, whatever it is linked to.
    let is_adult = state.db.manga_series(series_id).map_err(err)?.map_or(is_adult, |series| series.is_adult);
    crate::manga::session::series_linked(app, series_id, media_id.as_deref(), media_title.as_deref(), is_adult);
    Ok(true)
}

/// The link suggestions waiting for the user (see `manga::suggest`).
#[tauri::command]
pub fn manga_link_suggestions(state: State<'_, AppState>) -> CmdResult<Vec<crate::manga::suggest::MangaLinkSuggestion>> {
    state.db.link_suggestions().map_err(err)
}

/// Confirms the suggestions of these series: each is linked to the media
/// shown to the user, the same way as a link picked by hand. Returns how
/// many were linked (a series linked meanwhile is skipped).
#[tauri::command]
pub fn manga_confirm_suggestions(app: AppHandle, state: State<'_, AppState>, series_ids: Vec<String>) -> CmdResult<u32> {
    let mut linked = 0;
    for series_id in series_ids {
        let Some(suggestion) = state.db.link_suggestion(&series_id).map_err(err)? else { continue };
        if link_series(&app, &state, &series_id, Some(suggestion.media_id), Some(suggestion.media_title), suggestion.is_adult)? {
            linked += 1;
        }
    }
    let _ = app.emit(crate::manga::library::LIBRARY_CHANGED, ());
    let _ = app.emit(crate::manga::suggest::SUGGESTIONS_CHANGED, ());
    Ok(linked)
}

/// "Not this one": the media is never suggested again for the series.
#[tauri::command]
pub fn manga_dismiss_suggestion(app: AppHandle, state: State<'_, AppState>, series_id: String) -> CmdResult<()> {
    state.db.dismiss_link_suggestion(&series_id).map_err(err)?;
    let _ = app.emit(crate::manga::suggest::SUGGESTIONS_CHANGED, ());
    Ok(())
}

/// Adds series to "My library" (what the Manga screen opens on) or takes
/// them out. Their files and progress stay where they are.
#[tauri::command]
pub fn manga_set_in_library(app: AppHandle, state: State<'_, AppState>, series_ids: Vec<String>, in_library: bool) -> CmdResult<()> {
    state.db.set_manga_in_library(&series_ids, in_library).map_err(err)?;
    if in_library {
        // Now worth looking up a link for (see `suggest`).
        state.manga.suggest_wake.notify_one();
    }
    let _ = app.emit(crate::manga::library::LIBRARY_CHANGED, ());
    Ok(())
}

/// The clipboard's text, for "Paste" in the app's own text menu: the webview
/// cannot read the clipboard without asking, and its native menu brings
/// "Inspect" along. `None` when there is no text on it.
#[tauri::command]
pub async fn clipboard_text() -> Option<String> {
    tokio::task::spawn_blocking(|| arboard::Clipboard::new().ok()?.get_text().ok())
        .await
        .ok()
        .flatten()
}

/// Takes a series off "Continue reading" until it is read again. Its
/// progress stays.
#[tauri::command]
pub fn manga_hide_continue(app: AppHandle, state: State<'_, AppState>, series_id: String) -> CmdResult<()> {
    state.db.hide_manga_continue(&series_id).map_err(err)?;
    let _ = app.emit(crate::manga::library::LIBRARY_CHANGED, ());
    Ok(())
}

/// Series the user opened (a series page): looked up before the rest, even
/// outside "My library".
#[tauri::command]
pub fn manga_suggest_priority(state: State<'_, AppState>, series_ids: Vec<String>) {
    {
        // The newest first; the ones opened before stay in line after them.
        let mut queue = state.manga.suggest_priority.lock().unwrap();
        let mut ids = series_ids;
        ids.extend(queue.iter().filter(|id| !ids.contains(id)).cloned().collect::<Vec<_>>());
        ids.truncate(crate::manga::suggest::PRIORITY_LIMIT);
        *queue = ids;
    }
    state.manga.suggest_wake.notify_one();
}

/// Opens the reader window on a volume, at `page` or where the user left off.
#[tauri::command]
pub async fn manga_open_reader(app: AppHandle, volume_id: String, page: Option<i64>) -> CmdResult<()> {
    crate::manga::reader::open(&app, &volume_id, page).await
}

/// The reader's clock menu: `start`, `stop`, or `finish` (end the session now
/// and log it). Returns the clock as it is after.
#[tauri::command]
pub fn manga_clock_action(app: AppHandle, action: crate::manga::session::ClockAction) -> Option<crate::manga::session::MangaClock> {
    crate::manga::session::clock_action(&app, action)
}

/// The session's time, edited by hand in the clock menu (seconds).
#[tauri::command]
pub fn manga_clock_set_elapsed(app: AppHandle, secs: u64) -> CmdResult<()> {
    crate::manga::session::set_elapsed(&app, secs)
}

/// The reader's clock now (`null` with no volume open).
#[tauri::command]
pub fn manga_clock_state(app: AppHandle) -> Option<crate::manga::session::MangaClock> {
    crate::manga::session::clock_state(&app)
}

/// What the reader window should show. Peeked, not taken: a reload of the
/// window shows the same volume.
#[tauri::command]
pub fn manga_reader_target(state: State<'_, AppState>) -> Option<crate::manga::reader::ReaderTarget> {
    state.manga.reader.lock().unwrap().clone()
}

#[tauri::command]
pub fn manga_reader_volume(state: State<'_, AppState>, volume_id: String) -> CmdResult<Option<crate::manga::reader::ReaderVolume>> {
    crate::manga::reader::volume(&state.db, &volume_id).map_err(err)
}

/// Where the user is in a volume (0-based). Called with a debounce while
/// reading and once more when the window closes.
#[tauri::command]
pub async fn manga_save_progress(app: AppHandle, state: State<'_, AppState>, volume_id: String, page: i64, finished: bool) -> CmdResult<()> {
    let Some(location) = state.db.manga_volume_location(&volume_id).map_err(err)? else {
        return Err("Unknown volume".into());
    };
    state.db.set_manga_progress(&volume_id, page, finished).map_err(err)?;
    if crate::manga::store::is_remote_format(&location.format) && state.settings_snapshot().await.manga_webdav_sync_progress {
        push_progress_later(&app, volume_id);
    }
    Ok(())
}

/// Writes a remote volume's progress to its server a few seconds after the
/// last save, so turning pages is one write, not one per page.
fn push_progress_later(app: &AppHandle, volume_id: String) {
    let state = app.state::<AppState>();
    let generation = {
        let mut pending = state.manga.progress_push.lock().unwrap();
        let entry = pending.entry(volume_id.clone()).or_insert(0);
        *entry += 1;
        *entry
    };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(8)).await;
        let state = app.state::<AppState>();
        if state.manga.progress_push.lock().unwrap().get(&volume_id) != Some(&generation) {
            return;
        }
        let (Some(remote), db) = (state.manga.remote(), state.db.clone()) else { return };
        let id = volume_id.clone();
        let result = tauri::async_runtime::spawn_blocking(move || crate::manga::webdav::progress::push_volume(&remote, &db, &id)).await;
        if let Ok(Err(error)) = result {
            log::info!("progress of {volume_id} not shared with the server: {error}");
        }
    });
}

#[tauri::command]
pub fn manga_save_reader_prefs(
    state: State<'_, AppState>,
    series_id: String,
    prefs: crate::manga::reader::ReaderPrefs,
) -> CmdResult<crate::manga::reader::ReaderPrefs> {
    crate::manga::reader::save_prefs(&state.db, &series_id, &prefs).map_err(err)?;
    Ok(prefs)
}

/// The reader shows this volume now: Rust starts counting its pages. Loads
/// its text off the async runtime, like `manga_volume_text`.
#[tauri::command]
pub async fn manga_session_open(app: AppHandle, state: State<'_, AppState>, volume_id: String) -> CmdResult<()> {
    let db = state.db.clone();
    let remote = state.manga.remote();
    let id = volume_id.clone();
    let loaded = tauri::async_runtime::spawn_blocking(move || -> Result<_, String> {
        let Some(volume) = crate::manga::reader::volume(&db, &id).map_err(|e| e.to_string())? else {
            return Err("Unknown volume".into());
        };
        let text = crate::manga::mokuro::volume_text(&db, remote.as_deref(), &id).unwrap_or_default();
        Ok(crate::manga::session::OpenVolume::new(&volume, text))
    })
    .await
    .map_err(err)??;
    // The window may have been focused before its page asked.
    if let Some(window) = app.get_webview_window(crate::manga::reader::LABEL) {
        crate::manga::session::set_focused(&app, window.is_focused().unwrap_or(false));
    }
    crate::manga::session::open_volume(&app, loaded);
    Ok(())
}

/// Mines a block of the reader's text, with the panel around it as its
/// picture (see `manga::session::mine_block`).
#[tauri::command]
pub async fn manga_mine_block(app: AppHandle, volume_id: String, page: i64, block: usize) -> CmdResult<MinedSentence> {
    tauri::async_runtime::spawn_blocking(move || crate::manga::session::mine_block(&app, &volume_id, page, block))
        .await
        .map_err(err)?
}

/// The reading session, for a window that opens after it started.
#[tauri::command]
pub fn manga_session_state(state: State<'_, AppState>) -> Option<crate::manga::session::MangaSession> {
    state.manga.tracking.lock().unwrap().session.clone()
}

/// The pages the reader has on screen (two in a spread, none past the end).
#[tauri::command]
pub fn manga_session_pages(state: State<'_, AppState>, volume_id: String, pages: Vec<i64>) {
    let mut tracking = state.manga.tracking.lock().unwrap();
    if let Some(open) = tracking.open.as_mut().filter(|open| open.volume_id == volume_id) {
        open.show(&pages);
    }
}

/// The text of every page of a volume (`null` where there is none), for the
/// reader's text layer.
#[tauri::command]
pub async fn manga_volume_text(state: State<'_, AppState>, volume_id: String) -> CmdResult<Vec<Option<crate::manga::mokuro::MokuroPage>>> {
    let db = state.db.clone();
    let remote = state.manga.remote();
    tauri::async_runtime::spawn_blocking(move || crate::manga::mokuro::volume_text(&db, remote.as_deref(), &volume_id))
        .await
        .map_err(err)?
}

// ── manga OCR ─────────────────────────────────────────────────────────

fn ocr_of(state: &AppState) -> CmdResult<std::sync::Arc<crate::manga::ocr::Service>> {
    state.manga.ocr().ok_or_else(|| "error".to_string())
}

/// `not-installed` when the chosen engine is a built-in one and it is not
/// downloaded yet. owocr is always worth asking: if it is not running, the
/// first page says so (`owocr-unavailable`).
async fn ensure_ocr_ready(state: &AppState, ocr: &crate::manga::ocr::Service) -> CmdResult<()> {
    let settings = state.settings_snapshot().await;
    if ocr.ready(settings.manga_ocr_engine, settings.manga_ocr_variant) {
        Ok(())
    } else {
        Err("not-installed".into())
    }
}

/// The OCR: the engine chosen, whether the built-in one is installed, where
/// it runs, what it reads.
#[tauri::command]
pub async fn manga_ocr_status(state: State<'_, AppState>) -> CmdResult<crate::manga::ocr::OcrStatus> {
    let settings = state.settings_snapshot().await;
    Ok(ocr_of(&state)?.status(settings.manga_ocr_engine, settings.manga_ocr_variant))
}

/// "Test connection" to owocr on `port` of this computer (the one typed in
/// settings, saved or not): sends it a small image and says what came back.
#[tauri::command]
pub async fn manga_owocr_test(app: AppHandle, state: State<'_, AppState>, port: u16) -> CmdResult<crate::manga::ocr::owocr::OwocrProbe> {
    if port == 0 {
        return Err("bad-port".into());
    }
    let ocr = ocr_of(&state)?;
    tauri::async_runtime::spawn_blocking(move || ocr.probe_owocr(&app, port)).await.map_err(err)
}

/// The reader has no text for these pages: read `visible` now and `ahead`
/// after them. `not-installed` without the models.
#[tauri::command]
pub async fn manga_ocr_read_pages(app: AppHandle, state: State<'_, AppState>, volume_id: String, visible: Vec<i64>, ahead: Vec<i64>) -> CmdResult<()> {
    let ocr = ocr_of(&state)?;
    ensure_ocr_ready(&state, &ocr).await?;
    ocr.request_pages(&app, &volume_id, &visible, &ahead);
    Ok(())
}

/// Reads every page of a volume that has no text, in the background, with a
/// notification at the end. Returns how many pages were queued.
#[tauri::command]
pub async fn manga_ocr_process_volume(app: AppHandle, state: State<'_, AppState>, volume_id: String) -> CmdResult<usize> {
    let ocr = ocr_of(&state)?;
    ensure_ocr_ready(&state, &ocr).await?;
    let db = state.db.clone();
    let remote = state.manga.remote();
    let id = volume_id.clone();
    let (title, pages) = tauri::async_runtime::spawn_blocking(move || crate::manga::ocr::pages_without_text(&db, remote.as_deref(), &id))
        .await
        .map_err(err)??;
    if !pages.is_empty() {
        ocr.process_volume(&app, &volume_id, &title, &pages);
    }
    Ok(pages.len())
}

/// The models the consent dialog and "delete" are about: the chosen built-in
/// engine's (manga-ocr in its variant, or meikiocr), manga-ocr's with owocr.
async fn chosen_models(state: &AppState) -> crate::manga::ocr::assets::Models {
    let settings = state.settings_snapshot().await;
    let variant = settings.manga_ocr_variant;
    settings.manga_ocr_engine.models(variant).unwrap_or(crate::manga::ocr::assets::Models::MangaOcr(variant))
}

/// Downloads the runtime and the chosen built-in engine's models (the user
/// has just agreed to, in the consent dialog), or meikiocr's when `engine`
/// says so (the aligned reading overlay). Progress on
/// `manga://ocr-progress`.
#[tauri::command]
pub async fn manga_ocr_install(app: AppHandle, state: State<'_, AppState>, engine: Option<crate::manga::ocr::OcrEngine>) -> CmdResult<()> {
    let ocr = ocr_of(&state)?;
    let models = match engine {
        Some(crate::manga::ocr::OcrEngine::Meiki) => crate::manga::ocr::assets::Models::Meiki,
        _ => chosen_models(&state).await,
    };
    if crate::manga::ocr::assets::runtime().is_none() {
        return Err("unsupported".into());
    }
    if !ocr.install(&app, models) {
        return Err("downloading".into());
    }
    Ok(())
}

/// Stops the download; what came down stays for the next time.
#[tauri::command]
pub fn manga_ocr_cancel_install(state: State<'_, AppState>) -> CmdResult<bool> {
    Ok(ocr_of(&state)?.cancel_install())
}

/// Deletes the chosen built-in engine's models, in every variant, and the
/// runtime when the other engine is not installed either.
#[tauri::command]
pub async fn manga_ocr_delete(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    let ocr = ocr_of(&state)?;
    let models = chosen_models(&state).await;
    tauri::async_runtime::spawn_blocking(move || ocr.delete(models)).await.map_err(err)??;
    crate::manga::ocr::emit_status(&app);
    Ok(())
}

/// Reads the text inside a box the user drew on a page.
#[tauri::command]
pub async fn manga_ocr_region(app: AppHandle, state: State<'_, AppState>, volume_id: String, page: i64, bbox: [f64; 4]) -> CmdResult<String> {
    let ocr = ocr_of(&state)?;
    ensure_ocr_ready(&state, &ocr).await?;
    tauri::async_runtime::spawn_blocking(move || ocr.recognize_region(&app, &volume_id, page, bbox)).await.map_err(err)?
}

/// Saves a page's blocks as the user corrected them (text edited, boxes
/// deleted or drawn). `image` is the page's size in pixels.
#[tauri::command]
pub async fn manga_save_page_text(
    app: AppHandle,
    volume_id: String,
    page: i64,
    image_width: f64,
    image_height: f64,
    blocks: Vec<crate::manga::ocr::layout::EditedBlock>,
) -> CmdResult<crate::manga::mokuro::MokuroPage> {
    tauri::async_runtime::spawn_blocking(move || crate::manga::ocr::save_edited_page(&app, &volume_id, page, (image_width, image_height), &blocks))
        .await
        .map_err(err)?
}

/// Writes a volume's text as a `.mokuro`: beside it on disk, or (`webdav`,
/// which the user confirmed) uploaded beside it on its server. Errors are
/// codes: `no-text`, `exists` (without `overwrite`), `read-only`, `changed`…
#[tauri::command]
pub async fn manga_ocr_export(app: AppHandle, state: State<'_, AppState>, volume_id: String, overwrite: bool) -> CmdResult<crate::manga::ocr::export::OcrExport> {
    let db = state.db.clone();
    let remote = state.manga.remote();
    let done = tauri::async_runtime::spawn_blocking(move || {
        let location = db.manga_volume_location(&volume_id).map_err(err)?.ok_or("not-found")?;
        if crate::manga::store::is_remote_format(&location.format) {
            let remote = remote.ok_or("error")?;
            crate::manga::ocr::export::to_webdav(&db, &remote, &volume_id, overwrite)
        } else {
            crate::manga::ocr::export::to_local(&db, &volume_id, overwrite)
        }
    })
    .await
    .map_err(err)??;
    let _ = app.emit(crate::manga::library::LIBRARY_CHANGED, ());
    Ok(done)
}

#[tauri::command]
pub fn manga_ocr_cancel_volume(app: AppHandle, state: State<'_, AppState>, volume_id: String) -> CmdResult<bool> {
    Ok(ocr_of(&state)?.cancel_volume(&app, &volume_id))
}

/// Pages of a volume waiting for the OCR (or being read), for the reader.
#[tauri::command]
pub fn manga_ocr_queued_pages(state: State<'_, AppState>, volume_id: String) -> CmdResult<Vec<i64>> {
    Ok(ocr_of(&state)?.queued_pages(&volume_id))
}

// ── manga on WebDAV ───────────────────────────────────────────────────

fn remote_of(state: &AppState) -> CmdResult<std::sync::Arc<crate::manga::webdav::remote::Remote>> {
    state.manga.remote().ok_or_else(|| "error".to_string())
}

fn remote_location(state: &AppState, volume_id: &str) -> CmdResult<crate::manga::store::VolumeLocation> {
    state
        .db
        .manga_volume_location(volume_id)
        .map_err(err)?
        .filter(|location| crate::manga::store::is_served_format(&location.format))
        .ok_or_else(|| "not-found".to_string())
}

/// Downloads a remote volume whole, with progress on `manga://download`:
/// `offline` keeps it for reading without the server; otherwise it goes to
/// the cache (for a server that cannot send parts of files). Resolves when it
/// is done; errors are codes.
#[tauri::command]
pub async fn manga_download_volume(app: AppHandle, volume_id: String, offline: bool) -> CmdResult<()> {
    let state = app.state::<AppState>();
    let remote = remote_of(&state)?;
    let location = remote_location(&state, &volume_id)?;
    let result = tauri::async_runtime::spawn_blocking(move || remote.download(&location, offline).map_err(|e| e.code().to_string()))
        .await
        .map_err(err)?;
    let _ = app.emit(crate::manga::library::LIBRARY_CHANGED, ());
    result
}

#[tauri::command]
pub fn manga_cancel_download(state: State<'_, AppState>, volume_id: String) -> CmdResult<bool> {
    Ok(remote_of(&state)?.cancel_download(&volume_id))
}

/// Downloads in progress, for a screen that opens while they run.
#[tauri::command]
pub fn manga_downloads(state: State<'_, AppState>) -> Vec<crate::manga::webdav::remote::DownloadProgress> {
    state.manga.remote().map(|remote| remote.downloads()).unwrap_or_default()
}

/// Forgets the offline copy of a volume (it can still be read from its server).
#[tauri::command]
pub fn manga_remove_download(app: AppHandle, state: State<'_, AppState>, volume_id: String) -> CmdResult<()> {
    remote_of(&state)?.remove_offline(std::slice::from_ref(&volume_id));
    let _ = app.emit(crate::manga::library::LIBRARY_CHANGED, ());
    Ok(())
}

#[tauri::command]
pub async fn manga_webdav_cache_usage(state: State<'_, AppState>) -> CmdResult<crate::manga::webdav::remote::WebdavCacheUsage> {
    let remote = remote_of(&state)?;
    tauri::async_runtime::spawn_blocking(move || remote.usage()).await.map_err(err)
}

/// Empties the WebDAV cache. Offline downloads stay.
#[tauri::command]
pub async fn manga_webdav_clear_cache(state: State<'_, AppState>) -> CmdResult<crate::manga::webdav::remote::WebdavCacheUsage> {
    let remote = remote_of(&state)?;
    tauri::async_runtime::spawn_blocking(move || {
        remote.cache.clear();
        remote.usage()
    })
    .await
    .map_err(err)
}

/// Which text a volume shows: one of its `<Vol>.<layer>.mokuro`, or the main
/// one with `None`.
#[tauri::command]
pub fn manga_set_text_layer(app: AppHandle, state: State<'_, AppState>, volume_id: String, layer: Option<String>) -> CmdResult<()> {
    let location = state.db.manga_volume_location(&volume_id).map_err(err)?.ok_or("not-found")?;
    let layer = layer.filter(|layer| location.layers.iter().any(|(name, _)| name == layer));
    state.db.set_manga_text_layer(&volume_id, layer.as_deref()).map_err(err)?;
    let _ = app.emit(crate::manga::library::LIBRARY_CHANGED, ());
    Ok(())
}

/// Opening a remote series fetches its volumes' `.mokuro` files into the
/// cache in the background, so the text is there when a volume opens.
#[tauri::command]
pub async fn manga_prepare_series(app: AppHandle, state: State<'_, AppState>, series_id: String) -> CmdResult<()> {
    let Some(remote) = state.manga.remote() else { return Ok(()) };
    let db = state.db.clone();
    let share_progress = state.settings_snapshot().await.manga_webdav_sync_progress;
    tauri::async_runtime::spawn_blocking(move || {
        // Where Mokuro Reader left off, if the user shares progress with it.
        if share_progress {
            match crate::manga::webdav::progress::pull_series(&remote, &db, &series_id) {
                Ok(moved) if moved > 0 => {
                    let _ = app.emit(crate::manga::library::LIBRARY_CHANGED, ());
                }
                Ok(_) => {}
                Err(error) => log::info!("progress of {series_id} not read from the server: {error}"),
            }
        }
        let Ok(volumes) = db.manga_volumes(&series_id) else { return };
        for volume in volumes.iter().filter(|volume| crate::manga::store::is_remote_format(&volume.format)) {
            if let Ok(Some(location)) = db.manga_volume_location(&volume.id) {
                if location.mokuro_path.is_some() && remote.text_path(&location, None).is_none() {
                    // The server is not answering: no point asking for the rest.
                    break;
                }
            }
        }
    });
    Ok(())
}

// ── manga from extensions (Suwayomi) ──────────────────────────────────

fn ext_of(state: &AppState) -> CmdResult<std::sync::Arc<crate::manga::suwayomi::Service>> {
    state.manga.suwayomi().ok_or_else(|| "not-configured".to_string())
}

fn ext_err(error: crate::manga::suwayomi::graphql::SwError) -> String {
    error.code().to_string()
}

/// The server of the chosen mode, started if it is the managed one, and
/// whether adult content may be shown.
async fn ext_server(
    state: &AppState,
) -> CmdResult<(std::sync::Arc<crate::manga::suwayomi::Service>, crate::manga::suwayomi::graphql::Server, crate::manga::suwayomi::ExtMode, bool)> {
    let service = ext_of(state)?;
    let settings = state.settings_snapshot().await;
    let server = service.connect(settings.manga_ext_mode).await.map_err(ext_err)?;
    Ok((service, server, settings.manga_ext_mode, settings.manga_ext_show_adult))
}

#[tauri::command]
pub async fn manga_ext_status(state: State<'_, AppState>) -> CmdResult<crate::manga::suwayomi::ExtStatus> {
    let service = ext_of(&state)?;
    let mode = state.settings_snapshot().await.manga_ext_mode;
    tauri::async_runtime::spawn_blocking(move || service.status(mode)).await.map_err(err)
}

/// Downloads the managed server and its Java runtime. The UI calls it only
/// once the user agreed in the dialog that says what, how much and where.
#[tauri::command]
pub fn manga_ext_install(state: State<'_, AppState>) -> CmdResult<bool> {
    Ok(ext_of(&state)?.install())
}

#[tauri::command]
pub fn manga_ext_cancel_install(state: State<'_, AppState>) -> CmdResult<bool> {
    Ok(ext_of(&state)?.cancel_install())
}

/// Stops the managed server and deletes it, its runtime and its data.
#[tauri::command]
pub async fn manga_ext_uninstall(state: State<'_, AppState>) -> CmdResult<()> {
    let service = ext_of(&state)?;
    tauri::async_runtime::spawn_blocking(move || service.uninstall()).await.map_err(err)?.map_err(ext_err)
}

/// Starts (or connects to) the server of the chosen mode.
#[tauri::command]
pub async fn manga_ext_start(state: State<'_, AppState>) -> CmdResult<crate::manga::suwayomi::ExtStatus> {
    let (service, _, mode, _) = ext_server(&state).await?;
    Ok(service.status(mode))
}

#[tauri::command]
pub async fn manga_ext_stop(state: State<'_, AppState>) -> CmdResult<()> {
    let service = ext_of(&state)?;
    tauri::async_runtime::spawn_blocking(move || service.stop_blocking()).await.map_err(err)
}

/// The URL and credentials of a custom-server form, or the saved
/// credentials when the form sends none (it never sees them).
fn ext_custom_server(state: &AppState, url: &str, auth: Option<crate::manga::webdav::client::Auth>) -> CmdResult<(reqwest::Url, crate::manga::webdav::client::Auth)> {
    webdav_client_for(state, url, auth, Some(crate::manga::suwayomi::CUSTOM_SOURCE))
}

/// "Test connection" of a custom server: its version. Errors are codes.
#[tauri::command]
pub async fn manga_ext_test_custom(state: State<'_, AppState>, url: String, auth: Option<crate::manga::webdav::client::Auth>) -> CmdResult<String> {
    let (url, auth) = ext_custom_server(&state, &url, auth)?;
    crate::manga::suwayomi::graphql::Server::new(url, auth, false).version().await.map_err(ext_err)
}

/// Saves the custom server after checking that it answers.
#[tauri::command]
pub async fn manga_ext_save_custom(app: AppHandle, state: State<'_, AppState>, url: String, auth: Option<crate::manga::webdav::client::Auth>) -> CmdResult<String> {
    use crate::manga::suwayomi::{CUSTOM_SOURCE, SOURCE_KIND};
    let (url, auth) = ext_custom_server(&state, &url, auth)?;
    let version = crate::manga::suwayomi::graphql::Server::new(url.clone(), auth.clone(), false).version().await.map_err(ext_err)?;
    let name = url.host_str().unwrap_or("Suwayomi").to_string();
    if state.db.manga_source_row(CUSTOM_SOURCE).map_err(err)?.is_some() {
        state.db.update_manga_source(CUSTOM_SOURCE, &name, url.as_str()).map_err(err)?;
    } else {
        state.db.add_manga_source(CUSTOM_SOURCE, SOURCE_KIND, &name, url.as_str()).map_err(err)?;
    }
    state.db.set_manga_source_auth(CUSTOM_SOURCE, auth.to_json().as_deref()).map_err(err)?;
    // The next request connects again, with these.
    let service = ext_of(&state)?;
    tauri::async_runtime::spawn_blocking(move || service.stop_blocking()).await.map_err(err)?;
    crate::manga::suwayomi::emit_status(&app);
    let _ = app.emit(crate::manga::library::LIBRARY_CHANGED, ());
    Ok(version)
}

/// Adds the Keiyoushi store to the server (the managed one gets it on its
/// first start; a custom one only when the user asks).
#[tauri::command]
pub async fn manga_ext_add_store(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    let (service, server, _, _) = ext_server(&state).await?;
    let result = service.add_store(&server).await.map_err(ext_err);
    crate::manga::suwayomi::emit_status(&app);
    result
}

/// The store: every extension the user may see (adult ones only with the
/// setting). `refresh` asks the stores again.
#[tauri::command]
pub async fn manga_ext_extensions(state: State<'_, AppState>) -> CmdResult<Vec<crate::manga::suwayomi::catalog::ExtExtension>> {
    let (service, server, mode, show_adult) = ext_server(&state).await?;
    let list = server.fetch_extensions().await.map_err(ext_err)?;
    let mut icon = |path: &str| service.image_token(mode.source_id(), path);
    Ok(crate::manga::suwayomi::catalog::extensions(list, show_adult, &mut icon))
}

/// Installs, updates or uninstalls an extension.
#[tauri::command]
pub async fn manga_ext_update_extension(
    state: State<'_, AppState>,
    pkg_name: String,
    action: crate::manga::suwayomi::graphql::ExtensionAction,
) -> CmdResult<Option<crate::manga::suwayomi::catalog::ExtExtension>> {
    use crate::manga::suwayomi::graphql::ExtensionAction;
    let (service, server, mode, show_adult) = ext_server(&state).await?;
    if action != ExtensionAction::Uninstall {
        // Not by name from the page: an adult extension only with the setting.
        let known = server.fetch_extensions().await.map_err(ext_err)?;
        let extension = known.iter().find(|extension| extension.pkg_name == pkg_name).ok_or("not-found")?;
        if !crate::manga::suwayomi::catalog::visible(extension.content_warning, show_adult) {
            return Err("adult-hidden".into());
        }
    }
    let updated = server.update_extension(&pkg_name, action).await.map_err(ext_err)?;
    let mut icon = |path: &str| service.image_token(mode.source_id(), path);
    Ok(updated.and_then(|extension| crate::manga::suwayomi::catalog::extensions(vec![extension], true, &mut icon).into_iter().next()))
}

/// The sources of the installed extensions the user may see.
#[tauri::command]
pub async fn manga_ext_sources(state: State<'_, AppState>) -> CmdResult<Vec<crate::manga::suwayomi::catalog::ExtSource>> {
    let (service, server, mode, show_adult) = ext_server(&state).await?;
    let list = server.sources().await.map_err(ext_err)?;
    let mut icon = |path: &str| service.image_token(mode.source_id(), path);
    Ok(crate::manga::suwayomi::catalog::sources(list, show_adult, &mut icon))
}

/// A page (1-based) of a source's popular, latest or search results.
#[tauri::command]
pub async fn manga_ext_browse(
    state: State<'_, AppState>,
    source_id: String,
    kind: crate::manga::suwayomi::graphql::BrowseKind,
    page: u32,
    query: Option<String>,
) -> CmdResult<crate::manga::suwayomi::catalog::ExtBrowse> {
    let (service, server, mode, show_adult) = ext_server(&state).await?;
    let source = server.source(&source_id).await.map_err(ext_err)?;
    if !crate::manga::suwayomi::catalog::visible(source.content_warning, show_adult) {
        return Err("adult-hidden".into());
    }
    let query = query.map(|q| q.trim().to_string()).filter(|q| !q.is_empty());
    let result = server.browse(&source_id, kind, page, query.as_deref()).await.map_err(ext_err)?;
    let row = mode.source_id();
    let mangas = result
        .mangas
        .into_iter()
        .map(|manga| {
            let series_id = crate::manga::suwayomi::library::series_id(row, manga.id);
            let in_library = state.db.manga_series(&series_id).ok().flatten().is_some();
            crate::manga::suwayomi::catalog::ExtManga {
                thumb: manga.thumbnail_url.as_deref().and_then(|path| service.image_token(row, path)),
                id: manga.id,
                title: manga.title,
                series_id: in_library.then_some(series_id),
            }
        })
        .collect();
    Ok(crate::manga::suwayomi::catalog::ExtBrowse { mangas, has_next: result.has_next_page })
}

/// A series of a source with its chapters. `refresh` asks the source again.
#[tauri::command]
pub async fn manga_ext_manga(state: State<'_, AppState>, manga_id: i64, refresh: Option<bool>) -> CmdResult<crate::manga::suwayomi::catalog::ExtMangaDetail> {
    let (service, server, mode, show_adult) = ext_server(&state).await?;
    let (manga, chapters) = server.manga(manga_id, refresh.unwrap_or(false)).await.map_err(ext_err)?;
    if !show_adult && crate::manga::suwayomi::library::adult(&manga) {
        return Err("adult-hidden".into());
    }
    let db = state.db.clone();
    Ok(crate::manga::suwayomi::library::detail(&service, &db, mode.source_id(), manga, &chapters))
}

/// Adds a series of a source to the library. Returns its id there.
#[tauri::command]
pub async fn manga_ext_add_series(app: AppHandle, state: State<'_, AppState>, manga_id: i64) -> CmdResult<String> {
    let (_, server, mode, show_adult) = ext_server(&state).await?;
    let (manga, _) = server.manga(manga_id, false).await.map_err(ext_err)?;
    if !show_adult && crate::manga::suwayomi::library::adult(&manga) {
        return Err("adult-hidden".into());
    }
    let id = crate::manga::suwayomi::library::add(&state.db, &server, mode.source_id(), manga_id, false).await.map_err(ext_err)?;
    // Added on purpose: it goes to "My library" too.
    state.db.set_manga_in_library(std::slice::from_ref(&id), true).map_err(err)?;
    let _ = app.emit(crate::manga::library::LIBRARY_CHANGED, ());
    Ok(id)
}

/// Reads a chapter: its series goes to the library first (a session needs
/// one to log to), then the reader opens on it. Returns the series' id.
#[tauri::command]
pub async fn manga_ext_read(app: AppHandle, state: State<'_, AppState>, manga_id: i64, chapter_id: i64) -> CmdResult<String> {
    let row = state.settings_snapshot().await.manga_ext_mode.source_id();
    let series_id = crate::manga::suwayomi::library::series_id(row, manga_id);
    let volume_id = crate::manga::suwayomi::library::volume_id(row, chapter_id);
    if state.db.manga_volume_location(&volume_id).map_err(err)?.is_none() {
        let (_, server, _, show_adult) = ext_server(&state).await?;
        let (manga, _) = server.manga(manga_id, false).await.map_err(ext_err)?;
        if !show_adult && crate::manga::suwayomi::library::adult(&manga) {
            return Err("adult-hidden".into());
        }
        crate::manga::suwayomi::library::add(&state.db, &server, row, manga_id, false).await.map_err(ext_err)?;
        let _ = app.emit(crate::manga::library::LIBRARY_CHANGED, ());
    }
    crate::manga::reader::open(&app, &volume_id, None).await?;
    Ok(series_id)
}

/// Asks the source again for a library series' chapters.
#[tauri::command]
pub async fn manga_ext_refresh_series(app: AppHandle, state: State<'_, AppState>, series_id: String) -> CmdResult<()> {
    let (kind, source_id, _) = state.db.manga_series_origin(&series_id).map_err(err)?.ok_or("not-found")?;
    if kind != crate::manga::suwayomi::SOURCE_KIND {
        return Err("not-found".into());
    }
    let (_, server, mode, _) = ext_server(&state).await?;
    if mode.source_id() != source_id {
        return Err("other-server".into());
    }
    let manga_id: i64 = state.db.manga_series(&series_id).map_err(err)?.ok_or("not-found")?.location.parse().map_err(|_| "not-found")?;
    crate::manga::suwayomi::library::add(&state.db, &server, &source_id, manga_id, true).await.map_err(ext_err)?;
    let _ = app.emit(crate::manga::library::LIBRARY_CHANGED, ());
    Ok(())
}

// ── detected works (`detect.rs`) ─────────────────────────────────────

#[tauri::command]
pub async fn list_detected_works(state: State<'_, AppState>) -> CmdResult<Vec<crate::detect::DetectedWork>> {
    state.db.list_detected_works().map_err(err)
}

/// Links a candidate: creates its library entry and, with `log_time`, a
/// pending log for the time counted so far. The candidate leaves Pending.
#[tauri::command]
pub async fn link_detected_work(
    app: AppHandle,
    state: State<'_, AppState>,
    key: String,
    media: crate::detect::LinkMedia,
    log_time: bool,
) -> CmdResult<Vec<VnApp>> {
    let work = state.db.get_detected_work(&key).map_err(err)?.ok_or_else(|| "errors.detectedWorkGone".to_string())?;
    let entry = crate::detect::library_entry(&work, &media);
    state.db.upsert_vn_app(&entry).map_err(err)?;
    if log_time {
        if let Some(payload) = crate::detect::pending_payload(&work, &entry) {
            crate::sync::add_pending(&app, &payload, &entry.media_type);
        }
    }
    state.db.delete_detected_work(&key).map_err(err)?;
    let _ = app.emit(crate::sync::EVT_PENDING, ());
    state.db.list_vn_apps().map_err(err)
}

/// "Not a visual novel": the program is never suggested again.
#[tauri::command]
pub async fn ignore_detected_work(app: AppHandle, state: State<'_, AppState>, key: String) -> CmdResult<()> {
    state.db.ignore_detected_work(&key).map_err(err)?;
    crate::detect::ignored_changed();
    let _ = app.emit(crate::sync::EVT_PENDING, ());
    Ok(())
}

/// Forgets the ignored programs. Returns how many there were.
#[tauri::command]
pub async fn clear_ignored_detected_works(state: State<'_, AppState>) -> CmdResult<usize> {
    let cleared = state.db.clear_ignored_detected_works().map_err(err)?;
    crate::detect::ignored_changed();
    Ok(cleared)
}

/// The route selector of a pending VN log: the VN's routes and the route
/// that the session's hint points to.
#[tauri::command]
pub async fn vn_route_choices(state: State<'_, AppState>, media_id: String, hint: Option<Value>) -> CmdResult<crate::vn_routes::RouteChoices> {
    let client = state.client().await;
    let raw = client.vn_routes(&media_id).await.map_err(err)?;
    let data: crate::vn_routes::RoutesResponse = serde_json::from_value(raw).map_err(err)?;
    let hint = hint.and_then(|route| crate::vn_routes::hint_from_payload(&json!({ "_route": route })));
    Ok(crate::vn_routes::choices(hint.as_ref(), data))
}

/// The presence builder preview: the lines of a template with the values of
/// the session now, or with sample values when nothing would show.
#[tauri::command]
pub async fn discord_template_preview(
    state: State<'_, AppState>,
    template: crate::presence_template::PresenceTemplate,
) -> CmdResult<crate::presence_template::FilledLines> {
    let mut settings = state.settings_snapshot().await;
    settings.discord_rpc = true;
    settings.discord_template = crate::presence_template::PresenceTemplate { enabled: true, ..template.clone() };
    let blacklist = state.db.discord_blacklist().unwrap_or_default();
    let snapshot = state.tracker.read().await.clone();
    let decision = crate::discord::decide(&snapshot, &settings, &blacklist, chrono::Utc::now().timestamp());
    if let crate::discord::Decision::Show { presence, .. } = decision {
        if !presence.generic {
            return Ok(crate::presence_template::FilledLines {
                details: presence.details,
                state: presence.state,
                large_text: presence.large_text,
            });
        }
    }
    let vars = crate::presence_template::sample_vars(&settings.language);
    let value = |name: &str| vars.iter().find(|(key, _)| *key == name).map(|(_, v)| v.clone()).unwrap_or_default();
    let fallback = crate::presence_template::FilledLines {
        details: value("activity"),
        state: value("progress"),
        large_text: value("title"),
    };
    Ok(crate::presence_template::fill_lines(&template, &vars, &fallback))
}

// ── library ────────────────────────────────────────────────────────────

/// Time, status and dates of the account's VNs and games. Offline, or when
/// the server fails, it answers the last copy with `cached: true`.
#[tauri::command]
pub async fn library_progress(state: State<'_, AppState>) -> CmdResult<crate::library_progress::LibraryProgress> {
    use crate::library_progress::{parse, LibraryProgress, KV_KEY};
    let kept = || {
        state
            .db
            .get_kv(KV_KEY)
            .and_then(|raw| serde_json::from_str::<Vec<crate::library_progress::WorkProgress>>(&raw).ok())
            .map(|works| LibraryProgress { works, cached: true })
    };
    let Some(username) = state.settings_snapshot().await.username else {
        return kept().ok_or_else(|| "no username configured".to_string());
    };
    let client = state.client().await;
    match client.immersion_list(&username).await {
        Ok(list) => {
            let works = parse(&list);
            if let Ok(raw) = serde_json::to_string(&works) {
                let _ = state.db.set_kv(KV_KEY, &raw);
            }
            Ok(LibraryProgress { works, cached: false })
        }
        Err(error) => kept().ok_or_else(|| err(error)),
    }
}

// ── locale tools ───────────────────────────────────────────────────────

fn locale_emulator_dir(app: &AppHandle) -> CmdResult<std::path::PathBuf> {
    Ok(app.path().app_data_dir().map_err(err)?.join("tools").join("locale-emulator"))
}

/// Finds Locale Emulator and NTLEA in the usual folders. Changes nothing.
#[tauri::command]
pub async fn detect_locale_tools(app: AppHandle) -> CmdResult<crate::locale_tools::LocaleTools> {
    let own = locale_emulator_dir(&app)?;
    let tools = own.parent().map(std::path::Path::to_path_buf).unwrap_or(own);
    tauri::async_runtime::spawn_blocking(move || crate::locale_tools::detect(&crate::locale_tools::default_roots(&tools)))
        .await
        .map_err(err)
}

/// Downloads the pinned Locale Emulator release into the app data folder and
/// sets it as the Locale Emulator path. Errors are i18n keys under `settings:`.
#[tauri::command]
pub async fn install_locale_emulator(app: AppHandle, state: State<'_, AppState>) -> CmdResult<String> {
    let dest = locale_emulator_dir(&app)?;
    let bytes = crate::locale_tools::download().await.map_err(|key| format!("settings:{key}"))?;
    let exe = tauri::async_runtime::spawn_blocking(move || crate::locale_tools::extract(&bytes, &dest))
        .await
        .map_err(err)?
        .map_err(|key| format!("settings:{key}"))?;
    let path = exe.to_string_lossy().to_string();

    let mut current = state.settings.write().await;
    let mut updated = current.clone();
    updated.locale_emulator_path = Some(path.clone());
    state.db.save_settings(&updated).map_err(err)?;
    *current = updated.clone();
    drop(current);
    let _ = app.emit("settings://changed", updated);
    Ok(path)
}

// ── screenshots ────────────────────────────────────────────────────────

#[tauri::command]
pub async fn take_screenshot(app: AppHandle) -> CmdResult<crate::screenshots::Screenshot> {
    crate::screenshots::take(&app).await
}

#[tauri::command]
pub fn list_screenshots(state: State<'_, AppState>) -> CmdResult<Vec<crate::screenshots::Screenshot>> {
    state.db.list_screenshots(2000).map_err(err)
}

/// The bytes of a capture (`full`) or of its thumbnail, as base64.
#[tauri::command]
pub async fn screenshot_image(state: State<'_, AppState>, id: String, full: bool) -> CmdResult<String> {
    use base64::Engine;
    let shot = state.db.get_screenshot(&id).map_err(err)?.ok_or("screenshots:errors.notFound")?;
    let path = if full { shot.path } else { shot.thumb_path };
    let bytes = tauri::async_runtime::spawn_blocking(move || std::fs::read(path)).await.map_err(err)?.map_err(err)?;
    Ok(base64::engine::general_purpose::STANDARD.encode(bytes))
}

/// The characters of a visual novel (from NihongoTracker) and the user's notes for any work.
#[tauri::command]
pub async fn work_characters(state: State<'_, AppState>, content_id: String) -> CmdResult<crate::characters::WorkCharacters> {
    let client = state.client().await;
    Ok(crate::characters::for_work(&client, &state.db, &content_id).await)
}

#[tauri::command]
pub fn save_notebook_entry(state: State<'_, AppState>, entry: crate::characters::NotebookEntry) -> CmdResult<Vec<crate::characters::NotebookEntry>> {
    let mut entry = entry;
    entry.name = entry.name.trim().to_string();
    entry.reading = entry.reading.trim().to_string();
    if entry.name.is_empty() || entry.content_id.is_empty() {
        return Err("texthooker:characters.errors.name".into());
    }
    state.db.save_notebook_entry(&entry).map_err(err)?;
    state.db.notebook_entries(&entry.content_id).map_err(err)
}

#[tauri::command]
pub fn delete_notebook_entry(state: State<'_, AppState>, id: i64, content_id: String) -> CmdResult<Vec<crate::characters::NotebookEntry>> {
    state.db.delete_notebook_entry(id).map_err(err)?;
    state.db.notebook_entries(&content_id).map_err(err)
}

#[tauri::command]
pub fn delete_screenshot(app: AppHandle, state: State<'_, AppState>, id: String) -> CmdResult<()> {
    let Some(shot) = state.db.get_screenshot(&id).map_err(err)? else { return Ok(()) };
    state.db.delete_screenshot(&id).map_err(err)?;
    if let Ok(base) = app.path().app_data_dir() {
        for file in [&shot.path, &shot.thumb_path] {
            let path = std::path::Path::new(file);
            if crate::screenshots::owns(&base, path) {
                let _ = std::fs::remove_file(path);
            }
        }
    }
    let _ = app.emit(crate::screenshots::EVT_TAKEN, json!({ "removed": id }));
    Ok(())
}

/// Writes an edited image to the path the user chose in the save dialog.
#[tauri::command]
pub async fn export_image(path: String, data: String) -> CmdResult<()> {
    use base64::Engine;
    let target = std::path::PathBuf::from(&path);
    if !crate::screenshots::export_allowed(&target) {
        return Err("screenshots:errors.exportType".into());
    }
    let bytes = base64::engine::general_purpose::STANDARD.decode(data.as_bytes()).map_err(err)?;
    tauri::async_runtime::spawn_blocking(move || std::fs::write(target, bytes)).await.map_err(err)?.map_err(err)
}

#[tauri::command]
pub fn whats_new(app: AppHandle) -> Option<crate::updater::WhatsNew> {
    crate::updater::whats_new(&app)
}

#[tauri::command]
pub fn dismiss_whats_new(app: AppHandle) {
    crate::updater::dismiss_whats_new(&app)
}

/// A summary of the system and the app's state for a bug report, with keys,
/// tokens, emails and the user's name taken out.
#[tauri::command]
pub async fn debug_report(app: AppHandle) -> CmdResult<String> {
    Ok(crate::diagnostics::report(&app).await)
}

/// The report and the log, zipped at the path the user chose.
#[tauri::command]
pub async fn debug_bundle_save(app: AppHandle, path: String) -> CmdResult<()> {
    let report = crate::diagnostics::report(&app).await;
    tauri::async_runtime::spawn_blocking(move || crate::diagnostics::save_bundle(&report, std::path::Path::new(&path)))
        .await
        .map_err(err)?
        .map_err(err)
}

#[tauri::command]
pub async fn quick_shot_start(app: AppHandle) -> CmdResult<()> {
    crate::quick_shot::start(&app).await
}

#[tauri::command]
pub async fn quick_shot_image() -> CmdResult<Option<String>> {
    tauri::async_runtime::spawn_blocking(crate::quick_shot::image_data_url).await.map_err(err)
}

/// Reads `[x1, y1, x2, y2]` of the capture, in its pixels.
#[tauri::command]
pub async fn quick_shot_read(app: AppHandle, bbox: [f64; 4]) -> CmdResult<String> {
    crate::quick_shot::read(&app, bbox).await
}

#[tauri::command]
pub fn quick_shot_close(app: AppHandle) {
    crate::quick_shot::close(&app);
}

/// Where the aligned reading overlay has something to hover, in its window's
/// physical pixels; the rest of the window lets the mouse through to the game.
#[tauri::command]
pub fn reading_overlay_hit_areas(app: AppHandle, areas: Vec<[f64; 4]>) {
    crate::reading_overlay::set_hit_areas(&app, areas);
}
