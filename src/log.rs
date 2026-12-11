//! presence.log, beside the program.
use crate::clock;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

const MAX_BYTES: u64 = 256 * 1024;
const MAX_LINE: usize = 2000;

/// A file beside the program.
pub fn beside_program(name: &str) -> PathBuf {
    std::env::current_exe().ok().and_then(|exe| exe.parent().map(|p| p.join(name))).unwrap_or_else(|| name.into())
}

/// A log that can't be written must not stop the program, so errors are dropped.
pub fn write(text: &str) {
    let text: String = text.chars().take(MAX_LINE).map(|c| if c.is_control() { ' ' } else { c }).collect();
    let line = format!("{} {text}\r\n", clock::local_text(clock::now_ms().div_euclid(1000)));
    let file = beside_program("presence.log");
    let too_long = fs::metadata(&file).is_ok_and(|m| m.len() > MAX_BYTES);
    let mut how = OpenOptions::new();
    if too_long {
        how.write(true).truncate(true)
    } else {
        how.append(true)
    }; // too long: begin again
    let _ = how.create(true).open(file).and_then(|mut f| f.write_all(line.as_bytes()));
}
