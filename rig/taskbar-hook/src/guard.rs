//! The crash guard. A marker is written before the library is loaded and removed once
//! Explorer has run well with it for a while. A marker whose Explorer is gone means the
//! load may have brought it down, so it is not tried again until the user asks.

use crate::proto::{Handle, OFF_FILES};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::{FILETIME, STILL_ACTIVE};
use windows_sys::Win32::System::Threading::*;

pub struct Guard {
    dir: PathBuf,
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
        OFF_FILES.iter().any(|f| self.dir.join(f).exists())
    }

    /// Why it is staying off, if it is. Notices a marker left by an earlier run.
    pub fn tripped(&self) -> Option<String> {
        if let Ok(why) = fs::read_to_string(self.trip_file()) {
            return Some(why);
        }
        let mark = fs::read_to_string(self.attempt()).ok()?;
        let mut parts = mark.split_whitespace().map(|p| p.parse::<u64>().unwrap_or(0));
        let (pid, born) = (parts.next().unwrap_or(0) as u32, parts.next().unwrap_or(0));
        if pid != 0 && born != 0 && started(pid) == Some(born) {
            return None; // Only Ace Rig went away; Explorer is still the same one.
        }
        let why = "Windows Explorer closed or restarted just after the taskbar part was loaded.";
        self.trip(why);
        Some(why.into())
    }

    pub fn trip(&self, why: &str) {
        let _ = fs::create_dir_all(&self.dir);
        let _ = fs::write(self.trip_file(), why);
        let _ = fs::remove_file(self.attempt());
    }

    /// The user turned it on again.
    pub fn clear_trip(&self) {
        let _ = fs::remove_file(self.trip_file());
    }

    /// Must reach the disk before the load, or it could not be relied on.
    pub fn begin(&self, pid: u32) -> Result<(), String> {
        let born = started(pid).ok_or("Windows Explorer could not be looked at.")?;
        let write = || {
            fs::create_dir_all(&self.dir)?;
            let mut f = fs::File::create(self.attempt())?;
            write!(f, "{pid} {born}")?;
            f.sync_all()
        };
        write().map_err(|e| format!("The crash guard's marker could not be written: {e}"))
    }

    pub fn end(&self) {
        let _ = fs::remove_file(self.attempt());
    }

    pub fn attempting(&self) -> bool {
        self.attempt().exists()
    }
}

/// When a running process started. None when it is not running.
fn started(pid: u32) -> Option<u64> {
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
        Some((a.dwHighDateTime as u64) << 32 | a.dwLowDateTime as u64)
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
        g.begin(std::process::id()).unwrap();
        assert_eq!(g.tripped(), None);
        g.end();
        assert!(!g.attempting());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_marker_from_a_gone_process_trips_and_stays() {
        let (g, dir) = fresh("gone");
        fs::write(dir.join("attempt"), format!("{} 12345", std::process::id())).unwrap();
        assert!(g.tripped().is_some(), "same number, another process");
        assert!(g.tripped().is_some() && !g.attempting());
        g.clear_trip();
        assert_eq!(g.tripped(), None);
        fs::write(dir.join("attempt"), "garbage").unwrap();
        assert!(g.tripped().is_some());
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
