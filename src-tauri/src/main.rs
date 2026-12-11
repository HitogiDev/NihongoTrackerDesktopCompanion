// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // The same executable is also the guard that pauses a game during a
    // lookup and always resumes it (`game_pause`).
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() == Some(std::ffi::OsStr::new(nt_companion_lib::game_pause::GUARD_ARG)) {
        if let Some(journal) = args.next() {
            nt_companion_lib::game_pause::run_guard(journal.into());
        }
        return;
    }
    nt_companion_lib::run()
}
