//! The OCR: text for manga pages that have none, read on this computer by
//! ONNX models (manga-ocr, see `engine`, or the faster meikiocr, see
//! `meiki`) or, if the user chooses it, by owocr running on this computer
//! (see `owocr`), on a thread of its own with a queue (see `worker`). Each
//! job uses the engine chosen when it starts; no engine is ever replaced by
//! another when it fails.
//!
//! What it reads is stored as `.mokuro` pages in `manga_page_text` (engine
//! `builtin`, `meiki` or `owocr`), which `mokuro::volume_text` uses for the pages a
//! `.mokuro` does not cover. The reader asks for the pages it shows when they have no
//! text; "process volume" queues every page without text.
//!
//! Events: `manga://ocr-status` (`OcrStatus`) whenever the engine or a
//! volume run changes, `manga://ocr-page` (`OcrPage`) when a page gets text.

pub mod assets;
pub mod beam;
pub mod download;
pub mod engine;
pub mod export;
pub mod layout;
pub mod meiki;
pub mod owocr;
pub mod text;
pub mod worker;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use self::assets::{Models, Variant};
use self::worker::{OcrVolumeRun, Priority, Queue, Shared, Work};
use super::mokuro::MokuroPage;
use super::store::{ENGINE_BUILTIN, ENGINE_MEIKI, ENGINE_OWOCR};
use crate::state::AppState;

pub const STATUS_EVENT: &str = "manga://ocr-status";
/// `OcrDownload`: the runtime and models coming down.
pub const PROGRESS_EVENT: &str = "manga://ocr-progress";
pub const PAGE_EVENT: &str = "manga://ocr-page";

/// Which OCR reads pages (`Settings::manga_ocr_engine`).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum OcrEngine {
    /// manga-ocr's ONNX models (`engine`), downloaded on demand.
    #[default]
    Builtin,
    /// meikiocr's ONNX models (`meiki`), downloaded on demand: much faster,
    /// made for games, less accurate on manga.
    Meiki,
    /// owocr, which the user installs and runs (see `owocr`).
    Owocr,
}

impl OcrEngine {
    /// The models it downloads, or `None` for owocr.
    pub fn models(self, variant: Variant) -> Option<Models> {
        match self {
            OcrEngine::Builtin => Some(Models::MangaOcr(variant)),
            OcrEngine::Meiki => Some(Models::Meiki),
            OcrEngine::Owocr => None,
        }
    }
}

/// The OCR as the UI shows it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct OcrStatus {
    /// The engine chosen in settings.
    pub engine: OcrEngine,
    /// The chosen engine can be asked for pages now without installing
    /// anything: owocr, or a built-in engine once installed. Whether owocr
    /// really answers shows when it is asked (`error`).
    pub ready: bool,
    /// The chosen engine can run on this computer at all.
    pub usable: bool,
    /// ONNX Runtime has a build for this computer.
    pub supported: bool,
    /// The runtime and the chosen built-in engine's models (manga-ocr in the
    /// chosen variant, or meikiocr) are on disk.
    pub installed: bool,
    /// manga-ocr in the chosen variant is installed, whichever engine is chosen.
    pub manga_ocr_installed: bool,
    /// meikiocr is installed, whichever engine is chosen.
    pub meiki_installed: bool,
    pub variant: Variant,
    /// What the accelerator would be (`directml`, `coreml`), if any.
    pub accelerator: Option<String>,
    /// Where the loaded engine runs now; `None` while it is not loaded.
    pub provider: Option<String>,
    pub loading: bool,
    /// A page is being read.
    pub busy: bool,
    pub error: Option<String>,
    /// Volumes being processed whole.
    pub runs: Vec<OcrVolumeRun>,
    /// For the consent dialog: what the chosen built-in engine would
    /// download (manga-ocr's when owocr is chosen).
    pub components: Vec<OcrComponent>,
    /// Bytes still to download for it.
    pub download_bytes: u64,
    /// Bytes still to download for meikiocr, whichever engine is chosen
    /// (the aligned reading overlay reads the game with it).
    pub meiki_download_bytes: u64,
    /// Bytes its files (and the runtime) take on disk now.
    pub installed_bytes: u64,
    /// Free space on the disk they go to.
    pub free_bytes: Option<u64>,
    pub dir: String,
    pub runtime_version: String,
    /// A download in progress (or how the last one ended).
    pub download: Option<download::Progress>,
}

/// One part of the OCR, as the consent dialog lists it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct OcrComponent {
    /// `runtime`, `detector`, `recognizer`, `meikiDetector` or
    /// `meikiRecognizer`.
    pub kind: String,
    /// Over the network.
    pub bytes: u64,
    /// On disk.
    pub size: u64,
    pub present: bool,
    pub license: String,
}

/// A page that just got text.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct OcrPage {
    pub volume_id: String,
    pub page: i64,
    /// `false` when it could not be read.
    pub ok: bool,
}

pub struct Service {
    pub dir: PathBuf,
    shared: Shared,
    started: AtomicBool,
    download: Mutex<Option<download::Progress>>,
    downloading: AtomicBool,
    cancel_download: Arc<AtomicBool>,
}

/// Left in `ocr/` when "delete" could not remove a file that was in use (a
/// loaded library on Windows): the next start finishes the job.
const DELETE_PENDING: &str = ".delete-pending";

impl Service {
    pub fn new(dir: PathBuf) -> Self {
        if let Ok(pending) = std::fs::read_to_string(dir.join(DELETE_PENDING)) {
            // Only what "delete" could not remove then, and only files the OCR
            // downloads: the list is a file on disk, not to be trusted with paths.
            let known = assets::known_files();
            let names: Vec<&str> = pending
                .lines()
                .map(str::trim)
                .filter(|name| known.iter().any(|file| name.strip_prefix(file).is_some_and(|rest| ["", ".part", ".zpart", ".zhead"].contains(&rest))))
                .collect();
            let left: Vec<String> = names.into_iter().filter(|name| std::fs::remove_file(dir.join(name)).is_err() && dir.join(name).exists()).map(str::to_string).collect();
            if left.is_empty() {
                let _ = std::fs::remove_file(dir.join(DELETE_PENDING));
            }
        }
        Service {
            dir,
            shared: Arc::new((Mutex::new(Queue::default()), Condvar::new())),
            started: AtomicBool::new(false),
            download: Mutex::new(None),
            downloading: AtomicBool::new(false),
            cancel_download: Arc::new(AtomicBool::new(false)),
        }
    }

    fn components(&self, models: Models) -> Vec<OcrComponent> {
        let group = |kind: &str, assets: &[assets::Asset], license: &str| OcrComponent {
            kind: kind.to_string(),
            bytes: assets.iter().filter(|asset| !asset.present(&self.dir)).map(|asset| asset.transfer_size()).sum(),
            size: assets.iter().map(|asset| asset.size).sum(),
            present: assets.iter().all(|asset| asset.present(&self.dir)),
            license: license.to_string(),
        };
        let mut list = Vec::new();
        if let Some(runtime) = assets::runtime() {
            list.push(group("runtime", runtime, "MIT"));
        }
        match models {
            Models::MangaOcr(variant) => {
                list.push(group("detector", &[assets::DETECTOR], "Apache-2.0"));
                let [encoder, decoder] = assets::recognizer(variant);
                list.push(group("recognizer", &[encoder, decoder, assets::VOCAB], "Apache-2.0"));
            }
            Models::Meiki => {
                list.push(group("meikiDetector", &[assets::MEIKI_DETECTOR], "LGPL-3.0"));
                list.push(group("meikiRecognizer", &[assets::MEIKI_HORIZONTAL, assets::MEIKI_VERTICAL], "LGPL-3.0"));
            }
        }
        list
    }

    /// What some models (in every variant) take on disk, with the runtime
    /// they use. Nothing while none of their files is there, even if the
    /// other engine left the runtime: there is nothing of theirs to delete.
    fn installed_bytes(&self, models: Models) -> u64 {
        let own = models.files();
        if !download::any_present(&self.dir, &own) {
            return 0;
        }
        assets::runtime_files()
            .into_iter()
            .chain(own)
            .filter_map(|file| std::fs::metadata(self.dir.join(file)).ok())
            .map(|meta| meta.len())
            .sum()
    }

    /// Downloads what some models still need, on a thread of its own, with
    /// progress on `manga://ocr-progress`. The UI asks first: this is only
    /// called once the user has agreed. `false` if one is already running.
    pub fn install(&self, app: &AppHandle, models: Models) -> bool {
        let Some(assets) = assets::all_for(models) else { return false };
        if self.downloading.swap(true, Ordering::SeqCst) {
            return false;
        }
        self.cancel_download.store(false, Ordering::SeqCst);
        let missing: Vec<assets::Asset> = assets.into_iter().filter(|asset| !asset.present(&self.dir)).collect();
        let total: u64 = missing.iter().map(|asset| asset.transfer_size()).sum();
        let app = app.clone();
        let dir = self.dir.clone();
        let cancel = self.cancel_download.clone();
        std::thread::spawn(move || {
            let state = app.state::<AppState>();
            let Some(service) = state.manga.ocr() else { return };
            let client = download::client();
            let mut done = 0u64;
            let mut last_emit = std::time::Instant::now() - std::time::Duration::from_secs(1);
            let mut outcome: Result<(), download::FetchError> = Ok(());
            for asset in &missing {
                let mut report = |received: u64, phase: &str, force: bool| {
                    let progress = download::Progress {
                        phase: phase.to_string(),
                        file: asset.file.to_string(),
                        received: (done + received).min(total),
                        total,
                        error: None,
                    };
                    *service.download.lock().unwrap() = Some(progress.clone());
                    if force || last_emit.elapsed() >= std::time::Duration::from_millis(200) {
                        last_emit = std::time::Instant::now();
                        let _ = app.emit(PROGRESS_EVENT, progress);
                    }
                };
                report(0, "downloading", true);
                let result = download::fetch(&client, asset, &dir, &cancel, &mut |received| {
                    let phase = if received >= asset.transfer_size() { "verifying" } else { "downloading" };
                    report(received, phase, phase == "verifying");
                });
                if let Err(error) = result {
                    log::warn!("OCR download of {} failed: {error}", asset.file);
                    outcome = Err(error);
                    break;
                }
                done += asset.transfer_size();
            }
            let progress = download::Progress {
                phase: match &outcome {
                    Ok(()) => "done",
                    Err(download::FetchError::Cancelled) => "cancelled",
                    Err(_) => "failed",
                }
                .to_string(),
                file: String::new(),
                received: done,
                total,
                error: outcome.as_ref().err().map(|error| error.code().to_string()),
            };
            *service.download.lock().unwrap() = Some(progress.clone());
            service.downloading.store(false, Ordering::SeqCst);
            if outcome.is_ok() {
                service.reload();
            }
            let _ = app.emit(PROGRESS_EVENT, progress);
            emit_status(&app);
        });
        true
    }

    pub fn cancel_install(&self) -> bool {
        let running = self.downloading.load(Ordering::SeqCst);
        self.cancel_download.store(true, Ordering::SeqCst);
        running
    }

    /// Deletes some models in every variant (and their unfinished
    /// downloads), and the runtime too once no other models are left. The
    /// engine goes first; what is still in use goes at the next start.
    pub fn delete(&self, models: Models) -> Result<(), String> {
        if self.downloading.load(Ordering::SeqCst) {
            return Err("downloading".into());
        }
        self.with_queue(|queue| {
            queue.reload = true;
            queue.runs.clear();
        });
        let others = match models {
            Models::MangaOcr(_) => Models::Meiki,
            Models::Meiki => Models::MangaOcr(Variant::Int8),
        };
        let mut files = models.files();
        if !download::any_present(&self.dir, &others.files()) {
            files.extend(assets::runtime_files());
        }
        let left = download::delete_files(&self.dir, &files);
        *self.download.lock().unwrap() = None;
        if !left.is_empty() {
            log::info!("OCR files in use, deleted at the next start: {left:?}");
            std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
            std::fs::write(self.dir.join(DELETE_PENDING), left.join("\n")).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Everything some models need is here.
    pub fn installed(&self, models: Models) -> bool {
        assets::all_for(models).is_some_and(|assets| assets.iter().all(|asset| asset.present(&self.dir)))
    }

    /// The chosen engine can be asked for pages (see `OcrStatus::ready`).
    pub fn ready(&self, engine: OcrEngine, variant: Variant) -> bool {
        engine.models(variant).is_none_or(|models| self.installed(models))
    }

    pub fn status(&self, engine: OcrEngine, variant: Variant) -> OcrStatus {
        let queue = self.shared.0.lock().unwrap();
        let mut runs: Vec<OcrVolumeRun> = queue.runs.values().cloned().collect();
        runs.sort_by(|a, b| a.title.cmp(&b.title));
        let supported = assets::runtime().is_some();
        // What the consent dialog and "delete" are about: the chosen
        // built-in engine, or manga-ocr while owocr is chosen.
        let models = engine.models(variant).unwrap_or(Models::MangaOcr(variant));
        OcrStatus {
            engine,
            ready: self.ready(engine, variant),
            usable: engine == OcrEngine::Owocr || supported,
            supported,
            installed: self.installed(models),
            manga_ocr_installed: self.installed(Models::MangaOcr(variant)),
            meiki_installed: self.installed(Models::Meiki),
            variant,
            accelerator: crate::platform::ocr_accelerator().map(str::to_string),
            provider: queue.provider.map(str::to_string),
            loading: queue.loading,
            busy: queue.current.is_some(),
            error: queue.error.clone(),
            runs,
            components: self.components(models),
            download_bytes: self.missing_bytes(models),
            meiki_download_bytes: self.missing_bytes(Models::Meiki),
            installed_bytes: self.installed_bytes(models),
            free_bytes: download::free_space(&self.dir),
            dir: self.dir.to_string_lossy().into_owned(),
            runtime_version: assets::runtime_version().to_string(),
            download: self.download.lock().unwrap().clone(),
        }
    }

    /// What is left to download for `models` (and the runtime).
    fn missing_bytes(&self, models: Models) -> u64 {
        assets::all_for(models)
            .map(|assets| assets.iter().filter(|asset| !asset.present(&self.dir)).map(|asset| asset.transfer_size()).sum())
            .unwrap_or(0)
    }

    fn with_queue<T>(&self, f: impl FnOnce(&mut Queue) -> T) -> T {
        let (lock, ready) = &*self.shared;
        let result = f(&mut lock.lock().unwrap());
        ready.notify_all();
        result
    }

    /// The engine is dropped before the next page: its files, the variant or
    /// the engine chosen changed.
    pub fn reload(&self) {
        self.with_queue(|queue| {
            queue.reload = true;
            queue.error = None;
            queue.provider = None;
        });
    }

    fn ensure_thread(&self, app: &AppHandle) {
        if self.started.swap(true, Ordering::SeqCst) {
            return;
        }
        let shared = self.shared.clone();
        let app = app.clone();
        let dir = self.dir.clone();
        let spawned = std::thread::Builder::new().name("manga-ocr".into()).spawn(move || run(&app, &shared, &dir));
        if let Err(error) = spawned {
            log::error!("OCR thread did not start: {error}");
            self.started.store(false, Ordering::SeqCst);
        }
    }

    /// The reader shows `visible` and has no text for them: read them now,
    /// and the next pages after. Read-ahead for other volumes is dropped.
    pub fn request_pages(&self, app: &AppHandle, volume_id: &str, visible: &[i64], ahead: &[i64]) {
        self.ensure_thread(app);
        self.with_queue(|queue| {
            queue.drop_ahead_except(volume_id);
            for &page in visible {
                queue.push(volume_id, page, Priority::Visible, Work::Page);
            }
            for &page in ahead {
                queue.push(volume_id, page, Priority::Ahead, Work::Page);
            }
        });
    }

    /// Queues `pages` of a volume as a run the UI follows. Pages already
    /// queued join it.
    pub fn process_volume(&self, app: &AppHandle, volume_id: &str, title: &str, pages: &[i64]) {
        self.ensure_thread(app);
        self.with_queue(|queue| {
            for &page in pages {
                queue.push(volume_id, page, Priority::Volume, Work::Page);
            }
            queue.runs.insert(
                volume_id.to_string(),
                OcrVolumeRun { volume_id: volume_id.to_string(), title: title.to_string(), done: 0, total: pages.len() as i64, failed: 0 },
            );
        });
        emit_status(app);
    }

    /// Stops a run: its pages still waiting are dropped (the one being read
    /// finishes).
    pub fn cancel_volume(&self, app: &AppHandle, volume_id: &str) -> bool {
        let cancelled = self.with_queue(|queue| {
            queue.drop_volume(volume_id, Priority::Volume);
            queue.runs.remove(volume_id).is_some()
        });
        emit_status(app);
        cancelled
    }

    /// Reads the text inside one box of a page, before anything else queued.
    /// Blocks until it is read: call it off the async runtime.
    pub fn recognize_region(&self, app: &AppHandle, volume_id: &str, page: i64, bbox: [f64; 4]) -> Result<String, String> {
        self.ensure_thread(app);
        let (reply, answer) = mpsc::channel();
        self.with_queue(|queue| queue.push(volume_id, page, Priority::Region, Work::Region { bbox, reply }));
        answer.recv().map_err(|_| "error".to_string())?
    }

    /// Reads the text inside `bbox` of an image that is not a manga page (a Quick
    /// Shot of the game), with the engine the settings chose, before any page.
    /// Blocks until it is read: call it off the async runtime.
    pub fn recognize_image(&self, app: &AppHandle, image: image::DynamicImage, bbox: [f64; 4]) -> Result<String, String> {
        self.ensure_thread(app);
        let (reply, answer) = mpsc::channel();
        let image = std::sync::Arc::new(image);
        self.with_queue(|queue| queue.push("", -1, Priority::Region, Work::Image { image, bbox, reply }));
        answer.recv().map_err(|_| "error".to_string())?
    }

    /// Every line of a screen capture, each character placed (meikiocr when it
    /// is installed, which knows where each one is; otherwise the engine of the
    /// settings, whose lines share their length evenly). Blocks: call it off the
    /// async runtime.
    pub fn recognize_lines(&self, app: &AppHandle, image: image::DynamicImage) -> Result<Vec<crate::overlay_align::ScreenLine>, String> {
        self.ensure_thread(app);
        let meiki = self.installed(Models::Meiki);
        let (reply, answer) = mpsc::channel();
        let image = std::sync::Arc::new(image);
        self.with_queue(|queue| queue.push("", -1, Priority::Region, Work::Lines { image, meiki, reply }));
        answer.recv().map_err(|_| "error".to_string())?
    }

    /// "Test connection": sends owocr on `port` a small image, through the
    /// queue (after a region, before pages). Blocks until it answers or times
    /// out: call it off the async runtime.
    pub fn probe_owocr(&self, app: &AppHandle, port: u16) -> owocr::OwocrProbe {
        self.ensure_thread(app);
        let (reply, answer) = mpsc::channel();
        self.with_queue(|queue| queue.push("", -1, Priority::Region, Work::Probe { port, reply }));
        answer.recv().unwrap_or_else(|_| owocr::OwocrProbe {
            url: format!("ws://127.0.0.1:{port}"),
            ok: false,
            code: "error".into(),
            line_boxes: false,
            millis: 0,
        })
    }

    /// Pages of a volume waiting in the queue, for the reader.
    pub fn queued_pages(&self, volume_id: &str) -> Vec<i64> {
        let queue = self.shared.0.lock().unwrap();
        let mut pages: Vec<i64> = queue.queued_pages(volume_id).into_iter().collect();
        if let Some((volume, page)) = &queue.current {
            if volume == volume_id {
                pages.push(*page);
            }
        }
        pages.sort_unstable();
        pages.dedup();
        pages
    }

    /// Stops the thread (the app is closing).
    pub fn shutdown(&self) {
        self.with_queue(|queue| queue.stopping = true);
    }
}

/// What a job is read with, as settings say when it starts. Waits for the
/// settings lock (this is the OCR thread, never the async runtime): falling
/// back to a default would swap the engine the user chose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Choice {
    Builtin(Variant),
    Meiki,
    Owocr(u16),
}

fn choice(app: &AppHandle) -> Choice {
    let state = app.state::<AppState>();
    let settings = state.settings.blocking_read();
    match settings.manga_ocr_engine {
        OcrEngine::Builtin => Choice::Builtin(settings.manga_ocr_variant),
        OcrEngine::Meiki => Choice::Meiki,
        OcrEngine::Owocr => Choice::Owocr(settings.manga_owocr_port),
    }
}

pub fn emit_status(app: &AppHandle) {
    let state = app.state::<AppState>();
    if let Some(service) = state.manga.ocr.get() {
        let Ok(settings) = state.settings.try_read() else { return };
        let status = service.status(settings.manga_ocr_engine, settings.manga_ocr_variant);
        drop(settings);
        let _ = app.emit(STATUS_EVENT, status);
    }
}

fn set(shared: &Shared, f: impl FnOnce(&mut Queue)) {
    f(&mut shared.0.lock().unwrap());
}

/// A built-in engine, loaded.
enum Loaded {
    MangaOcr(engine::Engine),
    Meiki(meiki::Engine),
}

impl Loaded {
    fn load(dir: &Path, choice: Choice) -> Result<Loaded, String> {
        match choice {
            Choice::Meiki => meiki::Engine::load(dir).map(Loaded::Meiki),
            Choice::Builtin(variant) => engine::Engine::load(dir, variant).map(Loaded::MangaOcr),
            Choice::Owocr(_) => Err("error".into()),
        }
    }

    fn is(&self, choice: Choice) -> bool {
        matches!((self, choice), (Loaded::MangaOcr(_), Choice::Builtin(_)) | (Loaded::Meiki(_), Choice::Meiki))
    }

    fn provider(&self) -> engine::Provider {
        match self {
            Loaded::MangaOcr(engine) => engine.provider,
            Loaded::Meiki(engine) => engine.provider,
        }
    }

    fn recognizer(&mut self) -> Recognizer<'_> {
        match self {
            Loaded::MangaOcr(engine) => Recognizer::Builtin(engine),
            Loaded::Meiki(engine) => Recognizer::Meiki(engine),
        }
    }
}

/// The OCR thread: takes jobs until the app closes.
fn run(app: &AppHandle, shared: &Shared, dir: &Path) {
    let mut engine: Option<Loaded> = None;
    let mut owocr_client: Option<owocr::Client> = None;
    loop {
        let job = match worker::next(shared, engine.is_none() && owocr_client.is_none()) {
            Ok(job) => job,
            Err(true) => return,
            Err(false) => {
                // Nothing to do for a while: give the memory (and owocr's
                // connection) back.
                engine = None;
                owocr_client = None;
                set(shared, |queue| queue.provider = None);
                emit_status(app);
                continue;
            }
        };
        if let Work::Probe { port, reply } = &job.work {
            // Its own connection: the test is for the port typed in settings.
            let probe = owocr::probe(*port, owocr::PROBE_TIMEOUT);
            set(shared, |queue| queue.current = None);
            let _ = reply.send(probe);
            continue;
        }
        let reload = std::mem::take(&mut shared.0.lock().unwrap().reload);
        if reload {
            engine = None;
            owocr_client = None;
        }
        let chosen = match &job.work {
            Work::Lines { meiki: true, .. } => Choice::Meiki,
            _ => choice(app),
        };
        let result = match chosen {
            Choice::Owocr(port) => {
                // The built-in engine is not used meanwhile: its memory goes.
                engine = None;
                if owocr_client.as_ref().is_some_and(|client| client.port() != port) {
                    owocr_client = None;
                }
                let client = owocr_client.get_or_insert_with(|| owocr::Client::new(port, owocr::PAGE_TIMEOUT));
                set(shared, |queue| queue.provider = Some("owocr"));
                let result = read(app, &mut Recognizer::Owocr(client), &job);
                match &result {
                    Err(ReadError::Owocr(error)) if error.stops_queue() => {
                        log::warn!("owocr: {error}");
                        fail_queue(app, shared, job, error.code());
                        continue;
                    }
                    Err(_) => {}
                    // It answers: an earlier owocr error is over.
                    Ok(_) => set(shared, |queue| queue.error = None),
                }
                result
            }
            Choice::Builtin(_) | Choice::Meiki => {
                owocr_client = None;
                if engine.as_ref().is_some_and(|loaded| !loaded.is(chosen)) {
                    // The other built-in engine was chosen: this one's memory goes.
                    engine = None;
                }
                if engine.is_none() {
                    set(shared, |queue| {
                        queue.loading = true;
                        queue.provider = None;
                    });
                    emit_status(app);
                    match Loaded::load(dir, chosen) {
                        Ok(loaded) => {
                            let provider = loaded.provider().name();
                            log::info!("OCR ready on {provider}");
                            set(shared, |queue| {
                                queue.loading = false;
                                queue.provider = Some(provider);
                                queue.error = None;
                            });
                            engine = Some(loaded);
                        }
                        Err(error) => {
                            log::warn!("OCR did not load: {error}");
                            set(shared, |queue| queue.loading = false);
                            fail_queue(app, shared, job, &error);
                            continue;
                        }
                    }
                    emit_status(app);
                }
                let loaded = engine.as_mut().expect("loaded above");
                let result = read(app, &mut loaded.recognizer(), &job);
                // The accelerator may have given way to the CPU.
                let provider = loaded.provider().name();
                set(shared, |queue| queue.provider = Some(provider));
                result
            }
        };
        let result = result.map_err(|error| error.to_string());
        set(shared, |queue| {
            queue.current = None;
            if let Some(run) = queue.runs.get_mut(&job.volume_id).filter(|_| job.priority == Priority::Volume) {
                match &result {
                    Ok(_) => run.done += 1,
                    Err(_) => run.failed += 1,
                }
            }
        });
        finish(app, &job, result);
        let ended = {
            let mut queue = shared.0.lock().unwrap();
            let ended: Vec<OcrVolumeRun> = queue.runs.values().filter(|run| run.done + run.failed >= run.total).cloned().collect();
            for run in &ended {
                queue.runs.remove(&run.volume_id);
            }
            ended
        };
        for run in ended {
            volume_done(app, &run);
        }
        emit_status(app);
    }
}

/// Nothing queued can be read (the engine did not load, owocr is not there):
/// say so once and empty the queue, instead of failing page after page.
fn fail_queue(app: &AppHandle, shared: &Shared, job: worker::Job, error: &str) {
    let mut failed = vec![job];
    set(shared, |queue| {
        queue.error = Some(error.to_string());
        queue.current = None;
        queue.runs.clear();
        failed.extend(queue.take_reads());
    });
    for job in failed {
        finish(app, &job, Err(error.to_string()));
    }
    emit_status(app);
}

/// What a job produced: a page's text, or a region's.
enum Read {
    Page(Option<MokuroPage>),
    Region(String),
    Lines(Vec<crate::overlay_align::ScreenLine>),
}

/// A page's lines as the aligner wants them: each shares its box evenly.
fn page_lines(page: &MokuroPage) -> Vec<crate::overlay_align::ScreenLine> {
    page.blocks
        .iter()
        .flat_map(|block| block.lines.iter().zip(&block.lines_coords).map(move |(text, quad)| {
            let xs = quad.iter().map(|p| p[0]);
            let ys = quad.iter().map(|p| p[1]);
            let bbox = [
                xs.clone().fold(f64::INFINITY, f64::min),
                ys.clone().fold(f64::INFINITY, f64::min),
                xs.fold(f64::NEG_INFINITY, f64::max),
                ys.fold(f64::NEG_INFINITY, f64::max),
            ];
            crate::overlay_align::ScreenLine::even(bbox, block.vertical, text)
        }))
        .filter(|line| line.bbox.iter().all(|v| v.is_finite()))
        .collect()
}

/// The engine a job is read with.
enum Recognizer<'a> {
    Builtin(&'a mut engine::Engine),
    Meiki(&'a mut meiki::Engine),
    Owocr(&'a mut owocr::Client),
}

enum ReadError {
    Other(String),
    Owocr(owocr::OwocrError),
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReadError::Other(error) => f.write_str(error),
            ReadError::Owocr(error) => f.write_str(error.code()),
        }
    }
}

fn other(error: impl ToString) -> ReadError {
    ReadError::Other(error.to_string())
}

impl From<&str> for ReadError {
    fn from(error: &str) -> Self {
        ReadError::Other(error.to_string())
    }
}

impl From<String> for ReadError {
    fn from(error: String) -> Self {
        ReadError::Other(error)
    }
}

/// What owocr is sent for a box the user drew: the box with a wide margin
/// (its detector misses text that touches the edge of the image), as a PNG
/// of its own, and where the box is inside it, to keep only its lines.
struct Crop {
    png: Vec<u8>,
    size: (u32, u32),
    /// The drawn box, in the crop's pixels.
    inside: [f64; 4],
}

/// `None` when the box is empty or off the page.
fn crop_png(image: &image::DynamicImage, bbox: [f64; 4]) -> Option<Crop> {
    let (w, h) = (f64::from(image.width()), f64::from(image.height()));
    if bbox.iter().any(|v| !v.is_finite()) || (bbox[2] - bbox[0]).abs() < 2.0 || (bbox[3] - bbox[1]).abs() < 2.0 {
        return None;
    }
    let margin = (0.25 * (bbox[2] - bbox[0]).abs().max((bbox[3] - bbox[1]).abs())).max(24.0);
    let x1 = (bbox[0].min(bbox[2]) - margin).clamp(0.0, w).floor();
    let y1 = (bbox[1].min(bbox[3]) - margin).clamp(0.0, h).floor();
    let x2 = (bbox[0].max(bbox[2]) + margin).clamp(0.0, w).ceil();
    let y2 = (bbox[1].max(bbox[3]) + margin).clamp(0.0, h).ceil();
    if x2 - x1 < 2.0 || y2 - y1 < 2.0 {
        return None;
    }
    let crop = image.crop_imm(x1 as u32, y1 as u32, (x2 - x1) as u32, (y2 - y1) as u32);
    let mut png = std::io::Cursor::new(Vec::new());
    crop.write_to(&mut png, image::ImageFormat::Png).ok()?;
    let inside = [bbox[0].min(bbox[2]) - x1, bbox[1].min(bbox[3]) - y1, bbox[0].max(bbox[2]) - x1, bbox[1].max(bbox[3]) - y1];
    Some(Crop { png: png.into_inner(), size: (crop.width(), crop.height()), inside })
}

/// The text inside `bbox` of `image`, with whichever engine is loaded.
fn read_box(recognizer: &mut Recognizer, image: &image::DynamicImage, bbox: [f64; 4]) -> Result<Read, ReadError> {
    match recognizer {
        Recognizer::Builtin(engine) => Ok(Read::Region(engine.recognize_box(image, bbox)?)),
        Recognizer::Meiki(engine) => Ok(Read::Region(engine.recognize_box(image, bbox)?)),
        Recognizer::Owocr(client) => {
            let crop = crop_png(image, bbox).ok_or("bad-box")?;
            let result = client.recognize(&crop.png, crop.size).map_err(ReadError::Owocr)?;
            Ok(Read::Region(owocr::to_text(&result, crop.inside)))
        }
    }
}

fn read(app: &AppHandle, recognizer: &mut Recognizer, job: &worker::Job) -> Result<Read, ReadError> {
    if let Work::Image { image, bbox, .. } = &job.work {
        return read_box(recognizer, image, *bbox);
    }
    if let Work::Lines { image, .. } = &job.work {
        return Ok(Read::Lines(match recognizer {
            Recognizer::Meiki(engine) => engine.recognize_screen(image)?,
            Recognizer::Builtin(engine) => page_lines(&engine.recognize_page(image, "")?),
            Recognizer::Owocr(client) => {
                let mut png = std::io::Cursor::new(Vec::new());
                image.write_to(&mut png, image::ImageFormat::Png).map_err(other)?;
                let result = client.recognize(png.get_ref(), (image.width(), image.height())).map_err(ReadError::Owocr)?;
                page_lines(&owocr::to_page(&result, ""))
            }
        }));
    }
    let state = app.state::<AppState>();
    if matches!(job.work, Work::Page) && state.db.manga_page_text_engine(&job.volume_id, job.page).map_err(other)?.is_some() {
        // Read already (or corrected by hand): nothing to redo.
        return Ok(Read::Page(None));
    }
    let location = state.db.manga_volume_location(&job.volume_id).map_err(other)?.ok_or("not-found")?;
    let index = usize::try_from(job.page).map_err(|_| "not-found")?;
    let name = location.pages.get(index).ok_or("not-found")?.clone();
    let remote = state.manga.remote();
    let bytes = super::protocol::page_bytes(remote.as_deref(), &location, index).ok_or("unreadable")?;
    let image = image::load_from_memory(&bytes).map_err(other)?;
    match &job.work {
        Work::Page => {
            let (page, tag) = match recognizer {
                Recognizer::Builtin(engine) => (engine.recognize_page(&image, &name)?, ENGINE_BUILTIN),
                Recognizer::Meiki(engine) => (engine.recognize_page(&image, &name)?, ENGINE_MEIKI),
                // The page as it is: every format the library reads, Pillow
                // opens too.
                Recognizer::Owocr(client) => {
                    let result = client.recognize(&bytes, (image.width(), image.height())).map_err(ReadError::Owocr)?;
                    (owocr::to_page(&result, &name), ENGINE_OWOCR)
                }
            };
            let json = serde_json::to_string(&page).map_err(other)?;
            let had_text = state.db.manga_volume(&job.volume_id).ok().flatten().is_some_and(|volume| volume.ocr_state != "none");
            state.db.set_manga_page_text(&job.volume_id, job.page, &json, tag).map_err(other)?;
            if !had_text {
                // The volume has text now: the library shows it.
                let _ = app.emit(super::library::LIBRARY_CHANGED, ());
            }
            Ok(Read::Page(Some(page)))
        }
        Work::Region { bbox, .. } => read_box(recognizer, &image, *bbox),
        Work::Image { .. } | Work::Lines { .. } | Work::Probe { .. } => Err(ReadError::Other("error".into())),
    }
}

fn finish(app: &AppHandle, job: &worker::Job, result: Result<Read, String>) {
    match (&job.work, result) {
        (Work::Region { reply, .. } | Work::Image { reply, .. }, Ok(Read::Region(text))) => {
            let _ = reply.send(Ok(text));
        }
        (Work::Lines { reply, .. }, Ok(Read::Lines(lines))) => {
            let _ = reply.send(Ok(lines));
        }
        (Work::Lines { reply, .. }, Err(error)) => {
            let _ = reply.send(Err(error));
        }
        (Work::Region { reply, .. } | Work::Image { reply, .. }, Err(error)) => {
            let _ = reply.send(Err(error));
        }
        (Work::Page, Ok(Read::Page(page))) => {
            if let Some(page) = page {
                super::session::page_text_changed(app, &job.volume_id, job.page, Some(page));
            }
            let _ = app.emit(PAGE_EVENT, OcrPage { volume_id: job.volume_id.clone(), page: job.page, ok: true });
        }
        (Work::Page, Err(error)) => {
            log::warn!("OCR of {}/{} failed: {error}", job.volume_id, job.page);
            let _ = app.emit(PAGE_EVENT, OcrPage { volume_id: job.volume_id.clone(), page: job.page, ok: false });
        }
        _ => {}
    }
}

/// A whole volume is read: the library shows it, and a notification says so.
fn volume_done(app: &AppHandle, run: &OcrVolumeRun) {
    let _ = app.emit(super::library::LIBRARY_CHANGED, ());
    let state = app.state::<AppState>();
    let Ok(settings) = state.settings.try_read() else { return };
    if settings.notifications {
        let lang = settings.language.as_str();
        crate::notifications::show(app, crate::i18n::ocr_done_title(lang), &crate::i18n::ocr_done_body(lang, &run.title, run.done, run.failed));
    }
}

/// The pages of a volume with no text at all (no `.mokuro` page, nothing
/// stored), and its title for the UI, as "series — volume".
pub fn pages_without_text(
    db: &crate::db::Db,
    remote: Option<&super::webdav::remote::Remote>,
    volume_id: &str,
) -> Result<(String, Vec<i64>), String> {
    // A remote archive opened for the first time: its pages first.
    if let (Some(remote), Some(location)) = (remote, db.manga_volume_location(volume_id).map_err(|e| e.to_string())?) {
        if super::store::is_served_format(&location.format) && location.pages.is_empty() {
            remote.ensure_index(&location).map_err(|e| e.code().to_string())?;
        }
    }
    let volume = db.manga_volume(volume_id).map_err(|e| e.to_string())?.ok_or("not-found")?;
    let series = db.manga_series(&volume.series_id).map_err(|e| e.to_string())?.ok_or("not-found")?;
    let text = super::mokuro::volume_text(db, remote, volume_id)?;
    let pages = text.iter().enumerate().filter(|(_, page)| page.is_none()).map(|(index, _)| index as i64).collect();
    Ok((format!("{} — {}", series.title, volume.title), pages))
}

/// Stores a page as the user corrected it (engine `manual`: it wins over a
/// `.mokuro` and the OCR never redoes it), and lets the session count it.
pub fn save_edited_page(app: &AppHandle, volume_id: &str, page: i64, image: (f64, f64), blocks: &[layout::EditedBlock]) -> Result<MokuroPage, String> {
    let state = app.state::<AppState>();
    let location = state.db.manga_volume_location(volume_id).map_err(|e| e.to_string())?.ok_or("not-found")?;
    let name = usize::try_from(page).ok().and_then(|index| location.pages.get(index)).ok_or("not-found")?;
    let edited = layout::edited_page(name, image, blocks)?;
    let json = serde_json::to_string(&edited).map_err(|e| e.to_string())?;
    state.db.set_manga_page_text(volume_id, page, &json, super::store::ENGINE_MANUAL).map_err(|e| e.to_string())?;
    super::session::page_text_changed(app, volume_id, page, Some(edited.clone()));
    let _ = app.emit(PAGE_EVENT, OcrPage { volume_id: volume_id.to_string(), page, ok: true });
    let _ = app.emit(super::library::LIBRARY_CHANGED, ());
    Ok(edited)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drawn_box_goes_to_owocr_as_its_own_png_with_a_margin() {
        let page = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(400, 600, image::Rgb([255, 255, 255])));
        // Drawn from bottom right to top left.
        let crop = crop_png(&page, [300.0, 300.0, 200.0, 100.0]).unwrap();
        // 100 × 200 plus a quarter of 200 on every side.
        assert_eq!(crop.size, (200, 300));
        assert_eq!(crop.inside, [50.0, 50.0, 150.0, 250.0]);
        let decoded = image::load_from_memory(&crop.png).unwrap();
        assert_eq!((decoded.width(), decoded.height()), crop.size);
        // At the edge: cut to the page, at least 24 px around.
        let edge = crop_png(&page, [380.0, 0.0, 400.0, 50.0]).unwrap();
        assert_eq!(edge.size, (44, 74));
        assert_eq!(edge.inside, [24.0, 0.0, 44.0, 50.0]);
        assert!(crop_png(&page, [10.0, 10.0, 10.5, 10.5]).is_none());
        assert!(crop_png(&page, [f64::NAN, 0.0, 10.0, 10.0]).is_none());
        assert!(crop_png(&page, [500.0, 700.0, 600.0, 800.0]).is_none());
    }
}
