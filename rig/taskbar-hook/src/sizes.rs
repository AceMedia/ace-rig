//! Windows' own thickness of the taskbar and the last one of ours, for after the library has
//! left: Explorer may use ours again. Real pixels, so they hold only for one scaling, and only
//! for the window they were measured on. Kept in a file as well, for the guard process and the
//! next Ace Rig when this one is killed.

use crate::geom::{rescale, scale, MAX_THICKNESS};
use crate::guard::started;
use crate::proto::{wide, LIVE_CLASS};
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// A property of a stand-in's window: the scaling it pretends to have.
pub const STAND_IN_DPI: &str = "AceRigTest.Dpi";

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sizes {
    pub own: i32,
    pub ours: i32,
    pub dpi: u32,
    pub window: u32,
    pub pid: u32,
    /// When that process started: numbers of processes and windows are used again.
    pub started: u64,
}

pub fn stand_in_dpi(window: usize) -> u32 {
    (unsafe { GetPropW(window as HWND, wide(STAND_IN_DPI).as_ptr()) } as usize as u32).max(96)
}

fn dpi_of(w: HWND) -> u32 {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(w, buf.as_mut_ptr(), 64) }.max(0) as usize;
    if String::from_utf16_lossy(&buf[..n]) == LIVE_CLASS {
        unsafe { GetDpiForWindow(w) }.max(96)
    } else {
        stand_in_dpi(w as usize)
    }
}

fn file(dir: &Path) -> PathBuf {
    dir.join("sizes")
}

impl Sizes {
    /// The same at the scaling the taskbar has now. None when that window is gone.
    pub fn now(self) -> Option<Sizes> {
        let (w, mut pid) = (self.window as usize as HWND, 0);
        unsafe { GetWindowThreadProcessId(w, &mut pid) };
        (pid != 0 && pid == self.pid).then(|| {
            let dpi = dpi_of(w);
            Sizes { own: rescale(self.own, self.dpi, dpi), ours: rescale(self.ours, self.dpi, dpi), dpi, ..self }
        })
    }

    pub fn write(&self, dir: &Path) -> std::io::Result<()> {
        // Replaced in one step: Ace Rig may be killed at any time.
        let new = dir.join("sizes.new");
        std::fs::write(&new, format!("{} {} {} {} {} {}", self.own, self.ours, self.dpi, self.window, self.pid, self.started))?;
        std::fs::rename(new, file(dir))
    }

    /// What was written last, if it still holds. If not, it is removed.
    pub fn read(dir: &Path) -> Option<Sizes> {
        let text = std::fs::read_to_string(file(dir)).ok()?;
        let sizes = Self::parse(&text).filter(|s| started(s.pid) == Some(s.started)).and_then(Sizes::now);
        if sizes.is_none() {
            Self::forget(dir);
        }
        sizes
    }

    pub fn forget(dir: &Path) {
        let _ = std::fs::remove_file(file(dir));
    }

    fn parse(text: &str) -> Option<Sizes> {
        let n: Vec<u64> = text.split(' ').map(|w| w.parse().ok()).collect::<Option<_>>()?;
        let [own, ours, dpi, window, pid, started] = n[..] else { return None };
        let id = |v: u64| u32::try_from(v).ok();
        let dpi = id(dpi).filter(|d| (96..=960).contains(d))?;
        // A dock has a gap as well.
        let px = |v: u64| i32::try_from(v).ok().filter(|v| (scale(20, dpi)..=scale(MAX_THICKNESS + 40, dpi)).contains(v));
        let (own, ours) = (px(own)?, px(ours)?);
        (own != ours).then_some(Sizes { own, ours, dpi, window: id(window)?, pid: id(pid)?, started })
    }
}