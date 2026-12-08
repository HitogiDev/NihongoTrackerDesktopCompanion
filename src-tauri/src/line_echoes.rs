//! Drops the copies of a line that arrive soon after it.
//! A hook that sees more than one buffer, a game that draws its text box again,
//! or several selected threads can send the line, the line with the speaker
//! name, and parts of it. Only the first copy is kept.

use std::collections::{HashMap, VecDeque};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

/// Copies arrive within this time of the first one.
const WINDOW: Duration = Duration::from_secs(3);
/// The most recent lines kept for each work.
const KEEP: usize = 12;
/// A longer line that holds a recent one is a copy when the added text is a
/// speaker name or a short tag of at most this many characters.
const MAX_ADDED: usize = 10;

/// The text without spaces, which hooks add and remove at random.
fn compact(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

#[derive(Default)]
pub struct RecentLines {
    lines: VecDeque<(Instant, String)>,
}

impl RecentLines {
    /// Tells whether `text` is a copy of a line kept in the last seconds.
    /// A line that is not a copy is kept for the next calls.
    ///
    /// A copy is the same text, a part of a recent line, or a recent line
    /// with a short addition, such as the speaker name.
    pub fn is_echo(&mut self, text: &str, now: Instant) -> bool {
        while self.lines.front().is_some_and(|(at, _)| now.saturating_duration_since(*at) > WINDOW) {
            self.lines.pop_front();
        }
        let line = compact(text);
        if line.is_empty() {
            return false;
        }
        let echo = self.lines.iter().any(|(_, recent)| {
            if recent.contains(line.as_str()) {
                return true;
            }
            line.contains(recent.as_str())
                && line.chars().count() - recent.chars().count() <= MAX_ADDED
        });
        if !echo {
            self.lines.push_back((now, line));
            if self.lines.len() > KEEP {
                self.lines.pop_front();
            }
        }
        echo
    }
}

static RECENT: LazyLock<Mutex<HashMap<String, RecentLines>>> = LazyLock::new(Default::default);

/// [`RecentLines::is_echo`] for the lines of one work.
pub fn is_echo(content_id: &str, text: &str) -> bool {
    let mut recent = RECENT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    recent.entry(content_id.to_string()).or_default().is_echo(text, Instant::now())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The lines of one burst from a game hooked at several addresses.
    #[test]
    fn a_burst_from_several_hooks_keeps_one_copy() {
        let mut recent = RecentLines::default();
        let start = Instant::now();
        let kept: Vec<&str> = [
            "「私達のプレミアムな説明を聞いていく？」",
            "「私達のプレミアムな説明を聞いていく？」",
            "「私達のプレミアムな説明を聞いていく？」小杉",
            "オートセーブしました聞いていく聞いていかない",
            "オートセーブしました",
            "聞いていく聞いていかない",
            "小杉",
        ]
        .into_iter()
        .enumerate()
        .filter(|(index, line)| !recent.is_echo(line, start + Duration::from_millis(*index as u64 * 50)))
        .map(|(_, line)| line)
        .collect();
        assert_eq!(kept, ["「私達のプレミアムな説明を聞いていく？」", "オートセーブしました聞いていく聞いていかない", "小杉"]);
    }

    #[test]
    fn spaces_do_not_hide_a_copy() {
        let mut recent = RecentLines::default();
        let now = Instant::now();
        assert!(!recent.is_echo("「ゲームの流れは、まずＯＰからはじめてね」", now));
        assert!(recent.is_echo("「ゲームの流れは、 まずＯＰからはじめてね」 ", now));
    }

    #[test]
    fn the_same_line_later_is_kept() {
        let mut recent = RecentLines::default();
        let now = Instant::now();
        assert!(!recent.is_echo("「はい」", now));
        assert!(!recent.is_echo("「はい」", now + WINDOW + Duration::from_millis(1)));
    }

    #[test]
    fn a_long_addition_is_a_new_line() {
        let mut recent = RecentLines::default();
        let now = Instant::now();
        assert!(!recent.is_echo("「えっ」", now));
        assert!(!recent.is_echo("「えっ」と彼女は驚いた顔でこちらを振り返った", now));
    }
}
