//! How Play starts a library work: directly, through Steam, or through a
//! locale tool (Locale Emulator or NTLEA) for games that need a Japanese
//! system locale.
//!
//! Adapted from `launcher.rs` of shiori (https://github.com/lennmoe/shiori),
//! Copyright (c) 2026 len, MIT License. See `THIRD_PARTY_LICENSES.md`.

use std::path::{Path, PathBuf};

use crate::steam::SteamApp;

pub const LOCALE_EMULATOR: &str = "le";
pub const NTLEA: &str = "ntlea";

/// What to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    /// A plain start of the executable (also `.bat`, `.app` and `.desktop`,
    /// see `commands::launch_program`).
    Direct(PathBuf),
    /// A URL for the system handler (`steam://rungameid/…`).
    Url(String),
    /// A locale tool with the game as an argument, started in the game folder.
    Tool { program: PathBuf, args: Vec<String>, dir: PathBuf },
}

/// Chooses how to start a work. Errors are i18n keys under `library:`.
///
/// A locale tool wins over Steam: a user who chose one wants that locale,
/// and Steam would start the game without it.
pub fn plan(
    launch_path: Option<&str>,
    launcher: Option<&str>,
    locale_emulator: Option<&str>,
    ntlea: Option<&str>,
    steam: impl FnOnce(&Path) -> Option<SteamApp>,
    is_file: impl Fn(&Path) -> bool,
) -> Result<Launch, &'static str> {
    let game = launch_path.map(str::trim).filter(|p| !p.is_empty()).map(PathBuf::from).ok_or("errors.programNotFound")?;
    let tool = match launcher {
        Some(LOCALE_EMULATOR) => Some(locale_emulator),
        Some(NTLEA) => Some(ntlea),
        _ => None,
    };
    match tool {
        Some(tool) => {
            if !is_file(&game) {
                return Err("errors.programNotFound");
            }
            let program = tool.map(str::trim).filter(|p| !p.is_empty()).map(PathBuf::from).filter(|p| is_file(p)).ok_or("errors.toolMissing")?;
            let dir = game.parent().map(Path::to_path_buf).unwrap_or_default();
            let mut args = vec![game.to_string_lossy().to_string()];
            if launcher == Some(NTLEA) {
                // Code page 932 (Shift-JIS) and locale 1041 (Japanese).
                args.extend(["C932".to_string(), "L1041".to_string()]);
            }
            Ok(Launch::Tool { program, args, dir })
        }
        None => match steam(&game) {
            Some(app) => Ok(Launch::Url(crate::steam::launch_url(&app))),
            None => Ok(Launch::Direct(game)),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_paths::native_path;

    fn senren() -> SteamApp {
        SteamApp { id: "1144400".into(), name: "Senren * Banka".into(), install_dir: PathBuf::from(native_path(r"C:\Steam\steamapps\common\SenrenBanka")) }
    }

    #[test]
    fn a_normal_start_goes_through_steam_when_the_game_is_a_steam_game() {
        let game = native_path(r"C:\Steam\steamapps\common\SenrenBanka\SenrenBanka.exe");
        let game = game.as_str();
        assert_eq!(plan(Some(game), None, None, None, |_| Some(senren()), |_| true), Ok(Launch::Url("steam://rungameid/1144400".into())));
        assert_eq!(plan(Some(game), None, None, None, |_| None, |_| true), Ok(Launch::Direct(PathBuf::from(game))));
    }

    #[test]
    fn a_locale_tool_wins_over_steam_and_receives_the_game() {
        let game = native_path(r"C:\Games\Iroseka\iroseka.exe");
        let game = game.as_str();
        let tool = native_path(r"C:\Tools\LE\LEProc.exe");
        let launch = plan(Some(game), Some(LOCALE_EMULATOR), Some(tool.as_str()), None, |_| Some(senren()), |_| true).unwrap();
        assert_eq!(
            launch,
            Launch::Tool { program: PathBuf::from(&tool), args: vec![game.into()], dir: PathBuf::from(native_path(r"C:\Games\Iroseka")) }
        );
        let Launch::Tool { args, .. } = plan(Some(game), Some(NTLEA), None, Some(native_path(r"C:\Tools\ntleas.exe").as_str()), |_| None, |_| true).unwrap() else {
            panic!("NTLEA is a tool launch");
        };
        assert_eq!(args, vec![game.to_string(), "C932".into(), "L1041".into()]);
    }

    #[test]
    fn missing_paths_are_reported() {
        assert_eq!(plan(None, None, None, None, |_| None, |_| true), Err("errors.programNotFound"));
        assert_eq!(plan(Some("  "), None, None, None, |_| None, |_| true), Err("errors.programNotFound"));
        let game = native_path(r"C:\g.exe");
        let game = game.as_str();
        assert_eq!(plan(Some(game), Some(LOCALE_EMULATOR), None, None, |_| None, |_| true), Err("errors.toolMissing"));
        let only_game = |p: &Path| p.ends_with("g.exe");
        assert_eq!(plan(Some(game), Some(NTLEA), None, Some(native_path(r"C:\gone.exe").as_str()), |_| None, only_game), Err("errors.toolMissing"));
        assert_eq!(plan(Some(game), Some(NTLEA), None, Some(native_path(r"C:\t.exe").as_str()), |_| None, |_| false), Err("errors.programNotFound"));
    }
}
