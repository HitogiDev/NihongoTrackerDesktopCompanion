use super::{Capabilities, WindowInfo};

pub fn capabilities() -> Capabilities {
    Capabilities { os: std::env::consts::OS.into(), ..Default::default() }
}

pub fn game_window_center(_pid: u32) -> Option<(f64, f64)> { None }

pub fn visible_windows() -> Vec<WindowInfo> {
    Vec::new()
}

pub fn foreground_window() -> Option<WindowInfo> {
    None
}

pub fn idle_seconds() -> u64 {
    0
}

pub fn shield_ctrl(_armed: bool, _blocking: bool) {}

pub fn watch_mouse_buttons(_mask: u8, _pid: u32) {}

/// A child process with no window of its own. Nothing to do here: only
/// Windows opens a console for a console program.
pub fn hide_child_window(_command: &mut std::process::Command) {}

pub fn steam_roots() -> Vec<std::path::PathBuf> {
    Vec::new()
}

pub fn process_identity(_pid: u32) -> Option<u64> {
    None
}

pub fn suspend_process(_pid: u32) -> bool {
    false
}

pub fn resume_process(_pid: u32) -> bool {
    false
}
