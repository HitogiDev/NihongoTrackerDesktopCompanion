//! Fills the manual add form from one program, a file or a running process.
//! It uses the same signals as the automatic detection (`detect.rs`): the
//! novel engine, the Steam manifest, an emulated game and the window title.

use std::path::Path;

use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ProgramGuess {
    /// The library key: the lowercase process name, or `<exe>#<game id>` for
    /// a game in an emulator.
    pub exe: String,
    /// The file to start the work, when it is known.
    pub launch_path: Option<String>,
    /// `vn` or `game`.
    pub media_type: String,
    pub engine: Option<String>,
    pub steam: Option<String>,
    pub emulator: Option<String>,
    /// The text to search NihongoTracker for. Empty when nothing is usable.
    pub query: String,
    /// The program is a launcher, a configuration tool or an uninstaller.
    pub helper: bool,
}

/// Folder names that say nothing about the work.
const GENERIC_FOLDERS: &[&str] = &[
    "bin", "bin32", "bin64", "x64", "x86", "win32", "win64", "windows", "game", "games", "app", "release",
    "data", "program", "system", "exe", "common", "steamapps", "program files", "program files (x86)",
    "desktop", "downloads", "documents",
];

/// The first folder above the executable whose name can name the work.
fn folder_name(exe_path: &Path, exe_stem: &str) -> Option<String> {
    exe_path.ancestors().skip(1).take(3).find_map(|dir| {
        let name = dir.file_name()?.to_string_lossy().trim().to_string();
        let lower = name.to_lowercase();
        let usable = name.chars().count() >= 2
            && !GENERIC_FOLDERS.contains(&lower.as_str())
            && lower != exe_stem.to_lowercase();
        usable.then_some(name)
    })
}

/// The search text, from the best source: the Steam name, the window title,
/// the folder of the game, then the executable name.
pub fn guess_query(steam: Option<&str>, title: Option<&str>, exe_path: Option<&Path>, exe: &str) -> String {
    if let Some(name) = steam.filter(|name| !name.trim().is_empty()) {
        return name.trim().to_string();
    }
    let from_title = title
        .map(crate::engines::clean_title)
        .map(|cleaned| crate::engines::search_query(&cleaned))
        .filter(|query| query.chars().count() >= 2);
    if let Some(query) = from_title {
        return query;
    }
    let stem = exe.rsplit_once('.').map_or(exe, |(stem, _)| stem);
    let folder = exe_path.and_then(|path| folder_name(path, stem));
    let raw = folder.unwrap_or_else(|| stem.replace(['_', '-'], " "));
    crate::engines::search_query(&crate::engines::clean_title(&raw))
}

/// What one program says about itself. `listing` is the folder of `exe_path`
/// (`engines::folder_listing`). `steam` and `window` are read by the caller.
pub fn guess(
    exe: &str,
    exe_path: Option<&Path>,
    window: Option<(&str, &str)>,
    listing: &[String],
    steam: Option<String>,
) -> ProgramGuess {
    let exe = exe.to_ascii_lowercase();
    let (title, class) = window.unzip();
    let launch_path = exe_path.map(|path| path.to_string_lossy().into_owned());
    let helper = crate::engines::is_helper_exe(&exe);
    if let Some(game) = title.and_then(|title| crate::emulators::game_in_window(&exe, title)) {
        return ProgramGuess {
            exe: crate::emulators::entry_key(&exe, &game.id),
            launch_path,
            media_type: "game".into(),
            engine: None,
            steam: None,
            emulator: Some(game.emulator.to_string()),
            query: game.display_name(),
            helper,
        };
    }
    let engine = crate::engines::detect(&exe, class.unwrap_or(""), exe_path, listing).map(|(name, _)| name.to_string());
    let query = guess_query(steam.as_deref(), title, exe_path, &exe);
    // A Steam program without a novel engine is a game. Anything else is
    // most likely a novel, which is what users add by hand.
    let media_type = if engine.is_none() && steam.is_some() { "game" } else { "vn" };
    ProgramGuess { exe, launch_path, media_type: media_type.into(), engine, steam, emulator: None, query, helper }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn path(text: &str) -> PathBuf {
        PathBuf::from(text.replace('\\', std::path::MAIN_SEPARATOR_STR))
    }

    #[test]
    fn the_steam_name_wins_then_the_title() {
        let exe = path(r"C:\Games\Sabbat\SabbatOfTheWitch.exe");
        assert_eq!(guess_query(Some("Sabbat of the Witch"), Some("サノバウィッチ"), Some(&exe), "sabbatofthewitch.exe"), "Sabbat of the Witch");
        assert_eq!(guess_query(None, Some("千恋＊万花 ver1.02"), Some(&exe), "senren.exe"), "千恋＊万花");
    }

    #[test]
    fn without_a_title_the_folder_names_the_work() {
        let exe = path(r"D:\VN\サクラノ詩\bin\siglusengine.exe");
        assert_eq!(guess_query(None, None, Some(&exe), "siglusengine.exe"), "サクラノ詩");
        let flat = path(r"D:\Games\amairo\amairo.exe");
        assert_eq!(guess_query(None, Some(""), Some(&flat), "amairo.exe"), "amairo");
        assert_eq!(guess_query(None, None, None, "summer_pockets.exe"), "summer pockets");
    }

    #[test]
    fn a_steam_game_without_an_engine_is_a_game() {
        let exe = path(r"C:\Steam\steamapps\common\Persona 5 Royal\P5R.exe");
        let found = guess("P5R.exe", Some(&exe), None, &[], Some("Persona 5 Royal".into()));
        assert_eq!(found.media_type, "game");
        assert_eq!(found.exe, "p5r.exe");
        assert_eq!(found.query, "Persona 5 Royal");
        let novel = guess("game.exe", Some(&exe), None, &[], None);
        assert_eq!(novel.media_type, "vn");
    }

    #[test]
    fn a_launcher_is_flagged() {
        assert!(guess("launcher.exe", None, None, &[], None).helper);
        assert!(!guess("amairo.exe", None, None, &[], None).helper);
    }
}
