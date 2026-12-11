//! Keeps Discord showing the running game.
use crate::discord::Discord;
use crate::scan::Game;
use crate::state::GameState;
use crate::win::{self, Woken};
use crate::{clock, json, log, settings};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub struct Presence {
    game: Option<Game>,        // the game being shown, None when none runs
    state: Option<GameState>,  // what it is doing
    discord: Option<Discord>,  // the connection showing it, None when not connected
    next_try: Option<Instant>, // no connection attempt before this
    told_absent: bool,         // "Discord isn't reachable" is logged once, not every 10 s
    shown_once: bool,          // Discord accepted the activity at least once
    shown_text: String,        // the text on Discord now
    shown_at: Option<Instant>, // when it was last sent
    plain_only: bool,          // Discord refused our text: this game gets title and timer only
}

impl Presence {
    pub fn new() -> Presence {
        Presence {
            game: None,
            state: None,
            discord: None,
            next_try: None,
            told_absent: false,
            shown_once: false,
            shown_text: String::new(),
            shown_at: None,
            plain_only: false,
        }
    }

    pub fn shown_once(&self) -> bool {
        self.shown_once
    }

    /// Whether the game being shown still runs, as far as that can be told without the process list.
    pub fn game_is_alive(&self) -> bool {
        self.game.as_ref().and_then(|g| g.process.as_ref()).is_some_and(win::Process::is_alive)
    }

    /// The game being shown, when only the process list can tell whether it still runs.
    pub fn game_pid(&self) -> Option<u32> {
        self.game.as_ref().filter(|g| g.process.is_none()).map(|g| g.pid)
    }

    /// Takes note of which game runs now; takes the old one off Discord when it changed.
    pub fn set_game(&mut self, now: Option<Game>) {
        match (&self.game, &now) {
            (None, None) => return,
            (Some(a), Some(b)) if a.is_same(b) => return,
            _ => {}
        }
        if let Some(old) = self.game.take() {
            log::write(&format!("game ended (pid {})", old.pid));
            if let Some(mut discord) = self.discord.take()
                && discord.is_alive()
            {
                let reply = discord.set_activity(old.pid, "null");
                log::write(&format!("cleared, Discord says: {}", reply.as_deref().unwrap_or("(no reply)")));
            }
        }
        self.next_try = None;
        self.plain_only = false;
        self.state = now.as_ref().map(GameState::of);
        if let Some(game) = &now {
            let since = clock::utc_text(game.start_ms.div_euclid(1000));
            log::write(&format!("game running (pid {}, since {since}Z)", game.pid));
        }
        self.game = now;
    }

    /// Shows the newest save there is instead of only one of this session.
    pub fn use_any_save(&mut self, package: Option<PathBuf>) {
        self.state = Some(GameState::of_any_save(package.as_deref()));
    }

    /// Connects and shows the game if that isn't so already.
    pub fn keep_shown(&mut self) {
        if let Some(discord) = &mut self.discord {
            discord.listen();
            if !discord.is_alive() {
                log::write("Discord closed the connection");
                self.discord = None;
            }
        }
        let (Some(game), Some(state)) = (&self.game, &mut self.state) else {
            return;
        };
        let text = if self.plain_only { String::new() } else { state.text() };

        let mut discord = match self.discord.take() {
            Some(discord) => {
                if text == self.shown_text || self.shown_at.is_some_and(|t| t.elapsed() < settings::BETWEEN_UPDATES) {
                    self.discord = Some(discord);
                    return;
                }
                discord
            }
            None => {
                if self.next_try.is_some_and(|t| Instant::now() < t) {
                    return;
                }
                self.next_try = Some(Instant::now() + settings::RETRY_DISCORD);
                let Some(discord) = Discord::connect() else {
                    if !self.told_absent {
                        log::write("Discord isn't reachable; trying again quietly");
                    }
                    self.told_absent = true;
                    return;
                };
                self.told_absent = false;
                discord
            }
        };

        let activity = format!(r#"{{"type":0,{text}"timestamps":{{"start":{}}},"instance":false}}"#, game.start_ms);
        let reply = discord.set_activity(game.pid, &activity);
        let has_text = !text.is_empty();
        self.shown_text = text;
        self.shown_at = Some(Instant::now());
        match reply {
            Some(reply) if json::field(&reply, "evt").as_deref() != Some("ERROR") => {
                log::write(&format!("shown, Discord says: {reply}"));
                self.shown_once = true;
                self.discord = Some(discord);
            }
            refused => {
                log::write(&format!("not shown, Discord says: {}", refused.as_deref().unwrap_or("(no reply)")));
                // Perhaps it was the text: go back to the plain title soon.
                let it_was_the_text = refused.is_some() && has_text;
                self.plain_only |= it_was_the_text;
                let pause = if it_was_the_text { settings::RETRY_DISCORD } else { settings::RETRY_REFUSED };
                self.next_try = Some(Instant::now() + pause);
            }
        }
    }

    /// Waits, answering Discord meanwhile. Ends early when the game or the connection does.
    pub fn wait(&mut self, time: Duration) {
        let began = Instant::now();
        loop {
            let left = time.saturating_sub(began.elapsed());
            if left.is_zero() {
                return;
            }
            let process = self.game.as_ref().and_then(|g| g.process.as_ref());
            match win::wait(self.discord.as_ref().map(Discord::pipe), process, left) {
                Woken::Time | Woken::Process => return,
                Woken::Pipe => {
                    if let Some(discord) = &mut self.discord {
                        discord.listen();
                        if !discord.is_alive() {
                            return;
                        }
                    }
                }
            }
        }
    }
}
