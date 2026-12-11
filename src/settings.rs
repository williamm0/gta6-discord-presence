//! Names and times.
use std::time::Duration;

/// Discord's own entry for Grand Theft Auto VI.
pub const APP_ID: &str = "1445160676522856458";
/// Grand Theft Auto VI, as in its MicrosoftGame.Config.
pub const TITLE_ID: &str = "7952987A";
/// The game itself, which the player program is told to run.
pub const TITLE_EXE: &str = "game_scarlett_master.exe";

pub const POLL: Duration = Duration::from_secs(3);
pub const RETRY_DISCORD: Duration = Duration::from_secs(10);
pub const RETRY_REFUSED: Duration = Duration::from_secs(60);
pub const BETWEEN_UPDATES: Duration = Duration::from_secs(15); // Discord's limit

#[cfg(not(feature = "test-copy"))]
mod names {
    use std::time::Duration;
    pub const PIPE: &str = r"\\.\pipe\discord-ipc-";
    pub const MUTEX: &str = r"Local\GTA6-Discord-Presence";
    pub const PLAYER_EXE: &str = "larp.exe";
    pub const LAUNCHER_EXE: &str = "larp-launcher.exe";
    pub const TEST_LENGTH: Duration = Duration::from_secs(60);
    pub const QUIT_AFTER: Duration = Duration::from_secs(30);
    pub const QUIT_AFTER_NO_LAUNCHER: Duration = Duration::from_secs(30 * 60);
}

#[cfg(feature = "test-copy")]
mod names {
    use std::time::Duration;
    pub const PIPE: &str = r"\\.\pipe\gta6-presence-test-";
    pub const MUTEX: &str = r"Local\GTA6-Discord-Presence-Test";
    pub const PLAYER_EXE: &str = "fake-larp.exe";
    pub const LAUNCHER_EXE: &str = "fake-larp-launcher.exe";
    pub const TEST_LENGTH: Duration = Duration::from_secs(6);
    pub const QUIT_AFTER: Duration = Duration::from_secs(8);
    pub const QUIT_AFTER_NO_LAUNCHER: Duration = Duration::from_secs(20);
}

pub use names::*;
