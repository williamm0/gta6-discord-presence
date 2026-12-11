//! The launcher the user may have chosen in launcher-path.txt.
use crate::{log, win};
use std::path::{Path, PathBuf};

const FILE: &str = "launcher-path.txt";

pub struct Launcher(PathBuf);

impl Launcher {
    /// None when launcher-path.txt is missing or empty, which is normal.
    pub fn read() -> Option<Launcher> {
        let bytes = std::fs::read(log::beside_program(FILE)).ok()?;
        first_line(&bytes).map(|path| Launcher(path.into()))
    }

    /// The folder it is in.
    pub fn folder(&self) -> Option<PathBuf> {
        self.0.parent().map(Path::to_owned)
    }

    pub fn file_name(&self) -> Option<&str> {
        self.0.file_name()?.to_str()
    }

    /// Whether its process can be told from others. A .cmd file runs as just another console.
    pub fn can_be_watched(&self) -> bool {
        self.has_extension(&["exe"])
    }

    fn has_extension(&self, any: &[&str]) -> bool {
        self.0.extension().is_some_and(|e| any.iter().any(|a| e.eq_ignore_ascii_case(a)))
    }

    /// Opens it. Says so in a message box when that can't be done.
    pub fn start(&self) -> bool {
        let Launcher(path) = self;
        let shown = path.display();
        let problem = if !path.is_absolute() || !path.is_file() {
            format!("The launcher is not at:\n{shown}")
        } else if !self.has_extension(&["exe", "cmd", "bat"]) {
            format!("This is not a program:\n{shown}")
        } else {
            match win::open_file(path, &self.folder().unwrap_or_default()) {
                Ok(()) => {
                    log::write("launcher started");
                    return true;
                }
                Err(e) => format!("The launcher could not be started:\n{e}"),
            }
        };
        log::write(&format!("launcher not started: {problem}"));
        let file = log::beside_program(FILE);
        win::warn(&format!(
            "{problem}\n\nPut its full path in this file, or empty the file to start the launcher yourself:\n{}",
            file.display()
        ));
        false
    }
}

/// The first line with something on it, without quotes. The file may be UTF-8, or UTF-16 with a mark.
fn first_line(bytes: &[u8]) -> Option<String> {
    let text = match bytes {
        [0xff, 0xfe, rest @ ..] => {
            let units: Vec<u16> = rest.as_chunks().0.iter().map(|&b| u16::from_le_bytes(b)).collect();
            String::from_utf16_lossy(&units)
        }
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    };
    text.lines().map(|l| l.trim().trim_matches('"').trim()).find(|l| !l.is_empty()).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_path() {
        assert_eq!(first_line(b""), None);
        assert_eq!(first_line(b" \r\n\"\"\r\n"), None);
        assert_eq!(first_line(b"\xef\xbb\xbf"), None);
        assert_eq!(first_line(b"\r\n  \"C:\\a b\\x.exe\" \r\nsecond").as_deref(), Some(r"C:\a b\x.exe"));
        assert_eq!(first_line("\u{feff}C:\\é.exe".as_bytes()).as_deref(), Some(r"C:\é.exe"));
        let utf16: Vec<u8> = "\u{feff}C:\\é.exe\r\n".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(first_line(&utf16).as_deref(), Some(r"C:\é.exe"));
        assert_eq!(first_line(&utf16[..5]).as_deref(), Some("C"));
    }

    #[test]
    fn only_programs_are_watched() {
        assert!(Launcher(r"C:\x\Any.EXE".into()).can_be_watched());
        assert!(!Launcher(r"C:\x\play.cmd".into()).can_be_watched());
        assert!(!Launcher(r"C:\x\play".into()).can_be_watched());
    }
}
