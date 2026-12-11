//! A connection to the Discord app on this PC.
use crate::frames::{self, Reader};
use crate::{clock, json, log, settings, win};
use std::io::ErrorKind;
use std::time::{Duration, Instant};

const SEND_TIME: Duration = Duration::from_secs(5);
const REPLY_TIME: Duration = Duration::from_secs(5);
const READY_TIME: Duration = Duration::from_secs(10);

pub struct Discord {
    pipe: win::Pipe,
    frames: Reader,
    alive: bool,
    ready: bool,
    sent: u32,
    /// The command whose answer is waited for, and that answer.
    nonce: String,
    reply: Option<String>,
}

impl Discord {
    /// The first Discord that answers, or None.
    pub fn connect() -> Option<Discord> {
        (0..10).find_map(Discord::connect_to)
    }

    fn connect_to(number: u32) -> Option<Discord> {
        const NOT_FOUND: i32 = 2;
        const PIPE_BUSY: i32 = 231;
        let name = format!("discord-ipc-{number}");
        let pipe = match win::Pipe::open(&format!("{}{number}", settings::PIPE)) {
            Ok(pipe) => pipe,
            Err(e) => {
                // No such pipe, or it is busy: the usual case when Discord is closed.
                if !matches!(e.raw_os_error(), Some(NOT_FOUND | PIPE_BUSY)) {
                    log::write(&format!("{name}: {e}"));
                }
                return None;
            }
        };
        let mut discord = Discord {
            pipe,
            frames: Reader::default(),
            alive: true,
            ready: false,
            sent: 0,
            nonce: String::new(),
            reply: None,
        };
        let hello = format!(r#"{{"v":1,"client_id":"{}"}}"#, settings::APP_ID);
        if discord.send(frames::HANDSHAKE, hello.as_bytes()) && discord.wait_for(READY_TIME, |d| d.ready) {
            log::write(&format!("connected to {name}"));
            return Some(discord);
        }
        log::write(&format!("{name}: no READY"));
        None
    }

    pub fn is_alive(&self) -> bool {
        self.alive
    }

    pub fn pipe(&self) -> &win::Pipe {
        &self.pipe
    }

    /// Discord's reply, or None if it gave none. `activity` is JSON; "null" clears it.
    pub fn set_activity(&mut self, pid: u32, activity: &str) -> Option<String> {
        self.sent = self.sent.wrapping_add(1);
        self.nonce = format!("{:x}-{:x}-{:x}", std::process::id(), clock::now_ms(), self.sent);
        self.reply = None;
        let command = format!(
            r#"{{"cmd":"SET_ACTIVITY","args":{{"pid":{pid},"activity":{activity}}},"nonce":"{}"}}"#,
            self.nonce
        );
        if !self.send(frames::FRAME, command.as_bytes()) {
            return None;
        }
        self.wait_for(REPLY_TIME, |d| d.reply.is_some());
        self.nonce.clear();
        self.reply.take()
    }

    /// Takes in what Discord has sent and answers its pings. Never waits for Discord to send.
    pub fn listen(&mut self) {
        while self.alive {
            let more = self.pipe.read(|bytes| self.frames.push(bytes));
            while self.alive {
                match self.frames.next() {
                    Ok(Some((op, body))) => self.received(op, &body),
                    Ok(None) => break,
                    Err(length) => {
                        log::write(&format!("bad frame from Discord, length {length}"));
                        self.alive = false;
                    }
                }
            }
            match more {
                Ok(true) => {}
                Ok(false) => break,
                Err(_) => self.alive = false, // the pipe ended
            }
        }
    }

    /// Only the answer to our own command is kept. READY holds the user's details, so it is never logged.
    fn received(&mut self, op: u32, body: &[u8]) {
        match op {
            frames::PING => {
                self.send(frames::PONG, body);
            }
            frames::CLOSE => {
                log::write(&format!("Discord closes: {}", String::from_utf8_lossy(body)));
                self.alive = false;
            }
            frames::FRAME => {
                let text = String::from_utf8_lossy(body);
                if json::field(&text, "evt").as_deref() == Some("READY") {
                    self.ready = true;
                } else if !self.nonce.is_empty() && json::field(&text, "nonce").as_ref() == Some(&self.nonce) {
                    self.reply = Some(text.into_owned());
                }
            }
            _ => {}
        }
    }

    /// True once the condition holds; false on timeout or when the connection ends first.
    fn wait_for(&mut self, time: Duration, condition: impl Fn(&Discord) -> bool) -> bool {
        let began = Instant::now();
        loop {
            self.listen();
            if condition(self) {
                return true;
            }
            let left = time.saturating_sub(began.elapsed());
            if !self.alive || left.is_zero() {
                return false;
            }
            win::wait(Some(&self.pipe), None, left);
        }
    }

    fn send(&mut self, op: u32, body: &[u8]) -> bool {
        match self.pipe.write(&frames::build(op, body), SEND_TIME) {
            Ok(()) => return true,
            Err(e) if e.kind() == ErrorKind::TimedOut => log::write("Discord took too long to read"),
            Err(e) => log::write(&format!("sending failed: {e}")),
        }
        self.alive = false;
        false
    }
}
