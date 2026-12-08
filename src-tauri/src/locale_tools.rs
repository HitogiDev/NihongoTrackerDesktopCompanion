//! Finding Locale Emulator and NTLEA on the computer, and installing
//! Locale Emulator on request.
//!
//! The installer does not ship either tool. Both inject a DLL into the game,
//! and antivirus programs often flag that, so only users who ask take the
//! risk. Locale Emulator (LGPL-3.0, archived since 2022) comes from its
//! official release, pinned by size and SHA-256. NTLEA has no license, so it
//! is only detected, never downloaded.

use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use sha2::{Digest, Sha256};

pub const LE_URL: &str =
    "https://github.com/xupefei/Locale-Emulator/releases/download/v2.5.0.1/Locale.Emulator.2.5.0.1.zip";
pub const LE_SIZE: usize = 154_135;
pub const LE_SHA256: &str = "808ff584426d52cc775ad6406da00622f454be95bd4c8fbca42eef4b7235ad5c";
pub const LE_EXE: &str = "LEProc.exe";
pub const NTLEA_EXE: &str = "ntleas.exe";

/// Files of the release that are not copied. The updater asks a server of an
/// archived project, and the installer adds a shell extension that Play does
/// not need.
const SKIPPED: [&str; 2] = ["LEUpdater.exe", "LEInstaller.exe"];
/// Directories read per folder during detection, so a large folder cannot
/// slow the search down.
const MAX_ENTRIES: usize = 400;

/// The locale tools found on the computer.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct LocaleTools {
    pub locale_emulator: Option<String>,
    pub ntlea: Option<String>,
}

/// Looks for the two tools in each root, its subfolders, and their
/// subfolders. The first root that has a tool wins.
pub fn detect(roots: &[PathBuf]) -> LocaleTools {
    let mut found = LocaleTools::default();
    for root in roots {
        for dir in folders(root) {
            if found.locale_emulator.is_none() {
                found.locale_emulator = exe_in(&dir, LE_EXE);
            }
            if found.ntlea.is_none() {
                found.ntlea = exe_in(&dir, NTLEA_EXE);
            }
            if found.locale_emulator.is_some() && found.ntlea.is_some() {
                return found;
            }
        }
    }
    found
}

/// The root, then its subfolders, then theirs (breadth first).
fn folders(root: &Path) -> Vec<PathBuf> {
    let mut all = vec![root.to_path_buf()];
    let mut level = vec![root.to_path_buf()];
    for _ in 0..2 {
        let next: Vec<PathBuf> = level.iter().flat_map(|dir| subfolders(dir)).collect();
        all.extend(next.iter().cloned());
        level = next;
    }
    all
}

fn subfolders(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries
        .flatten()
        .take(MAX_ENTRIES)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect()
}

/// The file named `name` in `dir`, matched without case as Windows does.
fn exe_in(dir: &Path, name: &str) -> Option<String> {
    let entries = std::fs::read_dir(dir).ok()?;
    entries
        .flatten()
        .take(MAX_ENTRIES)
        .find(|entry| entry.file_name().to_string_lossy().eq_ignore_ascii_case(name) && entry.path().is_file())
        .map(|entry| entry.path().to_string_lossy().to_string())
}

/// The usual places for the two tools on Windows. `own` (the folder where
/// the app installs Locale Emulator) comes first.
pub fn default_roots(own: &Path) -> Vec<PathBuf> {
    let mut roots = vec![own.to_path_buf()];
    let env = |key: &str| std::env::var_os(key).map(PathBuf::from);
    roots.extend(env("ProgramFiles"));
    roots.extend(env("ProgramFiles(x86)"));
    roots.extend(env("LOCALAPPDATA").map(|dir| dir.join("Programs")));
    if let Some(home) = env("USERPROFILE") {
        roots.extend(["Downloads", "Desktop", "Documents"].map(|name| home.join(name)));
    }
    roots.push(PathBuf::from(r"C:\Tools"));
    roots.retain(|root| root.is_dir());
    roots
}

/// Errors are i18n keys under `settings:`.
pub fn verify(bytes: &[u8]) -> Result<(), &'static str> {
    if bytes.len() != LE_SIZE {
        return Err("vn.tools.errors.checksum");
    }
    let digest = Sha256::digest(bytes);
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    if hex != LE_SHA256 {
        return Err("vn.tools.errors.checksum");
    }
    Ok(())
}

/// Writes the release into `dest`, replacing an older copy, and returns the
/// path of `LEProc.exe`. Entries that leave the folder are refused.
pub fn extract(bytes: &[u8], dest: &Path) -> Result<PathBuf, &'static str> {
    let disk = |_| "vn.tools.errors.disk";
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| "vn.tools.errors.checksum")?;
    let staging = dest.with_extension("part");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(disk)?;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|_| "vn.tools.errors.checksum")?;
        let relative = entry.enclosed_name().ok_or("vn.tools.errors.checksum")?;
        if relative.file_name().is_some_and(|name| SKIPPED.iter().any(|skip| name.eq_ignore_ascii_case(skip))) {
            continue;
        }
        let target = staging.join(&relative);
        if entry.is_dir() {
            std::fs::create_dir_all(&target).map_err(disk)?;
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(disk)?;
        }
        let mut data = Vec::with_capacity(entry.size() as usize);
        entry.read_to_end(&mut data).map_err(|_| "vn.tools.errors.checksum")?;
        std::fs::write(&target, data).map_err(disk)?;
    }
    if !staging.join(LE_EXE).is_file() {
        let _ = std::fs::remove_dir_all(&staging);
        return Err("vn.tools.errors.checksum");
    }
    let _ = std::fs::remove_dir_all(dest);
    std::fs::rename(&staging, dest).map_err(disk)?;
    Ok(dest.join(LE_EXE))
}

/// Downloads the pinned release. A file that is not the pinned one is
/// refused before anything is written.
pub async fn download() -> Result<Vec<u8>, &'static str> {
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(120))
        .user_agent(concat!("NihongoTrackerCompanion/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|_| "vn.tools.errors.offline")?;
    let response = client.get(LE_URL).send().await.map_err(|_| "vn.tools.errors.offline")?;
    if !response.status().is_success() {
        return Err("vn.tools.errors.offline");
    }
    if response.content_length().is_some_and(|length| length as usize != LE_SIZE) {
        return Err("vn.tools.errors.checksum");
    }
    let bytes = response.bytes().await.map_err(|_| "vn.tools.errors.offline")?;
    verify(&bytes)?;
    Ok(bytes.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ntdc-tools-{name}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        for (name, data) in files {
            writer.start_file(*name, options).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn detection_finds_both_tools_two_levels_down_without_case() {
        let root = temp("detect");
        std::fs::create_dir_all(root.join("Locale Emulator")).unwrap();
        std::fs::write(root.join("Locale Emulator").join("leproc.EXE"), b"").unwrap();
        std::fs::create_dir_all(root.join("jp").join("ntlea_x86")).unwrap();
        std::fs::write(root.join("jp").join("ntlea_x86").join(NTLEA_EXE), b"").unwrap();

        let found = detect(&[root.join("missing"), root.clone()]);
        assert!(found.locale_emulator.unwrap().ends_with("leproc.EXE"));
        assert!(found.ntlea.unwrap().ends_with(NTLEA_EXE));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn detection_stops_at_two_levels_and_ignores_folders_named_like_the_tool() {
        let root = temp("deep");
        let deep = root.join("a").join("b").join("c");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join(LE_EXE), b"").unwrap();
        std::fs::create_dir_all(root.join(NTLEA_EXE)).unwrap();
        assert_eq!(detect(std::slice::from_ref(&root)), LocaleTools::default());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn only_the_pinned_release_passes() {
        assert_eq!(verify(b"short"), Err("vn.tools.errors.checksum"));
        assert_eq!(verify(&vec![0u8; LE_SIZE]), Err("vn.tools.errors.checksum"));
    }

    #[test]
    fn extraction_skips_the_updater_and_replaces_an_old_copy() {
        let root = temp("extract");
        let dest = root.join("locale-emulator");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join("old.txt"), b"old").unwrap();
        let bytes = zip_of(&[(LE_EXE, b"exe"), ("LEUpdater.exe", b"up"), ("Lang/es.xml", b"es")]);

        let exe = extract(&bytes, &dest).unwrap();
        assert_eq!(exe, dest.join(LE_EXE));
        assert!(dest.join("Lang").join("es.xml").is_file());
        assert!(!dest.join("LEUpdater.exe").exists());
        assert!(!dest.join("old.txt").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn extraction_refuses_paths_outside_the_folder_and_releases_without_the_tool() {
        let root = temp("slip");
        let dest = root.join("locale-emulator");
        assert!(extract(&zip_of(&[("../evil.exe", b"x"), (LE_EXE, b"exe")]), &dest).is_err());
        assert!(!root.join("evil.exe").exists());
        assert!(extract(&zip_of(&[("readme.txt", b"x")]), &dest).is_err());
        assert!(!dest.exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Run with `LE_ZIP=<path of the release zip> cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn the_real_release_verifies_and_extracts() {
        let path = std::env::var("LE_ZIP").expect("LE_ZIP");
        let bytes = std::fs::read(path).unwrap();
        verify(&bytes).unwrap();
        let root = temp("real");
        let exe = extract(&bytes, &root.join("locale-emulator")).unwrap();
        assert!(exe.is_file());
        assert!(exe.with_file_name("LocaleEmulator.dll").is_file());
        assert!(!exe.with_file_name("LEInstaller.exe").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
