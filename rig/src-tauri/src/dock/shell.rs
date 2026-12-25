//! Windows as the dock sees it: which app windows there are, whose they are, their pictures, and
//! doing what the user asked for. Runs on the dock's worker thread, never on the drawing one:
//! some of these questions wait for other programs.

use super::apps::Window;
use super::model::Pin;
use super::pixels::Pixels;
use crate::taskbar::Rect;
use std::collections::HashMap;
use windows::core::{BSTR, HSTRING};
use windows::Win32::Foundation::{HWND as ComWindow, SIZE};
use windows::Win32::Graphics::Gdi::{DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP};
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY};
use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT, SYSTEMTIME};
use windows_sys::Win32::Globalization::{GetDateFormatEx, GetTimeFormatEx, DATE_SHORTDATE, TIME_NOSECONDS};
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows_sys::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO};
use windows_sys::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// The desktop and Explorer's own bars. They are windows, but not of an app.
const SHELL: [&str; 6] = ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd", "XamlExplorerHostIslandWindow", "Windows.UI.Core.CoreWindow"];

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn tuple(r: RECT) -> Rect {
    (r.left, r.top, r.right, r.bottom)
}

/// Every screen: where it is, whether it is the main one, and its scaling.
pub fn screens() -> Vec<(Rect, bool, f32)> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> i32 {
        let mut i: MONITORINFO = std::mem::zeroed();
        i.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        let (mut x, mut y) = (96, 96);
        GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y);
        if GetMonitorInfoW(m, &mut i) != 0 {
            (*(out as *mut Vec<(Rect, bool, f32)>)).push((tuple(i.rcMonitor), i.dwFlags & MONITORINFOF_PRIMARY != 0, x.max(96) as f32 / 96.0));
        }
        1
    }
    let mut all: Vec<(Rect, bool, f32)> = Vec::new();
    unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(each), &mut all as *mut _ as LPARAM) };
    all
}

fn class_of(w: HWND) -> String {
    let mut b = [0u16; 96];
    let n = unsafe { GetClassNameW(w, b.as_mut_ptr(), b.len() as i32) }.max(0) as usize;
    String::from_utf16_lossy(&b[..n])
}

fn title_of(w: HWND) -> String {
    // The text Windows keeps itself. Asking the program (WM_GETTEXT) could wait for ever.
    let mut b = [0u16; 256];
    let n = unsafe { InternalGetWindowText(w, b.as_mut_ptr(), b.len() as i32) }.max(0) as usize;
    String::from_utf16_lossy(&b[..n])
}

/// The window as it is seen, without the invisible edges Windows adds for resizing.
fn frame_of(w: HWND) -> Rect {
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    let seen = unsafe { DwmGetWindowAttribute(w, DWMWA_EXTENDED_FRAME_BOUNDS as u32, (&mut r as *mut RECT).cast(), std::mem::size_of::<RECT>() as u32) } == 0;
    if !seen || r.right <= r.left {
        unsafe { GetWindowRect(w, &mut r) };
    }
    tuple(r)
}

fn program_of(pid: u32) -> (String, Option<String>) {
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if h.is_null() {
        return (String::new(), None);
    }
    let mut b = vec![0u16; 1024];
    let mut n = b.len() as u32;
    let path = if unsafe { QueryFullProcessImageNameW(h, 0, b.as_mut_ptr(), &mut n) } != 0 { String::from_utf16_lossy(&b[..n as usize]) } else { String::new() };
    let mut id = [0u16; 256];
    let mut n = id.len() as u32;
    // Only packaged apps have one here.
    let own = unsafe { GetApplicationUserModelId(h, &mut n, id.as_mut_ptr()) } == 0;
    unsafe { CloseHandle(h) };
    (path, own.then(|| String::from_utf16_lossy(&id[..(n as usize).saturating_sub(1)])))
}

/// The id a window was given by its program. It comes before that of the process: one program can
/// be several apps, as a browser's web apps are.
fn own_id(w: HWND) -> Option<String> {
    let store: IPropertyStore = unsafe { SHGetPropertyStoreForWindow(ComWindow(w)) }.ok()?;
    let value = unsafe { store.GetValue(&PKEY_AppUserModel_ID) }.ok()?;
    let text = BSTR::try_from(&value).ok()?.to_string();
    (!text.is_empty()).then_some(text)
}

#[derive(Default)]
pub struct Shell {
    /// What was found out about a window. Its process is in the key, as window numbers come again.
    known: HashMap<(isize, u32), (String, String)>,
}

/// What a rule needs to know about a window, so the rule can be tested.
#[derive(Clone, Copy)]
struct Traits {
    visible: bool,
    tool: bool,
    app: bool,
    owned: bool,
    /// Never to be activated, as an on-screen keyboard is.
    passive: bool,
}

/// Whether a window gets a button, by the rules Windows gives for its taskbar.
fn has_button(t: Traits) -> bool {
    t.visible && (t.app || (!t.tool && !t.owned && !t.passive))
}

impl Shell {
    /// The app windows, from the top down.
    pub fn windows(&mut self) -> Vec<Window> {
        unsafe extern "system" fn each(w: HWND, out: LPARAM) -> i32 {
            (*(out as *mut Vec<HWND>)).push(w);
            1
        }
        let mut all: Vec<HWND> = Vec::new();
        unsafe { EnumWindows(Some(each), &mut all as *mut _ as LPARAM) };
        let own = std::process::id();
        let mut found = Vec::new();
        let mut keys = Vec::new();
        for w in all {
            let (style, ex) = unsafe { (GetWindowLongPtrW(w, GWL_STYLE) as u32, GetWindowLongPtrW(w, GWL_EXSTYLE) as u32) };
            let t = Traits {
                visible: style & WS_VISIBLE != 0,
                tool: ex & WS_EX_TOOLWINDOW != 0,
                app: ex & WS_EX_APPWINDOW != 0,
                owned: !unsafe { GetWindow(w, GW_OWNER) }.is_null(),
                passive: ex & WS_EX_NOACTIVATE != 0,
            };
            if !has_button(t) {
                continue;
            }
            let mut cloaked = 0u32;
            unsafe { DwmGetWindowAttribute(w, DWMWA_CLOAKED as u32, (&mut cloaked as *mut u32).cast(), 4) };
            // 2 is the shell's: another virtual desktop. A suspended store app has that too, but
            // it also keeps an empty place.
            const BY_SHELL: u32 = 2;
            if cloaked & !BY_SHELL != 0 {
                continue;
            }
            let title = title_of(w);
            let class = class_of(w);
            if title.is_empty() || SHELL.contains(&class.as_str()) || (cloaked != 0 && class == "ApplicationFrameWindow" && title_only(w)) {
                continue;
            }
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(w, &mut pid) };
            let key = (w as isize, pid);
            let (app, path) = self
                .known
                .entry(key)
                .or_insert_with(|| {
                    let (path, packaged) = program_of(pid);
                    (own_id(w).or(packaged).unwrap_or_else(|| path.to_lowercase()), path)
                })
                .clone();
            keys.push(key);
            if app.is_empty() || (pid == own && class.starts_with("AceRig") && !class.starts_with("AceRigStandIn")) {
                continue;
            }
            let rect = frame_of(w);
            let framed = style & WS_CAPTION == WS_CAPTION || style & WS_THICKFRAME != 0;
            found.push(Window {
                id: w as isize,
                app,
                path,
                title,
                rect,
                minimised: style & WS_MINIMIZE != 0,
                // With the taskbar away a maximised window covers the screen as well.
                full: !(framed && style & WS_MAXIMIZE != 0) && style & WS_MINIMIZE == 0,
                elsewhere: cloaked != 0,
            });
        }
        self.known.retain(|k, _| keys.contains(k));
        found
    }
}

/// A frame Windows keeps for a store app that is not running: it has no app window inside.
fn title_only(w: HWND) -> bool {
    unsafe { FindWindowExW(w, std::ptr::null_mut(), wide("Windows.UI.Core.CoreWindow").as_ptr(), std::ptr::null()) }.is_null()
}

pub fn front() -> isize {
    unsafe { GetForegroundWindow() as isize }
}

pub fn minimised(w: isize) -> bool {
    unsafe { IsIconic(w as HWND) != 0 }
}

/// Whether an id is an AppUserModelID and not a program's path.
fn is_app_id(id: &str) -> bool {
    !id.is_empty() && !id.contains('\\') && !id.contains(':')
}

fn picture_of(name: &str, side: u32) -> Option<Pixels> {
    unsafe {
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(name), None).ok()?;
        let bitmap = item.GetImage(SIZE { cx: side as i32, cy: side as i32 }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK).ok()?;
        let pixels = read_bitmap(bitmap);
        let _ = DeleteObject(bitmap.into());
        pixels
    }
}

unsafe fn read_bitmap(bitmap: HBITMAP) -> Option<Pixels> {
    let mut about = BITMAP::default();
    if GetObjectW(bitmap.into(), std::mem::size_of::<BITMAP>() as i32, Some((&mut about as *mut BITMAP).cast())) == 0 {
        return None;
    }
    let (w, h) = (about.bmWidth, about.bmHeight.abs());
    if !(1..=1024).contains(&w) || !(1..=1024).contains(&h) {
        return None;
    }
    let mut info = BITMAPINFO {
        // A height below zero: the first line is the top one.
        bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
        ..Default::default()
    };
    let mut data = vec![0u8; (w * h * 4) as usize];
    let dc = GetDC(None);
    let lines = GetDIBits(dc, bitmap, 0, h as u32, Some(data.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
    ReleaseDC(None, dc);
    (lines == h).then(|| Pixels::from_windows(w as u32, h as u32, data)).flatten()
}

/// An app's picture: the user's own, then what Windows shows for the app, then its program's.
pub fn picture(id: &str, path: &str, own: &str, side: u32) -> Option<Pixels> {
    let from_file = || {
        const LARGEST: u64 = 8 * 1024 * 1024;
        std::fs::metadata(own).ok().filter(|m| m.is_file() && m.len() <= LARGEST)?;
        Pixels::from_png(&std::fs::read(own).ok()?)
    };
    (!own.is_empty())
        .then(from_file)
        .flatten()
        .or_else(|| is_app_id(id).then(|| picture_of(&format!(r"shell:AppsFolder\{id}"), side)).flatten())
        .or_else(|| (!path.is_empty()).then(|| picture_of(path, side)).flatten())
}

/// The name Windows shows for an app, such as "Calculator".
pub fn name(id: &str) -> Option<String> {
    use windows::Win32::UI::Shell::{IShellItem, SIGDN_NORMALDISPLAY};
    if !is_app_id(id) {
        return None;
    }
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(format!(r"shell:AppsFolder\{id}")), None).ok()?;
        let text = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let name = text.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(text.0 as *const _));
        name.filter(|n| !n.is_empty())
    }
}

/// Starts an app, or another window of it.
pub fn start(pin: &Pin) -> Result<(), String> {
    let (file, args) = if is_app_id(&pin.id) { (format!(r"shell:AppsFolder\{}", pin.id), "") } else { (pin.path.clone(), pin.args.as_str()) };
    if file.is_empty() {
        return Err("Ace Rig does not know how to start this app.".into());
    }
    if open(&file, args) {
        return Ok(());
    }
    // An id a program made up for its windows is not in Windows' list of apps.
    if is_app_id(&pin.id) && !pin.path.is_empty() && open(&pin.path, &pin.args) {
        return Ok(());
    }
    Err(format!("{} did not start.", if pin.name.is_empty() { "The app" } else { &pin.name }))
}

fn open(file: &str, args: &str) -> bool {
    let args = wide(args);
    let none = std::ptr::null();
    let given = if args.len() > 1 { args.as_ptr() } else { none };
    // Anything over 32 means it worked.
    (unsafe { ShellExecuteW(std::ptr::null_mut(), wide("open").as_ptr(), wide(file).as_ptr(), given, none, SW_SHOWNORMAL) }) as isize > 32
}

/// Brings a window to the front. Allowed because the user has just clicked on a window of ours.
pub fn switch(w: isize) {
    let w = w as HWND;
    unsafe {
        if IsIconic(w) != 0 {
            // Posted, so a stuck program does not hold the dock up.
            ShowWindowAsync(w, SW_RESTORE);
        }
        if SetForegroundWindow(w) == 0 {
            // Works for programs run as administrator too, which refuse the first way.
            SwitchToThisWindow(w, 1);
        }
    }
}

pub fn minimise(w: isize) {
    unsafe { ShowWindowAsync(w as HWND, SW_MINIMIZE) };
}

/// Asks windows to close, as their own X does. They may ask about unsaved work.
pub fn close(all: &[isize]) {
    for w in all {
        unsafe { PostMessageW(*w as HWND, WM_SYSCOMMAND, SC_CLOSE as usize, 0) };
    }
}

/// Opens Start with the key that is there for it. It works with the taskbar tucked away, and
/// needs no look inside Explorer.
pub fn open_start() -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, VK_LWIN};
    let key = |flags: u32| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_LWIN, wScan: 0, dwFlags: KEYEVENTF_EXTENDEDKEY | flags, time: 0, dwExtraInfo: 0 } } };
    let keys = [key(0), key(KEYEVENTF_KEYUP)];
    let sent = unsafe { SendInput(keys.len() as u32, keys.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
    if sent == keys.len() as u32 {
        Ok(())
    } else {
        Err("Windows did not let Ace Rig open Start.".into())
    }
}

/// Frames a second of the fastest screen.
pub fn refresh_rate() -> u32 {
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplaySettingsW, DEVMODEW, ENUM_CURRENT_SETTINGS, MONITORINFOEXW};
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> i32 {
        let mut i: MONITORINFOEXW = std::mem::zeroed();
        i.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        let mut mode: DEVMODEW = std::mem::zeroed();
        mode.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
        if GetMonitorInfoW(m, (&mut i as *mut MONITORINFOEXW).cast()) != 0 && EnumDisplaySettingsW(i.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) != 0 {
            let best = &mut *(out as *mut u32);
            *best = (*best).max(mode.dmDisplayFrequency);
        }
        1
    }
    let mut best = 0u32;
    unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(each), &mut best as *mut _ as LPARAM) };
    // 0 and 1 stand for "whatever the screen does".
    if best < 24 { 60 } else { best.min(500) }
}

/// Whether the user wants things to move ("Animation effects" in Windows).
pub fn animations() -> bool {
    let mut on = 1i32;
    unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&mut on as *mut i32).cast(), 0) };
    on != 0
}

/// Whether Windows' language is read from right to left.
pub fn right_to_left() -> bool {
    use windows_sys::Win32::Globalization::{GetLocaleInfoEx, LOCALE_IREADINGLAYOUT};
    let mut b = [0u16; 4];
    let n = unsafe { GetLocaleInfoEx(std::ptr::null(), LOCALE_IREADINGLAYOUT, b.as_mut_ptr(), b.len() as i32) };
    n > 0 && b[0] == b'1' as u16
}

/// The time, and the date below it, as the user's region writes them.
pub fn clock(date: bool) -> Vec<String> {
    let now: SYSTEMTIME = unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    let mut b = [0u16; 80];
    let none = std::ptr::null();
    let text = |b: &[u16; 80], n: i32| String::from_utf16_lossy(&b[..(n.max(1) - 1) as usize]);
    let n = unsafe { GetTimeFormatEx(none, TIME_NOSECONDS, &now, none, b.as_mut_ptr(), b.len() as i32) };
    let mut lines = vec![text(&b, n)];
    if date {
        let n = unsafe { GetDateFormatEx(none, DATE_SHORTDATE, &now, none, b.as_mut_ptr(), b.len() as i32, none) };
        lines.push(text(&b, n));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_windows_get_a_button_as_on_the_taskbar() {
        let plain = Traits { visible: true, tool: false, app: false, owned: false, passive: false };
        assert!(has_button(plain));
        assert!(!has_button(Traits { visible: false, ..plain }) && !has_button(Traits { tool: true, ..plain }) && !has_button(Traits { owned: true, ..plain }) && !has_button(Traits { passive: true, ..plain }));
        // A dialog that asks for one gets one.
        assert!(has_button(Traits { owned: true, app: true, ..plain }));
    }

    #[test]
    fn tells_app_ids_from_paths() {
        assert!(is_app_id("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App") && is_app_id("Chrome"));
        assert!(!is_app_id(r"c:\tools\a.exe") && !is_app_id("") && !is_app_id("http://x"));
    }

    #[test]
    fn the_clock_has_a_time_and_a_date() {
        let c = clock(true);
        assert_eq!(c.len(), 2);
        assert!(c.iter().all(|l| l.chars().any(char::is_numeric)), "{c:?}");
        assert_eq!(clock(false).len(), 1);
    }
}
