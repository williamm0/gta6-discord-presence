//! Finds the running game among the PC's processes.
use crate::launcher::Launcher;
use crate::{clock, settings, win};
use std::path::PathBuf;

/// The running game: one process. Keeping it open keeps its pid from being given to another one.
pub struct Game {
    pub pid: u32,
    /// Unix milliseconds.
    pub start_ms: i64,
    /// Its program file.
    pub program: Option<PathBuf>,
    pub process: win::Process,
}

impl Game {
    fn new(pid: u32, process: win::Process) -> Game {
        let start_ms = process.started().map_or_else(clock::now_ms, unix_ms);
        Game { pid, start_ms, program: process.path(), process }
    }

    /// This program, standing in for the game.
    pub fn this_process() -> std::io::Result<Game> {
        let pid = std::process::id();
        Ok(Game::new(pid, win::Process::open(pid)?))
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

/// Goes by the names in the process list. Only a process with the game's program name is opened.
pub fn look(launcher: Option<&Launcher>) -> std::io::Result<Seen> {
    let chosen = launcher.filter(|l| l.can_be_watched()).and_then(Launcher::file_name);
    let mut seen = Seen::default();
    for listed in win::processes()? {
        let named = |name: &str| listed.name.eq_ignore_ascii_case(name);
        if named(settings::PLAYER_EXE) {
            // One that can't be opened or read (it runs as administrator) doesn't count as playing.
            let Ok(process) = win::Process::open(listed.pid) else { continue };
            let playing = process.command_line().is_some_and(|c| plays(&split(&c)));
            if !playing || !process.is_alive() {
                continue;
            }
            // Two at once: the one that started first.
            let game = Game::new(listed.pid, process);
            if seen.game.as_ref().is_none_or(|other| game.start_ms < other.start_ms) {
                seen.game = Some(game);
            }
        } else if named(settings::LAUNCHER_EXE) || chosen.is_some_and(named) {
            seen.launcher = true;
        }
    }
    Ok(seen)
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
    fn start_time() {
        assert_eq!(unix_ms(116_444_736_000_000_000), 0);
        assert_eq!(unix_ms(116_444_736_012_345_678), 1234);
        assert!(unix_ms(u64::MAX) > 0);
    }

    #[test]
    fn this_program_stands_in() {
        let me = Game::this_process().unwrap();
        assert_eq!(me.program, std::env::current_exe().ok());
        assert!(me.process.is_alive() && (clock::now_ms() - me.start_ms).abs() < 600_000);
    }
}
