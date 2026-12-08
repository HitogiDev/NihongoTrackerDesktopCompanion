//! Discord presence lines from user templates, with variables such as
//! `{title}` and `{section}`. The segment rules come from shiori
//! (`presence.rs`, MIT, Copyright (c) 2026 len.): a variable without a value
//! removes its segment and the separator in front of it.
//!
//! A template only changes a full presence. `discord::decide` keeps the
//! generic presence (adult, unresolved, generic mode, per-work privacy) fixed.

use serde::{Deserialize, Serialize};

/// The values of one presence, by variable name.
pub type Vars = Vec<(&'static str, String)>;

/// The variables a template can use, in the order the settings show them.
pub const VARIABLES: [&str; 8] = ["activity", "title", "section", "progress", "chars", "lines", "episode", "pages"];

/// The separators that split a line into segments.
const SEPARATORS: [&str; 5] = [" - ", " \u{2014} ", "\u{b7}", "|", "\u{30fb}"];

/// Discord rejects longer lines.
const MAX_LINE: usize = 128;

fn d_details() -> String {
    "{activity}".into()
}
fn d_state() -> String {
    "{progress}".into()
}
fn d_large_text() -> String {
    "{title}".into()
}

/// The lines of the presence builder. The defaults give the same presence as
/// no template.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct PresenceTemplate {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "d_details")]
    pub details: String,
    #[serde(default = "d_state")]
    pub state: String,
    #[serde(default = "d_large_text")]
    pub large_text: String,
}

impl Default for PresenceTemplate {
    fn default() -> Self {
        Self { enabled: false, details: d_details(), state: d_state(), large_text: d_large_text() }
    }
}

/// The lines a template gives, for the preview and for `discord::decide`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct FilledLines {
    pub details: String,
    pub state: String,
    pub large_text: String,
}

fn segments(template: &str) -> Vec<(&str, &str)> {
    let mut out = vec![];
    let mut sep = "";
    let mut rest = template;
    loop {
        let next = SEPARATORS
            .iter()
            .filter_map(|s| rest.find(s).map(|i| (i, *s)))
            .min_by_key(|(i, _)| *i);
        let Some((i, s)) = next else {
            out.push((sep, rest));
            return out;
        };
        out.push((sep, &rest[..i]));
        sep = s;
        rest = &rest[i + s.len()..];
    }
}

/// One segment with its variables replaced. `None` when the segment is empty,
/// or when it has variables and all of them are empty.
fn fill_segment(segment: &str, vars: &Vars) -> Option<String> {
    let mut out = String::new();
    let mut known = 0;
    let mut filled = 0;
    let mut rest = segment;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            out.push_str(&rest[open..]);
            rest = "";
            break;
        };
        match vars.iter().find(|(key, _)| *key == &after[..close]) {
            Some((_, value)) => {
                known += 1;
                filled += usize::from(!value.trim().is_empty());
                out.push_str(value);
            }
            None => out.push_str(&rest[open..open + close + 2]),
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    (!out.is_empty() && (known == 0 || filled > 0)).then_some(out)
}

/// A template line with its values. Unknown variables stay as typed.
pub fn fill(template: &str, vars: &Vars) -> String {
    let mut out = String::new();
    for (sep, segment) in segments(template) {
        let Some(text) = fill_segment(segment, vars) else {
            continue;
        };
        if !out.is_empty() {
            match sep {
                "\u{30fb}" => out.push('\u{30fb}'),
                _ => out.push_str(&format!(" {} ", sep.trim())),
            }
        }
        out.push_str(&text);
    }
    if out.chars().count() < 2 {
        String::new()
    } else {
        out.chars().take(MAX_LINE).collect()
    }
}

/// All three lines. A line that comes out empty keeps its value from `fallback`,
/// because Discord needs at least two characters in a line.
pub fn fill_lines(template: &PresenceTemplate, vars: &Vars, fallback: &FilledLines) -> FilledLines {
    let pick = |line: &str, fallback: &str| {
        let text = fill(line, vars);
        if text.is_empty() { fallback.to_string() } else { text }
    };
    FilledLines {
        details: pick(&template.details, &fallback.details),
        state: pick(&template.state, &fallback.state),
        large_text: pick(&template.large_text, &fallback.large_text),
    }
}

/// Values for the settings preview when nothing is being read or watched.
pub fn sample_vars(lang: &str) -> Vars {
    let title = "千恋＊万花";
    let section = match lang {
        "es" => "Ruta de Yoshino",
        _ => "Yoshino Route",
    };
    let chars = crate::i18n::discord_chars(lang, 12_400);
    vec![
        ("activity", crate::i18n::discord_reading(lang, title)),
        ("title", title.into()),
        ("section", section.into()),
        ("progress", format!("{section} \u{b7} {chars}")),
        ("chars", chars),
        ("lines", "300".into()),
        ("episode", String::new()),
        ("pages", String::new()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars() -> Vars {
        vec![
            ("activity", "Reading Senren＊Banka".into()),
            ("title", "Senren＊Banka".into()),
            ("section", "Murasame Route".into()),
            ("chars", "12.4k characters".into()),
            ("episode", String::new()),
        ]
    }

    #[test]
    fn empty_variables_leave_no_dangling_separators() {
        let vars = vars();
        assert_eq!(fill("{chars} · {episode}", &vars), "12.4k characters");
        assert_eq!(fill("{episode} · {chars}", &vars), "12.4k characters");
        assert_eq!(fill("{title}・{section}", &vars), "Senren＊Banka・Murasame Route");
        assert_eq!(fill("{episode}", &vars), "");
        assert_eq!(fill("{title} - {episode}", &vars), "Senren＊Banka");
        assert_eq!(fill("{unknown} here", &vars), "{unknown} here");
        assert_eq!(fill("On {section} | {chars}", &vars), "On Murasame Route | 12.4k characters");
    }

    #[test]
    fn an_empty_line_keeps_the_default() {
        let template = PresenceTemplate {
            enabled: true,
            details: "{section}".into(),
            state: "{episode}".into(),
            large_text: "{title} ({chars})".into(),
        };
        let fallback = FilledLines { details: "d".into(), state: "default state".into(), large_text: "t".into() };
        let lines = fill_lines(&template, &vars(), &fallback);
        assert_eq!(lines.details, "Murasame Route");
        assert_eq!(lines.state, "default state");
        assert_eq!(lines.large_text, "Senren＊Banka (12.4k characters)");
    }

    #[test]
    fn long_lines_are_cut_for_discord() {
        let vars: Vars = vec![("title", "あ".repeat(300))];
        assert_eq!(fill("{title}", &vars).chars().count(), MAX_LINE);
    }

    #[test]
    fn the_samples_cover_every_variable() {
        let names: Vec<&str> = sample_vars("en").iter().map(|(name, _)| *name).collect();
        assert_eq!(names, VARIABLES);
    }
}
