//! The crash guard. A marker is written before the library is loaded and removed once
//! Explorer has run well with it for a while; the same again while it is taken out. A marker
//! whose Explorer is gone means that we may have brought it down, so the library is not
//! loaded again until the user asks.

use crate::proto::{Handle, OFF_FILES};
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use windows_sys::Win32::Foundation::{FILETIME, STILL_ACTIVE};
use windows_sys::Win32::System::RemoteDesktop::*;
use windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};

/// In the units of FILETIME.
const SECOND: u64 = 10_000_000;
/// An Explorer that started this soon after a marker may have replaced one that we broke.
const SOON: u64 = 120 * SECOND;

pub struct Guard {
    dir: PathBuf,
}

/// One marker. Only that one is removed by `end`, never one that was written later.
pub struct Mark(String);

/// Several threads may use the same files.
static ONE: Mutex<()> = Mutex::new(());
/// Trips that could not be written down. They hold at least until Ace Rig closes.
static UNWRITTEN: Mutex<Vec<(PathBuf, String)>> = Mutex::new(Vec::new());

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn write(file: &Path, text: &str) -> std::io::Result<()> {
    fs::create_dir_all(file.parent().unwrap_or(file))?;
    let mut f = fs::File::create(file)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()
}

impl Guard {
    pub fn new(dir: &Path) -> Self {
        Guard { dir: dir.to_path_buf() }
    }

    fn attempt(&self) -> PathBuf {
        self.dir.join("attempt")
    }
    fn trip_file(&self) -> PathBuf {
        self.dir.join("tripped")
    }

    /// The kill switch as a file. It works with Ace Rig closed.
    pub fn switched_off(&self) -> bool {
        self.kept_off().is_some()
    }

    /// The same, in words for the user.
    pub fn kept_off(&self) -> Option<String> {
        let file = OFF_FILES.iter().map(|f| self.dir.join(f)).find(|f| f.exists())?;
        Some(format!("The file {} keeps it off. Delete that file to use this again.", file.display()))
    }

    /// Why it is staying off, if it is. Notices a marker left by an earlier run.
    pub fn tripped(&self) -> Option<String> {
        let _one = lock(&ONE);
        match fs::read_to_string(self.trip_file()) {
            Ok(why) => return Some(why),
            Err(e) if e.kind() != ErrorKind::NotFound => return Some("The crash guard turned the taskbar part off.".into()),
            Err(_) => {}
        }
        if let Some((_, why)) = lock(&UNWRITTEN).iter().find(|(d, _)| *d == self.dir) {
            return Some(why.clone());
        }
        let mark = match fs::read_to_string(self.attempt()) {
            Ok(m) => m,
            Err(e) if e.kind() == ErrorKind::NotFound => return None,
            Err(_) => String::new(),
        };
        let mut parts = mark.split_whitespace();
        let mut number = || parts.next().and_then(|p| p.parse::<u64>().ok()).unwrap_or(0);
        let (pid, born, at) = (number() as u32, number(), number());
        let leaving = parts.next() == Some("leaving");
        if pid != 0 && born != 0 && started(pid) == Some(born) {
            // Only Ace Rig went away; Explorer is still the same one.
            if now().saturating_sub(at) > SOON {
                let _ = fs::remove_file(self.attempt());
            }
            return None;
        }
        // Ace Rig closed just after the library had left, so nobody saw how it went on. If the
        // user has signed in since, that is why Explorer is another one. And a crashed Explorer
        // is replaced at once; one that started later has nothing to do with us.
        if leaving && (signed_in().is_some_and(|s| s > at) || shell_started().is_some_and(|s| s > at + SOON)) {
            let _ = fs::remove_file(self.attempt());
            return None;
        }
        let why = if leaving {
            "Windows Explorer closed or restarted just after the taskbar part was taken out."
        } else {
            "Windows Explorer closed or restarted just after the taskbar part was loaded."
        };
        self.record(why);
        Some(why.into())
    }

    fn record(&self, why: &str) {
        if write(&self.trip_file(), why).is_ok() {
            let _ = fs::remove_file(self.attempt());
        } else {
            // The marker stays: it may still say the same after a restart.
            lock(&UNWRITTEN).push((self.dir.clone(), why.into()));
        }
    }

    pub fn trip(&self, why: &str) {
        let _one = lock(&ONE);
        self.record(why);
    }

    /// The user turned it on again.
    pub fn clear_trip(&self) {
        let _one = lock(&ONE);
        lock(&UNWRITTEN).retain(|(d, _)| *d != self.dir);
        let _ = fs::remove_file(self.trip_file());
        let _ = fs::remove_file(self.attempt());
    }

    fn mark(&self, pid: u32, what: &str) -> Result<Mark, String> {
        let born = started(pid).ok_or("Windows Explorer could not be looked at.")?;
        let text = format!("{pid} {born} {} {what}", now());
        let _one = lock(&ONE);
        write(&self.attempt(), &text).map_err(|e| format!("The crash guard's marker could not be written: {e}"))?;
        Ok(Mark(text))
    }

    /// Must reach the disk before the load, or it could not be relied on.
    pub fn begin(&self, pid: u32) -> Result<Mark, String> {
        self.mark(pid, "loading")
    }

    /// The library is about to be taken out. That must go on even if this cannot be written.
    pub fn begin_leaving(&self, pid: u32) -> Option<Mark> {
        self.mark(pid, "leaving").ok()
    }

    /// The marker there is now, if it is about process `pid`.
    pub fn current(&self, pid: u32) -> Option<Mark> {
        let _one = lock(&ONE);
        let text = fs::read_to_string(self.attempt()).ok()?;
        (text.split_whitespace().next()?.parse() == Ok(pid)).then_some(Mark(text))
    }

    /// Whether another marker than this one was written since.
    pub fn replaced(&self, mark: &Mark) -> bool {
        let _one = lock(&ONE);
        fs::read_to_string(self.attempt()).is_ok_and(|now| now != mark.0)
    }

    pub fn end(&self, mark: &Mark) {
        let _one = lock(&ONE);
        if fs::read_to_string(self.attempt()).is_ok_and(|now| now == mark.0) {
            let _ = fs::remove_file(self.attempt());
        }
    }

    pub fn attempting(&self) -> bool {
        self.attempt().exists()
    }
}

fn join(t: FILETIME) -> u64 {
    (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64
}

fn now() -> u64 {
    let mut t = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    unsafe { GetSystemTimeAsFileTime(&mut t) };
    join(t)
}

/// When the user signed in to this session. Also right after a fast start of the PC, which
/// keeps the system running but signs everybody out.
fn signed_in() -> Option<u64> {
    let mut at = std::ptr::null_mut();
    let mut size = 0;
    unsafe {
        if WTSQuerySessionInformationW(WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTSSessionInfo, &mut at, &mut size) == 0 {
            return None;
        }
        let time = (size as usize >= std::mem::size_of::<WTSINFOW>()).then(|| std::ptr::read_unaligned(at as *const WTSINFOW).LogonTime);
        WTSFreeMemory(at.cast());
        time.filter(|t| *t > 0).map(|t| t as u64)
    }
}

/// When the Explorer that shows the desktop started.
fn shell_started() -> Option<u64> {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(GetShellWindow(), &mut pid) };
    started(pid)
}

/// How long a process has been running. None when it is not.
pub fn age(pid: u32) -> Option<std::time::Duration> {
    started(pid).map(|s| std::time::Duration::from_nanos(now().saturating_sub(s).saturating_mul(100)))
}

/// Whether a process of this name runs for the same user session, apart from `except`.
pub fn runs_here(name: &str, except: u32) -> bool {
    let (mut all, mut n) = (std::ptr::null_mut(), 0);
    unsafe {
        if WTSEnumerateProcessesW(WTS_CURRENT_SERVER_HANDLE, 0, 1, &mut all, &mut n) == 0 {
            return false;
        }
        let list = std::slice::from_raw_parts(all, n as usize);
        let here = list.iter().find(|p| p.ProcessId == std::process::id()).map(|p| p.SessionId);
        let same = |p: &WTS_PROCESS_INFOW| {
            let is = (0..).map(|i| *p.pProcessName.add(i)).take_while(|c| *c != 0);
            String::from_utf16_lossy(&is.collect::<Vec<_>>()).eq_ignore_ascii_case(name)
        };
        let found = list.iter().any(|p| Some(p.SessionId) == here && p.ProcessId != except && !p.pProcessName.is_null() && same(p));
        WTSFreeMemory(all.cast());
        found
    }
}

/// When a running process started. None when it is not running.
pub fn started(pid: u32) -> Option<u64> {
    unsafe {
        let h = Handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid));
        if h.0.is_null() {
            return None;
        }
        let mut code = 0;
        if GetExitCodeProcess(h.0, &mut code) == 0 || code != STILL_ACTIVE as u32 {
            return None;
        }
        let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut a, mut b, mut c, mut d) = (zero, zero, zero, zero);
        if GetProcessTimes(h.0, &mut a, &mut b, &mut c, &mut d) == 0 {
            return None;
        }
        Some(join(a))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh(name: &str) -> (Guard, PathBuf) {
        let dir = std::env::temp_dir().join(format!("ace-guard-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        (Guard::new(&dir), dir)
    }

    #[test]
    fn a_marker_from_a_running_process_is_not_a_crash() {
        let (g, dir) = fresh("alive");
        let me = std::process::id();
        let first = g.begin(me).unwrap();
        assert_eq!(g.tripped(), None);
        let second = g.begin_leaving(me).unwrap();
        g.end(&first);
        assert!(g.attempting(), "a later marker stays");
        g.end(&second);
        assert!(!g.attempting());
        // Long ago, and the same Explorer still runs: it went well.
        fs::write(dir.join("attempt"), format!("{me} {} 5 loading", started(me).unwrap())).unwrap();
        assert_eq!((g.tripped(), g.attempting()), (None, false));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn finds_a_process_of_this_session_by_name() {
        let own = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().to_uppercase();
        assert!(runs_here(&own, 0));
        assert!(!runs_here("ace-rig-no-such.exe", 0));
    }

    #[test]
    fn a_marker_from_a_gone_process_trips_and_stays() {
        let (g, dir) = fresh("gone");
        fs::write(dir.join("attempt"), format!("{} 12345 {} loading", std::process::id(), now())).unwrap();
        assert!(g.tripped().is_some(), "same number, another process");
        assert!(g.tripped().is_some() && !g.attempting());
        g.clear_trip();
        assert_eq!(g.tripped(), None);
        fs::write(dir.join("attempt"), "garbage").unwrap();
        assert!(g.tripped().is_some());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_marker_left_on_the_way_out() {
        let Some(shell) = shell_started() else { return };
        let (g, dir) = fresh("out");
        let mark = |at: u64| fs::write(dir.join("attempt"), format!("{} 12345 {at} leaving", std::process::id())).unwrap();
        let signed_in = signed_in().expect("the time of the sign-in");
        assert!(signed_in < now() && signed_in > now() - 400 * 86_400 * SECOND, "a plausible time");
        mark(shell - SOON - SECOND);
        assert_eq!((g.tripped(), g.attempting()), (None, false), "Explorer was restarted later on");
        mark(signed_in - SECOND);
        assert_eq!((g.tripped(), g.attempting()), (None, false), "from before the sign-in");
        // Later than the sign-in and shortly before Explorer, or after both.
        mark((shell - 3 * SECOND).max(signed_in + SECOND));
        assert!(g.tripped().is_some(), "Explorer was replaced at once");
        // A load that never came to an end is another matter.
        g.clear_trip();
        fs::write(dir.join("attempt"), format!("{} 12345 {} loading", std::process::id(), signed_in - SECOND)).unwrap();
        assert!(g.tripped().is_some());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_trip_that_cannot_be_written_keeps_the_marker() {
        let (g, dir) = fresh("full");
        g.begin(std::process::id()).unwrap();
        // A folder in the file's place makes every write fail.
        fs::create_dir(dir.join("tripped")).unwrap();
        g.trip("because");
        assert!(g.attempting() && g.tripped().is_some());
        fs::remove_dir(dir.join("tripped")).unwrap();
        assert_eq!(g.tripped(), Some("because".into()), "still known");
        g.clear_trip();
        assert_eq!(g.tripped(), None);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn off_files() {
        let (g, dir) = fresh("off");
        assert!(!g.switched_off());
        fs::write(dir.join("OFF.txt"), "").unwrap();
        assert!(g.switched_off());
        fs::remove_dir_all(dir).unwrap();
    }
}
