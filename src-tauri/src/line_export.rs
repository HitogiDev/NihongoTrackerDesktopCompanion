//! Every hooked line read, written out for other tools: exSTATic's CSV
//! (`uuid,given_identifier,name,line,time`, what its importer reads) or JSON.

use serde::Serialize;

/// One stored line with the work it belongs to, as the export query reads it.
#[derive(Debug, Clone, Serialize)]
pub struct ExportLine {
    pub content_id: String,
    /// The executable in the library, when the work has one.
    pub exe: Option<String>,
    pub title: Option<String>,
    pub text: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Exstatic,
    Json,
}

impl Format {
    /// From the extension the save dialog gave; anything else is refused.
    pub fn for_path(path: &std::path::Path) -> Option<Self> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "csv" => Some(Self::Exstatic),
            "json" => Some(Self::Json),
            _ => None,
        }
    }
}

/// exSTATic keys its statistics by a uuid per work, not per line.
const NAMESPACE: uuid::Uuid = uuid::Uuid::from_u128(0x5c0f_2a51_6e8d_4b7a_9d3e_1f40_8a6c_2b19);

pub fn work_uuid(content_id: &str) -> String {
    uuid::Uuid::new_v5(&NAMESPACE, content_id.as_bytes()).to_string()
}

/// Seconds since the epoch with their fraction, as exSTATic stores `time`.
fn epoch_seconds(created_at: &str) -> Option<f64> {
    let at = chrono::DateTime::parse_from_rfc3339(created_at).ok()?;
    Some(at.timestamp_millis() as f64 / 1000.0)
}

/// One CSV field: quoted when it holds a comma, a quote or a line break, its quotes doubled.
fn csv_field(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

pub fn csv_row(fields: &[&str]) -> String {
    let mut row = fields.iter().map(|field| csv_field(field)).collect::<Vec<_>>().join(",");
    row.push_str("\r\n");
    row
}

pub fn render(lines: &[ExportLine], format: Format) -> String {
    match format {
        Format::Exstatic => {
            let mut out = csv_row(&["uuid", "given_identifier", "name", "line", "time"]);
            for line in lines {
                let Some(time) = epoch_seconds(&line.created_at) else { continue };
                let uuid = work_uuid(&line.content_id);
                let identifier = line.exe.as_deref().unwrap_or(&line.content_id);
                let name = line.title.as_deref().unwrap_or(identifier);
                out.push_str(&csv_row(&[&uuid, identifier, name, &line.text, &time.to_string()]));
            }
            out
        }
        Format::Json => serde_json::to_string_pretty(lines).unwrap_or_else(|_| "[]".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> ExportLine {
        ExportLine {
            content_id: "v17".into(),
            exe: Some("game.exe".into()),
            title: Some("Ever17, \"the out of infinity\"".into()),
            text: text.into(),
            created_at: "2026-12-09T10:00:00.250+00:00".into(),
        }
    }

    #[test]
    fn quotes_only_what_needs_it() {
        assert_eq!(csv_row(&["a", "b,c", "say \"hi\"", "x\ny"]), "a,\"b,c\",\"say \"\"hi\"\"\",\"x\ny\"\r\n");
    }

    #[test]
    fn writes_exstatic_columns() {
        let out = render(&[line("「こんにちは」")], Format::Exstatic);
        let mut rows = out.split("\r\n");
        assert_eq!(rows.next(), Some("uuid,given_identifier,name,line,time"));
        let row = rows.next().unwrap();
        assert!(row.starts_with(&format!("{},game.exe,\"Ever17, \"\"the out of infinity\"\"\",「こんにちは」,", work_uuid("v17"))));
        assert!(row.ends_with(",1796810400.25"), "{row}");
    }

    #[test]
    fn falls_back_to_the_content_id() {
        let mut bare = line("あ");
        bare.exe = None;
        bare.title = None;
        let out = render(&[bare], Format::Exstatic);
        assert!(out.lines().nth(1).unwrap().contains(",v17,v17,あ,"));
    }

    #[test]
    fn the_uuid_is_per_work() {
        assert_eq!(work_uuid("v17"), work_uuid("v17"));
        assert_ne!(work_uuid("v17"), work_uuid("v18"));
    }

    #[test]
    fn picks_the_format_from_the_extension() {
        assert_eq!(Format::for_path("a.CSV".as_ref()), Some(Format::Exstatic));
        assert_eq!(Format::for_path("a.json".as_ref()), Some(Format::Json));
        assert_eq!(Format::for_path("a.exe".as_ref()), None);
    }
}
