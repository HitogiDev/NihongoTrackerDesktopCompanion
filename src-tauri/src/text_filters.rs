use std::sync::Mutex;

use once_cell::sync::Lazy;
use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct NativeHookTextFilters {
    pub excluded_words: String,
    pub regex_patterns: String,
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export, rename = "FilterRegexError"))]
pub struct FilterError {
    pub line: usize,
    pub message: String,
}

pub struct CompiledFilters {
    patterns: Vec<Regex>,
    words: Vec<String>,
}

impl CompiledFilters {
    pub fn compile(settings: &NativeHookTextFilters) -> Result<Self, FilterError> {
        let mut patterns = Vec::new();
        for (index, pattern) in settings.regex_patterns.lines().enumerate() {
            if pattern.trim().is_empty() {
                continue;
            }
            patterns.push(Regex::new(pattern).map_err(|error| FilterError {
                line: index + 1,
                message: error.to_string(),
            })?);
        }
        let mut words: Vec<String> = settings.excluded_words.lines()
            .map(str::trim).filter(|word| !word.is_empty()).map(str::to_owned).collect();
        words.sort_by_key(|word| std::cmp::Reverse(word.len()));
        words.dedup();
        Ok(Self { patterns, words })
    }

    pub fn apply(&self, text: &str) -> String {
        let mut text = text.to_owned();
        for pattern in &self.patterns {
            text = pattern.replace_all(&text, "").into_owned();
        }
        for word in &self.words {
            text = text.replace(word, "");
        }
        text.trim().to_owned()
    }
}

type FilterCache = Option<(NativeHookTextFilters, CompiledFilters)>;
static CACHE: Lazy<Mutex<FilterCache>> = Lazy::new(|| Mutex::new(None));
static REPETITIONS: Lazy<fancy_regex::Regex> = Lazy::new(||
    fancy_regex::Regex::new(r"(.{2,}?)\1").expect("The built-in repetition pattern is valid"));

fn replace_repeated_phrase(captures: &fancy_regex::Captures<'_, str>) -> String {
    let phrase = captures.get(1).unwrap().as_str();
    let mut letters = phrase.chars().filter(|character| character.is_alphanumeric());
    let first = letters.next();
    // Preserve single-character utterances and punctuation, including repeated ellipses.
    if letters.any(|character| Some(character) != first) {
        phrase.to_owned()
    } else {
        captures.get(0).unwrap().as_str().to_owned()
    }
}

pub fn apply(settings: &NativeHookTextFilters, text: &str) -> Result<String, FilterError> {
    let mut cache = CACHE.lock().unwrap_or_else(|error| error.into_inner());
    if cache.as_ref().is_none_or(|(previous, _)| previous != settings) {
        *cache = Some((settings.clone(), CompiledFilters::compile(settings)?));
    }
    Ok(cache.as_ref().unwrap().1.apply(text))
}

/// What every line goes through before the user's own filters: what the engine leaves in the
/// text and no game draws (controls, markup, ruby, codes), the translations a multilingual
/// release sends beside the line, and the sentences the engine draws more than once.
pub fn normalize(text: &str, reduce_repetitions: bool, filters: Option<&NativeHookTextFilters>) -> Result<String, FilterError> {
    let text = crate::hook_text::strip_markup(&crate::hook_text::strip_controls(text));
    let text = strip_engine_codes(&text);
    let text = crate::hook_text::collapse_repeated_sentences(&crate::translations::japanese_only(&text));
    let text = text.as_str();
    let text = if reduce_repetitions {
        match REPETITIONS.try_replacen(text, 0, replace_repeated_phrase) {
            Ok(text) => text.into_owned(),
            Err(error) => {
                log::warn!("Could not reduce repeated text: {error}");
                text.to_owned()
            }
        }
    } else { text.to_owned() };
    match filters {
        Some(filters) => apply(filters, &text),
        None => Ok(text.trim().to_owned()),
    }
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct FilterPreview {
    pub text: String,
    pub chars: i64,
    pub regex_error: Option<FilterError>,
}

/// Han characters that ordinary Japanese writing (almost) never uses — function
/// words and simplified/traditional forms of Chinese — plus Chinese-style
/// punctuation. One of them in a kana-free line is enough to call it Chinese.
///
/// Left out on purpose, because kana-free Japanese headings use them: 都 (東京都),
/// 過 (過去), 没 (没落), 着 (到着), 給 (給料), 把 (把握), 被 (被害), 還 (返還), 誰.
const CHINESE_MARKERS: &[char] = &[
    '的', '是', '这', '這', '们', '們', '说', '說', '么', '麼', '吗', '嗎', '呢', '吧',
    '啊', '你', '妳', '她', '沒', '还', '个', '对', '對', '让', '讓', '给', '过', '很',
    '哪', '谁', '什', '为', '吃', '跟', '呀', '嘛', '哦', '喔', '咱', '嗯', '哎', '唉', '喂',
    '呃', '远', '时', '们', '么', '这', '东', '见', '觉', '话', '样', '头', '问', '间',
    '，', '“', '”', '；',
];

/// Where a sentence or a line of dialogue ends: the seam between the original
/// and a translation glued after it.
const SENTENCE_END: &[char] = &['。', '！', '？', '!', '?', '」', '』', '）', ')', '】', '”', '…', '‥'];

fn is_kana(c: char) -> bool {
    matches!(c, '\u{3041}'..='\u{309F}' | '\u{30A0}'..='\u{30FF}' | '\u{31F0}'..='\u{31FF}' | '\u{FF66}'..='\u{FF9D}')
}

fn is_han(c: char) -> bool {
    matches!(c, '\u{4E00}'..='\u{9FFF}' | '\u{3400}'..='\u{4DBF}' | '\u{F900}'..='\u{FAFF}' | '\u{20000}'..='\u{2FFFF}')
}

/// Jōyō and common name kanji that Shift-JIS lacks (they arrived with JIS X 0213).
const JAPANESE_OUTSIDE_SHIFT_JIS: &[char] = &['𠮟', '𠮷', '剝', '頰', '塡'];

/// A Han character that Shift-JIS (CP932) cannot write: simplified Chinese
/// (满, 开, 车…) or something only Chinese uses (啪, 咚). A Japanese game
/// practically never shows one, so a kana-free piece with one is Chinese however
/// short it is. It proves nothing about a piece that has kana.
fn is_foreign_han(c: char) -> bool {
    is_han(c)
        && !JAPANESE_OUTSIDE_SHIFT_JIS.contains(&c)
        && encoding_rs::SHIFT_JIS.encode(c.encode_utf8(&mut [0; 4])).2
}

/// Whether a line of hooked text is Chinese rather than Japanese.
///
/// Japanese prose always has kana, so a line with any kana is Japanese. Without
/// kana it can still be Japanese — a name, a place, 「了解」 — but those are
/// short, so a line is only called Chinese when it has at least four Han
/// characters and either a Chinese marker or the length of real dialogue.
pub fn is_chinese(line: &str) -> bool {
    if line.chars().any(is_kana) {
        return false;
    }
    if line.chars().any(is_foreign_han) {
        return true;
    }
    let han = line.chars().filter(|c| is_han(*c)).count();
    if han < 4 {
        return false;
    }
    han >= 12 || line.chars().any(|c| CHINESE_MARKERS.contains(&c))
}

/// Whether a kana-free piece glued to Japanese on the same line is its Chinese
/// translation. `quoted` is the dialogue case — 「え…」“啊……” — where a “…”
/// right against a 「…」 is a giveaway: Japanese never pairs them that way.
/// Otherwise it needs a Chinese marker (punctuation counts) or real length, so
/// a trailing name or 了解 stays.
fn glued_chinese(part: &str, quoted: bool) -> bool {
    let han = part.chars().filter(|c| is_han(*c)).count();
    part.chars().any(is_foreign_han) || CHINESE_WORDS.iter().any(|word| part.contains(word)) || han > 0 && (quoted || han >= 10 || part.chars().any(|c| CHINESE_MARKERS.contains(&c) && c != '“' && c != '”'))
}

/// Cuts a Chinese translation off a line that also carries the Japanese
/// original. The Japanese part runs from the sentence holding the first kana to
/// the end of the sentence holding the last one; what is left on either side is
/// kana-free, and goes if it reads as Chinese.
fn drop_glued_chinese(line: &str) -> String {
    let Some(first) = line.find(is_kana) else { return line.to_owned() };
    let last = line.rfind(is_kana).unwrap_or(first);
    let after_last = last + line[last..].chars().next().map_or(0, char::len_utf8);
    // End of the sentence after the last kana, including the whole run of
    // closing marks (…」). No closing mark means nothing is glued after it.
    let end = match line[after_last..].find(SENTENCE_END) {
        Some(offset) => {
            let start = after_last + offset;
            line[start..].find(|c: char| !SENTENCE_END.contains(&c)).map_or(line.len(), |i| start + i)
        }
        None => line.len(),
    };
    let begin = line[..first].rfind(SENTENCE_END).map_or(0, |i| i + line[i..].chars().next().map_or(0, char::len_utf8));

    // A translation can also sit between two Japanese sentences (す…唰……伸ばした):
    // there only a character Japanese cannot write is proof enough.
    let japanese: String = line[begin..end]
        .split_inclusive(SENTENCE_END)
        .filter(|sentence| sentence.chars().any(is_kana) || !sentence.chars().any(is_foreign_han))
        .collect();
    let japanese = japanese.as_str();
    let (before, after) = (&line[..begin], &line[end..]);
    let mut kept = String::new();
    let before_quoted = before.trim_end().ends_with('”') && japanese.starts_with(['「', '『']);
    if !glued_chinese(before, before_quoted) {
        kept.push_str(before);
    }
    kept.push_str(japanese);
    let after_quoted = after.trim_start().starts_with('“') && japanese.ends_with(['」', '』']);
    if !glued_chinese(after, after_quoted) && !is_mirrored_translation(japanese, after) {
        kept.push_str(after);
    }
    kept.trim().to_owned()
}

/// Engine control codes a hook leaks along with the text (Key's `$d`, `$w` and
/// `$n`), with the full-width underscores that indent the line after one.
static ENGINE_CODES: Lazy<Regex> = Lazy::new(||
    Regex::new(r"\$[a-z](?-u:\b)＿*").expect("The built-in engine code pattern is valid"));

/// `$n` is a line break; the other codes only tell the engine to wait or pause.
/// A `$` followed by a word or a number (`$abc`, `$5`) is text and stays.
fn strip_engine_codes(text: &str) -> String {
    ENGINE_CODES.replace_all(text, |code: &regex::Captures| {
        if code[0].starts_with("$n") { "\n" } else { "" }
    }).into_owned()
}

/// Chinese words written only with kanji Japanese also has, so neither a marker
/// nor Shift-JIS gives them away. Dates and times in dual-language scripts.
const CHINESE_WORDS: &[&str] = &["上午", "明天", "第二天", "星期", "尽管", "然后", "吐槽", "好有"];

/// Kana-free sentences that really do follow a Japanese one on the same line.
const JAPANESE_CODAS: &[&str] = &["了解", "以上", "完", "終", "合掌", "無理", "却下", "残念", "感謝", "完了", "終了"];

/// A dual-language script mirrors each sentence: 夜が明けた。天亮了。 The
/// translation can be made only of kanji Japanese has too, so here the shape
/// is the proof: after a Japanese 。 comes a stretch without kana or brackets
/// that closes like a sentence of its own.
fn is_mirrored_translation(japanese: &str, after: &str) -> bool {
    let after = after.trim();
    let words: String = after.chars().filter(|c| c.is_alphanumeric()).collect();
    japanese.trim_end_matches(['…', '‥']).ends_with('。')
        && after.ends_with(['。', '…'])
        && !after.contains(['「', '」', '『', '』', '（', '）', '【', '】'])
        && words.chars().any(is_han)
        && !JAPANESE_CODAS.contains(&words.as_str())
}

/// Cuts the translation that announces itself on a line without kana, however
/// short: a “…” right against a 「…」 (「風？」“风？”), or a sentence with a word
/// only Chinese uses (午前中。上午。).
fn cut_obvious_translation(line: &str) -> &str {
    for pair in ["」“", "』“", "』‘", "」‘"] {
        if let Some(at) = line.find(pair) {
            let (kept, translation) = line.split_at(at + pair.len() - pair.chars().last().map_or(0, char::len_utf8));
            if !translation.chars().any(is_kana) {
                return kept;
            }
        }
    }
    if line.chars().any(is_kana) {
        return line;
    }
    let mut end = 0;
    for sentence in line.split_inclusive(SENTENCE_END) {
        if CHINESE_WORDS.iter().any(|word| sentence.contains(word)) {
            return &line[..end];
        }
        end += sentence.len();
    }
    line
}

/// A translation glued after a comma, with no sentence end in between
/// (としても、即使…飞翔……): what follows the last kana's 、 goes when it has a
/// character Japanese cannot write.
fn cut_after_comma(line: &str) -> &str {
    let Some(last) = line.rfind(is_kana) else { return line };
    let Some(comma) = line[last..].find('、') else { return line };
    let (kept, tail) = line.split_at(last + comma + '、'.len_utf8());
    // A sentence of its own is judged as one by the caller.
    let first_sentence = tail.split_inclusive(SENTENCE_END).next().unwrap_or("");
    if first_sentence.chars().any(is_foreign_han) { kept } else { line }
}

/// What survives of a line without kana that reads as Chinese. Short Japanese
/// can still lead it, with its translation glued after (夜。晚上。): the opening
/// sentences stay when nothing in them is Chinese and what follows has a
/// character Japanese cannot write.
fn japanese_lead(line: &str) -> &str {
    let mut end = 0;
    for sentence in line.split_inclusive(SENTENCE_END) {
        if sentence.chars().any(|c| is_foreign_han(c) || CHINESE_MARKERS.contains(&c)) {
            break;
        }
        end += sentence.len();
    }
    let (lead, rest) = line.split_at(end);
    let complete = lead.ends_with(['。', '」', '』']);
    if complete && rest.chars().any(is_foreign_han) { lead } else { "" }
}

/// Drops the Chinese of a hook that sends a translation next to the original
/// (AIR and other dual-language releases). The translation can come on its own
/// line or glued to the Japanese one, so lines are judged one by one and a
/// mixed line keeps only its Japanese part.
pub fn drop_chinese(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .map(|line| cut_after_comma(cut_obvious_translation(line)))
        .map(|line| if is_chinese(line) { japanese_lead(line).to_owned() } else { drop_glued_chinese(line) })
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

pub fn preview(filters: &NativeHookTextFilters, text: &str, reduce_repetitions: bool, filter_chinese: bool) -> FilterPreview {
    let normalized = normalize(text, reduce_repetitions, Some(filters))
        .map(|text| if filter_chinese { drop_chinese(&text) } else { text });
    match normalized {
        Ok(text) => {
            let chars = crate::texthooker::count_japanese(&text);
            FilterPreview { text, chars, regex_error: None }
        }
        Err(error) => FilterPreview { text: String::new(), chars: 0, regex_error: Some(error) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chinese_lines_are_told_apart_from_japanese_ones() {
        for chinese in [
            "我们走吧，天快黑了。",
            "這是我第一次來到這個小鎮。",
            "你在说什么？",
            "她没有回答我的问题",
            "夏天的海边总是让人想起很多事情",
        ] {
            assert!(is_chinese(chinese), "{chinese}");
        }
        for japanese in [
            "「おはよう、観鈴」",
            "神尾家居間",
            "了解！",
            "国崎往人",
            "……",
            "第一章　夏の日",
            "空にいる少女",
        ] {
            assert!(!is_chinese(japanese), "{japanese}");
        }
    }

    #[test]
    fn dual_language_text_keeps_only_the_japanese_lines() {
        assert_eq!(drop_chinese("「海に行こうよ」\n“我们去海边吧”"), "「海に行こうよ」");
        assert_eq!(drop_chinese("这是什么地方？"), "");
        assert_eq!(drop_chinese("神尾家居間"), "神尾家居間");
    }

    #[test]
    fn chinese_glued_to_the_japanese_line_is_cut_off() {
        for (input, expected) in [
            ("「え…」“啊……”", "「え…」"),
            ("みちるの呟きに、俺は遠野を見た。听到小满的呢喃声，我看向了远野。", "みちるの呟きに、俺は遠野を見た。"),
            ("どうしてだかはわからない。不知道为什么。", "どうしてだかはわからない。"),
            ("陽炎の向こうでゆれる遠野の姿が、とても哀しく見えた。远野的身影在热浪的另一边摇曳着，看上去十分悲伤。", "陽炎の向こうでゆれる遠野の姿が、とても哀しく見えた。"),
            ("瞬きをひとつするだけで消えてなくなりそうな、そんな儚さが少女をみたしていた。她的身上，充满了仿佛只要眨一下眼就会消失不见的虚幻感。", "瞬きをひとつするだけで消えてなくなりそうな、そんな儚さが少女をみたしていた。"),
            ("誰にも見えない。そこには誰もいないかのような、夏の空気。在夏日空气的笼罩下，谁也看不见她，仿佛那里不存在任何人。", "誰にも見えない。そこには誰もいないかのような、夏の空気。"),
            ("「…やっぱり…このままじゃ遠いよ…」“……果然……这样子太遥远了……”", "「…やっぱり…このままじゃ遠いよ…」"),
            ("「遠い…」“太遥远……”", "「遠い…」"),
            ("「うん」“嗯。”", "「うん」"),
            ("「ねえ、国崎往人。美凪をよんであげて」“哎，国崎往人。去叫一下美凪吧。”", "「ねえ、国崎往人。美凪をよんであげて」"),
            ("「ひとりは…きっとさびしいとおもうから…」“她一个人……一定会很寂寞的……”", "「ひとりは…きっとさびしいとおもうから…」"),
            ("「…そうだな。そうしよう」“……嗯，就这么办。”", "「…そうだな。そうしよう」"),
            ("“啊……”「え…」", "「え…」"),
        ] {
            assert_eq!(drop_chinese(input), expected, "{input}");
        }
        for japanese in [
            "そうか。了解。",
            "「了解」と言った。",
            "“魔王”と呼ばれた男。",
            "彼の名は“魔王”",
            "東京に行く日。国崎往人",
            "【後輩】「ああ……」",
        ] {
            assert_eq!(drop_chinese(japanese), japanese, "{japanese}");
        }
    }

    #[test]
    fn simplified_chinese_without_markers_is_still_cut_off() {
        for (input, expected) in [
            ("食卓には三つの椅子。餐桌旁放着三把椅子。", "食卓には三つの椅子。"),
            ("嬉しかった。我好开心。", "嬉しかった。"),
            ("ぽかっ。砰。", "ぽかっ。"),
            ("夜。晚上。", "夜。"),
            ("きゅ…嗖……服の袖が、何かを訴えるように握られた。", "きゅ……服の袖が、何かを訴えるように握られた。"),
            ("『美凪』と『みちる』‘美凪’和‘小满’。", "『美凪』と『みちる』"),
        ] {
            assert_eq!(drop_chinese(input), expected, "{input}");
        }
        // Kanji that Shift-JIS lacks but Japanese uses.
        for japanese in ["𠮷野家", "剝奪", "𠮟責"] {
            assert_eq!(drop_chinese(japanese), japanese, "{japanese}");
        }
    }

    #[test]
    fn short_translations_and_ones_after_a_comma_are_cut_off() {
        for (input, expected) in [
            ("「風？」“风？”", "「風？」"),
            ("「…夢？」“梦？”", "「…夢？」"),
            ("「……私…」“……我。”", "「……私…」"),
            ("「…国崎さん…私…」“国崎……我……”", "「…国崎さん…私…」"),
            ("夜が明けた。天亮了。", "夜が明けた。"),
            ("…海を見ていた。……我看着大海。", "…海を見ていた。……"),
            ("そんなある日。有一天。", "そんなある日。"),
            ("たとえわかっていても…。即使心里明白……", "たとえわかっていても…。"),
            ("寂しいけれど…尽管寂寞……", "寂しいけれど…"),
            ("午前中。上午。", "午前中。"),
            ("翌朝。第二天早上。", "翌朝。"),
            ("明日…。明天……", "明日…。"),
            ("8月7日（月）August 7th (Mon)8月7日（星期一）", "8月7日（月）August 7th (Mon)"),
            ("それが、たとえ悲しい名前だとしても、即使那会是一个悲伤的名字……", "それが、たとえ悲しい名前だとしても、"),
            ("朝市なんてどこでやっていたんだと訊くと、我问她哪里有早市，结果――", "朝市なんてどこでやっていたんだと訊くと、"),
        ] {
            assert_eq!(drop_chinese(input), expected, "{input}");
        }
        for japanese in ["そうだ。以上。", "彼は笑った。国崎往人", "「…国崎さん…私…」", "「行くぞ。出発。」", "そう言うと、国崎往人。", "見えたのは、青空。", "「了解」“魔王”だ。"] {
            assert_eq!(drop_chinese(japanese), japanese, "{japanese}");
        }
    }

    #[test]
    fn engine_control_codes_are_removed() {
        for (input, expected) in [
            ("「…あ…」$d$w「んにゅ」", "「…あ…」「んにゅ」"),
            ("夢…。$n＿＿幸せな幻想。", "夢…。\n幸せな幻想。"),
            ("$dそして…　$d", "そして…"),
            ("学校$n神社$n", "学校\n神社"),
            ("値段は$5、$abc", "値段は$5、$abc"),
        ] {
            assert_eq!(normalize(input, false, None).unwrap(), expected, "{input}");
        }
    }

    #[test]
    #[ignore]
    fn dumps_a_filtered_sample() {
        let path = std::env::var("NTDC_FILTER_SAMPLE").unwrap();
        let out: Vec<String> = std::fs::read_to_string(&path).unwrap().lines()
            .map(|l| drop_chinese(&normalize(l, false, None).unwrap()))
            .filter(|l| !l.is_empty()).collect();
        std::fs::write(std::env::var("NTDC_FILTER_OUT").unwrap(), out.join("\n")).unwrap();
    }

    #[test]
    fn empty_filters_preserve_dialogue() {
        assert_eq!(apply(&NativeHookTextFilters::default(), " 太郎「こんにちは」 ").unwrap(), "太郎「こんにちは」");
    }

    #[test]
    fn repetition_filter_removes_phrases_and_preserves_expressive_characters() {
        for (input, expected) in [
            ("こんにちはこんにちは", "こんにちは"),
            ("ああいいうう", "ああいいうう"),
            ("日本語日本語、本文本文！", "日本語、本文！"),
            ("aaaa", "aaaa"),
            ("abababa", "ababa"),
            ("𠮷𠮷😀😀", "𠮷𠮷😀😀"),
            ("【後輩】「ああ……」", "【後輩】「ああ……」"),
            ("【後輩】「ああ…………」", "【後輩】「ああ…………」"),
            ("ああああ……！？！？", "ああああ……！？！？"),
            ("あ…あ…", "あ…あ…"),
            ("「はい、はい……」「はい、はい……」", "「はい、はい……」"),
            ("𠮷野𠮷野", "𠮷野"),
            ("本文\n本文", "本文\n本文"),
            ("今日は雨です。", "今日は雨です。"),
        ] {
            assert_eq!(normalize(input, true, None).unwrap(), expected, "{input}");
            // A whole sentence the engine drew twice is collapsed with the filter off too
            // (`hook_text::collapse_repeated_sentences`); the filter adds the shorter repeats.
            let without = if input == "「はい、はい……」「はい、はい……」" { expected } else { input };
            assert_eq!(normalize(input, false, None).unwrap(), without, "{input}");
        }
    }

    #[test]
    fn expressive_dialogue_keeps_its_characters_in_preview_and_storage() {
        let result = preview(&NativeHookTextFilters::default(), "【後輩】「ああ…………」", true, false);
        assert_eq!(result.text, "【後輩】「ああ…………」");
        assert_eq!(result.chars, 4);
        let db = crate::db::Db::open(std::path::Path::new(":memory:")).unwrap();
        db.insert_line(&crate::db::TextLine {
            id: "expressive".into(), content_id: "v1".into(), text: result.text,
            chars: result.chars, created_at: crate::db::now_iso(), synced: false,
        }).unwrap();
        assert_eq!(db.text_totals("v1"), (1, 4));
    }

    #[test]
    fn repetition_filter_runs_before_removal_rules_and_character_counting() {
        let filters = NativeHookTextFilters {
            regex_patterns: r"\[[^\]]*\]".into(), excluded_words: "太郎".into(),
        };
        let result = preview(&filters, "太郎太郎[声][声]「こんにちはこんにちは」", true, false);
        assert_eq!(result.text, "「こんにちは」");
        assert_eq!(result.chars, 5);
        assert!(result.regex_error.is_none());
        let result = preview(&filters, "太郎太郎[声][声]「こんにちはこんにちは」", false, false);
        assert_eq!(result.text, "「こんにちはこんにちは」");
        assert_eq!(result.chars, 10);
    }

    #[test]
    fn names_are_literal_and_longest_first() {
        let filters = NativeHookTextFilters { excluded_words: "太郎\n太郎君\n[声]\n".into(), ..Default::default() };
        assert_eq!(apply(&filters, "太郎君[声]「太郎、こんにちは」").unwrap(), "「、こんにちは」");
    }

    #[test]
    fn patterns_are_applied_in_order_before_names_and_counting() {
        let filters = NativeHookTextFilters {
            regex_patterns: "^名前：\n\\[[^\\]]*\\]".into(),
            excluded_words: "太郎".into(),
        };
        let result = preview(&filters, "名前：太郎[音声]「今日は雨だ。」[音声]", false, false);
        assert_eq!(result.text, "「今日は雨だ。」");
        assert_eq!(result.chars, 5);
        assert!(result.regex_error.is_none());
    }

    #[test]
    fn removed_lines_have_no_characters() {
        let filters = NativeHookTextFilters { excluded_words: "太郎".into(), ..Default::default() };
        let result = preview(&filters, "太郎", false, false);
        assert!(result.text.is_empty());
        assert_eq!(result.chars, 0);
    }

    #[test]
    fn invalid_regex_reports_original_line_and_does_not_replace_cache() {
        let valid = NativeHookTextFilters::default();
        assert_eq!(apply(&valid, "本文").unwrap(), "本文");
        let invalid = NativeHookTextFilters { regex_patterns: "\n^名前\n[".into(), ..Default::default() };
        assert_eq!(apply(&invalid, "本文").unwrap_err().line, 3);
        assert_eq!(apply(&valid, "本文").unwrap(), "本文");
    }

    #[test]
    fn settings_from_previous_versions_have_empty_filters() {
        let settings: crate::config::Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings.native_hook_text_filters, NativeHookTextFilters::default());
    }

    #[test]
    fn repeated_dialogue_is_stored_as_separate_lines_with_cleaned_character_counts() {
        let db = crate::db::Db::open(std::path::Path::new(":memory:")).unwrap();
        let filters = NativeHookTextFilters { excluded_words: "太郎\n花子".into(), ..Default::default() };
        let first = preview(&filters, "太郎「今日は雨だ。今日は雨だ。」", true, false);
        let next = preview(&filters, "花子「今日は雨だ。今日は雨だ。」", true, false);
        assert_eq!(first.text, next.text);
        db.insert_line(&crate::db::TextLine {
            id: "test-filtered".into(), content_id: "v1".into(),
            text: first.text, chars: first.chars, created_at: crate::db::now_iso(), synced: false,
        }).unwrap();
        assert!(db.insert_line(&crate::db::TextLine {
            id: "test-filtered-next".into(), content_id: "v1".into(),
            text: next.text, chars: next.chars, created_at: crate::db::now_iso(), synced: false,
        }).unwrap());
        assert_eq!(db.text_totals("v1"), (2, 10));
    }
}
