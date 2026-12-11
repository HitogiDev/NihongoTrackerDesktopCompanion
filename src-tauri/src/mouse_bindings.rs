//! Runs the action of a mouse button pressed over the game. The platform hook
//! (`platform::watch_mouse_buttons`, armed in the watcher's tick) only hands the
//! press over; the work happens here, off the hook's thread.

use tauri::{AppHandle, Manager};

use crate::config::MouseAction;
use crate::state::AppState;

pub fn start(app: &AppHandle) {
    let (tx, rx) = std::sync::mpsc::channel();
    crate::platform::set_mouse_sink(tx);
    let app = app.clone();
    let _ = std::thread::Builder::new().name("mouse-bindings".into()).spawn(move || {
        for button in rx {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                let action = app.state::<AppState>().settings_snapshot().await.mouse_bindings.action(button);
                run(&app, action).await;
            });
        }
    });
}

async fn run(app: &AppHandle, action: MouseAction) {
    let failed = match action {
        MouseAction::None => return,
        MouseAction::Screenshot => crate::screenshots::take(app).await.err(),
        MouseAction::QuickShot => crate::quick_shot::start(app).await.err(),
        MouseAction::MineLatest => crate::mining::mine_latest(app).await.err(),
        MouseAction::ToggleOverlay => {
            crate::reading_overlay::toggle(app);
            None
        }
        MouseAction::OverlayInteraction => crate::reading_overlay::toggle_interaction(app).err(),
    };
    if let Some(error) = failed {
        log::warn!("Mouse action {action:?} failed: {error}");
    }
}
