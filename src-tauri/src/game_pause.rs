//! Pausing the game while a word is looked up in the reading overlay
//! (`reading_overlay.pause_game_on_lookup`, off by default, experimental).
//! The idea is kimochi's (hamstu/kimochi, GPL-3.0); the code is ours.
//!
//! A frozen game is the worst way this can fail, so the app never suspends
//! anything itself: a **guard**, this same executable started with
//! `--game-pause-guard <journal>`, does. It resumes everything when it is told
//! to, when the app stops sending heartbeats (3 s), when its stdin closes
//! (the app quit or crashed), after 10 minutes paused whatever happens, when
//! it panics, and on starting, for whatever its journal says a previous guard
//! left suspended. A process is identified by pid and start time, so a reused
//! pid is never touched.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};

/// Without a heartbeat this long the guard resumes the game.
const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(3);
/// The app sends one this often while paused.
const HEARTBEAT_EVERY: Duration = Duration::from_millis(1000);
/// No lookup lasts this long: resume anyway.
const MAX_PAUSE: Duration = Duration::from_secs(600);

pub const GUARD_ARG: &str = "--game-pause-guard";

// ── the guard's decisions (pure) ────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    pub pid: u32,
    /// Start time of the process, so a reused pid is not this one.
    pub identity: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardCommand {
    Suspend(u32),
    Resume,
    Beat,
    Quit,
}

pub fn parse_command(line: &str) -> Option<GuardCommand> {
    let mut words = line.split_whitespace();
    match words.next()? {
        "suspend" => words.next()?.parse().ok().map(GuardCommand::Suspend),
        "resume" => Some(GuardCommand::Resume),
        "beat" => Some(GuardCommand::Beat),
        "quit" => Some(GuardCommand::Quit),
        _ => None,
    }
}

/// Never these: nothing, init, the guard itself or the app that started it.
pub fn may_suspend(pid: u32, own: u32, parent: u32) -> bool {
    pid > 1 && pid != own && pid != parent
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Suspend(u32),
    Resume(Target),
}

#[derive(Debug, Default)]
pub struct Guard {
    pub suspended: Option<(Target, Instant)>,
    pub last_beat: Option<Instant>,
}

impl Guard {
    /// What to do for `command`. `identity` reads a pid's start time.
    pub fn on(&mut self, command: &GuardCommand, now: Instant, identity: impl Fn(u32) -> Option<u64>) -> Vec<Action> {
        match command {
            GuardCommand::Beat => {
                self.last_beat = Some(now);
                Vec::new()
            }
            GuardCommand::Resume | GuardCommand::Quit => self.release(),
            GuardCommand::Suspend(pid) => {
                if self.suspended.is_some_and(|(target, _)| target.pid == *pid) {
                    self.last_beat = Some(now);
                    return Vec::new();
                }
                let mut actions = self.release();
                if let Some(identity) = identity(*pid) {
                    self.suspended = Some((Target { pid: *pid, identity }, now));
                    self.last_beat = Some(now);
                    actions.push(Action::Suspend(*pid));
                }
                actions
            }
        }
    }

    /// Called often: resumes a game the app stopped caring about.
    pub fn tick(&mut self, now: Instant) -> Vec<Action> {
        let Some((_, since)) = self.suspended else { return Vec::new() };
        let silent = self.last_beat.is_none_or(|beat| now.duration_since(beat) > HEARTBEAT_TIMEOUT);
        if silent || now.duration_since(since) > MAX_PAUSE {
            return self.release();
        }
        Vec::new()
    }

    fn release(&mut self) -> Vec<Action> {
        self.suspended.take().map(|(target, _)| vec![Action::Resume(target)]).unwrap_or_default()
    }
}

/// The journal: what is suspended right now, for a guard that starts after
/// one that died (`<pid> <identity>`).
pub fn journal_line(target: Target) -> String {
    format!("{} {}\n", target.pid, target.identity)
}

pub fn parse_journal(text: &str) -> Option<Target> {
    let mut words = text.split_whitespace();
    Some(Target { pid: words.next()?.parse().ok()?, identity: words.next()?.parse().ok()? })
}

// ── the guard process ───────────────────────────────────────────────────

fn resume(target: Target) {
    // Only the process that was suspended: same pid and same start.
    if crate::platform::process_identity(target.pid) == Some(target.identity) {
        crate::platform::resume_process(target.pid);
    }
}

/// The guard's whole life. Never returns with anything still suspended.
pub fn run_guard(journal: PathBuf) {
    if let Some(target) = std::fs::read_to_string(&journal).ok().as_deref().and_then(parse_journal) {
        resume(target);
    }
    let _ = std::fs::remove_file(&journal);

    let state = std::sync::Arc::new(Mutex::new(Guard::default()));
    {
        // A panic anywhere below still resumes the game.
        let state = state.clone();
        let journal = journal.clone();
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if let Ok(mut guard) = state.try_lock() {
                for action in guard.on(&GuardCommand::Quit, Instant::now(), |_| None) {
                    if let Action::Resume(target) = action { resume(target); }
                }
            }
            let _ = std::fs::remove_file(&journal);
            previous(info);
        }));
    }

    let (sender, receiver) = std::sync::mpsc::channel::<Option<GuardCommand>>();
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        for line in stdin.lock().lines() {
            let Ok(line) = line else { break };
            if let Some(command) = parse_command(&line) {
                if sender.send(Some(command)).is_err() { return; }
            }
        }
        let _ = sender.send(None);
    });

    let own = std::process::id();
    let parent = parent_pid();
    loop {
        let message = receiver.recv_timeout(Duration::from_millis(250));
        let now = Instant::now();
        let (actions, done) = {
            let mut guard = state.lock().unwrap_or_else(|poison| poison.into_inner());
            match message {
                Ok(Some(command)) => {
                    let quit = command == GuardCommand::Quit;
                    let command = match command {
                        GuardCommand::Suspend(pid) if !may_suspend(pid, own, parent) => GuardCommand::Resume,
                        other => other,
                    };
                    (guard.on(&command, now, crate::platform::process_identity), quit)
                }
                Ok(None) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => (guard.on(&GuardCommand::Quit, now, |_| None), true),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => (guard.tick(now), false),
            }
        };
        for action in actions {
            match action {
                Action::Resume(target) => {
                    resume(target);
                    let _ = std::fs::remove_file(&journal);
                }
                Action::Suspend(pid) => {
                    let target = state.lock().unwrap_or_else(|poison| poison.into_inner()).suspended.map(|(target, _)| target);
                    // Written before suspending: a guard killed in between still finds it.
                    if let Some(target) = target {
                        let _ = std::fs::write(&journal, journal_line(target));
                    }
                    if !crate::platform::suspend_process(pid) {
                        log::warn!("Could not pause the game ({pid})");
                        state.lock().unwrap_or_else(|poison| poison.into_inner()).suspended = None;
                        let _ = std::fs::remove_file(&journal);
                    }
                }
            }
        }
        if done {
            return;
        }
    }
}

fn parent_pid() -> u32 {
    let mut system = sysinfo::System::new();
    let own = sysinfo::Pid::from_u32(std::process::id());
    system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[own]), true);
    system.process(own).and_then(|process| process.parent()).map(|pid| pid.as_u32()).unwrap_or(0)
}

// ── the app's side ──────────────────────────────────────────────────────

struct Client {
    child: Child,
    stdin: ChildStdin,
    paused: Option<u32>,
    beat_at: Instant,
}

static CLIENT: Mutex<Option<Client>> = Mutex::new(None);

fn journal_path(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_data_dir().ok().map(|dir| dir.join("game-pause.journal"))
}

fn spawn_guard(journal: &Path) -> Option<Client> {
    let exe = std::env::current_exe().ok()?;
    let mut command = Command::new(exe);
    command.arg(GUARD_ARG).arg(journal).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
    crate::platform::hide_child_window(&mut command);
    let mut child = command.spawn().map_err(|error| log::warn!("Could not start the game pause guard: {error}")).ok()?;
    let stdin = child.stdin.take()?;
    Some(Client { child, stdin, paused: None, beat_at: Instant::now() })
}

/// At start: a journal left behind means a game may still be paused by a
/// guard that died with the app. A new guard resumes it.
pub fn recover(app: &AppHandle) {
    let Some(journal) = journal_path(app) else { return };
    if journal.exists() {
        let mut client = CLIENT.lock().unwrap_or_else(|poison| poison.into_inner());
        if client.is_none() {
            *client = spawn_guard(&journal);
        }
    }
}

/// Makes the guard hold `want` paused (or nothing). Cheap to call often:
/// writes only on a change, and a heartbeat each second while paused.
pub fn reconcile(app: &AppHandle, want: Option<u32>) {
    let mut client = CLIENT.lock().unwrap_or_else(|poison| poison.into_inner());
    let paused = client.as_ref().and_then(|client| client.paused);
    if want.is_none() && paused.is_none() {
        return;
    }
    if want == paused {
        let Some(active) = client.as_mut() else { return };
        if active.beat_at.elapsed() >= HEARTBEAT_EVERY {
            active.beat_at = Instant::now();
            if writeln!(active.stdin, "beat").is_err() {
                // The guard is gone, and it resumed the game going.
                *client = None;
            }
        }
        return;
    }
    let alive = client.as_mut().is_some_and(|active| matches!(active.child.try_wait(), Ok(None)));
    if !alive {
        let Some(journal) = journal_path(app) else { return };
        *client = spawn_guard(&journal);
    }
    let Some(active) = client.as_mut() else { return };
    let line = match want {
        Some(pid) => format!("suspend {pid}"),
        None => "resume".to_string(),
    };
    if writeln!(active.stdin, "{line}").and_then(|_| active.stdin.flush()).is_ok() {
        active.paused = want;
        active.beat_at = Instant::now();
    } else {
        *client = None;
    }
}

/// On exit: resume now rather than wait for the guard to notice.
pub fn shutdown() {
    if let Some(mut active) = CLIENT.lock().unwrap_or_else(|poison| poison.into_inner()).take() {
        let _ = writeln!(active.stdin, "quit");
        let _ = active.stdin.flush();
        drop(active.stdin);
        let deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < deadline && matches!(active.child.try_wait(), Ok(None)) {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(pid: u32) -> Option<u64> {
        (pid != 404).then_some(1000 + u64::from(pid))
    }

    #[test]
    fn commands_are_read() {
        assert_eq!(parse_command("suspend 42"), Some(GuardCommand::Suspend(42)));
        assert_eq!(parse_command("suspend x"), None);
        assert_eq!(parse_command("beat"), Some(GuardCommand::Beat));
        assert_eq!(parse_command("nonsense"), None);
    }

    #[test]
    fn suspends_once_and_resumes_what_it_suspended() {
        let mut guard = Guard::default();
        let now = Instant::now();
        assert_eq!(guard.on(&GuardCommand::Suspend(7), now, identity), vec![Action::Suspend(7)]);
        assert!(guard.on(&GuardCommand::Suspend(7), now, identity).is_empty());
        assert_eq!(guard.on(&GuardCommand::Resume, now, identity), vec![Action::Resume(Target { pid: 7, identity: 1007 })]);
        assert!(guard.on(&GuardCommand::Resume, now, identity).is_empty());
    }

    #[test]
    fn another_game_resumes_the_first() {
        let mut guard = Guard::default();
        let now = Instant::now();
        guard.on(&GuardCommand::Suspend(7), now, identity);
        assert_eq!(guard.on(&GuardCommand::Suspend(8), now, identity),
            vec![Action::Resume(Target { pid: 7, identity: 1007 }), Action::Suspend(8)]);
    }

    #[test]
    fn a_gone_process_is_not_suspended() {
        let mut guard = Guard::default();
        assert!(guard.on(&GuardCommand::Suspend(404), Instant::now(), identity).is_empty());
        assert!(guard.suspended.is_none());
    }

    #[test]
    fn silence_resumes_the_game() {
        let mut guard = Guard::default();
        let start = Instant::now();
        guard.on(&GuardCommand::Suspend(7), start, identity);
        assert!(guard.tick(start + Duration::from_secs(2)).is_empty());
        guard.on(&GuardCommand::Beat, start + Duration::from_secs(2), identity);
        assert!(guard.tick(start + Duration::from_secs(4)).is_empty());
        assert_eq!(guard.tick(start + Duration::from_secs(6)).len(), 1);
    }

    #[test]
    fn heartbeats_do_not_keep_it_paused_forever() {
        let mut guard = Guard::default();
        let start = Instant::now();
        guard.on(&GuardCommand::Suspend(7), start, identity);
        let late = start + MAX_PAUSE + Duration::from_secs(1);
        guard.on(&GuardCommand::Beat, late, identity);
        assert_eq!(guard.tick(late).len(), 1);
    }

    #[test]
    fn never_itself_its_parent_or_init() {
        assert!(may_suspend(500, 10, 20));
        assert!(!may_suspend(10, 10, 20));
        assert!(!may_suspend(20, 10, 20));
        assert!(!may_suspend(1, 10, 20));
        assert!(!may_suspend(0, 10, 20));
    }

    #[test]
    fn the_journal_round_trips() {
        let target = Target { pid: 7, identity: 123456789 };
        assert_eq!(parse_journal(&journal_line(target)), Some(target));
        assert_eq!(parse_journal("garbage"), None);
    }
}
