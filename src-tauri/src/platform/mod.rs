//! Platform abstraction for window / process inspection.
//!
//! Each OS answers the same questions — which windows exist and what they are
//! titled, which one has focus, how long the user has been idle — with what it
//! actually offers:
//!
//! * **Windows** — Win32 (`windows_impl.rs`). Everything is available.
//! * **Linux** — X11 through `x11rb` (`linux_impl.rs`), plus MPRIS over D-Bus
//!   for media players (`dbus.rs`). A Wayland session only exposes XWayland
//!   windows, so players are read from MPRIS there, and idle time comes from the
//!   compositor's D-Bus interface.
//! * **macOS** — CoreGraphics (`macos_impl.rs`). Window titles need the Screen
//!   Recording permission; without it only processes and focus are known.
//!
//! What works where is reported by [`capabilities`], so the UI can say exactly
//! what is missing instead of "unsupported".

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct WindowInfo {
    pub pid: u32,
    pub title: String,
    /// Executable name, lowercased (e.g. `mpv.exe`). Filled in by the caller.
    pub process: String,
    /// Window class name (Windows only, empty elsewhere). Engine recognition
    /// uses it as a hint (`engines::detect`).
    pub class: String,
}

/// A player that publishes its state on the desktop's media bus (MPRIS on
/// Linux). Detection reads these when window titles are not available.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaPlayer {
    /// The player's MPRIS name without the `org.mpris.MediaPlayer2.` prefix or
    /// instance suffix, lowercased (`mpv`, `vlc`, `celluloid`).
    pub name: String,
    pub title: Option<String>,
    /// `xesam:url`, usually `file:///…/[Group] Show - 03.mkv`.
    pub url: Option<String>,
    pub position_secs: Option<f64>,
    pub duration_secs: Option<f64>,
    pub paused: bool,
}

/// What this platform can observe right now. Mirrored in `src/lib/types.ts`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Capabilities {
    /// `windows`, `linux` or `macos`.
    pub os: String,
    /// `x11` or `wayland` on Linux.
    pub session: Option<String>,
    /// Window titles can be read: players are detected by the file in their title.
    pub window_titles: bool,
    /// The focused window is known: focus-only counting, game time, overlay.
    pub foreground: bool,
    /// Time since the last input is known: the AFK timeout works.
    pub idle: bool,
    /// Players publish what they play on a media bus (MPRIS).
    pub media_sessions: bool,
    /// LunaHook injection into the game process.
    pub native_hook: bool,
    /// Mined sentences can carry a screenshot of the game window.
    pub screenshots: bool,
    /// The streak reminder can carry a "log now" button.
    pub actionable_notifications: bool,
    /// macOS only: titles are hidden until the Screen Recording permission is
    /// granted; the settings screen offers to request it.
    pub needs_screen_recording: bool,
    /// Ctrl can be kept from the game while the cursor is over the reading
    /// overlay (a novel skips text while Ctrl is held).
    pub ctrl_shield: bool,
    /// The middle and side mouse buttons can run actions while the game is in front.
    pub mouse_buttons: bool,
}

/// Where a Ctrl key is in the shield: what the game saw of its last press.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) const CTRL_UP: u8 = 0;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) const CTRL_SWALLOWED: u8 = 1;
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) const CTRL_PASSED: u8 = 2;

/// One Ctrl event through the shield: the key's new state and whether to
/// swallow it. A press and its release always go the same way, so the game
/// never sees a release without its press, nor keeps a Ctrl held that it will
/// never see released (which would leave the novel skipping).
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn ctrl_event(state: u8, up: bool, blocking: bool) -> (u8, bool) {
    match (up, state) {
        (true, CTRL_SWALLOWED) => (CTRL_UP, true),
        (true, _) => (CTRL_UP, false),
        // Auto-repeat follows the first press, wherever the cursor is now.
        (false, CTRL_SWALLOWED) => (CTRL_SWALLOWED, true),
        (false, CTRL_PASSED) => (CTRL_PASSED, false),
        (false, _) if blocking => (CTRL_SWALLOWED, true),
        (false, _) => (CTRL_PASSED, false),
    }
}

#[cfg(windows)]
mod windows_impl;
#[cfg(windows)]
use windows_impl as imp;

#[cfg(target_os = "linux")]
mod linux_impl;
#[cfg(target_os = "linux")]
mod dbus;
#[cfg(target_os = "linux")]
use linux_impl as imp;

#[cfg(target_os = "macos")]
mod macos_impl;
#[cfg(target_os = "macos")]
use macos_impl as imp;

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod stub;
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
use stub as imp;

/// `shield_ctrl(armed, blocking)`: while `armed` a keyboard hook is installed
/// (and removed when disarmed); while `blocking` new Ctrl presses do not reach
/// any application. A no-op where `Capabilities::ctrl_shield` is false.
pub use imp::{capabilities, foreground_window, game_window_center, idle_seconds, shield_ctrl, visible_windows};

/// A mouse button that can run an action (`mouse_bindings.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Middle,
    Back,
    Forward,
}

impl MouseButton {
    pub const fn bit(self) -> u8 {
        match self {
            Self::Middle => 1,
            Self::Back => 2,
            Self::Forward => 4,
        }
    }
}

/// Where the presses of the watched buttons go.
pub(crate) static MOUSE_SINK: std::sync::Mutex<Option<std::sync::mpsc::Sender<MouseButton>>> = std::sync::Mutex::new(None);

pub fn set_mouse_sink(sink: std::sync::mpsc::Sender<MouseButton>) {
    *MOUSE_SINK.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(sink);
}

/// `watch_mouse_buttons(mask, pid)`: while `mask` has a button (`MouseButton::bit`)
/// and `pid` is not 0, a press of that button while `pid` owns the foreground
/// window is kept from the game and sent to [`set_mouse_sink`]'s channel. Cheap
/// to call on every tick: nothing changes unless the arguments do. A no-op where
/// `Capabilities::mouse_buttons` is false.
pub use imp::watch_mouse_buttons;

/// The folders where Steam is installed, for its app manifests (`steam.rs`).
/// Empty when Steam is not found.
pub use imp::steam_roots;

/// Starts a child process without a window (the managed Suwayomi-Server's
/// Java): `CREATE_NO_WINDOW` on Windows, nothing elsewhere.
pub use imp::hide_child_window;

/// Saves a PNG of `pid`'s window titled `title` (the focused game, for a mined
/// sentence). False when the platform cannot capture it.
#[cfg(any(windows, target_os = "macos"))]
pub fn capture_window(pid: u32, title: &str, path: &std::path::Path) -> bool {
    let window = xcap::Window::all().ok().and_then(|windows| {
        windows.into_iter().find(|window| window.pid().ok() == Some(pid) && window.title().ok().as_deref() == Some(title))
    });
    window
        .and_then(|window| window.capture_image().ok())
        .is_some_and(|image| image.save(path).is_ok())
}
#[cfg(target_os = "linux")]
pub use linux_impl::capture_window;

/// A capture of a game window and where its top-left corner is on the screen,
/// in physical pixels (the image is the window's size).
pub struct WindowShot {
    pub image: image::RgbaImage,
    pub x: i32,
    pub y: i32,
}

/// The window of `pid` (the focused one, or its largest), captured without
/// touching the disk: Quick Shot reads it. `None` when the platform cannot.
#[cfg(any(windows, target_os = "macos"))]
pub fn capture_game_window(pid: u32) -> Option<WindowShot> {
    let window = game_window(pid)?;
    let image = window.capture_image().ok()?;
    Some(WindowShot { x: window.x().ok()?, y: window.y().ok()?, image })
}

/// Where the window `capture_game_window` would capture is on the screen:
/// `(x, y, width, height)` in physical pixels. Cheaper than a capture, for
/// following a window that moves.
#[cfg(any(windows, target_os = "macos"))]
pub fn game_window_bounds(pid: u32) -> Option<(i32, i32, u32, u32)> {
    let window = game_window(pid)?;
    Some((window.x().ok()?, window.y().ok()?, window.width().ok()?, window.height().ok()?))
}

/// The window of `pid` worth capturing: the focused one, or the largest.
#[cfg(any(windows, target_os = "macos"))]
fn game_window(pid: u32) -> Option<xcap::Window> {
    xcap::Window::all().ok()?.into_iter()
        .filter(|window| window.pid().ok() == Some(pid) && !window.is_minimized().unwrap_or(true))
        .max_by_key(|window| (
            window.is_focused().unwrap_or(false),
            u64::from(window.width().unwrap_or(0)) * u64::from(window.height().unwrap_or(0)),
        ))
}
#[cfg(target_os = "linux")]
pub use linux_impl::{capture_game_window, game_window_bounds};

/// What `/proc` says about a process, for running a program next to a Wine
/// game (`wine::target`).
#[derive(Debug, Clone, Default)]
pub struct ProcessInfo {
    pub exe: Option<std::path::PathBuf>,
    pub cmdline: Vec<String>,
    pub environ: Vec<String>,
    /// Sees the same files as this app: not inside a Flatpak or the Steam
    /// runtime's container, whose paths mean something else out here.
    pub same_mounts: bool,
    pub flatpak: bool,
}

/// `process_identity(pid)`: when `pid` started, in the platform's own unit,
/// so a pid reused by another process is told apart (`game_pause`).
/// `suspend_process` / `resume_process`: freeze and thaw all of its threads
/// (`NtSuspendProcess` on Windows, `SIGSTOP`/`SIGCONT` elsewhere). Only the
/// pause guard calls them. False where it isn't possible or allowed.
pub use imp::{process_identity, resume_process, suspend_process};

/// The start time in `/proc/<pid>/stat` (its 22nd field). The name before it
/// is in parentheses and may hold spaces and parentheses itself.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn proc_start_time(stat: &str) -> Option<u64> {
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace().nth(19)?.parse().ok()
}

/// `/proc/<pid>`, where there is one (Linux). `None` elsewhere, or when
/// the process is gone or belongs to someone else.
#[cfg(target_os = "linux")]
pub use linux_impl::process_info;
#[cfg(not(target_os = "linux"))]
#[allow(dead_code)]
pub fn process_info(_pid: u32) -> Option<ProcessInfo> {
    None
}
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn capture_game_window(_pid: u32) -> Option<WindowShot> {
    None
}
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn game_window_bounds(_pid: u32) -> Option<(i32, i32, u32, u32)> {
    None
}
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn capture_window(_pid: u32, _title: &str, _path: &std::path::Path) -> bool {
    false
}

/// Environment the system webview needs before it starts. Called first thing
/// in `run`, while the process is still single-threaded.
pub fn prepare_webview() {
    #[cfg(target_os = "linux")]
    linux_impl::prepare_webview();
}

/// Players on the media bus. Empty where there is no such bus.
pub fn media_players() -> Vec<MediaPlayer> {
    #[cfg(target_os = "linux")]
    return dbus::players();
    #[cfg(not(target_os = "linux"))]
    Vec::new()
}

/// Asks for whatever permission window titles need. Only macOS has one; the
/// system shows its own prompt the first time and the user grants it in
/// System Settings → Privacy & Security → Screen Recording.
pub fn request_window_titles_permission() -> bool {
    #[cfg(target_os = "macos")]
    return macos_impl::request_screen_recording();
    #[cfg(not(target_os = "macos"))]
    capabilities().window_titles
}

/// True when detection can find anything at all on this platform.
pub fn supported() -> bool {
    let caps = capabilities();
    caps.window_titles || caps.media_sessions || caps.foreground
}

/// What a process is called in the library and the player table.
///
/// On Windows that is the image name. Elsewhere `name()` is the kernel's
/// 15-character `comm` on Linux, so the executable's file name is preferred,
/// and for Wine / Proton the Windows executable in the command line, which is
/// what the user registered and what the window belongs to.
pub fn process_key(process: &sysinfo::Process) -> String {
    #[cfg(not(windows))]
    {
        if let Some(windows_exe) = process.cmd().first().and_then(|arg| wine_executable(&arg.to_string_lossy())) {
            return windows_exe;
        }
        if let Some(name) = process.exe().and_then(|path| path.file_name()) {
            return name.to_string_lossy().to_ascii_lowercase();
        }
    }
    process.name().to_string_lossy().to_ascii_lowercase()
}

// ── built-in OCR (`manga::ocr`) ────────────────────────────────────────

/// Which ONNX Runtime build the manga OCR downloads here (a key of
/// `manga::ocr::assets::runtime_for`), or `None` where Microsoft publishes
/// none (32-bit systems). Intel Macs get an older release (see `assets`).
pub fn ocr_runtime_target() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some("win-x64"),
        ("windows", "aarch64") => Some("win-arm64"),
        ("linux", "x86_64") => Some("linux-x64"),
        ("linux", "aarch64") => Some("linux-arm64"),
        ("macos", "aarch64") => Some("osx-arm64"),
        ("macos", "x86_64") => Some("osx-x64"),
        _ => None,
    }
}

// ── managed extensions server (`manga::suwayomi`) ──────────────────────

/// Which Temurin JRE the managed Suwayomi-Server downloads here (a key of
/// `manga::suwayomi::assets::runtime_for`), or `None` where Adoptium builds
/// none.
pub fn java_runtime_target() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some("windows-x64"),
        ("windows", "aarch64") => Some("windows-aarch64"),
        ("linux", "x86_64") => Some("linux-x64"),
        ("linux", "aarch64") => Some("linux-aarch64"),
        ("macos", "x86_64") => Some("mac-x64"),
        ("macos", "aarch64") => Some("mac-aarch64"),
        _ => None,
    }
}

/// The accelerator the OCR asks ONNX Runtime for before the CPU: DirectML on
/// Windows (any DirectX 12 GPU), CoreML on macOS. Linux has none in the
/// official CPU build.
pub fn ocr_accelerator() -> Option<&'static str> {
    #[cfg(windows)]
    return Some("directml");
    #[cfg(target_os = "macos")]
    return Some("coreml");
    #[cfg(not(any(windows, target_os = "macos")))]
    None
}

/// The execution providers for `ocr_accelerator`. Empty: the CPU only.
pub fn ocr_execution_providers() -> Vec<ort::ep::ExecutionProviderDispatch> {
    #[cfg(windows)]
    return vec![ort::ep::DirectML::default().build()];
    #[cfg(target_os = "macos")]
    return vec![ort::ep::CoreML::default().build()];
    #[cfg(not(any(windows, target_os = "macos")))]
    Vec::new()
}

/// Before ONNX Runtime is loaded from `dir`. On Windows its DirectML build
/// needs `DirectML.dll`, which is loaded first from the same folder: once a
/// DLL of that name is in the process, Windows does not look for another
/// (the one in System32 is too old for it).
pub fn ocr_prepare_runtime(dir: &std::path::Path) {
    #[cfg(windows)]
    if let Err(error) = ort::util::preload_dylib(dir.join("DirectML.dll")) {
        log::warn!("OCR: DirectML.dll did not load ({error}); the OCR will run on the CPU");
    }
    #[cfg(not(windows))]
    let _ = dir;
}

/// `Z:\games\Novel\Novel.exe` or `/home/u/Novel/Novel.exe` → `novel.exe`.
#[cfg_attr(windows, allow(dead_code))]
fn wine_executable(arg: &str) -> Option<String> {
    let base = arg.rsplit(['/', '\\']).next()?.to_ascii_lowercase();
    base.ends_with(".exe").then_some(base)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_start_time_is_read_past_an_odd_name() {
        let stat = "4242 (game (1).exe) S 1 4242 4242 0 -1 4194560 1000 0 0 0 12 3 0 0 20 0 9 0 987654 123456 789";
        assert_eq!(proc_start_time(stat), Some(987654));
        assert_eq!(proc_start_time("garbage"), None);
    }

    #[test]
    fn ctrl_presses_and_releases_go_the_same_way() {
        // Pressed over the overlay: swallowed, repeats too, and its release
        // even after the cursor left.
        let (state, swallow) = ctrl_event(CTRL_UP, false, true);
        assert!(swallow);
        assert_eq!(ctrl_event(state, false, false), (CTRL_SWALLOWED, true));
        assert_eq!(ctrl_event(state, true, false), (CTRL_UP, true));
        // Pressed elsewhere: the game keeps it, and gets its release over the overlay.
        let (state, swallow) = ctrl_event(CTRL_UP, false, false);
        assert!(!swallow);
        assert_eq!(ctrl_event(state, false, true), (CTRL_PASSED, false));
        assert_eq!(ctrl_event(state, true, true), (CTRL_UP, false));
        // A stray release passes untouched.
        assert_eq!(ctrl_event(CTRL_UP, true, true), (CTRL_UP, false));
    }

    #[test]
    fn wine_command_lines_resolve_to_the_windows_executable() {
        assert_eq!(wine_executable(r"Z:\games\Sono Hanabira\SonoHana.exe").as_deref(), Some("sonohana.exe"));
        assert_eq!(wine_executable("/home/u/.wine/drive_c/VN/Game.EXE").as_deref(), Some("game.exe"));
        assert_eq!(wine_executable("/usr/bin/mpv"), None);
        assert_eq!(wine_executable(""), None);
    }
}
