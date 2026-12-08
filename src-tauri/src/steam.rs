//! Installed Steam games, read from the app manifests of each library folder.
//!
//! Adapted from `steam.rs` of shiori (https://github.com/lennmoe/shiori),
//! Copyright (c) 2026 len, MIT License. See `THIRD_PARTY_LICENSES.md`.
//!
//! A game started from Steam often has a window title that is not its name, so
//! the manifest name is a better search text. A game under a Steam library also
//! starts through `steam://rungameid/<id>`, which keeps the overlay and the
//! play time of Steam.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Steam installs and removes games while the app runs.
const CACHE_FOR: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SteamApp {
    pub id: String,
    pub name: String,
    pub install_dir: PathBuf,
}

/// The values of `key` in a VDF or ACF text, in order. These files are a
/// simple quoted key and value format, one pair per line.
fn vdf_values<'a>(text: &'a str, key: &str) -> Vec<&'a str> {
    let needle = format!("\"{}\"", key.to_lowercase());
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if !line.to_lowercase().starts_with(&needle) {
                return None;
            }
            let rest = line[needle.len()..].trim();
            rest.strip_prefix('"')?.strip_suffix('"')
        })
        .collect()
}

fn read_apps(roots: &[PathBuf]) -> Vec<SteamApp> {
    let mut libraries: Vec<PathBuf> = roots.to_vec();
    for root in roots {
        if let Ok(text) = std::fs::read_to_string(root.join("steamapps").join("libraryfolders.vdf")) {
            libraries.extend(vdf_values(&text, "path").into_iter().map(|p| PathBuf::from(p.replace("\\\\", "\\"))).filter(|p| p.is_dir()));
        }
    }
    libraries.sort();
    libraries.dedup();

    let mut apps = Vec::new();
    for library in libraries {
        let dir = library.join("steamapps");
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !(name.starts_with("appmanifest_") && name.ends_with(".acf")) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(entry.path()) else { continue };
            let (Some(id), Some(app_name), Some(install)) = (
                vdf_values(&text, "appid").first().copied(),
                vdf_values(&text, "name").first().copied(),
                vdf_values(&text, "installdir").first().copied(),
            ) else {
                continue;
            };
            apps.push(SteamApp { id: id.to_string(), name: app_name.to_string(), install_dir: dir.join("common").join(install) });
        }
    }
    apps
}

fn installed_apps() -> Arc<Vec<SteamApp>> {
    static CACHE: Mutex<Option<(Instant, Arc<Vec<SteamApp>>)>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, apps)) = cache.as_ref() {
        if at.elapsed() < CACHE_FOR {
            return apps.clone();
        }
    }
    let apps = Arc::new(read_apps(&crate::platform::steam_roots()));
    *cache = Some((Instant::now(), apps.clone()));
    apps
}

fn normalized(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/").to_lowercase().trim_end_matches('/').to_string()
}

fn app_in(apps: &[SteamApp], exe_path: &Path) -> Option<SteamApp> {
    let exe = normalized(exe_path);
    apps.iter().find(|app| exe.starts_with(&format!("{}/", normalized(&app.install_dir)))).cloned()
}

/// The Steam game that an executable belongs to.
pub fn app_for_exe(exe_path: &Path) -> Option<SteamApp> {
    if exe_path.as_os_str().is_empty() {
        return None;
    }
    app_in(&installed_apps(), exe_path)
}

/// The URL that starts a Steam game through the Steam client.
pub fn launch_url(app: &SteamApp) -> String {
    format!("steam://rungameid/{}", app.id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vdf_values_read_quoted_pairs() {
        let text = "\"AppState\"\n{\n\t\"appid\"\t\t\"1144400\"\n\t\"name\"\t\t\"Senren * Banka\"\n\t\"installdir\"\t\t\"SenrenBanka\"\n}";
        assert_eq!(vdf_values(text, "appid"), vec!["1144400"]);
        assert_eq!(vdf_values(text, "name"), vec!["Senren * Banka"]);
        assert_eq!(vdf_values(text, "missing"), Vec::<&str>::new());
    }

    #[test]
    fn manifests_in_every_library_are_read() {
        let root = std::env::temp_dir().join(format!("ntdc-steam-{}", std::process::id()));
        let second = root.join("second");
        std::fs::create_dir_all(root.join("steamapps")).unwrap();
        std::fs::create_dir_all(second.join("steamapps")).unwrap();
        let escaped = second.to_string_lossy().replace('\\', "\\\\");
        std::fs::write(root.join("steamapps/libraryfolders.vdf"), format!("\"libraryfolders\"\n{{\n\"1\"\n{{\n\"path\"\t\t\"{escaped}\"\n}}\n}}")).unwrap();
        std::fs::write(
            second.join("steamapps/appmanifest_1144400.acf"),
            "\"appid\"\t\"1144400\"\n\"name\"\t\"Senren * Banka\"\n\"installdir\"\t\"SenrenBanka\"\n",
        )
        .unwrap();

        let apps = read_apps(std::slice::from_ref(&root));
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].name, "Senren * Banka");
        let exe = apps[0].install_dir.join("SenrenBanka.exe");
        assert_eq!(app_in(&apps, &exe).map(|app| app.id), Some("1144400".into()));
        assert_eq!(app_in(&apps, &root.join("elsewhere.exe")), None);
        assert_eq!(launch_url(&apps[0]), "steam://rungameid/1144400");
        let _ = std::fs::remove_dir_all(&root);
    }
}
