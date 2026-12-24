//! Hiding the Windows taskbar fully.
//!
//! Windows' own auto-hide does not work for a taskbar docked at the side on some builds,
//! so this does the job itself: the taskbar window is hidden, its strip of screen is given
//! back to other windows, and it returns while the pointer rests on its screen edge, while
//! Start or another shell flyout is open, and while the tray menu is open.

use std::sync::atomic::{AtomicBool, Ordering};

static HIDE: AtomicBool = AtomicBool::new(false);
static WATCHING: AtomicBool = AtomicBool::new(false);

/// Where a taskbar sits, from its rectangle on a screen of the given size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

/// Rectangles are (left, top, right, bottom).
pub type Rect = (i32, i32, i32, i32);

pub fn edge_of(bar: Rect, screen: Rect) -> Edge {
    let (w, h) = (bar.2 - bar.0, bar.3 - bar.1);
    if w < h {
        if bar.0 <= screen.0 {
            Edge::Left
        } else {
            Edge::Right
        }
    } else if bar.1 <= screen.1 {
        Edge::Top
    } else {
        Edge::Bottom
    }
}

/// The strip along the screen edge that brings a hidden taskbar back.
pub fn trigger(bar: Rect, screen: Rect) -> Rect {
    const DEPTH: i32 = 2;
    match edge_of(bar, screen) {
        Edge::Left => (screen.0, bar.1, screen.0 + DEPTH, bar.3),
        Edge::Right => (screen.2 - DEPTH, bar.1, screen.2, bar.3),
        Edge::Top => (bar.0, screen.1, bar.2, screen.1 + DEPTH),
        Edge::Bottom => (bar.0, screen.3 - DEPTH, bar.2, screen.3),
    }
}

/// The screen with the taskbar's strip taken off: what windows get while it shows.
pub fn work_area(bar: Rect, screen: Rect) -> Rect {
    match edge_of(bar, screen) {
        Edge::Left => (bar.2, screen.1, screen.2, screen.3),
        Edge::Right => (screen.0, screen.1, bar.0, screen.3),
        Edge::Top => (screen.0, bar.3, screen.2, screen.3),
        Edge::Bottom => (screen.0, screen.1, screen.2, bar.1),
    }
}

pub fn inside(p: (i32, i32), r: Rect) -> bool {
    p.0 >= r.0 && p.0 < r.2 && p.1 >= r.1 && p.1 < r.3
}

pub fn hidden() -> bool {
    HIDE.load(Ordering::SeqCst)
}

/// Turns full hiding on or off. `popup_open` tells the watcher whether the tray menu is open.
pub fn set_hidden(on: bool, popup_open: impl Fn() -> bool + Send + 'static) {
    HIDE.store(on, Ordering::SeqCst);
    if on && !WATCHING.swap(true, Ordering::SeqCst) {
        std::thread::spawn(move || {
            os::watch(&popup_open);
            WATCHING.store(false, Ordering::SeqCst);
        });
    }
}

/// Puts the taskbar back. Called when Ace Rig quits, and when it starts in case an earlier
/// run ended without doing so.
pub fn restore() {
    HIDE.store(false, Ordering::SeqCst);
    os::restore();
}

/// Brings back a taskbar that an earlier run left hidden.
pub fn recover() {
    if !os::visible() {
        os::restore();
    }
}

#[cfg(windows)]
mod os {
    use super::{inside, trigger, work_area, Rect, HIDE};
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, GetClassNameW, GetCursorPos, GetForegroundWindow, GetSystemMetrics, GetWindowRect, IsWindowVisible, ShowWindow, SystemParametersInfoW, SM_CXSCREEN, SM_CYSCREEN,
        SPIF_SENDCHANGE, SPI_GETWORKAREA, SPI_SETWORKAREA, SW_HIDE, SW_SHOWNA,
    };

    /// How long the taskbar stays after the pointer leaves it.
    const LINGER: Duration = Duration::from_millis(600);

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn taskbar() -> HWND {
        unsafe { FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null()) }
    }

    fn screen() -> Rect {
        unsafe { (0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
    }

    fn rect_of(w: HWND) -> Option<Rect> {
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        (unsafe { GetWindowRect(w, &mut r) } != 0).then_some((r.left, r.top, r.right, r.bottom))
    }

    /// nnounce tells every window. Explorer answers that by taking the taskbar's strip
    /// back, so the strip is claimed quietly and only handed back with an announcement.
    fn set_work_area(r: Rect, announce: bool) {
        let mut now = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut now as *mut RECT as *mut _, 0) };
        if (now.left, now.top, now.right, now.bottom) == r {
            return;
        }
        let mut want = RECT { left: r.0, top: r.1, right: r.2, bottom: r.3 };
        unsafe { SystemParametersInfoW(SPI_SETWORKAREA, 0, &mut want as *mut RECT as *mut _, if announce { SPIF_SENDCHANGE } else { 0 }) };
    }

    /// Start, search, the notification centre and the tray overflow: the taskbar belongs on
    /// screen while one of them, or the taskbar itself, is the window in use.
    fn shell_in_use() -> bool {
        let w = unsafe { GetForegroundWindow() };
        if w.is_null() {
            return false;
        }
        let mut buf = [0u16; 96];
        let n = unsafe { GetClassNameW(w, buf.as_mut_ptr(), buf.len() as i32) }.max(0) as usize;
        let class = String::from_utf16_lossy(&buf[..n]);
        matches!(class.as_str(), "Shell_TrayWnd" | "TopLevelWindowForOverflowXamlIsland" | "Windows.UI.Core.CoreWindow" | "XamlExplorerHostIslandWindow" | "NotifyIconOverflowWindow")
    }

    pub fn watch(popup_open: &dyn Fn() -> bool) {
        let mut wanted_until = Instant::now();
        while HIDE.load(Ordering::SeqCst) {
            let bar = taskbar();
            if let Some(r) = (!bar.is_null()).then(|| rect_of(bar)).flatten() {
                let shown = unsafe { IsWindowVisible(bar) } != 0;
                let mut p = POINT { x: 0, y: 0 };
                unsafe { GetCursorPos(&mut p) };
                let at = (p.x, p.y);
                if inside(at, trigger(r, screen())) || (shown && inside(at, r)) || shell_in_use() || popup_open() {
                    wanted_until = Instant::now() + LINGER;
                }
                let want = Instant::now() < wanted_until;
                if want && !shown {
                    unsafe { ShowWindow(bar, SW_SHOWNA) };
                } else if !want && shown {
                    unsafe { ShowWindow(bar, SW_HIDE) };
                }
                // Windows keep the whole screen either way, so nothing jumps as it comes and goes.
                set_work_area(screen(), false);
            }
            std::thread::sleep(Duration::from_millis(120));
        }
        restore();
    }

    pub fn visible() -> bool {
        let bar = taskbar();
        bar.is_null() || unsafe { IsWindowVisible(bar) } != 0
    }

    pub fn restore() {
        let bar = taskbar();
        if bar.is_null() {
            return;
        }
        if unsafe { IsWindowVisible(bar) } == 0 {
            unsafe { ShowWindow(bar, SW_SHOWNA) };
        }
        if let Some(r) = rect_of(bar) {
            set_work_area(work_area(r, screen()), true);
        }
    }
}

#[cfg(not(windows))]
mod os {
    pub fn watch(_popup_open: &dyn Fn() -> bool) {}
    pub fn visible() -> bool {
        true
    }
    pub fn restore() {}
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = (0, 0, 2560, 1440);

    #[test]
    fn finds_the_edge() {
        assert_eq!(edge_of((2512, 0, 2560, 1440), SCREEN), Edge::Right);
        assert_eq!(edge_of((0, 0, 48, 1440), SCREEN), Edge::Left);
        assert_eq!(edge_of((0, 1392, 2560, 1440), SCREEN), Edge::Bottom);
        assert_eq!(edge_of((0, 0, 2560, 48), SCREEN), Edge::Top);
    }

    #[test]
    fn trigger_strip_and_work_area() {
        let right = (2512, 0, 2560, 1440);
        assert_eq!(trigger(right, SCREEN), (2558, 0, 2560, 1440));
        assert_eq!(work_area(right, SCREEN), (0, 0, 2512, 1440));
        assert!(inside((2559, 700), trigger(right, SCREEN)) && !inside((2500, 700), trigger(right, SCREEN)));
        let bottom = (0, 1392, 2560, 1440);
        assert_eq!(trigger(bottom, SCREEN), (0, 1438, 2560, 1440));
        assert_eq!(work_area(bottom, SCREEN), (0, 0, 2560, 1392));
    }
}
