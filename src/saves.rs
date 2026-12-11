//! The last mission. The game names each save after it. That name is the save's title, stored
//! unencrypted in the save's "Save Game Header" file; the save itself is never opened.
use crate::{clock, settings};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

const AUTOSAVE_SLOT: &str = "SARC0015"; // its titles read "(Autosave) <mission>"
const HEADER_SIZE: usize = 296;
const MAX_TITLE: usize = 100;

#[derive(Clone, Debug, PartialEq)]
pub struct Save {
    /// When it was made, in Unix milliseconds.
    pub made: i64,
    pub title: String,
}

/// What the save folders hold.
pub struct Found {
    /// The newest save made since the game started: an older one may not be the one that was loaded.
    pub newest: Option<Save>,
    /// Nothing was damaged or unreadable.
    pub all_good: bool,
}

#[derive(Default)]
pub struct Saves {
    /// Those read before, with the time their files were changed, so as not to read them again.
    read: BTreeMap<PathBuf, (i64, Save)>,
}

impl Saves {
    /// `folders`: where the game's data may be. `since`: when the game started, in Unix milliseconds.
    pub fn look(&mut self, folders: &[PathBuf], since: i64) -> Found {
        let mut found = Found { newest: None, all_good: true };
        let mut before = std::mem::take(&mut self.read);
        let latest = clock::now_ms().saturating_add(5 * 60_000);
        for folder in folders {
            let saves = folder.join(settings::TITLE_ID).join("saves");
            if !saves.is_dir() {
                continue;
            }
            // Saves come and go while we look.
            let Ok(all) = save_folders(&saves) else {
                found.all_good = false;
                continue;
            };
            for folder in all {
                let Ok(changed) = last_change(&folder) else {
                    found.all_good = false;
                    continue;
                };
                if changed < since.saturating_sub(60_000) {
                    continue; // from before the game started
                }
                let save = match before.remove(&folder) {
                    Some((then, save)) if then == changed => Some(save),
                    _ => read_save(&folder),
                };
                let Some(save) = save else {
                    found.all_good = false;
                    continue;
                };
                let newest = found.newest.as_ref().map_or(since, |s| s.made);
                if (newest..=latest).contains(&save.made) {
                    found.newest = Some(save.clone());
                }
                self.read.insert(folder, (changed, save));
            }
        }
        found
    }
}

/// saves\<user>\<service id>\SARC0015~<hash>\v<n>
fn save_folders(saves: &Path) -> io::Result<Vec<PathBuf>> {
    let mut all = Vec::new();
    for user in folders(saves)? {
        for service in folders(&user)? {
            for slot in folders(&service)? {
                if slot_name(&slot).is_some_and(|n| n.starts_with("SARC")) {
                    all.extend(folders(&slot)?);
                }
            }
        }
    }
    Ok(all)
}

fn folders(of: &Path) -> io::Result<Vec<PathBuf>> {
    let mut all = Vec::new();
    for entry in fs::read_dir(of)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            all.push(entry.path());
        }
    }
    Ok(all)
}

fn slot_name(folder: &Path) -> Option<&str> {
    folder.file_name()?.to_str()
}

/// When one of a folder's files was last changed.
fn last_change(folder: &Path) -> io::Result<i64> {
    let mut last = 0;
    for entry in fs::read_dir(folder)? {
        last = last.max(clock::unix_ms(entry?.metadata()?.modified()?));
    }
    Ok(last)
}

fn read_save(folder: &Path) -> Option<Save> {
    let slot = slot_name(folder.parent()?)?;
    let file = header_file(&read_small(&folder.join("manifest"))?)?;
    header(&read_small(&folder.join(file.to_string()))?, slot)
}

fn read_small(path: &Path) -> Option<Vec<u8>> {
    const MAX: u64 = 4096;
    let mut all = Vec::new();
    fs::File::open(path).ok()?.take(MAX + 1).read_to_end(&mut all).ok()?;
    (all.len() as u64 <= MAX).then_some(all)
}

/// The number of the header's file. "manifest" names the files beside it: after the slot's name
/// twice, each one's name in order, every name with its length (int32) in front.
fn header_file(manifest: &[u8]) -> Option<usize> {
    let mut rest = manifest;
    let mut names = Vec::new();
    while let Some((&length, tail)) = rest.split_first_chunk::<4>() {
        let (name, tail) = tail.split_at_checked(usize::try_from(i32::from_le_bytes(length)).ok()?)?;
        names.push(name);
        rest = tail;
    }
    names.iter().skip(2).position(|n| n == b"Save Game Header")
}

/// Header: int32 6 at 0, the save's unix time (uint32) at 16, its title at 36 (UTF-16, 128 long, zero-filled).
fn header(h: &[u8], slot: &str) -> Option<Save> {
    if h.len() != HEADER_SIZE || h.first_chunk() != Some(&6i32.to_le_bytes()) {
        return None;
    }
    let made = u32::from_le_bytes(*h.get(16..)?.first_chunk()?);
    let units: Vec<u16> = h.get(36..292)?.as_chunks().0.iter().map(|&b| u16::from_le_bytes(b)).collect();
    let name = String::from_utf16(units.split(|&u| u == 0).next()?).ok()?;
    let mut name = name.as_str();
    if slot.starts_with(AUTOSAVE_SLOT) && name.starts_with('(') {
        name = name.split_once(')').map_or(name, |(_, rest)| rest);
    }
    let name = name.trim();
    let bad = |c: char| c.is_control() || c == '\u{fffd}' || c > '\u{ffff}';
    if name.is_empty() || name.chars().count() > MAX_TITLE || name.contains(bad) {
        return None;
    }
    Some(Save { made: i64::from(made) * 1000, title: name.to_owned() })
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A header file as the game writes it.
    pub fn header_bytes(made: u32, title: &str) -> Vec<u8> {
        let mut h = vec![0u8; HEADER_SIZE];
        h[0] = 6;
        h[16..20].copy_from_slice(&made.to_le_bytes());
        for (i, u) in title.encode_utf16().take(128).enumerate() {
            h[36 + i * 2..38 + i * 2].copy_from_slice(&u.to_le_bytes());
        }
        h
    }

    fn manifest(names: &[&str]) -> Vec<u8> {
        names.iter().flat_map(|n| [&(n.len() as i32).to_le_bytes()[..], n.as_bytes()].concat()).collect()
    }

    fn title(slot: &str, title: &str) -> Option<String> {
        header(&header_bytes(1, title), slot).map(|s| s.title)
    }

    #[test]
    fn normal_header() {
        let save = header(&header_bytes(1_790_000_000, "Some Mission"), "SARC0000~x").unwrap();
        assert_eq!(save, Save { made: 1_790_000_000_000, title: "Some Mission".into() });
        assert_eq!(header(&header_bytes(u32::MAX, "x"), "").unwrap().made, 4_294_967_295_000);
    }

    #[test]
    fn autosave_header() {
        assert_eq!(title("SARC0015~x", "(Autosave) Some Mission").as_deref(), Some("Some Mission"));
        assert_eq!(title("SARC0015~x", "(Sauvegarde auto) Été").as_deref(), Some("Été"));
        assert_eq!(title("SARC0015~x", "(Unclosed").as_deref(), Some("(Unclosed"));
        assert_eq!(title("SARC0001~x", "(Other) Slot").as_deref(), Some("(Other) Slot"));
        assert_eq!(title("SARC0015~x", "(Autosave)"), None);
    }

    #[test]
    fn title_limits() {
        assert_eq!(title("", &"x".repeat(100)).map(|t| t.len()), Some(100));
        assert_eq!(title("", &"x".repeat(101)), None);
        assert_eq!(title("", &"x".repeat(128)), None);
        assert_eq!(title("", "  padded  ").as_deref(), Some("padded"));
        for bad in ["", "   ", "a\nb", "a\u{7}b", "a\u{fffd}", "\u{1f600}"] {
            assert_eq!(title("", bad), None, "{bad:?}");
        }
    }

    #[test]
    fn damaged_header() {
        let good = header_bytes(1, "x");
        for size in 0..good.len() {
            assert_eq!(header(&good[..size], ""), None);
        }
        assert_eq!(header(&[&good[..], b"x"].concat(), ""), None);
        let mut other_kind = good.clone();
        other_kind[0] = 7;
        assert_eq!(header(&other_kind, ""), None);
        let mut lone_surrogate = good.clone();
        lone_surrogate[36..38].copy_from_slice(&0xd800u16.to_le_bytes());
        assert_eq!(header(&lone_surrogate, ""), None);
        assert_eq!(header(&[0xff; HEADER_SIZE], ""), None);
    }

    #[test]
    fn manifests() {
        assert_eq!(header_file(&manifest(&["s", "s", "Save Game Header", "data"])), Some(0));
        assert_eq!(header_file(&manifest(&["s", "s", "data", "Save Game Header"])), Some(1));
        assert_eq!(header_file(&manifest(&["Save Game Header", "s", "data"])), None);
        assert_eq!(header_file(b""), None);
        assert_eq!(header_file(b"\x01\x00"), None);
        assert_eq!(header_file(&[0xff; 64]), None);
        assert_eq!(header_file(&i32::MAX.to_le_bytes()), None);
    }

    /// A folder for one test's files, removed afterwards.
    struct Place(PathBuf);

    impl Place {
        fn new(name: &str) -> Place {
            let path = std::env::temp_dir().join(format!("gta6-presence-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            Place(path)
        }

        fn save(&self, slot: &str, header: &[u8]) -> PathBuf {
            let folder = self.0.join(settings::TITLE_ID).join(r"saves\1\2").join(slot).join("v1");
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("0"), b"the save itself").unwrap();
            fs::write(folder.join("1"), header).unwrap();
            fs::write(folder.join("manifest"), manifest(&[slot, slot, "data", "Save Game Header"])).unwrap();
            folder
        }

        fn look(&self, saves: &mut Saves, since: i64) -> (Option<String>, bool) {
            let found = saves.look(std::slice::from_ref(&self.0), since);
            (found.newest.map(|s| s.title), found.all_good)
        }
    }

    impl Drop for Place {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn newest_of_this_session() {
        let place = Place::new("newest");
        let now = (clock::now_ms() / 1000) as u32;
        let since = i64::from(now - 100) * 1000;
        let mut saves = Saves::default();
        let expect = |saves: &mut Saves, title: Option<&str>| {
            assert_eq!(place.look(saves, since), (title.map(str::to_owned), true));
        };
        expect(&mut saves, None); // no folder at all
        place.save("SARC0000~a", &header_bytes(now - 1000, "Old"));
        place.save("Player~b", &header_bytes(now, "Not a save"));
        expect(&mut saves, None);
        place.save("SARC0001~c", &header_bytes(now - 50, "First"));
        expect(&mut saves, Some("First"));
        place.save("SARC0015~d", &header_bytes(now - 20, "(Autosave) Second"));
        expect(&mut saves, Some("Second"));
        place.save("SARC0002~e", &header_bytes(now + 3600, "From the future"));
        expect(&mut saves, Some("Second"));
        place.save("SARC0002~e", &header_bytes(now + 60, "Clock a little off"));
        expect(&mut saves, Some("Clock a little off"));
    }

    #[test]
    fn a_damaged_save() {
        let place = Place::new("damaged");
        let now = (clock::now_ms() / 1000) as u32;
        let mut saves = Saves::default();
        let damaged = place.save("SARC0000~a", b"damaged");
        assert_eq!(place.look(&mut saves, 0), (None, false));
        place.save("SARC0001~b", &header_bytes(now, "Good"));
        assert_eq!(place.look(&mut saves, 0), (Some("Good".into()), false));
        fs::remove_dir_all(damaged).unwrap();
        assert_eq!(place.look(&mut saves, 0), (Some("Good".into()), true));
    }

    #[test]
    fn unchanged_saves_are_not_read_again() {
        let place = Place::new("unchanged");
        let mut saves = Saves::default();
        let folder = place.save("SARC0000~a", &header_bytes(1_790_000_000, "Once"));
        assert_eq!(place.look(&mut saves, 0).0.as_deref(), Some("Once"));
        // Remembered: the header can't have been read again, as this one isn't in the file.
        saves.read.get_mut(&folder).unwrap().1.title = "Remembered".into();
        assert_eq!(place.look(&mut saves, 0).0.as_deref(), Some("Remembered"));
        // Files from before the game started aren't even looked into.
        let mut fresh = Saves::default();
        assert_eq!(place.look(&mut fresh, clock::now_ms() + 120_000), (None, true));
        assert!(fresh.read.is_empty());
    }
}
