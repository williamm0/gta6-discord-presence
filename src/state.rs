//! What the player is doing, from two kinds of plain files; nothing here is guessed. Anything missing,
//! unreadable or not from this game session leaves its text out.
use crate::game_log::GameLog;
use crate::saves::{Save, Saves};
use crate::scan::Game;
use crate::{json, log};
use std::path::{Path, PathBuf};

const MENU_LOOKS: u32 = 3; // a menu counts once seen this often in a row (~6 s)
const BAD_LOOKS: u32 = 5; // after this many bad looks in a row the mission goes
const MAX_TEXT: usize = 128; // Discord's limit

pub struct GameState {
    since: i64, // Unix milliseconds
    saves: Saves,
    folders: Vec<PathBuf>,
    log: Option<GameLog>,
    mission: Option<Save>,
    bad: u32,
    menu: u32,
    told: Option<String>,
}

impl GameState {
    /// From files of this game's session only.
    pub fn of(game: &Game) -> GameState {
        let package = game.program.as_deref().and_then(package);
        let play_logs = [package.map(Path::to_owned), app_data("APPDATA", "GimzzyLarp")];
        let play_logs = play_logs.into_iter().flatten().map(|f| f.join(r"logs\play.log")).collect();
        let log = GameLog::new(app_data("LOCALAPPDATA", r"larp-launcher\logs"), play_logs, game.start_ms);
        GameState::new(package, Some(log), game.start_ms)
    }

    /// From the newest save there is, whenever it was made.
    pub fn of_any_save(package: Option<&Path>) -> GameState {
        GameState::new(package, None, 0)
    }

    fn new(package: Option<&Path>, log: Option<GameLog>, since: i64) -> GameState {
        // Launchers keep the game's data in different places. All are looked into: only a save made
        // since the game started counts, so another launcher's older ones do no harm.
        let places =
            [package.map(Path::to_owned), app_data("APPDATA", "GimzzyLarp"), app_data("APPDATA", "larp-launcher")];
        GameState {
            since,
            saves: Saves::default(),
            folders: places.into_iter().flatten().map(|f| f.join("data")).collect(),
            log,
            mission: None,
            bad: 0,
            menu: 0,
            told: None,
        }
    }

    /// The "details" and "state" fields of a Discord activity, each with a comma after it, or "".
    pub fn text(&mut self) -> String {
        let in_menu = self.log.as_mut().is_some_and(GameLog::in_menu);
        self.menu = if in_menu { self.menu.saturating_add(1) } else { 0 };

        if let Some(data) = self.log.as_ref().and_then(GameLog::data)
            && !self.folders.iter().any(|f| f.as_os_str().eq_ignore_ascii_case(data.as_os_str()))
        {
            self.folders.push(data.to_owned());
        }
        let found = self.saves.look(&self.folders, self.since);
        // One damaged save doesn't spoil a newer good one.
        let newer = found.newest.as_ref().is_some_and(|n| self.mission.as_ref().is_none_or(|m| n.made >= m.made));
        if found.all_good || newer {
            self.mission = found.newest;
            self.bad = 0;
        } else {
            self.bad += 1;
            if self.bad >= BAD_LOOKS {
                self.bad = BAD_LOOKS;
                self.mission = None;
            }
        }

        let text = fields(self.mission.as_ref().map(|m| m.title.as_str()), self.menu >= MENU_LOOKS);
        if self.told.as_ref() != Some(&text) {
            let shown = text.trim_end_matches(',');
            log::write(&format!("game state: {}", if shown.is_empty() { "(nothing known)" } else { shown }));
            self.told = Some(text.clone());
        }
        text
    }
}

fn fields(mission: Option<&str>, in_menu: bool) -> String {
    let mission = mission.map(|m| format!("Last mission: {m}"));
    let menus = in_menu.then(|| "In menus".to_owned());
    let (details, state) = if mission.is_some() { (mission, menus) } else { (menus, None) };
    [("details", details), ("state", state)]
        .into_iter()
        .filter_map(|(name, value)| Some(format!("\"{name}\":{},", json::string(&shorten(&value?)))))
        .collect()
}

/// At most as long as Discord allows.
fn shorten(text: &str) -> String {
    let mut length = 0;
    text.chars()
        .take_while(|c| {
            length += c.len_utf16();
            length <= MAX_TEXT
        })
        .collect()
}

/// The folder a launcher's package was unpacked to: <package>\bin\larp.exe.
fn package(program: &Path) -> Option<&Path> {
    let folder = program.parent()?;
    if folder.file_name().is_some_and(|n| n.eq_ignore_ascii_case("bin")) { folder.parent() } else { Some(folder) }
}

fn app_data(variable: &str, folder: &str) -> Option<PathBuf> {
    let base = PathBuf::from(std::env::var_os(variable)?);
    base.is_absolute().then(|| base.join(folder))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_fields() {
        assert_eq!(fields(None, false), "");
        assert_eq!(fields(None, true), r#""details":"In menus","#);
        assert_eq!(fields(Some("A"), false), r#""details":"Last mission: A","#);
        assert_eq!(fields(Some("A"), true), r#""details":"Last mission: A","state":"In menus","#);
        assert_eq!(fields(Some(r#"x","pid":1"#), false), r#""details":"Last mission: x\",\"pid\":1","#);
    }

    #[test]
    fn never_longer_than_discord_allows() {
        assert_eq!(shorten(&"x".repeat(128)).len(), 128);
        assert_eq!(shorten(&"x".repeat(129)).len(), 128);
        assert_eq!(shorten(&"é".repeat(200)).chars().count(), 128);
        assert_eq!(shorten(&format!("x{}", "\u{1f600}".repeat(100))).encode_utf16().count(), 127);
        assert_eq!(shorten(""), "");
    }

    #[test]
    fn packages() {
        assert_eq!(package(Path::new(r"D:\p\bin\larp.exe")), Some(Path::new(r"D:\p")));
        assert_eq!(package(Path::new(r"D:\p\BIN\larp.exe")), Some(Path::new(r"D:\p")));
        assert_eq!(package(Path::new(r"D:\p\larp.exe")), Some(Path::new(r"D:\p")));
        assert_eq!(package(Path::new("larp.exe")), Some(Path::new("")));
        assert_eq!(package(Path::new("")), None);
    }
}
