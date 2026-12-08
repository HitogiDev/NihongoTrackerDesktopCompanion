//! Route, chapter and ending hints from the window title of a visual novel.
//!
//! Adapted from `title_parser.rs` of shiori (https://github.com/lennmoe/shiori),
//! Copyright (c) 2026 len, MIT License. See `THIRD_PARTY_LICENSES.md`.
//!
//! Many engines put the current section in the window title ("Senren * Banka -
//! Chapter 4: Yoshino Route"). The game name is removed first, then the first
//! rule that matches the rest gives the section. The result is a hint: the log
//! never depends on it (see `vn_routes.rs`).

use std::sync::LazyLock;

use fancy_regex::{Captures, Regex};
use serde::Serialize;

struct Rule {
    regex: Regex,
    template: &'static str,
    kind: &'static str,
}

/// A section read from a title.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct TitleInfo {
    /// `prologue`, `chapter`, `route`, `ending` or `free`. Empty for none.
    pub kind: String,
    /// What to show ("Yoshino Route", "Chapter 3 — The Fall").
    pub label: String,
    /// For a route, its name without the word "route" ("Yoshino").
    pub route_name: String,
}

/// What a route section points to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouteHint {
    /// The shared prologue (`common` type in NihongoTracker).
    Common,
    /// The true or grand route (`true` type).
    True,
    /// A route by name, usually a heroine.
    Named(String),
}

impl TitleInfo {
    pub fn route_hint(&self) -> Option<RouteHint> {
        if self.kind != "route" {
            return None;
        }
        match self.label.as_str() {
            "Common Route" => Some(RouteHint::Common),
            "True Route" => Some(RouteHint::True),
            _ if !self.route_name.trim().is_empty() => Some(RouteHint::Named(self.route_name.trim().to_string())),
            _ => None,
        }
    }
}

const ROMAN: &str = "IVXLCDM";

impl Rule {
    fn new(pattern: &str, template: &'static str, kind: &'static str) -> Rule {
        Rule { regex: Regex::new(&format!("(?i){pattern}")).expect("title rule"), template, kind }
    }

    fn matches(&self, text: &str) -> Option<TitleInfo> {
        let caps = self.regex.captures(text).ok()??;
        let group = |names: &[&str]| -> String {
            names
                .iter()
                .find_map(|n| caps.name(n).map(|m| m.as_str()).filter(|s| !s.is_empty()))
                .unwrap_or("")
                .to_string()
        };
        let n = normalize_ordinal(&group(&["n", "n2"]));
        let name = group(&["label", "label2"]).trim_matches(|c| " -:,".contains(c)).to_string();
        let label = titlecase(&name);
        let text_out = fill_template(self.template, &caps, &n, &label);
        Some(TitleInfo {
            kind: self.kind.to_string(),
            label: squash(&text_out),
            route_name: if self.kind == "route" { squash(&name) } else { String::new() },
        })
    }
}

static FIELD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{(\w+)\}").expect("field"));

fn fill_template(template: &str, caps: &Captures<'_, str>, n: &str, label: &str) -> String {
    FIELD
        .replace_all(template, |c: &Captures<'_, str>| match c.get(1).map_or("", |m| m.as_str()) {
            "n" => n.to_string(),
            "label" => label.to_string(),
            other => caps.name(other).map(|m| m.as_str().to_string()).unwrap_or_default(),
        })
        .into_owned()
}

static RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    let ch = r"(?:chapter|chapitre|chap\.?|ch\.?|episode|épisode|ep\.?|act|acte|scene|sc[eè]ne|part|partie|volume|vol\.?)";
    let num = format!(r"(?P<n>[0-9]{{1,3}}|[{ROMAN}]{{1,7}})");
    vec![
        Rule::new(r"\b(prologue|prolog)\b|プロローグ|序章|序幕", "Prologue", "prologue"),
        Rule::new(r"\b(epilogue|epilog)\b|エピローグ|終章", "Epilogue", "ending"),
        Rule::new(r"\b(opening|intro(?:duction)?)\b|オープニング", "Opening", "prologue"),
        Rule::new(r"\b(common route|common)\b|共通(?:ルート)?|共通線", "Common Route", "route"),
        Rule::new(r"\b(true route|true end(?:ing)?)\b|グランドルート|真ルート", "True Route", "route"),
        Rule::new(
            r"(?P<label>[\w'’\. ]+?)\s*(?:\broute\b|ルート|編\b)|\b(?:route|arc|path)\s*[:\-]?\s*(?P<label2>[\w'’\. ]+)",
            "{label} Route",
            "route",
        ),
        Rule::new(&format!(r"(?P<label>[^,]+?)\s*,\s*{ch}\s*{num}\b"), "{label} — Chapter {n}", "chapter"),
        Rule::new(&format!(r"\b{ch}\s*{num}\s*[:：,\-–—]\s*(?P<label>[^\W_].*)$"), "Chapter {n} — {label}", "chapter"),
        Rule::new(r"\b(?:day|jour)\s*(?P<n>[0-9]{1,3})\s*[:：,\-–—]\s*(?P<label>[^\W_].*)$", "Day {n} — {label}", "chapter"),
        Rule::new(&format!(r"\b{ch}\s*{num}\b|第\s*(?P<n2>[0-9一二三四五六七八九十百]+)\s*[章話幕節]"), "Chapter {n}", "chapter"),
        Rule::new(r"\b(?P<label>good|bad|normal|happy|true|grand|harem)\s+end(?:ing)?\b", "{label} Ending", "ending"),
        Rule::new(r"\b(ending|end)\b|エンディング|エンド", "Ending", "ending"),
        Rule::new(r"\b(?:day|jour|days?)\s*(?P<n>[0-9]{1,3})\b|(?P<n2>[0-9]{1,3})\s*日目", "Day {n}", "chapter"),
        Rule::new(r"[～~]\s*(?P<label>.+?)\s*[～~]", "{label}", "free"),
    ]
});

fn regex_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if r"\.+*?()|[]{}^$#&-~".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A pattern for a game name that ignores punctuation and the `o`/`wo`
/// romanization difference.
fn flex_pattern(name: &str) -> String {
    let collapsed: String =
        name.chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect::<String>().to_lowercase();
    collapsed
        .split_whitespace()
        .map(|tok| if tok == "o" || tok == "wo" { "w?o".to_string() } else { regex_escape(tok) })
        .collect::<Vec<_>>()
        .join(r"[\s\W_]+")
}

const STRIP_CHARS: &str = " -–—|:：·•\u{3000}";

fn strip_game_name(title: &str, names: &[&str]) -> (String, bool) {
    let mut remainder = title.trim().to_string();
    let mut variants: Vec<String> = Vec::new();
    for name in names.iter().filter(|n| !n.is_empty()) {
        variants.push(name.to_string());
        for sep in [":", " - ", "~", "～"] {
            if name.contains(sep) {
                variants.push(name.split(sep).next().unwrap_or("").to_string());
            }
        }
    }
    variants.sort_by_key(|v| std::cmp::Reverse(v.chars().count()));

    let mut seen: Vec<String> = Vec::new();
    for variant in variants {
        let pat = flex_pattern(&variant);
        if pat.is_empty() || seen.contains(&pat) {
            continue;
        }
        seen.push(pat.clone());
        let Ok(re) = Regex::new(&format!("(?i){pat}")) else { continue };
        if let Ok(Some(m)) = re.find(&remainder) {
            remainder = format!("{} {}", &remainder[..m.start()], &remainder[m.end()..]);
            let remainder = squash(&remainder).trim_matches(|c| STRIP_CHARS.contains(c)).to_string();
            return (remainder, true);
        }
    }
    (squash(&remainder).trim_matches(|c| STRIP_CHARS.contains(c)).to_string(), false)
}

static VERSION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(?:ver\.?\s?|v)?\d+[.;]\d+(?:[.;]\d+)*[a-z]?\b").expect("version"));
static EMPTY_BRACKETS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\[(（【]\s*[\])）】]").expect("brackets"));
static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s{2,}").expect("spaces"));

fn squash(text: &str) -> String {
    SPACES.replace_all(text, " ").trim_matches(|c| " -–—".contains(c)).to_string()
}

/// A section that lost its brackets in a Shift-JIS title shows `?` around it.
fn drop_lost_brackets(text: &str) -> String {
    let text = text.trim();
    match text.strip_prefix('?') {
        Some(inner) if inner.starts_with(char::is_alphanumeric) => inner.strip_suffix('?').unwrap_or(inner).trim().to_string(),
        _ => text.to_string(),
    }
}

fn loose(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase()
}

/// The section in `title`, with `names` as the names of the game (its title in
/// NihongoTracker and any other known title). Empty when there is none.
pub fn parse(title: &str, names: &[&str]) -> TitleInfo {
    let (remainder, found) = strip_game_name(title, names);
    let remainder = VERSION.replace_all(&remainder, " ");
    let remainder = EMPTY_BRACKETS.replace_all(&remainder, "");
    let remainder = squash(&remainder).trim_matches(|c| STRIP_CHARS.contains(c)).to_string();
    let remainder = drop_lost_brackets(&remainder);
    if loose(&remainder).is_empty() {
        return TitleInfo::default();
    }
    for rule in RULES.iter() {
        if let Some(info) = rule.matches(&remainder) {
            if !info.label.is_empty() {
                return info;
            }
        }
    }
    let game = names.first().copied().unwrap_or("");
    if found && loose(&remainder) != loose(game) {
        return TitleInfo { kind: "free".into(), label: squash(&titlecase(&remainder)), route_name: String::new() };
    }
    TitleInfo::default()
}

/// Capitalizes words of a text that is all upper or all lower case.
fn titlecase(text: &str) -> String {
    let has_upper = text.chars().any(char::is_uppercase);
    let has_lower = text.chars().any(char::is_lowercase);
    if has_upper == has_lower {
        return text.to_string();
    }
    text.split(' ')
        .map(|w| {
            let mut cs = w.chars();
            match cs.next() {
                Some(f) => f.to_uppercase().collect::<String>() + cs.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn normalize_ordinal(token: &str) -> String {
    let token = token.trim();
    if token.is_empty() || token.chars().all(|c| c.is_ascii_digit()) {
        return token.to_string();
    }
    if token.to_uppercase().chars().all(|c| ROMAN.contains(c)) {
        return roman_to_int(&token.to_uppercase()).to_string();
    }
    if token.chars().any(|c| kanji_digit(c).is_some() || c == '十' || c == '百') {
        return kanji_to_int(token).to_string();
    }
    token.to_string()
}

fn roman_to_int(s: &str) -> i32 {
    let val = |c| match c {
        'I' => 1,
        'V' => 5,
        'X' => 10,
        'L' => 50,
        'C' => 100,
        'D' => 500,
        'M' => 1000,
        _ => 0,
    };
    let (mut total, mut prev) = (0, 0);
    for c in s.chars().rev() {
        let v = val(c);
        total += if v < prev { -v } else { v };
        prev = prev.max(v);
    }
    total
}

fn kanji_digit(c: char) -> Option<u32> {
    "一二三四五六七八九".chars().position(|k| k == c).map(|i| i as u32 + 1)
}

fn kanji_to_int(s: &str) -> u32 {
    let (mut section, mut number) = (0, 0);
    for c in s.chars() {
        if let Some(d) = kanji_digit(c) {
            number = d;
        } else if c == '十' {
            section += number.max(1) * 10;
            number = 0;
        } else if c == '百' {
            section += number.max(1) * 100;
            number = 0;
        } else if let Some(d) = c.to_digit(10) {
            number = number * 10 + d;
        } else {
            number = 0;
        }
    }
    section + number
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections_are_read_from_titles() {
        let cases = [
            ("Senren * Banka - Chapter 4: Yoshino Route", "Senren * Banka", "Yoshino Route"),
            ("Hapymaher Prologue", "Hapymaher", "Prologue"),
            ("Some VN - Chapitre IV", "Some VN", "Chapter 4"),
            ("ゲーム 第三章", "ゲーム", "Chapter 3"),
            ("Game - Yoshino Route", "Game", "Yoshino Route"),
            ("Game - good ending", "Game", "Good Ending"),
            ("Game", "Game", ""),
            ("Sayonara wo Oshiete ~Day 3~", "Sayonara o Oshiete", "Day 3"),
            ("Subarashiki Hibi ~Furenzoku Sonzai~ - Chapter 2, Jabberwocky", "Subarashiki Hibi", "Chapter 2 — Jabberwocky"),
            ("Little Busters! - Common Route", "Little Busters!", "Common Route"),
            ("Riddle Joker ver1.02 - 共通ルート", "Riddle Joker", "Common Route"),
            ("Game - Episode 12 - The Fall", "Game", "Chapter 12 — The Fall"),
            ("Game - Act III", "Game", "Chapter 3"),
            ("Game 3日目", "Game", "Day 3"),
            ("Making*Lovers  Epilogue", "Making*Lovers", "Epilogue"),
            ("Some English Title - Our Secret Base", "Japanese Title", ""),
            ("Unknown Title - Chapter 2", "Japanese Title", "Chapter 2"),
            ("Hamidashi Creative - Ver1.00 ?New Gacha Starts Today?", "Hamidashi Creative", "New Gacha Starts Today"),
            ("Game - Is This Love?", "Game", "Is This Love?"),
        ];
        for (title, game, want) in cases {
            assert_eq!(parse(title, &[game]).label, want, "title: {title}");
        }
    }

    #[test]
    fn other_titles_of_the_game_are_removed_too() {
        let title = "HimaNatsu: Of Churches, Sunflowers, and Long Summers - Our Secret Base";
        let info = parse(title, &["Himawari no Kyoukai to Nagai Natsuyasumi", "HimaNatsu: Of Churches, Sunflowers, and Long Summers"]);
        assert_eq!(info.label, "Our Secret Base");
    }

    #[test]
    fn leftover_punctuation_is_not_a_section() {
        for title in ["Re:LieF ～親愛なるあなたへ～", "Re: LieF ~Shin'ainaru Anata e~", "Re:LieF ～"] {
            let info = parse(title, &["Re: LieF ~Shin'ainaru Anata e~", "Re:LieF ～親愛なるあなたへ～"]);
            assert_eq!(info.label, "", "{title}");
        }
    }

    #[test]
    fn route_sections_give_a_route_hint() {
        assert_eq!(parse("Senren * Banka - Chapter 4: Yoshino Route", &["Senren * Banka"]).route_hint(), Some(RouteHint::Named("Yoshino".into())));
        assert_eq!(parse("Little Busters! - Common Route", &["Little Busters!"]).route_hint(), Some(RouteHint::Common));
        assert_eq!(parse("サクラノ詩 - 共通ルート", &["サクラノ詩"]).route_hint(), Some(RouteHint::Common));
        assert_eq!(parse("Game - True Route", &["Game"]).route_hint(), Some(RouteHint::True));
        assert_eq!(parse("ゲーム 芳乃ルート", &["ゲーム"]).route_hint(), Some(RouteHint::Named("芳乃".into())));
        assert_eq!(parse("Game - Chapter 4", &["Game"]).route_hint(), None);
        assert_eq!(parse("Game", &["Game"]).route_hint(), None);
    }
}
