//! Optional LunaHook bridge for registered games: Windows, and Windows games
//! under Wine or Proton on Linux (the helper runs inside the game's prefix).
//!
//! The process injector is a separate helper executable so remote-process APIs
//! and the injected hook engine stay out of the Tauri process. The helper emits
//! length-safe, base64-framed UTF-8 records on stdout; every captured line then
//! reuses the normal texthooker ingestion path.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tauri::AppHandle;

use crate::state::{NativeGameHookPhase, NativeGameHookStatus, NativeHookCandidate};

#[derive(Debug, Clone)]
pub struct GameHookTarget {
    pub content_id: String,
    pub exe: String,
    pub pid: u32,
    pub image_path: Option<PathBuf>,
    pub selected_hook_code: Option<String>,
}

#[derive(Clone, Default)]
pub struct NativeGameHookManager {
    inner: Arc<Mutex<Inner>>,
}

#[derive(Default)]
struct Inner {
    status: NativeGameHookStatus,
    failed_pid: Option<u32>,
    retry_after: Option<Instant>,
    generation: u64,
    websocket_session: Option<(String, u32)>,
    #[cfg(any(windows, target_os = "linux"))]
    active: Option<ActiveHook>,
    #[cfg(any(windows, target_os = "linux"))]
    picker: Picker,
}

/// What the threads said while no hook is chosen, so the screen can decide
/// (`hook_pick`). Belongs to one helper run (`generation`).
#[cfg(any(windows, target_os = "linux"))]
#[derive(Default)]
struct Picker {
    generation: u64,
    recent: std::collections::HashMap<String, Recent>,
    tried_at: Option<Instant>,
    busy: bool,
}

#[cfg(any(windows, target_os = "linux"))]
struct Recent {
    text: String,
    at: Instant,
    /// When each of its last lines came, for `bursty`.
    arrivals: std::collections::VecDeque<Instant>,
}

/// Lines a thread said this recently count as what is on screen now.
#[cfg(any(windows, target_os = "linux"))]
const PICK_FRESH: Duration = Duration::from_secs(3);
/// At most one capture and OCR this often.
#[cfg(any(windows, target_os = "linux"))]
const PICK_EVERY: Duration = Duration::from_secs(2);
/// More lines than this within `PICK_FRESH` is not dialogue being read.
#[cfg(any(windows, target_os = "linux"))]
const PICK_BURST: usize = 4;

#[cfg(any(windows, target_os = "linux"))]
struct ActiveHook {
    pid: u32,
    content_id: String,
    child: std::process::Child,
    stdin: Option<std::process::ChildStdin>,
}

impl NativeGameHookManager {
    pub fn status(&self) -> NativeGameHookStatus {
        let inner = lock(&self.inner);
        let mut status = inner.status.clone();
        status.websocket_selected = inner.uses_websocket();
        status
    }

    pub fn set_websocket(&self, content_id: &str, enabled: bool) {
        let mut inner = lock(&self.inner);
        if inner.status.content_id.as_deref() == Some(content_id) {
            inner.websocket_session = if enabled {
                inner.status.pid.map(|pid| (content_id.to_string(), pid))
            } else { None };
        }
    }

    #[cfg(any(windows, target_os = "linux"))]
    pub fn reconcile(&self, app: &AppHandle, target: Option<GameHookTarget>) {
        use std::io::BufReader;
        use std::process::Stdio;

        let mut inner = lock(&self.inner);
        inner.clear_source_if_changed(target.as_ref());
        let target_pid = target.as_ref().map(|entry| entry.pid);

        if let Some(active) = inner.active.as_mut() {
            if Some(active.pid) == target_pid
                && target.as_ref().is_some_and(|target| target.content_id == active.content_id)
            {
                let pid = active.pid;
                match active.child.try_wait() {
                    Ok(None) => return,
                    Ok(Some(exit)) => {
                        inner.active.take();
                        inner.failed_pid = Some(pid);
                        inner.retry_after = Some(Instant::now() + Duration::from_secs(10));
                        inner.status = NativeGameHookStatus {
                            content_id: target.as_ref().map(|entry| entry.content_id.clone()),
                            phase: NativeGameHookPhase::Error,
                            exe: target.as_ref().map(|entry| entry.exe.clone()),
                            pid: Some(pid),
                            message: inner.status.message.clone().or_else(|| {
                                Some(format!(
                                    "Native hook helper exited unexpectedly (code {}).",
                                    exit.code()
                                        .map(|code| code.to_string())
                                        .unwrap_or_else(|| "unknown".into())
                                ))
                            }),
                            hooks: inner.status.hooks.clone(),
                            selected_hook_code: inner.status.selected_hook_code.clone(),
                            websocket_selected: false,
                        };
                        return;
                    }
                    Err(error) => {
                        inner.active.take();
                        inner.failed_pid = Some(pid);
                        inner.retry_after = Some(Instant::now() + Duration::from_secs(10));
                        inner.status = NativeGameHookStatus {
                            content_id: target.as_ref().map(|entry| entry.content_id.clone()),
                            phase: NativeGameHookPhase::Error,
                            exe: target.as_ref().map(|entry| entry.exe.clone()),
                            pid: Some(pid),
                            message: Some(format!("Could not check native hook helper: {error}")),
                            hooks: inner.status.hooks.clone(),
                            selected_hook_code: inner.status.selected_hook_code.clone(),
                            websocket_selected: false,
                        };
                        return;
                    }
                }
            }
        }

        if inner.active.is_some() {
            inner.generation = inner.generation.wrapping_add(1).max(1);
            request_stop(inner.active.take().expect("checked above"));
        }

        let Some(target) = target else {
            inner.failed_pid = None;
            inner.retry_after = None;
            inner.status = NativeGameHookStatus::default();
            return;
        };
        if inner.failed_pid == Some(target.pid) {
            if inner
                .retry_after
                .is_some_and(|retry| Instant::now() < retry)
            {
                return;
            }
        }
        inner.failed_pid = None;
        inner.retry_after = None;

        let launch = match Launch::plan(&target) {
            Ok(launch) => launch,
            Err(error) => {
                set_error(&mut inner, &target, &error);
                return;
            }
        };
        let Some(helper) = helper_path(app, launch.arch) else {
            set_error(
                &mut inner,
                &target,
                // Code, not prose: the UI translates it. In an installed
                // copy the usual cause is antivirus quarantining the helper.
                "helper-missing",
            );
            return;
        };

        inner.generation = inner.generation.wrapping_add(1).max(1);
        let generation = inner.generation;
        inner.status = NativeGameHookStatus {
            content_id: Some(target.content_id.clone()),
            phase: NativeGameHookPhase::Starting,
            exe: Some(target.exe.clone()),
            pid: Some(target.pid),
            message: None,
            hooks: Vec::new(),
            selected_hook_code: target.selected_hook_code.clone(),
            websocket_selected: false,
        };

        let mut command = launch.command(&helper, target.pid);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if let Some(code) = target.selected_hook_code.as_deref().and_then(saved_hook_code) {
            use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
            command.arg("--hook").arg(URL_SAFE_NO_PAD.encode(code));
        }

        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                // 5 = access denied, 225 = ERROR_VIRUS_INFECTED, 2/3 = the
                // file vanished between the check and the launch.
                let message = match error.raw_os_error() {
                    Some(2 | 3) if cfg!(target_os = "linux") => "wine-no-launcher".to_string(),
                    Some(2 | 3 | 5 | 225) => "helper-blocked".to_string(),
                    _ => format!("Could not start native hook helper: {error}"),
                };
                set_error(&mut inner, &target, &message);
                return;
            }
        };
        let stdout = child.stdout.take();
        let stdin = child.stdin.take();
        if stdout.is_none() || stdin.is_none() {
            let _ = child.kill();
            let _ = child.wait();
            set_error(
                &mut inner,
                &target,
                "Could not open the native hook helper's local IPC pipes.",
            );
            return;
        }
        inner.active = Some(ActiveHook {
            pid: target.pid,
            content_id: target.content_id,
            child,
            stdin,
        });

        use tauri::Manager;
        if !inner.uses_websocket() {
            let _ = app.state::<crate::state::AppState>().hooker_tx.send(crate::state::HookerCommand::Disconnect);
        }

        let manager = self.clone();
        let app = app.clone();
        let image_path = target.image_path.clone();
        std::thread::spawn(move || {
            // Read here, off the watcher's tick: an RPG Maker game's actors, for its `\N[n]`.
            let actors = image_path.as_deref().map(crate::rpgmaker::actor_names).unwrap_or_default();
            let reader = BufReader::new(stdout.expect("checked above"));
            for record in std::io::BufRead::lines(reader) {
                let Ok(record) = record else { break };
                manager.handle_record(&app, generation, &record, &actors);
            }
        });
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    pub fn reconcile(&self, _app: &AppHandle, target: Option<GameHookTarget>) {
        let mut inner = lock(&self.inner);
        inner.clear_source_if_changed(target.as_ref());
        if let Some(target) = target {
            inner.status = NativeGameHookStatus {
                content_id: Some(target.content_id),
                phase: NativeGameHookPhase::Unavailable,
                exe: Some(target.exe),
                pid: Some(target.pid),
                message: Some("Native game hooking is available on Windows and Linux only.".into()),
                hooks: Vec::new(),
                selected_hook_code: target.selected_hook_code,
                websocket_selected: false,
            };
        } else {
            inner.status = NativeGameHookStatus::default();
        }
    }

    #[cfg(any(windows, target_os = "linux"))]
    pub fn shutdown(&self) {
        let mut inner = lock(&self.inner);
        if let Some(active) = inner.active.take() {
            inner.generation = inner.generation.wrapping_add(1).max(1);
            stop_child(active);
        }
        inner.status = NativeGameHookStatus::default();
        inner.failed_pid = None;
        inner.retry_after = None;
    }

    /// Nothing runs here; only the reported status needs resetting.
    #[cfg(not(any(windows, target_os = "linux")))]
    pub fn shutdown(&self) {
        lock(&self.inner).status = NativeGameHookStatus::default();
    }

    pub fn select_hook(&self, exe: &str, hook_code: &str) -> Result<(), String> {
        let mut inner = lock(&self.inner);
        if !inner
            .status
            .exe
            .as_deref()
            .is_some_and(|active_exe| active_exe.eq_ignore_ascii_case(exe))
        {
            return Err("The selected hook does not belong to the active game.".into());
        }
        if !inner
            .status
            .hooks
            .iter()
            .any(|candidate| candidate.selection_key == hook_code)
        {
            return Err("The selected hook is no longer available.".into());
        }
        inner.status.selected_hook_code = Some(hook_code.to_string());
        Ok(())
    }

    /// Drops the chosen thread of the running game: every thread is
    /// offered again, and the screen may choose one.
    pub fn forget_hook(&self, exe: &str) {
        let mut inner = lock(&self.inner);
        if !inner.status.exe.as_deref().is_some_and(|active| active.eq_ignore_ascii_case(exe)) {
            return;
        }
        inner.status.selected_hook_code = None;
        #[cfg(any(windows, target_os = "linux"))]
        {
            let generation = inner.picker.generation;
            inner.picker = Picker { generation, ..Default::default() };
        }
    }

    #[cfg(any(windows, target_os = "linux"))]
    fn handle_record(&self, app: &AppHandle, generation: u64, record: &str, actors: &[String]) {
        use base64::engine::general_purpose::URL_SAFE_NO_PAD;
        use base64::Engine;

        if let Some(state) = record.strip_prefix("NTDC_STATUS:") {
            let phase = match state {
                "starting" => NativeGameHookPhase::Starting,
                "attached" => NativeGameHookPhase::Attached,
                "stopped" => NativeGameHookPhase::Inactive,
                _ => return,
            };
            update_status(&self.inner, generation, |status| {
                status.phase = phase;
                if phase == NativeGameHookPhase::Inactive {
                    status.exe = None;
                    status.pid = None;
                    status.message = None;
                }
            });
            return;
        }
        if let Some(encoded) = record.strip_prefix("NTDC_SOURCE:") {
            let mut fields = encoded.splitn(4, '|');
            let Some(selection_key) = fields.next().and_then(decode_field) else { return };
            let Some(hook_code) = fields.next().and_then(decode_field) else { return };
            let Some(name) = fields.next().and_then(decode_field) else { return };
            let sample = fields.next().and_then(decode_field).filter(|value| !value.is_empty());
            update_status(&self.inner, generation, |status| {
                upsert_hook(&mut status.hooks, NativeHookCandidate {
                    selection_key,
                    hook_code,
                    name,
                    sample,
                });
            });
            return;
        }
        if let Some(encoded) = record.strip_prefix("NTDC_ERROR:") {
            let message = URL_SAFE_NO_PAD
                .decode(encoded)
                .ok()
                .and_then(|bytes| String::from_utf8(bytes).ok())
                .unwrap_or_else(|| "The native hook helper failed.".into());
            use tauri::Manager;
            let translated = {
                let state = app.state::<crate::state::AppState>();
                let settings = state.settings.try_read().ok();
                let lang = settings.as_ref().map(|settings| settings.language.as_str()).unwrap_or("en");
                crate::i18n::saved_hook_error(lang, &message).map(str::to_string)
            };
            let message = translated.unwrap_or(message);
            update_status(&self.inner, generation, |status| {
                status.phase = NativeGameHookPhase::Error;
                status.message = Some(message);
            });
            return;
        }
        let Some(encoded) = record.strip_prefix("NTDC_TEXT:") else {
            return;
        };
        let Some((encoded_code, encoded_text)) = encoded.split_once('|') else { return };
        let Some(selection_key) = decode_field(encoded_code) else { return };
        let Some(text) = decode_field(encoded_text) else { return };
        let text = crate::rpgmaker::with_names(&text, actors);
        if text.trim().is_empty() {
            return;
        }
        let content_id = {
            let mut inner = lock(&self.inner);
            if inner.generation != generation || inner.uses_websocket() {
                return;
            }
            if inner.status.selected_hook_code.is_none() {
                let pick = inner.note_unchosen(generation, &selection_key, text.trim());
                drop(inner);
                if pick {
                    self.pick_from_screen(app, generation);
                }
                return;
            }
            if !selection_matches(inner.status.selected_hook_code.as_deref(), &selection_key) {
                return;
            }
            let Some(content_id) = inner.status.content_id.clone() else { return };
            content_id
        };
        update_status(&self.inner, generation, |status| {
            status.phase = NativeGameHookPhase::Receiving;
            status.message = None;
        });
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            crate::texthooker::ingest(
                &app,
                text.trim(),
                crate::texthooker::IngestSource::NativeHook { content_id: &content_id },
            )
            .await;
        });
    }
}

#[cfg(any(windows, target_os = "linux"))]
impl NativeGameHookManager {
    /// Captures the game, reads it and, if one thread's latest text is on
    /// screen, chooses it as if the user had: saved for the game, and its line
    /// goes to the texthooker. Off the tick and off the async runtime.
    fn pick_from_screen(&self, app: &AppHandle, generation: u64) {
        use tauri::Manager;
        let manager = self.clone();
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let state = app.state::<crate::state::AppState>();
            let settings = state.settings.read().await.clone();
            let ocr = state.manga.ocr();
            let usable = crate::platform::capabilities().screenshots
                && ocr.as_ref().is_some_and(|ocr| ocr.installed(crate::manga::ocr::assets::Models::Meiki)
                    || ocr.ready(settings.manga_ocr_engine, settings.manga_ocr_variant));
            let (pid, exe, threads) = {
                let mut inner = lock(&manager.inner);
                let candidates = inner.pick_candidates(generation);
                match (usable, inner.status.pid, inner.status.exe.clone(), ocr) {
                    (true, Some(pid), Some(exe), Some(ocr)) if candidates.len() >= 2 => (pid, exe, (candidates, ocr)),
                    _ => {
                        inner.picker.busy = false;
                        return;
                    }
                }
            };
            let (threads, ocr) = threads;
            let handle = app.clone();
            let chosen = tauri::async_runtime::spawn_blocking(move || {
                let shot = crate::platform::capture_game_window(pid)?;
                let lines = ocr.recognize_lines(&handle, image::DynamicImage::ImageRgba8(shot.image))
                    .map_err(|error| log::warn!("Hook pick OCR failed: {error}"))
                    .ok()?;
                let screen: Vec<String> = lines.iter().map(|line| line.glyphs.iter().map(|glyph| glyph.ch).collect()).collect();
                crate::hook_pick::choose(&threads, &screen).cloned()
            })
            .await
            .ok()
            .flatten();
            let content_id = {
                let mut inner = lock(&manager.inner);
                inner.picker.busy = false;
                let Some(thread) = chosen.as_ref() else { return };
                if inner.generation != generation || inner.status.selected_hook_code.is_some() || inner.uses_websocket() {
                    return;
                }
                inner.picker.recent.clear();
                log::info!("Hook picked from the screen: {}", thread.hook_code);
                inner.status.content_id.clone()
            };
            let Some(thread) = chosen else { return };
            if manager.select_hook(&exe, &thread.key).is_err() {
                return;
            }
            crate::reading_overlay::sync_hook(&app, &manager.status());
            if let Err(error) = state.db.set_native_hook_code(&exe, &thread.key) {
                log::warn!("Could not save the picked hook: {error}");
            }
            if let Some(content_id) = content_id {
                crate::texthooker::ingest(&app, &thread.text, crate::texthooker::IngestSource::NativeHook { content_id: &content_id }).await;
            }
        });
    }
}

impl Inner {
    /// Remembers a line from a thread nobody chose; true when it is time to
    /// look at the screen (two threads talking, none tried lately).
    #[cfg(any(windows, target_os = "linux"))]
    fn note_unchosen(&mut self, generation: u64, key: &str, text: &str) -> bool {
        let now = Instant::now();
        if self.picker.generation != generation {
            self.picker = Picker { generation, ..Default::default() };
        }
        let recent = self.picker.recent.entry(key.to_string()).or_insert_with(|| Recent {
            text: String::new(),
            at: now,
            arrivals: Default::default(),
        });
        recent.text = text.to_string();
        recent.at = now;
        recent.arrivals.push_back(now);
        while recent.arrivals.front().is_some_and(|at| now.duration_since(*at) > PICK_FRESH) {
            recent.arrivals.pop_front();
        }
        self.picker.recent.retain(|_, recent| now.duration_since(recent.at) <= PICK_FRESH);
        let talking = self.picker.recent.len() >= 2;
        let rested = self.picker.tried_at.is_none_or(|at| now.duration_since(at) >= PICK_EVERY);
        if talking && rested && !self.picker.busy {
            self.picker.busy = true;
            self.picker.tried_at = Some(now);
            return true;
        }
        false
    }

    #[cfg(any(windows, target_os = "linux"))]
    fn pick_candidates(&self, generation: u64) -> Vec<crate::hook_pick::Thread> {
        if self.picker.generation != generation {
            return Vec::new();
        }
        let now = Instant::now();
        self.picker
            .recent
            .iter()
            .filter(|(_, recent)| now.duration_since(recent.at) <= PICK_FRESH)
            .map(|(key, recent)| crate::hook_pick::Thread {
                key: key.clone(),
                hook_code: self.status.hooks.iter()
                    .find(|hook| hook.selection_key == *key)
                    .map(|hook| hook.hook_code.clone())
                    .unwrap_or_else(|| saved_hook_code(key).unwrap_or_default().to_string()),
                text: recent.text.clone(),
                bursty: recent.arrivals.len() > PICK_BURST,
            })
            .collect()
    }

    fn uses_websocket(&self) -> bool {
        self.websocket_session.as_ref().is_some_and(|(content_id, pid)|
            self.status.content_id.as_deref() == Some(content_id) && self.status.pid == Some(*pid))
    }

    fn clear_source_if_changed(&mut self, target: Option<&GameHookTarget>) {
        if !target.is_some_and(|target| self.websocket_session.as_ref()
            .is_some_and(|(content_id, pid)| *content_id == target.content_id && *pid == target.pid)) {
            self.websocket_session = None;
        }
    }
}

#[cfg(any(windows, target_os = "linux"))]
fn decode_field(encoded: &str) -> Option<String> {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine;

    URL_SAFE_NO_PAD
        .decode(encoded)
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
}

fn selection_matches(selected: Option<&str>, source: &str) -> bool {
    let Some(selected) = selected else { return false };
    if selected.contains('\u{1f}') {
        selected == source
    } else {
        // Preserve selections saved before split contexts were included.
        source.split('\u{1f}').next() == Some(selected)
    }
}

fn saved_hook_code(selection: &str) -> Option<&str> {
    selection.split('\u{1f}').next().filter(|code| !code.trim().is_empty())
}

fn upsert_hook(hooks: &mut Vec<NativeHookCandidate>, candidate: NativeHookCandidate) {
    if candidate.hook_code.is_empty() {
        return;
    }
    if let Some(existing) = hooks.iter_mut().find(|hook| hook.selection_key == candidate.selection_key) {
        if !candidate.name.is_empty() {
            existing.name = candidate.name;
        }
        if candidate.sample.as_ref().is_some_and(|sample| !sample.is_empty()) {
            existing.sample = candidate.sample;
        }
        return;
    }
    if hooks.len() < 128 {
        hooks.push(candidate);
    }
}

#[cfg(test)]
mod selection_tests {
    use super::*;

    #[test]
    fn switching_to_websocket_preserves_the_saved_hook_and_can_restore_native_input() {
        let manager = NativeGameHookManager::default();
        lock(&manager.inner).status = NativeGameHookStatus {
            content_id: Some("v17".into()), pid: Some(17),
            phase: NativeGameHookPhase::Receiving, selected_hook_code: Some("saved".into()),
            ..Default::default()
        };
        manager.set_websocket("v18", true);
        assert!(manager.status().is_active_for(Some("v17")));
        manager.set_websocket("v17", true);
        assert!(manager.status().websocket_selected);
        assert!(!manager.status().is_active_for(Some("v17")));
        assert_eq!(manager.status().selected_hook_code.as_deref(), Some("saved"));
        manager.set_websocket("v17", false);
        assert!(manager.status().is_active_for(Some("v17")));
    }

    #[test]
    fn waiting_for_game_text_does_not_block_switching_sources() {
        for phase in [NativeGameHookPhase::Starting, NativeGameHookPhase::Attached] {
            let manager = NativeGameHookManager::default();
            lock(&manager.inner).status = NativeGameHookStatus {
                content_id: Some("v17".into()),
                pid: Some(17),
                phase,
                ..Default::default()
            };
            manager.set_websocket("v17", true);
            assert!(manager.status().websocket_selected);
            assert!(!manager.status().is_active_for(Some("v17")));
            assert!(manager.status().selected_hook_code.is_none());
            manager.set_websocket("v17", false);
            assert!(manager.status().is_active_for(Some("v17")));
        }
    }

    #[test]
    fn source_choice_expires_when_the_game_closes_or_restarts() {
        let mut inner = Inner { websocket_session: Some(("v17".into(), 17)), ..Default::default() };
        let mut target = GameHookTarget { content_id: "v17".into(), exe: "game.exe".into(), pid: 17, image_path: None, selected_hook_code: None };
        inner.clear_source_if_changed(Some(&target));
        assert!(inner.websocket_session.is_some());
        target.pid = 18;
        inner.clear_source_if_changed(Some(&target));
        assert!(inner.websocket_session.is_none());
        inner.websocket_session = Some(("v17".into(), 18));
        inner.clear_source_if_changed(None);
        assert!(inner.websocket_session.is_none());
    }

    #[test]
    fn only_the_saved_source_is_accepted() {
        let dialogue = "HS@123:game.exe\u{1f}1\u{1f}0";
        let names = "HS@123:game.exe\u{1f}2\u{1f}0";
        assert!(!selection_matches(None, dialogue));
        assert!(selection_matches(Some(dialogue), dialogue));
        assert!(!selection_matches(Some(dialogue), names));
        assert!(selection_matches(Some("HS@123:game.exe"), dialogue));
    }

    #[test]
    fn restoration_uses_the_hook_code_without_the_saved_split_context() {
        assert_eq!(saved_hook_code("HBX0@67540:まじこい.exe\u{1f}0\u{1f}0"), Some("HBX0@67540:まじこい.exe"));
        assert_eq!(saved_hook_code("HS@123:game.exe"), Some("HS@123:game.exe"));
        assert_eq!(saved_hook_code("\u{1f}0\u{1f}0"), None);
    }

    #[test]
    fn previews_keep_split_sources_separate_and_update_their_own_sample() {
        let mut hooks = Vec::new();
        for (key, sample) in [("dialogue", "First line"), ("names", "Name"), ("dialogue", "Next line")] {
            upsert_hook(&mut hooks, NativeHookCandidate {
                selection_key: key.into(),
                hook_code: "HS@123:game.exe".into(),
                name: "Engine".into(),
                sample: Some(sample.into()),
            });
        }
        assert_eq!(hooks.len(), 2);
        assert_eq!(hooks[0].sample.as_deref(), Some("Next line"));
        assert_eq!(hooks[1].sample.as_deref(), Some("Name"));
    }
}

#[cfg(any(windows, target_os = "linux"))]
fn request_stop(active: ActiveHook) {
    std::thread::spawn(move || stop_child(active));
}

#[cfg(any(windows, target_os = "linux"))]
fn stop_child(mut active: ActiveHook) {
    use std::io::Write;
    if let Some(mut input) = active.stdin.take() {
        let _ = input.write_all(b"stop\n");
        let _ = input.flush();
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(1200);
    loop {
        match active.child.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(40));
            }
            _ => break,
        }
    }
    let _ = active.child.kill();
    let _ = active.child.wait();
}

/// How the helper reaches the game: by its pid on Windows; on Linux through
/// the game's own Wine, finding it by its executable's name in the prefix
/// (Wine's pids aren't Linux's).
#[cfg(any(windows, target_os = "linux"))]
struct Launch {
    arch: &'static str,
    #[cfg(target_os = "linux")]
    wine: crate::wine::WineGame,
}

#[cfg(windows)]
impl Launch {
    fn plan(target: &GameHookTarget) -> Result<Self, String> {
        let image_path = target.image_path.as_deref()
            .ok_or_else(|| "Windows did not provide the game's executable path.".to_string())?;
        Ok(Self { arch: executable_architecture(image_path)? })
    }

    fn command(&self, helper: &std::path::Path, pid: u32) -> std::process::Command {
        use std::os::windows::process::CommandExt;
        let mut command = std::process::Command::new(helper);
        command.arg("--pid").arg(pid.to_string()).creation_flags(0x08000000); // CREATE_NO_WINDOW
        command
    }
}

/// The first 4 KB of a file: enough for `system.reg`'s `#arch`, and the
/// file can be megabytes long.
#[cfg(target_os = "linux")]
fn read_head(path: &std::path::Path) -> Option<String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path).ok()?.take(4096).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(target_os = "linux")]
impl Launch {
    fn plan(target: &GameHookTarget) -> Result<Self, String> {
        let info = crate::platform::process_info(target.pid).ok_or("not-wine")?;
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let wine = crate::wine::target(&info, home.as_deref(), |path| path.exists(), read_head)?;
        let exe = wine.unix_path.as_deref().ok_or("wine-no-exe")?;
        Ok(Self { arch: executable_architecture(exe)?, wine })
    }

    fn command(&self, helper: &std::path::Path, _pid: u32) -> std::process::Command {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
        let mut command = std::process::Command::new(&self.wine.launchers[0]);
        command
            .arg(helper)
            .arg("--image")
            .arg(URL_SAFE_NO_PAD.encode(crate::wine::image_name(&self.wine.windows_path)))
            // An AppImage's own library path would break the game's Wine.
            .env_remove("LD_LIBRARY_PATH")
            .envs(self.wine.env.iter().map(|(key, value)| (key, value)))
            .env("WINEDEBUG", "-all");
        command
    }
}

#[cfg(any(windows, target_os = "linux"))]
fn helper_path(app: &AppHandle, arch: &str) -> Option<PathBuf> {
    use tauri::Manager;

    let relative = PathBuf::from("game-hook").join(arch);
    let bundled = app
        .path()
        .resource_dir()
        .ok()
        .map(|root| root.join(&relative).join("ntdc_game_hook.exe"));
    let development = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("resources")
        .join(&relative)
        .join("ntdc_game_hook.exe");
    let candidates = [bundled, Some(development)];
    candidates.into_iter().flatten().find(|path| path.is_file())
}

#[cfg(any(windows, target_os = "linux"))]
fn executable_architecture(path: &std::path::Path) -> Result<&'static str, String> {
    use std::io::{Read, Seek, SeekFrom};

    let mut file = std::fs::File::open(path)
        .map_err(|error| format!("Could not inspect the game executable: {error}"))?;
    let mut dos = [0u8; 64];
    file.read_exact(&mut dos)
        .map_err(|_| "The game's executable has an invalid DOS header.".to_string())?;
    if dos[0..2] != *b"MZ" {
        return Err("The game's executable is not a valid Windows program.".into());
    }
    let pe_offset = u32::from_le_bytes(dos[0x3c..0x40].try_into().unwrap()) as u64;
    if pe_offset > 16 * 1024 * 1024 {
        return Err("The game's executable has an invalid PE header offset.".into());
    }
    file.seek(SeekFrom::Start(pe_offset))
        .map_err(|error| format!("Could not inspect the game architecture: {error}"))?;
    let mut pe = [0u8; 6];
    file.read_exact(&mut pe)
        .map_err(|_| "The game's executable has a truncated PE header.".to_string())?;
    if pe[0..4] != *b"PE\0\0" {
        return Err("The game's executable has an invalid PE signature.".into());
    }
    match u16::from_le_bytes([pe[4], pe[5]]) {
        0x014c => Ok("x86"),
        0x8664 => Ok("x64"),
        _ => Err("Native game hooking supports x86 and x64 Windows games.".into()),
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(any(windows, target_os = "linux"))]
fn update_status(
    inner: &Mutex<Inner>,
    generation: u64,
    update: impl FnOnce(&mut NativeGameHookStatus),
) {
    let mut inner = lock(inner);
    if inner.generation == generation {
        update(&mut inner.status);
    }
}

#[cfg(any(windows, target_os = "linux"))]
fn set_error(inner: &mut Inner, target: &GameHookTarget, message: &str) {
    inner.failed_pid = Some(target.pid);
    inner.retry_after = Some(Instant::now() + Duration::from_secs(10));
    inner.status = NativeGameHookStatus {
        content_id: Some(target.content_id.clone()),
        phase: NativeGameHookPhase::Error,
        exe: Some(target.exe.clone()),
        pid: Some(target.pid),
        message: Some(message.to_string()),
        hooks: Vec::new(),
        selected_hook_code: target.selected_hook_code.clone(),
        websocket_selected: false,
    };
}
