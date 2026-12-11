//! Which hook thread is the dialogue, judged by what the game shows: the
//! thread whose latest text is on screen (read with the OCR) wins. The idea is
//! kimochi's (hamstu/kimochi, GPL-3.0: `text_hook/pick.rs`); the scoring here
//! is our own, over the same LCS the aligned overlay uses.

// Only the native hook (Windows, and Wine on Linux) calls it.
#![cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]

use crate::overlay_align::{keyed, lcs};

/// What a thread said lately, as the picker sees it.
#[derive(Debug, Clone)]
pub struct Thread {
    pub key: String,
    pub hook_code: String,
    pub text: String,
    /// More lines in the last seconds than a reader could read: a thread that
    /// redraws every frame, or a whole backlog.
    pub bursty: bool,
}

/// Matched characters a thread needs on screen to be chosen at all.
const MIN_MATCHED: usize = 4;
/// Share of the thread's text that must be on screen.
const MIN_COVERAGE: f64 = 0.6;

/// A hook into a system text API (GDI, DirectWrite…) catches menus, names and
/// everything else the game draws; the engine's own hook is the dialogue.
pub fn is_generic_api_hook(hook_code: &str) -> bool {
    let code = hook_code.to_ascii_lowercase();
    ["gdi32", "gdiplus", "user32", "kernel32", "d3dx", "dwrite", "usp10"].iter().any(|module| code.contains(module))
        || ["textout", "drawtext", "getglyphoutline", "exttextout", "gettextextent", "charnext", "multibytetowidechar"]
            .iter()
            .any(|api| code.contains(api))
}

fn japanese(text: &str) -> usize {
    text.chars()
        .filter(|&c| matches!(c as u32, 0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF))
        .count()
}

/// How well `text` is on `screen`: characters found, weighted by the share of
/// the text they are. `None` when it isn't there.
pub fn score(text: &str, screen: &[char]) -> Option<f64> {
    let chars: Vec<char> = text.chars().collect();
    let keys: Vec<char> = keyed(&chars).into_iter().map(|(key, _)| key).collect();
    if keys.len() < MIN_MATCHED {
        return None;
    }
    let matched = lcs(&keys, screen).len();
    let coverage = matched as f64 / keys.len() as f64;
    (matched >= MIN_MATCHED && coverage >= MIN_COVERAGE).then_some(matched as f64 * coverage)
}

/// The dialogue thread among `threads`, given the text lines read on screen.
/// Ties go to the engine's own hook, then to the more Japanese text.
pub fn choose<'a>(threads: &'a [Thread], screen_lines: &[String]) -> Option<&'a Thread> {
    let screen: Vec<char> = {
        let chars: Vec<char> = screen_lines.iter().flat_map(|line| line.chars()).collect();
        keyed(&chars).into_iter().map(|(key, _)| key).collect()
    };
    if screen.is_empty() {
        return None;
    }
    let mut best: Option<(&Thread, f64)> = None;
    for thread in threads {
        let Some(mut value) = score(&thread.text, &screen) else { continue };
        if is_generic_api_hook(&thread.hook_code) {
            value *= 0.9;
        }
        if thread.bursty {
            value *= 0.5;
        }
        let better = match best {
            None => true,
            Some((current, current_value)) => {
                value > current_value + 1e-9
                    || ((value - current_value).abs() <= 1e-9 && japanese(&thread.text) > japanese(&current.text))
            }
        };
        if better {
            best = Some((thread, value));
        }
    }
    best.map(|(thread, _)| thread)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thread(key: &str, hook_code: &str, text: &str) -> Thread {
        Thread { key: key.into(), hook_code: hook_code.into(), text: text.into(), bursty: false }
    }

    fn screen(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|line| line.to_string()).collect()
    }

    #[test]
    fn the_thread_on_screen_wins_over_the_name_plate() {
        let threads = [
            thread("name", "HS@1:game.exe", "芳乃"),
            thread("dialogue", "HS@2:game.exe", "今日はいい天気ですね、散歩に行きましょう。"),
            thread("menu", "HS@3:game.exe", "セーブしますか？"),
        ];
        let read = screen(&["芳乃", "「今日はいい天気ですね、散歩に", "行きましょう」"]);
        assert_eq!(choose(&threads, &read).unwrap().key, "dialogue");
    }

    #[test]
    fn ocr_misreads_still_match() {
        let threads = [thread("dialogue", "HS@2:game.exe", "そんなことより、早く行こうよ。")];
        let read = screen(&["そんなこと上り、早く行こうよ"]);
        assert_eq!(choose(&threads, &read).unwrap().key, "dialogue");
    }

    #[test]
    fn nothing_on_screen_picks_nothing() {
        let threads = [thread("dialogue", "HS@2:game.exe", "今日はいい天気ですね。")];
        assert!(choose(&threads, &screen(&["NEW GAME", "LOAD"])).is_none());
        assert!(choose(&threads, &[]).is_none());
    }

    #[test]
    fn the_engine_hook_beats_a_gdi_copy_of_the_same_text() {
        let text = "今日はいい天気ですね。";
        let threads = [
            thread("gdi", "HS8@0:gdi32.dll:GetGlyphOutlineW", text),
            thread("engine", "HS-4@1A2B:game.exe", text),
        ];
        assert_eq!(choose(&threads, &screen(&[text])).unwrap().key, "engine");
    }

    #[test]
    fn a_thread_that_redraws_every_frame_loses_to_a_calm_one() {
        let text = "今日はいい天気ですね。";
        let mut busy = thread("busy", "HS@1:game.exe", text);
        busy.bursty = true;
        let threads = [busy, thread("calm", "HS@2:game.exe", text)];
        assert_eq!(choose(&threads, &screen(&[text])).unwrap().key, "calm");
    }

    #[test]
    fn a_short_thread_is_not_enough_evidence() {
        let threads = [thread("name", "HS@1:game.exe", "芳乃")];
        assert!(choose(&threads, &screen(&["芳乃"])).is_none());
    }

    #[test]
    fn generic_hooks_are_recognised() {
        assert!(is_generic_api_hook("HS8@0:gdi32.dll:GetGlyphOutlineW"));
        assert!(is_generic_api_hook("HW-8@0:user32.dll:DrawTextExW"));
        assert!(!is_generic_api_hook("HS-4@1A2B:siglusengine.exe"));
    }
}
