//! Screenshots of the focused game window, from a global shortcut or the
//! gallery. Each capture is a PNG under `<app data>/screenshots/<YYYY-MM>/`
//! with a small JPEG thumbnail next to it, tagged with the work being played.
//! The idea comes from shiori (`screenshots.rs`, MIT, Copyright (c) 2026 len.).
//! The code is new.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::state::AppState;

pub const EVT_TAKEN: &str = "screenshots://changed";

/// The longest side of a gallery thumbnail.
const THUMB_SIZE: u32 = 360;

/// One capture, as the gallery lists it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct Screenshot {
    pub id: String,
    pub path: String,
    pub thumb_path: String,
    /// The NihongoTracker media, when the window belongs to a known work.
    pub content_id: Option<String>,
    /// The work title, or the window title of an unknown program.
    pub title: String,
    pub media_type: Option<String>,
    pub taken_at: String,
    pub width: u32,
    pub height: u32,
}

/// The work that a window belongs to.
#[derive(Debug, Clone, PartialEq)]
pub struct Owner {
    pub content_id: Option<String>,
    pub title: String,
    pub media_type: Option<String>,
}

/// Which work a focused window shows: the live VN session, a library entry
/// with that executable, or nothing known (the window title).
pub fn owner_of(
    process: &str,
    pid: u32,
    window_title: &str,
    session: Option<&crate::state::VnSession>,
    apps: &[crate::db::VnApp],
) -> Owner {
    if let Some(session) = session.filter(|session| session.pid == pid) {
        return Owner {
            content_id: Some(session.content_id.clone()),
            title: session.media_title.clone(),
            media_type: Some(session.media_type.clone()),
        };
    }
    if let Some(app) = apps.iter().find(|app| crate::emulators::split_key(&app.exe).0.eq_ignore_ascii_case(process)) {
        // An emulator entry is one game of many: only the title says which.
        let emulated = crate::emulators::split_key(&app.exe).1.is_some();
        if !emulated {
            return Owner {
                content_id: Some(app.media_id.clone()),
                title: app.media_title.clone(),
                media_type: Some(app.media_type.clone()),
            };
        }
    }
    Owner { content_id: None, title: window_title.trim().to_string(), media_type: None }
}

/// Where a capture taken at `now` goes.
fn folder_for(base: &Path, now: &chrono::DateTime<chrono::Local>) -> PathBuf {
    base.join("screenshots").join(now.format("%Y-%m").to_string())
}

/// Writes the thumbnail of `source` and returns the size of the source image.
fn write_thumbnail(source: &Path, thumb: &Path) -> Result<(u32, u32), String> {
    let image = image::open(source).map_err(|e| e.to_string())?;
    let (width, height) = (image.width(), image.height());
    let small = image.thumbnail(THUMB_SIZE, THUMB_SIZE).to_rgb8();
    let file = std::fs::File::create(thumb).map_err(|e| e.to_string())?;
    let mut writer = std::io::BufWriter::new(file);
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut writer, 80)
        .encode_image(&small)
        .map_err(|e| e.to_string())?;
    Ok((width, height))
}

/// Captures the focused window. Errors are `screenshots:errors.*` keys.
pub async fn take(app: &AppHandle) -> Result<Screenshot, String> {
    let state = app.state::<AppState>();
    let session = state.tracker.read().await.vn.clone();
    let apps = state.db.vn_apps_cached().map(|apps| apps.to_vec()).unwrap_or_default();
    let base = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let app_handle = app.clone();
    let shot = tauri::async_runtime::spawn_blocking(move || capture(&base, session.as_ref(), &apps))
        .await
        .map_err(|e| e.to_string())??;
    let state = app_handle.state::<AppState>();
    if let Err(error) = state.db.insert_screenshot(&shot) {
        let _ = std::fs::remove_file(&shot.path);
        let _ = std::fs::remove_file(&shot.thumb_path);
        return Err(error.to_string());
    }
    let _ = app_handle.emit(EVT_TAKEN, serde_json::json!({ "id": shot.id }));
    Ok(shot)
}

fn capture(base: &Path, session: Option<&crate::state::VnSession>, apps: &[crate::db::VnApp]) -> Result<Screenshot, String> {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

    let window = crate::platform::foreground_window().ok_or("errors.noWindow")?;
    // The shortcut pressed inside the companion would capture the gallery itself.
    if window.pid == std::process::id() {
        return Err("errors.ownWindow".into());
    }
    let mut system = System::new();
    let refresh = ProcessRefreshKind::new().with_exe(UpdateKind::OnlyIfNotSet);
    #[cfg(not(windows))]
    let refresh = refresh.with_cmd(UpdateKind::OnlyIfNotSet);
    system.refresh_processes_specifics(ProcessesToUpdate::Some(&[Pid::from_u32(window.pid)]), true, refresh);
    let process = system
        .process(Pid::from_u32(window.pid))
        .map(crate::platform::process_key)
        .unwrap_or_default();
    let owner = owner_of(&process, window.pid, &window.title, session, apps);

    let now = chrono::Local::now();
    let folder = folder_for(base, &now);
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let id = uuid::Uuid::new_v4().to_string();
    let path = folder.join(format!("{id}.png"));
    let thumb_path = folder.join(format!("{id}.thumb.jpg"));
    if !crate::platform::capture_window(window.pid, &window.title, &path) {
        return Err("errors.captureFailed".into());
    }
    let (width, height) = match write_thumbnail(&path, &thumb_path) {
        Ok(size) => size,
        Err(error) => {
            let _ = std::fs::remove_file(&path);
            return Err(error);
        }
    };
    Ok(Screenshot {
        id,
        path: path.to_string_lossy().into_owned(),
        thumb_path: thumb_path.to_string_lossy().into_owned(),
        content_id: owner.content_id,
        title: if owner.title.is_empty() { process } else { owner.title },
        media_type: owner.media_type,
        taken_at: now.with_timezone(&chrono::Utc).to_rfc3339(),
        width,
        height,
    })
}

/// Whether `path` is inside the screenshots folder, so a delete never
/// touches another file.
pub fn owns(base: &Path, path: &Path) -> bool {
    let root = base.join("screenshots");
    path.starts_with(&root) && path.components().all(|part| !matches!(part, std::path::Component::ParentDir))
}

/// The extensions that `export_image` writes.
pub fn export_allowed(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "webp"))
}

static REGISTERED: Mutex<Option<String>> = Mutex::new(None);

/// Registers the capture shortcut of the settings. Returns `false` when the
/// shortcut cannot be registered (invalid or taken by another program).
pub fn apply_shortcut(app: &AppHandle, shortcut: &str) -> bool {
    register_shortcut(app, &REGISTERED, shortcut, |app| {
        tauri::async_runtime::spawn(async move {
            if let Err(error) = take(&app).await {
                log::info!("Screenshot not taken: {error}");
            }
        });
    })
}

/// Puts `shortcut` in `slot`'s place (the one registered before goes) and runs
/// `action` on each press. Empty only unregisters. `false` when it cannot be
/// registered (invalid or taken by another program).
pub fn register_shortcut(app: &AppHandle, slot: &Mutex<Option<String>>, shortcut: &str, action: fn(AppHandle)) -> bool {
    #[cfg(desktop)]
    {
        use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};
        let mut registered = slot.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(previous) = registered.take() {
            let _ = app.global_shortcut().unregister(previous.as_str());
        }
        let value = shortcut.trim();
        if value.is_empty() {
            return true;
        }
        let result = value.parse::<Shortcut>().map_err(|e| e.to_string()).and_then(|parsed| {
            if app.global_shortcut().is_registered(parsed) {
                return Err("taken".into());
            }
            app.global_shortcut()
                .on_shortcut(parsed, move |app, _, event| {
                    if event.state() == ShortcutState::Pressed {
                        action(app.clone());
                    }
                })
                .map_err(|e| e.to_string())
        });
        match result {
            Ok(()) => {
                *registered = Some(value.to_string());
                true
            }
            Err(error) => {
                log::warn!("Could not register the shortcut {value}: {error}");
                false
            }
        }
    }
    #[cfg(not(desktop))]
    {
        let _ = (app, slot, shortcut, action);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(exe: &str, id: &str) -> crate::db::VnApp {
        serde_json::from_value(serde_json::json!({
            "exe": exe,
            "media_id": id,
            "media_type": "vn",
            "media_title": format!("title {id}"),
            "image": null,
            "enabled": true,
        }))
        .expect("a minimal VnApp")
    }

    #[test]
    fn the_owner_is_the_session_then_the_library() {
        let mut session = crate::discord::tests::vn(false);
        session.pid = 42;
        let apps = [app("game.exe", "v1"), app("retroarch.exe#SLPS-1", "g2")];
        assert_eq!(owner_of("other.exe", 42, "x", Some(&session), &apps).content_id, Some(session.content_id.clone()));
        assert_eq!(owner_of("GAME.EXE", 7, "x", Some(&session), &apps).content_id.as_deref(), Some("v1"));
        let emulated = owner_of("retroarch.exe", 7, " RetroArch ", None, &apps);
        assert_eq!((emulated.content_id, emulated.title.as_str()), (None, "RetroArch"));
    }

    #[test]
    fn deletes_and_exports_stay_in_their_lane() {
        let base = Path::new("C:/data");
        assert!(owns(base, Path::new("C:/data/screenshots/2026-12/a.png")));
        assert!(!owns(base, Path::new("C:/data/mined/a.png")));
        assert!(!owns(base, Path::new("C:/data/screenshots/../app.db")));
        assert!(export_allowed(Path::new("D:/out/shot.WEBP")));
        assert!(!export_allowed(Path::new("D:/out/run.exe")));
    }

    #[test]
    fn thumbnails_keep_the_source_size() {
        let dir = std::env::temp_dir().join(format!("nt-shot-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("a.png");
        image::RgbImage::new(1280, 720).save(&source).unwrap();
        let thumb = dir.join("a.thumb.jpg");
        assert_eq!(write_thumbnail(&source, &thumb).unwrap(), (1280, 720));
        let small = image::open(&thumb).unwrap();
        assert_eq!(small.width(), 360);
        assert!((202..=203).contains(&small.height()));
        let _ = std::fs::remove_dir_all(dir);
    }
}
