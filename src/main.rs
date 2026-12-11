// Shows "Grand Theft Auto VI" in Discord while the game runs.
// Talks only to the local Discord app over its named pipe. No login, no token, no network.
#![cfg_attr(not(test), windows_subsystem = "windows")]
#![allow(non_snake_case)] // the program's file name
#![deny(unsafe_code)]
// Nothing read from outside may make the program panic.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing))]

mod clock;
mod discord;
mod frames;
mod game_log;
mod json;
mod launcher;
mod log;
mod presence;
mod saves;
mod scan;
mod settings;
mod state;
#[allow(unsafe_code)]
mod win;

use launcher::Launcher;
use presence::Presence;
use scan::Game;
use std::process::ExitCode;
use std::time::Instant;

fn main() -> ExitCode {
    ExitCode::from(run())
}

fn run() -> u8 {
    let test = std::env::args_os().any(|a| a == "--test");
    let launcher = Launcher::read();

    let _only = match win::single_copy(settings::MUTEX) {
        Ok(Some(held)) => held,
        Ok(None) => {
            // Another copy is already watching; a second double-click still opens the launcher.
            if test {
                log::write("--test: another copy is already running, close it first");
                return 1;
            }
            if let Some(launcher) = &launcher
                && let Ok(now) = scan::look(Some(launcher))
                && !now.launcher
                && now.game.is_none()
            {
                launcher.start();
            }
            return 0;
        }
        Err(e) => {
            log::write(&format!("fatal: {e}"));
            return 1;
        }
    };
    log::write(if test { "started (--test)" } else { "started" });
    let code = if test { run_test(launcher) } else { run_normal(launcher) };
    log::write("exit");
    code
}

fn run_normal(launcher: Option<Launcher>) -> u8 {
    if let Some(launcher) = &launcher
        && let Ok(now) = scan::look(Some(launcher))
        && !now.launcher
        && now.game.is_none()
        && !launcher.start()
    {
        return 1;
    }

    // Without a launcher to watch, only the game counts, and it gets longer to come.
    let watched = launcher.as_ref().is_some_and(Launcher::can_be_watched);
    let patience = if watched { settings::QUIT_AFTER } else { settings::QUIT_AFTER_NO_LAUNCHER };
    let mut presence = Presence::new();
    let mut last_seen = Instant::now();
    let mut told = String::new();
    loop {
        if presence.game_is_alive() {
            last_seen = Instant::now();
        } else {
            match scan::look(launcher.as_ref()) {
                Ok(now) => {
                    if now.game.is_some() || (watched && now.launcher) {
                        last_seen = Instant::now();
                    }
                    presence.set_game(now.game);
                    told.clear();
                }
                Err(e) => {
                    last_seen = Instant::now(); // unknown is not "gone"
                    let problem = format!("process list failed: {e}");
                    if problem != told {
                        log::write(&problem);
                    }
                    told = problem;
                    std::thread::sleep(settings::POLL); // a game that has ended would end the wait below at once
                }
            }
        }
        presence.keep_shown();
        if last_seen.elapsed() >= patience {
            break;
        }
        presence.wait(settings::POLL);
    }
    presence.set_game(None);
    log::write(if watched { "launcher and game both closed" } else { "no game for a while" });
    0
}

fn run_test(launcher: Option<Launcher>) -> u8 {
    let me = match Game::this_process() {
        Ok(me) => me,
        Err(e) => {
            log::write(&format!("fatal: {e}"));
            return 1;
        }
    };
    let mut presence = Presence::new();
    presence.set_game(Some(me));
    // No game, so no save of this session: take the newest there is, to try the text with a true one.
    presence.use_any_save(launcher.as_ref().and_then(Launcher::folder));
    let began = Instant::now();
    loop {
        presence.keep_shown();
        let left = settings::TEST_LENGTH.saturating_sub(began.elapsed());
        if left.is_zero() {
            break;
        }
        presence.wait(left.min(settings::POLL));
    }
    presence.set_game(None);
    let passed = presence.shown_once();
    log::write(if passed { "--test: passed" } else { "--test: FAILED, Discord never accepted it" });
    if passed { 0 } else { 2 }
}
