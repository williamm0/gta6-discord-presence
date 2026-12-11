// Runs a copy of the program, with other pipe, process and mutex names, against a pretend Discord and
// a pretend game. Takes about five minutes:  cargo test --features test-copy --test end_to_end
use std::ffi::{OsStr, c_void};
use std::fs;
use std::io::{Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::ptr::null_mut;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

type Raw = *mut c_void;

#[link(name = "kernel32")]
unsafe extern "system" {
    #[rustfmt::skip]
    fn CreateNamedPipeW(
        name: *const u16,
        open: u32,
        mode: u32,
        instances: u32,
        out: u32,
        input: u32,
        wait: u32,
        security: *const c_void,
    ) -> Raw;
    fn PeekNamedPipe(pipe: Raw, buffer: Raw, size: u32, read: *mut u32, waiting: *mut u32, left: *mut u32) -> i32;
}

/// What the pretend Discord does with the next activity.
#[derive(Clone, Copy, PartialEq)]
enum Mood {
    Accept,
    RefuseText,
    Silent,
    HangUp,
}

struct Shared {
    mood: Mood,
    closed: bool,         // Discord is not running
    say: Option<Vec<u8>>, // raw bytes to send
    sent: Vec<(Instant, String)>,
    pongs: Vec<Vec<u8>>,
    connections: u32,
}

#[derive(Clone)]
struct Discord(Arc<Mutex<Shared>>);

impl Discord {
    fn new() -> Discord {
        let shared =
            Shared { mood: Mood::Accept, closed: true, say: None, sent: vec![], pongs: vec![], connections: 0 };
        let discord = Discord(Arc::new(Mutex::new(shared)));
        let server = discord.clone();
        std::thread::spawn(move || server.serve());
        discord
    }

    fn with<T>(&self, f: impl FnOnce(&mut Shared) -> T) -> T {
        f(&mut self.0.lock().unwrap())
    }

    fn open(&self) {
        self.with(|s| s.closed = false);
    }

    fn close(&self) {
        self.with(|s| s.closed = true);
    }

    fn serve(&self) {
        let name: Vec<u16> = OsStr::new(r"\\.\pipe\gta6-presence-test-0").encode_wide().chain([0]).collect();
        loop {
            if self.with(|s| s.closed) {
                std::thread::sleep(Duration::from_millis(20));
                continue;
            }
            // SAFETY: plain values and a zero-terminated name; the handle goes to a File that closes it.
            let mut pipe = unsafe {
                let handle = CreateNamedPipeW(name.as_ptr(), 3, 0, 1, 65536, 65536, 0, std::ptr::null());
                assert!(handle as isize != -1, "{}", std::io::Error::last_os_error());
                fs::File::from_raw_handle(handle)
            };
            let Some((0, hello)) = self.frame(&mut pipe) else { continue };
            assert_eq!(hello, br#"{"v":1,"client_id":"1445160676522856458"}"#);
            self.with(|s| s.connections += 1);
            let ready = br#"{"cmd":"DISPATCH","evt":"READY","data":{"user":{"username":"SECRET-USER"}},"nonce":null}"#;
            // In two parts, as a pipe may deliver it.
            let ready = frame(1, ready);
            let (a, b) = ready.split_at(5);
            let _ = pipe.write_all(a);
            std::thread::sleep(Duration::from_millis(30));
            let _ = pipe.write_all(b);
            while let Some((op, body)) = self.frame(&mut pipe) {
                match op {
                    1 => {
                        let text = String::from_utf8(body).unwrap();
                        let nonce = field(&text, "nonce");
                        let mood = self.with(|s| {
                            s.sent.push((Instant::now(), text.clone()));
                            s.mood
                        });
                        let reply = match mood {
                            Mood::RefuseText if text.contains("details") => {
                                format!(
                                    r#"{{"cmd":"SET_ACTIVITY","data":{{"code":4000}},"evt":"ERROR","nonce":"{nonce}"}}"#
                                )
                            }
                            Mood::Silent => continue,
                            Mood::HangUp => break,
                            _ => format!(r#"{{"cmd":"SET_ACTIVITY","data":null,"evt":null,"nonce":"{nonce}"}}"#),
                        };
                        // Answers to others come in between and don't count.
                        let other = frame(1, br#"{"cmd":"X","evt":"ERROR","nonce":"other"}"#);
                        let _ = pipe.write_all(&[other, frame(1, reply.as_bytes())].concat());
                    }
                    4 => self.with(|s| s.pongs.push(body)),
                    _ => panic!("opcode {op}"),
                }
            }
        }
    }

    /// The next frame, or None when the connection ends from either side.
    fn frame(&self, pipe: &mut fs::File) -> Option<(u32, Vec<u8>)> {
        let mut head = [0; 8];
        loop {
            let say = self.with(|s| if s.closed { None } else { Some(s.say.take()) })?;
            let mut waiting = 0;
            // SAFETY: an open pipe; only the count is asked for.
            let ok =
                unsafe { PeekNamedPipe(pipe.as_raw_handle(), null_mut(), 0, null_mut(), &mut waiting, null_mut()) };
            const NOT_CONNECTED_YET: i32 = 230;
            if ok == 0 && std::io::Error::last_os_error().raw_os_error() != Some(NOT_CONNECTED_YET) {
                return None;
            }
            if let Some(bytes) = say {
                pipe.write_all(&bytes).ok()?;
            }
            if waiting >= 8 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        pipe.read_exact(&mut head).ok()?;
        let length = u32::from_le_bytes(head[4..].try_into().unwrap()) as usize;
        let mut body = vec![0; length];
        pipe.read_exact(&mut body).ok()?;
        Some((u32::from_le_bytes(head[..4].try_into().unwrap()), body))
    }

    /// Waits for the next activity after the first `seen`.
    fn activity(&self, seen: &mut usize, seconds: u64) -> (Instant, String) {
        let mut got = None;
        wait_until(seconds, "an activity", || {
            got = self.with(|s| s.sent.get(*seen).cloned());
            got.is_some()
        });
        *seen += 1;
        got.unwrap()
    }
}

fn frame(op: u32, body: &[u8]) -> Vec<u8> {
    [&op.to_le_bytes()[..], &(body.len() as u32).to_le_bytes()[..], body].concat()
}

/// The text or number after a name in JSON that is known to be plain.
fn field(json: &str, name: &str) -> String {
    let Some((_, rest)) = json.split_once(&format!("\"{name}\":")) else { return String::new() };
    let end = rest.find([',', '}']).unwrap();
    rest[..end].trim_matches('"').to_owned()
}

fn wait_until(seconds: u64, what: &str, mut condition: impl FnMut() -> bool) {
    let began = Instant::now();
    while !condition() {
        assert!(began.elapsed() < Duration::from_secs(seconds), "waited {seconds} s for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Stopped when the test is over, however it ends.
struct Running(Child);

impl Running {
    fn exit_code(&mut self, seconds: u64) -> i32 {
        let mut code = None;
        wait_until(seconds, "the program's end", || {
            code = self.0.try_wait().unwrap();
            code.is_some()
        });
        code.unwrap().code().unwrap()
    }
    fn stop(mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Place(PathBuf);

impl Place {
    fn new() -> Place {
        let place = Place(std::env::temp_dir().join(format!("gta6-presence-e2e-{}", std::process::id())));
        for folder in ["app", r"pkg\bin", r"pkg\logs", "roaming", "local"] {
            fs::create_dir_all(place.0.join(folder)).unwrap();
        }
        fs::copy(env!("CARGO_BIN_EXE_GTA6-Discord"), place.0.join(r"app\GTA6-Discord.exe")).unwrap();
        for copy in [r"pkg\bin\fake-larp.exe", r"pkg\bin\fake-other.exe", r"pkg\fake-larp-launcher.exe"] {
            fs::copy(std::env::current_exe().unwrap(), place.0.join(copy)).unwrap();
        }
        fs::write(place.0.join(r"pkg\play.cmd"), "@\"%~dp0bin\\fake-larp.exe\" run \"D:\\some game\\game_scarlett_master.exe\" --execute --console series-s -- -skipToIIS\r\n").unwrap();
        place
    }

    fn app(&self, args: &[&str]) -> Running {
        let mut app = Command::new(self.0.join(r"app\GTA6-Discord.exe"));
        app.args(args).env("APPDATA", self.0.join("roaming")).env("LOCALAPPDATA", self.0.join("local"));
        Running(app.spawn().unwrap())
    }

    fn game(&self, program: &str, args: &[&str]) -> Running {
        Running(Command::new(self.0.join(r"pkg\bin").join(program)).args(args).spawn().unwrap())
    }

    fn play(&self) -> Running {
        self.game("fake-larp.exe", &["run", r"D:\some game\game_scarlett_master.exe", "--execute", "--", "-skipToIIS"])
    }

    fn log(&self) -> String {
        fs::read_to_string(self.0.join(r"app\presence.log")).unwrap_or_default()
    }

    fn clear_log(&self) {
        let _ = fs::remove_file(self.0.join(r"app\presence.log"));
    }

    fn expect_log(&self, seconds: u64, text: &str) {
        wait_until(seconds, text, || self.log().contains(text));
    }

    /// A save as the game makes it, in the given data folder.
    fn save(&self, data: &Path, title: &str) {
        let folder = data.join(r"7952987A\saves\1\2\SARC0015~x\v1");
        fs::create_dir_all(&folder).unwrap();
        let mut header = vec![0u8; 296];
        header[0] = 6;
        header[16..20].copy_from_slice(&(now() as u32).to_le_bytes());
        for (i, u) in format!("(Autosave) {title}").encode_utf16().enumerate() {
            header[36 + 2 * i..38 + 2 * i].copy_from_slice(&u.to_le_bytes());
        }
        fs::write(folder.join("0"), header).unwrap();
        let names = ["SARC0015", "SARC0015", "Save Game Header"];
        let manifest: Vec<u8> =
            names.iter().flat_map(|n| [&(n.len() as i32).to_le_bytes()[..], n.as_bytes()].concat()).collect();
        fs::write(folder.join("manifest"), manifest).unwrap();
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("\npresence.log:\n{}", self.log());
        }
        let _ = fs::write(self.0.join("stop"), "");
        std::thread::sleep(Duration::from_millis(500));
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64
}

fn main() {
    let exe = std::env::current_exe().unwrap();
    if exe.file_name().unwrap().to_str().unwrap().starts_with("fake-") {
        // The pretend game or launcher: runs until told to stop, five minutes at most.
        for _ in 0..3000 {
            if exe.ancestors().take(4).any(|f| f.join("stop").exists()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        return;
    }
    let place = Place::new();
    let discord = Discord::new();
    type Scenario = fn(&Place, &Discord);
    let scenarios: [(&str, Scenario); 7] = [
        ("absent Discord, then everything shown on time", shown),
        ("dropped pipe, silence, bad frames", broken_connections),
        ("text refused", text_refused),
        ("game ends and starts again", game_restarts),
        ("started by a .cmd file or another program", other_ways_to_play),
        ("--test and second copies", test_mode),
        ("launcher", launcher_mode),
    ];
    for (name, scenario) in scenarios {
        let began = Instant::now();
        print!("{name} ... ");
        let _ = std::io::stdout().flush();
        place.clear_log();
        discord.with(|s| {
            s.mood = Mood::Accept;
            s.sent.clear();
            s.pongs.clear();
            s.connections = 0;
        });
        scenario(&place, &discord);
        discord.close();
        assert!(!place.log().contains("SECRET"), "the log holds Discord's user details");
        println!("ok ({} s)", began.elapsed().as_secs());
    }
}

fn shown(place: &Place, discord: &Discord) {
    let mut app = place.app(&[]);
    let seen = &mut 0;
    let other_job = place.game("fake-larp.exe", &["precompile", "--progress"]);
    std::thread::sleep(Duration::from_secs(4));
    assert!(!place.log().contains("game running"));
    let game = place.play();
    let started = now();
    place.expect_log(5, "game running (pid ");
    place.expect_log(5, "Discord isn't reachable");
    std::thread::sleep(Duration::from_secs(12));
    assert_eq!(place.log().matches("isn't reachable").count(), 1);

    discord.open();
    let (at1, first) = discord.activity(seen, 16);
    let start = field(&first, "start");
    assert!((start.parse::<i64>().unwrap() / 1000 - started).abs() <= 2, "{first}");
    let expected = format!(
        r#"{{"cmd":"SET_ACTIVITY","args":{{"pid":{},"activity":{{"type":0,"timestamps":{{"start":{start}}},"instance":false}}}},"nonce":"{}"}}"#,
        game.0.id(),
        field(&first, "nonce")
    );
    assert_eq!(first, expected);

    // A ping is answered at once, though nothing else is going on.
    discord.with(|s| s.say = Some(frame(3, b"{\"n\":1}")));
    wait_until(1, "a pong", || discord.with(|s| s.pongs == [b"{\"n\":1}"]));

    // The mission, not sooner than 15 s after the last update.
    place.save(&place.0.join(r"pkg\data"), "A \"Quoted\" Mission");
    let (at2, second) = discord.activity(seen, 20);
    assert!(second.contains(r#""details":"Last mission: A \"Quoted\" Mission","timestamps""#), "{second}");
    assert!(at2 - at1 >= Duration::from_millis(14_900), "{:?}", at2 - at1);
    assert_eq!(field(&second, "start"), start);

    // The menu, from the log of this session.
    let stamp = "2100-01-01T00:00:00.000000Z"; // not earlier than the game
    let menu = format!("\x1b[2m{stamp}\x1b[0m  DLSS frame generation: paused (map/pause: no world frame)\n");
    fs::write(place.0.join(r"pkg\logs\play.log"), menu).unwrap();
    let (at3, third) = discord.activity(seen, 25);
    assert!(third.contains(r#"Mission","state":"In menus","#), "{third}");
    assert!(at3 - at2 >= Duration::from_millis(14_900), "{:?}", at3 - at2);
    other_job.stop();

    // No launcher set: ends a while after the last game.
    let pid = game.0.id();
    game.stop();
    let (_, last) = discord.activity(seen, 2);
    assert!(last.contains(&format!(r#""args":{{"pid":{pid},"activity":null}}"#)), "{last}");
    let ended = Instant::now();
    assert_eq!(app.exit_code(30), 0);
    assert!(ended.elapsed() > Duration::from_secs(15), "{:?}", ended.elapsed());
    assert!(place.log().contains("no game for a while"));
    assert!(!place.log().contains("launcher"));
    assert_eq!(discord.with(|s| s.sent.len()), 4);
    fs::remove_file(place.0.join(r"pkg\logs\play.log")).unwrap();
}

fn broken_connections(place: &Place, discord: &Discord) {
    discord.open();
    let _app = place.app(&[]);
    let seen = &mut 0;
    let _game = place.play();
    let start = field(&discord.activity(seen, 8).1, "start");

    discord.close();
    place.expect_log(2, "Discord closed the connection");
    std::thread::sleep(Duration::from_secs(1));
    discord.open();
    assert_eq!(field(&discord.activity(seen, 16).1, "start"), start, "the timer after a dropped pipe");

    discord.with(|s| s.say = Some([1, 0, 0, 0, 0xff, 0xff, 0xff, 0x7f].to_vec()));
    place.expect_log(2, "bad frame from Discord, length 2147483647");
    assert_eq!(field(&discord.activity(seen, 16).1, "start"), start, "the timer after a bad frame");

    discord.with(|s| s.say = Some(frame(2, br#"{"code":1000,"message":"bye"}"#)));
    place.expect_log(2, r#"Discord closes: {"code":1000,"message":"bye"}"#);

    // Discord hangs up on an activity, then never answers one: tried again after a minute each.
    discord.with(|s| s.mood = Mood::HangUp);
    discord.activity(seen, 16);
    place.expect_log(7, "not shown, Discord says: (no reply)");
    let mark = Instant::now();
    discord.with(|s| s.mood = Mood::Silent);
    assert_eq!(field(&discord.activity(seen, 70).1, "start"), start, "the timer after an error");
    assert!(mark.elapsed() >= Duration::from_secs(58), "{:?}", mark.elapsed());
    wait_until(8, "the second", || place.log().matches("(no reply)").count() == 2);
}

fn text_refused(place: &Place, discord: &Discord) {
    discord.with(|s| s.mood = Mood::RefuseText);
    discord.open();
    let _app = place.app(&[]);
    let seen = &mut 0;
    let game = place.play();
    let started = now();
    place.expect_log(5, "game running");
    while now() == started {} // the save's time has whole seconds only
    place.save(&place.0.join(r"roaming\GimzzyLarp\data"), "Refused");
    discord.activity(seen, 8);
    let (at, with_text) = discord.activity(seen, 25);
    assert!(with_text.contains("Last mission: Refused"), "{with_text}");
    place.expect_log(2, r#"not shown, Discord says: {"cmd":"SET_ACTIVITY","data":{"code":4000},"evt":"ERROR""#);
    let (again, plain) = discord.activity(seen, 16);
    assert!(!plain.contains("details") && plain.contains("timestamps"), "{plain}");
    assert!(again - at >= Duration::from_secs(9), "{:?}", again - at);
    game.stop();
}

fn game_restarts(place: &Place, discord: &Discord) {
    discord.open();
    let _app = place.app(&[]);
    let seen = &mut 0;
    let game = place.play();
    let pid = game.0.id();
    let first = discord.activity(seen, 8).1;
    game.stop();
    let cleared = discord.activity(seen, 2).1;
    assert!(cleared.contains(&format!(r#"{{"pid":{pid},"activity":null}}"#)), "{cleared}");
    let game = place.play();
    let second = discord.activity(seen, 8).1;
    assert_eq!(field(&second, "pid"), game.0.id().to_string());
    assert!(field(&second, "start") > field(&first, "start"));
    assert!(!second.contains("details"), "a save from before this game: {second}");
    // A second game at the same time changes nothing.
    let later = place.play();
    std::thread::sleep(Duration::from_secs(7));
    assert_eq!(discord.with(|s| s.sent.len()), 3);
    // When the first one ends, the second one is shown.
    game.stop();
    assert!(discord.activity(seen, 2).1.contains(r#""activity":null"#));
    assert_eq!(field(&discord.activity(seen, 16).1, "pid"), later.0.id().to_string());
}

fn other_ways_to_play(place: &Place, discord: &Discord) {
    discord.open();
    let _app = place.app(&[]);
    let seen = &mut 0;
    let pid = |text: &str| field(text, "pid");
    let cmd = Command::new("cmd").arg("/c").arg(place.0.join(r"pkg\play.cmd")).spawn().unwrap();
    let cmd = Running(cmd);
    let by_cmd = discord.activity(seen, 8).1;
    assert_ne!(pid(&by_cmd), cmd.0.id().to_string());
    fs::write(place.0.join(r"pkg\stop"), "").unwrap();
    assert!(discord.activity(seen, 3).1.contains(r#""activity":null"#));
    fs::remove_file(place.0.join(r"pkg\stop")).unwrap();

    let not_it = place.game("fake-other.exe", &["run", r"D:\x\other.exe", "--execute"]);
    let other = place.game("fake-other.exe", &["run", r"D:\x\game_scarlett_master.exe", "--execute"]);
    assert_eq!(pid(&discord.activity(seen, 8).1), other.0.id().to_string());
    other.stop();
    assert!(discord.activity(seen, 2).1.contains(r#""activity":null"#));
    not_it.stop();
}

fn test_mode(place: &Place, discord: &Discord) {
    assert_eq!(place.app(&["--test"]).exit_code(15), 2);
    assert!(place.log().contains("--test: FAILED, Discord never accepted it"));
    discord.open();
    place.save(&place.0.join(r"roaming\larp-launcher\data"), "Any Save");
    let mut app = place.app(&["--test"]);
    let seen = &mut 0;
    assert!(discord.activity(seen, 5).1.contains("Last mission: Any Save"));
    assert_eq!(place.app(&["--test"]).exit_code(2), 1);
    assert_eq!(place.app(&[]).exit_code(2), 0);
    assert_eq!(app.exit_code(15), 0);
    assert!(discord.activity(seen, 1).1.contains(r#""activity":null"#));
    let log = place.log();
    assert!(log.contains("--test: another copy is already running") && log.contains("--test: passed"));
    assert!(log.ends_with(" exit\r\n"));
}

fn launcher_mode(place: &Place, discord: &Discord) {
    discord.open();
    let setting = place.0.join(r"app\launcher-path.txt");

    // A wrong path: one message box, shown until this test ends the program.
    fs::write(&setting, r"D:\not\there.exe").unwrap();
    let wrong = place.app(&[]);
    place.expect_log(3, r"launcher not started: The launcher is not at: D:\not\there.exe");
    std::thread::sleep(Duration::from_millis(1500));
    wrong.stop();
    assert_eq!(place.log().matches("not started").count(), 1);

    fs::write(&setting, format!("\"{}\"\r\n", place.0.join(r"pkg\fake-larp-launcher.exe").display())).unwrap();
    place.clear_log();
    let mut app = place.app(&[]);
    place.expect_log(5, "launcher started");
    // Longer than it waits without a launcher: it stays for as long as the launcher does.
    std::thread::sleep(Duration::from_secs(11));
    let game = place.play();
    let seen = &mut 0;
    discord.activity(seen, 8);
    fs::write(place.0.join(r"pkg\stop"), "").unwrap();
    let ended = Instant::now();
    assert!(discord.activity(seen, 3).1.contains(r#""activity":null"#));
    assert_eq!(app.exit_code(20), 0);
    assert!(ended.elapsed() >= Duration::from_secs(7), "{:?}", ended.elapsed());
    assert!(place.log().contains("launcher and game both closed"));
    assert_eq!(place.log().matches("launcher started").count(), 1);
    drop(game);
    fs::remove_file(place.0.join(r"pkg\stop")).unwrap();
    fs::remove_file(setting).unwrap();
}
