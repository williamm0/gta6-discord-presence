//! larp's log of the running game, read as it grows. It tells two things:
//!  - when the game stops and starts drawing its world (map, pause menu, loading). Only while frame
//!    generation is on, which is what those lines are about;
//!  - where the game keeps its data.
use crate::{clock, settings};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const MARK: &[u8] = b"DLSS frame generation: ";
const MAX_LINE: usize = 100_000;
/// A log belongs to the game when the two started within this many seconds.
const NEAR: i64 = 60;

/// A log that could be this game's: `checked` once its own dates have shown that it is.
struct Log {
    path: PathBuf,
    checked: bool,
    read: u64,
    rest: Vec<u8>,
}

pub struct GameLog {
    launcher_logs: Option<PathBuf>,
    play_logs: Vec<PathBuf>,
    start: i64, // Unix seconds
    log: Option<Log>,
    in_menu: bool,
    data: Option<PathBuf>,
}

impl GameLog {
    /// `launcher_logs`: a folder of logs named after the time they were begun.
    /// `play_logs`: single files written anew for each game.
    pub fn new(launcher_logs: Option<PathBuf>, play_logs: Vec<PathBuf>, start_ms: i64) -> GameLog {
        GameLog { launcher_logs, play_logs, start: start_ms.div_euclid(1000), log: None, in_menu: false, data: None }
    }

    /// Whether the game draws no world now. False too when the log can't tell.
    pub fn in_menu(&mut self) -> bool {
        if self.log.is_none() {
            self.log = self.find();
        }
        if self.read_on().is_err() {
            self.in_menu = false;
        }
        self.in_menu
    }

    /// The folder with the game's data, if the log has told.
    pub fn data(&self) -> Option<&Path> {
        self.data.as_deref()
    }

    fn find(&self) -> Option<Log> {
        let mut best = None;
        let local_start = crate::win::local_seconds(self.start);
        for entry in self.launcher_logs.iter().filter_map(|f| fs::read_dir(f).ok()).flatten().map_while(Result::ok) {
            if let Some(named) = entry.file_name().to_str().and_then(named_time) {
                let off = (named - local_start).abs();
                if off < best.as_ref().map_or(NEAR, |&(o, _)| o) {
                    best = Some((off, entry.path()));
                }
            }
        }
        if let Some((_, path)) = best {
            return Some(Log { path, checked: true, read: 0, rest: Vec::new() });
        }
        let path = self.play_logs.iter().find(|p| {
            let changed = fs::metadata(p).and_then(|m| m.modified());
            changed.is_ok_and(|t| clock::unix_ms(t) >= (self.start - NEAR) * 1000)
        })?;
        Some(Log { path: path.clone(), checked: false, read: 0, rest: Vec::new() })
    }

    fn read_on(&mut self) -> io::Result<()> {
        let Some(log) = &mut self.log else {
            return Ok(());
        };
        let mut file = File::open(&log.path)?; // shared for everything, as std always does
        let size = file.metadata()?.len();
        if size < log.read {
            // Begun anew.
            log.read = 0;
            log.rest.clear();
            self.in_menu = false;
        }
        if size == log.read {
            return Ok(());
        }
        file.seek(SeekFrom::Start(log.read))?;
        let mut buffer = vec![0; 64 * 1024];
        loop {
            let count = file.read(&mut buffer)?;
            let Some(log) = &mut self.log else {
                return Ok(());
            };
            let Some(bytes) = buffer.get(..count).filter(|b| !b.is_empty()) else {
                return Ok(());
            };
            log.read += count as u64;
            log.rest.extend_from_slice(bytes);
            let Some(end) = log.rest.iter().rposition(|&b| b == b'\n') else {
                if log.rest.len() > MAX_LINE {
                    log.rest.clear();
                }
                continue;
            };
            let tail = log.rest.split_off(end + 1);
            let lines = std::mem::replace(&mut log.rest, tail);
            for line in lines.split(|&b| b == b'\n') {
                if !self.line(line) {
                    self.forget_log();
                    return Ok(());
                }
            }
        }
    }

    /// The log turned out to be another game's: look no more at that file.
    fn forget_log(&mut self) {
        if let Some(log) = self.log.take() {
            self.play_logs.retain(|p| *p != log.path);
        }
        self.in_menu = false;
        self.data = None;
    }

    /// False when the line shows that this log is another game's.
    fn line(&mut self, line: &[u8]) -> bool {
        if let Some(log) = &mut self.log
            && !log.checked
            && let Some(time) = line_time(line)
        {
            if time < self.start - NEAR {
                return false;
            }
            log.checked = true;
        }
        if let Some(menu) = menu_line(line) {
            self.in_menu = menu;
        } else if let Some(data) = data_line(line) {
            self.data = Some(data);
        }
        true
    }
}

/// "larp-20260131-180509.log", begun at that time on this PC's clock.
fn named_time(name: &str) -> Option<i64> {
    let time = name.strip_prefix("larp-")?.strip_suffix(".log")?;
    if time.len() == 15 { clock::parse(time.as_bytes(), "YYYYMMDD-hhmmss") } else { None }
}

/// The time at the start of a line, "2026-01-31T18:05:09.123456Z" (UTC), perhaps in colour.
fn line_time(line: &[u8]) -> Option<i64> {
    let text = match line {
        [0x1b, b'[', rest @ ..] => rest.split_once_byte(b'm')?,
        _ => line,
    };
    clock::parse(text, "YYYY-MM-DDThh:mm:ss")
}

trait SplitOnce {
    fn split_once_byte(&self, byte: u8) -> Option<&[u8]>;
}

impl SplitOnce for [u8] {
    /// What comes after the first such byte.
    fn split_once_byte(&self, byte: u8) -> Option<&[u8]> {
        self.get(self.iter().position(|&b| b == byte)? + 1..)
    }
}

fn find(text: &[u8], what: &[u8]) -> Option<usize> {
    text.windows(what.len()).position(|w| w == what)
}

/// Whether the game draws no world, or None when the line says nothing about it. Anything but larp's
/// plain "no world frame" means no claim, also when frame generation goes off.
fn menu_line(line: &[u8]) -> Option<bool> {
    let says = line.get(find(line, MARK)? + MARK.len()..)?;
    if says.starts_with(b"paused (map/pause") {
        return Some(true);
    }
    let others: [&[u8]; 7] = [b"paused", b"resumed", b"running", b"on,", b"off", b"still off", b"showed"];
    others.iter().any(|o| says.starts_with(o)).then_some(false)
}

/// "title          7952987A, storage <data folder>\7952987A/storage (2048 MB)"
fn data_line(line: &[u8]) -> Option<PathBuf> {
    let line = std::str::from_utf8(line.strip_prefix(b"title ")?).ok()?;
    let (_, path) = line.split_once(", storage ")?;
    let end = path.rfind(&format!("{}/storage", settings::TITLE_ID))?;
    let path = path.get(..end)?.strip_suffix(['\\', '/'])?;
    let on_a_drive = matches!(path.as_bytes(), [drive, b':', b'\\', ..] if drive.is_ascii_alphabetic());
    on_a_drive.then(|| path.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn dlss(says: &str) -> String {
        format!(
            "\x1b[2m2026-01-31T18:05:09.123456Z\x1b[0m \x1b[32m INFO\x1b[0m \x1b[2mlarp_gpu::dlssfg\x1b[0m\x1b[2m:\x1b[0m DLSS frame generation: {says}"
        )
    }

    #[test]
    fn menu_lines() {
        let menu = |says: &str| menu_line(dlss(says).as_bytes());
        assert_eq!(menu("paused (map/pause: no world frame); the rest"), Some(true));
        assert_eq!(menu("paused (Streamline shows one frame a present)"), Some(false));
        assert_eq!(menu("resumed after 1.9 s (47 presents)"), Some(false));
        assert_eq!(menu("running status=0x0"), Some(false));
        assert_eq!(menu("on, 3 generated to each frame"), Some(false));
        assert_eq!(menu("off"), Some(false));
        assert_eq!(menu("still off after 10 s of world frames"), Some(false));
        assert_eq!(menu("showed one frame a present that long"), Some(false));
        assert_eq!(menu("feature made"), None);
        assert_eq!(menu_line(b"DLSS frame generation and Reflex"), None);
        assert_eq!(menu_line(b"paused (map/pause"), None);
        assert_eq!(menu_line(b""), None);
        assert_eq!(menu_line(MARK), None);
    }

    #[test]
    fn data_lines() {
        let data = |line: &str| data_line(line.as_bytes());
        assert_eq!(
            data("title          7952987A, storage D:\\a b\\data\\7952987A/storage (2048 MB)\r"),
            Some(r"D:\a b\data".into())
        );
        assert_eq!(
            data(r"title 7952987A, storage D:\é (x)\data\7952987A/storage (2048 MB)"),
            Some(r"D:\é (x)\data".into())
        );
        assert_eq!(data(r"title 7952987A, storage \\server\share\7952987A/storage (2048 MB)"), None);
        assert_eq!(data(r"title 7952987A, storage 7952987A/storage"), None);
        assert_eq!(data("title dll      x.dll at 0x7fff20f80000"), None);
        assert_eq!(data(r"x title 7952987A, storage D:\data\7952987A/storage"), None);
    }

    #[test]
    fn times() {
        let expected = clock::parse(b"2026-01-31 18:05:09", "YYYY-MM-DD hh:mm:ss");
        assert!(expected.is_some());
        assert_eq!(named_time("larp-20260131-180509.log"), expected);
        for bad in
            ["larp-20260131-180509.txt", "larp-2026013-180509.log", "larp-20260131-1805091.log", "precompile.log", ""]
        {
            assert_eq!(named_time(bad), None, "{bad}");
        }
        assert_eq!(line_time(dlss("on,").as_bytes()), expected);
        assert_eq!(line_time(b"2026-01-31T18:05:09Z x"), expected);
        for bad in [&b""[..], b"\x1b[", b"\x1b[2m", b"title 2026-01-31T18:05:09Z"] {
            assert_eq!(line_time(bad), None);
        }
    }

    /// A file for one test, removed afterwards.
    struct TestLog(PathBuf);

    impl TestLog {
        fn new(name: &str) -> TestLog {
            let path = std::env::temp_dir().join(format!("gta6-presence-{name}-{}.log", std::process::id()));
            fs::write(&path, "").unwrap();
            TestLog(path)
        }
        fn add(&self, text: &str) {
            File::options().append(true).open(&self.0).unwrap().write_all(text.as_bytes()).unwrap();
        }
        fn game_log(&self, start: i64) -> GameLog {
            GameLog::new(None, vec![self.0.clone()], start * 1000)
        }
    }

    impl Drop for TestLog {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    #[test]
    fn follows_the_log() {
        let file = TestLog::new("follows");
        let start = line_time(b"2026-01-31T18:05:09").unwrap();
        let mut log = file.game_log(start);
        assert!(!log.in_menu());
        file.add("title          7952987A, storage D:\\data\\7952987A/storage (2048 MB)\r\n");
        assert!(!log.in_menu());
        assert_eq!(log.data(), Some(Path::new(r"D:\data")));
        let menu = dlss("paused (map/pause: no world frame)\r\n");
        let (a, b) = menu.split_at(60);
        file.add(a);
        assert!(!log.in_menu()); // half a line
        file.add(b);
        assert!(log.in_menu());
        assert_eq!(log.log.as_ref().unwrap().read, fs::metadata(&file.0).unwrap().len());
        assert!(log.in_menu()); // nothing new
        file.add(&"x".repeat(300_000));
        assert!(log.in_menu());
        assert!(log.log.as_ref().unwrap().rest.len() <= MAX_LINE + 64 * 1024);
        file.add(&format!("\n{}\n", dlss("resumed after 1 s")));
        assert!(!log.in_menu());
        file.add(&dlss("paused (map/pause: no world frame)\n"));
        assert!(log.in_menu());
        fs::write(&file.0, "new\n").unwrap();
        assert!(!log.in_menu());
        let _ = fs::remove_file(&file.0);
        assert!(!log.in_menu());
    }

    #[test]
    fn another_games_log() {
        let file = TestLog::new("another");
        let written = line_time(b"2026-01-31T18:05:09").unwrap();
        file.add(&dlss("paused (map/pause: no world frame)\n"));
        assert!(file.game_log(written).in_menu());
        assert!(file.game_log(written + NEAR).in_menu());
        let mut later = file.game_log(written + NEAR + 1);
        assert!(!later.in_menu());
        assert!(later.log.is_none() && later.play_logs.is_empty());
        assert!(!later.in_menu());
        // A file last changed before the game started isn't opened.
        let mut future = file.game_log(clock::now_ms() / 1000 + NEAR + 100);
        assert!(!future.in_menu());
        assert!(future.log.is_none() && !future.play_logs.is_empty());
    }

    #[test]
    fn the_launchers_log_by_its_name() {
        let folder = std::env::temp_dir().join(format!("gta6-presence-logs-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let start = 1_790_000_000;
        let name = |off: i64| {
            let t: String = clock::local_text(start + off).chars().filter(char::is_ascii_digit).collect();
            format!("larp-{}-{}.log", &t[..8], &t[8..])
        };
        let find = |start: i64| {
            let log = GameLog::new(Some(folder.clone()), vec![], start * 1000).find();
            log.map(|l| l.path.file_name().unwrap().to_str().unwrap().to_owned())
        };
        assert_eq!(find(start), None);
        for off in [-3600, -40, 2] {
            fs::write(folder.join(name(off)), "").unwrap();
        }
        fs::write(folder.join("precompile.log"), "").unwrap();
        assert_eq!(find(start), Some(name(2)));
        assert_eq!(find(start - 39), Some(name(-40)));
        assert_eq!(find(start + 61), Some(name(2)));
        assert_eq!(find(start + 62), None);
        fs::remove_dir_all(&folder).unwrap();
    }
}
