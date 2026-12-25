//! Other programs' notification area icons for our own dock, and the state of network, sound,
//! battery and input language.
//!
//! Only reads what Windows' own tray holds: nothing here stands between programs and Explorer,
//! so nothing of theirs can be lost when Ace Rig stops. What that cannot do is answered with
//! `Outcome::ShowWindowsTray`. Why, and what was compared: docs/DOCK-TRAY.md.

use crate::taskbar::Rect;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

// ---------- what the dock uses ----------

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    /// On Windows' taskbar itself.
    Shown,
    /// Behind the arrow, among the hidden icons.
    Hidden,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Balloon {
    pub title: String,
    pub text: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct TrayIcon {
    /// Stays the same while the icon lives, and between runs unless `program` is empty or the
    /// program shows the same icon twice.
    pub id: String,
    /// Full path of the program. Empty when it is not known.
    pub program: String,
    pub tooltip: String,
    /// A PNG. It is the last one Windows saved, so an icon that changes may look different on
    /// the taskbar. None: draw the program's own icon.
    #[serde(skip)]
    pub picture: Option<Arc<Vec<u8>>>,
    pub place: Place,
    /// Always None from `TrayReader`: Windows shows balloons as its own notifications.
    pub balloon: Option<Balloon>,
    /// Whether a left click works from the dock right now, without Windows' own tray.
    pub clickable: bool,
    /// The same for the menu.
    pub has_menu: bool,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Health {
    /// Not read yet.
    Starting,
    Good,
    /// Icons are known, but not their live names, and they cannot be clicked from here.
    NoNames,
    /// Explorer does not answer. The icons are the last ones known.
    NotAnswering,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum TrayChange {
    Added(TrayIcon),
    Changed(TrayIcon),
    Removed(String),
    Health(Health),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayAction {
    LeftClick,
    RightClick,
    MiddleClick,
    DoubleClick,
    HoverStart,
    HoverEnd,
    /// Notches, away from the user is positive.
    Scroll(i32),
    /// Enter or Space on the icon.
    KeySelect,
    /// The menu key or Shift+F10 on the icon.
    KeyMenu,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome {
    /// Passed on. Whether the program did anything with it cannot be known.
    Sent,
    /// Only Windows' own tray can do this: bring its taskbar out and let the user click there.
    /// `at` is where the icon is, or the arrow that opens the hidden icons.
    ShowWindowsTray { at: Option<Rect>, hidden: bool },
    /// This source has no way to pass it on, and showing Windows' tray would not help.
    NotPossible,
}

/// Where the dock gets its icons. Calls may take up to a second or so, so not on the thread
/// that draws.
pub trait TraySource: Send + Sync {
    /// Every icon: those shown first, in Windows' order.
    fn icons(&self) -> Vec<TrayIcon>;
    fn health(&self) -> Health;
    /// Starts with an `Added` for every icon there is now and the health, so nothing can fall
    /// between `icons` and this. Dropping the receiver ends it.
    fn watch(&self) -> Receiver<TrayChange>;
    /// `at` is where on the screen a menu should open, in real pixels.
    fn act(&self, id: &str, action: TrayAction, at: (i32, i32)) -> Result<Outcome, String>;
    /// Opens Windows' own list of hidden icons.
    fn open_hidden(&self) -> Result<Outcome, String>;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    /// Ask Windows for an icon's menu instead of showing its tray. Off until it has been seen
    /// to open the program's menu rather than the taskbar's own.
    pub menus: bool,
}

// ---------- reading ----------

/// How Windows tells one icon from another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Who {
    Guid(u128),
    /// Together with a window.
    Number(u32),
}

/// An icon Windows remembers, whether or not it is there now.
#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub key: String,
    pub who: Who,
    pub program: String,
    pub tooltip: String,
    pub picture: Option<Arc<Vec<u8>>>,
    pub promoted: bool,
}

/// An icon as the taskbar names it.
#[derive(Clone, Debug, PartialEq)]
pub struct Named {
    pub name: String,
    pub rect: Rect,
}

/// Which of the taskbar's buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Icon,
    /// The arrow that opens the hidden icons.
    Arrow,
}

/// Windows as this module sees it. Tests replace it.
pub trait Look: Send + Sync {
    fn answers(&self) -> bool;
    fn saved(&self) -> Vec<Saved>;
    /// Every window that could own an icon, with its process.
    fn windows(&self) -> Vec<(isize, u32)>;
    fn program(&self, pid: u32) -> Option<String>;
    /// Where the icon is. None when there is no such icon now. A hidden one is at the arrow.
    fn rect(&self, window: isize, who: Who) -> Option<Rect>;
    /// None when the taskbar cannot be read.
    fn named(&self) -> Option<Vec<Named>>;
    /// Both answer false when no such button is at `at`.
    fn press(&self, at: Rect, what: Button) -> Result<bool, String>;
    fn menu(&self, at: Rect) -> Result<bool, String>;
}

const LOOK: Duration = Duration::from_secs(2);
/// Everything is asked again this often. In between only new windows are asked about, as each
/// question is a message to Explorer.
const FULL_MS: u64 = 30_000;
/// The same when the taskbar shows an icon we cannot place.
const EARLY_MS: u64 = 5_000;

struct Found {
    id: String,
    saved: Saved,
    window: isize,
    rect: Rect,
}

#[derive(Default)]
struct Reader {
    saved: Vec<Saved>,
    found: Vec<Found>,
    /// Windows already asked about.
    seen: HashSet<isize>,
    programs: HashMap<u32, String>,
    tooltips: HashMap<String, String>,
    last_full: Option<u64>,
    stranger: bool,
}

struct Pass {
    icons: Vec<TrayIcon>,
    targets: HashMap<String, (isize, Who)>,
    health: Health,
}

fn centre_in(a: Rect, b: Rect) -> bool {
    let (x, y) = ((a.0 + a.2) / 2, (a.1 + a.3) / 2);
    x >= b.0 && x < b.2 && y >= b.1 && y < b.3
}

/// The taskbar puts the window's title before the tooltip, which often starts with the same
/// words: "Memory Memory: 25 of 32 GB".
fn tidy(name: &str) -> String {
    let name = name.replace("\r\n", "\n");
    let name = name.trim();
    for (i, _) in name.char_indices().filter(|(_, c)| c.is_whitespace()) {
        let (first, rest) = (&name[..i], name[i..].trim_start());
        if let Some(after) = rest.strip_prefix(first) {
            if !after.starts_with(char::is_alphanumeric) {
                return rest.to_string();
            }
        }
    }
    name.to_string()
}

fn file_stem(program: &str) -> String {
    let file = program.rsplit('\\').next().unwrap_or(program);
    file.rsplit_once('.').map_or(file, |f| f.0).to_string()
}

impl Reader {
    /// None when Explorer is not answering: then nothing is known, least of all that icons
    /// are gone.
    fn pass(&mut self, look: &dyn Look, now: u64, options: Options) -> Option<Pass> {
        if !look.answers() {
            return None;
        }
        let due = |every: u64| self.last_full.is_none_or(|t| now.saturating_sub(t) >= every);
        if due(FULL_MS) || (self.stranger && due(EARLY_MS)) {
            self.saved = look.saved();
            self.seen.clear();
            self.last_full = Some(now);
        }
        let windows = look.windows();
        let alive: HashSet<u32> = windows.iter().map(|w| w.1).collect();
        self.programs.retain(|pid, _| alive.contains(pid));
        for pid in alive {
            self.programs.entry(pid).or_insert_with(|| look.program(pid).unwrap_or_default().to_lowercase());
        }

        let rects: Vec<Option<Rect>> = self.found.iter().map(|f| look.rect(f.window, f.saved.who)).collect();
        // Explorer may have stopped answering halfway.
        if rects.contains(&None) && !look.answers() {
            return None;
        }
        for (f, r) in self.found.iter_mut().zip(&rects) {
            f.rect = r.unwrap_or(f.rect);
        }
        let mut there = rects.iter();
        self.found.retain(|_| there.next().is_some_and(|r| r.is_some()));

        let mut fresh: HashMap<&str, Vec<isize>> = HashMap::new();
        for (w, pid) in windows.iter().filter(|w| !self.seen.contains(&w.0)) {
            fresh.entry(self.programs[pid].as_str()).or_default().push(*w);
        }
        for s in &self.saved {
            let Some(own) = fresh.get(s.program.to_lowercase().as_str()) else { continue };
            // A GUID needs no window.
            let ask = if matches!(s.who, Who::Guid(_)) { &[0][..] } else { &own[..] };
            for window in ask {
                if self.found.iter().any(|f| f.window == *window && f.saved.who == s.who) {
                    continue;
                }
                if let Some(rect) = look.rect(*window, s.who) {
                    let mut id = s.key.clone();
                    let mut n = 1;
                    while self.found.iter().any(|f| f.id == id) {
                        n += 1;
                        id = format!("{}#{n}", s.key);
                    }
                    self.found.push(Found { id, saved: s.clone(), window: *window, rect });
                }
            }
        }
        self.seen = windows.iter().map(|w| w.0).collect();

        let named = look.named().filter(|n| !n.is_empty());
        let health = if named.is_some() || self.found.is_empty() { Health::Good } else { Health::NoNames };
        let readable = named.is_some();
        let named = named.unwrap_or_default();
        let mut used = vec![false; named.len()];
        let mut icons: Vec<(bool, Rect, TrayIcon)> = Vec::new();
        for f in &self.found {
            let hit = (0..named.len()).find(|i| !used[*i] && centre_in(f.rect, named[*i].rect));
            if let Some(i) = hit {
                used[i] = true;
                self.tooltips.insert(f.id.clone(), tidy(&named[i].name));
            }
            let shown = if readable { hit.is_some() } else { f.saved.promoted };
            let known = self.tooltips.get(&f.id).cloned().filter(|t| !t.is_empty());
            let tooltip = known.unwrap_or_else(|| if f.saved.tooltip.is_empty() { file_stem(&f.saved.program) } else { f.saved.tooltip.clone() });
            let icon = TrayIcon {
                id: f.id.clone(),
                program: f.saved.program.clone(),
                tooltip,
                picture: f.saved.picture.clone(),
                place: if shown { Place::Shown } else { Place::Hidden },
                balloon: None,
                clickable: hit.is_some(),
                has_menu: hit.is_some() && options.menus,
            };
            icons.push((!shown, f.rect, icon));
        }
        // Shown by the taskbar, but we cannot tell whose: still better listed than missing.
        self.stranger = false;
        for (n, i) in (0..named.len()).filter(|i| !used[*i]).enumerate() {
            self.stranger = true;
            let icon = TrayIcon {
                id: format!("unknown-{}", n + 1),
                program: String::new(),
                tooltip: tidy(&named[i].name),
                picture: None,
                place: Place::Shown,
                balloon: None,
                clickable: false,
                has_menu: false,
            };
            icons.push((false, named[i].rect, icon));
        }
        icons.sort_by_key(|(hidden, r, _)| (*hidden, r.1, r.0));
        self.tooltips.retain(|id, _| self.found.iter().any(|f| f.id == *id));
        Some(Pass {
            icons: icons.into_iter().map(|i| i.2).collect(),
            targets: self.found.iter().map(|f| (f.id.clone(), (f.window, f.saved.who))).collect(),
            health,
        })
    }
}

fn differences(before: &[TrayIcon], after: &[TrayIcon]) -> Vec<TrayChange> {
    let gone = before.iter().filter(|b| !after.iter().any(|a| a.id == b.id)).map(|b| TrayChange::Removed(b.id.clone()));
    let rest = after.iter().filter_map(|a| match before.iter().find(|b| b.id == a.id) {
        None => Some(TrayChange::Added(a.clone())),
        Some(b) => (a != b).then(|| TrayChange::Changed(a.clone())),
    });
    gone.chain(rest).collect()
}

struct State {
    icons: Vec<TrayIcon>,
    targets: HashMap<String, (isize, Who)>,
    health: Health,
    listeners: Vec<Sender<TrayChange>>,
}

impl State {
    fn take(&mut self, pass: Option<Pass>) {
        let mut news = Vec::new();
        let health = pass.as_ref().map_or(Health::NotAnswering, |p| p.health);
        if let Some(p) = pass {
            news = differences(&self.icons, &p.icons);
            (self.icons, self.targets) = (p.icons, p.targets);
        }
        if health != self.health {
            self.health = health;
            news.push(TrayChange::Health(health));
        }
        self.listeners.retain(|l| news.iter().all(|n| l.send(n.clone()).is_ok()));
    }
}

/// Reads Windows' own tray every two seconds until dropped.
pub struct TrayReader {
    look: Arc<dyn Look>,
    state: Arc<Mutex<State>>,
    options: Options,
    /// Asks for a look right away. Closing it ends the thread.
    wake: Sender<()>,
}

fn held(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(|e| e.into_inner())
}

impl TrayReader {
    pub fn start(options: Options) -> Self {
        Self::with(Arc::new(os::Live), options)
    }

    fn with(look: Arc<dyn Look>, options: Options) -> Self {
        let state = Arc::new(Mutex::new(State { icons: Vec::new(), targets: HashMap::new(), health: Health::Starting, listeners: Vec::new() }));
        let (wake, woken) = channel::<()>();
        let (eyes, shared) = (look.clone(), state.clone());
        std::thread::spawn(move || {
            let (begun, mut reader) = (Instant::now(), Reader::default());
            loop {
                let pass = reader.pass(&*eyes, begun.elapsed().as_millis() as u64, options);
                held(&shared).take(pass);
                if let Err(RecvTimeoutError::Disconnected) = woken.recv_timeout(LOOK) {
                    return;
                }
            }
        });
        TrayReader { look, state, options, wake }
    }
}

impl TraySource for TrayReader {
    fn icons(&self) -> Vec<TrayIcon> {
        held(&self.state).icons.clone()
    }

    fn health(&self) -> Health {
        held(&self.state).health
    }

    fn watch(&self) -> Receiver<TrayChange> {
        let (send, get) = channel();
        let mut state = held(&self.state);
        for i in &state.icons {
            let _ = send.send(TrayChange::Added(i.clone()));
        }
        let _ = send.send(TrayChange::Health(state.health));
        state.listeners.push(send);
        get
    }

    /// `at` cannot be passed on here: programs open their menus at the pointer or at the icon's
    /// place on Windows' own taskbar.
    fn act(&self, id: &str, action: TrayAction, _at: (i32, i32)) -> Result<Outcome, String> {
        let target = {
            let state = held(&self.state);
            if !state.icons.iter().any(|i| i.id == id) {
                return Err("That icon is no longer there.".into());
            }
            state.targets.get(id).copied()
        };
        if matches!(action, TrayAction::HoverStart | TrayAction::HoverEnd | TrayAction::Scroll(_)) {
            return Ok(Outcome::NotPossible);
        }
        let Some((window, who)) = target else { return Ok(Outcome::ShowWindowsTray { at: None, hidden: false }) };
        if !self.look.answers() {
            return Err("Windows' taskbar is not answering right now.".into());
        }
        // Icons move, so never by where it was.
        let Some(rect) = self.look.rect(window, who) else {
            let _ = self.wake.send(());
            return Err("That icon is no longer there.".into());
        };
        let sent = match action {
            TrayAction::LeftClick | TrayAction::KeySelect => self.look.press(rect, Button::Icon)?,
            TrayAction::RightClick | TrayAction::KeyMenu if self.options.menus => self.look.menu(rect)?,
            _ => false,
        };
        let _ = self.wake.send(());
        if sent {
            return Ok(Outcome::Sent);
        }
        let hidden = held(&self.state).icons.iter().any(|i| i.id == id && i.place == Place::Hidden);
        Ok(Outcome::ShowWindowsTray { at: Some(rect), hidden })
    }

    fn open_hidden(&self) -> Result<Outcome, String> {
        // Windows says a hidden icon is where the arrow is, in any language.
        let hidden = {
            let state = held(&self.state);
            let one = state.icons.iter().find(|i| i.place == Place::Hidden).and_then(|i| state.targets.get(&i.id));
            one.copied()
        };
        let Some((window, who)) = hidden else { return Err("There are no hidden icons.".into()) };
        let at = if self.look.answers() { self.look.rect(window, who) } else { None };
        match at {
            Some(r) if self.look.press(r, Button::Arrow)? => Ok(Outcome::Sent),
            at => Ok(Outcome::ShowWindowsTray { at, hidden: true }),
        }
    }
}

// ---------- Windows' own part of the tray ----------

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Network {
    None,
    /// Connected, but not to the internet.
    Local,
    /// Behind a sign-in page.
    SignIn,
    Internet,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct SystemState {
    /// None for each that this PC does not have or Windows does not tell.
    pub network: Option<Network>,
    pub volume: Option<Volume>,
    pub battery: Option<Battery>,
    /// Of the window in front, such as "en-GB".
    pub input: Option<String>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Volume {
    pub percent: u8,
    pub muted: bool,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
    pub plugged_in: bool,
}

pub fn system_state() -> SystemState {
    os::system_state()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemPanel {
    QuickSettings,
    /// With the calendar.
    Notifications,
    NextInput,
    NetworkSettings,
    SoundSettings,
    BatterySettings,
    LanguageSettings,
    ClockSettings,
}

#[derive(Debug, PartialEq)]
enum Way {
    /// One of Windows' published shortcuts, held with the Windows key.
    WinKey(u16),
    Page(&'static str),
}

fn way(panel: SystemPanel) -> Way {
    match panel {
        SystemPanel::QuickSettings => Way::WinKey(b'A' as u16),
        SystemPanel::Notifications => Way::WinKey(b'N' as u16),
        SystemPanel::NextInput => Way::WinKey(b' ' as u16),
        SystemPanel::NetworkSettings => Way::Page("ms-settings:network-status"),
        SystemPanel::SoundSettings => Way::Page("ms-settings:sound"),
        SystemPanel::BatterySettings => Way::Page("ms-settings:powersleep"),
        SystemPanel::LanguageSettings => Way::Page("ms-settings:regionlanguage"),
        SystemPanel::ClockSettings => Way::Page("ms-settings:dateandtime"),
    }
}

pub fn open_system(panel: SystemPanel) -> Result<(), String> {
    match way(panel) {
        Way::WinKey(key) => os::win_key(key),
        Way::Page(uri) => os::open_page(uri),
    }
}

fn battery_of(line: u8, flag: u8, percent: u8) -> Option<Battery> {
    const CHARGING: u8 = 8;
    const NO_BATTERY: u8 = 128;
    // 255 is "unknown" for each.
    if flag == 255 || flag & NO_BATTERY != 0 || percent > 100 {
        return None;
    }
    Some(Battery { percent, charging: flag & CHARGING != 0, plugged_in: line == 1 })
}

/// "{6D809377-6AF0-444B-8957-A3773F02200E}" as a number.
fn guid(text: &str) -> Option<u128> {
    let inner = text.strip_prefix('{')?.strip_suffix('}')?;
    crate::win::is_guid(inner).then(|| u128::from_str_radix(&inner.replace('-', ""), 16).ok())?
}

#[cfg(windows)]
mod os {
    use super::*;
    use std::ptr::{null, null_mut};
    use windows::core::Interface;
    use windows::Win32::Foundation::HWND as ComWindow;
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{eMultimedia, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationElement, IUIAutomationElement3, IUIAutomationInvokePattern, TreeScope_Descendants, UIA_AutomationIdPropertyId, UIA_BoundingRectanglePropertyId, UIA_InvokePatternId, UIA_NamePropertyId,
    };
    use windows_sys::core::GUID;
    use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
    use windows_sys::Win32::Globalization::LCIDToLocaleName;
    use windows_sys::Win32::NetworkManagement::IpHelper::GetNetworkConnectivityHint;
    use windows_sys::Win32::Networking::WinSock::{NetworkConnectivityLevelHintConstrainedInternetAccess, NetworkConnectivityLevelHintInternetAccess, NetworkConnectivityLevelHintLocalAccess, NetworkConnectivityLevelHintNone, NL_NETWORK_CONNECTIVITY_HINT};
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};
    use windows_sys::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetKeyboardLayout, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT};
    use windows_sys::Win32::UI::Shell::{SHGetKnownFolderPath, ShellExecuteW, Shell_NotifyIconGetRect, NOTIFYICONIDENTIFIER};
    use windows_sys::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, EnumWindows, FindWindowExW, GetForegroundWindow, GetWindowThreadProcessId, ASFW_ANY, HWND_MESSAGE, SW_SHOWNORMAL};

    const SAVED: &str = r"Control Panel\NotifyIconSettings";
    /// What the taskbar calls its buttons, the same in every language.
    const ICON: &str = "NotifyItemIcon";
    const ARROW: &str = "SystemTrayIcon";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Real pixels on every monitor for as long as this lives, as the taskbar reports them.
    struct RealPixels(DPI_AWARENESS_CONTEXT);

    impl RealPixels {
        fn new() -> Self {
            RealPixels(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
        }
    }

    impl Drop for RealPixels {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { SetThreadDpiAwarenessContext(self.0) };
            }
        }
    }

    struct Com(bool);

    impl Com {
        fn new() -> Self {
            Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
        }
    }

    impl Drop for Com {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    fn pid_of(w: HWND) -> u32 {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(w, &mut pid) };
        pid
    }

    fn program_of(pid: u32) -> Option<String> {
        unsafe {
            let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if p.is_null() {
                return None;
            }
            let (mut buf, mut len) = ([0u16; 1024], 1024u32);
            let ok = QueryFullProcessImageNameW(p, 0, buf.as_mut_ptr(), &mut len) != 0;
            CloseHandle(p);
            ok.then(|| String::from_utf16_lossy(&buf[..len as usize]))
        }
    }

    fn known_folder(id: u128) -> Option<String> {
        let mut out = null_mut();
        unsafe {
            let ok = SHGetKnownFolderPath(&GUID::from_u128(id), 0, null_mut(), &mut out) >= 0;
            let mut len = 0;
            while ok && *out.add(len) != 0 {
                len += 1;
            }
            let path = ok.then(|| String::from_utf16_lossy(std::slice::from_raw_parts(out, len)));
            CoTaskMemFree(Some(out as *const _));
            path
        }
    }

    /// Windows saves "{a folder's GUID}\rest" for programs in its own folders.
    fn full_path(saved: &str) -> String {
        let parts = saved.split_once('\\').and_then(|(folder, rest)| Some((known_folder(guid(folder)?)?, rest)));
        parts.map_or_else(|| saved.to_string(), |(folder, rest)| format!("{folder}\\{rest}"))
    }

    /// Explorer's taskbar, not another program's window of the same class.
    fn taskbar() -> Option<HWND> {
        let class = wide("Shell_TrayWnd");
        let mut w = null_mut();
        loop {
            w = unsafe { FindWindowExW(null_mut(), w, class.as_ptr(), null()) };
            if w.is_null() {
                return None;
            }
            if program_of(pid_of(w)).is_some_and(|p| p.to_lowercase().ends_with("\\explorer.exe")) {
                return Some(w);
            }
        }
    }

    /// Every button on the taskbar with its name, id and place, asked for in one go.
    fn buttons<T>(f: impl FnOnce(Vec<(IUIAutomationElement, String, Rect)>) -> windows::core::Result<T>) -> Result<T, String> {
        let bar = taskbar().ok_or("Windows' taskbar is not there.")?;
        let _px = RealPixels::new();
        let _com = Com::new();
        let run = || unsafe {
            let ui: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            if let Ok(ui) = ui.cast::<IUIAutomation2>() {
                ui.SetConnectionTimeout(500)?;
                ui.SetTransactionTimeout(1000)?;
            }
            let ask = ui.CreateCacheRequest()?;
            for p in [UIA_NamePropertyId, UIA_AutomationIdPropertyId, UIA_BoundingRectanglePropertyId] {
                ask.AddProperty(p)?;
            }
            let all = ui.ElementFromHandle(ComWindow(bar))?.FindAllBuildCache(TreeScope_Descendants, &ui.CreateTrueCondition()?, &ask)?;
            let mut out = Vec::new();
            for i in 0..all.Length()? {
                let e = all.GetElement(i)?;
                let (id, r) = (e.CachedAutomationId()?.to_string(), e.CachedBoundingRectangle()?);
                if (id == ICON || id == ARROW) && r.right > r.left && r.bottom > r.top {
                    out.push((e, id, (r.left, r.top, r.right, r.bottom)));
                }
            }
            f(out)
        };
        run().map_err(|e: windows::core::Error| format!("Windows' taskbar did not answer: {}", e.message()))
    }

    fn with_button(at: Rect, id: &str, f: impl FnOnce(&IUIAutomationElement) -> windows::core::Result<()>) -> Result<bool, String> {
        buttons(|all| {
            let Some((e, ..)) = all.iter().find(|b| b.1 == id && centre_in(at, b.2)) else { return Ok(false) };
            // The user just clicked in our window, so the program may come to the front.
            unsafe { AllowSetForegroundWindow(ASFW_ANY) };
            f(e).map(|_| true)
        })
    }

    pub struct Live;

    impl Look for Live {
        fn answers(&self) -> bool {
            crate::taskbar::answers()
        }

        fn saved(&self) -> Vec<Saved> {
            let Ok(root) = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER).open_subkey(SAVED) else { return Vec::new() };
            let one = |key: String| {
                let k = root.open_subkey(&key).ok()?;
                let who = match k.get_value::<String, _>("IconGuid").ok().and_then(|g| guid(&g)) {
                    Some(g) => Who::Guid(g),
                    None => Who::Number(k.get_value("UID").ok()?),
                };
                let picture = k.get_raw_value("IconSnapshot").ok().map(|v| v.bytes.to_vec());
                Some(Saved {
                    who,
                    program: full_path(&k.get_value::<String, _>("ExecutablePath").ok()?),
                    tooltip: k.get_value("InitialTooltip").unwrap_or_default(),
                    picture: picture.filter(|p| p.starts_with(b"\x89PNG")).map(Arc::new),
                    promoted: k.get_value::<u32, _>("IsPromoted").is_ok_and(|p| p != 0),
                    key,
                })
            };
            root.enum_keys().flatten().filter_map(one).collect()
        }

        fn windows(&self) -> Vec<(isize, u32)> {
            unsafe extern "system" fn each(w: HWND, out: LPARAM) -> i32 {
                (*(out as *mut Vec<(isize, u32)>)).push((w as isize, pid_of(w)));
                1
            }
            let mut all: Vec<(isize, u32)> = Vec::new();
            unsafe { EnumWindows(Some(each), &mut all as *mut _ as LPARAM) };
            // Many programs give their icon a window that only gets messages.
            let mut w = null_mut();
            loop {
                w = unsafe { FindWindowExW(HWND_MESSAGE, w, null(), null()) };
                if w.is_null() {
                    return all;
                }
                all.push((w as isize, pid_of(w)));
            }
        }

        fn program(&self, pid: u32) -> Option<String> {
            program_of(pid)
        }

        fn rect(&self, window: isize, who: Who) -> Option<Rect> {
            let _px = RealPixels::new();
            let mut ask: NOTIFYICONIDENTIFIER = unsafe { std::mem::zeroed() };
            ask.cbSize = std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32;
            match who {
                Who::Guid(g) => ask.guidItem = GUID::from_u128(g),
                Who::Number(n) => (ask.hWnd, ask.uID) = (window as HWND, n),
            }
            let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            (unsafe { Shell_NotifyIconGetRect(&ask, &mut r) } == 0).then_some((r.left, r.top, r.right, r.bottom))
        }

        fn named(&self) -> Option<Vec<Named>> {
            let read = buttons(|all| {
                let mut out = Vec::new();
                for (e, _, rect) in all.into_iter().filter(|b| b.1 == ICON) {
                    out.push(Named { name: unsafe { e.CachedName() }?.to_string(), rect });
                }
                Ok(out)
            });
            read.ok()
        }

        fn press(&self, at: Rect, what: Button) -> Result<bool, String> {
            let id = if what == Button::Icon { ICON } else { ARROW };
            with_button(at, id, |e| unsafe { e.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)?.Invoke() })
        }

        fn menu(&self, at: Rect) -> Result<bool, String> {
            with_button(at, ICON, |e| unsafe { e.cast::<IUIAutomationElement3>()?.ShowContextMenu() })
        }
    }

    fn network() -> Option<Network> {
        let mut hint: NL_NETWORK_CONNECTIVITY_HINT = unsafe { std::mem::zeroed() };
        if unsafe { GetNetworkConnectivityHint(&mut hint) } != 0 {
            return None;
        }
        let level = hint.ConnectivityLevel;
        if level == NetworkConnectivityLevelHintNone {
            Some(Network::None)
        } else if level == NetworkConnectivityLevelHintLocalAccess {
            Some(Network::Local)
        } else if level == NetworkConnectivityLevelHintConstrainedInternetAccess {
            Some(Network::SignIn)
        } else if level == NetworkConnectivityLevelHintInternetAccess {
            Some(Network::Internet)
        } else {
            None
        }
    }

    fn volume() -> Option<Volume> {
        let _com = Com::new();
        let read = || -> windows::core::Result<Volume> {
            unsafe {
                let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
                let v: IAudioEndpointVolume = all.GetDefaultAudioEndpoint(eRender, eMultimedia)?.Activate(CLSCTX_ALL, None)?;
                let percent = (v.GetMasterVolumeLevelScalar()? * 100.0).round() as u8;
                Ok(Volume { percent, muted: v.GetMute()?.as_bool() })
            }
        };
        read().ok()
    }

    fn battery() -> Option<Battery> {
        let mut s: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
        if unsafe { GetSystemPowerStatus(&mut s) } == 0 {
            return None;
        }
        battery_of(s.ACLineStatus, s.BatteryFlag, s.BatteryLifePercent)
    }

    fn input() -> Option<String> {
        unsafe {
            let thread = GetWindowThreadProcessId(GetForegroundWindow(), null_mut());
            let language = GetKeyboardLayout(thread) as usize as u32 & 0xffff;
            let mut buf = [0u16; 85];
            let n = LCIDToLocaleName(language, buf.as_mut_ptr(), buf.len() as i32, 0);
            // The length counts the closing zero.
            (n > 1).then(|| String::from_utf16_lossy(&buf[..n as usize - 1]))
        }
    }

    pub fn system_state() -> SystemState {
        SystemState { network: network(), volume: volume(), battery: battery(), input: input() }
    }

    pub fn open_page(uri: &str) -> Result<(), String> {
        let code = unsafe { ShellExecuteW(null_mut(), wide("open").as_ptr(), wide(uri).as_ptr(), null(), null(), SW_SHOWNORMAL) } as usize;
        if code > 32 {
            Ok(())
        } else {
            Err(format!("Windows did not open that page ({code})."))
        }
    }

    pub fn win_key(key: u16) -> Result<(), String> {
        // Held with another key it would be a different shortcut.
        if [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN].iter().any(|k| (unsafe { GetAsyncKeyState(*k as i32) }) < 0) {
            return Err("Let go of the keyboard first.".into());
        }
        let press = |vk: u16, flags: u32| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 } } };
        let keys = [press(VK_LWIN, 0), press(key, 0), press(key, KEYEVENTF_KEYUP), press(VK_LWIN, KEYEVENTF_KEYUP)];
        let sent = unsafe { SendInput(keys.len() as u32, keys.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
        if sent as usize == keys.len() {
            return Ok(());
        }
        // The Windows key must not stay down.
        unsafe { SendInput(1, &keys[3], std::mem::size_of::<INPUT>() as i32) };
        Err("Windows did not take the shortcut.".into())
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::taskbar::stand_ins::{on_private_desktop, APP};
        use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, WS_POPUP};

        #[test]
        fn finds_a_programs_hidden_window_and_its_path() {
            on_private_desktop("tray-owner", |all| {
                let w = all.window(APP, WS_POPUP, (0, 0, 10, 10), SW_HIDE, true);
                let me = std::process::id();
                assert!(Live.windows().contains(&(w as isize, me)));
                let own = std::env::current_exe().unwrap().to_string_lossy().to_lowercase();
                assert_eq!(Live.program(me).unwrap().to_lowercase(), own);
            });
        }

        #[test]
        fn saved_paths_are_made_whole() {
            let windir = std::env::var("WINDIR").unwrap().to_lowercase();
            assert_eq!(full_path(r"{F38BF404-1D43-42F2-9305-67DE0B28FC23}\explorer.exe").to_lowercase(), format!("{windir}\\explorer.exe"));
            assert_eq!(full_path(r"C:\Tools\a.exe"), r"C:\Tools\a.exe");
        }

        /// Reads the real tray and changes nothing: cargo test reads_the_real_tray -- --ignored --nocapture
        #[test]
        #[ignore = "looks at the real desktop"]
        fn reads_the_real_tray() {
            let begun = Instant::now();
            let mut reader = Reader::default();
            let pass = reader.pass(&Live, 0, Options::default()).expect("Explorer answers");
            println!("first look {:?}, {:?}", begun.elapsed(), pass.health);
            for i in &pass.icons {
                println!("{:?} {:?} {} | picture {}", i.place, i.tooltip, i.program, i.picture.as_ref().map_or(0, |p| p.len()));
            }
            let begun = Instant::now();
            reader.pass(&Live, 2_000, Options::default()).unwrap();
            println!("next look {:?}\n{:?}", begun.elapsed(), system_state());
            assert!(!pass.icons.is_empty());
        }
    }
}

#[cfg(not(windows))]
mod os {
    use super::*;

    pub struct Live;

    impl Look for Live {
        fn answers(&self) -> bool {
            false
        }
        fn saved(&self) -> Vec<Saved> {
            Vec::new()
        }
        fn windows(&self) -> Vec<(isize, u32)> {
            Vec::new()
        }
        fn program(&self, _: u32) -> Option<String> {
            None
        }
        fn rect(&self, _: isize, _: Who) -> Option<Rect> {
            None
        }
        fn named(&self) -> Option<Vec<Named>> {
            None
        }
        fn press(&self, _: Rect, _: Button) -> Result<bool, String> {
            Ok(false)
        }
        fn menu(&self, _: Rect) -> Result<bool, String> {
            Ok(false)
        }
    }

    pub fn system_state() -> SystemState {
        SystemState { network: None, volume: None, battery: None, input: None }
    }
    pub fn open_page(_: &str) -> Result<(), String> {
        Err("Only on Windows so far.".into())
    }
    pub fn win_key(_: u16) -> Result<(), String> {
        Err("Only on Windows so far.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ARROW: Rect = (0, 0, 40, 30);
    const FIRST: Rect = (0, 30, 40, 60);
    const SECOND: Rect = (0, 60, 40, 90);

    /// A tray as Windows would describe it.
    #[derive(Default)]
    struct Tray {
        hung: bool,
        /// Stops answering when an icon is asked about.
        hangs_on_asking: bool,
        saved: Vec<Saved>,
        windows: Vec<(isize, u32)>,
        icons: Vec<(isize, Who, Rect)>,
        named: Option<Vec<Named>>,
        asked: usize,
        done: Vec<String>,
    }

    #[derive(Default)]
    struct Fake(Mutex<Tray>);

    impl Fake {
        fn set(&self, f: impl FnOnce(&mut Tray)) {
            f(&mut self.0.lock().unwrap());
        }
    }

    impl Look for Fake {
        fn answers(&self) -> bool {
            !self.0.lock().unwrap().hung
        }
        fn saved(&self) -> Vec<Saved> {
            self.0.lock().unwrap().saved.clone()
        }
        fn windows(&self) -> Vec<(isize, u32)> {
            self.0.lock().unwrap().windows.clone()
        }
        fn program(&self, pid: u32) -> Option<String> {
            Some(format!("C:\\Apps\\P{pid}.exe"))
        }
        fn rect(&self, window: isize, who: Who) -> Option<Rect> {
            let mut t = self.0.lock().unwrap();
            t.asked += 1;
            if t.hangs_on_asking {
                t.hung = true;
                return None;
            }
            t.icons.iter().find(|i| i.1 == who && (matches!(who, Who::Guid(_)) || i.0 == window)).map(|i| i.2)
        }
        fn named(&self) -> Option<Vec<Named>> {
            self.0.lock().unwrap().named.clone()
        }
        fn press(&self, at: Rect, what: Button) -> Result<bool, String> {
            let mut t = self.0.lock().unwrap();
            let there = match what {
                Button::Arrow => at == ARROW,
                Button::Icon => t.named.iter().flatten().any(|n| n.rect == at),
            };
            if there {
                t.done.push(format!("{what:?} {}", at.1));
            }
            Ok(there)
        }
        fn menu(&self, at: Rect) -> Result<bool, String> {
            self.0.lock().unwrap().done.push(format!("menu {}", at.1));
            Ok(true)
        }
    }

    fn saved(key: &str, who: Who, pid: u32, promoted: bool) -> Saved {
        Saved { key: key.into(), who, program: format!("c:\\apps\\p{pid}.exe"), tooltip: String::new(), picture: None, promoted }
    }

    fn named(name: &str, rect: Rect) -> Named {
        Named { name: name.into(), rect }
    }

    /// One shown icon (window 10, program 1) and one hidden (GUID 7, program 2), and one that
    /// Windows remembers but whose program is not running.
    fn two() -> Fake {
        Fake(Mutex::new(Tray {
            saved: vec![saved("hid", Who::Guid(7), 2, false), saved("show", Who::Number(3), 1, true), saved("old", Who::Number(3), 9, true)],
            windows: vec![(10, 1), (11, 1), (20, 2)],
            icons: vec![(10, Who::Number(3), FIRST), (20, Who::Guid(7), ARROW)],
            named: Some(vec![named("Memory Memory: 5%", FIRST)]),
            ..Tray::default()
        }))
    }

    fn short(icons: &[TrayIcon]) -> Vec<(&str, &str, Place)> {
        icons.iter().map(|i| (i.id.as_str(), i.tooltip.as_str(), i.place)).collect()
    }

    fn look(r: &mut Reader, f: &Fake, now: u64) -> Pass {
        r.pass(f, now, Options::default()).unwrap()
    }

    #[test]
    fn names_are_said_once() {
        assert_eq!(tidy("Ace Rig Ace Rig\nProcessor: 33%"), "Ace Rig\nProcessor: 33%");
        assert_eq!(tidy("Processor Processor: 33%, WSL 0%"), "Processor: 33%, WSL 0%");
        assert_eq!(tidy("Claude: 1 request"), "Claude: 1 request");
        assert_eq!(tidy("Net Network"), "Net Network");
        assert_eq!(tidy("Discord"), "Discord");
        assert_eq!(tidy(" "), "");
    }

    #[test]
    fn lists_shown_and_hidden_icons() {
        let (tray, mut r) = (two(), Reader::default());
        let p = look(&mut r, &tray, 0);
        assert_eq!(short(&p.icons), [("show", "Memory: 5%", Place::Shown), ("hid", "p2", Place::Hidden)]);
        assert_eq!((p.icons[0].clickable, p.icons[1].clickable, p.health), (true, false, Health::Good));
    }

    #[test]
    fn asks_explorer_little_once_it_knows() {
        let (tray, mut r) = (two(), Reader::default());
        look(&mut r, &tray, 0);
        tray.set(|t| t.asked = 0);
        look(&mut r, &tray, 2_000);
        assert_eq!(tray.0.lock().unwrap().asked, 2, "one question for each icon there is");
        // A program that starts is found at the next look.
        tray.set(|t| {
            t.windows.push((90, 9));
            t.icons.push((90, Who::Number(3), ARROW));
        });
        assert_eq!(look(&mut r, &tray, 4_000).icons.len(), 3);
        // An icon added later by a window that was already there, at the next full look.
        tray.set(|t| t.icons.push((11, Who::Number(3), ARROW)));
        assert_eq!(look(&mut r, &tray, 6_000).icons.len(), 3);
        let p = look(&mut r, &tray, FULL_MS);
        assert!(p.icons.iter().any(|i| i.id == "show#2") && p.icons.len() == 4);
    }

    #[test]
    fn a_silent_explorer_loses_nothing() {
        let (tray, mut r) = (two(), Reader::default());
        look(&mut r, &tray, 0);
        tray.set(|t| t.hangs_on_asking = true);
        assert!(r.pass(&tray, 2_000, Options::default()).is_none(), "it went silent halfway");
        assert!(r.pass(&tray, 4_000, Options::default()).is_none());
        tray.set(|t| (t.hung, t.hangs_on_asking) = (false, false));
        assert_eq!(look(&mut r, &tray, 6_000).icons.len(), 2);
    }

    #[test]
    fn keeps_what_it_knows_when_the_taskbar_cannot_be_read() {
        for unreadable in [None, Some(Vec::new())] {
            let (tray, mut r) = (two(), Reader::default());
            look(&mut r, &tray, 0);
            tray.set(|t| t.named = unreadable);
            let p = look(&mut r, &tray, 2_000);
            assert_eq!(short(&p.icons), [("show", "Memory: 5%", Place::Shown), ("hid", "p2", Place::Hidden)]);
            assert_eq!((p.health, p.icons[0].clickable), (Health::NoNames, false));
        }
    }

    #[test]
    fn an_icon_nobody_claims_is_still_listed() {
        let (tray, mut r) = (two(), Reader::default());
        tray.set(|t| t.named.as_mut().unwrap().push(named("New", SECOND)));
        let p = look(&mut r, &tray, 0);
        assert_eq!(short(&p.icons)[1], ("unknown-1", "New", Place::Shown));
        // Once Windows has saved it, it is found without waiting for the next full look.
        tray.set(|t| {
            t.saved.push(saved("new", Who::Number(8), 1, true));
            t.icons.push((11, Who::Number(8), SECOND));
        });
        assert_eq!(short(&look(&mut r, &tray, EARLY_MS).icons)[1], ("new", "New", Place::Shown));
    }

    #[test]
    fn tells_what_changed() {
        let (tray, mut r) = (two(), Reader::default());
        let before = look(&mut r, &tray, 0).icons;
        assert!(differences(&before, &look(&mut r, &tray, 2_000).icons).is_empty());
        tray.set(|t| {
            t.icons.remove(1);
            t.named = Some(vec![named("Memory: 6%", FIRST)]);
        });
        let news = differences(&before, &look(&mut r, &tray, 4_000).icons);
        assert_eq!(news[0], TrayChange::Removed("hid".into()));
        assert!(matches!(&news[1], TrayChange::Changed(i) if i.tooltip == "Memory: 6%"));
        assert_eq!(news.len(), 2);
    }

    fn next(changes: &Receiver<TrayChange>) -> TrayChange {
        changes.recv_timeout(Duration::from_secs(5)).expect("no news came")
    }

    /// A reader that has looked once.
    fn started(tray: &Arc<Fake>, options: Options) -> TrayReader {
        let reader = TrayReader::with(tray.clone(), options);
        let changes = reader.watch();
        while next(&changes) != TrayChange::Health(Health::Good) {}
        reader
    }

    #[test]
    fn passes_on_only_what_it_can() {
        let tray = Arc::new(two());
        let reader = started(&tray, Options::default());
        // It moved since the last look: the click must go where it is now.
        tray.set(|t| {
            t.icons[0].2 = SECOND;
            t.named = Some(vec![named("Other", FIRST), named("Memory", SECOND)]);
        });
        let act = |id: &str, a| reader.act(id, a, (5, 5));
        assert_eq!(act("show", TrayAction::LeftClick), Ok(Outcome::Sent));
        assert_eq!(tray.0.lock().unwrap().done, ["Icon 60"]);
        for a in [TrayAction::RightClick, TrayAction::MiddleClick, TrayAction::DoubleClick, TrayAction::KeyMenu] {
            assert_eq!(act("show", a), Ok(Outcome::ShowWindowsTray { at: Some(SECOND), hidden: false }));
        }
        assert_eq!(act("hid", TrayAction::LeftClick), Ok(Outcome::ShowWindowsTray { at: Some(ARROW), hidden: true }));
        assert_eq!(act("show", TrayAction::Scroll(1)), Ok(Outcome::NotPossible));
        assert_eq!(tray.0.lock().unwrap().done.len(), 1, "the rest must press nothing");
        assert_eq!(reader.open_hidden(), Ok(Outcome::Sent));
        assert_eq!(tray.0.lock().unwrap().done[1], "Arrow 0");
        tray.set(|t| t.icons.clear());
        assert!(act("show", TrayAction::LeftClick).is_err() && act("nobody", TrayAction::LeftClick).is_err());
    }

    #[test]
    fn menus_are_asked_for_only_when_switched_on() {
        let tray = Arc::new(two());
        let reader = started(&tray, Options { menus: true });
        assert_eq!(reader.act("show", TrayAction::RightClick, (0, 0)), Ok(Outcome::Sent));
        assert_eq!(tray.0.lock().unwrap().done, ["menu 30"]);
    }

    #[test]
    fn watching_starts_with_everything() {
        let reader = started(&Arc::new(two()), Options::default());
        let changes = reader.watch();
        let first: Vec<_> = (0..3).map(|_| next(&changes)).collect();
        assert!(matches!(&first[..], [TrayChange::Added(_), TrayChange::Added(_), TrayChange::Health(Health::Good)]));
        drop(reader);
    }

    /// The promise to the owner's tray: this file only ever reads it.
    #[test]
    fn never_stands_in_for_windows_tray() {
        let text = include_str!("dock_tray.rs");
        let code = &text[..text.find("#[cfg(test)]\nmod tests {").or_else(|| text.find("#[cfg(test)]\r\nmod tests {")).unwrap()];
        for word in ["RegisterClass", "CreateWindow", "TaskbarCreated", "BROADCAST", "Shell_NotifyIconW", "WM_COPYDATA", "create_subkey", "set_value"] {
            assert!(!code.contains(word), "{word}");
        }
    }

    #[test]
    fn reads_guids_and_batteries() {
        assert_eq!(guid("{00000000-0000-0000-0000-0000000000ff}"), Some(255));
        assert_eq!(guid("{F38BF404-1D43-42F2-9305-67DE0B28FC23}"), Some(0xF38BF404_1D43_42F2_9305_67DE0B28FC23));
        assert_eq!((guid("C:"), guid("{x}")), (None, None));
        assert_eq!(battery_of(1, 8, 40), Some(Battery { percent: 40, charging: true, plugged_in: true }));
        assert_eq!((battery_of(1, 128, 255), battery_of(255, 255, 255)), (None, None));
    }

    #[test]
    fn windows_panels_open_by_published_ways() {
        assert_eq!(way(SystemPanel::QuickSettings), Way::WinKey(0x41));
        assert_eq!(way(SystemPanel::NextInput), Way::WinKey(0x20));
        for p in [SystemPanel::NetworkSettings, SystemPanel::SoundSettings, SystemPanel::BatterySettings, SystemPanel::LanguageSettings, SystemPanel::ClockSettings] {
            assert!(matches!(way(p), Way::Page(uri) if uri.starts_with("ms-settings:")));
        }
    }
}
