//! The Windows functions the program needs, behind safe wrappers. All `unsafe` code is in this file.
use std::ffi::{OsStr, OsString, c_void};
use std::fs::OpenOptions;
use std::io::{Error, ErrorKind, Result};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::time::Duration;

type Raw = *mut c_void;
type Bool = i32;

const ERROR_ALREADY_EXISTS: i32 = 183;
const ERROR_IO_INCOMPLETE: i32 = 996;
const ERROR_IO_PENDING: i32 = 997;
const WAIT_OBJECT_0: u32 = 0;
const WAIT_TIMEOUT: u32 = 258;

#[repr(C)]
struct ProcessEntry {
    size: u32,
    usage: u32,
    pid: u32,
    heap: usize,
    module: u32,
    threads: u32,
    parent: u32,
    priority: i32,
    flags: u32,
    name: [u16; 260],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FileTime {
    low: u32,
    high: u32,
}

impl FileTime {
    fn from_ticks(ticks: u64) -> FileTime {
        FileTime { low: ticks as u32, high: (ticks >> 32) as u32 }
    }
    fn ticks(self) -> u64 {
        u64::from(self.high) << 32 | u64::from(self.low)
    }
}

#[repr(C)]
struct UnicodeString {
    length: u16,
    max_length: u16,
    buffer: *const u16,
}

#[repr(C)]
#[derive(Default)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct Overlapped {
    internal: usize,
    internal_high: usize,
    offset: u64,
    event: Raw,
}

impl Overlapped {
    fn with(event: &OwnedHandle) -> Overlapped {
        Overlapped { internal: 0, internal_high: 0, offset: 0, event: event.as_raw_handle() }
    }
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateMutexW(security: *const c_void, owned: Bool, name: *const u16) -> Raw;
    fn CreateEventW(security: *const c_void, manual: Bool, set: Bool, name: *const u16) -> Raw;
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> Raw;
    fn Process32FirstW(snapshot: Raw, entry: *mut ProcessEntry) -> Bool;
    fn Process32NextW(snapshot: Raw, entry: *mut ProcessEntry) -> Bool;
    fn OpenProcess(access: u32, inherit: Bool, pid: u32) -> Raw;
    fn GetProcessTimes(
        process: Raw,
        made: *mut FileTime,
        ended: *mut FileTime,
        kernel: *mut FileTime,
        user: *mut FileTime,
    ) -> Bool;
    fn QueryFullProcessImageNameW(process: Raw, flags: u32, name: *mut u16, size: *mut u32) -> Bool;
    fn WaitForSingleObject(handle: Raw, ms: u32) -> u32;
    fn WaitForMultipleObjects(count: u32, handles: *const Raw, all: Bool, ms: u32) -> u32;
    fn ReadFile(file: Raw, buffer: *mut u8, size: u32, read: *mut u32, overlapped: *mut Overlapped) -> Bool;
    fn WriteFile(file: Raw, buffer: *const u8, size: u32, written: *mut u32, overlapped: *mut Overlapped) -> Bool;
    fn GetOverlappedResult(file: Raw, overlapped: *const Overlapped, count: *mut u32, wait: Bool) -> Bool;
    fn CancelIoEx(file: Raw, overlapped: *const Overlapped) -> Bool;
    fn FileTimeToLocalFileTime(utc: *const FileTime, local: *mut FileTime) -> Bool;
}

#[link(name = "ntdll", kind = "raw-dylib")]
unsafe extern "system" {
    fn NtQueryInformationProcess(process: Raw, class: u32, buffer: *mut c_void, size: u32, needed: *mut u32) -> i32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn MessageBoxW(owner: Raw, text: *const u16, title: *const u16, kind: u32) -> i32;
    fn EnumWindows(each: unsafe extern "system" fn(Raw, isize) -> Bool, arg: isize) -> Bool;
    fn GetWindowThreadProcessId(window: Raw, pid: *mut u32) -> u32;
    fn IsWindowVisible(window: Raw) -> Bool;
    fn GetWindowRect(window: Raw, rect: *mut Rect) -> Bool;
    fn GetClassNameW(window: Raw, name: *mut u16, max: i32) -> i32;
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn ShellExecuteW(
        owner: Raw,
        verb: *const u16,
        file: *const u16,
        args: *const u16,
        folder: *const u16,
        show: i32,
    ) -> isize;
}

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

fn millis(time: Duration) -> u32 {
    u32::try_from(time.as_millis()).unwrap_or(u32::MAX - 1) // u32::MAX would mean forever
}

/// Takes over a handle a function returned; null means it failed.
fn own(handle: Raw) -> Result<OwnedHandle> {
    if handle.is_null() {
        return Err(Error::last_os_error());
    }
    // SAFETY: a fresh, valid handle from a function that gives us ownership of it.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

/// Holds the named mutex for as long as the result lives; None when another process has it.
pub fn single_copy(name: &str) -> Result<Option<OwnedHandle>> {
    let name = wide(name);
    // SAFETY: the name is zero-terminated and outlives the call.
    let handle = unsafe { CreateMutexW(null(), 1, name.as_ptr()) };
    let existed = Error::last_os_error().raw_os_error() == Some(ERROR_ALREADY_EXISTS);
    let handle = own(handle)?;
    Ok((!existed).then_some(handle))
}

/// Unix seconds moved by the present difference between UTC and this PC's clock.
pub fn local_seconds(utc: i64) -> i64 {
    const TO_1601: i64 = 11_644_473_600;
    let ticks = utc.checked_add(TO_1601).and_then(|s| s.checked_mul(10_000_000));
    let Some(ticks) = ticks.and_then(|t| u64::try_from(t).ok()) else {
        return utc;
    };
    let from = FileTime::from_ticks(ticks);
    let mut to = FileTime::default();
    // SAFETY: both point to live FILETIMEs.
    if unsafe { FileTimeToLocalFileTime(&from, &mut to) } == 0 {
        return utc;
    }
    (to.ticks() / 10_000_000) as i64 - TO_1601
}

pub struct Listed {
    pub pid: u32,
    pub parent: u32,
    pub name: String,
}

/// Every running process.
pub fn processes() -> Result<Vec<Listed>> {
    const SNAP_PROCESSES: u32 = 2;
    // SAFETY: plain values; failure is INVALID_HANDLE_VALUE.
    let snapshot = unsafe { CreateToolhelp32Snapshot(SNAP_PROCESSES, 0) };
    if snapshot as isize == -1 {
        return Err(Error::last_os_error());
    }
    let snapshot = own(snapshot)?;
    let mut entry = ProcessEntry {
        size: size_of::<ProcessEntry>() as u32,
        usage: 0,
        pid: 0,
        heap: 0,
        module: 0,
        threads: 0,
        parent: 0,
        priority: 0,
        flags: 0,
        name: [0; 260],
    };
    let mut all = Vec::with_capacity(512);
    // SAFETY: the snapshot is open and the entry has its size filled in.
    let mut more = unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) };
    while more != 0 {
        let name = entry.name.split(|&c| c == 0).next().unwrap_or_default();
        all.push(Listed { pid: entry.pid, parent: entry.parent, name: String::from_utf16_lossy(name) });
        // SAFETY: as above.
        more = unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) };
    }
    if all.is_empty() { Err(Error::other("it is empty")) } else { Ok(all) }
}

/// An open process: its pid can't be given to another one while this lives.
pub struct Process(OwnedHandle);

impl Process {
    pub fn open(pid: u32) -> Result<Process> {
        const QUERY_LIMITED: u32 = 0x1000;
        const SYNCHRONIZE: u32 = 0x10_0000;
        // SAFETY: plain values.
        own(unsafe { OpenProcess(QUERY_LIMITED | SYNCHRONIZE, 0, pid) }).map(Process)
    }

    pub fn is_alive(&self) -> bool {
        // SAFETY: our own open handle.
        unsafe { WaitForSingleObject(self.0.as_raw_handle(), 0) == WAIT_TIMEOUT }
    }

    /// When it started, in 100 ns since 1601.
    pub fn started(&self) -> Option<u64> {
        let [mut made, mut ended, mut kernel, mut user] = [FileTime::default(); 4];
        // SAFETY: our own open handle and four live FILETIMEs.
        let ok = unsafe { GetProcessTimes(self.0.as_raw_handle(), &mut made, &mut ended, &mut kernel, &mut user) };
        (ok != 0).then(|| made.ticks())
    }

    /// Its program file.
    pub fn path(&self) -> Option<PathBuf> {
        let mut name = vec![0u16; 32 * 1024];
        let mut size = name.len() as u32;
        // SAFETY: the buffer holds `size` characters.
        let ok = unsafe { QueryFullProcessImageNameW(self.0.as_raw_handle(), 0, name.as_mut_ptr(), &mut size) };
        let name = name.get(..size as usize).filter(|_| ok != 0)?;
        Some(OsString::from_wide(name).into())
    }

    pub fn command_line(&self) -> Option<String> {
        const COMMAND_LINE: u32 = 60;
        let process = self.0.as_raw_handle();
        let mut needed = 0u32;
        // SAFETY: asks for the size only: no buffer, zero length.
        unsafe { NtQueryInformationProcess(process, COMMAND_LINE, null_mut(), 0, &mut needed) };
        // A UNICODE_STRING with its characters behind it; 64 KiB of text is the most there can be.
        let bytes = needed as usize;
        if !(size_of::<UnicodeString>()..=128 * 1024).contains(&bytes) {
            return None;
        }
        let mut buffer = vec![0u64; bytes.div_ceil(8)];
        // SAFETY: the buffer is at least `needed` bytes and aligned for a UNICODE_STRING.
        let status = unsafe {
            NtQueryInformationProcess(process, COMMAND_LINE, buffer.as_mut_ptr().cast(), needed, &mut needed)
        };
        if status < 0 {
            return None;
        }
        // SAFETY: on success the buffer begins with a UNICODE_STRING.
        let text = unsafe { buffer.as_ptr().cast::<UnicodeString>().read() };
        let units = usize::from(text.length) / 2;
        let offset = (text.buffer as usize).checked_sub(buffer.as_ptr() as usize)?;
        if offset % 2 != 0 || offset + units * 2 > buffer.len() * 8 {
            return None;
        }
        // SAFETY: just checked to lie inside the buffer, aligned for u16.
        let units = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u16>().add(offset / 2), units) };
        Some(String::from_utf16_lossy(units))
    }
}

/// Whether a process has a visible window as large as a game's that isn't a console.
pub fn has_game_window(pid: u32) -> bool {
    struct Search {
        pid: u32,
        found: bool,
    }
    unsafe extern "system" fn each(window: Raw, arg: isize) -> Bool {
        // SAFETY: `arg` is the Search below, alive and unshared for the whole enumeration;
        // the buffers passed on are local and their sizes are given.
        unsafe {
            let search = &mut *(arg as *mut Search);
            let mut owner = 0;
            GetWindowThreadProcessId(window, &mut owner);
            if owner != search.pid || IsWindowVisible(window) == 0 {
                return 1;
            }
            let mut class = [0u16; 64];
            let length = GetClassNameW(window, class.as_mut_ptr(), class.len() as i32);
            let class = String::from_utf16_lossy(class.get(..length as usize).unwrap_or_default());
            if class == "ConsoleWindowClass" || class == "PseudoConsoleWindow" {
                return 1;
            }
            let mut r = Rect::default();
            search.found = GetWindowRect(window, &mut r) != 0
                && r.right.saturating_sub(r.left) >= 640
                && r.bottom.saturating_sub(r.top) >= 360;
            Bool::from(!search.found)
        }
    }
    let mut search = Search { pid, found: false };
    // SAFETY: `each` matches the signature asked for and runs only during this call.
    unsafe { EnumWindows(each, &raw mut search as isize) };
    search.found
}

pub fn warn(text: &str) {
    const ICON_WARNING: u32 = 0x30;
    let (text, title) = (wide(text), wide("GTA6-Discord"));
    // SAFETY: both strings are zero-terminated and outlive the call.
    unsafe { MessageBoxW(null_mut(), text.as_ptr(), title.as_ptr(), ICON_WARNING) };
}

/// Opens a file as a double-click in its folder would.
pub fn open_file(file: &Path, folder: &Path) -> Result<()> {
    const SHOW_NORMAL: i32 = 1;
    let (file, folder) = (wide(file), wide(folder));
    // SAFETY: the strings are zero-terminated and outlive the call.
    let code = unsafe { ShellExecuteW(null_mut(), null(), file.as_ptr(), null(), folder.as_ptr(), SHOW_NORMAL) };
    if code > 32 { Ok(()) } else { Err(Error::last_os_error()) }
}

/// What ended a wait.
pub enum Woken {
    Pipe,
    Process,
    Time,
}

/// Waits until the pipe has something (read it then), the process ends or the time is up.
pub fn wait(pipe: Option<&Pipe>, process: Option<&Process>, time: Duration) -> Woken {
    let pipe = pipe.map(|p| (p.read_done.as_raw_handle(), Woken::Pipe));
    let process = process.map(|p| (p.0.as_raw_handle(), Woken::Process));
    let (handles, meaning): (Vec<Raw>, Vec<Woken>) = pipe.into_iter().chain(process).unzip();
    if handles.is_empty() {
        std::thread::sleep(time);
        return Woken::Time;
    }
    // SAFETY: the handles are open: they belong to the references passed in.
    let result = unsafe { WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, millis(time)) };
    match meaning.into_iter().nth(result.wrapping_sub(WAIT_OBJECT_0) as usize) {
        Some(woken) => woken,
        None => {
            if result != WAIT_TIMEOUT {
                std::thread::sleep(time); // it failed: at least don't spin
            }
            Woken::Time
        }
    }
}

const READ_SIZE: usize = 4096;

/// What Windows writes to while a read is under way. Lives on the heap at a fixed place.
struct Reading {
    overlapped: Overlapped,
    buffer: [u8; READ_SIZE],
}

/// A named pipe opened for overlapped reading and writing, so that neither can block the program.
pub struct Pipe {
    file: OwnedHandle,
    read_done: OwnedHandle,
    write_done: OwnedHandle,
    reading: *mut Reading,
    under_way: bool,
}

impl Pipe {
    pub fn open(name: &str) -> Result<Pipe> {
        const OVERLAPPED: u32 = 0x4000_0000;
        const ANONYMOUS: u32 = 0; // the other side can't act as this user
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(OVERLAPPED)
            .security_qos_flags(ANONYMOUS)
            .open(name)?;
        let read_done = new_event()?;
        let write_done = new_event()?;
        let reading = Reading { overlapped: Overlapped::with(&read_done), buffer: [0; READ_SIZE] };
        let reading = Box::into_raw(Box::new(reading));
        let mut pipe = Pipe { file: file.into(), read_done, write_done, reading, under_way: false };
        pipe.start_read()?;
        Ok(pipe)
    }

    fn start_read(&mut self) -> Result<()> {
        // SAFETY: no read is under way, so nobody else uses `reading`; it stays allocated until the
        // read has ended (see Drop). Only raw pointers to it are made.
        let ok = unsafe {
            let buffer = (&raw mut (*self.reading).buffer).cast::<u8>();
            let overlapped = &raw mut (*self.reading).overlapped;
            ReadFile(self.file.as_raw_handle(), buffer, READ_SIZE as u32, null_mut(), overlapped)
        };
        if ok == 0 {
            let e = Error::last_os_error();
            if e.raw_os_error() != Some(ERROR_IO_PENDING) {
                return Err(e);
            }
        }
        self.under_way = true;
        Ok(())
    }

    /// Hands what has arrived to `take`; false when there is nothing new. Never waits.
    pub fn read(&mut self, take: impl FnOnce(&[u8])) -> Result<bool> {
        if !self.under_way {
            self.start_read()?;
        }
        let mut count = 0;
        // SAFETY: our file and the OVERLAPPED of the read under way on it.
        let ok = unsafe {
            GetOverlappedResult(self.file.as_raw_handle(), &raw const (*self.reading).overlapped, &mut count, 0)
        };
        if ok == 0 {
            let e = Error::last_os_error();
            if e.raw_os_error() == Some(ERROR_IO_INCOMPLETE) {
                return Ok(false);
            }
            self.under_way = false;
            return Err(e);
        }
        self.under_way = false;
        // SAFETY: the read has ended, so Windows no longer writes here and nobody else does.
        let buffer = unsafe { &(*self.reading).buffer };
        take(buffer.get(..count as usize).unwrap_or(buffer));
        self.start_read()?;
        Ok(true)
    }

    /// Sends all of `bytes`, giving up after `time`.
    pub fn write(&mut self, bytes: &[u8], time: Duration) -> Result<()> {
        let size = u32::try_from(bytes.len()).map_err(Error::other)?;
        let file = self.file.as_raw_handle();
        let mut sending = Overlapped::with(&self.write_done);
        let overlapped = &raw mut sending;
        let mut count = 0;
        // SAFETY: `bytes` and `sending` outlive the write: every way out below first makes sure
        // that it has ended, by waiting for it or by cancelling it and waiting for that.
        unsafe {
            if WriteFile(file, bytes.as_ptr(), size, null_mut(), overlapped) == 0 {
                let e = Error::last_os_error();
                if e.raw_os_error() != Some(ERROR_IO_PENDING) {
                    return Err(e);
                }
                if WaitForSingleObject(self.write_done.as_raw_handle(), millis(time)) != WAIT_OBJECT_0 {
                    CancelIoEx(file, overlapped);
                    GetOverlappedResult(file, overlapped, &mut count, 1);
                    return Err(ErrorKind::TimedOut.into());
                }
            }
            if GetOverlappedResult(file, overlapped, &mut count, 1) == 0 {
                return Err(Error::last_os_error());
            }
        }
        if count == size { Ok(()) } else { Err(ErrorKind::WriteZero.into()) }
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        // SAFETY: `reading` came from Box::into_raw and is freed once, after any read has ended.
        unsafe {
            if self.under_way {
                let overlapped = &raw const (*self.reading).overlapped;
                let mut count = 0;
                CancelIoEx(self.file.as_raw_handle(), overlapped);
                GetOverlappedResult(self.file.as_raw_handle(), overlapped, &mut count, 1);
            }
            drop(Box::from_raw(self.reading));
        }
    }
}

fn new_event() -> Result<OwnedHandle> {
    // SAFETY: plain values: no name, manual reset, not set.
    own(unsafe { CreateEventW(null(), 1, 0, null()) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sees_itself() {
        let pid = std::process::id();
        let listed = processes().unwrap();
        let me = listed.iter().find(|p| p.pid == pid).unwrap();
        let process = Process::open(pid).unwrap();
        let path = process.path().unwrap();
        assert_eq!(path, std::env::current_exe().unwrap());
        assert_eq!(path.file_name().unwrap().to_str(), Some(me.name.as_str()));
        let command_line = process.command_line().unwrap();
        assert!(command_line.contains(path.file_stem().unwrap().to_str().unwrap()), "{command_line}");
        assert!(process.started().unwrap() > 130_000_000_000_000_000);
        assert!(process.is_alive());
        assert!(!has_game_window(pid));
    }

    #[test]
    fn no_such_process() {
        assert!(Process::open(u32::MAX - 4).is_err());
    }

    #[test]
    fn one_copy_only() {
        let name = format!(r"Local\GTA6-Discord-unit-test-{}", std::process::id());
        let first = single_copy(&name).unwrap();
        assert!(first.is_some());
        assert!(single_copy(&name).unwrap().is_none());
        drop(first);
        assert!(single_copy(&name).unwrap().is_some());
    }

    #[test]
    fn local_time_is_within_a_day() {
        assert!((local_seconds(1_700_000_000) - 1_700_000_000).abs() <= 15 * 3600);
        assert_eq!(local_seconds(i64::MAX), i64::MAX);
        assert_eq!(local_seconds(i64::MIN), i64::MIN);
    }
}
