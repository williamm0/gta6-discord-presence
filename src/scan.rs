//! Finds the running game among the PC's processes.
use crate::launcher::Launcher;
use crate::{clock, settings, win};
use std::collections::BTreeSet;
use std::path::PathBuf;

/// The running game: one process, told apart from a later one with the same pid by its start time.
pub struct Game {
    pub pid: u32,
    /// Unix milliseconds.
    pub start_ms: i64,
    /// Its program file.
    pub program: Option<PathBuf>,
    /// None when Windows doesn't let us open it: it runs as administrator.
    pub process: Option<win::Process>,
    started: u64, // as Windows gives it, 0 when unknown
}

impl Game {
    fn new(pid: u32, process: Option<win::Process>) -> Game {
        let started = process.as_ref().and_then(win::Process::started);
        Game {
            pid,
            start_ms: started.map_or_else(clock::now_ms, unix_ms),
            program: process.as_ref().and_then(win::Process::path),
            process,
            started: started.unwrap_or(0),
        }
    }

    /// This program, standing in for the game.
    pub fn this_process() -> Game {
        Game { pid: std::process::id(), start_ms: clock::now_ms(), program: None, process: None, started: 0 }
    }

    pub fn is_same(&self, other: &Game) -> bool {
        self.pid == other.pid && self.started == other.started
    }
}

/// 100 ns since 1601 as milliseconds since 1970.
fn unix_ms(ticks: u64) -> i64 {
    i64::try_from(ticks / 10_000).unwrap_or(i64::MAX).saturating_sub(11_644_473_600_000)
}

/// One look at the process list.
#[derive(Default)]
pub struct Seen {
    pub launcher: bool,
    pub game: Option<Game>,
}

pub struct Scanner {
    launchers: Vec<String>,
    /// Processes of other names whose command line has been looked at: pid and parent's pid.
    looked_at: BTreeSet<(u32, u32)>,
}

impl Scanner {
    pub fn new(launcher: Option<&Launcher>) -> Scanner {
        let own = launcher.filter(|l| l.can_be_watched()).and_then(Launcher::file_name);
        let launchers = own.into_iter().chain([settings::LAUNCHER_EXE]).map(str::to_owned).collect();
        Scanner { launchers, looked_at: BTreeSet::new() }
    }

    /// `known`: the game found last time, when it couldn't be opened. It stays the game while it lives.
    pub fn scan(&mut self, known: Option<u32>) -> std::io::Result<Seen> {
        let me = std::process::id();
        let mut seen = Seen::default();
        let mut here = BTreeSet::new();
        let mut best = None;
        for listed in win::processes()? {
            let pid = listed.pid;
            let named = |name: &str| listed.name.eq_ignore_ascii_case(name);
            let is_player = named(settings::PLAYER_EXE);
            if !is_player && self.launchers.iter().any(|l| named(l)) {
                seen.launcher = true;
                continue;
            }
            if !is_player {
                // A program of another name may play the game too. It is looked at only once.
                let key = (pid, listed.parent);
                here.insert(key);
                if pid == me || self.looked_at.contains(&key) {
                    continue;
                }
            }
            let process = win::Process::open(pid).ok();
            let command_line = process.as_ref().and_then(win::Process::command_line).filter(|c| !c.is_empty());
            let playing = match (command_line, is_player) {
                (Some(c), true) => plays(&split(&c)),
                (Some(c), false) => {
                    let args = split(&c);
                    plays(&args) && args.get(2).is_some_and(|a| is_title(a))
                }
                // Not readable: it runs as administrator. A launcher may do that for the other jobs,
                // which have no window, so only one with a real window counts.
                (None, true) => known == Some(pid) || win::has_game_window(pid),
                (None, false) => false,
            };
            if !playing || process.as_ref().is_some_and(|p| !p.is_alive()) {
                continue;
            }
            // Two at once: keep the one already shown, else the usual program, else the one that started first.
            let game = Game::new(pid, process);
            let rank = (known != Some(pid), !is_player, game.start_ms);
            if best.is_none_or(|b| rank < b) {
                best = Some(rank);
                seen.game = Some(game);
            }
        }
        self.looked_at = here;
        Ok(seen)
    }
}

/// larp.exe also does other jobs: "precompile --progress" (shaders), "nvprofile", "clean-cache".
/// Only "larp.exe run <game> ... --execute ... -- <game's own arguments>" plays.
fn plays(args: &[String]) -> bool {
    match args {
        [_, run, _, ..] if run.eq_ignore_ascii_case("run") => {
            args.iter().skip(2).take_while(|a| *a != "--").any(|a| a == "--execute")
        }
        _ => false,
    }
}

fn is_title(path: &str) -> bool {
    path.rsplit(['\\', '/']).next().is_some_and(|name| name.eq_ignore_ascii_case(settings::TITLE_EXE))
}

/// A command line's arguments, by the rules of CommandLineToArgvW.
fn split(line: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut chars = line.chars().peekable();

    // The program: up to the closing quote or the first blank; backslashes mean nothing special.
    let quoted = chars.next_if_eq(&'"').is_some();
    let mut program = String::new();
    while let Some(c) = chars.next_if(|&c| if quoted { c != '"' } else { c > ' ' }) {
        program.push(c);
    }
    chars.next();
    args.push(program);

    loop {
        while chars.next_if(|&c| c == ' ' || c == '\t').is_some() {}
        if chars.peek().is_none() {
            return args;
        }
        let mut arg = String::new();
        let mut in_quotes = false;
        loop {
            let mut slashes = 0;
            while chars.next_if_eq(&'\\').is_some() {
                slashes += 1;
            }
            if chars.next_if_eq(&'"').is_some() {
                // Before a quote two backslashes make one, and an odd one makes the quote plain text.
                arg.extend(std::iter::repeat_n('\\', slashes / 2));
                if slashes % 2 == 1 || (in_quotes && chars.next_if_eq(&'"').is_some()) {
                    arg.push('"');
                } else {
                    in_quotes = !in_quotes;
                }
                continue;
            }
            arg.extend(std::iter::repeat_n('\\', slashes));
            match chars.next_if(|&c| in_quotes || (c != ' ' && c != '\t')) {
                Some(c) => arg.push(c),
                None => break,
            }
        }
        args.push(arg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playing(line: &str) -> bool {
        plays(&split(line))
    }

    #[test]
    fn splits_like_windows() {
        for (line, expected) in [
            (
                r#""C:\a b\larp.exe" run "D:\g m\x.exe" --execute"#,
                vec![r"C:\a b\larp.exe", "run", r"D:\g m\x.exe", "--execute"],
            ),
            ("larp.exe  run\tx", vec!["larp.exe", "run", "x"]),
            ("larp.exe", vec!["larp.exe"]),
            ("larp.exe ", vec!["larp.exe"]),
            (r#"a "b c\" d" e"#, vec!["a", r#"b c" d"#, "e"]),
            (r#"a "b\\" c"#, vec!["a", r"b\", "c"]),
            (r#"a b\\c "" d"#, vec!["a", r"b\\c", "", "d"]),
            (r#"a "unclosed arg"#, vec!["a", "unclosed arg"]),
            (r#"a x"y z"w"#, vec!["a", "xy zw"]),
            (r"a \", vec!["a", r"\"]),
            ("", vec![""]),
        ] {
            assert_eq!(split(line), expected, "{line}");
        }
    }

    #[test]
    fn every_known_way_to_play() {
        for line in [
            r#""C:\p\bin\larp.exe" run "D:\g\game_scarlett_master.exe" --execute -- -skipToIIS"#,
            r#""C:\p\bin\larp.exe" run "D:\g\game_scarlett_master.exe" --execute --console series-s --stream-budget 2000 -- -skipToIIS"#,
            r#"C:\p\bin\larp.exe run "D:\g\game_scarlett_master.exe" --console series-s --execute -- -skipToIIS"#,
            r"larp.exe RUN D:\g\game_scarlett_master.exe --execute",
            r"larp.exe run D:\g\game_scarlett_master.exe --execute --",
        ] {
            assert!(playing(line), "{line}");
        }
    }

    #[test]
    fn other_jobs_do_not_count() {
        for line in [
            "",
            "larp.exe",
            "larp.exe run",
            "larp.exe --execute",
            "larp.exe run --help",
            "larp.exe precompile --progress",
            r"larp.exe precompile D:\g\game_scarlett_master.exe --execute",
            "larp.exe nvprofile --execute run",
            "larp.exe clean-cache",
            r"larp.exe run D:\g\game_scarlett_master.exe",
            r"larp.exe run D:\g\game_scarlett_master.exe -- --execute",
            r"larp.exe run D:\g\game_scarlett_master.exe --Execute",
            r"larp.exe --verbose run D:\g\game_scarlett_master.exe --execute",
        ] {
            assert!(!playing(line), "{line}");
        }
    }

    #[test]
    fn the_title_by_any_path() {
        for path in ["game_scarlett_master.exe", r"D:\g\GAME_scarlett_master.EXE", "D:/g/game_scarlett_master.exe"] {
            assert!(is_title(path), "{path}");
        }
        for path in ["", "x.exe", r"D:\game_scarlett_master.exe\x.exe", "not_game_scarlett_master.exe"] {
            assert!(!is_title(path), "{path}");
        }
    }

    #[test]
    fn start_time() {
        assert_eq!(unix_ms(116_444_736_000_000_000), 0);
        assert_eq!(unix_ms(116_444_736_012_345_678), 1234);
        assert!(unix_ms(u64::MAX) > 0);
    }

    #[test]
    fn other_programs_are_looked_at_once() {
        let mut scanner = Scanner::new(None);
        scanner.scan(None).unwrap();
        assert!(scanner.looked_at.iter().any(|&(pid, _)| pid == std::process::id()));
    }
}
