//! RPG Maker MV and MZ: the actors' names a message's `\N[n]` code stands for.
//!
//! Adaptado de kimochi (hamstu/kimochi, GPL-3.0): `src-tauri/src/text_hook/rpgmaker.rs`.
//!
//! The engine's own hook sends a message before its codes are drawn, so a speaker's name or one
//! mentioned in a line comes as `\N[2]`. Taken out (`hook_text::strip_markup`), the line loses the
//! name (`「また明日、様」`). The names are in the game's database, `data/Actors.json`
//! (`www/data/` for MV), as the game starts with them.

use std::path::Path;
use std::sync::OnceLock;

use regex::{Captures, Regex};

/// Actor names by id (index 0 is unused, as in the database), from the game beside `exe`; empty
/// for any other game, or a database that cannot be read (an encrypted one).
pub fn actor_names(exe: &Path) -> Vec<String> {
    let Some(dir) = exe.parent() else { return Vec::new() };
    ["data/Actors.json", "www/data/Actors.json"]
        .iter()
        .find_map(|p| std::fs::read_to_string(dir.join(p)).ok())
        .map(|text| parse(&text))
        .unwrap_or_default()
}

fn parse(text: &str) -> Vec<String> {
    let Ok(serde_json::Value::Array(actors)) =
        serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}'))
    else {
        return Vec::new();
    };
    actors.iter().map(|a| a["name"].as_str().unwrap_or_default().to_string()).collect()
}

/// `text` with each actor code (`\N[2]`) as the actor's name, where `names` has it. A speaker's
/// tag (`<\N[1]>`) stays for `strip_markup` to take out: the game shows it in a name box of its own.
pub fn with_names(text: &str, names: &[String]) -> String {
    static CODE: OnceLock<Regex> = OnceLock::new();
    if names.is_empty() || !text.contains('\\') {
        return text.to_string();
    }
    let code = CODE.get_or_init(|| Regex::new(r"(<)?\\[Nn]\[(\d+)\](>)?").expect("actor code"));
    code.replace_all(text, |caps: &Captures| {
        let name = caps[2].parse::<usize>().ok().and_then(|n| names.get(n)).filter(|n| !n.is_empty());
        match name {
            Some(_) if caps.get(1).is_some() && caps.get(3).is_some() => caps[0].to_string(),
            Some(name) => {
                format!("{}{name}{}", caps.get(1).map_or("", |m| m.as_str()), caps.get(3).map_or("", |m| m.as_str()))
            }
            None => caps[0].to_string(),
        }
    })
    .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names() -> Vec<String> {
        parse(r#"[null,{"id":1,"name":"アリス"},{"id":2,"name":"ボブ"},{"id":3,"name":""}]"#)
    }

    #[test]
    fn actor_codes_are_the_actors_names() {
        assert_eq!(names(), vec!["", "アリス", "ボブ", ""]);
        assert_eq!(with_names("<\\n[1]>\n「また明日、\\N[2]様」", &names()), "<\\n[1]>\n「また明日、ボブ様」");
        assert_eq!(with_names("\\N[3]と\\N[9]", &names()), "\\N[3]と\\N[9]");
        assert_eq!(with_names("\\N[1]", &[]), "\\N[1]");
        assert_eq!(parse("not json"), Vec::<String>::new());
    }

    #[test]
    fn a_resolved_line_keeps_the_name_after_cleaning() {
        let line = with_names("<\\n[1]>\n「また明日、\\N[2]様」", &names());
        assert_eq!(crate::hook_text::strip_markup(&line), "「また明日、ボブ様」");
    }
}
