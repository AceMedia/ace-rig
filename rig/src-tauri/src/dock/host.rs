//! The dock's windows, on a thread of their own.
//!
//! Each strip on each screen has one window that is only drawn on and that the pointer goes
//! through, and each group in view has one that is not seen and takes the pointer. So clicks go
//! to the dock exactly where there is a dock, and nowhere else.
//!
//! Three threads work together. This one draws and must never wait. The worker asks Windows
//! about apps and carries out clicks. The tray thread talks to the tray source, whose answers may
//! take a second.

use super::apps::{self, Act, App, Press, Window};
use super::layout::{self, outer, Hit, Laid, Layout};
use super::model::{Dock, Pin, Show};
use super::paint::{Canvas, Painter};
use super::pieces::{self, Facts, Target, Tray};
use super::pixels::Pixels;
use super::preview::{tile_at, Preview};
use super::scene::{self, beside, item, plate, Cell, Face, Node, Plate, What};
use super::shell::{self, wide, Shell};
use super::show::{covered, full_screen, Around, Over, Part, Ramp};
use super::{room, visit};
use crate::dock_tray::{self, Outcome, SystemPanel, TrayAction, TraySource};
use crate::taskbar::{self, inside, now_ms, overlap, HideOptions, Rect};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DwmFlush, DwmSetWindowAttribute, DWMWA_USE_HOSTBACKDROPBRUSH};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON, VK_SHIFT};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// How deep the part of the screen edge is that brings a group out.
const EDGE: f32 = 2.0;
/// And how much further it goes to both sides than the group itself, at 100%.
const SLACK: f32 = 48.0;
/// How often the pointer is looked at while nothing moves, as the hidden taskbar does.
const IDLE_MS: u32 = 25;
/// Growth comes and goes in this time.
const GROW_MS: u32 = 120;
/// The pointer rests on an app this long before its windows are shown.
const PREVIEW_MS: u64 = 400;
/// It takes this long to cross the gap from an icon to its preview.
const CROSS_MS: u64 = 250;
/// How long an app that wants attention keeps the dock in view.
const PEEK_MS: u64 = 3000;

/// What the dock asks of the rest of Ace Rig.
pub enum Ask {
    Pin(Pin),
    Unpin(String),
    Problem(String),
}

/// What the host is told from outside.
#[derive(Clone)]
pub struct Orders {
    pub dock: Dock,
    pub times: HideOptions,
}

/// What the other threads found. Taken over by the drawing thread between two frames.
#[derive(Default)]
struct Found {
    facts: Arc<Facts>,
    windows: Vec<Window>,
    front: isize,
    screens: Vec<(Rect, bool, f32)>,
    pictures: Vec<(String, Pixels)>,
}

#[derive(Default)]
struct Shared {
    orders: Mutex<Option<Orders>>,
    found: Mutex<Found>,
    /// The tray thread's part. The worker puts it into the facts.
    tray: Mutex<Vec<dock_tray::TrayIcon>>,
    stop: AtomicBool,
    /// The drawing thread, to wake it.
    thread: AtomicU32,
    /// When it last went round.
    beat: AtomicU64,
    /// A menu is open: then it does not go round, and that is all right.
    menu: AtomicBool,
}

impl Shared {
    fn wake(&self) {
        let t = self.thread.load(Ordering::SeqCst);
        if t != 0 {
            unsafe { PostThreadMessageW(t, WM_NULL, 0, 0) };
        }
    }
}

fn locked<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A running dock.
pub struct Host {
    shared: Arc<Shared>,
    work: Sender<Job>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

enum Job {
    /// Something changed: look again.
    Look,
    Orders(Orders),
    Do(Act, App),
    /// Show Start, or one of Windows' panels.
    Start,
    Panel(SystemPanel),
    Stop,
}

enum TrayJob {
    Act(String, TrayAction, (i32, i32)),
    Hidden((i32, i32)),
    Stop,
}

impl Host {
    /// Starts it, and waits until its windows are there. `ended` is called if it stops by itself.
    pub fn start(orders: Orders, source: Arc<dyn TraySource>, ask: impl Fn(Ask) + Send + Sync + 'static, ended: impl FnOnce() + Send + 'static) -> Result<Host, String> {
        let shared = Arc::new(Shared { orders: Mutex::new(Some(orders.clone())), ..Shared::default() });
        let (work, jobs) = mpsc::channel();
        let (tray, tray_jobs) = mpsc::channel();
        let (up, ready) = mpsc::channel::<Result<(), String>>();
        let ask = Arc::new(ask);
        let named = |name: &str| std::thread::Builder::new().name(name.into());
        let failed = |e: std::io::Error| e.to_string();

        let (s, a) = (shared.clone(), ask.clone());
        let worker = named("dock-apps").spawn(move || worker(&s, orders, jobs, &*a)).map_err(failed)?;
        let (s, w, a) = (shared.clone(), work.clone(), ask.clone());
        let trays = named("dock-tray").spawn(move || tray_worker(&s, &*source, tray_jobs, &w, &*a)).map_err(failed)?;
        let (s, w) = (shared.clone(), work.clone());
        let drawing = named("dock").spawn(move || {
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&s, &w, &tray, &up)));
            let _ = (w.send(Job::Stop), tray.send(TrayJob::Stop));
            if !s.stop.swap(true, Ordering::SeqCst) {
                match done {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => ask(Ask::Problem(e)),
                    Err(_) => ask(Ask::Problem("it stopped because of a mistake in it".into())),
                }
                ended();
            }
        });
        let host = Host { shared, work, threads: vec![drawing.map_err(failed)?, worker, trays] };
        match ready.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(())) => Ok(host),
            Ok(Err(e)) => {
                host.shared.stop.store(true, Ordering::SeqCst);
                Err(e)
            }
            Err(_) => {
                host.shared.stop.store(true, Ordering::SeqCst);
                Err("the dock's windows did not open".into())
            }
        }
    }

    pub fn give(&self, orders: Orders) {
        *locked(&self.shared.orders) = Some(orders.clone());
        let _ = self.work.send(Job::Orders(orders));
        self.shared.wake();
    }

    /// Whether the drawing thread still goes round.
    pub fn alive(&self) -> bool {
        const LONGEST: u64 = 5000;
        let s = &self.shared;
        !s.stop.load(Ordering::SeqCst) && (s.menu.load(Ordering::SeqCst) || now_ms().saturating_sub(s.beat.load(Ordering::SeqCst)) < LONGEST)
    }

    /// Takes the dock away. Does not wait long: Ace Rig may be on its way out.
    pub fn stop(self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        let _ = self.work.send(Job::Stop);
        self.shared.wake();
        let begun = Instant::now();
        while begun.elapsed() < Duration::from_millis(800) && !self.threads[0].is_finished() {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

// ---------- the worker ----------

fn worker(shared: &Shared, orders: Orders, jobs: mpsc::Receiver<Job>, ask: &(dyn Fn(Ask) + Send + Sync)) {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    let mut dock = orders.dock;
    let (mut shell, mut order) = (Shell::default(), Vec::new());
    let mut sent: HashMap<String, (String, u32)> = HashMap::new();
    let mut names: HashMap<String, String> = HashMap::new();
    while !shared.stop.load(Ordering::SeqCst) {
        let windows = shell.windows();
        let front = shell::front();
        let screens = shell::screens();
        room::want(room::plan(&dock, &screens));
        let mut all = apps::merge(&dock.pins, &windows, front, &[], &mut order, false);
        let scale = screens.iter().map(|s| s.2).fold(1.0, f32::max);
        // Drawn once at the size it grows to, so it is sharp then too.
        let side = dock.strips.iter().map(|s| s.icon as f32 * s.grow as f32 / 100.0 * scale).fold(16.0, f32::max).ceil().min(256.0) as u32;
        let mut pictures = Vec::new();
        for a in &mut all {
            let pin = dock.pins.iter().find(|p| apps::same(&p.id, &a.id));
            if !pin.is_some_and(|p| !p.name.is_empty()) {
                a.name = names.entry(a.id.clone()).or_insert_with(|| shell::name(&a.id).unwrap_or_else(|| a.name.clone())).clone();
            }
            let own = pin.map_or("", |p| p.icon.as_str());
            let key = pieces::app_picture(&a.id);
            if sent.get(&key).is_some_and(|k| k.0 == own && k.1 == side) {
                continue;
            }
            // Even when there is none: asking again each round would not help.
            sent.insert(key.clone(), (own.to_string(), side));
            if let Some(p) = shell::picture(&a.id, &a.path, own, side) {
                pictures.push((key, p));
            }
        }
        if sent.get(pieces::START_PICTURE).map(|k| k.1) != Some(side) {
            sent.insert(pieces::START_PICTURE.into(), (String::new(), side));
            pictures.push((pieces::START_PICTURE.into(), pieces::start_mark(side)));
        }
        let tray: Vec<Tray> = locked(&shared.tray).iter().map(|t| Tray { id: t.id.clone(), name: t.tooltip.clone(), hidden: t.place == dock_tray::Place::Hidden }).collect();
        let facts = Facts { apps: all, tray, clock: shell::clock(true) };
        let changed = {
            let mut f = locked(&shared.found);
            let changed = *f.facts != facts || f.windows != windows || f.front != front || f.screens != screens || !pictures.is_empty();
            if changed {
                f.facts = Arc::new(facts);
                (f.windows, f.front, f.screens) = (windows.clone(), front, screens);
                f.pictures.append(&mut pictures);
            }
            changed
        };
        if changed {
            shared.wake();
        }
        // A strip that gives way to windows has to see them move. Others only need what changes
        // apps, which Windows tells.
        let follows = dock.strips.iter().any(|s| s.show == Show::Cover || s.groups.iter().any(|g| g.show == Some(Show::Cover)));
        let mut job = jobs.recv_timeout(Duration::from_millis(if follows { 250 } else { 1000 }));
        // Everything that waits, and then one look.
        loop {
            match job {
                Ok(Job::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(Job::Orders(o)) => dock = o.dock,
                Ok(Job::Do(act, app)) => carry_out(act, &app, &dock, &windows, ask),
                Ok(Job::Start) => {
                    if let Err(e) = shell::open_start() {
                        ask(Ask::Problem(e));
                    }
                }
                Ok(Job::Panel(p)) => {
                    if let Err(e) = dock_tray::open_system(p) {
                        ask(Ask::Problem(e));
                    }
                }
                Ok(Job::Look) => {}
                Err(RecvTimeoutError::Timeout) => break,
            }
            job = jobs.try_recv().map_err(|_| RecvTimeoutError::Timeout);
        }
    }
}

fn carry_out(act: Act, app: &App, dock: &Dock, windows: &[Window], ask: &(dyn Fn(Ask) + Send + Sync)) {
    let pin = || dock.pins.iter().find(|p| apps::same(&p.id, &app.id)).cloned().unwrap_or_else(|| Pin { id: app.id.clone(), name: app.name.clone(), path: app.path.clone(), ..Pin::default() });
    // A window may have closed since, and its number may be another's by now.
    let still = |w: &isize| windows.iter().any(|x| x.id == *w && apps::same(&x.app, &app.id));
    match act {
        Act::Start => {
            if let Err(e) = shell::start(&pin()) {
                ask(Ask::Problem(e));
            }
        }
        Act::Switch(w) if still(&w) => shell::switch(w),
        Act::Minimise(w) if still(&w) => shell::minimise(w),
        Act::Close(all) => shell::close(&all.into_iter().filter(still).collect::<Vec<_>>()),
        Act::Pin => ask(Ask::Pin(pin())),
        Act::Unpin => ask(Ask::Unpin(app.id.clone())),
        _ => {}
    }
}

// ---------- the tray ----------

fn tray_worker(shared: &Shared, source: &dyn TraySource, jobs: mpsc::Receiver<TrayJob>, work: &Sender<Job>, ask: &(dyn Fn(Ask) + Send + Sync)) {
    let changes = source.watch();
    let mut drawn: HashMap<String, usize> = HashMap::new();
    let mut first = true;
    loop {
        // More than one change at a time is one look.
        if changes.try_iter().count() > 0 || std::mem::take(&mut first) {
            let icons = source.icons();
            let mut pictures = Vec::new();
            for i in &icons {
                let version = i.picture.as_ref().map_or(1, |p| Arc::as_ptr(p) as usize);
                if drawn.insert(i.id.clone(), version) == Some(version) {
                    continue;
                }
                let own = i.picture.as_ref().and_then(|p| Pixels::from_png(p)).or_else(|| shell::picture("", &i.program, "", 32));
                pictures.extend(own.map(|p| (pieces::tray_picture(&i.id), p)));
            }
            drawn.retain(|id, _| icons.iter().any(|i| i.id == *id));
            *locked(&shared.tray) = icons;
            locked(&shared.found).pictures.append(&mut pictures);
            let _ = work.send(Job::Look);
            shared.wake();
        }
        let done = match jobs.recv_timeout(Duration::from_millis(200)) {
            Ok(TrayJob::Stop) | Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => continue,
            Ok(TrayJob::Act(id, action, at)) => (source.act(&id, action, at), at),
            Ok(TrayJob::Hidden(at)) => (Ok(Outcome::ShowWindowsTray { at: None, hidden: true }), at),
        };
        match done {
            (Ok(Outcome::ShowWindowsTray { at, hidden }), was) => hand_over(source, at, hidden, was),
            (Ok(_), _) => {}
            (Err(e), _) => ask(Ask::Problem(e)),
        }
    }
}

/// Brings Windows' own tray out for what only it can do, with the pointer on the icon.
fn hand_over(source: &dyn TraySource, icon: Option<Rect>, hidden: bool, was: (i32, i32)) {
    const COMES_WITHIN: Duration = Duration::from_millis(600);
    if taskbar::hidden() {
        taskbar::visit_tray();
    }
    let begun = Instant::now();
    let bar = loop {
        let bars = taskbar::bars_now();
        if let Some(r) = bars.iter().filter_map(|b| b.rect).find(|r| icon.is_none_or(|i| overlap(i, *r) > 0)).or_else(|| bars.first().and_then(|b| b.rect)) {
            break r;
        }
        if begun.elapsed() > COMES_WITHIN {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    if hidden {
        let _ = source.open_hidden();
        return;
    }
    let down = unsafe { GetAsyncKeyState(VK_LBUTTON as i32) < 0 || GetAsyncKeyState(VK_RBUTTON as i32) < 0 };
    if let Some((x, y)) = visit::pointer_to(icon, bar, was, pointer(), down) {
        unsafe { SetCursorPos(x, y) };
    }
}

// ---------- the drawing thread ----------

fn pointer() -> (i32, i32) {
    let mut p = POINT { x: i32::MIN, y: i32::MIN };
    unsafe { GetCursorPos(&mut p) };
    (p.x, p.y)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Button {
    Left,
    Right,
    Middle,
}

#[derive(Clone, Copy, Debug)]
enum Event {
    Down(Button, (i32, i32)),
    Up(Button, (i32, i32)),
    Wheel(i32, (i32, i32)),
    /// An app flashes on Windows' taskbar.
    Flash(isize),
    Screens,
}

thread_local! {
    /// What the windows were sent. Dealt with between frames, so nothing is done inside a message.
    static EVENTS: RefCell<Vec<(isize, Event)>> = const { RefCell::new(Vec::new()) };
    static PREVIEW: RefCell<Option<Preview>> = const { RefCell::new(None) };
    static HOOK_SAID: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static SHELL_MESSAGE: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

const PAINT_CLASS: &str = "AceRigDock";
const TOUCH_CLASS: &str = "AceRigDockTouch";
const PREVIEW_CLASS: &str = "AceRigDockPreview";

unsafe extern "system" fn on_message(w: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let place = || {
        let mut p = POINT { x: (lp & 0xffff) as i16 as i32, y: (lp >> 16 & 0xffff) as i16 as i32 };
        // Wheel messages have the place on the screen already.
        if message != WM_MOUSEWHEEL {
            windows_sys::Win32::Graphics::Gdi::ClientToScreen(w, &mut p);
        }
        (p.x, p.y)
    };
    let say = |e: Event| {
        // Never waits: if it is taken, this very thread is reading it now, which cannot be.
        EVENTS.with(|q| q.try_borrow_mut().map(|mut q| q.push((w as isize, e))).ok());
        0
    };
    match message {
        // A click on the dock does not take the keyboard from the app one works in.
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => say(Event::Down(Button::Left, place())),
        WM_RBUTTONDOWN => say(Event::Down(Button::Right, place())),
        WM_MBUTTONDOWN => say(Event::Down(Button::Middle, place())),
        WM_LBUTTONUP => say(Event::Up(Button::Left, place())),
        WM_RBUTTONUP => say(Event::Up(Button::Right, place())),
        WM_MBUTTONUP => say(Event::Up(Button::Middle, place())),
        WM_MOUSEWHEEL => say(Event::Wheel((wp >> 16) as i16 as i32, place())),
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_DPICHANGED => {
            say(Event::Screens);
            DefWindowProcW(w, message, wp, lp)
        }
        WM_PAINT => {
            let ours = PREVIEW.with(|p| p.try_borrow().ok().and_then(|p| p.as_ref().filter(|p| p.window() == w as isize).map(|p| p.paint())));
            if ours.is_some() {
                0
            } else {
                DefWindowProcW(w, message, wp, lp)
            }
        }
        WM_SETCURSOR => {
            SetCursor(LoadCursorW(null_mut(), IDC_ARROW));
            1
        }
        m if m != 0 && m == SHELL_MESSAGE.get() => {
            const FLASH: usize = 0x8006;
            if wp == FLASH {
                say(Event::Flash(lp));
            }
            HOOK_SAID.set(true);
            0
        }
        _ => DefWindowProcW(w, message, wp, lp),
    }
}

unsafe extern "system" fn on_change(_: HWINEVENTHOOK, _: u32, _: HWND, object: i32, child: i32, _: u32, _: u32) {
    if object == OBJID_WINDOW && child == 0 {
        HOOK_SAID.set(true);
    }
}

fn register() {
    unsafe {
        for name in [PAINT_CLASS, TOUCH_CLASS, PREVIEW_CLASS] {
            let class = wide(name);
            let mut c: WNDCLASSW = std::mem::zeroed();
            c.lpfnWndProc = Some(on_message);
            c.hInstance = GetModuleHandleW(null());
            c.lpszClassName = class.as_ptr();
            // Fails when it is there from before, which is as good.
            RegisterClassW(&c);
        }
    }
}

fn window(class: &str, title: &str, ex: u32) -> Result<HWND, String> {
    let w = unsafe { CreateWindowExW(ex | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, wide(class).as_ptr(), wide(title).as_ptr(), WS_POPUP, 0, 0, 1, 1, null_mut(), null_mut(), GetModuleHandleW(null()), null()) };
    if w.is_null() {
        return Err("Windows did not open a window for the dock".into());
    }
    Ok(w)
}

/// A window that ends with its owner.
struct Own(HWND);

impl Drop for Own {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.0) };
    }
}

impl Own {
    fn hide(&self) {
        unsafe {
            if IsWindowVisible(self.0) != 0 {
                ShowWindow(self.0, SW_HIDE);
            }
        }
    }

    fn show(&self, r: Rect) {
        unsafe { SetWindowPos(self.0, HWND_TOPMOST, r.0, r.1, r.2 - r.0, r.3 - r.1, SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOSENDCHANGING) };
    }
}

struct Group {
    id: String,
    show: Show,
    cells: Vec<(Cell, Target, usize)>,
    plate: Option<Plate>,
    pieces: Vec<Option<Plate>>,
    ink: [u8; 3],
    previews: bool,
    part: Part,
    grow: Ramp,
    /// Where the pointer last was along the strip, so growth goes away where it was.
    at: f32,
    /// As it is drawn now.
    now: Laid,
    touch: Own,
    touch_at: Option<Rect>,
    far: f32,
}

struct Strip {
    model: super::model::Strip,
    strip: layout::Strip,
    layout: Layout,
    zones: Vec<Option<layout::Span>>,
    groups: Vec<Group>,
    back: Option<Plate>,
    scale: f32,
    halo: f32,
    text: f32,
    canvas: Canvas,
    // After what is drawn on it.
    paint: Own,
    /// What the window covers.
    rect: Rect,
    nodes: Vec<Node>,
    shown: bool,
}

/// What the pointer is on.
#[derive(Clone, Debug, PartialEq)]
struct Spot {
    strip: usize,
    group: usize,
    hit: Hit,
}

struct Desk<'a> {
    painter: Painter,
    strips: Vec<Strip>,
    orders: Orders,
    facts: Arc<Facts>,
    over: Vec<Over>,
    windows: Vec<Window>,
    front: isize,
    screens: Vec<(Rect, bool, f32)>,
    /// Windows that flash, and since when.
    attention: Vec<(isize, u64)>,
    pressed: Option<(Button, Spot)>,
    hover: Option<(Spot, u64)>,
    /// What the preview belongs to, and since when the pointer is off both.
    open: Option<(Spot, Option<u64>)>,
    animate: bool,
    mirrored: bool,
    accent: [u8; 3],
    work: &'a Sender<Job>,
    tray: &'a Sender<TrayJob>,
}

fn run(shared: &Shared, work: &Sender<Job>, tray: &Sender<TrayJob>, up: &Sender<Result<(), String>>) -> Result<(), String> {
    // start reports this one, so the thread does not.
    let failed = |e: String| {
        shared.stop.store(true, Ordering::SeqCst);
        let _ = up.send(Err(e.clone()));
        e
    };
    shared.thread.store(unsafe { GetCurrentThreadId() }, Ordering::SeqCst);
    shared.beat.store(now_ms(), Ordering::SeqCst);
    register();
    let painter = Painter::new().map_err(|e| failed(format!("Windows' compositor is not there: {e}")))?;
    let preview = window(PREVIEW_CLASS, "", 0).map_err(failed)?;
    PREVIEW.with(|p| *p.borrow_mut() = Some(Preview::new(preview)));
    unsafe {
        SHELL_MESSAGE.set(RegisterWindowMessageW(wide("SHELLHOOK").as_ptr()));
        RegisterShellHookWindow(preview);
    }
    let hooks: Vec<HWINEVENTHOOK> = [(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND), (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND), (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE), (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED)]
        .into_iter()
        .map(|(a, b)| unsafe { SetWinEventHook(a, b, null_mut(), Some(on_change), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS) })
        .collect();
    let orders = locked(&shared.orders).take().unwrap_or(Orders { dock: Dock::default(), times: HideOptions::default() });
    let mut desk = Desk {
        painter,
        strips: Vec::new(),
        orders,
        facts: Arc::default(),
        over: Vec::new(),
        windows: Vec::new(),
        front: 0,
        screens: shell::screens(),
        attention: Vec::new(),
        pressed: None,
        hover: None,
        open: None,
        animate: true,
        mirrored: false,
        accent: [0, 0x78, 0xd4],
        work,
        tray,
    };
    let built = desk.build();
    if built.is_err() {
        shared.stop.store(true, Ordering::SeqCst);
    }
    let _ = up.send(built.clone());
    let result = built.and_then(|_| desk.go(shared));
    for h in hooks {
        unsafe { UnhookWinEvent(h) };
    }
    PREVIEW.with(|p| p.borrow_mut().take());
    // The windows go before the painter.
    desk.strips.clear();
    result
}

/// Whether two presses are on the same thing.
fn same(a: &Spot, b: &Spot) -> bool {
    a == b
}

impl Desk<'_> {
    fn go(&mut self, shared: &Shared) -> Result<(), String> {
        let mut looked = 0;
        loop {
            shared.beat.store(now_ms(), Ordering::SeqCst);
            unsafe {
                let mut m: MSG = std::mem::zeroed();
                while PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    if m.message == WM_QUIT {
                        return Ok(());
                    }
                    TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
            if shared.stop.load(Ordering::SeqCst) {
                return Ok(());
            }
            let now = now_ms();
            // Many at once is one look, and not more than one each 50 ms.
            if HOOK_SAID.get() && now >= looked + 50 {
                HOOK_SAID.set(false);
                looked = now;
                let _ = self.work.send(Job::Look);
            }
            self.take(shared)?;
            for (w, e) in EVENTS.with(|q| std::mem::take(&mut *q.borrow_mut())) {
                self.event(w, e, shared)?;
            }
            let busy = match self.frame(now) {
                Ok(busy) => busy,
                // The graphics driver restarted: once more with a new device.
                Err(_) => {
                    self.painter.renew().map_err(|e| format!("the graphics driver is gone: {e}"))?;
                    self.strips.iter_mut().for_each(|s| s.nodes.clear());
                    self.build()?;
                    self.frame(now).map_err(|e| format!("drawing failed: {e}"))?
                }
            };
            unsafe {
                if busy {
                    // Until the screen has shown this one: as many frames as it has.
                    if DwmFlush() != 0 {
                        std::thread::sleep(Duration::from_millis(8));
                    }
                } else {
                    MsgWaitForMultipleObjectsEx(0, null(), IDLE_MS, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                }
            }
        }
    }

    /// Takes over what the other threads found.
    fn take(&mut self, shared: &Shared) -> Result<(), String> {
        let orders = locked(&shared.orders).take();
        let rebuild = orders.is_some();
        if let Some(o) = orders {
            self.orders = o;
        }
        let (pictures, facts, screens, front) = {
            let mut f = locked(&shared.found);
            if !Arc::ptr_eq(&f.facts, &self.facts) {
                self.windows = f.windows.clone();
            }
            (std::mem::take(&mut f.pictures), f.facts.clone(), f.screens.clone(), f.front)
        };
        for (name, p) in pictures {
            self.painter.set_picture(&name, p);
            self.strips.iter_mut().for_each(|s| s.nodes.clear());
        }
        let moved = !screens.is_empty() && screens != self.screens;
        let new = !Arc::ptr_eq(&facts, &self.facts);
        if new {
            self.over = self.windows.iter().filter(|w| !w.minimised && !w.elsewhere).map(|w| Over { rect: w.rect, full: w.full }).collect();
            self.front = front;
            self.attention.retain(|w| w.0 != front && self.windows.iter().any(|x| x.id == w.0));
            self.facts = facts;
        }
        if moved {
            self.screens = screens;
        }
        if rebuild || moved {
            self.build()?;
        } else if new {
            self.refill();
        }
        Ok(())
    }

    /// Makes the strips anew, as after a change on the Dock page. What was in view stays so.
    fn build(&mut self) -> Result<(), String> {
        let was: HashMap<String, (Part, f32)> = self.strips.iter().flat_map(|s| &s.groups).map(|g| (g.id.clone(), (g.part, g.far))).collect();
        self.strips.clear();
        self.close_preview();
        (self.hover, self.pressed) = (None, None);
        self.animate = shell::animations();
        self.mirrored = shell::right_to_left();
        self.accent = crate::windows_tools::accent();
        let failed = |e: windows::core::Error| e.to_string();
        if !self.orders.dock.on {
            return Ok(());
        }
        for (n, (screen, main, scale)) in self.screens.iter().enumerate() {
            for model in self.orders.dock.strips.iter().filter(|s| room::here(s.screens, *main)) {
                let px = |v: u32| v as f32 * scale;
                let text = (px(model.thickness) * 0.22).clamp(11.0 * scale, 15.0 * scale);
                let strip = layout::Strip {
                    edge: model.edge,
                    screen: *screen,
                    thickness: px(model.thickness),
                    margin: px(model.margin),
                    ends: px(model.ends),
                    split: px(model.split),
                    fill: model.fill,
                    icon: px(model.icon),
                    grow: model.grow as f32 / 100.0,
                    reach: px(model.icon) * model.reach as f32 / 10.0,
                    mirrored: self.mirrored,
                    groups: Vec::new(),
                };
                let halo = model.groups.iter().map(|g| &g.skin).chain([&model.skin]).map(|s| s.halo()).max().unwrap_or(0) as f32 * scale;
                let accent = self.accent;
                let look_up = |w: &str| (w == "accent").then_some(accent);
                let back = plate(&model.skin, *scale, &look_up);
                let title = if model.name.is_empty() { "Dock" } else { &model.name };
                let paint = Own(window(PAINT_CLASS, title, WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT)?);
                let on = 1i32;
                unsafe {
                    SetLayeredWindowAttributes(paint.0, 0, 255, LWA_ALPHA);
                    DwmSetWindowAttribute(paint.0, DWMWA_USE_HOSTBACKDROPBRUSH as u32, (&on as *const i32).cast(), 4);
                }
                let canvas = Canvas::new(&self.painter, paint.0 as isize).map_err(failed)?;
                let mut groups = Vec::new();
                for g in &model.groups {
                    let touch = Own(window(TOUCH_CLASS, if g.name.is_empty() { title } else { &g.name }, WS_EX_LAYERED)?);
                    // Not seen, but there for the pointer.
                    unsafe { SetLayeredWindowAttributes(touch.0, 0, 1, LWA_ALPHA) };
                    let id = format!("{n}/{}", g.id);
                    let (part, far) = was.get(&id).copied().unwrap_or_default();
                    let own = plate(&g.skin, *scale, &look_up);
                    let behind = own.as_ref().or(back.as_ref()).map(|p| p.back.ink().0);
                    groups.push(Group {
                        show: g.show.unwrap_or(model.show),
                        cells: Vec::new(),
                        pieces: g.pieces.iter().map(|p| plate(&p.skin, *scale, &look_up)).collect(),
                        plate: own,
                        // Over nothing at all white is the better guess: most desktops are dark.
                        ink: behind.unwrap_or([0xff; 3]),
                        previews: g.pieces.iter().find(|p| p.kind == "apps").is_none_or(|p| p.flag("previews", true)),
                        part,
                        grow: Ramp::default(),
                        at: 0.0,
                        now: Laid::default(),
                        touch,
                        touch_at: None,
                        far,
                        id,
                    });
                }
                self.strips.push(Strip { model: model.clone(), strip, layout: Layout::default(), zones: Vec::new(), groups, back, scale: *scale, halo, text, canvas, paint, rect: (0, 0, 0, 0), nodes: Vec::new(), shown: false });
            }
        }
        self.refill();
        Ok(())
    }

    /// Puts the cells on the strips and lays them out.
    fn refill(&mut self) {
        let (facts, painter) = (self.facts.clone(), &mut self.painter);
        for s in &mut self.strips {
            let side = matches!(s.strip.edge, taskbar::Edge::Left | taskbar::Edge::Right);
            s.strip.groups.clear();
            for (g, model) in s.groups.iter_mut().zip(&s.model.groups) {
                g.cells = pieces::group(&model.pieces, &facts, side);
                for c in &mut g.cells {
                    if let Target::App(id) = &c.1 {
                        let flashes = facts.apps.iter().find(|a| a.id == *id).is_some_and(|a| a.windows.iter().any(|w| self.attention.iter().any(|x| x.0 == *w)));
                        c.0.marks.attention |= flashes;
                    }
                }
                let items = {
                    let size = s.text;
                    let measured: Vec<f32> = g
                        .cells
                        .iter()
                        .map(|(c, _, _)| match &c.face {
                            Face::Text(lines) => {
                                let (w, h) = painter.measure(lines, size);
                                (if side { h } else { w }) + size * 0.8
                            }
                            _ => 0.0,
                        })
                        .collect();
                    g.cells.iter().zip(measured).map(|((c, _, _), len)| item(c, s.strip.icon, s.scale, &|_| len)).collect()
                };
                s.strip.groups.push(layout::Group { place: model.place, gap: model.gap as f32 * s.scale, pad: model.pad as f32 * s.scale, items });
            }
            s.layout = s.strip.lay();
            s.zones = s.strip.zones(&s.layout, SLACK * s.scale);
            s.rect = outer(scene::window(&s.strip, s.halo));
            s.nodes.clear();
        }
    }

    /// One look at the pointer and one frame. True when another has to follow at once.
    fn frame(&mut self, now: u64) -> windows::core::Result<bool> {
        let at = pointer();
        let times = self.orders.times;
        let mut busy = false;
        let mut spot = None;
        // A look round the corner and not more: the mark on the icon stays.
        let news = self.attention.iter().any(|a| now < a.1 + PEEK_MS);
        let visits: Vec<Rect> = if taskbar::visiting() { taskbar::bars_now().into_iter().filter_map(|b| b.rect).collect() } else { Vec::new() };
        let on_preview = PREVIEW.with(|p| p.borrow().as_ref().and_then(|p| p.rect).is_some_and(|r| inside(at, r)));
        for (sn, s) in self.strips.iter_mut().enumerate() {
            let (along, across) = s.strip.point(at);
            let here = inside(at, s.strip.screen);
            let full = full_screen(&self.over, s.strip.screen);
            let whole = s.model.whole_edge && here && across <= EDGE;
            let mut nodes = Vec::new();
            for (gn, g) in s.groups.iter_mut().enumerate() {
                let rest = &s.layout.groups[gn];
                let place = outer(s.strip.rect(rest.span, s.strip.plate()));
                let shown = if g.now.is_empty() { rest } else { &g.now };
                let hit = if here && g.far > 0.0 { s.strip.hit(shown, at) } else { None };
                let held = hit.is_some() || self.open.as_ref().is_some_and(|(o, _)| o.strip == sn && o.group == gn) || self.pressed.as_ref().is_some_and(|(_, p)| p.strip == sn && p.group == gn);
                let around = Around {
                    touching: here && (whole || (across <= EDGE && s.zones[gn].is_some_and(|z| along >= z.0 && along <= z.1))) && !rest.is_empty(),
                    held,
                    covered: covered(&self.over, place),
                    full_screen: full,
                    called: news && g.cells.iter().any(|c| c.0.marks.attention),
                    away: visits.iter().any(|v| overlap(*v, place) > 0),
                };
                let o = g.part.step(now, g.show, around, times, self.animate);
                busy |= o.moving;
                g.far = if rest.is_empty() { 0.0 } else { o.far };
                if let Some(h) = hit {
                    spot = Some(Spot { strip: sn, group: gn, hit: h });
                    g.at = along;
                }
                let strength = g.grow.step(now, hit.is_some(), if self.animate { GROW_MS } else { 0 });
                busy |= g.grow.moving();
                let icons: Vec<bool> = s.strip.groups[gn].items.iter().map(|i| i.icon).collect();
                g.now = s.strip.grown(rest, &icons, g.at, strength);
                if g.far > 0.0 {
                    let cells: Vec<(&Cell, usize)> = g.cells.iter().map(|c| (&c.0, c.2)).collect();
                    scene::Group { id: &g.id, strip: &s.strip, laid: &g.now, cells: &cells, plate: g.plate.as_ref(), pieces: &g.pieces, far: g.far, scale: s.scale, text_size: s.text, ink: g.ink, accent: self.accent }.nodes(s.halo, &mut nodes);
                }
                // The part that takes the pointer. Pushed against the edge it still counts.
                let touch = (g.far >= 1.0).then(|| {
                    let icon = |n: usize| g.now.items.get(n).copied().flatten().map_or(s.strip.icon, |i| i.1 - i.0);
                    let deep = match hit {
                        Some(Hit::Item(n)) => s.strip.plate().1.max(s.strip.across(s.strip.icon, icon(n)).1),
                        _ => s.strip.plate().1,
                    };
                    outer(s.strip.rect(g.now.span, (0.0, deep)))
                });
                if touch != g.touch_at {
                    match touch {
                        Some(r) => g.touch.show(r),
                        None => g.touch.hide(),
                    }
                    g.touch_at = touch;
                }
            }
            // The back of the whole strip comes as far as the group that is furthest out.
            let far = s.groups.iter().map(|g| g.far).fold(0.0, f32::max);
            if let (Some(p), Some(span), true) = (&s.back, s.layout.back, far > 0.0) {
                let rect = layout::slid(s.strip.edge, s.strip.rect(span, s.strip.plate()), scene::travel(&s.strip, s.halo), far);
                nodes.insert(0, Node { id: "strip".into(), rect, opacity: 1.0, what: What::Plate(Box::new(p.clone())) });
            }
            if nodes.is_empty() {
                if std::mem::take(&mut s.shown) {
                    // Gone altogether, so that nothing of ours lies over a game.
                    s.paint.hide();
                    s.nodes.clear();
                }
                continue;
            }
            if nodes != s.nodes {
                s.canvas.show(&mut self.painter, (s.rect.0, s.rect.1), &nodes)?;
                s.nodes = nodes;
                // The pointer may move a thousand times a second: one frame of the screen each.
                busy = true;
            }
            if !std::mem::replace(&mut s.shown, true) {
                s.paint.show(s.rect);
                // Above what is drawn, or the pointer would still find it, but its order counts.
                s.groups.iter_mut().for_each(|g| g.touch_at = None);
                busy = true;
            }
        }
        self.point(now, at, spot, on_preview);
        Ok(busy)
    }

    /// Follows what the pointer rests on, for the labels and previews.
    fn point(&mut self, now: u64, at: (i32, i32), spot: Option<Spot>, on_preview: bool) {
        let _ = at;
        let on_item = spot.filter(|s| matches!(s.hit, Hit::Item(_)));
        if on_item != self.hover.as_ref().map(|h| h.0.clone()) {
            self.hover = on_item.map(|s| (s, now));
        }
        if let Some((open, gone)) = &mut self.open {
            let on_it = on_preview || self.hover.as_ref().is_some_and(|h| h.0 == *open);
            let since = if on_it { None } else { Some(gone.unwrap_or(now)) };
            *gone = since;
            let other = self.hover.as_ref().is_some_and(|h| h.0 != *open);
            if since.is_some_and(|s| now >= s + if other { 80 } else { CROSS_MS }) {
                self.close_preview();
            }
        }
        if let Some((s, since)) = self.hover.clone() {
            // The next one comes at once while one is open.
            if self.open.is_none() && now >= since + PREVIEW_MS && self.pressed.is_none() {
                self.show_preview(&s, false);
            }
        }
    }

    fn close_preview(&mut self) {
        self.open = None;
        PREVIEW.with(|p| p.borrow_mut().as_mut().map(|p| p.hide()));
    }

    fn cell(&self, s: &Spot) -> Option<&(Cell, Target, usize)> {
        let Hit::Item(n) = s.hit else { return None };
        self.strips.get(s.strip)?.groups.get(s.group)?.cells.get(n)
    }

    fn app(&self, id: &str) -> Option<App> {
        self.facts.apps.iter().find(|a| a.id == id).cloned()
    }

    fn show_preview(&mut self, spot: &Spot, asked: bool) {
        let Some((cell, target, _)) = self.cell(spot).cloned() else { return };
        let Hit::Item(n) = spot.hit else { return };
        let s = &self.strips[spot.strip];
        let g = &s.groups[spot.group];
        let Some(span) = g.now.items.get(n).copied().flatten() else { return };
        let icon = s.strip.rect(span, (s.strip.margin, s.strip.plate().1.max(s.strip.across(s.strip.icon, span.1 - span.0).1)));
        let place = |size: (f32, f32)| beside(&s.strip, icon, size, 8.0 * s.scale);
        let windows: Vec<(isize, String)> = match &target {
            Target::App(id) if asked || g.previews => self.app(id).map(|a| a.windows).unwrap_or_default().into_iter().filter_map(|w| self.windows.iter().find(|x| x.id == w)).map(|w| (w.id, w.title.clone())).collect(),
            _ => Vec::new(),
        };
        let screen = s.strip.screen;
        let room = ((screen.2 - screen.0) * 8 / 10, (screen.3 - screen.1) * 8 / 10);
        let column = matches!(s.strip.edge, taskbar::Edge::Left | taskbar::Edge::Right);
        let scale = s.scale;
        PREVIEW.with(|p| {
            let mut p = p.borrow_mut();
            let Some(p) = p.as_mut() else { return };
            if !windows.is_empty() {
                p.show(&windows, column, room, scale, &place);
            } else if !cell.name.is_empty() {
                p.label(&cell.name, scale, &place);
            }
        });
        self.open = Some((spot.clone(), None));
    }

    fn spot_of(&self, window: isize, at: (i32, i32)) -> Option<Spot> {
        self.strips.iter().enumerate().find_map(|(strip, s)| {
            let group = s.groups.iter().position(|g| g.touch.0 as isize == window)?;
            Some(Spot { strip, group, hit: s.strip.hit(&s.groups[group].now, at)? })
        })
    }

    fn event(&mut self, window: isize, e: Event, shared: &Shared) -> Result<(), String> {
        let preview = PREVIEW.with(|p| p.borrow().as_ref().is_some_and(|p| p.window() == window));
        match e {
            Event::Screens => {
                let _ = self.work.send(Job::Look);
                return self.build();
            }
            Event::Flash(w) => {
                if w != self.front && !self.attention.iter().any(|x| x.0 == w) {
                    self.attention.push((w, now_ms()));
                    self.refill();
                }
            }
            Event::Up(b, at) if preview => self.press_preview(b, at),
            Event::Down(b, at) => self.pressed = self.spot_of(window, at).map(|s| (b, s)),
            Event::Up(b, at) => {
                let was = self.pressed.take();
                let Some(spot) = self.spot_of(window, at) else { return Ok(()) };
                // As with any button: let go somewhere else and nothing happens.
                if was.is_some_and(|(with, s)| with == b && same(&s, &spot)) {
                    self.press(&spot, b, at, shared);
                }
            }
            Event::Wheel(by, at) => {
                let Some(spot) = self.spot_of(window, at) else { return Ok(()) };
                let notches = if by.abs() >= 120 { by / 120 } else { by.signum() };
                match self.cell(&spot).map(|c| c.1.clone()) {
                    Some(Target::App(id)) => self.on_app(&id, Press::Wheel(notches), &spot),
                    Some(Target::Tray(id)) => drop(self.tray.send(TrayJob::Act(id, TrayAction::Scroll(notches), at))),
                    _ => {}
                }
            }
        }
        Ok(())
    }

    fn press_preview(&mut self, b: Button, at: (i32, i32)) {
        let Some((spot, _)) = self.open.clone() else { return };
        let chosen = PREVIEW.with(|p| {
            let p = p.borrow();
            let p = p.as_ref()?;
            let r = p.rect?;
            tile_at(&p.tiles, (at.0 - r.0, at.1 - r.1)).and_then(|n| p.shows.get(n).copied())
        });
        let Some(Target::App(id)) = self.cell(&spot).map(|c| c.1.clone()) else { return };
        if let (Some(w), Some(app)) = (chosen, self.app(&id)) {
            let act = if b == Button::Middle { Act::Close(vec![w]) } else { Act::Switch(w) };
            let _ = self.work.send(Job::Do(act, app));
        }
        self.close_preview();
    }

    fn on_app(&mut self, id: &str, press: Press, spot: &Spot) {
        let Some(app) = self.app(id) else { return };
        let piece = self.cell(spot).and_then(|c| self.strips[spot.strip].model.groups[spot.group].pieces.get(c.2)).cloned().unwrap_or_default();
        let act = apps::act(&app, press, self.front, &shell::minimised, piece.word("click", &apps::CLICKS), piece.word("middle", &apps::MIDDLES));
        match act {
            Act::Choose => self.show_preview(spot, true),
            Act::Nothing => {}
            act => {
                self.close_preview();
                let _ = self.work.send(Job::Do(act, app));
            }
        }
    }

    fn press(&mut self, spot: &Spot, b: Button, at: (i32, i32), shared: &Shared) {
        let Some((_, target, _)) = self.cell(spot).cloned() else { return };
        match (target, b) {
            (Target::App(id), Button::Right) => {
                let Some(app) = self.app(&id) else { return };
                let title = |w: isize| self.windows.iter().find(|x| x.id == w).map_or(String::new(), |x| x.title.clone());
                let lines = apps::menu(&app, &title);
                self.close_preview();
                let owner = self.strips[spot.strip].groups[spot.group].touch.0;
                shared.menu.store(true, Ordering::SeqCst);
                let chosen = show_menu(owner, &lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), at);
                shared.beat.store(now_ms(), Ordering::SeqCst);
                shared.menu.store(false, Ordering::SeqCst);
                if let Some(l) = chosen.and_then(|n| lines.get(n)) {
                    let _ = self.work.send(Job::Do(l.act.clone(), app));
                }
            }
            (Target::App(id), b) => {
                let shift = unsafe { GetAsyncKeyState(VK_SHIFT as i32) } < 0;
                let press = match b {
                    Button::Middle => Press::Middle,
                    _ if shift => Press::Another,
                    _ => Press::Left,
                };
                self.on_app(&id, press, spot);
            }
            (Target::Tray(id), b) => {
                let action = match b {
                    Button::Left => TrayAction::LeftClick,
                    Button::Right => TrayAction::RightClick,
                    Button::Middle => TrayAction::MiddleClick,
                };
                self.close_preview();
                let _ = self.tray.send(TrayJob::Act(id, action, at));
            }
            (Target::HiddenTray, _) => drop(self.tray.send(TrayJob::Hidden(at))),
            (Target::Clock, Button::Left) => drop(self.work.send(Job::Panel(SystemPanel::Notifications))),
            (Target::Clock, Button::Right) => drop(self.work.send(Job::Panel(SystemPanel::ClockSettings))),
            (Target::Start, Button::Left) => drop(self.work.send(Job::Start)),
            _ => {}
        }
    }
}

/// Windows' own menu. It has to have the keyboard, so the app in front gets it back when nothing
/// was chosen.
fn show_menu(owner: HWND, lines: &[&str], at: (i32, i32)) -> Option<usize> {
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return None;
        }
        for (n, text) in lines.iter().enumerate() {
            if text.is_empty() {
                AppendMenuW(menu, MF_SEPARATOR, 0, null());
            } else {
                AppendMenuW(menu, MF_STRING, n + 1, wide(text).as_ptr());
            }
        }
        let front = GetForegroundWindow();
        SetForegroundWindow(owner);
        let chosen = TrackPopupMenuEx(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, at.0, at.1, owner, null());
        // Windows asks for this, or the next menu may close by itself.
        PostMessageW(owner, WM_NULL, 0, 0);
        DestroyMenu(menu);
        if chosen <= 0 {
            SetForegroundWindow(front);
            return None;
        }
        Some(chosen as usize - 1)
    }
}
