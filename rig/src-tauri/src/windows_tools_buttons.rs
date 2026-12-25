//! Ace Rig's own window buttons, drawn over the real ones.
//!
//! Nothing is loaded into another program and nothing about its window is changed. Each window
//! gets a small overlay that lets every click through, so the real buttons under it do the work
//! and keep their snap layouts, tooltips and names for screen readers. The overlays belong to
//! Ace Rig, so however it ends, the real buttons are there again.
//!
//! The overlay has to hide the real symbols, so it is only drawn where the title bar behind them
//! is one plain colour and it is certain where the buttons are. Any other window keeps its own.
//! Asking a window for its picture can take seconds when its program is stuck, so all questions
//! are asked by a thread of their own and the answers are kept. A question that a program never
//! answers holds a thread for as long, so that window is asked nothing more until it does.

use super::*;
use crate::buttons_art::{draw, on_colour, Buttons, Scene, State};
use windows_sys::Win32::Graphics::Dwm::DWMWA_CAPTION_BUTTON_BOUNDS;
use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, CreateCompatibleBitmap, GetDC, GetDIBits, GetSysColor, ReleaseDC, COLOR_WINDOW};
use windows_sys::Win32::Storage::Xps::PrintWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};

// ---------- programs that draw their own title bar ----------

pub struct Recipe {
    name: &'static str,
    exes: &'static [&'static str],
    /// What UI Automation calls its minimise, maximise and close buttons. None until it has
    /// been tried with the real program, which keeps it off.
    ids: Option<[&'static str; 3]>,
}

/// Windows cannot be asked where these programs have their buttons: it answers with where they
/// would have been. A line gets its ids once the program was tested, and not before.
pub const RECIPES: [Recipe; 7] = [
    Recipe { name: "File Explorer", exes: &["explorer.exe"], ids: None },
    Recipe { name: "Windows Terminal", exes: &["windowsterminal.exe"], ids: None },
    Recipe { name: "Chrome", exes: &["chrome.exe"], ids: None },
    Recipe { name: "Edge", exes: &["msedge.exe"], ids: None },
    Recipe { name: "Office", exes: &["winword.exe", "excel.exe", "powerpnt.exe", "outlook.exe", "onenote.exe", "msaccess.exe"], ids: None },
    Recipe { name: "Firefox", exes: &["firefox.exe"], ids: None },
    // Each app made with Electron is a program of its own. These are common ones.
    Recipe { name: "Electron apps", exes: &["code.exe", "slack.exe", "discord.exe", "notion.exe", "obsidian.exe", "claude.exe"], ids: None },
];

const OWN_BAR: &str = "It draws its own title bar, which is not supported yet.";
const GLASS: &str = "Its title bar is glass. Choose a title bar colour to use these buttons on it.";
const NOT_PLAIN: &str = "Its title bar is not one plain colour.";
const NOT_SURE: &str = "Ace Rig could not tell for certain where its buttons are.";
const SEE_THROUGH: &str = "The window is see-through.";

/// What the buttons are called where a program names them for UI Automation. Windows' own
/// title bars do not.
const ORDINARY: [&str; 3] = ["Minimize", "Maximize", "Close"];

// ---------- questions that may never be answered ----------

/// How many of them there may be, over all windows.
const MOST_OPEN: usize = 4;
/// The windows with a question that still holds a thread, also after it was given up on.
static OPEN: Mutex<Vec<Win>> = Mutex::new(Vec::new());

/// Whether this window may be asked something that could hold a thread.
fn may_ask(w: Win) -> bool {
    let open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
    open.len() < MOST_OPEN && !open.contains(&w)
}

/// Asks, and gives up waiting after a moment. The thread stays until the program answers.
fn question<T: Send + 'static>(w: Win, wait: u64, f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Option<T> {
    struct Open(Win);
    impl Drop for Open {
        fn drop(&mut self) {
            let mut open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(i) = open.iter().position(|o| *o == self.0) {
                open.swap_remove(i);
            }
        }
    }
    let mark = {
        let mut open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
        if open.len() >= MOST_OPEN || open.contains(&w) {
            return None;
        }
        open.push(w);
        Open(w)
    };
    limited(wait, move || {
        let _mark = mark;
        f()
    })
    .ok()
}

// ---------- finding the buttons and the colour behind them ----------

/// What the answers about a window depend on: its kind, whether it is maximised, its scaling.
type Key = (u32, bool, u32);

fn key(w: Win) -> Key {
    let st = style(w).0 & (WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_THICKFRAME);
    (st, maximised(w), unsafe { GetDpiForWindow(w as HWND) })
}

/// Where the buttons are, counted from the top right corner of the window as it is seen, so
/// that it stays true while the window moves and changes size.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Found {
    pub places: [Option<Rect>; 3],
    pub disabled: [bool; 3],
}

impl Found {
    fn all(&self) -> Option<Rect> {
        self.places.iter().flatten().copied().reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))
    }

    /// Side by side from left to right, with sizes a button can have.
    fn sensible(&self, scale: f32) -> bool {
        let p: Vec<Rect> = self.places.iter().flatten().copied().collect();
        let size = |v: i32, lo: f32, hi: f32| (lo * scale..=hi * scale).contains(&(v as f32));
        self.places[2].is_some() && p.iter().all(|r| size(r.2 - r.0, 16.0, 80.0) && size(r.3 - r.1, 14.0, 60.0)) && p.windows(2).all(|w| w[0].2 <= w[1].0 + 3 && w[0].1 == w[1].1)
    }
}

fn from_corner(r: Rect, f: Rect) -> Rect {
    (r.0 - f.2, r.1 - f.1, r.2 - f.2, r.3 - f.1)
}

/// Asks the window itself.
fn title_info(w: Win, f: Rect) -> Option<Found> {
    let mut i: TITLEBARINFOEX = unsafe { std::mem::zeroed() };
    i.cbSize = std::mem::size_of::<TITLEBARINFOEX>() as u32;
    let mut reply = 0;
    if unsafe { SendMessageTimeoutW(w as HWND, WM_GETTITLEBARINFOEX, 0, &mut i as *mut _ as LPARAM, SMTO_ABORTIFHUNG | SMTO_BLOCK, 50, &mut reply) } == 0 {
        return None;
    }
    // Windows' numbers for "not there" and "cannot be used".
    const GONE: u32 = 0x8000 | 0x1_0000;
    let mut out = Found::default();
    for (n, at) in [2, 3, 5].into_iter().enumerate() {
        let r = rect(i.rgrect[at]);
        if i.rgstate[at] & GONE == 0 && r.2 > r.0 && r.3 > r.1 {
            out.places[n] = Some(from_corner(r, f));
            out.disabled[n] = i.rgstate[at] & 1 != 0;
        }
    }
    Some(out)
}

/// The space Windows' compositor keeps for the buttons.
fn caption_bounds(w: Win, f: Rect) -> Option<Rect> {
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    let ok = unsafe { DwmGetWindowAttribute(w as HWND, DWMWA_CAPTION_BUTTON_BOUNDS as u32, (&mut r as *mut RECT).cast(), std::mem::size_of::<RECT>() as u32) } == 0;
    let b = bounds(w)?;
    (ok && r.right > r.left && r.bottom > r.top).then(|| from_corner((r.left + b.0, r.top + b.1, r.right + b.0, r.bottom + b.1), f))
}

/// Whether two answers mean the same place. The compositor's has some room on the left, and on
/// a maximised window also the part above the screen.
fn agree(found: &Found, space: Rect, scale: f32) -> bool {
    found.all().is_some_and(|a| {
        let near = |a: i32, b: i32, by: f32| (a - b).abs() as f32 <= by * scale;
        a.0 >= space.0 - 2 && near(a.0, space.0, 18.0) && near(a.2, space.2, 3.0) && near(a.3, space.3, 10.0)
    })
}

/// Asks UI Automation, which can take long in a program with much to show.
fn automation(w: Win, f: Rect, scale: f32, ids: [&'static str; 3]) -> Option<Found> {
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
    use windows::Win32::System::Variant::{VARIANT, VARIANT_0, VARIANT_0_0, VARIANT_0_0_0, VT_I4};
    use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation, TreeScope_Descendants, UIA_ButtonControlTypeId, UIA_ControlTypePropertyId};
    question(w, 700, move || {
        let ask = || -> windows::core::Result<Found> {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
                let button = VARIANT { Anonymous: VARIANT_0 { Anonymous: std::mem::ManuallyDrop::new(VARIANT_0_0 { vt: VT_I4, wReserved1: 0, wReserved2: 0, wReserved3: 0, Anonymous: VARIANT_0_0_0 { lVal: UIA_ButtonControlTypeId.0 } }) } };
                let buttons = uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &button)?;
                let all = uia.ElementFromHandle(windows::Win32::Foundation::HWND(w as *mut _))?.FindAll(TreeScope_Descendants, &buttons)?;
                let mut out = Found::default();
                let mut nameless = Vec::new();
                for n in 0..all.Length()? {
                    let b = all.GetElement(n)?;
                    let r = b.CurrentBoundingRectangle()?;
                    let r = from_corner((r.left, r.top, r.right, r.bottom), f);
                    // The program's own Close buttons further down are not the window's.
                    if r.2 <= r.0 || r.0 < (-300.0 * scale) as i32 || r.1 > (24.0 * scale) as i32 {
                        continue;
                    }
                    let name = b.CurrentAutomationId()?.to_string();
                    let name = if name == "Restore" { "Maximize".into() } else { name };
                    if name.is_empty() {
                        nameless.push((r, !b.CurrentIsEnabled()?.as_bool()));
                    }
                    if let Some(i) = ids.iter().position(|id| *id == name) {
                        out.places[i] = Some(r);
                        out.disabled[i] = !b.CurrentIsEnabled()?.as_bool();
                    }
                }
                // Windows' own title bars only have names in the user's language. All three, or the
                // one that is always there, can be told by their order. Two cannot.
                if out == Found::default() && ids == ORDINARY {
                    nameless.sort_by_key(|b| b.0);
                    let from = if nameless.len() == 3 { 0 } else { 2 };
                    if matches!(nameless.len(), 1 | 3) {
                        for (i, (r, off)) in nameless.into_iter().enumerate() {
                            (out.places[from + i], out.disabled[from + i]) = (Some(r), off);
                        }
                    }
                }
                Ok(out)
            }
        };
        ask().map_err(|e| e.message().to_string())
    })
}

/// A window whose inside reaches up to the buttons draws its title bar itself.
fn draws_its_own(w: Win, f: Rect, scale: f32) -> bool {
    let mut c = POINT { x: 0, y: 0 };
    let known = unsafe { ClientToScreen(w as HWND, &mut c) } != 0;
    !known || ((c.y - f.1) as f32) < 14.0 * scale
}

/// Two sources have to agree before anything is drawn.
fn find(w: Win, recipe: Option<[&'static str; 3]>) -> Result<Found, &'static str> {
    let (f, scale) = (frame(w).ok_or(NOT_SURE)?, scale(w));
    if draws_its_own(w, f, scale) {
        let found = automation(w, f, scale, recipe.ok_or(OWN_BAR)?).filter(|a| a.sensible(scale));
        return found.ok_or(NOT_SURE);
    }
    let space = caption_bounds(w, f).ok_or(NOT_SURE)?;
    let certain = |found: &Found| found.sensible(scale) && agree(found, space, scale);
    title_info(w, f).filter(certain).or_else(|| automation(w, f, scale, ORDINARY).filter(certain)).ok_or(NOT_SURE)
}

/// The top of a window as Windows draws it, `tall` pixels of it: its width and pixels.
fn picture(w: Win, tall: i32) -> Option<(i32, Vec<u32>)> {
    let b = bounds(w)?;
    let wide = b.2 - b.0;
    if wide <= 0 || tall <= 0 || wide > 20_000 {
        return None;
    }
    let mut px = vec![0u32; (wide * tall) as usize];
    let mut info: BITMAPINFO = unsafe { std::mem::zeroed() };
    info.bmiHeader = BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: wide, biHeight: -tall, biPlanes: 1, biBitCount: 32, ..unsafe { std::mem::zeroed() } };
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let (dc, bmp) = (CreateCompatibleDC(screen), CreateCompatibleBitmap(screen, wide, tall));
        let old = SelectObject(dc, bmp);
        // 2: also what the compositor draws, which the title bar is.
        let ok = PrintWindow(w as HWND, dc, 2) != 0;
        SelectObject(dc, old);
        let ok = ok && GetDIBits(dc, bmp, 0, tall as u32, px.as_mut_ptr().cast(), &mut info, DIB_RGB_COLORS) != 0;
        DeleteObject(bmp);
        DeleteDC(dc);
        ReleaseDC(std::ptr::null_mut(), screen);
        ok.then_some((wide, px))
    }
}

/// The one colour behind the buttons, if it is one: looked for left of them and in the spaces
/// beside the symbols. With the pointer on a button, only left of them.
fn plain_colour(px: &[u32], wide: i32, places: &[Rect], scale: f32, touched: bool) -> Option<[u8; 3]> {
    let first = places.first()?;
    let p = |v: f32| (v * scale).round() as i32;
    let mut areas = vec![(first.0 - p(9.0), first.0 - p(1.0), first)];
    if !touched {
        for r in places {
            areas.push((r.0 + p(2.0), r.0 + p(7.0), r));
            areas.push((r.2 - p(8.0), r.2 - p(3.0), r));
        }
    }
    let mut all = Vec::new();
    for (from, to, r) in areas {
        for y in r.1 + 2..r.3 - 2 {
            for x in from.max(0)..to.min(wide) {
                all.push(*px.get((y * wide + x) as usize)?);
            }
        }
    }
    let mut count: HashMap<u32, usize> = HashMap::new();
    all.iter().for_each(|c| *count.entry(*c).or_default() += 1);
    let (most, _) = count.into_iter().max_by_key(|c| c.1)?;
    let near = |c: u32| (0..3).all(|i| (c >> (i * 8) & 255).abs_diff(most >> (i * 8) & 255) <= 1);
    let same = all.iter().filter(|c| near(**c)).count();
    // Not quite all: the end of a long title may reach in.
    (most != 0 && same * 100 >= all.len() * 94).then_some([(most >> 16) as u8, (most >> 8) as u8, most as u8])
}

struct Job {
    window: Win,
    key: Key,
    active: bool,
    touched: bool,
    recipe: Option<[&'static str; 3]>,
}

struct Answer {
    window: Win,
    key: Key,
    active: bool,
    /// None: it was not asked, so nothing is known that was not before.
    found: Option<Result<Found, &'static str>>,
    colour: Option<[u8; 3]>,
}

fn look_at(j: &Job) -> Answer {
    // One that is stuck is not asked anything that would wait for it.
    if unsafe { IsHungAppWindow(j.window as HWND) } != 0 || !alive(j.window) || !may_ask(j.window) {
        return Answer { window: j.window, key: j.key, active: j.active, found: None, colour: None };
    }
    let found = find(j.window, j.recipe);
    let mut colour = None;
    if let (Ok(found), Some(f), Some(b)) = (&found, frame(j.window), bounds(j.window)) {
        let places: Vec<Rect> = found.places.iter().flatten().map(|r| (r.0 + f.2 - b.0, r.1 + f.1 - b.1, r.2 + f.2 - b.0, r.3 + f.1 - b.1)).collect();
        let (w, tall, scale, touched) = (j.window, places.iter().map(|r| r.3).max().unwrap_or(0), scale(j.window), j.touched);
        colour = question(w, 400, move || picture(w, tall).and_then(|(wide, px)| plain_colour(&px, wide, &places, scale, touched)).ok_or(String::new()));
    }
    Answer { window: j.window, key: j.key, active: j.active, found: Some(found), colour }
}

/// The thread that asks. It ends when nobody holds the other end any more.
struct Asker {
    jobs: Sender<Job>,
    answers: Receiver<Answer>,
}

impl Asker {
    fn new() -> Asker {
        let ((jobs, inbox), (outbox, answers)) = (channel::<Job>(), channel());
        let engine = unsafe { GetCurrentThreadId() };
        std::thread::spawn(move || {
            #[cfg(test)]
            super::live::join_desktop();
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
            for j in inbox {
                // Every job is answered: the next one about a window waits for that.
                if outbox.send(look_at(&j)).is_err() {
                    return;
                }
                unsafe { PostThreadMessageW(engine, WM_BUTTONS, 0, 0) };
            }
        });
        Asker { jobs, answers }
    }
}

// ---------- one window's buttons ----------

/// Moving faster than this, in pixels a second at 100% scaling, the overlay fades out: it is
/// always a moment behind, and that shows.
const FAST: f32 = 1400.0;
/// How long a window has to be still, or slow, before the buttons are back.
const STILL: Duration = Duration::from_millis(140);
/// How often a title bar is looked at again when nothing tells of a change. Its program has to
/// draw the whole window for that.
const AGAIN: Duration = Duration::from_secs(60);
/// After a move or another size, once it has come to rest.
const SETTLED: Duration = Duration::from_millis(300);
/// Some programs change their title all the time, so that alone counts no more often than this.
const TITLES: Duration = Duration::from_secs(15);
/// How long to wait when a question cannot be asked yet.
const BUSY: Duration = Duration::from_secs(5);

#[derive(PartialEq, Clone)]
struct Painted {
    scene: Scene,
    look: Buttons,
    alpha: u8,
    maximised: bool,
    radius: f32,
}

struct Cover {
    overlay: Overlay,
    owner: (u32, u32),
    exe: String,
    key: Key,
    found: Option<Found>,
    /// Behind the buttons when the window is not in use, and when it is.
    colours: [Option<[u8; 3]>; 2],
    active: bool,
    /// Why Windows' own buttons stay.
    left: Option<&'static str>,
    ask_at: Instant,
    /// How many more times to look soon. Windows takes a moment to change a title bar.
    soon: u32,
    /// A question about it is with the asking thread.
    asked: bool,
    /// When it was last looked at.
    looked: Option<Instant>,
    #[cfg(test)]
    looks: u32,
    at: Rect,
    moved: Instant,
    fast: bool,
    alpha: f32,
    states: [State; 3],
    painted: Option<Painted>,
    /// Something about it changed since it was last put up.
    changed: bool,
}

impl Cover {
    fn usable(&self) -> Option<(Found, [u8; 3])> {
        Some((self.found.filter(|_| self.left.is_none())?, self.colours[self.active as usize]?))
    }

    /// The overlay's place for a window seen at `f`: its buttons, less Windows' own thin line.
    fn strip(&self, found: &Found, f: Rect) -> Option<Rect> {
        let a = found.all()?;
        let line = if self.key.1 { 0 } else { 1 };
        Some((f.2 + a.0, f.1 + a.1.max(line), f.2 + a.2.min(-line), f.1 + a.3))
    }
}

pub struct Covers {
    all: HashMap<Win, Cover>,
    asker: Option<Asker>,
    timer: usize,
    every: u32,
    /// The button that was under the pointer when it was pressed. None within Some is a press
    /// that began elsewhere.
    pressed: Option<Option<(Win, usize)>>,
    /// Where the pointer is and whether the main button is down.
    pointer: fn() -> (i32, i32, bool),
    recipes: &'static [Recipe],
    /// The look gives title bars a colour, which covers their glass.
    coloured: bool,
    /// What the colour of title bars follows, and what that was.
    theme: fn() -> Theme,
    themed: Option<(Theme, [u8; 3])>,
}

/// Light or dark apps, accent on title bars, and the colour of a window's inside, which is what
/// contrast themes change.
type Theme = (Option<u32>, Option<u32>, u32);

fn theme() -> Theme {
    use crate::reg::{Reg, Root, Windows};
    let light = Windows.num(Root::User, r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "AppsUseLightTheme");
    let accent = Windows.num(Root::User, r"Software\Microsoft\Windows\DWM", "ColorPrevalence");
    (light, accent, unsafe { GetSysColor(COLOR_WINDOW) })
}

fn pointer() -> (i32, i32, bool) {
    let mut p = POINT { x: 0, y: 0 };
    unsafe {
        GetCursorPos(&mut p);
        let main = if GetSystemMetrics(SM_SWAPBUTTON) != 0 { VK_RBUTTON } else { VK_LBUTTON };
        (p.x, p.y, GetAsyncKeyState(main as i32) < 0)
    }
}

/// The window the pointer is on. Overlays do not count: they let it through.
fn window_at(x: i32, y: i32) -> Win {
    unsafe {
        let w = WindowFromPoint(POINT { x, y });
        if w.is_null() { 0 } else { GetAncestor(w, GA_ROOT) as Win }
    }
}

/// Puts an overlay just above its window, so that whatever covers the window covers it too.
fn put(o: &Overlay, w: Win, r: Rect) {
    let prev = |w: Win| unsafe { GetWindow(w as HWND, GW_HWNDPREV) } as Win;
    let above = prev(w);
    // Others of Ace Rig's overlays may be between the two.
    let (mut at, mut there) = (above, false);
    while at != 0 && !there && class(at) == CLASS {
        there = at == o.0;
        at = prev(at);
    }
    // Where it is, if that is right, and otherwise straight above the window.
    let after = if there && on_top(o.0) == on_top(w) { prev(o.0) } else { above };
    o.show(if after != 0 && on_top(after) == on_top(w) { after } else if on_top(w) { TOPMOST } else { NOTOPMOST }, r);
}

impl Covers {
    pub fn new() -> Covers {
        Covers { all: HashMap::new(), asker: None, timer: 0, every: 0, pressed: None, pointer, recipes: &RECIPES, coloured: false, theme, themed: None }
    }

    pub fn windows(&self) -> impl Iterator<Item = Win> + '_ {
        self.all.keys().copied()
    }

    #[cfg(test)]
    pub fn has(&self, w: Win) -> bool {
        self.all.contains_key(&w)
    }

    pub fn clear(&mut self) {
        self.all.clear();
        self.asker = None;
        self.pressed = None;
        self.set_timer(0);
        *LEFT.lock().unwrap_or_else(|e| e.into_inner()) = Vec::new();
    }

    /// Looks at every title bar again, as after a change of the look.
    pub fn look_again(&mut self) {
        for c in self.all.values_mut() {
            (c.ask_at, c.soon, c.colours, c.painted) = (Instant::now(), 3, [None; 2], None);
        }
    }

    /// A new title may come with another title bar, or reach in to the buttons.
    pub fn renamed(&mut self, windows: &[Win]) {
        let now = Instant::now();
        for w in windows {
            if let Some(c) = self.all.get_mut(w) {
                let at = c.looked.map_or(now, |l| (l + TITLES).max(now + SETTLED));
                c.ask_at = c.ask_at.min(at);
            }
        }
    }

    fn set_timer(&mut self, every: u32) {
        if self.every == every {
            return;
        }
        unsafe {
            if self.timer != 0 {
                KillTimer(std::ptr::null_mut(), self.timer);
            }
            self.timer = if every == 0 { 0 } else { SetTimer(std::ptr::null_mut(), 0, every, None) };
        }
        self.every = every;
    }

    pub fn is_timer(&self, id: usize) -> bool {
        self.timer != 0 && self.timer == id
    }

    /// Takes on the windows in `suited`, each with its program, and lets the others go.
    pub fn sync(&mut self, look: &Buttons, suited: &[(Win, String)], front: Win, coloured: bool, accent: [u8; 3]) {
        self.coloured = coloured;
        let has_buttons = |w: Win| style(w).0 & (WS_CAPTION | WS_SYSMENU) == WS_CAPTION | WS_SYSMENU && style(w).1 & WS_EX_LAYOUTRTL == 0;
        self.all.retain(|w, c| suited.iter().any(|s| s.0 == *w) && owner(*w) == c.owner && has_buttons(*w));
        for (w, exe) in suited.iter().filter(|s| has_buttons(s.0) && shown(s.0)) {
            if !self.all.contains_key(w) {
                let (Ok(overlay), Some(at)) = (Overlay::new(), frame(*w)) else { continue };
                let now = Instant::now();
                let cover = Cover { overlay, owner: owner(*w), exe: exe.clone(), key: key(*w), found: None, colours: [None; 2], active: *w == front, left: None, ask_at: now, soon: 2, asked: false, looked: None, #[cfg(test)] looks: 0, at, moved: now - STILL, fast: false, alpha: 0.0, states: [State::Rest; 3], painted: None, changed: true };
                self.all.insert(*w, cover);
            }
        }
        // Programs take a moment to follow, so more than one look.
        let theme = ((self.theme)(), accent);
        if self.themed.replace(theme).is_some_and(|t| t != theme) {
            self.all.values_mut().for_each(|c| (c.ask_at, c.soon) = (Instant::now(), 3));
        }
        for (w, c) in self.all.iter_mut() {
            // Known without asking the program.
            let why = Self::ruled_out(*w, coloured);
            if why.is_some() != c.left.is_some_and(|l| [SEE_THROUGH, GLASS].contains(&l)) {
                c.ask_at = Instant::now();
            }
            let (now, active) = (key(*w), *w == front);
            if now != c.key {
                (c.key, c.found, c.colours, c.painted) = (now, None, [None; 2], None);
                (c.ask_at, c.soon) = (Instant::now(), 2);
            }
            if active != c.active {
                c.active = active;
                (c.ask_at, c.soon) = (Instant::now(), 2);
            }
            c.changed = true;
        }
        self.beat(look, accent);
        self.tell_left();
    }

    /// Keeps up with one window that moved.
    pub fn follow(&mut self, look: &Buttons, w: Win, accent: [u8; 3]) {
        self.show(look, w, accent);
        if self.all.get(&w).is_some_and(|c| c.fast) {
            self.set_timer(16);
        }
    }

    fn show(&mut self, look: &Buttons, w: Win, accent: [u8; 3]) {
        let Some(c) = self.all.get_mut(&w) else { return };
        let Some(f) = frame(w).filter(|_| shown(w)) else {
            c.overlay.hide();
            return;
        };
        if f != c.at {
            c.ask_at = Instant::now() + SETTLED;
            // From one place to the next, however long ago the last was: a pause makes it slow.
            let (far, long) = ((((f.2 - c.at.2) as f32).hypot((f.1 - c.at.1) as f32)), c.moved.elapsed().as_secs_f32().max(0.001));
            if long < 0.25 && far / long > FAST * scale(w) {
                c.fast = true;
            }
            (c.at, c.moved) = (f, Instant::now());
        }
        let Some((found, behind)) = c.usable() else {
            c.overlay.hide();
            return;
        };
        let Some(r) = c.strip(&found, f).filter(|r| r.2 > r.0 && r.3 > r.1) else {
            c.overlay.hide();
            return;
        };
        let alpha = (c.alpha * 255.0) as u8;
        if alpha == 0 {
            c.overlay.hide();
            return;
        }
        let (size, line) = ((r.2 - r.0, r.3 - r.1), if c.key.1 { 0 } else { 1 });
        let places = found.places.map(|p| p.map(|p| (p.0 + f.2 - r.0, p.1 + f.1 - r.1, (p.2 + f.2 - r.0).min(size.0), p.3 + f.1 - r.1)));
        let states = std::array::from_fn(|i| if found.disabled[i] { State::Disabled } else { c.states[i] });
        let scene = Scene { size, scale: scale(w), places, states, restore: c.key.1, active: c.active, behind, accent };
        let radius = if c.key.1 { 0.0 } else { style::radius(w) * scene.scale };
        let now = Painted { scene, look: *look, alpha, maximised: c.key.1, radius };
        if c.painted.as_ref() != Some(&now) {
            let mut px = draw(look, &now.scene);
            for (i, p) in px.iter_mut().enumerate() {
                // The round corner of the window stays round.
                let (x, y) = (i as i32 % size.0 + r.0 - f.0 - line, i as i32 / size.0 + r.1 - f.1 - line);
                let d = if radius > 0.0 { outside(x as f32 + 0.5, y as f32 + 0.5, (f.2 - f.0 - 2 * line) as f32, (f.3 - f.1 - 2 * line) as f32, radius - line as f32) } else { -1.0 };
                *p = pixel(on_colour(*p, behind), 0.5 - d);
            }
            c.overlay.paint_at(size, &px, alpha);
            c.painted = Some(now);
        }
        put(&c.overlay, w, r);
    }

    /// Takes in what was found out, the pointer and the fading, and sets when to do so next.
    pub fn beat(&mut self, look: &Buttons, accent: [u8; 3]) {
        let now = Instant::now();
        self.take_answers();
        let near = self.touch();
        let mut fading = false;
        for c in self.all.values_mut() {
            if c.fast && c.moved.elapsed() > STILL {
                c.fast = false;
            }
            let goal = if c.fast || c.usable().is_none() { 0.0 } else { 1.0 };
            let was = c.alpha;
            // Gone at once and back gently. New ones need no show either.
            c.alpha = if c.painted.is_none() || goal == 0.0 && c.alpha < 0.6 { goal } else if goal == 0.0 { c.alpha * 0.4 } else { (c.alpha + 0.25).min(1.0) };
            c.changed |= c.alpha != was;
            fading |= c.alpha != goal || c.fast;
        }
        let windows: Vec<Win> = self.all.iter_mut().filter_map(|(w, c)| std::mem::take(&mut c.changed).then_some(*w)).collect();
        windows.iter().for_each(|w| self.show(look, *w, accent));
        self.ask(now);
        let waiting = self.all.values().any(|c| c.soon > 0);
        self.set_timer(if self.all.is_empty() { 0 } else if fading { 16 } else { near.min(if waiting { 60 } else { 250 }) });
    }

    fn take_answers(&mut self) {
        let mut news = false;
        let answers: Vec<Answer> = self.asker.iter().flat_map(|a| a.answers.try_iter()).collect();
        for a in answers {
            let Some(c) = self.all.get_mut(&a.window) else { continue };
            c.asked = false;
            let Some(found) = a.found.filter(|_| a.key == c.key) else { continue };
            // One that was in use when it was asked and is not now says nothing about now.
            if a.active != c.active {
                (c.ask_at, c.soon) = (Instant::now(), c.soon.max(1));
                continue;
            }
            match found {
                Ok(f) => {
                    c.found = Some(f);
                    c.colours[c.active as usize] = a.colour;
                    c.left = if a.colour.is_none() { Some(NOT_PLAIN) } else { None };
                }
                Err(why) => (c.found, c.left) = (None, Some(why)),
            }
            c.changed = true;
            news = true;
        }
        if news {
            self.tell_left();
        }
    }

    fn ask(&mut self, now: Instant) {
        let (recipes, mut ended) = (self.recipes, false);
        for (w, c) in self.all.iter_mut() {
            if c.asked || now < c.ask_at {
                continue;
            }
            // Its last question, or too many of other windows, still wait for an answer.
            if !may_ask(*w) {
                c.ask_at = now + BUSY;
                continue;
            }
            c.soon = c.soon.saturating_sub(1);
            c.ask_at = now + if c.soon > 0 { Duration::from_millis(180) } else { AGAIN };
            if let Some(why) = Self::ruled_out(*w, self.coloured) {
                c.changed |= c.left != Some(why);
                c.left = Some(why);
                continue;
            }
            let recipe = recipes.iter().find(|r| r.exes.contains(&c.exe.as_str())).and_then(|r| r.ids);
            let touched = c.states.iter().any(|s| matches!(s, State::Hover | State::Down));
            let job = Job { window: *w, key: c.key, active: c.active, touched, recipe };
            c.asked = self.asker.get_or_insert_with(Asker::new).jobs.send(job).is_ok();
            c.looked = Some(now);
            #[cfg(test)]
            {
                c.looks += 1;
            }
            ended |= !c.asked;
        }
        if ended {
            // The asking thread is gone, which it never should be, and its answers with it.
            self.asker = None;
            self.all.values_mut().for_each(|c| c.asked = false);
        }
    }

    fn ruled_out(w: Win, coloured: bool) -> Option<&'static str> {
        if !matches!(fade_now(w), Ok(None) | Ok(Some((_, 255, _)))) {
            return Some(SEE_THROUGH);
        }
        (!coloured && style::glass(w)).then_some(GLASS)
    }

    /// Finds the button under the pointer. Answers with how soon to look again: the further
    /// away the pointer, the later.
    fn touch(&mut self) -> u32 {
        let (x, y, down) = (self.pointer)();
        let (mut nearest, mut on) = (i32::MAX, None);
        for (w, c) in &self.all {
            let Some((found, _)) = c.usable() else { continue };
            let Some(a) = found.all().map(|a| (a.0 + c.at.2, a.1 + c.at.1, a.2 + c.at.2, a.3 + c.at.1)) else { continue };
            let far = (a.0 - x).max(x - a.2 + 1).max(a.1 - y).max(y - a.3 + 1).max(0);
            nearest = nearest.min(far);
            if far == 0 && window_at(x, y) == *w {
                let inside = |r: Rect| (r.0 + c.at.2..r.2 + c.at.2).contains(&x);
                on = (0..3).find(|i| !found.disabled[*i] && found.places[*i].is_some_and(inside)).map(|i| (*w, i));
            }
        }
        self.pressed = if down { Some(self.pressed.unwrap_or(on)) } else { None };
        for (w, c) in self.all.iter_mut() {
            let now = std::array::from_fn(|i| match (on == Some((*w, i)), self.pressed) {
                (true, None) => State::Hover,
                (true, Some(p)) if p == on => State::Down,
                _ => State::Rest,
            });
            c.changed |= now != c.states;
            c.states = now;
        }
        match nearest {
            0 => 16,
            1..=250 => 33,
            251..=900 => 90,
            _ => 250,
        }
    }

    fn tell_left(&self) {
        *LEFT.lock().unwrap_or_else(|e| e.into_inner()) = self.left();
    }

    fn left(&self) -> Vec<(String, String)> {
        let ours = std::process::id();
        let mut left: Vec<(String, String)> = Vec::new();
        for c in self.all.values().filter(|c| cfg!(test) || c.owner.0 != ours) {
            let Some(why) = c.left else { continue };
            let name = self.recipes.iter().find(|r| r.exes.contains(&c.exe.as_str())).map_or(c.exe.clone(), |r| r.name.to_string());
            left.push((name, why.into()));
        }
        // One reason for each program, always the same one: what it does itself says more than
        // that one of its windows could not be read just now.
        left.sort_by_cached_key(|l| (l.0.clone(), [NOT_SURE, NOT_PLAIN].contains(&l.1.as_str()), l.1.clone()));
        left.dedup_by(|a, b| a.0 == b.0);
        left
    }
}

/// Programs with a window open that keep Windows' buttons, each with why.
static LEFT: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

pub fn buttons_left() -> Vec<(String, String)> {
    LEFT.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

#[cfg(test)]
#[path = "windows_tools_buttons_live.rs"]
mod live;