//! Where the hooked line is drawn on the game's screen: the OCR'd lines of a
//! capture are matched against the hooked text, and each matching line gets a
//! character pitch and a start, so the reading overlay can lay the hooked text
//! exactly over the game's own (transparent, for lookups).
//!
//! The idea comes from kimochi (hamstu/kimochi, GPL-3.0: `ui/hook-match.ts`,
//! `ui/hook-glyphs.ts`); the code here is our own.

use serde::Serialize;

/// A character the OCR placed, along its line: x for a row, y for a column.
#[derive(Debug, Clone, PartialEq)]
pub struct Glyph {
    pub ch: char,
    pub start: f64,
    pub end: f64,
}

/// One line the OCR found in the capture, in the capture's pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct ScreenLine {
    pub bbox: [f64; 4],
    pub vertical: bool,
    pub glyphs: Vec<Glyph>,
}

impl ScreenLine {
    /// A line whose engine gave only its box and text: the characters share the
    /// box's length evenly (manga-ocr, owocr).
    pub fn even(bbox: [f64; 4], vertical: bool, text: &str) -> Self {
        let chars: Vec<char> = text.chars().collect();
        let (from, to) = if vertical { (bbox[1], bbox[3]) } else { (bbox[0], bbox[2]) };
        let step = (to - from) / chars.len().max(1) as f64;
        let glyphs = chars
            .into_iter()
            .enumerate()
            .map(|(i, ch)| Glyph { ch, start: from + step * i as f64, end: from + step * (i + 1) as f64 })
            .collect();
        Self { bbox, vertical, glyphs }
    }
}

/// One row (or column) of the hooked line, placed over the game's text.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export, rename = "AlignedRow"))]
pub struct Row {
    /// The part of the hooked line this row shows, as it was hooked.
    pub text: String,
    /// Where `text` starts in the hooked line, in UTF-16 units (as JS counts):
    /// a lookup in the row starts from here.
    pub offset: usize,
    pub vertical: bool,
    /// Distance between two characters' centres, in capture pixels.
    pub pitch: f64,
    /// Where the first character's cell starts along the row (x, or y for a column).
    pub start: f64,
    /// The row's band across: top and bottom for a row, left and right for a column.
    pub cross: (f64, f64),
}

/// The hooked line as the game draws it. `width` and `height` are the capture's.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export, rename = "AlignedPlacement"))]
pub struct Placement {
    pub line_id: String,
    pub width: u32,
    pub height: u32,
    pub rows: Vec<Row>,
}

/// Minimum share of an OCR line that has to be in the hooked text: a menu, a
/// name plate or another window's text shares a character or two by chance.
const PRECISION: f64 = 0.6;
/// Minimum share of the hooked text the chosen lines have to cover.
const RECALL: f64 = 0.6;

/// What a character is for matching: full-width ASCII folded, and nothing for
/// spaces and punctuation, which the OCR misses or reads as something else.
fn key(c: char) -> Option<char> {
    let c = match c as u32 {
        0xFF01..=0xFF5E => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
        _ => c,
    };
    (c.is_alphanumeric()).then(|| c.to_ascii_lowercase())
}

/// The keys of a text with the index of each in it.
pub(crate) fn keyed(chars: &[char]) -> Vec<(char, usize)> {
    chars.iter().enumerate().filter_map(|(i, &c)| key(c).map(|k| (k, i))).collect()
}

/// The longest common subsequence of `a` and `b`, as index pairs.
pub(crate) fn lcs(a: &[char], b: &[char]) -> Vec<(usize, usize)> {
    let (n, m) = (a.len(), b.len());
    let mut table = vec![0u16; (n + 1) * (m + 1)];
    let at = |i: usize, j: usize| i * (m + 1) + j;
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            table[at(i, j)] = if a[i] == b[j] {
                table[at(i + 1, j + 1)] + 1
            } else {
                table[at(i + 1, j)].max(table[at(i, j + 1)])
            };
        }
    }
    let (mut i, mut j, mut pairs) = (0, 0, Vec::new());
    while i < n && j < m {
        if a[i] == b[j] {
            pairs.push((i, j));
            i += 1;
            j += 1;
        } else if table[at(i + 1, j)] >= table[at(i, j + 1)] {
            i += 1;
        } else {
            j += 1;
        }
    }
    pairs
}

fn median(mut values: Vec<f64>) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let mid = values.len() / 2;
    Some(if values.len() % 2 == 0 { (values[mid - 1] + values[mid]) / 2.0 } else { values[mid] })
}

/// Pitch and the first cell's centre from `(cell index, glyph centre)` pairs:
/// the median of the pairwise slopes (one misread glyph cannot bend it) and the
/// median intercept. With a single pair the pitch is `fallback`.
pub fn fit(pairs: &[(usize, f64)], fallback: f64) -> Option<(f64, f64)> {
    let mut slopes = Vec::new();
    for (k, &(i, a)) in pairs.iter().enumerate() {
        for &(j, b) in &pairs[k + 1..] {
            if j != i {
                slopes.push((b - a) / (j as f64 - i as f64));
            }
        }
    }
    let pitch = median(slopes).filter(|p| *p > 0.0).unwrap_or(fallback);
    let first = median(pairs.iter().map(|&(i, c)| c - pitch * i as f64).collect())?;
    Some((pitch, first))
}

/// Places `hooked` over the lines of a capture, or `None` when the capture does
/// not show it (another scene, the backlog, a menu over it).
pub fn place(lines: &[ScreenLine], hooked: &str, line_id: &str, size: (u32, u32)) -> Option<Placement> {
    // Line breaks are the hook's, not the game's rows: they take no cell.
    let mut offsets = Vec::new();
    let mut text = Vec::new();
    let mut utf16 = 0;
    for c in hooked.chars() {
        if !matches!(c, '\n' | '\r') {
            text.push(c);
            offsets.push(utf16);
        }
        utf16 += c.len_utf16();
    }
    let keys = keyed(&text);
    if keys.len() < 2 {
        return None;
    }
    let hook_keys: Vec<char> = keys.iter().map(|(k, _)| *k).collect();

    // Each line that is mostly made of the hooked text, with its matches as
    // (index in `text`, glyph centre).
    let mut chosen: Vec<(&ScreenLine, Vec<(usize, f64)>)> = Vec::new();
    for line in lines {
        let glyph_keys: Vec<(char, f64)> = line
            .glyphs
            .iter()
            .filter_map(|g| key(g.ch).map(|k| (k, (g.start + g.end) / 2.0)))
            .collect();
        if glyph_keys.is_empty() {
            continue;
        }
        let line_keys: Vec<char> = glyph_keys.iter().map(|(k, _)| *k).collect();
        let pairs = lcs(&hook_keys, &line_keys);
        if pairs.len() < 2.min(line_keys.len()) || (pairs.len() as f64) < PRECISION * line_keys.len() as f64 {
            continue;
        }
        chosen.push((line, pairs.into_iter().map(|(h, g)| (keys[h].1, glyph_keys[g].1)).collect()));
    }
    // One direction: the one with the most of the line.
    let vertical = {
        let count = |v: bool| chosen.iter().filter(|(l, _)| l.vertical == v).map(|(_, p)| p.len()).sum::<usize>();
        count(true) > count(false)
    };
    chosen.retain(|(line, _)| line.vertical == vertical);
    // Reading order: rows top to bottom, columns right to left. Lines whose
    // matches go backwards in the text (a repeat elsewhere on screen) are dropped.
    chosen.sort_by(|(a, _), (b, _)| if vertical { b.bbox[0].total_cmp(&a.bbox[0]) } else { a.bbox[1].total_cmp(&b.bbox[1]) });
    let mut ordered: Vec<(&ScreenLine, Vec<(usize, f64)>)> = Vec::new();
    for (line, pairs) in chosen {
        let first = pairs.first().map(|p| p.0).unwrap_or(0);
        if ordered.last().is_some_and(|(_, prev)| prev.last().is_some_and(|p| p.0 >= first)) {
            continue;
        }
        ordered.push((line, pairs));
    }
    let covered: usize = ordered.iter().map(|(_, p)| p.len()).sum();
    if (covered as f64) < RECALL * keys.len() as f64 {
        return None;
    }

    // Each row shows the hooked text from its first match to the next row's.
    let mut rows = Vec::new();
    for (k, (line, pairs)) in ordered.iter().enumerate() {
        let from = if k == 0 { 0 } else { pairs[0].0 };
        let to = ordered.get(k + 1).map_or(text.len(), |(_, next)| next[0].0);
        if to <= from {
            continue;
        }
        let thickness = if vertical { line.bbox[2] - line.bbox[0] } else { line.bbox[3] - line.bbox[1] };
        let cells: Vec<(usize, f64)> = pairs.iter().map(|&(i, c)| (i - from, c)).collect();
        let (pitch, first) = fit(&cells, thickness)?;
        rows.push(Row {
            text: text[from..to].iter().collect(),
            offset: offsets[from],
            vertical,
            pitch,
            start: first - pitch / 2.0,
            cross: if vertical { (line.bbox[0], line.bbox[2]) } else { (line.bbox[1], line.bbox[3]) },
        });
    }
    (!rows.is_empty()).then(|| Placement { line_id: line_id.to_string(), width: size.0, height: size.1, rows })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A row of `text` drawn from `x` with `pitch`, at height `y`.
    fn row(text: &str, x: f64, y: f64, pitch: f64) -> ScreenLine {
        let glyphs = text
            .chars()
            .enumerate()
            .map(|(i, ch)| Glyph { ch, start: x + pitch * i as f64 + 2.0, end: x + pitch * (i + 1) as f64 - 2.0 })
            .collect();
        ScreenLine { bbox: [x, y, x + pitch * text.chars().count() as f64, y + pitch], vertical: false, glyphs }
    }

    #[test]
    fn lays_two_rows_over_the_game() {
        let lines = [
            row("ノベル", 900.0, 20.0, 20.0), // a menu: not in the line
            row("真紅", 100.0, 560.0, 30.0),   // the name plate: not in the line either
            row("今日はいい天気ですね。", 100.0, 600.0, 30.0),
            row("散歩に行きましょう", 100.0, 640.0, 30.0),
        ];
        let hooked = "「今日はいい天気ですね。散歩に行きましょう」";
        let placed = place(&lines, hooked, "l1", (1280, 720)).unwrap();
        assert_eq!(placed.rows.len(), 2);
        let first = &placed.rows[0];
        assert_eq!(first.text, "「今日はいい天気ですね。");
        assert!((first.pitch - 30.0).abs() < 0.5, "{first:?}");
        // 今 is the second cell: the bracket hangs one cell before the game's text.
        assert!((first.start - 70.0).abs() < 1.0, "{first:?}");
        assert_eq!(first.cross, (600.0, 630.0));
        assert_eq!(placed.rows[1].text, "散歩に行きましょう」");
        assert_eq!(placed.rows[1].offset, 12);
        assert!((placed.rows[1].start - 100.0).abs() < 1.0);
    }

    #[test]
    fn survives_misread_glyphs() {
        let lines = [row("今日は小い天気ですね", 50.0, 300.0, 24.0)];
        let placed = place(&lines, "今日はいい天気ですね", "l", (800, 600)).unwrap();
        assert!((placed.rows[0].pitch - 24.0).abs() < 0.5);
        assert!((placed.rows[0].start - 50.0).abs() < 1.0);
    }

    #[test]
    fn another_scene_is_not_placed() {
        let lines = [row("明日の予定を確認する", 100.0, 600.0, 30.0)];
        assert_eq!(place(&lines, "今日はいい天気ですね。", "l", (1280, 720)), None);
    }

    #[test]
    fn half_the_line_on_screen_is_not_enough() {
        let lines = [row("今日は", 100.0, 600.0, 30.0)];
        assert_eq!(place(&lines, "今日はいい天気ですね。散歩に行きましょう", "l", (1280, 720)), None);
    }

    #[test]
    fn columns_read_right_to_left() {
        let column = |text: &str, x: f64| {
            let mut line = ScreenLine::even([x, 100.0, x + 30.0, 100.0 + 30.0 * text.chars().count() as f64], true, text);
            line.vertical = true;
            line
        };
        let lines = [column("散歩に", 400.0), column("今日は", 440.0)];
        let placed = place(&lines, "今日は散歩に", "l", (800, 600)).unwrap();
        assert!(placed.rows.iter().all(|r| r.vertical));
        assert_eq!(placed.rows[0].text, "今日は");
        assert_eq!(placed.rows[0].cross, (440.0, 470.0));
        assert!((placed.rows[0].start - 100.0).abs() < 1.0);
    }

    #[test]
    fn fit_ignores_an_outlier() {
        let (pitch, first) = fit(&[(0, 15.0), (1, 45.0), (2, 75.0), (3, 300.0), (4, 135.0)], 10.0).unwrap();
        assert!((pitch - 30.0).abs() < 0.01);
        assert!((first - 15.0).abs() < 0.01);
    }
}
