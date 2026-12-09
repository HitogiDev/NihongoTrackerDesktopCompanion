//! Visual novel engine recognition for windows that are not in the library.
//!
//! Adapted from `engines.rs` of shiori (https://github.com/lennmoe/shiori),
//! Copyright (c) 2026 len, MIT License. See `THIRD_PARTY_LICENSES.md`.
//!
//! A window gets points for an executable name that an engine uses, for engine
//! files next to the executable, and for a window class of that engine. The
//! class adds points only when the executable or its folder already matched,
//! because a generic class such as `SDL_app` alone proves nothing.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use fancy_regex::Regex;

/// Points for an engine executable name.
const EXE_POINTS: u32 = 40;
/// Points for engine files in the folder of the executable.
const FILES_POINTS: u32 = 20;
/// Points for an engine window class, after one of the other signals.
const CLASS_POINTS: u32 = 25;
/// The lowest score that counts as a visual novel.
pub const MIN_SCORE: u32 = 20;

/// Programs that are never a visual novel. Media players are excluded
/// separately through `players::lookup`.
pub const BUILTIN_BLACKLIST: &[&str] = &[
    "explorer.exe",
    "chrome.exe",
    "firefox.exe",
    "msedge.exe",
    "brave.exe",
    "opera.exe",
    "vivaldi.exe",
    "discord.exe",
    "spotify.exe",
    "code.exe",
    "devenv.exe",
    "steam.exe",
    "steamwebhelper.exe",
    "obs64.exe",
    "obs32.exe",
    "notepad.exe",
    "notepad++.exe",
    "python.exe",
    "pythonw.exe",
    "cmd.exe",
    "powershell.exe",
    "pwsh.exe",
    "windowsterminal.exe",
    "textinputhost.exe",
    "searchhost.exe",
    "applicationframehost.exe",
    "systemsettings.exe",
    "taskmgr.exe",
    "msedgewebview2.exe",
    "lockapp.exe",
    "shellexperiencehost.exe",
    "startmenuexperiencehost.exe",
    "sechealthui.exe",
    "searchapp.exe",
    "searchui.exe",
    "peopleexperiencehost.exe",
    "widgets.exe",
    "gamebar.exe",
    "phoneexperiencehost.exe",
    // Text hookers and helpers that often sit next to a game.
    "textractor.exe",
    "lunatranslator.exe",
    "lunahost.exe",
    "localeemulator.exe",
    "leproc.exe",
    "ntleas.exe",
    "nihongotrackerdesktopcompanion.exe",
    "nihongo-tracker-desktop-companion.exe",
];

static HELPER_EXE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^(?:launcher|config|configtool|setup|settings|unins\d*|uninstall|update|updater|crashreport|crashhandler|language)(?:[_-]?(?:x64|x86|64|32))?\.exe$",
    )
    .expect("helper pattern")
});

/// Launchers, configuration tools and uninstallers next to a game.
pub fn is_helper_exe(exe: &str) -> bool {
    HELPER_EXE.is_match(exe).unwrap_or(false)
}

/// Programs under the Windows folder (lock screen, settings, shell parts).
pub fn is_system_app(exe_path: &str) -> bool {
    let path = exe_path.replace('/', "\\").to_ascii_lowercase();
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let root = format!("{}\\", root.trim_end_matches('\\').to_ascii_lowercase());
    cfg!(windows) && path.starts_with(&root)
}

pub fn is_blacklisted(exe: &str) -> bool {
    BUILTIN_BLACKLIST.contains(&exe.to_ascii_lowercase().as_str())
}

pub struct Engine {
    pub name: &'static str,
    exe_patterns: Vec<Regex>,
    class_patterns: Vec<Regex>,
    dir_files: &'static [&'static str],
}

fn rx(patterns: &[&str]) -> Vec<Regex> {
    patterns.iter().map(|p| Regex::new(p).expect("engine pattern")).collect()
}

/// The names in the folder of the executable, lowercased. Read once for each
/// candidate by the caller, because the folder rarely changes.
pub fn folder_listing(exe_path: &Path) -> Vec<String> {
    exe_path
        .parent()
        .and_then(|dir| std::fs::read_dir(dir).ok())
        .map(|entries| entries.flatten().map(|e| e.file_name().to_string_lossy().to_lowercase()).collect())
        .unwrap_or_default()
}

/// The entry of `dir` with the lowercase name `name`. The listing is
/// lowercase, and the file system can be case sensitive (Linux).
fn on_disk(dir: &Path, name: &str) -> Option<PathBuf> {
    let exact = dir.join(name);
    if exact.exists() {
        return Some(exact);
    }
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .find(|entry| entry.file_name().to_string_lossy().to_lowercase() == name)
        .map(|entry| entry.path())
}

/// A rule that starts with `.` matches an extension. A rule with `/` names a
/// file inside a folder, and a folder rule that starts with `_` matches the end
/// of the folder name (`_data/` matches `Game_Data/`). Other rules match a
/// whole name.
fn rule_matches(rule: &str, listing: &[String], dir: Option<&Path>) -> bool {
    if let Some((folder, rest)) = rule.split_once('/') {
        let Some(dir) = dir else { return false };
        return listing.iter().any(|name| {
            let folder_ok = if folder.starts_with('_') { name.ends_with(folder) } else { name == folder };
            folder_ok && on_disk(dir, name).is_some_and(|folder| folder.join(rest).exists())
        });
    }
    if rule.starts_with('.') {
        listing.iter().any(|name| name.ends_with(rule))
    } else {
        listing.iter().any(|name| name == rule)
    }
}

impl Engine {
    fn new(name: &'static str, exe: &[&str], class: &[&str], dir_files: &'static [&'static str]) -> Self {
        Engine { name, exe_patterns: rx(exe), class_patterns: rx(class), dir_files }
    }

    fn score(&self, exe: &str, class: &str, listing: &[String], dir: Option<&Path>) -> u32 {
        let exe = exe.to_lowercase();
        let class = class.to_lowercase();
        let mut points = 0;
        if self.exe_patterns.iter().any(|r| r.is_match(&exe).unwrap_or(false)) {
            points += EXE_POINTS;
        }
        if self.dir_files.iter().any(|rule| rule_matches(rule, listing, dir)) {
            points += FILES_POINTS;
        }
        if points > 0 && !class.is_empty() && self.class_patterns.iter().any(|r| r.is_match(&class).unwrap_or(false)) {
            points += CLASS_POINTS;
        }
        points
    }
}

static ENGINES: LazyLock<Vec<Engine>> = LazyLock::new(|| {
    vec![
        Engine::new("Ren'Py", &[], &[r"^sdl_app$", r"pygame", r"renpy"], &[".rpa", "renpy", "game/script.rpyc", "game/script.rpy"]),
        Engine::new("KiriKiri", &[r"^krkr", r"kirikiri"], &[r"tvp", r"kirikiri"], &[".xp3", "startup.tjs"]),
        Engine::new("BGI", &[r"^bgi\.exe$", r"ethornell"], &[], &["sysgrp.arc", "sysprg.arc", "data01000.arc", "bgi.gdb"]),
        Engine::new("AdvHD", &[r"^advhd"], &[], &["rio.arc", ".ws2"]),
        Engine::new("CatSystem2", &[r"^cs2\.exe$", r"catsystem"], &[], &["scene.int", "config.int", "cs2.conf"]),
        Engine::new("KaGuYa", &[r"kaguya"], &[], &["message.dat"]),
        Engine::new("Majiro", &[r"majiro"], &[], &["scenario.arc", ".mjo"]),
        Engine::new("Musica", &[r"musica"], &[], &["scr.paz", "sys.paz"]),
        Engine::new("Propeller", &[], &[], &[".mpk"]),
        Engine::new("ShSystem", &[], &[], &[".hxp", ".hst"]),
        Engine::new("AI6WIN", &[r"^ai[56]win"], &[], &["mes.arc"]),
        Engine::new("QLIE", &[r"qlie"], &[], &[".pack"]),
        Engine::new("Softpal", &[], &[], &["pal.dll", "script.src"]),
        Engine::new("SystemNNN", &[r"systemnnn"], &[], &[".spt", ".nnn"]),
        Engine::new("TmrHiroAdvSystem", &[], &[], &[".srp"]),
        Engine::new("TyranoScript", &[r"tyrano"], &[r"^nw_", r"chrome_widgetwin"], &["tyrano", "data/scenario"]),
        Engine::new("SiglusEngine", &[r"siglus", r"^gameexe"], &[], &["scene.pck", "gameexe.dat"]),
        Engine::new("RealLive", &[r"reallive", r"^rlvm"], &[], &["seen.txt", "gameexe.ini"]),
        Engine::new("Artemis", &[r"artemis"], &[], &[".pfs"]),
        Engine::new("YU-RIS", &[r"yuris", r"^ys_"], &[], &["ysbin", ".ypf"]),
        Engine::new("NScripter", &[r"nscr", r"onscripter", r"^ons\.exe$"], &[], &["nscript.dat", "arc.nsa"]),
        Engine::new("LiveMaker", &[], &[], &["live.dll"]),
        Engine::new("Unity", &[], &[r"^unitywndclass$"], &["_data/globalgamemanagers", "unityplayer.dll"]),
    ]
});

/// The best engine for a window and its score, or `None` below [`MIN_SCORE`].
/// `listing` comes from [`folder_listing`] for `exe_path`.
pub fn detect(exe: &str, class: &str, exe_path: Option<&Path>, listing: &[String]) -> Option<(&'static str, u32)> {
    if is_blacklisted(exe) || is_helper_exe(exe) {
        return None;
    }
    let dir = exe_path.and_then(Path::parent);
    ENGINES
        .iter()
        .map(|engine| (engine.name, engine.score(exe, class, listing, dir)))
        .max_by_key(|(_, score)| *score)
        .filter(|(_, score)| *score >= MIN_SCORE)
}

static COMMON_CLEANERS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"\s*[-–—]\s*steam\s*$",
        r"[\(\[【]?R[\-\s]?18\+?[\)\]】]?(?:版|edition)?[@＠]*",
        r"\s*\[?\d{3,4}\s*[xX]\s*\d{3,4}\]?",
        r"\s*\bver(?:sion)?\.?\s*\d+(?:[.;]\d+)*[a-z]?\b",
        r"\s*\[ver\.[^\]]*\]",
        r"\s*[\[(]\s*v?\d+(?:[.;]\d+)+[a-z]?\s*[\])]",
        r"\s*\bv\d+(?:[.;]\d+)+[a-z]?\b",
        r"\s*(?<![\w/])\d+[.;]\d+(?:[.;]\d+)*[a-z]?\b",
        r"\s*\bfps[:=]?\s*\d+\b",
        r"\s*\bDirect3D\b|\s*\bOpenGL\b",
        r"\s*[\[(（【][^\])）】]*\b(?:edition|hd|remaster(?:ed)?|english|steam|uncensored|full\s*voice|patch(?:ed)?|translat\w*)\b[^\])）】]*[\])）】]",
        r"\s*[\[(（【]\s*[\])）】]",
    ]
    .iter()
    .map(|p| Regex::new(&format!("(?i){p}")).expect("cleaner"))
    .collect()
});

static MULTI_SPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s{2,}").expect("spaces"));
static SECTION_TAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+[-–—~～|]\s.*$|\s*[～~].*$").expect("tail"));
static BRACKETS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\[\]（）()【】「」『』]").expect("brackets"));

fn tidy(text: &str) -> String {
    let text = MULTI_SPACE.replace_all(text, " ");
    text.trim().trim_matches(|c: char| " -–—|:·•".contains(c)).trim().to_string()
}

/// Removes versions, resolutions, edition tags and the Steam suffix from a
/// window title. A Shift-JIS full-width space that was read as two bytes
/// becomes a normal space.
pub fn clean_title(title: &str) -> String {
    let mut out = title.replace("\u{81}\u{40}", " ").replace('\u{3000}', " ");
    for r in COMMON_CLEANERS.iter() {
        out = r.replace_all(&out, "").into_owned();
    }
    tidy(&out)
}

/// The text to search for a cleaned title: the part before a chapter or
/// route section, without brackets. Falls back to the cleaned title.
pub fn search_query(cleaned: &str) -> String {
    let head = SECTION_TAIL.replace(cleaned, "");
    let head = BRACKETS.replace_all(&head, " ");
    let head = tidy(&head);
    if head.chars().count() < 2 { cleaned.trim().to_string() } else { head }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn file_rules_match_whole_names_and_extensions() {
        assert!(rule_matches(".pack", &names(&["data0.pack"]), None));
        assert!(!rule_matches(".pack", &names(&["microsoft.system.package.metadata"]), None));
        assert!(rule_matches("pal.dll", &names(&["pal.dll"]), None));
        assert!(!rule_matches("pal.dll", &names(&["opal.dll"]), None));
    }

    #[test]
    fn folder_rules_look_inside_the_folder() {
        let dir = std::env::temp_dir().join(format!("ntdc-engines-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Sakura_Data")).unwrap();
        std::fs::write(dir.join("Sakura_Data").join("globalgamemanagers"), b"").unwrap();
        let listing = names(&["sakura_data", "sakura.exe"]);
        assert!(rule_matches("_data/globalgamemanagers", &listing, Some(&dir)));
        assert!(!rule_matches("game/script.rpyc", &listing, Some(&dir)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn launchers_are_not_games() {
        assert!(is_helper_exe("LAUNCHER.exe"));
        assert!(is_helper_exe("LAUNCHER_x64.exe"));
        assert!(is_helper_exe("unins000.exe"));
        assert!(!is_helper_exe("nine_kokoiro.exe"));
        assert!(!is_helper_exe("launcher_of_dreams.exe"));
    }

    #[test]
    fn engines_score_by_executable_files_and_class() {
        assert_eq!(detect("krkr.exe", "", None, &[]), Some(("KiriKiri", EXE_POINTS)));
        assert_eq!(detect("game.exe", "TVPMainWindow", None, &names(&["data.xp3"])), Some(("KiriKiri", FILES_POINTS + CLASS_POINTS)));
        assert_eq!(detect("siglusengine.exe", "", None, &names(&["scene.pck"])), Some(("SiglusEngine", EXE_POINTS + FILES_POINTS)));
        // A class alone proves nothing.
        assert_eq!(detect("random.exe", "SDL_app", None, &[]), None);
        assert_eq!(detect("random.exe", "", None, &names(&["readme.txt"])), None);
    }

    #[test]
    fn blacklisted_and_helper_programs_never_match() {
        assert_eq!(detect("explorer.exe", "", None, &names(&["data.xp3"])), None);
        assert_eq!(detect("config.exe", "", None, &names(&["data.xp3"])), None);
    }

    #[test]
    fn titles_lose_versions_and_edition_tags() {
        let cases = [
            ("Hapymaher ver1.02 [1280x720]", "Hapymaher"),
            ("Senren*Banka - Steam", "Senren*Banka"),
            ("Game (R18) v1.0.3", "Game"),
            ("Fate/stay night 2.0 Direct3D", "Fate/stay night"),
            ("CLANNAD [English HD Edition] May 11 (Sun.)", "CLANNAD May 11 (Sun.)"),
            ("Game (Steam Edition) - Chapter 2", "Game - Chapter 2"),
            ("サクラノ詩\u{3000}－櫻の森の上を舞う－", "サクラノ詩 －櫻の森の上を舞う－"),
        ];
        for (title, want) in cases {
            assert_eq!(clean_title(title), want, "title: {title}");
        }
    }

    #[test]
    fn the_search_query_drops_the_section() {
        assert_eq!(search_query("Senren*Banka - Chapter 4: Yoshino Route"), "Senren*Banka");
        assert_eq!(search_query("Sayonara wo Oshiete ~Day 3~"), "Sayonara wo Oshiete");
        assert_eq!(search_query("【千恋＊万花】"), "千恋＊万花");
        assert_eq!(search_query("Re:LieF"), "Re:LieF");
    }
}
