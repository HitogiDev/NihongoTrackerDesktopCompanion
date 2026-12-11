//! A line sent together with its translations, kept to the Japanese.
//!
//! Adaptado de kimochi (hamstu/kimochi, GPL-3.0): `src-tauri/src/text_hook/translations.rs`,
//! kept to Japanese (the companion reads nothing else).
//!
//! Multilingual releases keep every language of a line side by side in their script, and an
//! engine hook can catch them all at once. Yuzusoft's KiriKiri games (Senren＊Banka, Riddle Joker,
//! Café Stella) send the line drawn four times, then each translation, then the scene's name:
//! `「あっ、はい。なんですか？」`×4 `「啊，不好意思。怎么了？」`×2 `「啊，不好意思。怎麼了？」`×2
//! `■自動車（車内／走行）`. A release can also put an English translation beside the Japanese.
//!
//! Ordinary lines are left alone: a Japanese line that quotes some English, or a sentence of kanji
//! alone. Only a line made of whole sentences in two languages, the foreign part about as long as a
//! translation, is cut; or a line drawn over in parts (the original drawn over, then each
//! translation), where everything after the original that is not Japanese goes.

use std::borrow::Cow;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Japanese,
    Foreign,
    /// Punctuation alone (`「……」`), or kanji with no kana and nothing only Chinese writes.
    Unsure,
}

/// One sentence of the line, drawn `count` times in a row.
#[derive(Debug)]
struct Run<'a> {
    text: &'a str,
    count: usize,
    kind: Kind,
}

/// Labels drawn once that may come before a line drawn over in parts.
const MAX_LABELS: usize = 3;

/// The line kept to its Japanese, or the line as it is when it was not sent with translations.
pub fn japanese_only(text: &str) -> Cow<'_, str> {
    let pieces = sentences(text);
    // The engine's labels (the scene's name, `■自動車（車内／走行）`) are no part of the line,
    // wherever they come; sent alone, there is no line.
    if pieces.iter().any(|p| is_label(p)) {
        let rest: String = pieces.iter().filter(|p| !is_label(p)).copied().collect();
        if rest.trim().is_empty() {
            return Cow::Borrowed("");
        }
        return Cow::Owned(japanese_only(&rest).into_owned());
    }
    if pieces.len() < 2 {
        return Cow::Borrowed(text);
    }
    let mut runs: Vec<Run> = Vec::new();
    for piece in pieces {
        match runs.last_mut() {
            Some(run) if run.text.trim() == piece.trim() => run.count += 1,
            _ => runs.push(Run { text: piece, count: 1, kind: kind(piece) }),
        }
    }
    if runs.len() < 2 {
        return Cow::Borrowed(text);
    }
    let original = runs.iter().position(|r| r.count >= 2).filter(|&first| {
        first <= MAX_LABELS
            && runs[first + 1..].iter().any(|r| r.count >= 2 && r.text.trim() != runs[first].text.trim())
    });
    let keep = match original {
        Some(original) => drawn_over_keep(&runs, original),
        None => translated_keep(&runs),
    };
    let Some(keep) = keep else { return Cow::Borrowed(text) };
    let mut out = String::with_capacity(text.len());
    for (run, keep) in runs.iter().zip(keep) {
        if keep {
            for _ in 0..run.count {
                out.push_str(run.text);
            }
        }
    }
    let out = out.trim();
    if out.is_empty() || out.len() == text.trim().len() {
        return Cow::Borrowed(text);
    }
    Cow::Owned(out.to_string())
}

/// An engine's label: `■`, a name, and what it says in brackets (`■自動車（車内／減速→停止）`).
fn is_label(piece: &str) -> bool {
    let piece = piece.trim();
    let (Some(name), Some(open)) = (piece.strip_prefix('■'), piece.find(['（', '('])) else { return false };
    let name = &name[..open - '■'.len_utf8()];
    name.chars().count() >= 2
        && !name.contains('■')
        && piece.ends_with(['）', ')'])
        && !piece[open..].contains(['。', '「', '」'])
}

/// Of a line drawn over in parts, the original (the first run drawn over), wherever it is drawn:
/// the rest is translations, the line again with its ruby as text, and labels. None when the
/// original is not Japanese.
fn drawn_over_keep(runs: &[Run], original: usize) -> Option<Vec<bool>> {
    if runs[original].kind == Kind::Foreign {
        return None;
    }
    let line = runs[original].text.trim();
    Some(runs.iter().map(|run| run.text.trim() == line).collect())
}

/// Of a line that may hold its translation once: whole sentences in Japanese and whole sentences
/// in another language, the foreign ones at least a quarter as long. A sentence that can't tell
/// goes with the one before it, or, first in the line, with the one after.
fn translated_keep(runs: &[Run]) -> Option<Vec<bool>> {
    let mut kinds: Vec<Kind> = runs.iter().map(|r| r.kind).collect();
    let mut last = None;
    for kind in kinds.iter_mut() {
        if *kind == Kind::Unsure {
            if let Some(before) = last {
                *kind = before;
            }
        } else {
            last = Some(*kind);
        }
    }
    let first = kinds.iter().copied().find(|k| *k != Kind::Unsure)?;
    for kind in kinds.iter_mut().take_while(|k| **k == Kind::Unsure) {
        *kind = first;
    }
    let weight_of =
        |want: Kind| -> f64 { runs.iter().zip(&kinds).filter(|(_, k)| **k == want).map(|(r, _)| weight(r.text)).sum() };
    let (own, foreign) = (weight_of(Kind::Japanese), weight_of(Kind::Foreign));
    if own < 2.0 || foreign < 4.0 || foreign < own / 4.0 {
        return None;
    }
    Some(kinds.iter().map(|k| *k == Kind::Japanese).collect())
}

/// How much a sentence says, in Japanese characters: a kana, kanji or Hangul block is one, a
/// letter of an alphabet half.
fn weight(text: &str) -> f64 {
    text.chars().filter(|c| c.is_alphabetic()).map(|c| if is_cjk(c) { 1.0 } else { 0.5 }).sum()
}

fn is_cjk(c: char) -> bool {
    is_kana(c) || is_han(c) || matches!(c as u32, 0xAC00..=0xD7AF | 0x1100..=0x11FF | 0x3130..=0x318F)
}

fn is_kana(c: char) -> bool {
    matches!(c as u32, 0x3041..=0x309F | 0x30A1..=0x30FA | 0x30FD..=0x30FF | 0xFF66..=0xFF9D)
}

fn is_han(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x3134F)
}

/// Written in Chinese and never in Japanese: the full-width comma, particles and interjections,
/// and simplified or traditional forms where Japanese has its own.
fn chinese_only(c: char) -> bool {
    "，您们們吗嗎呢啊哦呃喔哇呀嗯嘛啦咦唉哎诶欸吧呗咱这么麼说說话让讓应應连过时经經发现样对为个沒谢请问还该给边开关见觉"
        .contains(c)
}

/// A kanji Shift_JIS has no code for: most simplified forms.
fn outside_jis(c: char) -> bool {
    let mut utf8 = [0u8; 4];
    encoding_rs::SHIFT_JIS.encode(c.encode_utf8(&mut utf8)).2
}

fn chinese_signs(text: &str) -> bool {
    text.chars().any(chinese_only) || text.chars().filter(|c| is_han(*c) && outside_jis(*c)).take(2).count() == 2
}

fn kind(text: &str) -> Kind {
    let letters: Vec<char> = text.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.is_empty() {
        return Kind::Unsure;
    }
    if letters.iter().any(|c| is_kana(*c)) {
        return Kind::Japanese;
    }
    if letters.iter().all(|c| is_han(*c)) {
        return if chinese_signs(text) { Kind::Foreign } else { Kind::Unsure };
    }
    let own = letters.iter().filter(|c| is_han(**c)).count();
    if own * 2 >= letters.len() {
        Kind::Japanese
    } else if (letters.len() - own) * 10 >= letters.len() * 9 {
        Kind::Foreign
    } else {
        Kind::Unsure
    }
}

/// The line in sentences, as it was (joined, they are the line): a sentence ends at a full stop
/// (`。！？`, and `. ! ?` before a space or another script) outside brackets, and at a closing
/// bracket or quote that the next sentence opens straight after. `■` starts one.
fn sentences(text: &str) -> Vec<&str> {
    const OPEN: &str = "「『（(【〈《“［[";
    const CLOSE: &str = "」』）)】〉》”］]";
    const STOPS: &str = "。！？!?．";
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut pieces = Vec::new();
    let mut start = 0;
    let mut depth = 0usize;
    let mut quoted = false;
    for (i, &(at, c)) in chars.iter().enumerate() {
        let next = chars.get(i + 1).map(|&(_, c)| c);
        let end = at + c.len_utf8();
        if c == '■' && depth == 0 && !quoted && at > start && !text[start..at].ends_with('■') {
            pieces.push(&text[start..at]);
            start = at;
        }
        if c == '"' {
            quoted = !quoted;
        } else if OPEN.contains(c) {
            depth += 1;
        } else if CLOSE.contains(c) {
            depth = depth.saturating_sub(1);
        }
        if depth > 0 || quoted {
            continue;
        }
        let opens = |n: Option<char>| n.is_none_or(|n| OPEN.contains(n) || n == '"' || n.is_whitespace() || n == '■');
        let boundary = if CLOSE.contains(c) || c == '"' {
            opens(next) || text[start..].starts_with('■')
        } else if c == '.' {
            next.is_none_or(|n| n.is_whitespace() || n == '"' || !n.is_ascii())
        } else if STOPS.contains(c) {
            next.is_none_or(|n| !STOPS.contains(n) && !CLOSE.contains(n) && n != '.')
        } else {
            false
        };
        if boundary && next.is_some() {
            pieces.push(&text[start..end]);
            start = end;
        }
    }
    if start < text.len() {
        pieces.push(&text[start..]);
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hook_text::collapse_repeated_sentences;

    fn keep(text: &str) -> String {
        collapse_repeated_sentences(&japanese_only(text))
    }

    /// What Senren＊Banka's EmbedKrkrZ hook sends.
    const SENREN: &[(&str, &str)] = &[
        (
            "『お客さん』『お客さん』『お客さん』『お客さん』『先生』『先生』『先生』『先生』■自動車（車内／走行）",
            "『お客さん』",
        ),
        ("「………」「………」「………」「………」「……」「……」「……」「……」■自動車（車内／走行）", "「………」"),
        (
            "「お客さんってば」「お客さんってば」「お客さんってば」「お客さんってば」「先生您醒醒」「先生您醒醒」「先生您醒醒」「先生您醒醒」■自動車（車内／走行）",
            "「お客さんってば」",
        ),
        (
            "「あっ、はい。なんですか？」「あっ、はい。なんですか？」「あっ、はい。なんですか？」「あっ、はい。なんですか？」「啊，不好意思。怎么了？」「啊，不好意思。怎么了？」「啊，不好意思。怎麼了？」「啊，不好意思。怎麼了？」■自動車（車内／走行）",
            "「あっ、はい。なんですか？」",
        ),
        (
            "飛び起きた俺は、前に座っている運転手に返事をする。飛び起きた俺は、前に座っている運転手に返事をする。飛び起きた俺は、前に座っている運転手に返事をする。飛び起きた俺は、前に座っている運転手に返事をする。我猛地坐了起来，连忙应了一声。我猛地坐了起来，连忙应了一声。我猛地坐了起來，連忙應了一聲。我猛地坐了起來，連忙應了一聲。■自動車（車内／走行）",
            "飛び起きた俺は、前に座っている運転手に返事をする。",
        ),
        (
            "車／ドア開ける（車内）■自動車（車内／減速→停止）無視して、そのまま外に出た。無視して、そのまま外に出た。無視して、そのまま外に出た。無視して、そのまま外に出た。我懒得搭理他，直接下了车。我懒得搭理他，直接下了车。我懶得搭理他，直接下了車。我懶得搭理他，直接下了車。■自動車（車内／走行）",
            "無視して、そのまま外に出た。",
        ),
    ];

    #[test]
    fn a_line_drawn_with_its_translations_keeps_the_japanese() {
        for (sent, line) in SENREN {
            assert_eq!(keep(sent), *line, "{sent}");
        }
    }

    #[test]
    fn a_line_beside_its_english_translation_keeps_the_japanese() {
        assert_eq!(keep("「あっ、はい。なんですか？」\"Oh, uhh, yes? What is it?\""), "「あっ、はい。なんですか？」");
        assert_eq!(
            keep("飛び起きた俺は、前に座っている運転手に返事をする。I jumped up and answered the driver."),
            "飛び起きた俺は、前に座っている運転手に返事をする。"
        );
    }

    #[test]
    fn a_scene_label_alone_is_no_line() {
        assert_eq!(japanese_only("■自動車（車内／走行）"), "");
        assert_eq!(japanese_only("■"), "■");
        assert_eq!(
            japanese_only("■自動車（車内／走行）子供の頃は女を感じるようなことはなかった。"),
            "子供の頃は女を感じるようなことはなかった。"
        );
        assert_eq!(japanese_only("■■■（笑）だ。"), "■■■（笑）だ。");
    }

    #[test]
    fn ordinary_lines_are_left_alone() {
        for line in [
            "「Good morning!」と、彼女は英語で挨拶した。",
            "英語で言うと、Nice to meet you. はじめまして。",
            "「行くぞ」「了解」",
            "ここが俺の家だ。東京都千代田区。",
            "「本当？」「本当だよ」",
            "彼は言った。OK. それで終わりだ。",
            "「お前は■■■だ」",
            "結論。それは不可能だ。",
            "「わ、わかったよ」「わ、わかったよ」「わ、わかったよ」",
        ] {
            assert_eq!(japanese_only(line), line, "{line}");
        }
    }

    #[test]
    fn sentences_split_where_the_next_one_starts() {
        assert_eq!(sentences("「あ。い」「う」"), vec!["「あ。い」", "「う」"]);
        assert_eq!(sentences("「あ」と言った。次だ。"), vec!["「あ」と言った。", "次だ。"]);
        assert_eq!(sentences("円周率は3.14だ。"), vec!["円周率は3.14だ。"]);
        assert_eq!(sentences("音（車内）■駅（夜）行こう。"), vec!["音（車内）", "■駅（夜）", "行こう。"]);
    }
}
