//! What a bug report needs: the app's own log (kept in memory and in
//! `companion.log`) and a summary of the system and the app's state, with
//! anything private taken out before it leaves this module.

use std::collections::VecDeque;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use once_cell::sync::Lazy;
use regex::Regex;
use tauri::{AppHandle, Manager};

const RING: usize = 300;
const FILE_LIMIT: u64 = 1024 * 1024;
const REPORT_LINES: usize = 50;

static LOGGER: Logger = Logger;
static RECENT: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
static FILE: OnceLock<PathBuf> = OnceLock::new();

struct Logger;

impl log::Log for Logger {
    fn enabled(&self, meta: &log::Metadata) -> bool {
        // Our own crate down to info; other crates only when something goes wrong.
        let ours = meta.target().starts_with(env!("CARGO_CRATE_NAME"));
        meta.level() <= if ours { log::Level::Info } else { log::Level::Warn }
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let line = redact(&format!(
            "{} {:<5} {}: {}",
            chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S%.3fZ"),
            record.level(),
            record.target(),
            record.args()
        ));
        if cfg!(debug_assertions) {
            eprintln!("{line}");
        }
        if let Some(path) = FILE.get() {
            append(path, &line);
        }
        let mut recent = RECENT.lock().unwrap_or_else(|poison| poison.into_inner());
        if recent.len() == RING {
            recent.pop_front();
        }
        recent.push_back(line);
    }

    fn flush(&self) {}
}

/// Installs the logger. Lines go to memory from now on, and to the file once
/// [`set_log_dir`] knows where it lives.
pub fn install() {
    if log::set_logger(&LOGGER).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
}

pub fn set_log_dir(dir: PathBuf) {
    let _ = std::fs::create_dir_all(&dir);
    let _ = FILE.set(dir.join("companion.log"));
}

fn append(path: &PathBuf, line: &str) {
    // One old file is kept: the log never grows past twice the limit.
    if std::fs::metadata(path).is_ok_and(|meta| meta.len() > FILE_LIMIT) {
        let _ = std::fs::rename(path, path.with_extension("old.log"));
    }
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{line}");
    }
}

fn recent(limit: usize) -> Vec<String> {
    let recent = RECENT.lock().unwrap_or_else(|poison| poison.into_inner());
    recent.iter().skip(recent.len().saturating_sub(limit)).cloned().collect()
}

static SECRETS: Lazy<Vec<(Regex, &'static str)>> = Lazy::new(|| {
    [
        // Header-like pairs: `x-api-key: …`, `"api_key":"…"`, `token=…`.
        (r#"(?i)((?:x-api-key|api[_-]?key|apikey|token|secret|password|passwd|authorization|cookie)["']?\s*[:=]\s*["']?)(?:bearer\s+|basic\s+|apikey\s+)?[^\s"',;&]+"#, "${1}[redacted]"),
        (r"(?i)\b(bearer|basic)\s+[A-Za-z0-9._~+/=-]{8,}", "${1} [redacted]"),
        (r"\beyJ[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]{5,}", "[jwt]"),
        // Credentials inside a URL, and its query (where keys travel).
        (r"(?i)(\b[a-z][a-z0-9+.-]*://)[^/\s:@]+:[^/\s@]+@", "${1}[redacted]@"),
        (r"(\b[a-z][a-z0-9+.-]*://[^\s?#]+)\?[^\s#]+", "${1}?[redacted]"),
        (r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}", "[email]"),
        (r"(?i)([a-z]:[\\/]+users[\\/]+)[^\\/\s]+", "${1}[user]"),
        (r"(/(?:home|Users)/)[^/\s]+", "${1}[user]"),
    ]
    .into_iter()
    .map(|(pattern, with)| (Regex::new(pattern).expect("valid pattern"), with))
    .collect()
});

/// Long opaque strings: the keys of any service. Hex alone is a file hash and stays.
static OPAQUE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[A-Za-z0-9_-]{32,}").expect("valid pattern"));

/// Takes keys, tokens, credentials, emails and the user's name in paths out of a text.
pub fn redact(text: &str) -> String {
    let mut out = text.to_string();
    for (pattern, with) in SECRETS.iter() {
        out = pattern.replace_all(&out, *with).into_owned();
    }
    OPAQUE
        .replace_all(&out, |caps: &regex::Captures| {
            let token = &caps[0];
            let mixed = token.chars().any(|c| c.is_ascii_digit()) && token.chars().any(|c| c.is_ascii_alphabetic());
            let hex = token.chars().all(|c| c.is_ascii_hexdigit());
            if mixed && !hex { "[redacted]".to_string() } else { token.to_string() }
        })
        .into_owned()
}

/// Settings fields whose text is safe to show as it is. Every other text field
/// only says whether it is set: paths, URLs, names and keys stay home.
const SAFE_STRINGS: &[&str] = &[
    "theme", "language", "manga_ocr_engine", "manga_ocr_variant", "manga_ext_mode",
    "discord_mode", "placement", "appearance",
];

/// The settings as a report shows them: switches and numbers as they are, text
/// only as "set" or "empty" (except [`SAFE_STRINGS`]), lists as their length.
pub fn settings_summary(value: &serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    fn walk(key: &str, value: &Value) -> Value {
        match value {
            Value::String(text) if SAFE_STRINGS.contains(&key) => Value::String(redact(text)),
            Value::String(text) => Value::String(if text.trim().is_empty() { "empty" } else { "set" }.into()),
            Value::Array(items) => Value::String(format!("{} items", items.len())),
            Value::Object(map) => Value::Object(
                map.iter()
                    .filter(|(name, _)| !is_secret_name(name))
                    .map(|(name, inner)| (name.clone(), walk(name, inner)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }
    walk("", value)
}

fn is_secret_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ["key", "token", "secret", "password", "auth", "cookie"].iter().any(|word| name.contains(word))
}

/// The report, in Markdown, ready to paste into an issue.
pub async fn report(app: &AppHandle) -> String {
    use std::fmt::Write as _;
    let state = app.state::<crate::state::AppState>();
    let settings = state.settings_snapshot().await;
    let mut out = String::new();

    let _ = writeln!(out, "## NihongoTracker Companion {}\n", app.package_info().version);
    let mut system = sysinfo::System::new();
    system.refresh_memory();
    system.refresh_cpu_all();
    let _ = writeln!(out, "- OS: {} ({})", sysinfo::System::long_os_version().unwrap_or_default(), std::env::consts::ARCH);
    let cpu = system.cpus().first().map(|cpu| cpu.brand().trim().to_string()).unwrap_or_default();
    let _ = writeln!(out, "- CPU: {cpu} × {}", system.cpus().len());
    let _ = writeln!(out, "- RAM: {} MB", system.total_memory() / (1024 * 1024));
    if let Some(window) = app.get_webview_window("main") {
        if let Ok(monitors) = window.available_monitors() {
            for monitor in monitors {
                let size = monitor.size();
                let _ = writeln!(out, "- Monitor: {}×{} @ {}", size.width, size.height, monitor.scale_factor());
            }
        }
    }

    let json = |value: serde_json::Value| redact(&serde_json::to_string_pretty(&value).unwrap_or_default());
    let section = |out: &mut String, title: &str, body: String| {
        let _ = writeln!(out, "\n### {title}\n\n```json\n{body}\n```");
    };
    section(&mut out, "Platform", json(serde_json::to_value(crate::platform::capabilities()).unwrap_or_default()));
    section(&mut out, "Native hook", json(serde_json::to_value(state.game_hook.status()).unwrap_or_default()));
    if let Some(ocr) = state.manga.ocr() {
        section(&mut out, "OCR", json(serde_json::to_value(ocr.status(settings.manga_ocr_engine, settings.manga_ocr_variant)).unwrap_or_default()));
    }
    section(&mut out, "Jiten", json(serde_json::to_value(crate::jiten::status(app, &settings)).unwrap_or_default()));
    section(&mut out, "Settings", json(settings_summary(&serde_json::to_value(&settings).unwrap_or_default())));

    let _ = writeln!(out, "\n### Log\n\n```\n{}\n```", recent(REPORT_LINES).join("\n"));
    out
}

/// The report and the whole log file, zipped at `path`.
pub fn save_bundle(report: &str, path: &std::path::Path) -> std::io::Result<()> {
    use zip::write::SimpleFileOptions;
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path)?);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    zip.start_file("report.md", options)?;
    zip.write_all(report.as_bytes())?;
    if let Some(log) = FILE.get() {
        for file in [log.with_extension("old.log"), log.clone()] {
            if let Ok(text) = std::fs::read_to_string(&file) {
                let name = file.file_name().and_then(|n| n.to_str()).unwrap_or("companion.log").to_string();
                zip.start_file(name, options)?;
                // Already redacted line by line; again, in case an older version wrote it.
                zip.write_all(redact(&text).as_bytes())?;
            }
        }
    }
    zip.finish()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_keys_tokens_and_people() {
        let cases = [
            ("x-api-key: ntk_live_9f8e7d6c5b4a", "x-api-key: [redacted]"),
            (r#"{"api_key":"abc123def456"}"#, r#"{"api_key":"[redacted]"}"#),
            ("Authorization: Bearer abcdefgh12345678", "Authorization: [redacted]"),
            ("sent Bearer abcdefgh12345678 ok", "sent Bearer [redacted] ok"),
            ("https://user:pw@dav.example.com/x", "https://[redacted]@dav.example.com/x"),
            ("GET https://api.jiten.moe/api/x?key=abc&q=1 failed", "GET https://api.jiten.moe/api/x?[redacted] failed"),
            ("mail me@example.com", "mail [email]"),
            (r"C:\Users\eliam\AppData\x.log", r"C:\Users\[user]\AppData\x.log"),
            ("/home/alice/.local/share", "/home/[user]/.local/share"),
            ("token A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7", "token [redacted]"),
            ("opaque A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7 end", "opaque [redacted] end"),
        ];
        for (input, expected) in cases {
            assert_eq!(redact(input), expected, "{input}");
        }
    }

    #[test]
    fn keeps_what_helps_debugging() {
        for keep in [
            "native hook phase Active for pid 1234",
            "sha256 9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
            "https://api.jiten.moe/api/reader/parse returned 500",
        ] {
            assert_eq!(redact(keep), keep);
        }
    }

    #[test]
    fn the_settings_never_carry_a_secret() {
        let mut settings = crate::config::Settings::default();
        settings.api_key = Some("ntk_supersecret_1".into());
        settings.anki_api_key = "anki_supersecret_2".into();
        settings.api_base_url = "https://user:supersecret_3@example.com".into();
        let summary = settings_summary(&serde_json::to_value(&settings).unwrap()).to_string();
        assert!(!summary.contains("supersecret"), "{summary}");
        assert!(!summary.contains("api_key"));
        assert!(summary.contains("\"language\""));
    }
}
