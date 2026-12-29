//! Keeps Windows' notification pop-ups clear of the taskbar, in the place the user picked.
//!
//! The pop-ups are one window of ShellExperienceHost. A thread sleeps until Windows says that
//! this window shows or moves, or `taskbar` says that it slides a taskbar. Then it works out
//! where the pop-up belongs and asks for that, without waiting for an answer.
//!
//! Windows has its own idea of where the pop-up goes. If it keeps putting it back, it gets its
//! way for longer and longer, because a pop-up that jumps to and fro is worse than one in the
//! wrong place.

use crate::taskbar::{BarNow, Edge, Rect};
use crate::{store_settings, AppState};
use serde::{Deserialize, Deserializer, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager};

/// Where the pop-ups go.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Spot {
    /// The corner Windows uses.
    #[default]
    Auto,
    TopLeft,
    Top,
    TopRight,
    BottomLeft,
    Bottom,
    BottomRight,
}

pub const MOST_PADDING: u32 = 60;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(default)]
pub struct Choice {
    pub on: bool,
    pub spot: Spot,
    /// Space around the pop-up, in pixels at 100% scaling.
    pub padding: u32,
}

impl Default for Choice {
    fn default() -> Self {
        Choice { on: true, spot: Spot::Auto, padding: 12 }
    }
}

/// Anything unreadable gives the defaults here, and leaves every other setting alone.
pub fn lenient<'de, D: Deserializer<'de>>(d: D) -> Result<Choice, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    let mut c = serde_json::from_value::<Choice>(value).unwrap_or_default();
    c.padding = c.padding.min(MOST_PADDING);
    Ok(c)
}

/// A change from a window: only the named parts change.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Change {
    /// Back to the defaults first.
    reset: bool,
    on: Option<bool>,
    spot: Option<Spot>,
    padding: Option<i64>,
}

impl Choice {
    fn changed(self, c: &Change) -> Choice {
        let was = if c.reset { Choice::default() } else { self };
        Choice { on: c.on.unwrap_or(was.on), spot: c.spot.unwrap_or(was.spot), padding: c.padding.map_or(was.padding, |p| p.clamp(0, MOST_PADDING as i64) as u32) }
    }
}

// ---------- where a pop-up belongs ----------

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Screen {
    pub(crate) rect: Rect,
    pub(crate) work: Rect,
    primary: bool,
    /// 1.0 at 100% scaling.
    scale: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum At {
    Start,
    Middle,
    End,
}

/// Across and down.
type Corner = (At, At);

fn corner(spot: Spot) -> Option<Corner> {
    match spot {
        Spot::Auto => None,
        Spot::TopLeft => Some((At::Start, At::Start)),
        Spot::Top => Some((At::Middle, At::Start)),
        Spot::TopRight => Some((At::End, At::Start)),
        Spot::BottomLeft => Some((At::Start, At::End)),
        Spot::Bottom => Some((At::Middle, At::End)),
        Spot::BottomRight => Some((At::End, At::End)),
    }
}

/// The corner Windows meant with the place it chose.
fn corner_of(r: Rect, screen: Rect) -> Corner {
    let side = |before: i32, after: i32, whole: i32| {
        if before.min(after) > whole / 5 && (before - after).abs() < whole / 10 {
            At::Middle
        } else if before < after {
            At::Start
        } else {
            At::End
        }
    };
    let across = side(r.0 - screen.0, screen.2 - r.2, screen.2 - screen.0);
    let down = if r.1 - screen.1 < screen.3 - r.3 { At::Start } else { At::End };
    (across, down)
}

/// The part of the screen a pop-up may use, and the sides that have a taskbar, in view or not. A taskbar's
/// own strip of the work area counts for nothing: what matters is where it is now. The other
/// sides keep what some other toolbar has reserved.
fn free(screen: &Screen, bars: &[BarNow]) -> (Rect, Vec<Edge>) {
    let (s, mut f, mut taken) = (screen.rect, screen.work, Vec::new());
    let here = || bars.iter().filter(|b| b.monitor == s);
    for b in here() {
        match b.edge {
            Edge::Left => f.0 = s.0,
            Edge::Right => f.2 = s.2,
            Edge::Top => f.1 = s.1,
            Edge::Bottom => f.3 = s.3,
        }
    }
    for b in here() {
        taken.push(b.edge);
        let Some(r) = b.rect else { continue };
        match b.edge {
            Edge::Left => f.0 = f.0.max(r.2),
            Edge::Right => f.2 = f.2.min(r.0),
            Edge::Top => f.1 = f.1.max(r.3),
            Edge::Bottom => f.3 = f.3.min(r.1),
        }
    }
    (f, taken)
}

/// Where something of length `len` starts between `low` and `high`. Where there is too little
/// room, the padding goes first. Then it hangs over the side without a taskbar.
fn along(len: i32, low: i32, high: i32, middle: i32, at: At, pad: i32, barred: (bool, bool)) -> i32 {
    let room = high - low - len;
    if room < 0 {
        return match (barred, at) {
            ((true, false), _) => low,
            ((false, true), _) => high - len,
            (_, At::End) => high - len,
            _ => low,
        };
    }
    match at {
        At::Start => low + pad.min(room),
        At::End => high - len - pad.min(room),
        At::Middle => {
            let pad = pad.min(room / 2);
            (middle - len / 2).clamp(low + pad, high - len - pad)
        }
    }
}

/// The top left corner of a pop-up of `size`. `before` is the height that earlier pop-ups in the
/// same corner take up.
fn place(size: (i32, i32), before: i32, corner: Corner, screen: &Screen, bars: &[BarNow], padding: u32) -> (i32, i32) {
    let pad = (padding as f32 * screen.scale).round() as i32;
    let (mut f, taken) = free(screen, bars);
    let has = |e: Edge| taken.contains(&e);
    let before = before.min(f.3 - f.1 - size.1 - pad).max(0);
    match corner.1 {
        At::End => f.3 -= before,
        _ => f.1 += before,
    }
    let middle = (screen.rect.0 + screen.rect.2) / 2;
    let x = along(size.0, f.0, f.2, middle, corner.0, pad, (has(Edge::Left), has(Edge::Right)));
    let y = along(size.1, f.1, f.3, 0, corner.1, pad, (has(Edge::Top), has(Edge::Bottom)));
    (x, y)
}

/// The same, clear of the dock too. Its groups come and go one by one along an edge, so only those
/// that would be covered count.
fn place_clear(size: (i32, i32), before: i32, corner: Corner, screen: &Screen, bars: &[BarNow], dock: &[BarNow], padding: u32) -> (i32, i32) {
    let mut all = bars.to_vec();
    let mut to = place(size, before, corner, screen, &all, padding);
    while let Some(p) = dock.iter().find(|p| !all.contains(p) && p.monitor == screen.rect && p.rect.is_some_and(|q| q.0 < to.0 + size.0 && to.0 < q.2 && q.1 < to.1 + size.1 && to.1 < q.3)) {
        all.push(*p);
        to = place(size, before, corner, screen, &all, padding);
    }
    to
}

fn size(r: Rect) -> (i32, i32) {
    (r.2 - r.0, r.3 - r.1)
}

/// The screen a rectangle is on, or the nearest one.
fn screen_of(r: Rect, screens: &[Screen]) -> Option<Screen> {
    let rank = |s: &Screen| {
        let w = (r.2.min(s.rect.2) - r.0.max(s.rect.0)) as i64;
        let h = (r.3.min(s.rect.3) - r.1.max(s.rect.1)) as i64;
        let away = w.min(0).pow(2) + h.min(0).pow(2);
        (-(w.max(0) * h.max(0)), away, !s.primary)
    };
    screens.iter().copied().min_by_key(rank)
}

/// Whether a window is the notification pop-up. Jump lists, Start, search, the notification
/// centre and quick settings are the same class, and jump lists the same process too. They are
/// in other layers of the screen: Windows keeps one for notifications alone, which it calls
/// band 4. Where the band cannot be read only the English title is certain enough.
fn is_popup(class: &str, program: &str, band: Option<u32>, title: &str) -> bool {
    const NOTIFICATIONS: u32 = 4;
    class == CLASS && is_host(program) && band.map_or(title == "New notification", |b| b == NOTIFICATIONS)
}

const CLASS: &str = "Windows.UI.Core.CoreWindow";

fn is_host(program: &str) -> bool {
    program.rsplit('\\').next().is_some_and(|n| n.eq_ignore_ascii_case("ShellExperienceHost.exe"))
}

// ---------- the app's side ----------

static CHOICE: Mutex<Choice> = Mutex::new(Choice { on: false, spot: Spot::Auto, padding: 12 });
/// The follower's thread, to wake it, and whether a pop-up is up.
static THREAD: AtomicU32 = AtomicU32::new(0);
static UP: AtomicBool = AtomicBool::new(false);

fn choice() -> Choice {
    *CHOICE.lock().unwrap_or_else(|e| e.into_inner())
}

/// A taskbar has moved. Costs nothing while no pop-up is up.
pub fn wake() {
    if UP.load(Ordering::SeqCst) {
        os::poke();
    }
}

/// Whether a pop-up that is being followed still covers part of `r`. Asks nothing of its program,
/// and costs nothing while none is up.
pub fn in_the_way(r: Rect) -> bool {
    UP.load(Ordering::SeqCst) && os::in_the_way(r)
}

/// Starts, changes or ends the following, as `c` says.
fn apply(c: Choice) {
    static RUNNING: Mutex<Option<std::thread::JoinHandle<()>>> = Mutex::new(None);
    let mut running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    // Never again on the way out.
    let on = c.on && !crate::bar::stopped() && !STOPPED.load(Ordering::SeqCst);
    *CHOICE.lock().unwrap_or_else(|e| e.into_inner()) = Choice { on, ..c };
    os::poke();
    if !on {
        // It puts a pop-up back before it goes. It waits for nobody, so this is quick.
        let begun = std::time::Instant::now();
        while running.as_ref().is_some_and(|t| !t.is_finished()) && begun.elapsed().as_millis() < 1000 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    } else if running.as_ref().is_none_or(|t| t.is_finished()) {
        *running = Some(std::thread::spawn(|| os::follow(&os::Live::default(), &choice)));
    }
}

static STOPPED: AtomicBool = AtomicBool::new(false);

pub fn start(app: &AppHandle) {
    apply(saved(app));
}

/// On the way out: a pop-up goes back to where Windows had it.
pub fn stop() {
    STOPPED.store(true, Ordering::SeqCst);
    apply(Choice { on: false, ..choice() });
}

pub fn saved(app: &AppHandle) -> Choice {
    app.state::<AppState>().settings.lock().unwrap().notifications
}

/// After the saved choice was changed from elsewhere, as when a whole setup is taken.
pub fn refresh(app: &AppHandle) {
    let now = saved(app);
    apply(now);
    let _ = app.emit("notifications", now);
}

pub fn change(app: &AppHandle, c: &Change) -> Result<Choice, String> {
    let next = {
        let state = app.state::<AppState>();
        let mut settings = state.settings.lock().unwrap();
        let mut next = settings.clone();
        next.notifications = next.notifications.changed(c);
        store_settings(&next)?;
        *settings = next;
        settings.notifications
    };
    apply(next);
    let _ = app.emit("notifications", next);
    Ok(next)
}

/// For the quick switch.
pub fn set_on(app: &AppHandle, on: bool) -> Result<(), String> {
    change(app, &Change { on: Some(on), ..Change::default() }).map(|_| ())
}

#[tauri::command(async)]
pub fn notify_state(app: AppHandle) -> Choice {
    saved(&app)
}

#[tauri::command(async)]
pub fn notify_change(app: AppHandle, change: Change) -> Result<Choice, String> {
    self::change(&app, &change)
}

/// Shows one notification from Ace Rig's own tray icon. Only the page's button leads here.
#[tauri::command(async)]
pub fn notify_test(app: AppHandle, window: tauri::WebviewWindow) -> Result<(), String> {
    if window.label() != "main" {
        return Err("Use the button on the Taskbar page.".into());
    }
    say(&app, "This is a test", "Notifications show up here. Bring the taskbar in and this one makes room for it.")
}

/// A notification from Ace Rig's own tray icon.
pub fn say(app: &AppHandle, title: &str, text: &str) -> Result<(), String> {
    let icon = app.tray_by_id("rig").ok_or("Ace Rig's tray icon is not there.")?;
    let owner = icon.with_inner_tray_icon(|i| tray_window(i.window_handle())).map_err(|e| e.to_string())?;
    os::show(owner, title, text)
}

fn tray_window<T>(w: *mut T) -> isize {
    w as isize
}

// ---------- following ----------

#[cfg(windows)]
mod os {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::collections::{BTreeMap, HashMap};
    use std::ptr::{null, null_mut};
    use std::time::Instant;
    use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
    use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO};
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows_sys::Win32::System::Threading::{GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};
    use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, MDT_EFFECTIVE_DPI};
    use windows_sys::Win32::UI::Shell::{SHQueryUserNotificationState, Shell_NotifyIconW, NIF_INFO, NIIF_INFO, NIIF_RESPECT_QUIET_TIME, NIM_MODIFY, NOTIFYICONDATAW, QUNS_RUNNING_D3D_FULL_SCREEN};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Wakes the follower.
    pub fn poke() {
        let t = THREAD.load(Ordering::SeqCst);
        if t != 0 {
            unsafe { PostThreadMessageW(t, WM_APP, 0, 0) };
        }
    }

    /// The pop-ups that are up and do as they are asked.
    static FOLLOWED: Mutex<Vec<isize>> = Mutex::new(Vec::new());

    fn followed() -> std::sync::MutexGuard<'static, Vec<isize>> {
        FOLLOWED.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn in_the_way(r: Rect) -> bool {
        let all = followed();
        // Each test has a desktop of its own, and they run side by side.
        #[cfg(test)]
        let all = all.iter().filter(|w| tests::on_my_desktop(**w)).copied().collect::<Vec<_>>();
        all.iter().filter_map(|w| rect_of(*w)).any(|p| p.0 < r.2 && r.0 < p.2 && p.1 < r.3 && r.1 < p.3)
    }

    /// What the follower goes by. Tests replace it.
    pub trait Sight {
        /// The pop-ups, whether or not they show, and the processes that may own one.
        fn popups(&self) -> (Vec<isize>, Vec<u32>);
        fn bars(&self) -> Vec<BarNow>;
        /// The parts of Ace Rig's own dock that are in view.
        fn dock(&self) -> Vec<BarNow> {
            Vec::new()
        }
        fn screens(&self) -> Vec<Screen> {
            screens()
        }
        /// A full-screen game runs, on whichever screen.
        fn game(&self) -> bool;
        /// The screen that the app in front fills.
        fn full_screen(&self) -> Option<Rect>;
        fn front(&self) -> isize {
            unsafe { GetForegroundWindow() as isize }
        }
    }

    #[derive(Default)]
    pub struct Live {
        /// The programs behind the processes met before.
        hosts: RefCell<HashMap<u32, bool>>,
    }

    impl Sight for Live {
        fn popups(&self) -> (Vec<isize>, Vec<u32>) {
            let class = wide(CLASS);
            let (mut found, mut pids, mut seen) = (Vec::new(), Vec::new(), HashMap::new());
            let mut w: HWND = null_mut();
            loop {
                // These windows are missing from EnumWindows.
                w = unsafe { FindWindowExW(null_mut(), w, class.as_ptr(), null()) };
                if w.is_null() {
                    break;
                }
                let mut pid = 0;
                unsafe { GetWindowThreadProcessId(w, &mut pid) };
                let known = self.hosts.borrow().get(&pid).copied();
                let host = known.unwrap_or_else(|| is_host(&program(pid)));
                seen.insert(pid, host);
                if !host {
                    continue;
                }
                if !pids.contains(&pid) {
                    pids.push(pid);
                }
                if is_popup(CLASS, "ShellExperienceHost.exe", band(w), &title(w)) {
                    found.push(w as isize);
                }
            }
            // Only processes that are still there, since Windows uses their numbers again.
            *self.hosts.borrow_mut() = seen;
            (found, pids)
        }
        fn bars(&self) -> Vec<BarNow> {
            crate::taskbar::bars_now()
        }
        fn dock(&self) -> Vec<BarNow> {
            crate::dock::parts()
        }
        fn game(&self) -> bool {
            let mut s = 0;
            if unsafe { SHQueryUserNotificationState(&mut s) } == 0 && s == QUNS_RUNNING_D3D_FULL_SCREEN {
                return true;
            }
            // Windows does not count a borderless game, so the user's own list has to tell.
            let Some(game) = crate::game::running() else { return false };
            crate::taskbar::full_screen_windows().into_iter().any(|w| {
                let mut pid = 0;
                unsafe { GetWindowThreadProcessId(w as HWND, &mut pid) };
                let path = program(pid);
                let name = path.rsplit('\\').next().unwrap_or_default();
                crate::game::find(std::iter::once(name), std::slice::from_ref(&game)).is_some()
            })
        }
        fn full_screen(&self) -> Option<Rect> {
            crate::taskbar::full_screen_in_front()
        }    }

    fn program(pid: u32) -> String {
        unsafe {
            let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if p.is_null() {
                return String::new();
            }
            let (mut buf, mut n) = ([0u16; 512], 512u32);
            let ok = QueryFullProcessImageNameW(p, 0, buf.as_mut_ptr(), &mut n) != 0;
            CloseHandle(p);
            String::from_utf16_lossy(&buf[..if ok { n as usize } else { 0 }])
        }
    }

    /// Reads the text Windows keeps for the window. Asks nothing of its program.
    fn title(w: HWND) -> String {
        let mut buf = [0u16; 64];
        let n = unsafe { InternalGetWindowText(w, buf.as_mut_ptr(), buf.len() as i32) }.max(0) as usize;
        String::from_utf16_lossy(&buf[..n])
    }

    /// The layer of the screen a window is in. Windows has no documented way to ask.
    fn band(w: HWND) -> Option<u32> {
        type GetWindowBand = unsafe extern "system" fn(HWND, *mut u32) -> i32;
        static ASK: std::sync::OnceLock<Option<GetWindowBand>> = std::sync::OnceLock::new();
        let ask = (*ASK.get_or_init(|| unsafe {
            let f = GetProcAddress(GetModuleHandleW(wide("user32.dll").as_ptr()), c"GetWindowBand".as_ptr() as *const u8)?;
            Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, GetWindowBand>(f))
        }))?;
        let mut band = 0;
        (unsafe { ask(w, &mut band) } != 0).then_some(band)
    }

    fn tuple(r: RECT) -> Rect {
        (r.left, r.top, r.right, r.bottom)
    }

    fn rect_of(w: isize) -> Option<Rect> {
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        (unsafe { GetWindowRect(w as HWND, &mut r) } != 0).then(|| tuple(r))
    }

    fn cloaked(w: isize) -> bool {
        let mut c = 0u32;
        unsafe { DwmGetWindowAttribute(w as HWND, DWMWA_CLOAKED as u32, &mut c as *mut u32 as *mut _, 4) };
        c != 0
    }

    fn screens() -> Vec<Screen> {
        unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> i32 {
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(m, &mut info) != 0 {
                let (mut x, mut y) = (96, 96);
                GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y);
                (*(out as *mut Vec<Screen>)).push(Screen { rect: tuple(info.rcMonitor), work: tuple(info.rcWork), primary: info.dwFlags & MONITORINFOF_PRIMARY != 0, scale: x as f32 / 96.0 });
            }
            1
        }
        let mut all: Vec<Screen> = Vec::new();
        unsafe { EnumDisplayMonitors(null_mut(), null(), Some(each), &mut all as *mut _ as LPARAM) };
        all
    }

    /// A request that neither waits, activates, resizes nor changes what is on top.
    fn ask(w: isize, to: (i32, i32)) {
        let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE | SWP_NOSENDCHANGING | SWP_ASYNCWINDOWPOS;
        unsafe { SetWindowPos(w as HWND, null_mut(), to.0, to.1, 0, 0, flags) };
    }

    #[derive(Debug)]
    struct Popup {
        up: bool,
        /// It took the keyboard as it came, which a notification does not do.
        left_alone: bool,
        /// Earlier ones are nearer the corner.
        order: u64,
        /// As last seen.
        seen: Rect,
        /// Where Windows last put it.
        own: Option<Rect>,
        /// Where it was told to go: the last request, after any that may still be on their way.
        asked: Vec<(i32, i32)>,
        at: u64,
        obeyed: bool,
        /// This request has already counted as refused.
        counted: bool,
        /// How often it ended up elsewhere, and until when not to try again.
        tries: u32,
        again_at: u64,
    }

    impl Popup {
        /// Tries in a row before the first pause, which doubles from then on.
        const FREE: u32 = 3;
        const PAUSE_MS: u64 = 200;
        /// After this many, Windows keeps it where it wants it until the next one shows.
        const LAST: u32 = 8;
        /// What lasted this long starts the count again.
        const HELD_MS: u64 = 1000;

        fn failed(&mut self, now: u64) {
            self.tries += 1;
            self.again_at = match self.tries.checked_sub(Self::FREE + 1) {
                Some(n) => now + (Self::PAUSE_MS << n.min(5)),
                None => now,
            };
        }
    }

    #[derive(Default)]
    pub struct Follower {
        popups: BTreeMap<isize, Popup>,
        /// The corner Windows uses, once it is known.
        native: Option<Corner>,
        count: u64,
    }

    impl Follower {
        /// Puts every pop-up where it belongs. Gives how long to sleep at most (ms); None is
        /// until something happens.
        pub fn step(&mut self, sight: &dyn Sight, now: u64, c: Choice, found: &[isize]) -> Option<u64> {
            /// How long a request may take before it counts as refused.
            const WAIT_MS: u64 = 32;
            const FRAME_MS: u64 = 8;
            const LOOK_MS: u64 = 250;
            // Cheap first: with nothing on the screen there is nothing else to find out.
            self.popups.retain(|w, _| found.contains(w));
            let mut showing: Vec<(isize, Rect, bool)> = Vec::new();
            for w in found {
                let Some(r) = rect_of(*w) else { continue };
                // Between notifications the window stays, without a height.
                if unsafe { IsWindowVisible(*w as HWND) } == 0 || r.2 - r.0 <= 1 || r.3 - r.1 <= 1 {
                    self.popups.entry(*w).and_modify(|p| p.up = false);
                } else {
                    showing.push((*w, r, !cloaked(*w)));
                }
            }
            if showing.is_empty() || sight.game() {
                self.popups.values_mut().for_each(|p| p.up = false);
                return None;
            }

            let screens = sight.screens();
            // One over a full-screen app is left alone. Those on other screens are not.
            if let Some(full) = sight.full_screen() {
                showing.retain(|(w, r, _)| {
                    let known = self.popups.get_mut(w);
                    let own = known.as_ref().and_then(|p| p.own).unwrap_or(*r);
                    let over = screen_of(own, &screens).is_some_and(|s| s.rect == full);
                    if let (true, Some(p)) = (over, known) {
                        p.up = false;
                    }
                    !over
                });
                if showing.is_empty() {
                    return None;
                }
            }
            let (bars, dock) = (sight.bars(), sight.dock());
            for (w, r, up) in &showing {
                self.count += 1;
                let p = self.popups.entry(*w).or_insert_with(|| Popup { up: false, left_alone: false, order: 0, seen: *r, own: None, asked: Vec::new(), at: 0, obeyed: false, counted: false, tries: 0, again_at: 0 });
                if *up && !p.up {
                    (p.order, p.tries, p.again_at) = (self.count, 0, 0);
                    p.left_alone = sight.front() == *w;
                }
                p.up = *up;
            }
            showing.sort_by_key(|(w, ..)| self.popups[w].order);

            let (mut sleep, mut before) = (None::<u64>, 0);
            let mut sooner = |ms: u64| sleep = Some(sleep.map_or(ms, |s| s.min(ms)));
            for (w, r, up) in showing {
                let Some(p) = self.popups.get_mut(&w) else { continue };
                if up {
                    sooner(LOOK_MS);
                }
                if p.left_alone {
                    continue;
                }
                let at = (r.0, r.1);
                let was = std::mem::replace(&mut p.seen, r);
                if p.asked.last() == Some(&at) {
                    p.obeyed = true;
                    p.asked = vec![at];
                    if now >= p.at + Popup::HELD_MS && now >= p.again_at {
                        p.tries = 0;
                    }
                } else if !p.asked.is_empty() && !p.obeyed && (at == (was.0, was.1) || p.asked.contains(&at)) {
                    // One request at a time, or a slow program would play them all back late.
                    if now < p.at + WAIT_MS {
                        sooner(FRAME_MS);
                        before += r.3 - r.1;
                        continue;
                    }
                    if !std::mem::replace(&mut p.counted, true) {
                        p.failed(now);
                    }
                } else {
                    p.own = Some(r);
                    if let Some(s) = screen_of(r, &screens) {
                        self.native = Some(corner_of(r, s.rect));
                    }
                    if !p.asked.is_empty() {
                        p.failed(now);
                    }
                    p.asked.clear();
                    p.obeyed = false;
                }
                let Some(screen) = screen_of(p.own.unwrap_or(r), &screens) else { continue };
                let corner = corner(c.spot).or(self.native).unwrap_or((At::End, At::End));
                let to = place_clear(size(r), before, corner, &screen, &bars, &dock, c.padding);
                before += r.3 - r.1 + (c.padding as f32 * screen.scale).round() as i32;
                if to == at || p.tries >= Popup::LAST {
                    continue;
                }
                if now < p.again_at {
                    if up {
                        sooner(p.again_at - now);
                    }
                    continue;
                }
                ask(w, to);
                if p.obeyed || p.asked.len() > 8 {
                    p.asked.clear();
                }
                // The place it is leaving is one of ours too, for as long as it has not moved.
                p.asked.push(to);
                (p.at, p.obeyed, p.counted) = (now, false, false);
                if up {
                    sooner(FRAME_MS);
                }
            }
            sleep
        }

        /// Gives the pop-ups back to Windows: one that is still where we put it returns to the
        /// corner Windows had it in.
        pub fn release(&mut self) {
            let screens = screens();
            for (w, p) in std::mem::take(&mut self.popups) {
                let (Some(r), Some(own)) = (rect_of(w), p.own) else { continue };
                let Some(s) = screen_of(own, &screens) else { continue };
                if p.asked.contains(&(r.0, r.1)) || p.asked.last().is_some() && !p.obeyed {
                    let (cw, ch) = size(r);
                    let (across, down) = corner_of(own, s.rect);
                    let x = if across == At::End { own.2 - cw } else { own.0 };
                    let y = if down == At::End { own.3 - ch } else { own.1 };
                    ask(w, (x, y));
                }
            }
        }

        fn any_up(&self) -> bool {
            self.popups.values().any(|p| p.up)
        }
    }

    thread_local! {
        /// Something happened to a window that may matter.
        static NOTICED: Cell<bool> = const { Cell::new(false) };
    }

    unsafe extern "system" fn noticed(_: HWINEVENTHOOK, _: u32, w: HWND, object: i32, child: i32, _: u32, _: u32) {
        if object == OBJID_WINDOW && child == 0 && !w.is_null() {
            NOTICED.set(true);
        }
    }

    /// The same for windows of any program, of which only one kind matters.
    unsafe extern "system" fn uncloaked(_: HWINEVENTHOOK, _: u32, w: HWND, object: i32, _: i32, _: u32, _: u32) {
        let mut buf = [0u16; 64];
        let n = GetClassNameW(w, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
        if object == OBJID_WINDOW && buf[..n].iter().copied().eq(CLASS.encode_utf16()) {
            NOTICED.set(true);
        }
    }

    /// What Windows tells this thread about, by (process, thread).
    struct Hooks {
        on: HashMap<(u32, u32), Vec<HWINEVENTHOOK>>,
        /// Tests replace it.
        register: fn(u32, u32) -> Vec<HWINEVENTHOOK>,
    }

    fn register(pid: u32, thread: u32) -> Vec<HWINEVENTHOOK> {
        let on = |from: u32, to: u32, f: WINEVENT| unsafe { SetWinEventHook(from, to, null_mut(), Some(f), pid, thread, WINEVENT_OUTOFCONTEXT) };
        if (pid, thread) == (0, 0) {
            vec![on(EVENT_OBJECT_UNCLOAKED, EVENT_OBJECT_UNCLOAKED, uncloaked)]
        } else {
            [(EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE), (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE), (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED)].map(|(a, b)| on(a, b, noticed)).to_vec()
        }
    }

    impl Hooks {
        /// Whether there is one that was not there before, and whether one could not be had.
        fn set(&mut self, want: Vec<(u32, u32)>) -> (bool, bool) {
            self.on.retain(|k, hooks| {
                let keep = want.contains(k);
                if !keep {
                    hooks.iter().for_each(|h| unsafe {
                        UnhookWinEvent(*h);
                    });
                }
                keep
            });
            let (mut more, mut failed) = (false, false);
            for (pid, thread) in want {
                if self.on.contains_key(&(pid, thread)) {
                    continue;
                }
                let hooks = (self.register)(pid, thread);
                if hooks.iter().any(|h| h.is_null()) {
                    // Half of them would miss half of what happens.
                    hooks.iter().filter(|h| !h.is_null()).for_each(|h| unsafe {
                        UnhookWinEvent(*h);
                    });
                    failed = true;
                } else {
                    self.on.insert((pid, thread), hooks);
                    more = true;
                }
            }
            (more, failed)
        }
    }

    /// When to try again for a hook that could not be had: after 1, 2, 4 seconds and so on, and
    /// after the last only when something else happens.
    #[derive(Default)]
    struct Again {
        tries: u32,
        at: u64,
    }

    impl Again {
        const LAST: u32 = 6;

        fn after(&mut self, failed: bool, now: u64) -> Option<u64> {
            if !failed {
                *self = Again::default();
                return None;
            }
            if self.tries == 0 || now >= self.at {
                if self.tries >= Self::LAST {
                    return None;
                }
                self.at = now + (1000 << self.tries);
                self.tries += 1;
            }
            Some(self.at - now)
        }
    }

    /// Whatever ends the follower, nobody waits for it any more.
    struct Running;

    impl Drop for Running {
        fn drop(&mut self) {
            UP.store(false, Ordering::SeqCst);
            followed().clear();
            THREAD.store(0, Ordering::SeqCst);
        }
    }

    type WINEVENT = unsafe extern "system" fn(HWINEVENTHOOK, u32, HWND, i32, i32, u32, u32);

    impl Drop for Hooks {
        fn drop(&mut self) {
            self.set(Vec::new());
        }
    }

    /// Follows the pop-ups until the choice is off. At rest it sleeps without a timer.
    pub fn follow(sight: &dyn Sight, choice: &dyn Fn() -> Choice) {
        let begun = Instant::now();
        unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            // Asking for a message gives the thread a queue, so that it can be woken.
            let mut m: MSG = std::mem::zeroed();
            PeekMessageW(&mut m, null_mut(), 0, 0, PM_NOREMOVE);
            THREAD.store(GetCurrentThreadId(), Ordering::SeqCst);
        }
        let running = Running;
        let mut hooks = Hooks { on: HashMap::new(), register };
        let mut again = Again::default();
        let mut f = Follower::default();
        let mut sleep = None;
        NOTICED.set(true);
        loop {
            let mut woken = false;
            unsafe {
                let mut m: MSG = std::mem::zeroed();
                while PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    woken |= m.message == WM_APP;
                    DispatchMessageW(&m);
                }
            }
            let c = choice();
            if !c.on {
                break;
            }
            if NOTICED.take() || woken || sleep.is_some() {
                let (found, hosts) = sight.popups();
                let now = begun.elapsed().as_millis() as u64 + 1;
                sleep = f.step(sight, now, c, &found);
                let mut want = vec![(0, 0)];
                want.extend(hosts.into_iter().map(|p| (p, 0)));
                if f.any_up() {
                    // Taskbars that move by themselves: Windows' own auto-hide, or another size.
                    want.extend(sight.bars().iter().map(|b| (0, unsafe { GetWindowThreadProcessId(b.window as HWND, null_mut()) })).filter(|(_, t)| *t != 0));
                }
                *followed() = f.popups.iter().filter(|(_, p)| p.up && !p.left_alone && p.tries < Popup::LAST).map(|(w, _)| *w).collect();
                UP.store(f.any_up(), Ordering::SeqCst);
                let (more, failed) = hooks.set(want);
                let retry = again.after(failed, now);
                sleep = sleep.into_iter().chain(retry).min();
                if more {
                    // What happened between the look and the hook went by unnoticed.
                    NOTICED.set(true);
                    continue;
                }
            }
            const INFINITE: u32 = u32::MAX;
            unsafe { MsgWaitForMultipleObjectsEx(0, null(), sleep.map_or(INFINITE, |ms| ms as u32), QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
        }
        drop(running);
        f.release();
    }

    /// Shows a notification from the tray icon that `owner` belongs to. The icon's number is
    /// not to be had, but it is small, and Windows refuses a wrong one.
    pub fn show(owner: isize, title: &str, text: &str) -> Result<(), String> {
        let mut d: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        d.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        d.hWnd = owner as _;
        d.uFlags = NIF_INFO;
        d.dwInfoFlags = NIIF_INFO | NIIF_RESPECT_QUIET_TIME;
        let write = |to: &mut [u16], text: &str| to.iter_mut().zip(wide(text)).for_each(|(a, b)| *a = b);
        write(&mut d.szInfoTitle, title);
        write(&mut d.szInfo, text);
        let sent = (0..=16).any(|id| {
            d.uID = id;
            unsafe { Shell_NotifyIconW(NIM_MODIFY, &d) != 0 }
        });
        if sent {
            Ok(())
        } else {
            Err("Windows did not take the notification. The taskbar may be busy: try again in a moment.".into())
        }
    }

    /// Stand-in pop-ups on a private desktop, never the real ones.
    #[cfg(test)]
    pub(crate) mod tests {
        use super::super::tests::bar_at;
        use super::*;
        use crate::taskbar::stand_ins::{on_private_desktop, StandIns, APP, BAR};
        use std::sync::atomic::AtomicUsize;
        use std::sync::Arc;
        use std::time::Duration;
        use windows_sys::Win32::System::StationsAndDesktops::{GetThreadDesktop, SetThreadDesktop};

        pub(super) fn on_my_desktop(w: isize) -> bool {
            unsafe { GetThreadDesktop(GetWindowThreadProcessId(w as HWND, null_mut())) == GetThreadDesktop(GetCurrentThreadId()) }
        }

        /// `follow` keeps its thread's number for the whole program, so one test at a time.
        static ONE: Mutex<()> = Mutex::new(());

        pub(crate) struct Shadow {
            pub popups: Vec<isize>,
            pub bars: Box<dyn Fn() -> Vec<BarNow> + Send>,
            pub game: Arc<AtomicBool>,
            pub full: Option<Rect>,
        }

        impl Sight for Shadow {
            fn popups(&self) -> (Vec<isize>, Vec<u32>) {
                (self.popups.clone(), vec![std::process::id()])
            }
            fn bars(&self) -> Vec<BarNow> {
                (self.bars)()
            }
            fn game(&self) -> bool {
                self.game.load(Ordering::SeqCst)
            }
            fn full_screen(&self) -> Option<Rect> {
                self.full
            }
            fn front(&self) -> isize {
                0
            }
        }

        /// The screens as they were when the test began: the work area is the real one, which the
        /// real taskbar can change in the middle of a test.
        struct Still<S>(S, Vec<Screen>);

        impl<S: Sight> Sight for Still<S> {
            fn popups(&self) -> (Vec<isize>, Vec<u32>) {
                self.0.popups()
            }
            fn bars(&self) -> Vec<BarNow> {
                self.0.bars()
            }
            fn screens(&self) -> Vec<Screen> {
                self.1.clone()
            }
            fn game(&self) -> bool {
                self.0.game()
            }
            fn full_screen(&self) -> Option<Rect> {
                self.0.full_screen()
            }
            fn front(&self) -> isize {
                self.0.front()
            }
        }

        /// Ends the follower with its test, also when that fails: it would upset the next one.
        struct Ends(Arc<Mutex<Choice>>, Option<std::thread::JoinHandle<()>>);

        impl Drop for Ends {
            fn drop(&mut self) {
                self.0.lock().unwrap_or_else(|e| e.into_inner()).on = false;
                poke();
                let ended = self.1.take().unwrap().join();
                assert!(ended.is_ok() || std::thread::panicking(), "the follower failed");
            }
        }

        /// The real follower on a thread of its own, for as long as `test` runs.
        pub(crate) fn with_follower(all: &StandIns, sight: impl Sight + Send + 'static, c: Choice, test: impl FnOnce(&Arc<Mutex<Choice>>)) {
            let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
            let (desktop, now) = (all.desktop, Arc::new(Mutex::new(c)));
            let theirs = now.clone();
            let sight = Still(sight, screens());
            let thread = std::thread::spawn(move || {
                assert!(unsafe { SetThreadDesktop(desktop as _) } != 0);
                // It gives a pop-up 32 ms to do as asked, and a taskbar waits 60 ms for it. Neither
                // is meant to be spent waiting for a turn behind other tests.
                crate::taskbar::stand_ins::prompt();
                follow(&sight, &|| *theirs.lock().unwrap());
            });
            let _ends = Ends(now.clone(), Some(thread));
            soon("it runs", || THREAD.load(Ordering::SeqCst) != 0);
            test(&now);
        }

        pub(crate) fn soon(what: &str, ok: impl Fn() -> bool) {
            let start = Instant::now();
            while !ok() {
                assert!(start.elapsed() < Duration::from_secs(5), "never happened: {what}");
                std::thread::sleep(Duration::from_millis(1));
            }
        }

        pub(crate) fn main_screen() -> Screen {
            screens().into_iter().find(|s| s.primary).unwrap()
        }

        fn put(w: isize, r: Rect) {
            unsafe { SetWindowPos(w as HWND, null_mut(), r.0, r.1, r.2 - r.0, r.3 - r.1, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSENDCHANGING) };
        }

        fn show(w: isize, on: bool) {
            unsafe { ShowWindow(w as HWND, if on { SW_SHOWNA } else { SW_HIDE }) };
        }

        fn popup(all: &StandIns, r: Rect) -> isize {
            all.window(APP, WS_POPUP, r, SW_HIDE, true) as isize
        }

        fn alone(popups: Vec<isize>, bars: Vec<BarNow>) -> Shadow {
            Shadow { popups, bars: Box::new(move || bars.clone()), game: Arc::default(), full: None }
        }

        /// Where Windows puts one of this size.
        fn windows_own(s: Rect, w: i32, h: i32) -> Rect {
            (s.2 - w, s.3 - h, s.2, s.3)
        }

        /// The first look finds nothing, and one shows before the hooks are there.
        struct LateOne {
            popup: isize,
            bar: BarNow,
            looked: AtomicBool,
        }

        impl Sight for LateOne {
            fn popups(&self) -> (Vec<isize>, Vec<u32>) {
                let first = !self.looked.swap(true, Ordering::SeqCst);
                if first {
                    show(self.popup, true);
                }
                (if first { Vec::new() } else { vec![self.popup] }, vec![std::process::id()])
            }
            fn bars(&self) -> Vec<BarNow> {
                vec![self.bar]
            }
            fn game(&self) -> bool {
                false
            }
            fn full_screen(&self) -> Option<Rect> {
                None
            }
            fn front(&self) -> isize {
                0
            }
        }

        #[test]
        fn one_that_shows_as_the_follower_starts_is_not_missed() {
            on_private_desktop("notify-start", |all| {
                let s = main_screen();
                let own = windows_own(s.rect, 396, 200);
                let w = popup(all, own);
                let sight = LateOne { popup: w, bar: bar_at(s.rect, Edge::Right, 48, 0, 0), looked: AtomicBool::new(false) };
                let pad = (12.0 * s.scale).round() as i32;
                with_follower(all, sight, Choice::default(), |_| {
                    soon("it makes room", || rect_of(w).is_some_and(|r| (r.2, r.3) == (s.rect.2 - 48 - pad, s.work.3 - pad)));
                });
            });
        }
        #[test]
        fn it_appears_grows_and_goes_back() {
            on_private_desktop("notify-grow", |all| {
                let s = main_screen();
                let (pad, r) = ((12.0 * s.scale).round() as i32, s.rect);
                // The stand-in taskbar is at the side. Top and bottom keep what the real one has reserved.
                let (high, low) = (s.work.1, s.work.3);
                let own = windows_own(r, 396, 200);
                let (w, other) = (popup(all, own), popup(all, own));
                let bar = bar_at(r, Edge::Right, 48, 0, 0);
                show(other, true);
                with_follower(all, alone(vec![w], vec![bar]), Choice::default(), |c| {
                    std::thread::sleep(Duration::from_millis(50));
                    show(w, true);
                    let right = r.2 - 48 - pad;
                    let at = |want: Rect| soon(&format!("{want:?}"), || rect_of(w) == Some(want));
                    at((right - 396, low - pad - 200, right, low - pad));
                    // It grows from its top left corner, and later from the one Windows uses.
                    put(w, (right - 396, low - pad - 200, right, low - pad + 120));
                    at((right - 396, low - pad - 320, right, low - pad));
                    std::thread::sleep(Duration::from_millis(100));
                    put(w, windows_own(r, 396, 500));
                    at((right - 396, low - pad - 500, right, low - pad));
                    // Another place, chosen while it is up. It then grows downwards.
                    *c.lock().unwrap() = Choice { spot: Spot::TopRight, padding: 20, on: true };
                    poke();
                    let pad = (20.0 * s.scale).round() as i32;
                    let right = r.2 - 48 - pad;
                    at((right - 396, high + pad, right, high + pad + 500));
                    put(w, (right - 396, high + pad, right, high + pad + 640));
                    std::thread::sleep(Duration::from_millis(100));
                    at((right - 396, high + pad, right, high + pad + 640));
                });
                // Turned off, or Ace Rig quits.
                soon("back where Windows had it", || rect_of(w) == Some(windows_own(r, 396, 640)));
                assert_eq!(rect_of(other), Some(own), "another window of the same program");
            });
        }

        #[test]
        fn two_at_once_do_not_cover_each_other() {
            on_private_desktop("notify-two", |all| {
                let r = main_screen().rect;
                let (a, b) = (popup(all, windows_own(r, 396, 200)), popup(all, windows_own(r, 396, 300)));
                with_follower(all, alone(vec![a, b], vec![bar_at(r, Edge::Bottom, 48, 0, 0)]), Choice { padding: 0, ..Choice::default() }, |_| {
                    show(b, true);
                    soon("the first", || rect_of(b).unwrap().3 == r.3 - 48);
                    show(a, true);
                    soon("the second above it", || rect_of(a).unwrap().3 == r.3 - 348);
                    show(b, false);
                    soon("down again", || rect_of(a).unwrap().3 == r.3 - 48);
                });
            });
        }

        #[test]
        fn backs_off_when_it_is_put_back_all_the_time() {
            on_private_desktop("notify-fight", |all| {
                let r = main_screen().rect;
                let own = windows_own(r, 396, 200);
                // Goes back to its own place every 20 ms, as `BAR` does when asked to.
                let w = all.window(BAR, WS_POPUP, own, SW_HIDE, true) as isize;
                unsafe { SendMessageW(w as HWND, WM_APP, 20, 0) };
                with_follower(all, alone(vec![w], vec![bar_at(r, Edge::Right, 48, 0, 0)]), Choice::default(), |_| {
                    show(w, true);
                    let (start, mut moves, mut was) = (Instant::now(), 0, own);
                    while start.elapsed() < Duration::from_secs(5) {
                        let now = rect_of(w).unwrap();
                        moves += (now != was && now != own) as u32;
                        was = now;
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    println!("moved {moves} times in 5 s against one that goes back 50 times a second");
                    assert!((1..=Popup::LAST).contains(&moves), "{moves}");
                });
            });
        }

        #[test]
        fn put_back_once_it_is_moved_again() {
            on_private_desktop("notify-once", |all| {
                let r = main_screen().rect;
                let own = windows_own(r, 396, 200);
                let w = popup(all, own);
                with_follower(all, alone(vec![w], vec![bar_at(r, Edge::Right, 48, 0, 0)]), Choice::default(), |_| {
                    show(w, true);
                    for _ in 0..3 {
                        soon("clear", || rect_of(w).unwrap().2 < r.2 - 48);
                        std::thread::sleep(Duration::from_millis(60));
                        put(w, own);
                    }
                    soon("clear again", || rect_of(w).unwrap().2 < r.2 - 48);
                });
            });
        }

        #[test]
        fn nothing_happens_in_a_game_or_when_off() {
            on_private_desktop("notify-game", |all| {
                let r = main_screen().rect;
                let own = windows_own(r, 396, 200);
                let w = popup(all, own);
                let bar = bar_at(r, Edge::Right, 48, 0, 0);
                let sight = Shadow { game: Arc::new(AtomicBool::new(true)), ..alone(vec![w], vec![bar]) };
                with_follower(all, sight, Choice::default(), |_| {
                    show(w, true);
                    std::thread::sleep(Duration::from_millis(400));
                    assert_eq!(rect_of(w), Some(own));
                    assert!(!UP.load(Ordering::SeqCst));
                });
                show(w, false);
                with_follower(all, alone(vec![w], vec![bar]), Choice { on: false, ..Choice::default() }.but_starts(), |_| {});
                show(w, true);
                std::thread::sleep(Duration::from_millis(200));
                assert_eq!(rect_of(w), Some(own));
            });
        }

        #[test]
        fn a_full_screen_app_counts_only_on_its_own_screen() {
            on_private_desktop("notify-full", |all| {
                let r = main_screen().rect;
                let own = windows_own(r, 396, 200);
                let bar = bar_at(r, Edge::Right, 48, 0, 0);
                let beside = (r.2, r.1, r.2 + 1920, r.1 + 1080);
                for (full, game, moves) in [(r, false, false), (beside, false, true), (beside, true, false)] {
                    let w = popup(all, own);
                    show(w, true);
                    let sight = Shadow { full: Some(full), game: Arc::new(AtomicBool::new(game)), ..alone(vec![w], vec![bar]) };
                    with_follower(all, sight, Choice::default(), |_| {
                        if moves {
                            soon("it makes room", || rect_of(w).is_some_and(|at| at.2 < bar.rect.unwrap().0));
                        } else {
                            std::thread::sleep(Duration::from_millis(300));
                            assert_eq!(rect_of(w), Some(own), "{full:?}, game {game}");
                            assert!(!UP.load(Ordering::SeqCst));
                        }
                    });
                    show(w, false);
                }
            });
        }

        #[test]
        fn a_hook_that_fails_is_tried_again() {
            static ASKED: AtomicUsize = AtomicUsize::new(0);
            fn fails_once(pid: u32, thread: u32) -> Vec<HWINEVENTHOOK> {
                let mut hooks = register(pid, thread);
                if ASKED.fetch_add(1, Ordering::SeqCst) == 0 {
                    unsafe { UnhookWinEvent(hooks.pop().unwrap()) };
                    hooks.push(null_mut());
                }
                hooks
            }
            let mut hooks = Hooks { on: HashMap::new(), register: fails_once };
            let want = || vec![(std::process::id(), 0)];
            assert_eq!(hooks.set(want()), (false, true));
            assert!(hooks.on.is_empty(), "not taken for one that works");
            assert_eq!(hooks.set(want()), (true, false));
            assert_eq!(hooks.set(want()), (false, false));
            assert_eq!(ASKED.load(Ordering::SeqCst), 2);

            let mut a = Again::default();
            assert_eq!((a.after(false, 5), a.after(true, 10), a.after(true, 400)), (None, Some(1000), Some(610)));
            assert_eq!(a.after(true, 1010), Some(2000));
            let mut now = 1010;
            while let Some(ms) = a.after(true, now) {
                now += ms;
            }
            assert!(now < 70_000, "no timer for ever");
            assert_eq!((a.after(false, now), a.after(true, now)), (None, Some(1000)));
        }

        /// It finds one pop-up, and fails at a later look.
        struct Fails(isize, AtomicBool);

        impl Sight for Fails {
            fn popups(&self) -> (Vec<isize>, Vec<u32>) {
                (vec![self.0], vec![std::process::id()])
            }
            fn bars(&self) -> Vec<BarNow> {
                Vec::new()
            }
            fn game(&self) -> bool {
                assert!(!self.1.load(Ordering::SeqCst), "on purpose");
                // Not before the pop-up has been counted as up.
                self.1.store(UP.load(Ordering::SeqCst), Ordering::SeqCst);
                false
            }
            fn full_screen(&self) -> Option<Rect> {
                None
            }
        }

        #[test]
        fn nobody_waits_for_a_follower_that_failed() {
            on_private_desktop("notify-fails", |all| {
                let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
                let w = popup(all, windows_own(main_screen().rect, 396, 200));
                show(w, true);
                let desktop = all.desktop;
                let failed = std::thread::spawn(move || {
                    assert!(unsafe { SetThreadDesktop(desktop as _) } != 0);
                    follow(&Fails(w, AtomicBool::new(false)), &Choice::default);
                })
                .join();
                assert!(failed.is_err());
                assert_eq!((UP.load(Ordering::SeqCst), THREAD.load(Ordering::SeqCst), followed().len()), (false, 0, 0));
            });
        }

        impl Choice {
            /// For a follower that is turned off at once.
            fn but_starts(self) -> Choice {
                Choice { on: true, ..self }
            }
        }

        /// A program that does not read its messages must hold up nothing.
        #[test]
        fn never_waits_for_a_stuck_program() {
            on_private_desktop("notify-stuck", |all| {
                let r = main_screen().rect;
                let w = all.window(APP, WS_POPUP, windows_own(r, 396, 200), SW_SHOWNA, false) as isize;
                let (mut f, start) = (Follower::default(), Instant::now());
                let sight = alone(vec![w], vec![bar_at(r, Edge::Right, 48, 0, 0)]);
                for n in 0..20 {
                    f.step(&sight, 1 + n * 40, Choice::default(), &[w]);
                }
                f.release();
                assert!(start.elapsed() < Duration::from_millis(300), "{:?}", start.elapsed());
            });
        }

        /// The real windows, looked at only: no pop-up is ever handed to the follower.
        struct OnlyLooks(Live, Arc<AtomicUsize>);
        impl Sight for OnlyLooks {
            fn popups(&self) -> (Vec<isize>, Vec<u32>) {
                self.1.fetch_add(1, Ordering::SeqCst);
                (Vec::new(), self.0.popups().1)
            }
            fn bars(&self) -> Vec<BarNow> {
                self.0.bars()
            }
            fn game(&self) -> bool {
                self.0.game()
            }
            fn full_screen(&self) -> Option<Rect> {
                self.0.full_screen()
            }
        }

        #[test]
        fn costs_next_to_nothing_at_rest() {
            use windows_sys::Win32::System::Threading::GetCurrentThread;
            use windows_sys::Win32::System::WindowsProgramming::QueryThreadCycleTime;
            let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
            let cycles = || {
                let mut c = 0u64;
                unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut c) };
                c
            };
            let (from, start) = (cycles(), Instant::now());
            while start.elapsed() < Duration::from_millis(200) {}
            let busy = (cycles() - from) as f64 / 0.2;

            let looks = Arc::new(AtomicUsize::new(0));
            let end = Arc::new(AtomicBool::new(false));
            let stop = end.clone();
            let timer = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(5));
                stop.store(true, Ordering::SeqCst);
                poke();
            });
            let from = cycles();
            follow(&OnlyLooks(Live::default(), looks.clone()), &|| Choice { on: !end.load(Ordering::SeqCst), ..Choice::default() });
            let share = (cycles() - from) as f64 / 5.0 / busy * 100.0;
            timer.join().unwrap();
            println!("at rest: {share:.4}% of one core, {} looks in 5 s, the first included", looks.load(Ordering::SeqCst));
            assert!(share < 1.0);

            let live = Live::default();
            live.popups();
            let from = cycles();
            (0..100).for_each(|_| {
                live.popups();
                live.bars();
                live.screens();
                live.game();
                live.full_screen();
            });
            println!("one look with a pop-up up: {:.3} ms", (cycles() - from) as f64 / 100.0 / busy * 1000.0);
        }

        /// Looks only.
        #[test]
        fn finds_the_real_popup_and_nothing_else() {
            let live = Live::default();
            let (found, hosts) = live.popups();
            println!("processes {hosts:?}");
            for w in &found {
                println!("{w:#x} {:?} band {:?} {:?} cloaked {}", title(*w as HWND), band(*w as HWND), rect_of(*w), cloaked(*w));
                assert_eq!(band(*w as HWND), Some(4));
            }
            assert!(found.len() <= 3);
        }
    }
}

#[cfg(all(test, windows))]
pub(crate) use os::tests as followers;

#[cfg(test)]
mod tests {
    use super::*;

    const EDGES: [Edge; 4] = [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom];
    const SPOTS: [Spot; 7] = [Spot::Auto, Spot::TopLeft, Spot::Top, Spot::TopRight, Spot::BottomLeft, Spot::Bottom, Spot::BottomRight];

    pub(super) fn screen(rect: Rect, scale: f32) -> Screen {
        Screen { rect, work: rect, primary: rect.0 == 0 && rect.1 == 0, scale }
    }

    /// A taskbar `gap` from its edge and `out` of its way out of view.
    pub(super) fn bar_at(s: Rect, edge: Edge, thick: i32, gap: i32, out: i32) -> BarNow {
        let near = gap - out;
        let rect = match edge {
            Edge::Left => (s.0 + near, s.1, s.0 + near + thick, s.3),
            Edge::Right => (s.2 - near - thick, s.1, s.2 - near, s.3),
            Edge::Top => (s.0, s.1 + near, s.2, s.1 + near + thick),
            Edge::Bottom => (s.0, s.3 - near - thick, s.2, s.3 - near),
        };
        BarNow { window: 1, monitor: s, edge, rect: Some(rect) }
    }

    fn overlaps(a: Rect, b: Rect) -> bool {
        a.0 < b.2 && b.0 < a.2 && a.1 < b.3 && b.1 < a.3
    }

    fn at(p: (i32, i32), size: (i32, i32)) -> Rect {
        (p.0, p.1, p.0 + size.0, p.1 + size.1)
    }

    /// The space between the pop-up and the screen's or the taskbar's side of its corner.
    fn margins(r: Rect, c: Corner, s: Rect, b: &BarNow) -> (i32, i32) {
        let bar = b.rect.unwrap();
        let (l, t) = (if b.edge == Edge::Left { bar.2.max(s.0) } else { s.0 }, if b.edge == Edge::Top { bar.3.max(s.1) } else { s.1 });
        let (rt, bt) = (if b.edge == Edge::Right { bar.0.min(s.2) } else { s.2 }, if b.edge == Edge::Bottom { bar.1.min(s.3) } else { s.3 });
        (if c.0 == At::Start { r.0 - l } else { rt - r.2 }, if c.1 == At::Start { r.1 - t } else { bt - r.3 })
    }

    #[test]
    fn never_over_the_taskbar_at_any_point_of_a_slide() {
        // A main screen, one to the left and higher, one below, a small one and an upright one.
        let screens = [(0, 0, 2560, 1440), (-3840, -500, 0, 1660), (0, 1440, 1920, 2520), (2560, 100, 3584, 868), (-1080, 0, 0, 1920)];
        let mut tried = 0;
        for rect in screens {
            for scale in [1.0, 1.25, 1.5, 2.0, 3.0] {
                let s = screen(rect, scale);
                let px = |v: i32| (v as f32 * scale).round() as i32;
                for edge in EDGES {
                    for thick in [31, 48, 72, 200, 400].map(px) {
                        for gap in [0, 8, 40].map(px) {
                            for spot in SPOTS {
                                for h in [80, 152, 400, 1100].map(px) {
                                    for pad in [0, 12, 60] {
                                        let (size, corner) = ((px(396).min(rect.2 - rect.0), h), corner(spot).unwrap_or((At::End, At::End)));
                                        let mut last = None;
                                        let whole = thick + gap;
                                        for out in (0..=whole).step_by((whole as usize / 9).max(1)).chain([whole]) {
                                            let bar = bar_at(rect, edge, thick, gap, out);
                                            // Explorer may or may not have its strip.
                                            let kept = Screen { work: free(&s, &[bar_at(rect, edge, thick, gap, 0)]).0, ..s };
                                            let p = place(size, 0, corner, &s, &[bar], pad);
                                            assert_eq!(p, place(size, 0, corner, &kept, &[bar], pad));
                                            let r = at(p, size);
                                            let bar_rect = bar.rect.unwrap();
                                            assert!(!overlaps(r, bar_rect), "{spot:?} {edge:?} {thick} {gap} {out} {size:?} on {rect:?}: {r:?}");
                                            let (f, _) = free(&s, &[bar]);
                                            let want = px(pad as i32);
                                            let m = margins(r, corner, rect, &bar);
                                            if corner.0 != At::Middle && f.2 - f.0 >= size.0 + 2 * want {
                                                assert_eq!(m.0, want);
                                            }
                                            if f.3 - f.1 >= size.1 + 2 * want {
                                                assert_eq!(m.1, want);
                                            }
                                            // It keeps step: never further than the taskbar moved.
                                            if let Some((was, o)) = last.replace((p, out)) {
                                                let step = (p.0 - was.0).abs().max((p.1 - was.1).abs());
                                                assert!(step <= out - o, "{step} for {}", out - o);
                                            }
                                            tried += 1;
                                        }
                                        // Gone is the same as just past the edge.
                                        let gone = BarNow { rect: None, ..bar_at(rect, edge, thick, gap, 0) };
                                        assert_eq!(Some(place(size, 0, corner, &s, &[gone], pad)), last.map(|l| l.0));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        println!("{tried} places");
    }

    #[test]
    fn on_this_kind_of_pc() {
        let s = screen((0, 0, 2560, 1440), 1.0);
        let shown = bar_at(s.rect, Edge::Right, 48, 0, 0);
        let hidden = BarNow { rect: None, ..shown };
        let top_right = corner(Spot::TopRight).unwrap();
        assert_eq!(place((396, 152), 0, top_right, &s, &[shown], 12), (2560 - 48 - 12 - 396, 12));
        assert_eq!(place((396, 152), 0, top_right, &s, &[hidden], 12), (2560 - 12 - 396, 12));
        // The middle stays in the middle unless something is in the way.
        assert_eq!(place((400, 100), 0, (At::Middle, At::Start), &s, &[shown], 12), (1080, 12));
    }

    #[test]
    fn keeps_clear_of_the_dock_where_it_would_cover_it() {
        let s = screen((0, 0, 2560, 1440), 1.0);
        let corner = corner(Spot::BottomRight).unwrap();
        let part = |top, bottom| BarNow { window: top as isize, monitor: s.rect, edge: Edge::Right, rect: Some((2484, top, 2560, bottom)) };
        let (apps, tray) = (part(500, 940), part(1240, 1440));
        let at = |dock: &[BarNow]| place_clear((396, 152), 0, corner, &s, &[], dock, 12);
        let free = (2560 - 12 - 396, 1440 - 12 - 152);
        assert_eq!((at(&[]), at(&[apps])), (free, free), "a group further along is not in the way");
        assert_eq!(at(&[apps, tray]), (2484 - 12 - 396, free.1));
        // With Windows' own taskbar on another edge in view as well.
        let below = bar_at(s.rect, Edge::Bottom, 48, 0, 0);
        assert_eq!(place_clear((396, 152), 0, corner, &s, &[below], &[tray], 12), (2484 - 12 - 396, 1440 - 48 - 12 - 152));
        assert_eq!(place_clear((396, 152), 0, corner, &s, &[], &[BarNow { monitor: (2560, 0, 5120, 1440), ..tray }], 12), free);
    }

    #[test]
    fn the_taskbar_of_another_screen_does_not_matter() {
        let (a, b) = (screen((0, 0, 2560, 1440), 1.0), screen((2560, 0, 5120, 1440), 1.5));
        let bars = [bar_at(b.rect, Edge::Left, 90, 0, 0), bar_at(a.rect, Edge::Bottom, 48, 0, 0)];
        assert_eq!(place((396, 200), 0, (At::End, At::End), &a, &bars, 12), (2560 - 12 - 396, 1440 - 48 - 12 - 200));
        assert_eq!(place((594, 300), 0, (At::Start, At::End), &b, &bars, 12), (2560 + 90 + 18, 1440 - 18 - 300));
    }

    #[test]
    fn other_toolbars_keep_their_room() {
        let s = Screen { work: (0, 40, 2512, 1440), ..screen((0, 0, 2560, 1440), 1.0) };
        let hidden = BarNow { rect: None, ..bar_at(s.rect, Edge::Right, 48, 0, 0) };
        assert_eq!(place((396, 200), 0, (At::End, At::Start), &s, &[hidden], 12), (2560 - 12 - 396, 52));
    }

    #[test]
    fn one_too_tall_hangs_over_the_other_side() {
        let s = screen((0, 0, 1024, 768), 1.0);
        for (edge, y) in [(Edge::Bottom, 768 - 100 - 900), (Edge::Top, 100)] {
            for down in [At::Start, At::End] {
                assert_eq!(place((396, 900), 0, (At::End, down), &s, &[bar_at(s.rect, edge, 100, 0, 0)], 12).1, y);
            }
        }
        // With a taskbar at the side the chosen corner stays in sight.
        let side = [bar_at(s.rect, Edge::Right, 48, 0, 0)];
        assert_eq!(place((396, 900), 0, (At::End, At::Start), &s, &side, 12).1, 0);
        assert_eq!(place((396, 900), 0, (At::End, At::End), &s, &side, 12).1, -132);
    }

    #[test]
    fn learns_the_corner_windows_uses() {
        let s = (0, 0, 2560, 1440);
        assert_eq!(corner_of((2164, 1200, 2560, 1440), s), (At::End, At::End));
        assert_eq!(corner_of((2164, 0, 2560, 200), s), (At::End, At::Start));
        assert_eq!(corner_of((0, 1000, 396, 1392), s), (At::Start, At::End));
        assert_eq!(corner_of((1082, 0, 1478, 200), s), (At::Middle, At::Start));
        let screens = [screen((2560, 0, 5120, 1440), 1.0), screen(s, 1.0)];
        assert_eq!(screen_of((2164, 1440, 2560, 1440), &screens).unwrap().rect, s, "without a height, at the very edge");
        assert_eq!(screen_of((3000, 1200, 3396, 1440), &screens).unwrap().rect.0, 2560);
    }

    #[test]
    fn only_the_popup_itself() {
        let host = r"C:\Windows\SystemApps\ShellExperienceHost_cw5n1h2txyewy\ShellExperienceHost.exe";
        assert!(is_popup(CLASS, host, Some(4), "New notification"));
        assert!(is_popup(CLASS, host, Some(4), "Neue Benachrichtigung"));
        assert!(!is_popup(CLASS, host, Some(6), "Jump List for Ace Rig"));
        assert!(!is_popup(CLASS, host, Some(6), "New notification"));
        assert!(!is_popup(CLASS, host, Some(12), "Windows Shell Experience Host"));
        assert!(!is_popup(CLASS, host, None, "Neue Benachrichtigung"), "not sure, so left alone");
        assert!(is_popup(CLASS, host, None, "New notification"));
        for other in [r"C:\Windows\SystemApps\x\StartMenuExperienceHost.exe", r"C:\Windows\SystemApps\x\SearchHost.exe", r"C:\Windows\explorer.exe", ""] {
            assert!(!is_popup(CLASS, other, Some(4), "New notification"));
        }
        assert!(!is_popup("XamlExplorerHostIslandWindow", host, Some(4), "New notification"));
    }

    #[test]
    fn settings_default_to_on_and_survive_nonsense() {
        let old: crate::Settings = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
        assert_eq!(old.notifications, Choice { on: true, spot: Spot::Auto, padding: 12 });
        let s: crate::Settings = serde_json::from_str(r#"{"theme":"dark","notifications":{"on":false,"spot":"top-right","padding":900}}"#).unwrap();
        assert_eq!(s.notifications, Choice { on: false, spot: Spot::TopRight, padding: 60 });
        let bad: crate::Settings = serde_json::from_str(r#"{"theme":"dark","notifications":{"spot":"nowhere"}}"#).unwrap();
        assert_eq!((bad.notifications, bad.theme.as_str()), (Choice::default(), "dark"));
        let again: Choice = serde_json::from_str(&serde_json::to_string(&s.notifications).unwrap()).unwrap();
        assert_eq!(again, s.notifications);
    }

    #[test]
    fn a_change_changes_only_what_it_names() {
        let parse = |t: &str| serde_json::from_str::<Change>(t).unwrap();
        let c = Choice::default().changed(&parse(r#"{"spot":"top","padding":-5}"#));
        assert_eq!(c, Choice { on: true, spot: Spot::Top, padding: 0 });
        assert_eq!(c.changed(&parse(r#"{"on":false}"#)), Choice { on: false, ..c });
        assert_eq!(c.changed(&parse(r#"{"reset":true}"#)), Choice::default());
        assert!(serde_json::from_str::<Change>(r#"{"colour":1}"#).is_err());
    }
}

#[cfg(not(windows))]
mod os {
    use super::*;

    #[derive(Default)]
    pub struct Live;
    pub fn poke() {}
    pub fn in_the_way(_r: Rect) -> bool {
        false
    }
    pub fn follow(_sight: &Live, _choice: &dyn Fn() -> Choice) {}
    pub fn show(_owner: isize, _title: &str, _text: &str) -> Result<(), String> {
        Err("Notifications can only be placed on Windows.".into())
    }
}
