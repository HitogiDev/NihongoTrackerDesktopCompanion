//! What a hooked line carries besides the text the game shows, and how to take it out.
//!
//! Adaptado de kimochi (hamstu/kimochi, GPL-3.0): `src-tauri/src/text_hook/clean.rs`
//! (`strip_markup`, `strip_controls`) and `src-tauri/src/text_hook/pick.rs`
//! (`collapse_repeated_sentences`, the typewriter reader), kept to Japanese.
//!
//! - [`strip_controls`]: control characters no game draws, and the translation AGES (Muv-Luv)
//!   hides between two U+0001.
//! - [`strip_markup`]: tags (`<b>`, `<color=…>`), ruby in all its spellings (`{漢字/かんじ}`,
//!   `｜漢字《かんじ》`, `<rしんぼう>辛抱</r>`…), Ren'Py's `{w}`, Tyrano's `[r]`, RPG Maker's
//!   message codes. The text they mark up stays.
//! - [`collapse_repeated_sentences`]: a sentence the engine draws several times in a row, once.
//! - [`typewriter_lines`] / [`typewriter_lines_after`]: a game that types its text out sends
//!   every frame (`「`, `「旅`, `「旅人`…); these give back the sentences.
//!
//! All pure; `texthooker::ingest` decides when each one runs.

use std::sync::OnceLock;

use regex::Regex;

/// What a markup rule puts in place of its match.
#[derive(Clone, Copy)]
enum To {
    /// The replacement, with `$1` for the text the markup marks up.
    Text(&'static str),
    /// `漢字《…》` without a `｜`: the kanji when the brackets hold a reading ([`is_reading`]),
    /// else the match as it is.
    KanjiReading,
}

/// A ruby tag that holds both the word and its reading, in either order (`<r 漢字|かんじ>`,
/// `<r:かんじ:漢字>`, `<r お茶|おちゃ>`): the word, the side with a kanji in it.
const RUBY_TAG_WORD: &str = r#"(?i)<r(?:uby)?[\s=:|,"']*(?:([\p{Hiragana}\p{Katakana}ー]*\p{Han}[\p{Han}\p{Hiragana}\p{Katakana}ー]*)["']?[\s=:|,/]+["']?[\p{Hiragana}\p{Katakana}ー]+|[\p{Hiragana}\p{Katakana}ー]+["']?[\s=:|,/]+["']?([\p{Hiragana}\p{Katakana}ー]*\p{Han}[\p{Han}\p{Hiragana}\p{Katakana}ー]*))["']?\s*/?>"#;
/// A ruby tag with its reading in it (`<rしんぼう>辛抱</r>`, `<r|しんぼう>`, `<ruby:しんぼう>`); the
/// base text is outside the tag. A reading never crosses a line or a sentence: an `<r` left
/// open is text, not a tag that runs on to some later `>`.
const RUBY_TAG_READING: &str = "(?i)<r(?:uby)?[^A-Za-z0-9_<>/-][^<>\n。、！？「」『』]{0,40}>";

fn rules() -> &'static [(Regex, To)] {
    static RULES: OnceLock<Vec<(Regex, To)>> = OnceLock::new();
    RULES.get_or_init(|| {
        [
            // Ruby readings in HTML, then the ruby tags that hold a reading, then any tag.
            (r"(?is)<(rt|rp)>.*?</(rt|rp)>", To::Text("")),
            (RUBY_TAG_WORD, To::Text("${1}${2}")),
            (RUBY_TAG_READING, To::Text("")),
            (r"</?[A-Za-z][A-Za-z0-9_-]*(?:[\s=][^<>]*)?/?>", To::Text("")),
            // {漢字/かんじ} and {漢字:かんじ}.
            (r"\{([^{}/:]+)[/:][^{}]*\}", To::Text("$1")),
            // [漢字/かんじ] (CatSystem; `[オレ/・・]` puts emphasis dots over the word).
            (r"\[([^\[\]/]+)/[^\[\]]*\]", To::Text("$1")),
            // Ren'Py's text tags: {w}, {p=1.0}, {i}…{/i}, {color=#fff}.
            (r"\{/?[a-z]+(?:=[^{}]*)?\}", To::Text("")),
            // Tyrano's line and page breaks, and its ruby tag (the base text follows it).
            (r#"\[(?:r|l|p|cm|er|resetfont|ruby\s+text="?[^\]"]*"?)\]"#, To::Text("")),
            // ｜漢字《かんじ》: the `｜` says it is ruby, whatever the brackets hold.
            (r"[|｜]([^|｜《》]+)《[^《》]*》", To::Text("$1")),
            // 漢字《かんじ》: ruby only when the brackets hold a reading; `浮遊都市《ノーヴァス・アイテル》`
            // is a name the game shows.
            (r"(\p{Han}+)《([^《》]*)》", To::KanjiReading),
            // A speaker CatSystem2 shows under another name (`ゆかり＠？？？「…」`): the name shown.
            (r"^[^＠「『\s]{1,16}＠([^＠「『\s]{0,16}[「『])", To::Text("$1")),
            // RPG Maker's message codes, sent before they are drawn: a speaker's tag (`<\N[1]>`),
            // a message plugin's name box (`\n<？？？>`), any `\X[…]` (colours, faces, actor names
            // `rpgmaker::with_names` could not resolve) and the one-character ones. Before the
            // written-out line breaks below: `\n[1]` is a name, not a break.
            (r"<\\[Nn]\[\d+\]>\s*", To::Text("")),
            (r"\\[Nn][CcRr]?<[^<>\n]*>\s*", To::Text("")),
            (r"\\[A-Za-z][A-Za-z0-9]{0,3}\[[^\]\n]*\]", To::Text("")),
            (r"\\[.|!><^{}$]", To::Text("")),
            // A line break written out (`\n`) in the script's text: Unity CatSystem.
            (r"(?:\\n)+([^A-Za-z\\]|$)", To::Text("\n$1")),
        ]
        .into_iter()
        .map(|(pattern, to)| (Regex::new(pattern).expect("markup rule"), to))
        .collect()
    })
}

/// The line without markup, keeping the text it marks up.
pub fn strip_markup(text: &str) -> String {
    if !text.contains(['<', '{', '[', '《', '＠', '\\']) {
        return text.to_string();
    }
    let mut line = text.to_string();
    for (rule, to) in rules() {
        if rule.is_match(&line) {
            line = match to {
                To::Text(to) => rule.replace_all(&line, *to).into_owned(),
                To::KanjiReading => rule
                    .replace_all(&line, |caps: &regex::Captures| {
                        if is_reading(&caps[2], caps[1].chars().count()) {
                            caps[1].to_string()
                        } else {
                            caps[0].to_string()
                        }
                    })
                    .into_owned(),
            };
        }
    }
    line
}

/// Whether `text`, in `《》` right after `kanji` kanji with no `｜` before them, is their reading:
/// hiragana only (with `ー` and the iteration marks), no more than five to a kanji
/// (`承《うけたまわ》る`). Katakana (`本気《マジ》`), a name with `・`, or a gloss longer than a
/// reading is text the game shows, and is kept.
fn is_reading(text: &str, kanji: usize) -> bool {
    let count = text.chars().count();
    count > 0 && count <= 5 * kanji && text.chars().all(|c| matches!(c, 'ぁ'..='ゖ' | 'ゝ' | 'ゞ' | 'ー'))
}

/// The line without control characters, which no game draws, and what AGES (Muv-Luv) keeps after
/// a U+0001, up to the next or to the end: a translation it does not show. Line breaks and tabs
/// stay: they are where the game breaks its rows.
pub fn strip_controls(text: &str) -> String {
    if !text.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\t')) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('\u{1}') {
        out.push_str(&rest[..open]);
        match rest[open + 1..].find('\u{1}') {
            Some(close) => rest = &rest[open + 1 + close + 1..],
            // Unclosed, it runs to the end (a translation that is only the speaker's name).
            None => rest = "",
        }
    }
    out.push_str(rest);
    let out = if out.len() < text.len() { out.trim_end().to_string() } else { out };
    out.chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect()
}

/// The longest line a game shows at once, in characters. A line longer than this is a backlog
/// opened or a scene skipped, sent as one.
pub const MAX_LINE_CHARS: usize = 300;
/// The shortest sentence `collapse_repeated_sentences` takes as drawn twice.
const MIN_REPEAT: usize = 6;
/// The most times over `collapse_repeated_sentences` expects a line to be drawn.
const REPEATS_UP_TO: usize = 4;
/// The characters a Japanese sentence drawn more than once ends with.
const SENTENCE_ENDS: &str = "。！？!?」』）)…―～";

/// Sentences the game drew more than once in a row, once: CatSystem2 draws each line three times
/// (`「わ、わかったよ」「わ、わかったよ」「わ、わかったよ」` is `「わ、わかったよ」`). Only a run of
/// at least `MIN_REPEAT` characters that ends a sentence counts, or a whole quote or bracketed
/// name: a word said twice (`ガタッ、ガタッ`) is the text. Collapsed until nothing repeats.
pub fn collapse_repeated_sentences(text: &str) -> String {
    if text.chars().count() > REPEATS_UP_TO * MAX_LINE_CHARS {
        return text.to_string();
    }
    let mut text = text.to_string();
    loop {
        let once = collapse_once(&text);
        if once.len() == text.len() {
            return text;
        }
        text = once;
    }
}

fn collapse_once(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let ends = |c: char| SENTENCE_ENDS.contains(c);
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let longest = (chars.len() - i).saturating_sub(1).min(MAX_LINE_CHARS);
        let enclosed = |n: usize| matches!((chars[i], chars[i + n - 1]), ('「', '」') | ('『', '』') | ('【', '】'));
        let repeat = (3..=longest).find_map(|n| {
            if !(enclosed(n) || n >= MIN_REPEAT && ends(chars[i + n - 1])) {
                return None;
            }
            same_but_breaks(&chars[i..i + n], &chars[i + n..]).map(|len| (n, len))
        });
        match repeat {
            Some((n, len)) => {
                out.extend(&chars[i..i + n]);
                let sentence = i..i + n;
                i += n + len;
                while let Some(len) = same_but_breaks(&chars[sentence.clone()], &chars[i..]) {
                    i += len;
                }
            }
            None => {
                out.push(chars[i]);
                i += 1;
            }
        }
    }
    out
}

/// How many characters at the start of `rest` are `sentence` again, line breaks aside (either
/// copy may have them where the other does not). `None` when `rest` does not start with it.
fn same_but_breaks(sentence: &[char], rest: &[char]) -> Option<usize> {
    let brk = |c: char| c == '\n' || c == '\r';
    let mut want = sentence.iter().copied().filter(|&c| !brk(c)).peekable();
    want.peek()?;
    let mut used = 0;
    for &c in rest {
        if brk(c) {
            used += 1;
            continue;
        }
        if want.next() != Some(c) {
            return None;
        }
        used += 1;
        if want.peek().is_none() {
            return Some(used);
        }
    }
    None
}

// --- Typewriter -------------------------------------------------------------------------------

/// The sentences a typewriter effect leaves behind. A game that types its text out sets the
/// whole text again on every frame ("「", "「旅", "「旅人", …), and the hooker joins those calls
/// into one piece. A run of frames that never get shorter, each the start of the run's last
/// frame (ignoring line breaks), is that last frame's sentence. Clicking quickly puts two runs in
/// one piece: each is its own sentence, in order. Text that is not a typewriter's comes out as it
/// is, trimmed, as one sentence.
pub fn typewriter_lines(text: &str) -> Vec<String> {
    let parse = Parse::new(text, "");
    parse.best().map(|spans| parse.lines(&spans)).filter(|l| !l.is_empty()).unwrap_or_else(|| parse.trimmed())
}

/// The sentences of `text` when it carries on typing `before`, the last line stored: a
/// typewriter that pauses longer than the hooker waits arrives in pieces, the next starting part
/// way through the line. The first sentence is `before` carried on; None when `text` does not
/// carry it on.
pub fn typewriter_lines_after(before: &str, text: &str) -> Option<Vec<String>> {
    let before = before.trim();
    if before.is_empty() {
        return None;
    }
    let parse = Parse::new(&format!("{before}\n{text}"), before);
    let spans = parse.best()?;
    let &Span { from, last, .. } = spans.first()?;
    if from != 0 || last == 0 {
        return None;
    }
    let lines = parse.lines(&spans);
    (squeeze(lines.first()?).chars().count() > squeeze(before).chars().count()).then_some(lines)
}

fn squeeze(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// The longest frame looked for: a sentence on screen is never longer.
const MAX_FRAME: usize = 400;
/// The most a frame grows on the one before it.
const MAX_STEP: usize = 3;
/// The most a frame grows by kanji alone: a word with furigana appears whole.
const MAX_RUBY_STEP: usize = 12;
/// How many ends `Parse::best` reads before it settles for the latest run at each end.
const BEST_BUDGET: usize = 256;
/// The most steps a piece is read in (each a character compared): past it, the piece is taken as
/// it is.
const MAX_STEPS: usize = 3_000_000;

fn is_kanji(c: char) -> bool {
    matches!(c as u32, 0x3005 | 0x3007 | 0x30F6 | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x3134F)
}

/// Part of a piece: a run (its frames from `from`, its last frame from `last`, to `end`), or with
/// `last` 0, text that is not a typewriter's, all of it the sentence.
#[derive(Clone, Copy)]
struct Span {
    from: usize,
    last: usize,
    end: usize,
}

/// The best way on from a frame to the last frame of its run: how many frames (this one
/// included), how many of them are as long as the one before, and how long the next one is.
#[derive(Clone, Copy)]
struct Split {
    frames: usize,
    steady: usize,
    second: Option<usize>,
}

/// One piece of hooked text, read as frames. Its first `seed` characters (whitespace aside), when
/// there are any, are a frame of their own however long: the line stored before.
struct Parse {
    text: String,
    chars: Vec<(usize, char)>,
    norm: Vec<char>,
    seed: usize,
    steps: std::cell::Cell<usize>,
}

impl Parse {
    fn new(text: &str, seed: &str) -> Self {
        let chars: Vec<(usize, char)> = text.char_indices().filter(|(_, c)| !c.is_whitespace()).collect();
        let norm = chars.iter().map(|(_, c)| *c).collect();
        let seed = seed.chars().filter(|c| !c.is_whitespace()).count();
        Parse { text: text.to_string(), chars, norm, seed, steps: std::cell::Cell::new(0) }
    }

    fn trimmed(&self) -> Vec<String> {
        let t = self.text.trim();
        if t.is_empty() { vec![] } else { vec![t.to_string()] }
    }

    /// The original text of norm[from..to], line breaks and all.
    fn slice(&self, from: usize, to: usize) -> String {
        let end = self.chars[to - 1].0 + self.chars[to - 1].1.len_utf8();
        self.text[self.chars[from].0..end].trim().to_string()
    }

    fn lines(&self, spans: &[Span]) -> Vec<String> {
        spans.iter().map(|s| self.slice(s.last, s.end)).filter(|l| !l.is_empty()).collect()
    }

    fn runs(&self, end: usize, each: impl FnMut(usize, usize) -> bool) {
        self.runs_while(end, |_| true, each)
    }

    /// For each start k of a last frame ending at `end` (latest first, while `wanted`), the
    /// earliest q its frames can start at; `each` takes them until it returns true. `split[p]`
    /// holds, for each length a frame starting at p can have, the best way on from there to k:
    /// each frame as long as the one before or up to `MAX_STEP` longer, or longer by a word of
    /// kanji (`MAX_RUBY_STEP`).
    fn runs_while(&self, end: usize, wanted: impl Fn(usize) -> bool, mut each: impl FnMut(usize, usize) -> bool) {
        let norm = &self.norm;
        for k in (1..end).rev() {
            if !wanted(k) {
                return;
            }
            if !self.frame_before(k, end) {
                continue;
            }
            // Not inside a row of one character ("……", "ーー"), unless the game broke the line there.
            if norm[k - 1] == norm[k] && !self.space_before(k) {
                continue;
            }
            let last = &norm[k..end];
            let mut split: Vec<Vec<Option<Split>>> = vec![Vec::new(); k + 1];
            let mut reached = k;
            let mut start = None;
            for p in (0..k).rev() {
                if reached - p > last.len() {
                    break;
                }
                let common = norm[p..k].iter().zip(last).take_while(|(x, y)| x == y).count();
                self.steps.set(self.steps.get() + common * (MAX_STEP + 2) + 1);
                if self.steps.get() > MAX_STEPS {
                    return;
                }
                let mut here = vec![None; common + 1];
                for (len, slot) in here.iter_mut().enumerate().skip(1) {
                    let next = p + len;
                    *slot = if next == k {
                        Some(Split { frames: 1, steady: 0, second: None })
                    } else {
                        (len..=len + MAX_RUBY_STEP)
                            .take_while(|&l| {
                                l <= len + MAX_STEP
                                    || last.get(len..l).is_some_and(|added| added.iter().all(|&c| is_kanji(c)))
                            })
                            .filter_map(|l| split[next].get(l).copied().flatten().map(|s| (l, s)))
                            .map(|(l, s)| Split {
                                frames: s.frames + 1,
                                steady: s.steady + usize::from(l == len),
                                second: Some(l),
                            })
                            .min_by_key(|s| (2 * s.steady) as isize - s.frames as isize)
                    };
                }
                if here.iter().any(Option::is_some) {
                    reached = p;
                }
                if norm[p] == norm[k] && self.typed(&here, p) {
                    start = Some(p);
                }
                split[p] = here;
            }
            if let Some(q) = start {
                if each(k, q) {
                    return;
                }
            }
        }
    }

    /// Whether the original text has whitespace (a line break between frames) just before norm[k].
    fn space_before(&self, k: usize) -> bool {
        let (at, _) = self.chars[k];
        let (before, c) = self.chars[k - 1];
        at > before + c.len_utf8()
    }

    /// Whether some frame can end at k: the m characters before k are the m after it, for some m.
    fn frame_before(&self, k: usize, end: usize) -> bool {
        let norm = &self.norm;
        (1..=k.min(end - k).min(MAX_FRAME)).any(|m| {
            self.steps.set(self.steps.get() + 1);
            norm[k - m] == norm[k] && norm[k - m..k] == norm[k..k + m]
        })
    }

    /// Whether the frames from `q` (`here`, the ways from q) look like text being typed: at least
    /// two, the first of one or two characters (or a word of kanji with two frames or more after
    /// it), growing a little at a time; with only two, by one character. A frame as long as the
    /// one before is allowed now and then, never mostly. From a seed, the seed is the first frame.
    fn typed(&self, here: &[Option<Split>], q: usize) -> bool {
        if self.seed > 0 && q == 0 {
            return here.get(self.seed).copied().flatten().is_some();
        }
        let word = |len: usize| len <= MAX_RUBY_STEP && self.norm[q..q + len].iter().all(|&c| is_kanji(c));
        (1..here.len()).filter(|&len| len < 3 || word(len)).any(|len| match here[len] {
            Some(s) if s.frames == 2 => len < 3 && s.second == Some(len + 1),
            Some(s) => s.frames > 2 && 2 * s.steady < s.frames,
            None => false,
        })
    }

    /// The reading that leaves the least text in sentences (ties: the latest run), or, past the
    /// budget, the latest run at each end. None for a piece too short or too long to read.
    fn best(&self) -> Option<Vec<Span>> {
        let n = self.norm.len();
        if !(4..=4_000).contains(&n) {
            return None;
        }
        let mut memo = std::collections::HashMap::new();
        let mut budget = BEST_BUDGET;
        let (_, spans) = self.best_to(n, &mut memo, &mut budget);
        (self.steps.get() <= MAX_STEPS).then_some(spans)
    }

    fn best_to(
        &self,
        end: usize,
        memo: &mut std::collections::HashMap<usize, (usize, Vec<Span>)>,
        budget: &mut usize,
    ) -> (usize, Vec<Span>) {
        if end == 0 {
            return (0, Vec::new());
        }
        if let Some(known) = memo.get(&end) {
            return known.clone();
        }
        let mut best = (end, vec![Span { from: 0, last: 0, end }]);
        if *budget == 0 {
            let mut latest = None;
            self.runs(end, |k, q| {
                latest = Some((k, q));
                true
            });
            if let Some((k, q)) = latest {
                let (cost, mut spans) = self.best_to(q, memo, budget);
                spans.push(Span { from: q, last: k, end });
                best = (cost + end - k, spans);
            }
        } else {
            *budget -= 1;
            let least = std::cell::Cell::new(best.0);
            self.runs_while(
                end,
                |k| end - k < least.get(),
                |k, q| {
                    let sentence = end - k;
                    let (cost, spans) = self.best_to(q, memo, budget);
                    if cost + sentence < best.0 {
                        let mut spans = spans;
                        spans.push(Span { from: q, last: k, end });
                        best = (cost + sentence, spans);
                        least.set(best.0);
                    }
                    false
                },
            );
        }
        memo.insert(end, best.clone());
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_characters_and_hidden_translations_go() {
        assert_eq!(strip_controls("一行目\r\n二行目\t\u{0}\u{1b}\u{85}"), "一行目\n二行目\t");
        assert_eq!(strip_controls("くっそぉ…\u{1}\nGoddammit...\u{1}"), "くっそぉ…");
        assert_eq!(strip_controls("最初、\u{3}恐くて、\u{3}ぜんぜん…"), "最初、恐くて、ぜんぜん…");
    }

    #[test]
    fn markup_goes_and_the_text_it_marks_stays() {
        assert_eq!(strip_markup("<b>今日</b>は<color=#fff>晴れ</color>"), "今日は晴れ");
        assert_eq!(strip_markup("<ruby>漢字<rt>かんじ</rt></ruby>です"), "漢字です");
        assert_eq!(strip_markup("{漢字/かんじ}を{読:よ}む"), "漢字を読む");
        assert_eq!(strip_markup("[僕/ぼく]は[思/おも]った"), "僕は思った");
        assert_eq!(strip_markup("待って{w}ください{p=1.0}"), "待ってください");
        assert_eq!(strip_markup("[ruby text=\"かんじ\"]漢字[r]次"), "漢字次");
        assert_eq!(strip_markup("よく<rしんぼう>辛抱</r>したな"), "よく辛抱したな");
        assert_eq!(strip_markup("<rしんぼう>辛抱したな"), "辛抱したな");
        assert_eq!(strip_markup("<r しんぼう>辛抱</r>と<r=がまん>我慢</r>"), "辛抱と我慢");
        assert_eq!(strip_markup("<r|しんぼう>辛抱</r><ruby:きのこ>茸</ruby>"), "辛抱茸");
        assert_eq!(strip_markup("<R text=\"しんぼう\">辛抱</R>"), "辛抱");
        assert_eq!(strip_markup("<r>辛抱<rt>しんぼう</rt></r>する"), "辛抱する");
        assert_eq!(strip_markup("<r\"かんじ\">漢字</r>は"), "漢字は");
        assert_eq!(strip_markup("<r漢字|かんじ>は"), "漢字は");
        assert_eq!(strip_markup("<r 漢字|かんじ>は"), "漢字は");
        assert_eq!(strip_markup("<r漢字,かんじ>は<r:魔法:まほう>"), "漢字は魔法");
        assert_eq!(strip_markup("<r かんじ 漢字>は"), "漢字は");
        assert_eq!(strip_markup("<r お茶|おちゃ>を飲む"), "お茶を飲む");
        assert_eq!(strip_markup("<rおちゃ|お茶>を飲む"), "お茶を飲む");
        assert_eq!(strip_markup("<r 落ち着く|おちつく>"), "落ち着く");
        assert_eq!(strip_markup("｜東京《とうきょう》へ行く。漢字《かんじ》"), "東京へ行く。漢字");
        assert_eq!(strip_markup("魔法《まほう》と剣《けん》"), "魔法と剣");
        assert_eq!(strip_markup("承《うけたまわ》る"), "承る");
        assert_eq!(strip_markup("｜浮遊都市《ノーヴァス・アイテル》"), "浮遊都市");
    }

    #[test]
    fn text_that_only_looks_like_markup_stays() {
        assert_eq!(strip_markup("<rしんぼう辛抱したな。3>2だ"), "<rしんぼう辛抱したな。3>2だ");
        assert_eq!(strip_markup("「<rしんぼう」と言った>"), "「<rしんぼう」と言った>");
        assert_eq!(strip_markup("「<ランク>？」"), "「<ランク>？」");
        assert_eq!(strip_markup("浮遊都市《ノーヴァス・アイテル》。"), "浮遊都市《ノーヴァス・アイテル》。");
        assert_eq!(strip_markup("本気《マジ》で言ってる"), "本気《マジ》で言ってる");
        assert_eq!(strip_markup("剣《これはとても長い説明のための文です》"), "剣《これはとても長い説明のための文です》");
        assert_eq!(strip_markup("〈彼〉は【アキ】「……」"), "〈彼〉は【アキ】「……」");
        assert_eq!(strip_markup("a < b > c"), "a < b > c");
        assert_eq!(strip_markup("連絡先は a＠b です「はい」"), "連絡先は a＠b です「はい」");
        assert_eq!(strip_markup("C:\\name"), "C:\\name");
    }

    #[test]
    fn engine_codes_and_speakers_are_resolved() {
        assert_eq!(strip_markup("ゆかり＠？？？「本当にそうかな……」"), "？？？「本当にそうかな……」");
        assert_eq!(strip_markup("名前\\n「行くぞ」\\n"), "名前\n「行くぞ」\n");
        assert_eq!(strip_markup("一行目\\n\\n二行目"), "一行目\n二行目");
        assert_eq!(strip_markup("<\\n[1]>\n「おはよう」\n\\AA[3]\\F3[]"), "「おはよう」\n");
        assert_eq!(strip_markup("「\\N[2]様、\\C[2]こちら\\C[0]です\\.\\|」"), "「様、こちらです」");
        assert_eq!(strip_markup("\\n<？？？>「誰だ」"), "「誰だ」");
        assert_eq!(strip_markup("\\nc<名前>\n「誰だ」"), "「誰だ」");
    }

    #[test]
    fn a_sentence_drawn_several_times_is_once() {
        assert_eq!(collapse_repeated_sentences(&"「わ、わかったよ」".repeat(3)), "「わ、わかったよ」");
        assert_eq!(collapse_repeated_sentences(&"「ん？」".repeat(3)), "「ん？」");
        assert_eq!(collapse_repeated_sentences(&"【 女性 】".repeat(3)), "【 女性 】");
        assert_eq!(collapse_repeated_sentences("ガタッ、ガタッ"), "ガタッ、ガタッ");
        let line = "壁の時計は止まっていた。";
        assert_eq!(collapse_repeated_sentences(&format!("壁の時計は\n止まっていた。{line}")), "壁の時計は\n止まっていた。");
    }

    fn frames(line: &str, from: usize) -> String {
        let chars: Vec<char> = line.chars().collect();
        (from.max(1)..=chars.len()).map(|n| chars[..n].iter().collect::<String>() + "\n").collect()
    }

    fn typed(line: &str) -> String {
        let chars: Vec<char> = line.chars().collect();
        (1..=chars.len()).map(|n| chars[..n].iter().collect::<String>()).collect()
    }

    #[test]
    fn a_typed_out_line_is_its_final_text() {
        let line = "そもそも『夢』は、何だろう。";
        assert_eq!(typewriter_lines(&typed(line)), vec![line]);
        assert_eq!(typewriter_lines(&format!("{}{line}{line}", typed(line))).last().unwrap(), line);
        let skipped = "「「少\n「少年\n「少年は\n「少年は春\n「少年は春の\n「少年は春の帰\n「少年は春の帰り道で雨に降られ、\n　風邪をひいてしまったのです」";
        assert_eq!(typewriter_lines(skipped), vec!["「少年は春の帰り道で雨に降られ、\n　風邪をひいてしまったのです」"]);
        let dashes = "「はぁっ、はぁっ、もうだめよぉ、んーーーーーっ」";
        assert_eq!(typewriter_lines(&frames(dashes, 1)), vec![dashes]);
    }

    #[test]
    fn two_lines_in_one_burst_are_two() {
        let a = "「少年は春の帰り道で雨に降られたのです」";
        let b = "「そして、町は静かになりました」";
        assert_eq!(typewriter_lines(&format!("{}{}", typed(a), typed(b))), vec![a, b]);
    }

    #[test]
    fn ordinary_text_is_left_alone() {
        for line in ["今日は猫と一緒に学校へ行きます。", "ああ、ああ", "「はい」と「いいえ」", "ミサキ", "かきくけこかきくけこさしすせそ"] {
            assert_eq!(typewriter_lines(line), vec![line], "{line}");
        }
    }

    #[test]
    fn a_line_that_pauses_carries_on_from_the_line_before() {
        let line = "「はぁっ、はぁっ、もうだめよぉ、んーーーーーっ」";
        let before = "「はぁっ、はぁっ、もうだめよぉ、ん";
        let n = before.chars().count();
        assert_eq!(typewriter_lines_after(before, &frames(line, n + 1)).unwrap(), vec![line]);
        assert_eq!(typewriter_lines_after(before, line).unwrap(), vec![line]);
        assert_eq!(typewriter_lines_after(before, &frames("「何よ……！」", 1)), None);
        assert_eq!(typewriter_lines_after(before, before), None);
        assert_eq!(typewriter_lines_after(before, "テキスト速度のサンプルです。"), None);
    }

    #[test]
    fn hard_text_is_read_within_bounds() {
        let parse = Parse::new(&"ー".repeat(3000), "");
        let _ = parse.best();
        assert!(parse.steps.get() <= MAX_STEPS + 4_000);
    }
}
