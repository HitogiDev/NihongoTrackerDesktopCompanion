//! A Windows game running under Wine or Proton, seen from Linux: which `wine`
//! starts a program in the same prefix (and so the same wineserver), with
//! which environment, and where its executable is on disk. Pure, so it builds
//! and is tested everywhere; `platform::wine_target` reads `/proc`.
//! Adapted from kimochi (hamstu/kimochi, GPL-3.0): `src-tauri/src/text_hook/wine.rs`.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::path::{Path, PathBuf};

/// A Wine process, as much as the native hook needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WineGame {
    /// `wine` binaries to try, best first: they must be the same Wine as the
    /// game's, or the helper starts its own wineserver and never sees it.
    pub launchers: Vec<PathBuf>,
    /// The game's Wine environment (`WINE*`, Proton's, a filtered library path).
    pub env: Vec<(String, String)>,
    pub prefix: PathBuf,
    /// A 32-bit prefix (`#arch=win32`): only the 32-bit `wine` runs in it.
    pub win32: bool,
    /// The game's executable as Windows names it (`C:\Games\x\game.exe`).
    pub windows_path: String,
    /// The same file on this disk, to read its architecture.
    pub unix_path: Option<PathBuf>,
}

/// The executables Wine runs a Windows program in.
pub fn is_wine_loader(exe_name: &str) -> bool {
    matches!(
        exe_name.to_ascii_lowercase().as_str(),
        "wine" | "wine64" | "wine-preloader" | "wine64-preloader" | "wineloader" | "wine-staging"
    )
}

/// `wine` next to the game's loader: Wine ≥ 7 keeps it in
/// `<root>/lib/wine/<arch>-unix/`, with `wine` in `<root>/bin`; older Wine and
/// Proton (`files/bin/wine64-preloader`) have it in the same folder.
pub fn launcher_candidates(loader: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut push = |path: PathBuf| {
        if !found.contains(&path) {
            found.push(path);
        }
    };
    if let Some(folder) = loader.parent() {
        let name = folder.file_name().map(|name| name.to_string_lossy().to_string()).unwrap_or_default();
        if name.ends_with("-unix") || name.ends_with("-windows") {
            // <root>/lib/wine/x86_64-unix → <root>/bin
            if let Some(root) = folder.parent().and_then(Path::parent).and_then(Path::parent) {
                push(root.join("bin").join("wine"));
                push(root.join("bin").join("wine64"));
            }
        }
        push(folder.join("wine"));
        push(folder.join("wine64"));
    }
    push(PathBuf::from("/usr/bin/wine"));
    found
}

/// Splits `/proc/<pid>/environ` or `cmdline`: NUL-separated.
pub fn split_nul(bytes: &[u8]) -> Vec<String> {
    bytes
        .split(|&byte| byte == 0)
        .filter(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part).into_owned())
        .collect()
}

/// The part of the game's environment the helper needs to land in its
/// wineserver: everything Wine and Proton read, and the library path without
/// the Steam runtime's container paths, which don't exist out here.
pub fn shared_env(environ: &[String]) -> Vec<(String, String)> {
    environ
        .iter()
        .filter_map(|entry| entry.split_once('='))
        .filter_map(|(key, value)| {
            let shared = key.starts_with("WINE")
                || key.starts_with("PROTON_")
                || key.starts_with("STEAM_COMPAT_")
                || key.starts_with("DXVK_")
                || key == "LD_LIBRARY_PATH";
            if !shared {
                return None;
            }
            if key == "LD_LIBRARY_PATH" {
                let kept: Vec<&str> = value
                    .split(':')
                    .filter(|path| !path.is_empty() && !path.contains("pressure-vessel") && !path.starts_with("/run/host"))
                    .collect();
                return (!kept.is_empty()).then(|| (key.to_string(), kept.join(":")));
            }
            // Debug output would mix with the helper's records.
            if key == "WINEDEBUG" {
                return None;
            }
            // The wineserver socket Wine hands a process it starts from
            // another (a launcher, Proton's steam.exe): a file descriptor of
            // the game's, not ours. Inherited, the helper's Wine dies with
            // "Bad server socket"; without it, it finds the wineserver
            // through the prefix like any new Wine program.
            if key == "WINESERVERSOCKET" {
                return None;
            }
            Some((key.to_string(), value.to_string()))
        })
        .collect()
}

/// The prefix of a game: `WINEPREFIX`, Proton's `STEAM_COMPAT_DATA_PATH/pfx`,
/// or `~/.wine`.
pub fn prefix(env: &[(String, String)], home: Option<&Path>) -> Option<PathBuf> {
    let get = |name: &str| env.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str());
    if let Some(prefix) = get("WINEPREFIX").filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(prefix));
    }
    if let Some(data) = get("STEAM_COMPAT_DATA_PATH").filter(|value| !value.is_empty()) {
        return Some(Path::new(data).join("pfx"));
    }
    home.map(|home| home.join(".wine"))
}

/// A 32-bit prefix (`#arch=win32` in `system.reg`) has no 64-bit Wine:
/// `wine64` refuses it ("is a 32-bit installation").
pub fn prefix_is_32_bit(system_reg: &str) -> bool {
    system_reg.lines().take(10).any(|line| line.trim().eq_ignore_ascii_case("#arch=win32"))
}

/// The Windows path a Wine process was started with: the first argument that
/// names an `.exe` (Proton puts its own steam.exe or a script before it).
pub fn windows_executable(cmdline: &[String]) -> Option<String> {
    cmdline
        .iter()
        .find(|arg| arg.to_ascii_lowercase().ends_with(".exe") && !arg.to_ascii_lowercase().ends_with("\\steam.exe"))
        .cloned()
}

/// Where `C:\Games\x\game.exe` is on this disk: through the prefix's
/// `dosdevices/c:` link. A path already in Unix form stays as it is.
pub fn unix_path(prefix: &Path, windows_path: &str) -> Option<PathBuf> {
    if windows_path.starts_with('/') {
        return Some(PathBuf::from(windows_path));
    }
    let mut chars = windows_path.chars();
    let drive = chars.next()?.to_ascii_lowercase();
    if !drive.is_ascii_alphabetic() || chars.next()? != ':' {
        return None;
    }
    // Built as text with '/': on Windows, where the tests also run, joining
    // `c:` would start a new path.
    let mut path = format!("{}/dosdevices/{drive}:", prefix.to_string_lossy().trim_end_matches('/'));
    for part in windows_path[2..].split(['\\', '/']).filter(|part| !part.is_empty()) {
        if part == ".." {
            return None;
        }
        path.push('/');
        path.push_str(part);
    }
    Some(PathBuf::from(path))
}

/// The base name the helper looks for among the prefix's processes.
pub fn image_name(windows_path: &str) -> String {
    windows_path.rsplit(['\\', '/']).next().unwrap_or(windows_path).to_string()
}

/// The Wine game behind a process, or why the hook can't reach it: an error
/// code the UI translates (`not-wine`, `wine-flatpak`, `wine-container`,
/// `wine-no-exe`, `wine-no-launcher`). `exists` checks the disk and `head`
/// reads the start of a file (parameters so the tests need neither).
pub fn target(
    info: &crate::platform::ProcessInfo,
    home: Option<&Path>,
    exists: impl Fn(&Path) -> bool,
    head: impl Fn(&Path) -> Option<String>,
) -> Result<WineGame, &'static str> {
    let loader = info.exe.as_deref().ok_or("not-wine")?;
    let loader_name = loader.file_name().map(|name| name.to_string_lossy().to_string()).unwrap_or_default();
    if !is_wine_loader(&loader_name) {
        return Err("not-wine");
    }
    if info.flatpak {
        return Err("wine-flatpak");
    }
    let env = shared_env(&info.environ);
    let prefix = prefix(&env, home).ok_or("wine-no-exe")?;
    // Inside a container (Proton's Steam runtime) the paths are the
    // container's: usable only when they are the same out here.
    let win32 = head(&prefix.join("system.reg")).is_some_and(|text| prefix_is_32_bit(&text));
    let launchers: Vec<PathBuf> = launcher_candidates(loader)
        .into_iter()
        .filter(|path| !(win32 && is_64_bit_launcher(path)))
        .filter(|path| exists(path))
        .collect();
    if !info.same_mounts && (launchers.is_empty() || !exists(&prefix)) {
        return Err("wine-container");
    }
    if launchers.is_empty() {
        return Err("wine-no-launcher");
    }
    let windows_path = windows_executable(&info.cmdline).ok_or("wine-no-exe")?;
    let unix_path = unix_path(&prefix, &windows_path).filter(|path| exists(path));
    Ok(WineGame { launchers, env, prefix, win32, windows_path, unix_path })
}

/// `wine64` (Wine before 9's WoW64, and Proton) runs nothing in a 32-bit
/// prefix; `wine` starts either kind of program.
fn is_64_bit_launcher(path: &Path) -> bool {
    path.file_name().is_some_and(|name| name.to_string_lossy().starts_with("wine64"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::ProcessInfo;

    fn proton_game() -> ProcessInfo {
        ProcessInfo {
            exe: Some(PathBuf::from("/s/Proton/files/bin/wine64-preloader")),
            cmdline: split_nul(b"C:\\Games\\Novel\\novel.exe\0"),
            environ: split_nul(b"STEAM_COMPAT_DATA_PATH=/s/compatdata/42\0WINEFSYNC=1\0"),
            same_mounts: true,
            flatpak: false,
        }
    }

    #[test]
    fn a_proton_game_is_reached_through_its_proton() {
        let on_disk = |path: &Path| {
            let path = path.to_string_lossy().replace('\\', "/");
            path == "/s/Proton/files/bin/wine" || path.ends_with("novel.exe")
        };
        let game = target(&proton_game(), Some(Path::new("/home/u")), on_disk, |_| None).unwrap();
        assert_eq!(game.launchers, vec![PathBuf::from("/s/Proton/files/bin/wine")]);
        assert_eq!(game.prefix, Path::new("/s/compatdata/42").join("pfx"));
        assert_eq!(image_name(&game.windows_path), "novel.exe");
        assert!(game.unix_path.is_some());
    }

    #[test]
    fn what_the_hook_cannot_reach_says_why() {
        let none = |_: &Path| false;
        let mut native = proton_game();
        native.exe = Some(PathBuf::from("/usr/bin/firefox"));
        assert_eq!(target(&native, None, none, |_| None).unwrap_err(), "not-wine");
        let mut flatpak = proton_game();
        flatpak.flatpak = true;
        assert_eq!(target(&flatpak, None, none, |_| None).unwrap_err(), "wine-flatpak");
        let mut contained = proton_game();
        contained.same_mounts = false;
        assert_eq!(target(&contained, None, none, |_| None).unwrap_err(), "wine-container");
        assert_eq!(target(&proton_game(), None, none, |_| None).unwrap_err(), "wine-no-launcher");
    }

    #[test]
    fn the_games_own_wineserver_socket_is_not_passed_on() {
        // As /proc shows a game started by another Wine process (Wine 9).
        let environ = split_nul(b"WINEPREFIX=/home/u/pfx\0WINELOADER=/usr/lib/wine/wine\0WINESERVERSOCKET=12\0WINEFSYNC=1\0");
        let env = shared_env(&environ);
        assert!(env.iter().all(|(key, _)| key != "WINESERVERSOCKET"));
        assert!(env.iter().any(|(key, _)| key == "WINEPREFIX"));
    }

    #[test]
    fn loaders_are_recognised() {
        assert!(is_wine_loader("wine64-preloader"));
        assert!(is_wine_loader("wine"));
        assert!(!is_wine_loader("game.exe"));
    }

    #[test]
    fn modern_wine_finds_bin_from_its_unix_folder() {
        let found = launcher_candidates(Path::new("/opt/wine-staging/lib/wine/x86_64-unix/wine64-preloader"));
        assert_eq!(found[0], PathBuf::from("/opt/wine-staging/bin/wine"));
    }

    #[test]
    fn proton_finds_its_own_wine() {
        let found = launcher_candidates(Path::new("/home/u/.steam/steamapps/common/Proton 9.0/files/bin/wine64-preloader"));
        assert_eq!(found[0], PathBuf::from("/home/u/.steam/steamapps/common/Proton 9.0/files/bin/wine"));
        assert_eq!(found.last().unwrap(), &PathBuf::from("/usr/bin/wine"));
    }

    #[test]
    fn the_environment_keeps_wine_and_drops_the_container() {
        let environ = split_nul(b"HOME=/home/u\0WINEPREFIX=/home/u/pfx\0WINEFSYNC=1\0WINEDEBUG=-all\0LD_LIBRARY_PATH=/usr/lib/pressure-vessel/overrides/lib:/opt/proton/lib\0PATH=/usr/bin\0");
        let env = shared_env(&environ);
        assert_eq!(env, vec![
            ("WINEPREFIX".into(), "/home/u/pfx".into()),
            ("WINEFSYNC".into(), "1".into()),
            ("LD_LIBRARY_PATH".into(), "/opt/proton/lib".into()),
        ]);
    }

    #[test]
    fn the_prefix_comes_from_wine_proton_or_home() {
        let home = Path::new("/home/u");
        assert_eq!(prefix(&[("WINEPREFIX".into(), "/p".into())], Some(home)), Some(PathBuf::from("/p")));
        assert_eq!(prefix(&[("STEAM_COMPAT_DATA_PATH".into(), "/s/compatdata/1".into())], Some(home)),
            Some(PathBuf::from("/s/compatdata/1/pfx")));
        assert_eq!(prefix(&[], Some(home)), Some(PathBuf::from("/home/u/.wine")));
    }

    #[test]
    fn a_32_bit_prefix_is_recognised() {
        assert!(prefix_is_32_bit("WINE REGISTRY Version 2\n;; All keys relative to \\\\Machine\n\n#arch=win32\n"));
        assert!(!prefix_is_32_bit("WINE REGISTRY Version 2\n#arch=win64\n"));
    }

    #[test]
    fn a_32_bit_prefix_is_reached_through_the_32_bit_wine() {
        let mut game = proton_game();
        game.exe = Some(PathBuf::from("/usr/lib/wine/wine"));
        game.environ = split_nul(b"WINEPREFIX=/home/u/pfx32\0");
        let on_disk = |path: &Path| path.starts_with("/usr") || path.to_string_lossy().ends_with("novel.exe");
        let reg = |path: &Path| {
            (path == Path::new("/home/u/pfx32/system.reg")).then(|| "WINE REGISTRY Version 2\n#arch=win32\n".to_string())
        };
        let found = target(&game, None, on_disk, reg).unwrap();
        assert!(found.win32);
        assert_eq!(found.launchers, vec![PathBuf::from("/usr/lib/wine/wine"), PathBuf::from("/usr/bin/wine")]);
        // A 64-bit prefix keeps every launcher.
        let found = target(&game, None, on_disk, |_| Some("#arch=win64\n".into())).unwrap();
        assert!(!found.win32);
        assert!(found.launchers.contains(&PathBuf::from("/usr/lib/wine/wine64")));
        // Only wine64 next to the loader: nothing can start the helper.
        let only64 = |path: &Path| path.to_string_lossy().contains("wine64") || path.to_string_lossy().ends_with("novel.exe");
        game.exe = Some(PathBuf::from("/opt/w/bin/wine64-preloader"));
        assert_eq!(target(&game, None, only64, reg).unwrap_err(), "wine-no-launcher");
    }

    #[test]
    fn the_game_is_the_first_exe_after_proton_steam() {
        let cmdline = split_nul(b"c:\\windows\\system32\\steam.exe\0C:\\Games\\Novel\\novel.exe\0-fullscreen\0");
        assert_eq!(windows_executable(&cmdline).as_deref(), Some("C:\\Games\\Novel\\novel.exe"));
        assert_eq!(image_name("C:\\Games\\Novel\\novel.exe"), "novel.exe");
    }

    #[test]
    fn windows_paths_go_through_dosdevices() {
        assert_eq!(unix_path(Path::new("/p"), "C:\\Games\\Novel\\novel.exe"),
            Some(PathBuf::from("/p/dosdevices/c:/Games/Novel/novel.exe")));
        assert_eq!(unix_path(Path::new("/p"), "Z:\\home\\u\\vn\\game.exe"),
            Some(PathBuf::from("/p/dosdevices/z:/home/u/vn/game.exe")));
        assert_eq!(unix_path(Path::new("/p"), "C:\\..\\etc"), None);
        assert_eq!(unix_path(Path::new("/p"), "/home/u/game.exe"), Some(PathBuf::from("/home/u/game.exe")));
    }
}
