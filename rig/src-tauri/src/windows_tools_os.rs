//! The Windows half of the window tools: one thread that owns the shortcuts, the overlay
//! windows and the list of what was changed.
//!
//! A program that has stopped responding must not stop Ace Rig. So every window is asked for a
//! sign of life first, and calls that could wait on it are made on a thread of their own that
//! is given up on after a moment.

use super::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, SetLastError, ERROR_ACCESS_DENIED, ERROR_HOTKEY_ALREADY_REGISTERED, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, EnumDisplayMonitors, GetMonitorInfoW, GetStockObject, MonitorFromRect, MonitorFromWindow, RedrawWindow, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER,
    BLACK_BRUSH, BLENDFUNCTION, DIB_RGB_COLORS, HDC, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST, RDW_ALLCHILDREN, RDW_ERASE, RDW_FRAME, RDW_INVALIDATE,
};
use windows_sys::Win32::Security::{GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TokenIntegrityLevel, TOKEN_MANDATORY_LABEL, TOKEN_QUERY};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId, OpenProcess, OpenProcessToken, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetCapture, RegisterHotKey, ReleaseCapture, SetCapture, TrackMouseEvent, UnregisterHotKey, MOD_NOREPEAT, TME_LEAVE, TRACKMOUSEEVENT};
use windows_sys::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// A window handle as a number, which may cross threads.
type Win = isize;
const CLASS: &str = "AceRigOverlay";
/// How the names of the dock's windows start.
const DOCK: &str = "AceRigDock";
const TOPMOST: Win = -1;
const NOTOPMOST: Win = -2;
/// Work is waiting in the channel.
const WM_WORK: u32 = WM_APP + 1;
/// The thread behind the window buttons found something out.
const WM_BUTTONS: u32 = WM_APP + 3;
/// A window we follow moved, or another came to the front.
const WM_SYNC: u32 = WM_APP + 2;
/// The voice typing button was pressed (1), let go of on it (2) or let go of elsewhere (0), or
/// the pointer came over it (3) or left it (4).
const WM_PRESSED: u32 = WM_APP + 4;
const STUCK: &str = "That program is not responding, so its window was left alone.";
const ADMIN: &str = "That window runs as administrator or is protected by Windows, so Ace Rig cannot change it.";
const SHELL: [&str; 11] = ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd", "XamlExplorerHostIslandWindow", "Windows.UI.Core.CoreWindow", "ForegroundStaging", "MultitaskingViewFrame", "TopLevelWindowForOverflowXamlIsland", "NotifyIconOverflowWindow", CLASS];

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn rect(r: RECT) -> Rect {
    (r.left, r.top, r.right, r.bottom)
}

// ---------- reading windows ----------

fn alive(w: Win) -> bool {
    unsafe { IsWindow(w as HWND) != 0 }
}

/// (process, thread) that own a window.
fn owner(w: Win) -> (u32, u32) {
    let mut pid = 0;
    let tid = unsafe { GetWindowThreadProcessId(w as HWND, &mut pid) };
    (pid, tid)
}

fn class(w: Win) -> String {
    let mut b = [0u16; 128];
    let n = unsafe { GetClassNameW(w as HWND, b.as_mut_ptr(), b.len() as i32) }.max(0) as usize;
    String::from_utf16_lossy(&b[..n])
}

fn bounds(w: Win) -> Option<Rect> {
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    (unsafe { GetWindowRect(w as HWND, &mut r) } != 0).then(|| rect(r))
}

/// The window as it is seen, without the invisible edges Windows adds for resizing.
fn frame(w: Win) -> Option<Rect> {
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    let ok = unsafe { DwmGetWindowAttribute(w as HWND, DWMWA_EXTENDED_FRAME_BOUNDS as u32, (&mut r as *mut RECT).cast(), std::mem::size_of::<RECT>() as u32) } == 0;
    if ok && r.right > r.left {
        Some(rect(r))
    } else {
        bounds(w)
    }
}

fn style(w: Win) -> (u32, u32) {
    unsafe { (GetWindowLongPtrW(w as HWND, GWL_STYLE) as u32, GetWindowLongPtrW(w as HWND, GWL_EXSTYLE) as u32) }
}

fn on_top(w: Win) -> bool {
    style(w).1 & WS_EX_TOPMOST != 0
}

fn maximised(w: Win) -> bool {
    unsafe { IsZoomed(w as HWND) != 0 }
}

fn minimised(w: Win) -> bool {
    unsafe { IsIconic(w as HWND) != 0 }
}

/// On screen, not minimised and not hidden by Windows (as on another desktop).
fn shown(w: Win) -> bool {
    let mut cloaked = 0u32;
    unsafe {
        DwmGetWindowAttribute(w as HWND, DWMWA_CLOAKED as u32, (&mut cloaked as *mut u32).cast(), 4);
        IsWindowVisible(w as HWND) != 0 && !minimised(w) && cloaked == 0
    }
}

/// An app's own window, not the desktop, the taskbar, a menu or one of our overlays.
fn is_app(w: Win) -> bool {
    let ours = |c: &str| SHELL.contains(&c) || c.starts_with(DOCK);
    w != 0 && alive(w) && style(w).0 & WS_CHILD == 0 && !ours(&class(w))
}

fn monitor(m: HMONITOR) -> Option<(Rect, Rect)> {
    let mut i: MONITORINFO = unsafe { std::mem::zeroed() };
    i.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    (unsafe { GetMonitorInfoW(m, &mut i) } != 0).then(|| (rect(i.rcMonitor), rect(i.rcWork)))
}

/// Every screen, as (handle, whole, free of the taskbar), left to right then top to bottom.
fn monitors() -> Vec<(isize, Rect, Rect)> {
    unsafe extern "system" fn add(m: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> i32 {
        (*(out as *mut Vec<isize>)).push(m as isize);
        1
    }
    let mut found: Vec<isize> = Vec::new();
    unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(add), &mut found as *mut _ as LPARAM) };
    let mut all: Vec<_> = found.into_iter().filter_map(|m| monitor(m as HMONITOR).map(|(a, b)| (m, a, b))).collect();
    all.sort_by_key(|m| (m.1 .0, m.1 .1));
    all
}

fn monitor_of(w: Win) -> isize {
    unsafe { MonitorFromWindow(w as HWND, MONITOR_DEFAULTTONEAREST) as isize }
}

fn is_game(w: Win) -> bool {
    let (Some(r), Some((screen, _))) = (bounds(w), monitor(monitor_of(w) as HMONITOR)) else { return false };
    is_app(w) && shown(w) && fills_screen(r, screen, maximised(w) && style(w).0 & WS_CAPTION == WS_CAPTION)
}

/// Windows itself says a game or a presentation has the whole screen.
fn screen_taken() -> bool {
    let mut s = 0;
    unsafe { SHQueryUserNotificationState(&mut s) == 0 && (s == QUNS_RUNNING_D3D_FULL_SCREEN || s == QUNS_PRESENTATION_MODE) }
}

fn scale(w: Win) -> f32 {
    match unsafe { GetDpiForWindow(w as HWND) } {
        0 => 1.0,
        d => d as f32 / 96.0,
    }
}

pub fn accent() -> [u8; 3] {
    let v = crate::reg::Reg::num(&crate::reg::Windows, crate::reg::Root::User, r"Software\Microsoft\Windows\DWM", "AccentColor").unwrap_or(0xffd4_7800);
    [v as u8, (v >> 8) as u8, (v >> 16) as u8]
}

// ---------- touching windows without waiting on them ----------

/// Runs each job on a thread of its own and waits for them all together, so one that is stuck
/// costs the others nothing. Answers, in order, with whether each was done in time.
fn together(wait: u64, jobs: Vec<Box<dyn FnOnce() -> Result<(), String> + Send>>) -> Vec<bool> {
    let until = Instant::now() + Duration::from_millis(wait);
    let answers: Vec<_> = jobs
        .into_iter()
        .map(|job| {
            let (done, answer) = channel();
            std::thread::spawn(move || {
                #[cfg(test)]
                live::join_desktop();
                unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
                let _ = done.send(job().is_ok());
            });
            answer
        })
        .collect();
    answers.into_iter().map(|a| a.recv_timeout(until.saturating_duration_since(Instant::now())).unwrap_or(false)).collect()
}

/// Runs something that may never return, and gives up on it after a moment.
fn limited<T: Send + 'static>(wait: u64, f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    let (done, answer) = channel();
    std::thread::spawn(move || {
        #[cfg(test)]
        live::join_desktop();
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let _ = done.send(f());
    });
    match answer.recv_timeout(Duration::from_millis(wait)) {
        Ok(r) => r,
        Err(RecvTimeoutError::Timeout) => Err(STUCK.into()),
        Err(RecvTimeoutError::Disconnected) => Err("Something went wrong while changing that window.".into()),
    }
}

/// How much a process may touch. None when Windows will not say, as for a higher one.
fn integrity(pid: Option<u32>) -> Option<u32> {
    unsafe {
        let process = match pid {
            None => GetCurrentProcess(),
            Some(p) => OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, p),
        };
        if process.is_null() {
            return None;
        }
        let mut token = std::ptr::null_mut();
        let opened = OpenProcessToken(process, TOKEN_QUERY, &mut token) != 0;
        if pid.is_some() {
            CloseHandle(process);
        }
        if !opened {
            return None;
        }
        // Aligned for the structure Windows writes at the start.
        let mut buf = [0u64; 32];
        let mut used = 0;
        let ok = GetTokenInformation(token, TokenIntegrityLevel, buf.as_mut_ptr().cast(), std::mem::size_of_val(&buf) as u32, &mut used) != 0;
        CloseHandle(token);
        if !ok {
            return None;
        }
        let sid = (*(buf.as_ptr() as *const TOKEN_MANDATORY_LABEL)).Label.Sid;
        let parts = *GetSidSubAuthorityCount(sid);
        (parts > 0).then(|| *GetSidSubAuthority(sid, parts as u32 - 1))
    }
}

/// Whether a window can be changed, answered within a fifth of a second.
fn ready(w: Win) -> Result<(), String> {
    if !alive(w) {
        return Err("That window has closed.".into());
    }
    let (pid, _) = owner(w);
    if pid != unsafe { GetCurrentProcessId() } && integrity(Some(pid)).is_none_or(|theirs| integrity(None).is_some_and(|ours| theirs > ours)) {
        return Err(ADMIN.into());
    }
    let mut reply = 0;
    unsafe {
        if IsHungAppWindow(w as HWND) != 0 || SendMessageTimeoutW(w as HWND, WM_NULL, 0, 0, SMTO_ABORTIFHUNG | SMTO_BLOCK, 200, &mut reply) == 0 {
            return Err(STUCK.into());
        }
    }
    Ok(())
}

fn refused() -> String {
    match unsafe { GetLastError() } {
        ERROR_ACCESS_DENIED => ADMIN.into(),
        e => format!("Windows did not change that window: {}", std::io::Error::from_raw_os_error(e as i32)),
    }
}

/// Every move is left for the window's own thread to do, so this never waits.
fn place(w: Win, after: Option<Win>, r: Option<Rect>) -> Result<(), String> {
    let r_ = r.unwrap_or_default();
    let flags = SWP_ASYNCWINDOWPOS | SWP_NOACTIVATE | SWP_NOOWNERZORDER | if r.is_none() { SWP_NOMOVE | SWP_NOSIZE } else { 0 } | if after.is_none() { SWP_NOZORDER } else { 0 };
    if unsafe { SetWindowPos(w as HWND, after.unwrap_or(0) as HWND, r_.0, r_.1, r_.2 - r_.0, r_.3 - r_.1, flags) } == 0 {
        return Err(refused());
    }
    Ok(())
}

/// Waits a moment for `f` to come true.
fn soon(f: impl Fn() -> bool) -> bool {
    let until = Instant::now() + Duration::from_millis(400);
    loop {
        if f() {
            return true;
        }
        if Instant::now() > until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn pin(w: Win, on: bool) -> Result<(), String> {
    place(w, Some(if on { TOPMOST } else { NOTOPMOST }), None)?;
    if soon(|| on_top(w) == on) {
        Ok(())
    } else {
        Err("Windows did not change that window.".into())
    }
}

/// How see-through a window was before: not at all, or its own setting (colour key, alpha, flags).
type Before = Option<(u32, u8, u32)>;

fn fade_now(w: Win) -> Result<Before, String> {
    if style(w).1 & WS_EX_LAYERED == 0 {
        return Ok(None);
    }
    let (mut key, mut alpha, mut flags) = (0, 0, 0);
    if unsafe { GetLayeredWindowAttributes(w as HWND, &mut key, &mut alpha, &mut flags) } == 0 {
        return Err("That window draws its own see-through parts, so it cannot be faded.".into());
    }
    Ok(Some((key, if flags & LWA_ALPHA != 0 { alpha } else { 255 }, flags)))
}

fn set_ex(w: Win, ex: u32) -> Result<(), String> {
    unsafe {
        SetLastError(0);
        if SetWindowLongPtrW(w as HWND, GWL_EXSTYLE, ex as isize) == 0 && GetLastError() != 0 {
            return Err(refused());
        }
    }
    Ok(())
}

fn fade(w: Win, percent: u32, before: Before) -> Result<(), String> {
    let ex = style(w).1;
    if ex & WS_EX_LAYERED == 0 {
        set_ex(w, ex | WS_EX_LAYERED)?;
    }
    let (key, _, flags) = before.unwrap_or_default();
    if unsafe { SetLayeredWindowAttributes(w as HWND, key, (percent * 255 / 100) as u8, flags | LWA_ALPHA) } == 0 {
        return Err(refused());
    }
    Ok(())
}

fn unfade(w: Win, before: Before) -> Result<(), String> {
    match before {
        Some((key, alpha, flags)) => {
            if unsafe { SetLayeredWindowAttributes(w as HWND, key, alpha, flags) } == 0 {
                return Err(refused());
            }
        }
        None => {
            // Solid first, so the window is right even if the next step is refused.
            unsafe { SetLayeredWindowAttributes(w as HWND, 0, 255, LWA_ALPHA) };
            set_ex(w, style(w).1 & !WS_EX_LAYERED)?;
            unsafe { RedrawWindow(w as HWND, std::ptr::null(), std::ptr::null_mut(), RDW_ERASE | RDW_INVALIDATE | RDW_FRAME | RDW_ALLCHILDREN) };
        }
    }
    Ok(())
}

/// Where a window was before it was arranged, and where it was put.
#[derive(Clone, Copy)]
struct Snap {
    before: Rect,
    placement: WINDOWPLACEMENT,
    placed: Rect,
}

fn placement(w: Win) -> Option<WINDOWPLACEMENT> {
    let mut p: WINDOWPLACEMENT = unsafe { std::mem::zeroed() };
    p.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
    (unsafe { GetWindowPlacement(w as HWND, &mut p) } != 0).then_some(p)
}

/// Puts the part of a window that is seen at `to`. Answers with where it ended up.
fn arrange(w: Win, to: Rect) -> Result<Rect, String> {
    if maximised(w) || minimised(w) {
        // Unlike SW_RESTORE this does not bring the window to the front.
        unsafe { ShowWindowAsync(w as HWND, SW_SHOWNOACTIVATE) };
        if !soon(|| !maximised(w) && !minimised(w)) {
            return Err("That window would not leave full size.".into());
        }
    }
    let aim = || -> Option<Rect> {
        let (b, f) = (bounds(w)?, frame(w)?);
        let to = if style(w).0 & WS_THICKFRAME == 0 { middle_of((f.2 - f.0, f.3 - f.1), to) } else { to };
        Some((to.0 + b.0 - f.0, to.1 + b.1 - f.1, to.2 + b.2 - f.2, to.3 + b.3 - f.3))
    };
    // Twice: on a screen with another scaling a window changes its size and edges once it
    // gets there, and only then can they be allowed for.
    for _ in 0..2 {
        let goal = aim().ok_or("That window has closed.")?;
        if bounds(w) == Some(goal) {
            break;
        }
        place(w, None, Some(goal))?;
        soon(|| bounds(w) == Some(goal));
    }
    bounds(w).ok_or("That window has closed.".into())
}

fn put_back(w: Win, s: Snap) -> Result<(), String> {
    if s.placement.showCmd == SW_SHOWMAXIMIZED as u32 {
        let mut p = s.placement;
        p.flags |= WPF_ASYNCWINDOWPLACEMENT;
        if unsafe { SetWindowPlacement(w as HWND, &p) } == 0 {
            return Err(refused());
        }
        return Ok(());
    }
    if maximised(w) || minimised(w) {
        unsafe { ShowWindowAsync(w as HWND, SW_SHOWNOACTIVATE) };
        soon(|| !maximised(w) && !minimised(w));
    }
    place(w, None, Some(s.before))?;
    if !soon(|| bounds(w) == Some(s.before)) {
        // As above, a change of scaling may have altered the size on the way.
        place(w, None, Some(s.before))?;
    }
    Ok(())
}

// ---------- sound ----------

mod sound {
    use super::*;
    use windows::core::Interface;
    use windows::Win32::Media::Audio::{eRender, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator, DEVICE_STATE_ACTIVE};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED};

    pub fn exe(pid: u32) -> Option<String> {
        unsafe {
            let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if p.is_null() {
                return None;
            }
            let (mut buf, mut len) = ([0u16; 1024], 1024u32);
            let ok = QueryFullProcessImageNameW(p, 0, buf.as_mut_ptr(), &mut len) != 0;
            CloseHandle(p);
            ok.then(|| String::from_utf16_lossy(&buf[..len as usize]).to_lowercase())
        }
    }

    /// The program behind a window. Store apps sit inside a window that belongs to Windows.
    pub fn app(w: Win) -> Option<String> {
        let (pid, _) = owner(w);
        if class(w) != "ApplicationFrameWindow" {
            return exe(pid);
        }
        unsafe extern "system" fn look(child: HWND, found: LPARAM) -> i32 {
            let found = &mut *(found as *mut (u32, u32));
            let (pid, _) = owner(child as Win);
            if pid != found.0 {
                found.1 = pid;
            }
            (pid == found.0) as i32
        }
        let mut found = (pid, 0u32);
        unsafe { EnumChildWindows(w as HWND, Some(look), &mut found as *mut _ as LPARAM) };
        exe(if found.1 != 0 { found.1 } else { pid })
    }

    /// Runs `f` on each of a program's sound streams, on every device. A browser plays from a
    /// process other than its window's, so streams are matched by program, not by process.
    fn each(exe: &str, mut f: impl FnMut(String, &ISimpleAudioVolume) -> windows::core::Result<()>) -> windows::core::Result<usize> {
        unsafe {
            let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let devices = all.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            let mut count = 0;
            for d in 0..devices.GetCount()? {
                let Ok(manager) = devices.Item(d)?.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { continue };
                let sessions = manager.GetSessionEnumerator()?;
                for s in 0..sessions.GetCount()? {
                    let Ok(control) = sessions.GetSession(s).and_then(|c| c.cast::<IAudioSessionControl2>()) else { continue };
                    if control.GetProcessId().ok().and_then(super::sound::exe).as_deref() != Some(exe) {
                        continue;
                    }
                    // The name Windows remembers the mute under, the same the next time the
                    // program runs.
                    let id = control.GetSessionIdentifier()?;
                    let name = id.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(id.0 as *const _));
                    f(name, &control.cast()?)?;
                    count += 1;
                }
            }
            Ok(count)
        }
    }

    fn with_com<T>(f: impl FnOnce() -> windows::core::Result<T>) -> Result<T, String> {
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        let r = f().map_err(|e| format!("Windows did not change the sound: {}", e.message()));
        if com {
            unsafe { CoUninitialize() };
        }
        r
    }

    /// What the shortcut did: muted these streams, or made the program heard again.
    pub enum Flipped {
        Muted(Vec<String>),
        Heard,
    }

    /// Mutes a program if any of it can be heard. If all of it is muted, whoever did that,
    /// makes it heard: the streams in `ours` if there are any, otherwise all.
    pub fn flip(exe: &str, ours: &[String]) -> Result<Flipped, String> {
        with_com(|| unsafe {
            let (mut heard, mut mine) = (false, false);
            let n = each(exe, |id, v| {
                heard |= !v.GetMute()?.as_bool();
                mine |= ours.contains(&id);
                Ok(())
            })?;
            if n == 0 {
                return Ok(None);
            }
            if !heard {
                each(exe, |id, v| if mine && !ours.contains(&id) { Ok(()) } else { v.SetMute(false, std::ptr::null()) })?;
                return Ok(Some(Flipped::Heard));
            }
            let mut done = Vec::new();
            each(exe, |id, v| {
                if !v.GetMute()?.as_bool() {
                    v.SetMute(true, std::ptr::null())?;
                    done.push(id);
                }
                Ok(())
            })?;
            Ok(Some(Flipped::Muted(done)))
        })?
        .ok_or("That app has no sound to mute right now.".into())
    }

    /// Unmutes the streams we muted. Answers with the ones that are not there now, and
    /// whether their program has any stream at all.
    pub fn unmute(all: Muted) -> Result<Vec<(String, Vec<String>, bool)>, String> {
        with_com(|| {
            let mut left = Vec::new();
            for (exe, mut ids) in all {
                let mut found = Vec::new();
                let n = each(&exe, |id, v| {
                    if ids.contains(&id) {
                        unsafe { v.SetMute(false, std::ptr::null()) }?;
                        found.push(id);
                    }
                    Ok(())
                })?;
                ids.retain(|i| !found.contains(i));
                left.push((exe, ids, n > 0));
            }
            Ok(left)
        })
    }

    #[cfg(test)]
    pub fn states(exe: &str) -> Vec<bool> {
        let mut out = Vec::new();
        let _ = with_com(|| each(exe, |_, v| unsafe { v.GetMute() }.map(|m| out.push(m.as_bool()))));
        out
    }
}

// ---------- overlays ----------

/// One of Ace Rig's own see-through windows. Clicks go to whatever is under it, unless it was
/// made to be pressed. Neither kind ever takes the keyboard from the window in front.
struct Overlay(Win);

impl Overlay {
    fn new() -> Result<Overlay, String> {
        Self::make(false)
    }

    /// One that takes clicks, and tells its own thread of them with `WM_PRESSED`.
    fn pressable() -> Result<Overlay, String> {
        Self::make(true)
    }

    fn make(pressable: bool) -> Result<Overlay, String> {
        unsafe extern "system" fn proc(w: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
            let tell = |what: usize| unsafe { PostThreadMessageW(GetCurrentThreadId(), WM_PRESSED, what, 0) };
            match m {
                WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
                _ if GetWindowLongPtrW(w, GWLP_USERDATA) == 0 => match m {
                    WM_NCHITTEST => HTTRANSPARENT as LRESULT,
                    _ => DefWindowProcW(w, m, a, b),
                },
                WM_NCHITTEST => HTCLIENT as LRESULT,
                WM_SETCURSOR => {
                    SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_HAND));
                    1
                }
                WM_MOUSEMOVE => {
                    let mut track = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: w, dwHoverTime: 0 };
                    TrackMouseEvent(&mut track);
                    tell(3);
                    0
                }
                // WM_MOUSELEAVE
                0x02A3 => {
                    tell(4);
                    0
                }
                WM_LBUTTONDOWN => {
                    // So that letting go is heard of wherever the pointer is by then.
                    SetCapture(w);
                    tell(1);
                    0
                }
                WM_LBUTTONUP if GetCapture() == w => {
                    let (x, y) = ((b & 0xffff) as i16 as i32, ((b >> 16) & 0xffff) as i16 as i32);
                    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
                    GetClientRect(w, &mut r);
                    if x >= 0 && y >= 0 && x < r.right && y < r.bottom {
                        tell(2);
                    }
                    ReleaseCapture();
                    0
                }
                WM_CAPTURECHANGED => {
                    tell(0);
                    0
                }
                _ => DefWindowProcW(w, m, a, b),
            }
        }
        let name = wide(CLASS);
        unsafe {
            let here = GetModuleHandleW(std::ptr::null());
            let mut c: WNDCLASSW = std::mem::zeroed();
            c.lpfnWndProc = Some(proc);
            c.hInstance = here;
            c.lpszClassName = name.as_ptr();
            c.hbrBackground = GetStockObject(BLACK_BRUSH);
            // Fails when it is there already, which is fine.
            RegisterClassW(&c);
            let ex = WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | if pressable { 0 } else { WS_EX_TRANSPARENT };
            let w = CreateWindowExW(ex, name.as_ptr(), std::ptr::null(), WS_POPUP, 0, 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut(), here, std::ptr::null());
            if w.is_null() {
                return Err(format!("Windows did not make the overlay: {}", std::io::Error::last_os_error()));
            }
            // Stops the taskbar taking a dimmed screen for a full-screen app and stepping aside.
            SetPropW(w, wide("NonRudeHWND").as_ptr(), 1 as _);
            SetWindowLongPtrW(w, GWLP_USERDATA, pressable as isize);
            Ok(Overlay(w as Win))
        }
    }

    fn paint(&self, size: (i32, i32), pixels: &[u32]) {
        self.paint_at(size, pixels, 255);
    }

    /// `solid` is for the whole picture, on top of what each pixel has.
    fn paint_at(&self, size: (i32, i32), pixels: &[u32], solid: u8) {
        debug_assert_eq!(pixels.len(), (size.0 * size.1) as usize);
        unsafe {
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: size.0, biHeight: -size.1, biPlanes: 1, biBitCount: 32, ..std::mem::zeroed() };
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            if !bitmap.is_null() && !bits.is_null() {
                std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u32, pixels.len());
                let old = SelectObject(dc, bitmap);
                let (s, from) = (SIZE { cx: size.0, cy: size.1 }, POINT { x: 0, y: 0 });
                let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: solid, AlphaFormat: AC_SRC_ALPHA as u8 };
                UpdateLayeredWindow(self.0 as HWND, std::ptr::null_mut(), std::ptr::null(), &s, dc, &from, 0, &blend, ULW_ALPHA);
                SelectObject(dc, old);
                DeleteObject(bitmap);
            }
            DeleteDC(dc);
        }
    }

    /// Shows it at `r`, just under the window `after`. Never takes the focus. Does nothing when
    /// it is there already: a move can send the very event that asks for the next one.
    fn show(&self, after: Win, r: Rect) {
        // Better no overlay than one in the wrong place in front of something.
        if !self.put(after, r) {
            self.hide();
        }
    }

    /// The same in one step, but left as it is when Windows refuses, as when `after` has just
    /// closed. Answers whether it is there.
    fn put(&self, after: Win, r: Rect) -> bool {
        let above = unsafe { GetWindow(self.0 as HWND, GW_HWNDPREV) } as Win;
        let placed = match after {
            TOPMOST => above == 0,
            NOTOPMOST => !on_top(self.0) && (above == 0 || on_top(above)),
            _ => above == after,
        };
        if placed && bounds(self.0) == Some(r) && unsafe { IsWindowVisible(self.0 as HWND) } != 0 {
            return true;
        }
        unsafe { SetWindowPos(self.0 as HWND, after as HWND, r.0, r.1, r.2 - r.0, r.3 - r.1, SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW) != 0 }
    }

    fn hide(&self) {
        unsafe {
            if IsWindowVisible(self.0 as HWND) != 0 {
                ShowWindow(self.0 as HWND, SW_HIDE);
            }
        }
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.0 as HWND) };
    }
}

/// What a border was last drawn for: its size, scaling and line.
type Drawn = (i32, i32, u32, Line);

/// The border is four strips, so a large window does not need a picture of its whole size.
struct Border {
    strips: [Overlay; 4],
    drawn: Option<Drawn>,
}

impl Border {
    fn new() -> Result<Border, String> {
        Ok(Border { strips: [Overlay::new()?, Overlay::new()?, Overlay::new()?, Overlay::new()?], drawn: None })
    }

    fn show(&mut self, w: Win, f: Rect, line: Line) {
        let s = scale(w);
        let (width, glow, r) = (line.width as f32 * s, line.glow as f32 * s, line.radius * s);
        let (fw, fh) = (f.2 - f.0, f.3 - f.1);
        let out = (width + glow + 1.0).ceil() as i32;
        // How far the strips reach in: past the round corners at the top and bottom.
        let (deep, thin) = ((r + 3.0).ceil() as i32, 4);
        if fw < deep * 2 || fh < deep * 2 {
            return self.hide();
        }
        let at = [(-out, -out, fw + out, deep), (-out, fh - deep, fw + out, fh + out), (-out, deep, thin, fh - deep), (fw - thin, deep, fw + out, fh - deep)];
        let now = (fw, fh, (s * 96.0) as u32, line);
        if self.drawn != Some(now) {
            for (strip, a) in self.strips.iter().zip(at) {
                let size = (a.2 - a.0, a.3 - a.1);
                let mut px = Vec::with_capacity((size.0 * size.1) as usize);
                for y in a.1..a.3 {
                    for x in a.0..a.2 {
                        let d = outside(x as f32 + 0.5, y as f32 + 0.5, fw as f32, fh as f32, r);
                        let a = border_at(d, width, glow);
                        px.push(if a > 0.0 { pixel(blend(line.from, line.to, (x as f32 / fw as f32 + y as f32 / fh as f32) / 2.0), a) } else { 0 });
                    }
                }
                strip.paint(size, &px);
            }
            self.drawn = Some(now);
        }
        let mut after = w;
        for (strip, a) in self.strips.iter().zip(at) {
            strip.show(after, (f.0 + a.0, f.1 + a.1, f.0 + a.2, f.1 + a.3));
            after = strip.0;
        }
    }

    fn hide(&self) {
        self.strips.iter().for_each(Overlay::hide);
    }
}

// ---------- the engine ----------

/// What the tools did to one window.
#[derive(Default)]
struct Touched {
    owner: (u32, u32),
    pinned: bool,
    /// What it was before, and how solid it is now in percent.
    faded: Option<(Before, u32)>,
    snap: Option<Snap>,
}

/// Programs, each with the names of its streams that we muted.
type Muted = BTreeMap<String, Vec<String>>;

/// How often to look for a program that closed while muted, and for how many looks to go on
/// once it is back but some of its streams are not.
const LOOK_EVERY: u32 = 3000;
const LOOKS: u32 = 20;

struct Mark {
    overlay: Overlay,
    drawn: Option<(i32, [u8; 3])>,
}

struct Engine {
    config: Config,
    touched: HashMap<Win, Touched>,
    muted: Muted,
    /// Programs that closed before they could be unmuted. Windows remembers the mute, so they
    /// are unmuted when they are back, in a later run of Ace Rig if need be.
    owed: Muted,
    /// How often each was looked for in vain since it came back. "" counts failed looks.
    looks: HashMap<String, u32>,
    /// Holds both lists, so not even a crash leaves an app silent for good.
    muted_file: PathBuf,
    owed_timer: usize,
    border: Option<Border>,
    dims: HashMap<isize, Shade>,
    calm: Calm,
    /// Steps fades and looks again soon: the timer, and how often it comes.
    quick: (usize, u32),
    /// A shade could not be put in its place yet.
    again: bool,
    marks: HashMap<Win, Mark>,
    /// Working shortcuts by action.
    keys: BTreeMap<String, Keys>,
    /// Followed threads and their hooks. 0 is the hook for the window in front.
    hooks: HashMap<u32, HWINEVENTHOOK>,
    /// The app window last in front that is not Ace Rig's.
    last: Win,
    timer: usize,
    style: Styler,
    #[cfg(test)]
    dim_alpha: Option<u8>,
}

thread_local! {
    static FOLLOWED: RefCell<Vec<Win>> = const { RefCell::new(Vec::new()) };
    static WAITING: Cell<bool> = const { Cell::new(false) };
    /// Windows that moved since the last round, and whether to look at all of them.
    static MOVED: RefCell<Vec<Win>> = const { RefCell::new(Vec::new()) };
    static ALL: Cell<bool> = const { Cell::new(true) };
    /// Windows with a new title since the last round.
    static RENAMED: RefCell<Vec<Win>> = const { RefCell::new(Vec::new()) };
}

/// The hooks for windows of any program that appear. Not numbers a thread can have.
const APPEARED: [u32; 2] = [u32::MAX, u32::MAX - 1];

/// Windows calls this on the engine's own thread. It only leaves a note, once.
unsafe extern "system" fn noticed(_: HWINEVENTHOOK, event: u32, w: HWND, object: i32, child: i32, _: u32, _: u32) {
    let followed = object == OBJID_WINDOW && FOLLOWED.with(|f| f.borrow().contains(&(w as Win)));
    // Menus, tooltips and parts of windows appear all the time and are none of our business.
    let appeared = || object == OBJID_WINDOW && child == 0 && [EVENT_OBJECT_SHOW, EVENT_OBJECT_UNCLOAKED].contains(&event) && style(w as Win).0 & WS_CHILD == 0 && style(w as Win).0 & (WS_CAPTION | WS_THICKFRAME) != 0;
    let ours = event == EVENT_SYSTEM_FOREGROUND || followed || appeared();
    if ours {
        let add = |list: &RefCell<Vec<Win>>| {
            if !list.borrow().contains(&(w as Win)) {
                list.borrow_mut().push(w as Win);
            }
        };
        match event {
            EVENT_OBJECT_LOCATIONCHANGE => MOVED.with(add),
            EVENT_OBJECT_NAMECHANGE => RENAMED.with(add),
            EVENT_SYSTEM_FOREGROUND | EVENT_OBJECT_DESTROY | EVENT_OBJECT_SHOW | EVENT_OBJECT_HIDE | EVENT_OBJECT_REORDER | EVENT_OBJECT_CLOAKED | EVENT_OBJECT_UNCLOAKED => ALL.set(true),
            _ => {}
        }
    }
    if ours && !WAITING.replace(true) {
        PostThreadMessageW(GetCurrentThreadId(), WM_SYNC, 0, 0);
    }
}

impl Engine {
    /// What an earlier run left muted is owed from the start.
    fn new(muted_file: PathBuf) -> Engine {
        let owed = read_saved::<Muted>(&muted_file).unwrap_or_else(|e| {
            note(&format!("{e}"));
            Muted::new()
        });
        Engine {
            config: Config::default(),
            touched: HashMap::new(),
            muted: Muted::new(),
            owed,
            looks: HashMap::new(),
            muted_file,
            owed_timer: 0,
            border: None,
            dims: HashMap::new(),
            calm: Calm::new(),
            quick: (0, 0),
            again: false,
            marks: HashMap::new(),
            keys: BTreeMap::new(),
            hooks: HashMap::new(),
            last: 0,
            timer: 0,
            style: Styler::new(),
            #[cfg(test)]
            dim_alpha: None,
        }
    }

    fn register(action: &str, k: &Keys) -> Result<(), String> {
        let id = ACTIONS.iter().position(|a| a.0 == action).unwrap_or(0) as i32 + 1;
        if unsafe { RegisterHotKey(std::ptr::null_mut(), id, k.mods | MOD_NOREPEAT, k.vk) } != 0 {
            return Ok(());
        }
        Err(match unsafe { GetLastError() } {
            ERROR_HOTKEY_ALREADY_REGISTERED => format!("{} is already used by Windows or another program.", k.text),
            e => format!("Windows did not accept {}: {}", k.text, std::io::Error::from_raw_os_error(e as i32)),
        })
    }

    fn unregister(action: &str) {
        let id = ACTIONS.iter().position(|a| a.0 == action).unwrap_or(0) as i32 + 1;
        unsafe { UnregisterHotKey(std::ptr::null_mut(), id) };
    }

    /// Changes over to `new`. Unless `anyway`, a shortcut that cannot be had leaves everything
    /// as it was. Answers with the shortcuts that do not work.
    fn apply(&mut self, new: Config, anyway: bool) -> Result<BTreeMap<String, String>, String> {
        let want = new.live_keys();
        let old = std::mem::take(&mut self.keys);
        old.iter().filter(|(a, k)| want.get(*a) != Some(k)).for_each(|(a, _)| Self::unregister(a));
        let mut problems = BTreeMap::new();
        for (a, k) in &want {
            if old.get(a) == Some(k) {
                self.keys.insert(a.clone(), k.clone());
                continue;
            }
            match Self::register(a, k) {
                Ok(()) => {
                    self.keys.insert(a.clone(), k.clone());
                }
                // One that failed before does not stand in the way of another change.
                Err(e) if anyway || self.config.live_keys().get(a) == Some(k) => {
                    problems.insert(a.clone(), e);
                }
                Err(e) => {
                    self.keys.iter().filter(|(a, k)| old.get(*a) != Some(k)).for_each(|(a, _)| Self::unregister(a));
                    self.keys = old.iter().filter(|(a, k)| want.get(*a) == Some(k) || Self::register(a, k).is_ok()).map(|(a, k)| (a.clone(), k.clone())).collect();
                    return Err(e);
                }
            }
        }
        for (tool, ..) in TOOLS {
            if self.config.has(tool) && !new.has(tool) {
                self.undo(tool);
            }
        }
        self.config = new;
        self.sync(front());
        Ok(problems)
    }

    /// Takes back what one tool did, everywhere. Windows are seen to side by side, so a stuck
    /// one does not use up the time of the rest.
    fn undo(&mut self, tool: &str) {
        self.forget();
        let mut windows = Vec::new();
        let mut jobs: Vec<Box<dyn FnOnce() -> Result<(), String> + Send>> = Vec::new();
        for (&w, t) in self.touched.iter_mut() {
            match tool {
                "pin" if t.pinned => t.pinned = place(w, Some(NOTOPMOST), None).is_err(),
                "opacity" => {
                    if let Some((before, _)) = t.faded {
                        windows.push(w);
                        jobs.push(Box::new(move || ready(w).and_then(|_| unfade(w, before))));
                    }
                }
                "snap" => {
                    // Only a window that is still where it was put. One moved since is where
                    // the user wants it.
                    if let Some(s) = t.snap.take().filter(|s| bounds(w) == Some(s.placed) && !maximised(w) && !minimised(w)) {
                        windows.push(w);
                        jobs.push(Box::new(move || ready(w).and_then(|_| put_back(w, s))));
                    }
                }
                _ => {}
            }
        }
        let done = together(if tool == "snap" { 1300 } else { 800 }, jobs);
        if tool == "opacity" {
            // One that is stuck stays on the list, to try again when Ace Rig quits.
            for (w, _) in windows.iter().zip(done).filter(|(_, ok)| *ok) {
                if let Some(t) = self.touched.get_mut(w) {
                    t.faded = None;
                }
            }
        }
        if tool == "mute" && !self.muted.is_empty() {
            for (exe, ids) in std::mem::take(&mut self.muted) {
                Self::add(&mut self.owed, exe, ids);
            }
            self.pay();
        }
        self.forget();
    }

    fn add(to: &mut Muted, exe: String, ids: Vec<String>) {
        let have = to.entry(exe).or_default();
        for id in ids {
            if !have.contains(&id) {
                have.push(id);
            }
        }
    }

    fn save_muted(&self) -> Result<(), String> {
        let mut all = self.owed.clone();
        for (exe, ids) in &self.muted {
            Self::add(&mut all, exe.clone(), ids.clone());
        }
        write_saved(&self.muted_file, &all)
    }

    /// Unmutes the owed programs that are running, and looks again later for the others.
    fn pay(&mut self) {
        if !self.owed.is_empty() {
            let owed = self.owed.clone();
            match limited(1000, move || sound::unmute(owed)) {
                Ok(left) => {
                    let before = self.owed.len() + self.owed.values().map(Vec::len).sum::<usize>();
                    self.owed.clear();
                    for (exe, ids, here) in left {
                        let looks = self.looks.entry(exe.clone()).or_default();
                        *looks += here as u32;
                        // Some programs never use the same name for a stream twice.
                        if !ids.is_empty() && *looks < LOOKS {
                            self.owed.insert(exe, ids);
                        } else {
                            self.looks.remove(&exe);
                        }
                    }
                    if before != self.owed.len() + self.owed.values().map(Vec::len).sum::<usize>() {
                        let _ = self.save_muted();
                    }
                }
                Err(_) => *self.looks.entry(String::new()).or_default() += 1,
            }
        }
        // Sound that keeps failing is left until Ace Rig starts again. The file still has it.
        let look = !self.owed.is_empty() && self.looks.get("").is_none_or(|n| *n < 5);
        unsafe {
            if look && self.owed_timer == 0 {
                self.owed_timer = SetTimer(std::ptr::null_mut(), 0, LOOK_EVERY, None);
            } else if !look && self.owed_timer != 0 {
                KillTimer(std::ptr::null_mut(), self.owed_timer);
                self.owed_timer = 0;
            }
        }
    }

    fn undo_all(&mut self) {
        self.config = Config::default();
        self.style.dress(Dress::default());
        std::mem::take(&mut self.keys).keys().for_each(|a| Self::unregister(a));
        // In order of the harm left behind if time runs out. Letting go of a pinned window
        // takes no time at all, so it goes first.
        for tool in ["pin", "opacity", "mute"] {
            self.undo(tool);
        }
        self.sync(0);
        self.undo("snap");
    }

    fn dress(&mut self, want: Dress) {
        self.style.dress(want);
        ALL.set(true);
        self.sync(front());
    }

    /// Drops windows that closed, and those with nothing left to undo.
    fn forget(&mut self) {
        self.touched.retain(|&w, t| owner(w) == t.owner && t.owner.0 != 0 && (t.pinned || t.faded.is_some() || t.snap.is_some()));
    }

    fn act(&mut self, action: &str, w: Win) -> Result<(), String> {
        let tool = tool_of(action).ok_or("unknown action")?;
        if !self.config.has(tool) {
            return Err(format!("Turn on \"{}\" first.", tool_name(tool)));
        }
        if tool == "screens" {
            // About the screens, not the window in front.
            return crate::monitors::step(action == "brighter");
        }
        if !is_app(w) {
            return Err("There is no app window in front.".into());
        }
        if tool == "mute" {
            return self.toggle_mute(w);
        }
        if is_game(w) {
            return Err("A full-screen app is left alone.".into());
        }
        ready(w)?;
        self.forget();
        let entry = self.touched.entry(w).or_insert_with(|| Touched { owner: owner(w), ..Default::default() });
        let done = match tool {
            "pin" => Self::act_pin(entry, w),
            "opacity" => Self::act_fade(entry, w, action == "fainter", self.config.opacity_step),
            _ => Self::act_snap(entry, w, action, self.config.gap),
        };
        self.forget();
        self.sync(front());
        done
    }

    fn act_pin(t: &mut Touched, w: Win) -> Result<(), String> {
        if !t.pinned && on_top(w) {
            return Err("That window already keeps itself on top.".into());
        }
        let on = !t.pinned;
        t.pinned = true;
        let r = limited(700, move || pin(w, on));
        // Written down as done until it is known not to be, so it is undone either way.
        t.pinned = on_top(w);
        r
    }

    fn act_fade(t: &mut Touched, w: Win, fainter: bool, step: u32) -> Result<(), String> {
        let (before, now) = match t.faded {
            Some(f) => f,
            None => {
                let before = fade_now(w)?;
                (before, before.map_or(100, |b| b.1 as u32 * 100 / 255))
            }
        };
        let next = if fainter { now.saturating_sub(step).max(FAINTEST) } else { (now + step).min(100) };
        if next == now || (!fainter && t.faded.is_none()) {
            return Ok(());
        }
        t.faded = Some((before, next));
        if next == 100 {
            limited(700, move || unfade(w, before))?;
            t.faded = None;
            return Ok(());
        }
        limited(700, move || fade(w, next, before))
    }

    fn act_snap(t: &mut Touched, w: Win, action: &str, gap: u32) -> Result<(), String> {
        if action == "restore" {
            let s = t.snap.ok_or("Ace Rig has not arranged that window.")?;
            limited(1500, move || put_back(w, s))?;
            t.snap = None;
            return Ok(());
        }
        let all = monitors();
        let here = all.iter().position(|m| m.0 == monitor_of(w)).ok_or("Windows did not say which screen that is on.")?;
        let now = bounds(w).ok_or("That window has closed.")?;
        let placement = placement(w).ok_or("Windows did not say where that window is.")?;
        let gap = (gap as f32 * scale(w)).round() as i32;
        let goal = if action == "next_monitor" {
            if all.len() < 2 {
                return Err("There is only one screen.".into());
            }
            let next = &all[(here + 1) % all.len()];
            if maximised(w) {
                layout("centre", next.2, gap).ok_or("unknown layout")?
            } else {
                carry(frame(w).unwrap_or(now), all[here].2, next.2)
            }
        } else {
            layout(action, all[here].2, gap).ok_or("unknown layout")?
        };
        // Moving on from one layout to the next keeps the size from before the first.
        let still = t.snap.filter(|s| s.placed == now && !maximised(w));
        let (before, placement) = still.map_or((now, placement), |s| (s.before, s.placement));
        t.snap = Some(Snap { before, placement, placed: now });
        let placed = limited(2500, move || arrange(w, goal))?;
        t.snap = Some(Snap { before, placement, placed });
        Ok(())
    }

    fn toggle_mute(&mut self, w: Win) -> Result<(), String> {
        let exe = sound::app(w).ok_or(ADMIN)?;
        let mut ours = self.muted.get(&exe).cloned().unwrap_or_default();
        ours.extend(self.owed.get(&exe).cloned().unwrap_or_default());
        let e = exe.clone();
        match limited(1500, move || sound::flip(&e, &ours))? {
            sound::Flipped::Heard => {
                self.muted.remove(&exe);
                self.owed.remove(&exe);
                let _ = self.save_muted();
            }
            sound::Flipped::Muted(ids) => {
                // Muted on purpose now, so no longer something to put right.
                let earlier = self.owed.remove(&exe).unwrap_or_default();
                Self::add(&mut self.muted, exe.clone(), earlier);
                Self::add(&mut self.muted, exe.clone(), ids.clone());
                if let Err(e) = self.save_muted() {
                    // Not remembered means it could stay silent for good.
                    self.muted.remove(&exe);
                    let _ = limited(1000, move || sound::unmute(Muted::from([(exe, ids)])));
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    /// Puts every overlay where it belongs, for `front` being the window in front.
    fn sync(&mut self, front: Win) {
        WAITING.set(false);
        self.forget();
        if is_app(front) && owner(front).0 != unsafe { GetCurrentProcessId() } {
            self.last = front;
        }
        let quiet = is_game(front) || screen_taken();
        let (border, dim, now) = (self.config.has("border"), self.config.has("dim"), Instant::now());
        // From here on the window in use, which outlasts a menu and the moment between two.
        let (really, seen) = (front, self.calm.see(front, quiet, self.config.dim_family, now));
        let front = seen.front;
        let usable = !quiet && front != 0;
        let colour = accent();
        // The frame first: the outline goes by the corners it has. A window that the look has
        // no outline for still gets the border tool's.
        self.style.covers.renamed(&RENAMED.take());
        self.style.sync(front, quiet, ALL.replace(false), &MOVED.take(), colour);
        let line = self.style.active_line(front, colour).or_else(|| {
            border.then(|| Line { from: colour, to: colour, width: self.config.border_width, glow: if self.config.border_glow { 14 } else { 0 }, radius: style::radius(front) })
        });
        let outline = border || self.style.active_on();

        if !outline {
            self.border = None;
        } else {
            if self.border.is_none() {
                self.border = Border::new().ok();
            }
            if let Some(b) = &mut self.border {
                match (frame(front).filter(|_| usable && !maximised(front)), line) {
                    (Some(f), Some(line)) => b.show(front, f, line),
                    _ => b.hide(),
                }
            }
        }

        if dim {
            self.sync_dim(front, seen.shades, now);
        } else {
            self.dims.clear();
        }
        self.sync_marks(quiet, colour);
        self.follow([front, really], outline || dim);
        if !outline && !dim && !self.style.busy() {
            self.calm.forget();
        }
        self.fade();
        *TROUBLE.lock().unwrap_or_else(|e| e.into_inner()) = self.style.trouble();
    }

    fn sync_dim(&mut self, front: Win, shades: Shades, now: Instant) {
        let all = monitors();
        self.dims.retain(|m, _| all.iter().any(|a| a.0 == *m));
        self.again = false;
        let low = match shades {
            Shades::Under(w) => w,
            Shades::Stay => return,
            Shades::Gone => return self.dims.values_mut().for_each(|d| d.aim(0.0, now)),
            Shades::Cleared => return self.dims.values_mut().for_each(Shade::clear),
        };
        let games = games();
        // Under its outline, which is itself just under the window.
        let strip = self.border.as_ref().filter(|_| low == front).map(|b| b.strips[3].0).filter(|s| unsafe { IsWindowVisible(*s as HWND) } != 0);
        let under = strip.or_else(|| self.style.under(low)).unwrap_or(low);
        // A window kept on top must not lift the shade above the taskbar and other such windows.
        let mut after = if on_top(low) { NOTOPMOST } else { under };
        let (fade, full) = ((self.calm.animated)(), self.darkest());
        for (m, whole, _) in all {
            if games.contains(&m) {
                if let Some(d) = self.dims.get_mut(&m) {
                    d.clear();
                }
                continue;
            }
            let Some(d) = (match self.dims.entry(m) {
                std::collections::hash_map::Entry::Occupied(e) => Some(e.into_mut()),
                std::collections::hash_map::Entry::Vacant(e) => Shade::new(now).ok().map(|s| e.insert(s)),
            }) else { continue };
            // As solid as it should be before it is seen.
            d.aim(1.0, now);
            d.step(now, fade, full);
            // Moved in one step, never hidden and shown again.
            match calm::set_down(|| d.over.put(after, whole), || after != NOTOPMOST && !alive(after)) {
                calm::Set::There => after = d.over.0,
                calm::Set::Later => self.again = true,
                calm::Set::Refused => d.clear(),
            }
        }
    }

    fn darkest(&self) -> u8 {
        let alpha = (self.config.dim_amount * 255 / 100) as u8;
        #[cfg(test)]
        let alpha = self.dim_alpha.unwrap_or(alpha);
        alpha
    }

    /// Goes on with the fades, and sets when to be back.
    fn fade(&mut self) {
        let (now, fade, full) = (Instant::now(), (self.calm.animated)(), self.darkest());
        let mut going = false;
        for d in self.dims.values_mut() {
            going |= d.step(now, fade, full);
        }
        let look = self.calm.pending() || (self.again && !self.dims.is_empty());
        let every = if going { calm::STEP } else if look { calm::LOOK } else { 0 };
        if every != self.quick.1 {
            unsafe {
                if self.quick.0 != 0 {
                    KillTimer(std::ptr::null_mut(), self.quick.0);
                }
                self.quick = (if every == 0 { 0 } else { SetTimer(std::ptr::null_mut(), 0, every, None) }, every);
            }
        }
    }

    fn is_quick(&self, id: usize) -> bool {
        self.quick.0 != 0 && self.quick.0 == id
    }

    fn beat(&mut self, front: Win) {
        if self.calm.pending() || self.again {
            self.sync(front);
        } else {
            self.fade();
        }
    }

    fn sync_marks(&mut self, quiet: bool, colour: [u8; 3]) {
        // The app may have taken itself off the top since.
        self.touched.iter_mut().filter(|(w, t)| t.pinned && !on_top(**w)).for_each(|(_, t)| t.pinned = false);
        let pinned: Vec<Win> = self.touched.iter().filter(|(_, t)| t.pinned).map(|(w, _)| *w).collect();
        self.marks.retain(|w, _| pinned.contains(w));
        for w in pinned {
            if !self.marks.contains_key(&w) {
                let Ok(overlay) = Overlay::new() else { continue };
                self.marks.insert(w, Mark { overlay, drawn: None });
            }
            let Some(m) = self.marks.get_mut(&w) else { continue };
            let Some(f) = frame(w).filter(|_| !quiet && shown(w)) else {
                m.overlay.hide();
                continue;
            };
            let size = (24.0 * scale(w)) as i32;
            if m.drawn != Some((size, colour)) {
                m.overlay.paint((size, size), &mark(size, colour));
                m.drawn = Some((size, colour));
            }
            // Half over the top edge, but always on the screen.
            let top = monitor(monitor_of(w) as HMONITOR).map_or(f.1, |s| s.0 .1);
            let (x, y) = ((f.0 + f.2 - size) / 2, (f.1 - size / 2).max(top));
            // Just above its own window, so a window over that one covers the mark too.
            let above = unsafe { GetWindow(w as HWND, GW_HWNDPREV) } as Win;
            let after = if above == m.overlay.0 { unsafe { GetWindow(above as HWND, GW_HWNDPREV) as Win } } else { above };
            m.overlay.show(if after == 0 || !on_top(after) { TOPMOST } else { after }, (x, y, x + size, y + size));
        }
    }

    /// Listens for the windows that matter now, and only while something needs it.
    fn follow(&mut self, front: [Win; 2], front_too: bool) {
        let mut windows: Vec<Win> = self.marks.keys().copied().chain(self.style.outlined()).collect();
        if front_too {
            windows.extend(front.into_iter().filter(|w| is_app(*w)));
        }
        let mut threads: Vec<u32> = windows.iter().map(|w| owner(*w).1).filter(|t| *t != 0).collect();
        FOLLOWED.with(|f| *f.borrow_mut() = windows);
        if !self.config.on.is_empty() || self.style.busy() {
            threads.push(0);
        }
        if self.style.busy() {
            threads.extend(APPEARED);
        }
        self.hooks.retain(|t, h| {
            let keep = threads.contains(t);
            if !keep {
                unsafe { UnhookWinEvent(*h) };
            }
            keep
        });
        for t in threads {
            self.hooks.entry(t).or_insert_with(|| unsafe {
                let (first, last, thread) = match t {
                    0 => (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, 0),
                    t if t == APPEARED[0] => (EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, 0),
                    t if t == APPEARED[1] => (EVENT_OBJECT_UNCLOAKED, EVENT_OBJECT_UNCLOAKED, 0),
                    t => (EVENT_OBJECT_DESTROY, EVENT_OBJECT_UNCLOAKED, t),
                };
                SetWinEventHook(first, last, std::ptr::null_mut(), Some(noticed), 0, thread, WINEVENT_OUTOFCONTEXT)
            });
        }
        // Catches what sends no event, such as a game going full screen without moving.
        let tick = front_too || !self.marks.is_empty() || self.style.busy();
        unsafe {
            if tick && self.timer == 0 {
                self.timer = SetTimer(std::ptr::null_mut(), 0, 1000, None);
            } else if !tick && self.timer != 0 {
                KillTimer(std::ptr::null_mut(), self.timer);
                self.timer = 0;
            }
        }
    }

    /// The window a page's button means: the last one in front that was not Ace Rig's.
    fn target(&self) -> Win {
        let ours = unsafe { GetCurrentProcessId() };
        let now = front();
        if is_app(now) && owner(now).0 != ours {
            return now;
        }
        if is_app(self.last) && shown(self.last) {
            return self.last;
        }
        let suits = |w: &Win| is_app(*w) && shown(*w) && owner(*w).0 != ours && style(*w).1 & (WS_EX_TOOLWINDOW | WS_EX_TOPMOST) == 0 && unsafe { GetWindowTextLengthW(*w as HWND) } > 0;
        windows().into_iter().find(suits).unwrap_or(0)
    }
}

fn front() -> Win {
    let w = unsafe { GetForegroundWindow() };
    if w.is_null() {
        0
    } else {
        unsafe { GetAncestor(w, GA_ROOT) as Win }
    }
}

/// Every top-level window, from the top. Asked for in one go, because walking from one to the
/// next can go round for ever while they change places.
fn windows() -> Vec<Win> {
    unsafe extern "system" fn add(w: HWND, out: LPARAM) -> i32 {
        (*(out as *mut Vec<Win>)).push(w as Win);
        1
    }
    let mut all: Vec<Win> = Vec::new();
    unsafe { EnumWindows(Some(add), &mut all as *mut _ as LPARAM) };
    all
}

/// The screens whose uppermost app fills them.
fn games() -> Vec<isize> {
    let (mut seen, mut out) = (Vec::new(), Vec::new());
    for w in windows() {
        if is_app(w) && shown(w) && style(w).1 & (WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT) == 0 && bounds(w).is_some_and(|r| r.2 > r.0 && r.3 > r.1) {
            let r = bounds(w).unwrap_or_default();
            let m = unsafe { MonitorFromRect(&RECT { left: r.0, top: r.1, right: r.2, bottom: r.3 }, MONITOR_DEFAULTTONEAREST) } as isize;
            if !seen.contains(&m) {
                seen.push(m);
                if is_game(w) {
                    out.push(m);
                }
            }
        }
    }
    out
}

// ---------- the thread ----------

enum Work {
    Apply(Config, Sender<Result<(), String>>),
    Run(String, Sender<Result<(), String>>),
    Dress(Dress, Sender<Result<(), String>>),
    Stop(Sender<()>),
}

struct Link {
    work: Sender<Work>,
    thread: u32,
}

static LINK: Mutex<Option<Link>> = Mutex::new(None);
static PROBLEMS: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());
/// Why the look is not on windows, if it is not.
static TROUBLE: Mutex<Option<String>> = Mutex::new(None);

pub fn dress_trouble() -> Option<String> {
    TROUBLE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

pub fn problems() -> BTreeMap<String, String> {
    PROBLEMS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

pub fn start(config: Config, told: impl Fn(&str, Result<(), String>) + Send + 'static) {
    start_with(config, crate::data_dir().join("tools-muted.json"), told)
}

fn start_with(config: Config, muted_file: PathBuf, told: impl Fn(&str, Result<(), String>) + Send + 'static) {
    let (work, inbox) = channel();
    let (ready, is_ready) = channel();
    std::thread::spawn(move || engine(config, muted_file, inbox, ready, told));
    if let Ok(thread) = is_ready.recv_timeout(Duration::from_secs(5)) {
        *LINK.lock().unwrap_or_else(|e| e.into_inner()) = Some(Link { work, thread });
    }
}

fn engine(config: Config, muted_file: PathBuf, inbox: Receiver<Work>, ready: Sender<u32>, told: impl Fn(&str, Result<(), String>)) {
    #[cfg(test)]
    live::join_desktop();
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // Makes the queue the messages below are posted to.
        let mut m: MSG = std::mem::zeroed();
        PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
        let _ = ready.send(GetCurrentThreadId());

        let mut e = Engine::new(muted_file);
        *TROUBLE.lock().unwrap_or_else(|e| e.into_inner()) = e.style.trouble();
        if let Ok(p) = e.apply(config, true) {
            *PROBLEMS.lock().unwrap_or_else(|e| e.into_inner()) = p;
        }
        e.pay();
        while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 {
            match m.message {
                WM_HOTKEY if m.hwnd.is_null() => {
                    if let Some(a) = ACTIONS.get((m.wParam as usize).wrapping_sub(1)) {
                        told(a.0, e.act(a.0, front()));
                    }
                }
                WM_SYNC if m.hwnd.is_null() => e.sync(front()),
                WM_BUTTONS if m.hwnd.is_null() => e.style.beat(accent()),
                WM_TIMER if m.hwnd.is_null() && e.style.covers.is_timer(m.wParam) => e.style.beat(accent()),
                WM_TIMER if m.hwnd.is_null() && e.is_quick(m.wParam) => e.beat(front()),
                WM_TIMER if m.hwnd.is_null() && m.wParam == e.owed_timer => e.pay(),
                WM_TIMER if m.hwnd.is_null() => {
                    ALL.set(true);
                    e.sync(front());
                }
                WM_WORK if m.hwnd.is_null() => {
                    while let Ok(w) = inbox.try_recv() {
                        match w {
                            Work::Apply(c, back) => {
                                let r = e.apply(c, false).map(|p| *PROBLEMS.lock().unwrap_or_else(|e| e.into_inner()) = p);
                                let _ = back.send(r);
                            }
                            Work::Run(a, back) => {
                                let w = e.target();
                                let _ = back.send(e.act(&a, w));
                            }
                            Work::Dress(d, back) => {
                                e.dress(d);
                                let _ = back.send(Ok(()));
                            }
                            Work::Stop(back) => {
                                e.undo_all();
                                let _ = back.send(());
                                return;
                            }
                        }
                    }
                }
                _ => {
                    TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
        }
    }
}

fn ask(link: &Link, w: Work) -> bool {
    link.work.send(w).is_ok() && unsafe { PostThreadMessageW(link.thread, WM_WORK, 0, 0) } != 0
}

fn wait(make: impl FnOnce(Sender<Result<(), String>>) -> Work) -> Result<(), String> {
    wait_for(Duration::from_secs(15), make).unwrap_or(Err("The window tools took too long.".into()))
}

/// None when there was no answer in time. The work is still in the queue then.
fn wait_for(limit: Duration, make: impl FnOnce(Sender<Result<(), String>>) -> Work) -> Option<Result<(), String>> {
    let (back, answer) = channel();
    let sent = LINK.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|l| ask(l, make(back)));
    if !sent {
        return Some(Err("The window tools are not running.".into()));
    }
    answer.recv_timeout(limit).ok()
}

/// Changes over from `old`, which is what stays when this fails.
pub fn apply(new: Config, old: Config) -> Result<(), String> {
    change_over(Duration::from_secs(15), new, old, Work::Apply)
}

/// The same for the look.
pub fn dress(new: Dress, old: Dress) -> Result<(), String> {
    change_over(Duration::from_secs(15), new, old, Work::Dress)
}

fn change_over<T>(limit: Duration, new: T, old: T, work: fn(T, Sender<Result<(), String>>) -> Work) -> Result<(), String> {
    wait_for(limit, |back| work(new, back)).unwrap_or_else(|| {
        // The new one is still in the queue. With the old one behind it, that is what windows
        // end up with. Nobody waits for the answer.
        if let Some(link) = LINK.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            ask(link, work(old, channel().0));
        }
        Err("The window tools took too long, so nothing was changed.".into())
    })
}

pub fn run(action: &str) -> Result<(), String> {
    wait(|back| Work::Run(action.into(), back))
}

pub fn stop() {
    let Some(link) = LINK.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    let (back, answer) = channel();
    if ask(&link, Work::Stop(back)) {
        let _ = answer.recv_timeout(Duration::from_secs(4));
    }
}

#[path = "windows_tools_buttons.rs"]
mod buttons;
#[path = "windows_tools_calm.rs"]
mod calm;
#[path = "windows_tools_style.rs"]
mod style;
use crate::style::Dress;
pub use buttons::buttons_left;
use calm::{Calm, Shade, Shades};
pub use style::{build, programs, ran_as_guard};
#[path = "windows_tools_voice.rs"]
mod voice;
pub use voice::{apply as voice_apply, programs as voice_programs};
use style::{Line, Styler};

#[cfg(test)]
#[path = "windows_tools_live.rs"]
mod live;
