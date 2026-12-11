//! Quick Shot: read a box of the game window with OCR, for a game the hook
//! cannot read. The window is captured once; the `quick-shot` window shows
//! that frozen picture right over the game, the reader drags a box on it, and
//! the box's text goes to the texthooker like any other line
//! (`IngestSource::Ocr`).

use std::sync::Mutex;

use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize};

use crate::state::AppState;

pub const LABEL: &str = "quick-shot";

/// The capture the window is showing. Dropped when it closes.
static SHOT: Mutex<Option<image::RgbaImage>> = Mutex::new(None);
static SHORTCUT: Mutex<Option<String>> = Mutex::new(None);

pub fn apply_shortcut(app: &AppHandle, shortcut: &str) -> bool {
    crate::screenshots::register_shortcut(app, &SHORTCUT, shortcut, |app| {
        tauri::async_runtime::spawn(async move {
            if let Err(error) = start(&app).await {
                log::info!("Quick Shot not started: {error}");
            }
        });
    })
}

/// Captures the game (the running visual novel, or the focused window) and
/// opens the window over it. Errors are `quickShot:errors.*` keys.
pub async fn start(app: &AppHandle) -> Result<(), String> {
    let pid = {
        let state = app.state::<AppState>();
        let session = state.tracker.read().await.vn.as_ref().map(|session| session.pid);
        session.filter(|pid| *pid != 0).or_else(|| crate::platform::foreground_window().map(|window| window.pid))
    };
    let own = std::process::id();
    let pid = pid.filter(|pid| *pid != own).ok_or("quickShot:errors.noWindow")?;
    let shot = tauri::async_runtime::spawn_blocking(move || crate::platform::capture_game_window(pid))
        .await
        .map_err(|e| e.to_string())?
        .ok_or("quickShot:errors.capture")?;
    let (x, y, width, height) = (shot.x, shot.y, shot.image.width(), shot.image.height());
    *SHOT.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(shot.image);

    let window = match app.get_webview_window(LABEL) {
        Some(window) => window,
        None => tauri::WebviewWindowBuilder::new(app, LABEL, tauri::WebviewUrl::default())
            .title("Quick Shot")
            .decorations(false)
            .resizable(false)
            .skip_taskbar(true)
            .always_on_top(true)
            .shadow(false)
            .visible(false)
            .build()
            .map_err(|e| e.to_string())?,
    };
    let _ = window.set_position(PhysicalPosition::new(x, y));
    let _ = window.set_size(PhysicalSize::new(width, height));
    window.show().map_err(|e| e.to_string())?;
    let _ = window.set_focus();
    // An open window shows the new capture.
    let _ = tauri::Emitter::emit_to(app, LABEL, "quick-shot://captured", ());
    Ok(())
}

/// The capture, as a JPEG data URL for the window to show.
pub fn image_data_url() -> Option<String> {
    use base64::Engine;
    let shot = SHOT.lock().unwrap_or_else(|poison| poison.into_inner()).clone()?;
    let rgb = image::DynamicImage::ImageRgba8(shot).to_rgb8();
    let mut jpeg = std::io::Cursor::new(Vec::new());
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 88).encode_image(&rgb).ok()?;
    Some(format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(jpeg.into_inner())))
}

/// Reads the box (in the capture's pixels) with the OCR engine of the settings
/// and sends its text to the texthooker. Returns the text.
pub async fn read(app: &AppHandle, bbox: [f64; 4]) -> Result<String, String> {
    let image = SHOT.lock().unwrap_or_else(|poison| poison.into_inner()).clone().ok_or("quickShot:errors.capture")?;
    let state = app.state::<AppState>();
    let ocr = state.manga.ocr().ok_or("error")?;
    let settings = state.settings_snapshot().await;
    if !ocr.ready(settings.manga_ocr_engine, settings.manga_ocr_variant) {
        return Err("quickShot:errors.noOcr".into());
    }
    let handle = app.clone();
    let text = tauri::async_runtime::spawn_blocking(move || {
        ocr.recognize_image(&handle, image::DynamicImage::ImageRgba8(image), bbox)
    })
    .await
    .map_err(|e| e.to_string())??;
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err("quickShot:errors.empty".into());
    }
    crate::texthooker::ingest(app, &text, crate::texthooker::IngestSource::Ocr).await;
    close(app);
    Ok(text)
}

/// Closes the window for good and lets the capture go.
pub fn close(app: &AppHandle) {
    SHOT.lock().unwrap_or_else(|poison| poison.into_inner()).take();
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.destroy();
    }
}
