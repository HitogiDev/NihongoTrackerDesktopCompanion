//! The JitenReader side: text segmented by Jiten (`reader/parse`), each word
//! with its card and the user's known state, and actions on a word.
//!
//! Parses are cached per line of text (`jiten_parse_cache`): the texthooker
//! and manga pages are read again and again. A cached line keeps its tokens
//! and cards; only the known states can go stale, and those are refreshed
//! with `lookup-vocabulary` (cheap) when older than [`STATE_FRESH`].

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager};

use super::client::{JitenClient, JitenError};
use crate::state::AppState;

const STATE_FRESH: Duration = Duration::from_secs(300);
/// Jiten refuses more than 81,000 characters in one parse.
const PARSE_BATCH_CHARS: usize = 80_000;
const PARSE_BATCH_LINES: usize = 400;
const LOOKUP_BATCH: usize = 500;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct JitenToken {
    pub word_id: i64,
    pub reading_index: i64,
    /// UTF-16 offsets in the line, like the JavaScript string.
    pub start: u32,
    pub end: u32,
    pub conjugations: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct JitenMeaning {
    pub glosses: Vec<String>,
    pub parts_of_speech: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct JitenWord {
    pub word_id: i64,
    pub reading_index: i64,
    pub spelling: String,
    pub reading: String,
    pub parts_of_speech: Vec<String>,
    pub meanings: Vec<JitenMeaning>,
    pub frequency_rank: Option<i64>,
    /// Jiten's `KnownState` values: new 0, young 1, mature 2, blacklisted 3,
    /// due 4, mastered 5, redundant 6, suspended 7.
    pub known_state: Vec<i64>,
    pub pitch_accents: Vec<i64>,
    pub is_leech: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct JitenParse {
    /// Tokens of each text, in the order asked.
    pub lines: Vec<Vec<JitenToken>>,
    pub words: Vec<JitenWord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum JitenAction {
    /// FSRS rating: again 1, hard 2, good 3, easy 4.
    Review { rating: u8 },
    /// `remove` takes the word back out of the state.
    NeverForget {
        #[serde(default)]
        remove: bool,
    },
    Blacklist {
        #[serde(default)]
        remove: bool,
    },
    /// Into the study deck chosen in the settings.
    AddToDeck,
}

/// The `state` Jiten's `srs/set-vocabulary-state` takes (`neverForget-add`,
/// `blacklist-remove`…). The bare name is a 400.
fn state_change(state: &str, remove: bool) -> String {
    format!("{state}-{}", if remove { "remove" } else { "add" })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct JitenStudyDeck {
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct JitenWordState {
    pub word_id: i64,
    pub reading_index: i64,
    pub known_state: Vec<i64>,
}

// ── reading Jiten's answers ────────────────────────────────────────────

fn strings(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items.iter().flat_map(|item| strings(Some(item))).collect(),
        Some(Value::String(text)) => text.split(", ").filter(|s| !s.is_empty()).map(str::to_owned).collect(),
        _ => Vec::new(),
    }
}

fn ints(value: Option<&Value>) -> Vec<i64> {
    value.and_then(Value::as_array).map(|items| items.iter().filter_map(Value::as_i64).collect()).unwrap_or_default()
}

pub fn word_from(value: &Value) -> Option<JitenWord> {
    let chunks = value.get("meaningsChunks").and_then(Value::as_array).cloned().unwrap_or_default();
    let pos = value.get("meaningsPartOfSpeech").and_then(Value::as_array).cloned().unwrap_or_default();
    let meanings = chunks
        .iter()
        .enumerate()
        .map(|(i, chunk)| JitenMeaning { glosses: match chunk {
            Value::String(text) => vec![text.clone()],
            other => strings(Some(other)),
        }, parts_of_speech: strings(pos.get(i)) })
        .filter(|m| !m.glosses.is_empty())
        .collect();
    let known_state = ints(value.get("knownState"));
    Some(JitenWord {
        word_id: value.get("wordId")?.as_i64()?,
        reading_index: value.get("readingIndex")?.as_i64()?,
        spelling: value.get("spelling").and_then(Value::as_str).unwrap_or_default().to_string(),
        reading: value.get("reading").and_then(Value::as_str).unwrap_or_default().to_string(),
        parts_of_speech: strings(value.get("partsOfSpeech")),
        meanings,
        // int.MaxValue means "no rank".
        frequency_rank: value.get("frequencyRank").and_then(Value::as_i64).filter(|r| *r > 0 && *r < i32::MAX as i64),
        known_state: if known_state.is_empty() { vec![0] } else { known_state },
        pitch_accents: ints(value.get("pitchAccents")),
        is_leech: value.get("isLeech").and_then(Value::as_bool).unwrap_or(false),
    })
}

pub fn token_from(value: &Value) -> Option<JitenToken> {
    let start = value.get("start")?.as_u64()? as u32;
    let end = value
        .get("end")
        .and_then(Value::as_u64)
        .map(|e| e as u32)
        .or_else(|| value.get("length").and_then(Value::as_u64).map(|l| start + l as u32))?;
    (end > start).then_some(())?;
    Some(JitenToken {
        word_id: value.get("wordId")?.as_i64()?,
        reading_index: value.get("readingIndex")?.as_i64()?,
        start,
        end,
        conjugations: strings(value.get("conjugations")),
    })
}

/// One parse answer split per line: each line's tokens and the cards they use.
pub fn split_parse(answer: &Value, count: usize) -> Vec<(Vec<JitenToken>, Vec<JitenWord>)> {
    let words: HashMap<(i64, i64), JitenWord> = answer
        .get("vocabulary")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(word_from).map(|w| ((w.word_id, w.reading_index), w)).collect())
        .unwrap_or_default();
    let lines = answer.get("tokens").and_then(Value::as_array).cloned().unwrap_or_default();
    (0..count)
        .map(|i| {
            let tokens: Vec<JitenToken> =
                lines.get(i).and_then(Value::as_array).map(|l| l.iter().filter_map(token_from).collect()).unwrap_or_default();
            let mut seen = HashSet::new();
            let used = tokens
                .iter()
                .filter(|t| seen.insert((t.word_id, t.reading_index)))
                .filter_map(|t| words.get(&(t.word_id, t.reading_index)).cloned())
                .collect();
            (tokens, used)
        })
        .collect()
}

fn version_from(value: &Value) -> Option<String> {
    match value {
        Value::String(v) => Some(v.clone()),
        Value::Object(map) => map
            .get("parseVersion")
            .or_else(|| map.get("version"))
            .or_else(|| map.values().find(|v| v.is_string() || v.is_number()))
            .map(|v| v.as_str().map(str::to_owned).unwrap_or_else(|| v.to_string())),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn hash(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn batches(texts: &[String]) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    let mut size = 0;
    for text in texts {
        let len = text.encode_utf16().count();
        let full = out.last().is_none_or(|b| b.len() >= PARSE_BATCH_LINES || size + len > PARSE_BATCH_CHARS);
        if full {
            out.push(Vec::new());
            size = 0;
        }
        out.last_mut().unwrap().push(text.clone());
        size += len;
    }
    out
}

// ── commands ───────────────────────────────────────────────────────────

fn fail(app: &AppHandle, error: JitenError) -> String {
    super::note_error(app, &error);
    error.to_string()
}

async fn active_client(app: &AppHandle) -> Result<JitenClient, String> {
    let settings = app.state::<AppState>().settings_snapshot().await;
    if !settings.jiten_reader {
        return Err("jiten-inactive".into());
    }
    super::client(app).await.ok_or_else(|| "jiten-inactive".into())
}

async fn current_version(app: &AppHandle, client: &JitenClient) -> Option<String> {
    let state = app.state::<AppState>();
    if let Some(version) = state.jiten.parse_version.lock().unwrap().clone() {
        return Some(version);
    }
    let version = client.reader_version().await.ok().as_ref().and_then(version_from)?;
    *state.jiten.parse_version.lock().unwrap() = Some(version.clone());
    Some(version)
}

pub async fn parse(app: &AppHandle, texts: Vec<String>) -> Result<JitenParse, String> {
    let client = active_client(app).await?;
    let state = app.state::<AppState>();
    let version = current_version(app, &client).await;

    let hashes: Vec<String> = texts.iter().map(|t| hash(t)).collect();
    let mut found: HashMap<String, (Vec<JitenToken>, Vec<JitenWord>)> = HashMap::new();
    let unique: Vec<String> = hashes.iter().cloned().collect::<HashSet<_>>().into_iter().collect();
    for (h, row_version, tokens, words) in state.db.jiten_cached_parses(&unique).unwrap_or_default() {
        if version.as_ref().is_some_and(|v| *v != row_version) {
            continue;
        }
        if let (Ok(tokens), Ok(words)) = (serde_json::from_str(&tokens), serde_json::from_str(&words)) {
            found.insert(h, (tokens, words));
        }
    }
    let cached: HashSet<String> = found.keys().cloned().collect();

    let mut missing: Vec<String> = Vec::new();
    let mut queued = HashSet::new();
    for (text, h) in texts.iter().zip(&hashes) {
        if text.trim().is_empty() {
            found.entry(h.clone()).or_default();
        } else if !found.contains_key(h) && queued.insert(h.clone()) {
            missing.push(text.clone());
        }
    }

    let now = Instant::now();
    for batch in batches(&missing) {
        let answer = client.parse(&batch).await.map_err(|e| fail(app, e))?;
        let answer_version = answer.get("parseVersion").and_then(version_from).or_else(|| version.clone()).unwrap_or_default();
        if !answer_version.is_empty() {
            *state.jiten.parse_version.lock().unwrap() = Some(answer_version.clone());
        }
        let mut rows = Vec::new();
        {
            let mut states = state.jiten.states.lock().unwrap();
            for (text, (tokens, words)) in batch.iter().zip(split_parse(&answer, batch.len())) {
                for word in &words {
                    states.insert((word.word_id, word.reading_index), (word.known_state.clone(), now));
                }
                let h = hash(text);
                rows.push((
                    h.clone(),
                    answer_version.clone(),
                    serde_json::to_string(&tokens).unwrap_or_default(),
                    serde_json::to_string(&words).unwrap_or_default(),
                ));
                found.insert(h, (tokens, words));
            }
        }
        let _ = state.db.jiten_store_parses(&rows);
    }

    // Words from the cache whose state is old: ask Jiten again.
    let stale: Vec<(i64, i64)> = {
        let states = state.jiten.states.lock().unwrap();
        let mut seen = HashSet::new();
        cached
            .iter()
            .filter_map(|h| found.get(h))
            .flat_map(|(_, words)| words.iter().map(|w| (w.word_id, w.reading_index)))
            .filter(|key| seen.insert(*key))
            .filter(|key| states.get(key).is_none_or(|(_, at)| at.elapsed() > STATE_FRESH))
            .collect()
    };
    for chunk in stale.chunks(LOOKUP_BATCH) {
        match client.lookup_vocabulary(chunk).await {
            Ok(answer) => {
                remember_states(app, chunk, &answer);
            }
            Err(error) => {
                // Stale colours are better than none: carry on with the cache.
                super::note_error(app, &error);
                break;
            }
        }
    }

    let states = state.jiten.states.lock().unwrap();
    let mut words: HashMap<(i64, i64), JitenWord> = HashMap::new();
    let lines = hashes
        .iter()
        .map(|h| {
            let (tokens, line_words) = found.get(h).cloned().unwrap_or_default();
            for mut word in line_words {
                if let Some((known, _)) = states.get(&(word.word_id, word.reading_index)) {
                    word.known_state = known.clone();
                }
                words.entry((word.word_id, word.reading_index)).or_insert(word);
            }
            tokens
        })
        .collect();
    Ok(JitenParse { lines, words: words.into_values().collect() })
}

fn remember_states(app: &AppHandle, keys: &[(i64, i64)], answer: &Value) -> Vec<Vec<i64>> {
    let result = answer.get("result").and_then(Value::as_array).cloned().unwrap_or_default();
    let now = Instant::now();
    let state = app.state::<AppState>();
    let mut states = state.jiten.states.lock().unwrap();
    keys.iter()
        .enumerate()
        .map(|(i, key)| {
            let known = ints(result.get(i));
            let known = if known.is_empty() { vec![0] } else { known };
            states.insert(*key, (known.clone(), now));
            known
        })
        .collect()
}

pub async fn word_action(
    app: &AppHandle,
    word_id: i64,
    reading_index: i64,
    action: JitenAction,
    sentence: Option<String>,
    content_id: Option<String>,
) -> Result<JitenWordState, String> {
    let client = active_client(app).await?;
    // The work's title, as the word's source in the study deck.
    let source = content_id
        .filter(|id| !id.is_empty())
        .and_then(|id| app.state::<AppState>().db.get_text_state(&id).media_title);
    match action {
        JitenAction::Review { rating } => {
            client.review(word_id, reading_index, rating.clamp(1, 4)).await.map_err(|e| fail(app, e))?
        }
        JitenAction::NeverForget { remove } => client
            .set_vocabulary_state(word_id, reading_index, &state_change("neverForget", remove))
            .await
            .map_err(|e| fail(app, e))?,
        JitenAction::Blacklist { remove } => client
            .set_vocabulary_state(word_id, reading_index, &state_change("blacklist", remove))
            .await
            .map_err(|e| fail(app, e))?,
        JitenAction::AddToDeck => {
            let deck = app
                .state::<AppState>()
                .settings_snapshot()
                .await
                .jiten_study_deck_id
                .ok_or_else(|| "jiten-no-deck".to_string())?;
            client
                .add_deck_word(deck, word_id, reading_index, sentence.as_deref(), source.as_deref())
                .await
                .map_err(|e| fail(app, e))?
        }
    }
    let keys = [(word_id, reading_index)];
    let answer = client.lookup_vocabulary(&keys).await.map_err(|e| fail(app, e))?;
    let known_state = remember_states(app, &keys, &answer).pop().unwrap_or_else(|| vec![0]);
    let changed = JitenWordState { word_id, reading_index, known_state };
    let _ = app.emit(super::EVT_WORD_STATE, &changed);
    Ok(changed)
}

pub async fn study_decks(app: &AppHandle) -> Result<Vec<JitenStudyDeck>, String> {
    let client = super::client(app).await.ok_or_else(|| "jiten-inactive".to_string())?;
    let answer = client.study_decks().await.map_err(|e| fail(app, e))?;
    Ok(decks_from(&answer))
}

/// Only static word lists (`deckType` 2) take words one by one.
pub fn decks_from(answer: &Value) -> Vec<JitenStudyDeck> {
    answer
        .as_array()
        .map(|list| {
            list.iter()
                .filter(|d| d.get("deckType").and_then(Value::as_i64).is_none_or(|t| t == 2))
                .filter_map(|d| {
                    Some(JitenStudyDeck {
                        id: d.get("userStudyDeckId").or_else(|| d.get("id"))?.as_i64()?,
                        name: d.get("name").and_then(Value::as_str).unwrap_or_default().to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn flags_are_set_and_removed_with_jitens_names() {
        assert_eq!(state_change("neverForget", false), "neverForget-add");
        assert_eq!(state_change("blacklist", true), "blacklist-remove");
        let action: JitenAction = serde_json::from_value(json!({ "kind": "never_forget" })).unwrap();
        assert!(matches!(action, JitenAction::NeverForget { remove: false }));
    }

    fn answer() -> Value {
        json!({
            "tokens": [
                [
                    { "wordId": 1, "readingIndex": 0, "start": 0, "end": 2, "length": 2, "conjugations": ["past"] },
                    { "wordId": 2, "readingIndex": 1, "start": 2, "length": 1 },
                ],
                [],
            ],
            "vocabulary": [
                {
                    "wordId": 1, "readingIndex": 0, "spelling": "食べ", "reading": "たべ",
                    "partsOfSpeech": "v1, vt", "meaningsChunks": [["to eat"], ["to live on"]],
                    "meaningsPartOfSpeech": [["v1"], []], "frequencyRank": 300,
                    "knownState": [2], "pitchAccents": [2],
                },
                { "wordId": 2, "readingIndex": 1, "spelling": "た", "frequencyRank": 2147483647, "pitchAccents": null },
            ],
            "parseVersion": "42",
        })
    }

    #[test]
    fn splits_a_parse_per_line() {
        let lines = split_parse(&answer(), 2);
        let (tokens, words) = &lines[0];
        assert_eq!(tokens.len(), 2);
        assert_eq!(tokens[1].end, 3);
        assert_eq!(tokens[0].conjugations, vec!["past"]);
        assert_eq!(words.len(), 2);
        assert_eq!(words[0].parts_of_speech, vec!["v1", "vt"]);
        assert_eq!(words[0].meanings[1].glosses, vec!["to live on"]);
        assert_eq!(words[0].known_state, vec![2]);
        assert_eq!(words[1].frequency_rank, None);
        assert_eq!(words[1].known_state, vec![0]);
        assert!(lines[1].0.is_empty() && lines[1].1.is_empty());
    }

    #[test]
    fn batches_stay_under_the_limit() {
        let long = "あ".repeat(50_000);
        let texts = vec![long.clone(), long.clone(), "い".into()];
        let out = batches(&texts);
        assert_eq!(out.len(), 2);
        assert_eq!(out[1].len(), 2);
    }

    #[test]
    fn reads_the_version_in_any_shape() {
        assert_eq!(version_from(&json!("abc")), Some("abc".into()));
        assert_eq!(version_from(&json!({ "parseVersion": "v2" })), Some("v2".into()));
        assert_eq!(version_from(&json!({ "version": 3 })), Some("3".into()));
    }

    #[test]
    fn only_word_lists_take_words() {
        let decks = decks_from(&json!([
            { "userStudyDeckId": 1, "name": "Media", "deckType": 0 },
            { "userStudyDeckId": 2, "name": "Mined", "deckType": 2 },
        ]));
        assert_eq!(decks.len(), 1);
        assert_eq!(decks[0].name, "Mined");
    }
}
