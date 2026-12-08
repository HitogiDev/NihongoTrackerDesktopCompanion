//! Games that run inside an emulator: which emulator, the game ID and a clean
//! name from the window title.
//!
//! Adapted from `emulators.rs` of shiori (https://github.com/lennmoe/shiori),
//! Copyright (c) 2026 len, MIT License. See `THIRD_PARTY_LICENSES.md`.
//!
//! One emulator executable runs many games, so a library entry of an emulated
//! game is keyed as `<exe>#<game id>` (see [`entry_key`]).

use std::sync::LazyLock;

use fancy_regex::Regex;

const EMULATORS: [(&str, &str); 18] = [
    ("ryujinx", "Ryujinx"),
    ("yuzu", "yuzu"),
    ("suyu", "suyu"),
    ("sudachi", "Sudachi"),
    ("citron", "Citron"),
    ("torzu", "Torzu"),
    ("ppsspp", "PPSSPP"),
    ("vita3k", "Vita3K"),
    ("rpcs3", "RPCS3"),
    ("duckstation", "DuckStation"),
    ("pcsx2", "PCSX2"),
    ("dolphin", "Dolphin"),
    ("citra", "Citra"),
    ("lime3ds", "Lime3DS"),
    ("azahar", "Azahar"),
    ("melonds", "melonDS"),
    ("desmume", "DeSmuME"),
    ("retroarch", "RetroArch"),
];

static GAME_ID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:0100|0004)[0-9A-Fa-f]{12}\b|\b[A-Z]{4}[-_]?\d{5}\b|(?<=\()[A-Z0-9]{6}(?=\))").expect("game id")
});
static BRACKETED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\([^)]*\)|\[[^\]]*\]").expect("brackets"));
static SEPARATORS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*(?:\|\|?|\s[-–—]\s|\s:\s)\s*").expect("separators"));
static TRAILING_VERSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s+v?\d+(?:\.\d+)+\S*$").expect("version"));
static NOISE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^v?\d[\d.]*\S*$|^(?:emulation\s+)?(?:paused|running|stopped|suspended|booting|loading|idle|frame\s+advance)$|\b(?:fps|vps|vulkan|opengl|direct3d|d3d1[12]|directx|jit\w*|nvidia|amd|intel|geforce|radeon|64-bit|32-bit|x64|sse2|avx2?)\b|%",
    )
    .expect("noise")
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmulatedGame {
    pub emulator: &'static str,
    /// The disc or title ID in lowercase, or a slug of the name when the title
    /// shows no ID.
    pub id: String,
    /// Empty when the title shows only an ID.
    pub name: String,
}

impl EmulatedGame {
    /// What to search for and show. Without a name, the emulator and the ID.
    pub fn display_name(&self) -> String {
        if self.name.is_empty() { format!("{} {}", self.emulator, self.id.to_uppercase()) } else { self.name.clone() }
    }
}

fn stem(exe: &str) -> String {
    let lower = exe.to_ascii_lowercase();
    lower.strip_suffix(".exe").unwrap_or(&lower).to_string()
}

/// The emulator that an executable belongs to.
pub fn emulator_name(exe: &str) -> Option<&'static str> {
    let stem = stem(exe);
    EMULATORS.iter().find(|(prefix, _)| stem.starts_with(prefix)).map(|(_, name)| *name)
}

/// The game in an emulator window, or `None` for another program or an
/// emulator without a running game.
pub fn game_in_window(exe: &str, title: &str) -> Option<EmulatedGame> {
    let emulator = emulator_name(exe)?;
    let found_id = GAME_ID.find(title).ok().flatten().map(|m| m.as_str().to_string());
    let name = name_from_title(title, emulator, &stem(exe));
    let id = found_id.map(|id| id.replace(['-', '_'], "").to_lowercase()).unwrap_or_else(|| slug(&name));
    if id.is_empty() {
        return None;
    }
    Some(EmulatedGame { emulator, id, name })
}

/// The library key of an emulated game.
pub fn entry_key(exe: &str, game_id: &str) -> String {
    format!("{}#{}", exe.to_ascii_lowercase(), game_id)
}

/// The process part of a library key: `ryujinx.exe#0100…` gives `ryujinx.exe`
/// and the game ID. A normal key has no game ID.
pub fn split_key(key: &str) -> (&str, Option<&str>) {
    match key.split_once('#') {
        Some((exe, id)) if !id.is_empty() => (exe, Some(id)),
        _ => (key, None),
    }
}

fn name_from_title(title: &str, emulator: &str, stem: &str) -> String {
    let without_ids = GAME_ID.replace_all(title, "");
    let without_brackets = BRACKETED.replace_all(&without_ids, " ");
    let emulator = emulator.to_lowercase();
    SEPARATORS
        .split(&without_brackets)
        .filter_map(Result::ok)
        .map(|part| part.trim_matches(|c| " -–—:|".contains(c)))
        .map(|part| TRAILING_VERSION.replace(part, "").trim().to_string())
        .find(|part| {
            let lower = part.to_lowercase();
            !part.is_empty() && !lower.contains(&emulator) && !lower.contains(stem) && !NOISE.is_match(part).unwrap_or(false)
        })
        .unwrap_or_default()
}

fn slug(name: &str) -> String {
    let slug: String = name.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect();
    slug.split('_').filter(|s| !s.is_empty()).collect::<Vec<_>>().join("_").chars().take(40).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(exe: &str, title: &str) -> Option<(String, String)> {
        game_in_window(exe, title).map(|g| (g.id.clone(), g.display_name()))
    }

    #[test]
    fn reads_the_game_from_emulator_titles() {
        assert_eq!(
            game("Ryujinx.exe", "Ryujinx 1.3.272 v1.0.0 (0100859027B4C000) (64-bit)"),
            Some(("0100859027b4c000".into(), "Ryujinx 0100859027B4C000".into()))
        );
        assert_eq!(
            game("Ryujinx.exe", "Ryujinx 1.1.1376 - Famicom Detective Club v1.0.0 (0100D5C00F0A2000) (64-bit)"),
            Some(("0100d5c00f0a2000".into(), "Famicom Detective Club".into()))
        );
        assert_eq!(game("PPSSPPWindows64.exe", "PPSSPP v1.17.1 - ULJM05432 : Kanon"), Some(("uljm05432".into(), "Kanon".into())));
        assert_eq!(game("yuzu.exe", "yuzu 1734 | Steins;Gate | 1.0.0 | Vulkan"), Some(("steins_gate".into(), "Steins;Gate".into())));
    }

    #[test]
    fn leaves_other_windows_alone() {
        assert!(game("Ryujinx.exe", "Ryujinx 1.3.272").is_none());
        assert!(game("SiglusEngine.exe", "Sayonara o Oshiete").is_none());
    }

    #[test]
    fn an_emulator_without_a_game_is_not_a_game() {
        let exe = "DeSmuME_0.9.13_x64.exe";
        assert!(emulator_name(exe).is_some());
        assert!(game(exe, "DeSmuME 0.9.13 x64 SSE2").is_none());
        let found = game(exe, "DeSmuME 0.9.13 x64 SSE2 | Tokimeki Memorial Girl's Side").unwrap();
        assert_eq!(found.1, "Tokimeki Memorial Girl's Side");
        assert!(game(exe, "DeSmuME 0.9.13 x64 SSE2 | Paused").is_none());
        assert!(game("melonDS.exe", "melonDS 0.9.5 - Emulation paused").is_none());
    }

    #[test]
    fn library_keys_carry_the_game_id() {
        let key = entry_key("Ryujinx.exe", "0100d5c00f0a2000");
        assert_eq!(key, "ryujinx.exe#0100d5c00f0a2000");
        assert_eq!(split_key(&key), ("ryujinx.exe", Some("0100d5c00f0a2000")));
        assert_eq!(split_key("aokana.exe"), ("aokana.exe", None));
        assert_eq!(split_key("odd.exe#"), ("odd.exe#", None));
    }
}
