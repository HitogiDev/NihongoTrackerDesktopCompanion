//! Linux: X11 through `x11rb`, which is pure Rust and needs no system library.
//!
//! The EWMH properties every X11 window manager keeps up to date are enough:
//! `_NET_CLIENT_LIST` for the windows, `_NET_WM_PID` and `_NET_WM_NAME` for
//! each one, `_NET_ACTIVE_WINDOW` for focus. Idle time comes from the
//! MIT-SCREEN-SAVER extension.
//!
//! Under Wayland the X server is XWayland and only knows the X11 clients (Wine
//! and Proton games, most of the time, but rarely a native player). Players are
//! covered by MPRIS there, and idle time is asked to the compositor over D-Bus.

use std::sync::Mutex;

use once_cell::sync::Lazy;
use x11rb::connection::{Connection, RequestConnection as _};
use x11rb::protocol::screensaver::ConnectionExt as _;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, ImageFormat, Window};
use x11rb::rust_connection::RustConnection;

use super::{Capabilities, WindowInfo};

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        _NET_CLIENT_LIST,
        _NET_ACTIVE_WINDOW,
        _NET_WM_PID,
        _NET_WM_NAME,
        UTF8_STRING,
    }
}

struct X11 {
    conn: RustConnection,
    root: Window,
    atoms: Atoms,
    screensaver: bool,
}

/// One connection for the life of the app. `None` when there is no X server
/// (a pure Wayland session without XWayland, or a headless machine).
static X11_CONN: Lazy<Mutex<Option<X11>>> = Lazy::new(|| Mutex::new(connect()));

fn connect() -> Option<X11> {
    let (conn, screen) = x11rb::connect(None).ok()?;
    let root = conn.setup().roots.get(screen)?.root;
    let atoms = Atoms::new(&conn).ok()?.reply().ok()?;
    let screensaver = conn
        .extension_information(x11rb::protocol::screensaver::X11_EXTENSION_NAME)
        .ok()
        .flatten()
        .is_some();
    Some(X11 { conn, root, atoms, screensaver })
}

fn with_x11<T>(f: impl FnOnce(&X11) -> Option<T>) -> Option<T> {
    let guard = X11_CONN.lock().ok()?;
    f(guard.as_ref()?)
}

fn is_wayland() -> bool {
    std::env::var("XDG_SESSION_TYPE").is_ok_and(|kind| kind.eq_ignore_ascii_case("wayland"))
        || std::env::var_os("WAYLAND_DISPLAY").is_some()
}

/// Cheap enough to call on every tick: no round trip to the X server or the bus.
pub fn capabilities() -> Capabilities {
    let wayland = is_wayland();
    let (x11, screensaver) = with_x11(|x| Some((true, x.screensaver))).unwrap_or((false, false));
    Capabilities {
        os: "linux".into(),
        session: Some(if wayland { "wayland" } else { "x11" }.into()),
        // Under Wayland the X server only sees XWayland clients, so neither
        // titles nor focus can be trusted for the whole desktop.
        window_titles: x11 && !wayland,
        foreground: x11 && !wayland,
        idle: if wayland { super::dbus::compositor_idle_available() } else { screensaver },
        media_sessions: super::dbus::available(),
        // Windows games under Wine or Proton (`wine.rs`).
        native_hook: true,
        screenshots: x11 && !wayland,
        actionable_notifications: true,
        needs_screen_recording: false,
        // Keeping a key from the focused client needs an X grab, and Wayland
        // has no protocol for it.
        ctrl_shield: false,
        mouse_buttons: false,
    }
}

pub fn shield_ctrl(_armed: bool, _blocking: bool) {}

pub fn watch_mouse_buttons(_mask: u8, _pid: u32) {}

/// A child process with no window of its own. Nothing to do here: only
/// Windows opens a console for a console program.
pub fn hide_child_window(_command: &mut std::process::Command) {}

/// WebKitGTK's DMA-BUF renderer fails to create its EGL display on many
/// setups (NVIDIA, and the AppImage, whose bundled libraries are older than the
/// system Mesa): "Could not create default EGL display: EGL_BAD_PARAMETER"
/// and a blank window. The fallback renderer is fine for this UI. Must run
/// before GTK starts and before any other thread exists; a value the user set
/// is kept, so `WEBKIT_DISABLE_DMABUF_RENDERER=0` opts back in.
pub fn prepare_webview() {
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }
}

fn window_pid(x: &X11, window: Window) -> Option<u32> {
    let reply = x.conn
        .get_property(false, window, x.atoms._NET_WM_PID, AtomEnum::CARDINAL, 0, 1)
        .ok()?
        .reply()
        .ok()?;
    let pid = reply.value32()?.next()?;
    (pid != 0).then_some(pid)
}

fn window_title(x: &X11, window: Window) -> String {
    let utf8 = x.conn
        .get_property(false, window, x.atoms._NET_WM_NAME, x.atoms.UTF8_STRING, 0, 1024)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .filter(|reply| !reply.value.is_empty());
    if let Some(reply) = utf8 {
        return String::from_utf8_lossy(&reply.value).into_owned();
    }
    // Older toolkits only set the ICCCM name, in Latin-1.
    x.conn
        .get_property(false, window, AtomEnum::WM_NAME, AtomEnum::STRING, 0, 1024)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .map(|reply| reply.value.iter().map(|&byte| byte as char).collect())
        .unwrap_or_default()
}

fn info(x: &X11, window: Window) -> Option<WindowInfo> {
    let pid = window_pid(x, window)?;
    Some(WindowInfo { pid, title: window_title(x, window), process: String::new(), class: String::new() })
}

fn active_window(x: &X11) -> Option<Window> {
    let reply = x.conn
        .get_property(false, x.root, x.atoms._NET_ACTIVE_WINDOW, AtomEnum::WINDOW, 0, 1)
        .ok()?
        .reply()
        .ok()?;
    let window = reply.value32()?.next();
    window.filter(|&window| window != 0)
}

/// Every managed, titled top-level window.
pub fn visible_windows() -> Vec<WindowInfo> {
    with_x11(|x| {
        let reply = x.conn
            .get_property(false, x.root, x.atoms._NET_CLIENT_LIST, AtomEnum::WINDOW, 0, u32::MAX)
            .ok()?
            .reply()
            .ok()?;
        let windows: Vec<Window> = reply.value32()?.collect();
        // A window can close between the list and the query; it is skipped.
        Some(
            windows.into_iter()
                .filter_map(|window| info(x, window))
                .filter(|window| !window.title.trim().is_empty())
                .collect(),
        )
    })
    .unwrap_or_default()
}

pub fn foreground_window() -> Option<WindowInfo> {
    with_x11(|x| info(x, active_window(x)?))
}

pub fn game_window_center(pid: u32) -> Option<(f64, f64)> {
    with_x11(|x| {
        let window = active_window(x)?;
        if window_pid(x, window)? != pid {
            return None;
        }
        let geometry = x.conn.get_geometry(window).ok()?.reply().ok()?;
        let origin = x.conn.translate_coordinates(window, x.root, 0, 0).ok()?.reply().ok()?;
        Some((
            origin.dst_x as f64 + geometry.width as f64 / 2.0,
            origin.dst_y as f64 + geometry.height as f64 / 2.0,
        ))
    })
}

/// Screenshot of the focused window, when it belongs to `pid`, and where it is
/// on the screen. Done with a plain `GetImage` instead of `xcap`, whose Linux
/// backend links PipeWire and libxcb — two more system libraries for every
/// Linux build.
pub fn capture_game_window(pid: u32) -> Option<super::WindowShot> {
    with_x11(|x| {
        let window = active_window(x)?;
        if window_pid(x, window)? != pid {
            return None;
        }
        let geometry = x.conn.get_geometry(window).ok()?.reply().ok()?;
        // 24/32-bit TrueColor, the only depth a game window has in practice:
        // 4 bytes per pixel, BGRX in memory.
        if geometry.depth < 24 {
            return None;
        }
        let origin = x.conn.translate_coordinates(window, x.root, 0, 0).ok()?.reply().ok()?;
        let (width, height) = (geometry.width as u32, geometry.height as u32);
        let reply = x.conn
            .get_image(ImageFormat::Z_PIXMAP, window, 0, 0, geometry.width, geometry.height, u32::MAX)
            .ok()?
            .reply()
            .ok()?;
        let pixels: Vec<u8> = reply.data.chunks_exact(4).flat_map(|px| [px[2], px[1], px[0], 255]).collect();
        let image = image::RgbaImage::from_raw(width, height, pixels)?;
        Some(super::WindowShot { image, x: origin.dst_x as i32, y: origin.dst_y as i32 })
    })
}

pub fn game_window_bounds(pid: u32) -> Option<(i32, i32, u32, u32)> {
    with_x11(|x| {
        let window = active_window(x)?;
        if window_pid(x, window)? != pid {
            return None;
        }
        let geometry = x.conn.get_geometry(window).ok()?.reply().ok()?;
        let origin = x.conn.translate_coordinates(window, x.root, 0, 0).ok()?.reply().ok()?;
        Some((origin.dst_x as i32, origin.dst_y as i32, geometry.width as u32, geometry.height as u32))
    })
}

pub fn capture_window(pid: u32, _title: &str, path: &std::path::Path) -> bool {
    capture_game_window(pid).is_some_and(|shot| shot.image.save(path).is_ok())
}

/// Milliseconds since the last input, or `None` when nobody will say.
fn idle_millis() -> Option<u64> {
    if is_wayland() {
        // XWayland's screensaver extension only sees input sent to X11
        // clients, so it would report "idle" while the user types elsewhere.
        return super::dbus::compositor_idle_millis();
    }
    with_x11(|x| {
        if !x.screensaver {
            return None;
        }
        let reply = x.conn.screensaver_query_info(x.root).ok()?.reply().ok()?;
        Some(reply.ms_since_user_input as u64)
    })
}

pub fn idle_seconds() -> u64 {
    idle_millis().unwrap_or(0) / 1000
}

/// Native, Flatpak and the legacy `~/.steam` link.
pub fn steam_roots() -> Vec<std::path::PathBuf> {
    let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) else { return Vec::new() };
    let mut roots: Vec<std::path::PathBuf> = [
        home.join(".local/share/Steam"),
        home.join(".steam/steam"),
        home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
    ]
    .into_iter()
    .filter(|p| p.is_dir())
    .filter_map(|p| p.canonicalize().ok())
    .collect();
    roots.sort();
    roots.dedup();
    roots
}

pub fn process_info(pid: u32) -> Option<super::ProcessInfo> {
    let root = std::path::PathBuf::from(format!("/proc/{pid}"));
    let split = |bytes: Vec<u8>| -> Vec<String> {
        bytes.split(|&byte| byte == 0).filter(|part| !part.is_empty())
            .map(|part| String::from_utf8_lossy(part).into_owned()).collect()
    };
    let environ = split(std::fs::read(root.join("environ")).ok()?);
    let cmdline = split(std::fs::read(root.join("cmdline")).unwrap_or_default());
    let exe = std::fs::read_link(root.join("exe")).ok();
    let same_mounts = match (std::fs::read_link(root.join("ns/mnt")), std::fs::read_link("/proc/self/ns/mnt")) {
        (Ok(theirs), Ok(ours)) => theirs == ours,
        _ => true,
    };
    let flatpak = root.join("root/.flatpak-info").exists();
    Some(super::ProcessInfo { exe, cmdline, environ, same_mounts, flatpak })
}

pub fn process_identity(pid: u32) -> Option<u64> {
    super::proc_start_time(&std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}

fn signal(pid: u32, signal: i32) -> bool {
    let Ok(pid) = i32::try_from(pid) else { return false };
    // SAFETY: kill only sends a signal; pid > 1 is checked by the caller.
    pid > 1 && unsafe { libc::kill(pid, signal) } == 0
}

pub fn suspend_process(pid: u32) -> bool {
    signal(pid, libc::SIGSTOP)
}

pub fn resume_process(pid: u32) -> bool {
    signal(pid, libc::SIGCONT)
}
