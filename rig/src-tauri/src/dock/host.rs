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
use super::bin;
use super::click::Way;
use super::grow::{Swell, Times};
use super::ink::{self, Ink, Layer};
use super::keys::{self, Key, Stop};
use super::lanes;
use super::layout::{self, outer, Hit, Laid, Layout};
use super::live::Pulse;
use super::model::{Dock, Pin, Show};
use super::paint::{Canvas, Painter};
use super::pc::{self, Do, Known, Pc};
use super::pieces::{self, Facts, Tap, Target, Then, Tray};
use super::pixels::{Pixels, WIDEST};
use super::press::Sink;
use super::preview::{tile_at, Preview};
use super::reader::{self, Board};
use super::scene::{self, beside, item, plate, Cell, Face, Node, Plate, What};
use super::sharp::LARGEST;
use super::shell::{self, wide, Shell};
use super::show::{covered, full_screen, Around, Over, Part};
use super::signs::{Jump, Ways};
use super::{room, visit, webapp};
use crate::dock_tray::{self, Outcome, SystemPanel, TrayAction, TraySource};
use crate::taskbar::{self, inside, now_ms, overlap, BarNow, HideOptions, Rect};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CLOAK, DWMWA_USE_HOSTBACKDROPBRUSH};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{CreateWaitableTimerExW, GetCurrentThreadId, SetWaitableTimer, WaitForSingleObject, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS};
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, SetFocus, VK_F10, VK_LBUTTON, VK_RBUTTON, VK_SHIFT};
use windows_sys::Win32::UI::Shell::DragAcceptFiles;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// How deep the part of the screen edge is that brings a group out.
const EDGE: f32 = 2.0;
/// And how much further it goes to both sides than the group itself, at 100%.
const SLACK: f32 = 48.0;
/// How often the pointer is looked at while nothing moves, as the hidden taskbar does.
const IDLE_MS: u32 = 25;
/// The pointer rests on something this long before its name is shown,
const LABEL_MS: u64 = 80;
/// and this long on an app before its windows are.
const PREVIEW_MS: u64 = 400;
/// The dock was called by its shortcut, and this long after it still has no window for the keyboard.
const CALL_MS: u64 = 1500;
/// How often what pieces show is looked for while one is in view.
const INFORM_MS: u64 = 1000;
/// It takes this long to cross the gap from an icon to its preview.
const CROSS_MS: u64 = 250;
/// How long an app that wants attention keeps the dock in view.
const PEEK_MS: u64 = 3000;

/// What the dock asks of the rest of Ace Rig.
pub enum Ask {
    Pin(Pin),
    Unpin(String),
    Problem(String),
    /// The sound of an item that the user presses or lets go. The drawing thread asks for it, so
    /// the answer must not wait.
    Click(Way),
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
    /// The colour of Windows' wallpaper, while a look wants it.
    wallpaper: Option<[u8; 3]>,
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
    /// When the worker last got something done.
    work_beat: AtomicU64,
    /// There is something to click on a screen that is there.
    usable: AtomicBool,
    /// Every window of the dock that there is.
    windows: Windows,
    /// What the pieces show. The worker puts it into the facts.
    known: Mutex<Known>,
    /// What is in a folder that was clicked, for the drawing thread to show.
    stack: Mutex<Option<Stack>>,
    /// The shortcut was pressed.
    called: AtomicBool,
    /// For screen readers.
    board: Arc<Board>,
    /// The last request for each picture: one that comes late does not take a newer one's place.
    asked: Mutex<HashMap<String, u64>>,
    /// The wallpaper is being looked at.
    looks_at_wall: AtomicBool,
}

/// The list of a folder, and where to open it.
struct Stack {
    path: String,
    lines: Vec<(String, String)>,
    at: (i32, i32),
}

type Windows = Arc<Mutex<Vec<isize>>>;

impl Pulse for Shared {
    fn beats(&self, now: u64) -> bool {
        const DRAWS: u64 = 5000;
        const WORKS: u64 = 15_000;
        let since = |t: &AtomicU64| now.saturating_sub(t.load(Ordering::SeqCst));
        (self.menu.load(Ordering::SeqCst) || since(&self.beat) < DRAWS) && since(&self.work_beat) < WORKS
    }

    fn over(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    fn usable(&self) -> bool {
        self.usable.load(Ordering::SeqCst)
    }

    fn call(&self) {
        self.called.store(true, Ordering::SeqCst);
        self.wake();
    }

    /// The thread the windows belong to may never read a message again, so nothing here sends one
    /// that waits for it. An opacity of 0 and the cloak are Windows' own doing, and work at once.
    fn disarm(&self) {
        self.stop.store(true, Ordering::SeqCst);
        for w in locked(&self.windows).iter().map(|w| *w as HWND) {
            let on = 1i32;
            unsafe {
                SetLayeredWindowAttributes(w, 0, 0, LWA_ALPHA);
                DwmSetWindowAttribute(w, DWMWA_CLOAK as u32, (&on as *const i32).cast(), 4);
                ShowWindowAsync(w, SW_HIDE);
            }
        }
        super::set_parts(Vec::new());
        self.wake();
    }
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

/// Why a dock did not start, and its threads that may still run.
#[derive(Debug)]
pub struct Failed {
    pub why: String,
    /// Nothing went wrong, it only took too long, as it may right after signing in.
    pub late: bool,
    pub left: Vec<std::thread::JoinHandle<()>>,
}

type Asks = Arc<dyn Fn(Ask) + Send + Sync>;

enum Job {
    /// Something changed: look again.
    Look,
    Orders(Orders),
    Do(Act, App),
    /// Show Start, or one of Windows' panels.
    Start,
    Panel(SystemPanel),
    /// Files were dropped on an app.
    Drop(App, Vec<String>),
    Stop,
}

/// What the thread that knows about the PC is told.
enum Tell {
    /// The pieces that are in view now want to know this. 0 is nothing, and then it sleeps.
    Showing(u32),
    /// All that the layout ever wants to know, to look for once.
    Once(u32),
    /// The towns whose weather the layout shows.
    Towns(Vec<(i32, i32)>),
    Do(Do, (i32, i32)),
    /// Something was done elsewhere: look again.
    Again,
    Stop,
}

enum TrayJob {
    Act(String, TrayAction, (i32, i32)),
    Hidden((i32, i32)),
    Stop,
}

impl Host {
    /// Starts it, and waits until its windows are there. `ended` is called if it stops by itself,
    /// and `news` when `usable` changes. Both must not wait.
    pub fn start(orders: Orders, source: Arc<dyn TraySource>, pc: Arc<dyn Pc>, ask: impl Fn(Ask) + Send + Sync + 'static, ended: impl FnOnce() + Send + 'static, news: impl Fn() + Send + 'static) -> Result<Host, Failed> {
        let shared = Arc::new(Shared { orders: Mutex::new(Some(orders.clone())), beat: AtomicU64::new(now_ms()), work_beat: AtomicU64::new(now_ms()), ..Shared::default() });
        let (work, jobs) = mpsc::channel();
        let (tray, tray_jobs) = mpsc::channel();
        let (tell, told) = mpsc::channel();
        let (up, ready) = mpsc::channel::<Result<(), String>>();
        let ask: Asks = Arc::new(ask);
        let named = |name: &str| std::thread::Builder::new().name(name.into());
        let mut host = Host { shared: shared.clone(), work: work.clone(), threads: Vec::new() };

        // Not one of the threads that a new dock waits for: it has no window, and a player that
        // does not answer may hold it.
        let (s, w, t, a) = (shared.clone(), work.clone(), tell.clone(), ask.clone());
        let informs = named("dock-facts").spawn(move || inform(&s, &pc, told, &t, &w, &a));
        let (s, w) = (shared.clone(), work.clone());
        let a = ask.clone();
        let drawing = named("dock").spawn(move || {
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&s, &w, &tray, &tell, &up, &news, &*a)));
            let _ = (w.send(Job::Stop), tray.send(TrayJob::Stop), tell.send(Tell::Stop));
            s.usable.store(false, Ordering::SeqCst);
            super::set_parts(Vec::new());
            if !s.stop.swap(true, Ordering::SeqCst) {
                match done {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => a(Ask::Problem(e)),
                    Err(_) => a(Ask::Problem("it stopped because of a mistake in it".into())),
                }
                ended();
            }
        });
        let (s, a) = (shared.clone(), ask.clone());
        let worker = named("dock-apps").spawn(move || worker(&s, orders, jobs, &a));
        let (s, w) = (shared.clone(), work);
        let trays = named("dock-tray").spawn(move || tray_worker(&s, &*source, tray_jobs, &w, &ask));
        let mut wrong = informs.err().map(|e| e.to_string());
        for t in [drawing, worker, trays] {
            match t {
                Ok(t) => host.threads.push(t),
                Err(e) => wrong = Some(e.to_string()),
            }
        }
        let mut late = false;
        let up = match wrong {
            Some(e) => Err(e),
            None => ready.recv_timeout(Duration::from_secs(10)).unwrap_or_else(|e| {
                late = e == mpsc::RecvTimeoutError::Timeout;
                Err("its windows did not open".into())
            }),
        };
        match up {
            Ok(()) => Ok(host),
            Err(why) => {
                host.shared.disarm();
                Err(Failed { why, late, left: host.stop() })
            }
        }
    }

    pub fn give(&self, orders: Orders) {
        *locked(&self.shared.orders) = Some(orders.clone());
        let _ = self.work.send(Job::Orders(orders));
        self.shared.wake();
    }

    /// For a look at it without holding on to the host.
    pub fn pulse(&self) -> Arc<dyn Pulse> {
        self.shared.clone()
    }

    /// Takes the dock away. Does not wait long: Ace Rig may be on its way out. Gives the threads
    /// that have not ended yet.
    pub fn stop(self) -> Vec<std::thread::JoinHandle<()>> {
        self.shared.stop.store(true, Ordering::SeqCst);
        let _ = self.work.send(Job::Stop);
        self.shared.wake();
        let begun = Instant::now();
        while begun.elapsed() < Duration::from_millis(800) && self.threads.first().is_some_and(|t| !t.is_finished()) {
            std::thread::sleep(Duration::from_millis(5));
        }
        if self.threads.first().is_some_and(|t| !t.is_finished()) {
            // It hangs, and its windows would go on taking clicks.
            self.shared.disarm();
        }
        self.threads.into_iter().filter(|t| !t.is_finished()).collect()
    }
}
// ---------- the worker ----------

/// Loads a picture on a thread that may wait, and hands it to the drawing thread.
fn load(shared: &Arc<Shared>, key: String, far: bool, how: impl FnOnce() -> Option<Pixels> + Send + 'static) {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    locked(&shared.asked).insert(key.clone(), n);
    let shared = shared.clone();
    let lane = if far { &lanes::FAR } else { &lanes::NEAR };
    lane.run(move || {
        #[cfg(test)]
        tests::each_picture(far);
        if shared.over() {
            return;
        }
        let Some(p) = how() else { return };
        if locked(&shared.asked).get(&key) == Some(&n) {
            locked(&shared.found).pictures.push((key, p));
            shared.wake();
        }
    });
}

/// Whether a picture has to be made: never yet, or for another size or from another file than now.
/// It counts as made from here on, even when none is found: asking each round would not help.
fn anew(sent: &mut HashMap<String, (String, u32)>, key: &str, own: &str, side: u32) -> bool {
    let now = (own.to_string(), side);
    sent.get(key) != Some(&now) && {
        sent.insert(key.into(), now);
        true
    }
}

fn worker(shared: &Arc<Shared>, orders: Orders, jobs: mpsc::Receiver<Job>, ask: &Asks) {
    #[cfg(test)]
    tests::enter();
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    let mut dock = orders.dock;
    let (mut shell, mut order) = (Shell::default(), Vec::new());
    let mut sent: HashMap<String, (String, u32)> = HashMap::new();
    let mut looked: HashMap<String, Instant> = HashMap::new();
    let mut names: HashMap<String, String> = HashMap::new();
    let wall: Arc<Mutex<shell::Wall>> = Arc::default();
    let mut ways = Ways::default();
    let beat = || shared.work_beat.store(now_ms(), Ordering::SeqCst);
    while !shared.stop.load(Ordering::SeqCst) {
        beat();
        #[cfg(test)]
        tests::each_look();
        let windows = shell.windows();
        let front = shell::front();
        let screens = shell::screens();
        room::want(room::plan(&dock, &screens));
        let mut all = apps::merge(&dock.pins, &windows, front, &[], &mut order, false);
        ways.look(&windows);
        for a in &mut all {
            a.progress = ways.of(&windows.iter().filter(|w| a.windows.contains(&w.id)).collect::<Vec<_>>());
        }
        let scale = screens.iter().map(|s| s.2).fold(1.0, f32::max);
        // The size an icon grows to, and twice that for what is made smaller from there: it is
        // sharp at every size then.
        let side = dock.strips.iter().map(|s| s.icon as f32 * s.grow as f32 / 100.0 * scale).fold(16.0, f32::max).ceil().min(LARGEST as f32) as u32;
        let keep = (side * 2).min(LARGEST);
        let mut pictures = Vec::new();
        for a in &mut all {
            let pin = dock.pins.iter().find(|p| apps::same(&p.id, &a.id));
            if !pin.is_some_and(|p| !p.name.is_empty()) {
                a.name = names.entry(a.id.clone()).or_insert_with(|| shell::name(&a.id).unwrap_or_else(|| a.name.clone())).clone();
            }
            let own = pin.map_or("", |p| p.icon.as_str());
            let key = pieces::app_picture(&a.id);
            // Firefox may write a web app's picture into its store only later.
            const AGAIN: Duration = Duration::from_secs(600);
            if webapp::missing(&a.id) && looked.get(&a.id).is_none_or(|t| t.elapsed() > AGAIN) && looked.insert(a.id.clone(), Instant::now()).is_some() {
                sent.remove(&key);
            }
            if !anew(&mut sent, &key, own, side) {
                continue;
            }
            let (id, path, own) = (a.id.clone(), a.path.clone(), own.to_string());
            load(shared, key, shell::far(&path) || shell::far(&own), move || shell::picture(&id, &path, &own, keep));
            beat();
        }
        // The Start sign in both its tones: which is shown depends on what is behind it.
        for light in [true, false] {
            let name = scene::start_picture(light);
            if anew(&mut sent, name, "", side) {
                pictures.push((name.into(), pieces::start_mark(keep, light)));
            }
        }
        // The same for the bin, empty and full.
        let bins = || dock.strips.iter().flat_map(|s| &s.groups).flat_map(|g| &g.pieces).filter(|p| p.kind == "bin");
        if bins().any(|p| !pieces::plain_bin(p)) {
            for (full, light) in [(false, true), (false, false), (true, true), (true, false)] {
                let name = scene::bin_sign(full, light);
                if anew(&mut sent, name, "", side) {
                    pictures.push((name.into(), bin::mark(keep, full, light)));
                }
            }
        }
        // Behind strips and groups. One that is no longer used is asked for anew if it comes back.
        let backs: Vec<&String> = dock.skins().map(|s| &s.picture).filter(|p| !p.is_empty()).collect();
        sent.retain(|key, _| !key.starts_with(scene::BACK_PICTURES) || backs.iter().any(|b| scene::back_picture(b) == *key));
        for path in backs {
            let key = scene::back_picture(path);
            if sent.insert(key.clone(), (String::new(), WIDEST)).is_none() {
                let path = path.clone();
                load(shared, key, shell::far(&path), move || shell::photo(&path, WIDEST));
            }
        }
        if dock.skins().any(|s| s.uses("wallpaper")) {
            // It may be on a drive that is away. Only one look at a time.
            if !shared.looks_at_wall.swap(true, Ordering::SeqCst) {
                let (shared, wall) = (shared.clone(), wall.clone());
                lanes::FAR.run(move || {
                    let colour = {
                        let mut w = locked(&wall);
                        w.look(now_ms());
                        w.colour
                    };
                    if std::mem::replace(&mut locked(&shared.found).wallpaper, colour) != colour {
                        shared.wake();
                    }
                    shared.looks_at_wall.store(false, Ordering::SeqCst);
                });
            }
        }
        let known = locked(&shared.known).clone();
        // Folders, and Windows' own Recycle Bin as it is now.
        let pieces = || dock.strips.iter().flat_map(|s| &s.groups).flat_map(|g| &g.pieces);
        let plain = known.bin.filter(|_| bins().any(pieces::plain_bin));
        let of_shell = pieces().filter_map(pieces::folder_of).map(|path| (pieces::folder_picture(path), path)).chain(plain.map(|full| (pieces::bin_picture(full).to_string(), pieces::BIN)));
        for (key, path) in of_shell {
            if anew(&mut sent, &key, "", side) {
                let path = path.to_string();
                // A folder has to be one, or its picture could be that of any file.
                load(shared, key, shell::far(&path), move || (path == pieces::BIN || std::path::Path::new(&path).is_dir()).then(|| shell::picture("", &path, "", keep)).flatten());
            }
        }
        for sky in known.weather.iter().filter_map(|r| r.now.as_ref()?.sky) {
            let key = sky.picture();
            if anew(&mut sent, &key, "", side) {
                pictures.push((key, sky.draw(side)));
            }
        }
        let tray: Vec<Tray> = locked(&shared.tray).iter().map(|t| Tray { id: t.id.clone(), name: t.tooltip.clone(), hidden: t.place == dock_tray::Place::Hidden }).collect();
        let facts = Facts { apps: all, tray, clock: shell::clock(true), known };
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
            beat();
            match job {
                Ok(Job::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(Job::Orders(o)) => dock = o.dock,
                Ok(Job::Do(act, app)) => carry_out(act, &app, &dock, &windows, ask),
                Ok(Job::Start) => {
                    if let Err(e) = shell::open_start() {
                        ask(Ask::Problem(e));
                    }
                }
                Ok(Job::Panel(p)) => aside(ask, move || dock_tray::open_system(p)),
                Ok(Job::Drop(app, files)) => {
                    let pin = pin_of(&dock, &app);
                    aside(ask, move || open_with(&pin, &files));
                }
                Ok(Job::Look) => {}
                Err(RecvTimeoutError::Timeout) => break,
            }
            job = jobs.try_recv().map_err(|_| RecvTimeoutError::Timeout);
        }
    }
}

/// Does what may wait for others on a thread of its own: a program on a drive that is away, or a
/// question of Windows' own, would hold up the worker.
fn aside(ask: &Asks, what: impl FnOnce() -> Result<(), String> + Send + 'static) {
    let (ask, again) = (ask.clone(), ask.clone());
    let made = std::thread::Builder::new().name("dock-launch".into()).spawn(move || {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        }
        if let Err(e) = what() {
            ask(Ask::Problem(e));
        }
        unsafe { windows::Win32::System::Com::CoUninitialize() };
    });
    if let Err(e) = made {
        again(Ask::Problem(e.to_string()));
    }
}

/// Looks for what the pieces in view show, and does what is pressed on them. With none in view
/// it waits without a clock, so a hidden dock costs nothing here.
fn inform(shared: &Arc<Shared>, pc: &Arc<dyn Pc>, told: mpsc::Receiver<Tell>, tell: &Sender<Tell>, work: &Sender<Job>, ask: &Asks) {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    let (mut known, mut showing) = (Known::default(), 0);
    loop {
        let first = if showing == 0 { told.recv().map_err(|_| RecvTimeoutError::Disconnected) } else { told.recv_timeout(Duration::from_millis(INFORM_MS)) };
        let mut once = 0;
        // Everything that waits, and then one look.
        let mut next = match first {
            Ok(t) => Some(t),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        while let Some(t) = next {
            match t {
                Tell::Stop => return,
                Tell::Showing(needs) => showing = needs,
                Tell::Once(needs) => once |= needs,
                Tell::Again => {}
                Tell::Towns(all) => pc.towns(all),
                Tell::Do(Do::Folder { path, newest }, at) => {
                    let shared = shared.clone();
                    aside(ask, move || {
                        let lines = pc::stack(&path, newest)?;
                        *locked(&shared.stack) = Some(Stack { path, lines, at });
                        shared.wake();
                        Ok(())
                    });
                }
                Tell::Do(what, _) if what.at_once() => {
                    if let Err(e) = pc.act(what) {
                        ask(Ask::Problem(e));
                    }
                }
                Tell::Do(what, _) => {
                    let (pc, tell) = (pc.clone(), tell.clone());
                    aside(ask, move || {
                        let done = pc.act(what);
                        let _ = tell.send(Tell::Again);
                        done
                    });
                }
            }
            next = told.try_recv().ok();
        }
        if shared.stop.load(Ordering::SeqCst) {
            return;
        }
        if showing | once == 0 {
            continue;
        }
        let was = known.clone();
        pc.look(showing | once, &mut known);
        if known != was {
            *locked(&shared.known) = known.clone();
            let _ = work.send(Job::Look);
        }
    }
}

fn open_with(pin: &Pin, files: &[String]) -> Result<(), String> {
    #[cfg(test)]
    if tests::dropped_on(pin, files) {
        return Ok(());
    }
    shell::open_with(pin, files)
}

fn pin_of(dock: &Dock, app: &App) -> Pin {
    dock.pins.iter().find(|p| apps::same(&p.id, &app.id)).cloned().unwrap_or_else(|| Pin { id: app.id.clone(), name: app.name.clone(), path: app.path.clone(), ..Pin::default() })
}

fn launch(pin: &Pin) -> Result<(), String> {
    // A test never starts a program.
    #[cfg(test)]
    if let Some(done) = tests::launched(pin) {
        return done;
    }
    shell::start(pin)
}

fn carry_out(act: Act, app: &App, dock: &Dock, windows: &[Window], ask: &Asks) {
    let pin = || pin_of(dock, app);
    // A window may have closed since, and its number may be another's by now.
    let still = |w: &isize| windows.iter().any(|x| x.id == *w && apps::same(&x.app, &app.id));
    match act {
        Act::Start => {
            let pin = pin();
            aside(ask, move || launch(&pin));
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

fn tray_worker(shared: &Shared, source: &dyn TraySource, jobs: mpsc::Receiver<TrayJob>, work: &Sender<Job>, ask: &Asks) {
    #[cfg(test)]
    tests::enter();
    let changes = source.watch();
    let me = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let mut drawn: HashMap<String, usize> = HashMap::new();
    let mut first = true;
    loop {
        // More than one change at a time is one look.
        if changes.try_iter().count() > 0 || std::mem::take(&mut first) {
            let mut icons = source.icons();
            icons.retain(|i| pieces::ours(&i.program, &i.tooltip, &me) != pieces::Ours::Chart);
            let mut pictures = Vec::new();
            for i in &icons {
                // Windows keeps one frame of the mark, taken at any moment of its glitch.
                let saved = i.picture.as_ref().filter(|_| pieces::ours(&i.program, &i.tooltip, &me) == pieces::Ours::No);
                let version = saved.map_or(1, |p| Arc::as_ptr(p) as usize);
                if drawn.insert(i.id.clone(), version) == Some(version) {
                    continue;
                }
                let own = saved.and_then(|p| Pixels::from_png(p)).or_else(|| shell::picture("", &i.program, "", LARGEST));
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
    // A private desktop has no pointer, and the real one is the user's.
    #[cfg(test)]
    return tests::pointer();
    #[cfg(not(test))]
    real_pointer()
}

#[cfg_attr(test, allow(dead_code))]
fn real_pointer() -> (i32, i32) {
    let mut p = POINT { x: i32::MIN, y: i32::MIN };
    unsafe { GetCursorPos(&mut p) };
    (p.x, p.y)
}

/// Whether the main button of the mouse is down now, whichever window that is told to. For Windows'
/// question a mouse with its buttons swapped still has them where they are.
fn left_down() -> bool {
    // The tests press by message only.
    #[cfg(test)]
    return true;
    #[cfg(not(test))]
    unsafe {
        GetAsyncKeyState(if GetSystemMetrics(SM_SWAPBUTTON) != 0 { VK_RBUTTON } else { VK_LBUTTON } as i32) < 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Button {
    Left,
    Right,
    Middle,
}

#[derive(Clone, Debug)]
enum Event {
    /// A key, and whether Shift is down.
    Key(u16, bool),
    /// The keyboard went to another program.
    Unfocus,
    Drop(Vec<String>, (i32, i32)),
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
    /// What screen readers are told.
    static BOARD: RefCell<Option<Arc<Board>>> = const { RefCell::new(None) };
}

const PAINT_CLASS: &str = "AceRigDock";
const TOUCH_CLASS: &str = "AceRigDockTouch";
const PREVIEW_CLASS: &str = "AceRigDockPreview";
/// All of them. The window tools know the dock by these.
pub const CLASSES: [&str; 3] = [PAINT_CLASS, TOUCH_CLASS, PREVIEW_CLASS];

fn is_touch(w: HWND) -> bool {
    let mut b = [0u16; 32];
    let n = unsafe { GetClassNameW(w, b.as_mut_ptr(), 32) }.max(0) as usize;
    String::from_utf16_lossy(&b[..n]) == TOUCH_CLASS
}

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
        // F10 comes as a menu key. Alt+F4 and the like are not for the dock.
        WM_KEYDOWN => say(Event::Key(wp as u16, GetAsyncKeyState(VK_SHIFT as i32) < 0)),
        WM_SYSKEYDOWN if wp == VK_F10 as usize => say(Event::Key(wp as u16, GetAsyncKeyState(VK_SHIFT as i32) < 0)),
        WM_CLOSE => 0,
        // From one group to the next it stays with the dock.
        WM_KILLFOCUS if !is_touch(wp as HWND) => say(Event::Unfocus),
        WM_DROPFILES => {
            let (files, at) = shell::dropped(wp, w);
            say(Event::Drop(files, at))
        }
        WM_GETOBJECT if is_touch(w) => {
            let board = BOARD.with(|b| b.try_borrow().ok().and_then(|b| b.clone()));
            board.and_then(|b| reader::answer(&b, w as isize, wp, lp)).unwrap_or_else(|| DefWindowProcW(w, message, wp, lp))
        }
        WM_DESTROY if is_touch(w) => {
            reader::let_go(w as isize);
            0
        }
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
        for name in CLASSES {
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

/// A window that ends with its owner, and is in the list for as long as it is there.
struct Own(HWND, Windows);

impl Drop for Own {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.0) };
        locked(&self.1).retain(|w| *w != self.0 as isize);
    }
}

impl Own {
    fn new(list: &Windows, w: HWND) -> Own {
        locked(list).push(w as isize);
        Own(w, list.clone())
    }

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
    ink: Ink,
    /// One for each cell.
    inks: Vec<Ink>,
    previews: bool,
    /// What its pieces want to know while they are in view.
    needs: u32,
    part: Part,
    grow: Swell,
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

/// The dock has the keyboard, or is about to.
struct Keys {
    /// What had it before.
    front: isize,
    /// When it is given up if nothing has come of it.
    until: u64,
    ours: bool,
    /// The group and the cell it is on.
    at: Option<(String, String)>,
}

fn key_of(c: &(Cell, Target, usize)) -> String {
    format!("{}-{}", c.2, c.0.key)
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
    /// The item that is down under a press, or on its way up again.
    sink: Option<(Spot, Sink)>,
    /// The way down was heard and the way up not yet.
    owed: bool,
    hover: Option<(Spot, u64)>,
    /// Pressed, so its preview does not come up again until the pointer has been elsewhere.
    quiet: Option<Spot>,
    /// What the preview belongs to, and since when the pointer is off both.
    open: Option<(Spot, Option<u64>)>,
    /// The name in it, while that is all it shows.
    label: Option<String>,
    jumps: Vec<Jump>,
    keys: Option<Keys>,
    /// What the pieces in view want to know, as it was last told.
    needs: u32,
    animate: bool,
    mirrored: bool,
    accent: [u8; 3],
    wallpaper: Option<[u8; 3]>,
    work: &'a Sender<Job>,
    tray: &'a Sender<TrayJob>,
    tell: &'a Sender<Tell>,
    shared: &'a Shared,
    news: &'a dyn Fn(),
    ask: &'a dyn Fn(Ask),
    /// When the full-screen windows were last looked for, and the screen the one in front fills.
    looked_full: u64,
    filled: Option<Rect>,
}

fn run(shared: &Shared, work: &Sender<Job>, tray: &Sender<TrayJob>, tell: &Sender<Tell>, up: &Sender<Result<(), String>>, news: &dyn Fn(), ask: &dyn Fn(Ask)) -> Result<(), String> {
    #[cfg(test)]
    tests::enter();
    // start reports this one, so the thread does not.
    let failed = |e: String| {
        shared.stop.store(true, Ordering::SeqCst);
        let _ = up.send(Err(e.clone()));
        e
    };
    shared.thread.store(unsafe { GetCurrentThreadId() }, Ordering::SeqCst);
    shared.beat.store(now_ms(), Ordering::SeqCst);
    shared.board.thread.store(unsafe { GetCurrentThreadId() }, Ordering::SeqCst);
    BOARD.with(|b| *b.borrow_mut() = Some(shared.board.clone()));
    // Nothing is typed here. With text input on, taking the keyboard for a menu can take 2 seconds,
    // and it can only be put off before the first window.
    #[link(name = "imm32")]
    extern "system" {
        fn ImmDisableIME(thread: u32) -> i32;
    }
    unsafe { ImmDisableIME(0) };
    register();
    let painter = Painter::new().map_err(|e| failed(format!("Windows' compositor is not there: {e}")))?;
    let preview = window(PREVIEW_CLASS, "", 0).map_err(failed)?;
    locked(&shared.windows).push(preview as isize);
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
        sink: None,
        owed: false,
        hover: None,
        quiet: None,
        open: None,
        label: None,
        jumps: Vec::new(),
        keys: None,
        needs: 0,
        animate: true,
        mirrored: false,
        accent: [0, 0x78, 0xd4],
        wallpaper: None,
        work,
        tray,
        tell,
        shared,
        news,
        ask,
        looked_full: 0,
        filled: None,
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

/// Waits from one frame to the next, at the rate of the fastest screen. A timer rather than
/// DwmFlush: that waits until Windows has something to compose, which with the screen off may be
/// never, and would look like a hang.
struct Frames {
    timer: isize,
    /// In units of 100 ns.
    each: i64,
    next: Instant,
}

impl Frames {
    fn new() -> Frames {
        let timer = unsafe { CreateWaitableTimerExW(null(), null(), CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS) } as isize;
        Frames { timer, each: 10_000_000 / shell::refresh_rate() as i64, next: Instant::now() }
    }

    fn wait(&mut self) {
        let each = Duration::from_nanos(self.each as u64 * 100);
        let now = Instant::now();
        // Kept in step, so a late frame does not make the next ones late too.
        self.next = (self.next + each).max(now);
        if self.next > now + each {
            self.next = now + each;
        }
        let left = self.next - now;
        let due = -(left.as_nanos() as i64 / 100);
        unsafe {
            if due < 0 && (self.timer == 0 || SetWaitableTimer(self.timer as _, &due, 0, None, null(), 0) == 0 || WaitForSingleObject(self.timer as _, 100) != 0) {
                std::thread::sleep(left);
            }
        }
    }
}

impl Drop for Frames {
    fn drop(&mut self) {
        if self.timer != 0 {
            unsafe { windows_sys::Win32::Foundation::CloseHandle(self.timer as _) };
        }
    }
}

fn text_size(thickness: f32, scale: f32) -> f32 {
    (thickness * 0.22).clamp(11.0 * scale, 15.0 * scale)
}

impl Desk<'_> {
    fn go(&mut self, shared: &Shared) -> Result<(), String> {
        let mut looked = 0;
        let mut frames = Frames::new();
        let mut asked = 0;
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
            #[cfg(test)]
            tests::each_round();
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
            for (w, key) in shared.board.pressed() {
                self.press_by_key(w, &key, shared);
            }
            // Not in one line: that would hold the lock while the menu is open.
            let stack = locked(&shared.stack).take();
            if let Some(stack) = stack {
                self.show_stack(stack, shared);
            }
            self.keyboard(now, shared);
            // Drawing only what changes, a dock at rest would never notice that its device is gone,
            // and stay as an empty place.
            let gone = now >= asked + 1000 && {
                asked = now;
                self.painter.lost()
            };
            let drawn = if gone { None } else { self.frame(now).ok() };
            let busy = match drawn {
                Some(busy) => busy,
                // The graphics driver restarted: once more with a new device.
                None => {
                    self.painter.renew().map_err(|e| format!("the graphics driver is gone: {e}"))?;
                    self.build()?;
                    self.frame(now).map_err(|e| format!("drawing failed: {e}"))?
                }
            };
            unsafe {
                if busy {
                    frames.wait();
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
        let (pictures, facts, screens, front, wallpaper) = {
            let mut f = locked(&shared.found);
            if !Arc::ptr_eq(&f.facts, &self.facts) {
                self.windows = f.windows.clone();
            }
            (std::mem::take(&mut f.pictures), f.facts.clone(), f.screens.clone(), f.front, f.wallpaper)
        };
        let mut backs = false;
        for (name, p) in pictures {
            backs |= name.starts_with(scene::BACK_PICTURES);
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
            let now = now_ms();
            for j in &mut self.jumps {
                j.sees(self.facts.apps.iter().find(|a| a.id == j.app).map_or(0, |a| a.windows.len()), now);
            }
        }
        if moved {
            self.screens = screens;
        }
        let tinted = std::mem::replace(&mut self.wallpaper, wallpaper) != wallpaper;
        if rebuild || moved || tinted {
            self.build()?;
        } else if new || backs {
            // A picture behind text decides the colour of the text.
            self.refill();
        }
        Ok(())
    }

    /// Makes the strips anew, as after a change on the Dock page. What was in view stays so.
    fn build(&mut self) -> Result<(), String> {
        let was: HashMap<String, (Part, f32)> = self.strips.iter().flat_map(|s| &s.groups).map(|g| (g.id.clone(), (g.part, g.far))).collect();
        self.strips.clear();
        self.close_preview();
        (self.hover, self.pressed, self.sink) = (None, None, None);
        // Its windows go, and the one that had the keyboard with them.
        self.leave(true);
        self.animate = shell::animations();
        self.mirrored = shell::right_to_left();
        self.accent = crate::windows_tools::accent();
        let failed = |e: windows::core::Error| e.to_string();
        let dock = &self.orders.dock;
        self.painter.keep_pictures(|name| !name.starts_with(scene::BACK_PICTURES) || dock.on && dock.skins().any(|s| scene::back_picture(&s.picture) == name));
        if !self.orders.dock.on {
            self.report();
            return Ok(());
        }
        for (n, (screen, main, scale)) in self.screens.iter().enumerate() {
            for model in self.orders.dock.strips.iter().filter(|s| room::here(s.screens, *main)) {
                // Whole pixels, so that pictures at rest lie on them and are not spread over two.
                let px = |v: u32| (v as f32 * scale).round();
                let text = text_size(px(model.thickness), *scale);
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
                let (accent, wallpaper) = (self.accent, self.wallpaper);
                let look_up = |w: &str| match w {
                    "accent" => Some(accent),
                    "wallpaper" => wallpaper,
                    _ => None,
                };
                let back = plate(&model.skin, *scale, &look_up);
                let title = if model.name.is_empty() { "Dock" } else { &model.name };
                let paint = Own::new(&self.shared.windows, window(PAINT_CLASS, title, WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT)?);
                let on = 1i32;
                unsafe {
                    SetLayeredWindowAttributes(paint.0, 0, 255, LWA_ALPHA);
                    DwmSetWindowAttribute(paint.0, DWMWA_USE_HOSTBACKDROPBRUSH as u32, (&on as *const i32).cast(), 4);
                }
                let canvas = Canvas::new(&self.painter, paint.0 as isize).map_err(failed)?;
                let mut groups = Vec::new();
                for g in &model.groups {
                    let touch = Own::new(&self.shared.windows, window(TOUCH_CLASS, if g.name.is_empty() { title } else { &g.name }, WS_EX_LAYERED)?);
                    // Not seen, but there for the pointer.
                    unsafe { SetLayeredWindowAttributes(touch.0, 0, 1, LWA_ALPHA) };
                    let id = format!("{n}/{}", g.id);
                    let (part, far) = was.get(&id).copied().unwrap_or_default();
                    let own = plate(&g.skin, *scale, &look_up);
                    if g.pieces.iter().any(|p| p.kind == "apps") {
                        unsafe { DragAcceptFiles(touch.0, 1) };
                    }
                    groups.push(Group {
                        show: g.show.unwrap_or(model.show),
                        cells: Vec::new(),
                        pieces: g.pieces.iter().map(|p| plate(&p.skin, *scale, &look_up)).collect(),
                        plate: own,
                        ink: ink::PLAIN,
                        inks: Vec::new(),
                        needs: g.pieces.iter().fold(0, |all, p| all | pieces::needs(p)),
                        previews: g.pieces.iter().find(|p| p.kind == "apps").is_none_or(|p| p.flag("previews", true)),
                        part,
                        grow: Swell::default(),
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
        let all = self.strips.iter().flat_map(|s| &s.groups).fold(0, |all, g| all | g.needs);
        let _ = self.tell.send(Tell::Towns(self.orders.dock.towns()));
        // The weather is asked for elsewhere, so only once it is in view.
        let all = all & !pc::need::WEATHER;
        if all != 0 {
            let _ = self.tell.send(Tell::Once(all));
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
            }
            // Down a side a line of text is as wide as the strip lets it be: a long date is
            // written smaller rather than cut off.
            s.text = text_size(s.strip.thickness, s.scale);
            if side {
                let lines = s.groups.iter().flat_map(|g| &g.cells).filter_map(|c| if let Face::Text(l) = &c.0.face { Some(l) } else { None });
                let widest = lines.map(|l| painter.measure(l, s.text).0).fold(0.0, f32::max);
                let room = s.strip.thickness - 8.0 * s.scale;
                if widest > room {
                    s.text = (s.text * room / widest).max(7.0 * s.scale);
                }
            }
            for (g, model) in s.groups.iter_mut().zip(&s.model.groups) {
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
                s.strip.groups.push(layout::Group { place: model.place, gap: (model.gap as f32 * s.scale).round(), pad: (model.pad as f32 * s.scale).round(), items });
            }
            s.layout = s.strip.lay();
            s.zones = s.strip.zones(&s.layout, SLACK * s.scale);
            // Room for a jump and for the number on a corner.
            s.rect = outer(scene::window(&s.strip, s.halo.max(s.strip.icon * scene::JUMP)));
            s.nodes.clear();
            for (g, laid) in s.groups.iter_mut().zip(&s.layout.groups) {
                let picture = |p: &Plate| p.picture.as_ref().and_then(|n| painter.pixels(n));
                let mut base = Vec::new();
                if let (Some(p), Some(span)) = (&s.back, s.layout.back) {
                    base.push((p.clone(), s.strip.rect(span, s.strip.plate()), picture(p)));
                }
                let whole = s.strip.rect(laid.span, s.strip.plate());
                if let Some(p) = &g.plate {
                    base.push((p.clone(), whole, picture(p)));
                }
                let read = |all: &[(Plate, layout::RectF, Option<Arc<Pixels>>)], area| ink::over(&all.iter().map(|l| Layer { plate: &l.0, rect: l.1, picture: l.2.as_deref() }).collect::<Vec<_>>(), area);

                let ink = read(&base, whole);
                let mut inks = Vec::with_capacity(g.cells.len());
                for (n, (c, _, piece)) in g.cells.iter().enumerate() {
                    let span = laid.items.get(n).copied().flatten();
                    inks.push(match (&c.face, span) {
                        (Face::Text(_) | Face::Sign(_) | Face::Start(_) | Face::Bin(..), Some(span)) => {
                            let mut all = base.clone();
                            if let Some(p) = g.pieces.get(*piece).and_then(|p| p.as_ref()) {
                                let spans = g.cells.iter().zip(&laid.items).filter(|(c, _)| c.2 == *piece).filter_map(|(_, s)| *s);
                                if let Some((along, across)) = scene::around_piece(&s.strip, s.scale, spans) {
                                    all.push((p.clone(), s.strip.rect(along, across), picture(p)));
                                }
                            }
                            read(&all, s.strip.rect(span, s.strip.plate()))
                        }
                        _ => ink,
                    });
                }
                (g.ink, g.inks) = (ink, inks);
            }
        }
        self.report();
    }

    /// Says whether the dock can take the place of Windows' taskbar: on a screen that is there, it
    /// has a way to the apps. A hidden group counts, since it comes at a touch of its edge, and so
    /// does one that has no app to show right now.
    fn report(&self) {
        let now = self.strips.iter().flat_map(|s| &s.model.groups).flat_map(|g| &g.pieces).any(|p| matches!(p.kind.as_str(), "apps" | "launcher"));
        if self.shared.usable.swap(now, Ordering::SeqCst) != now {
            (self.news)();
        }
    }

    /// Which windows fill a screen, by the rules of the hidden taskbar. A window can do so where it
    /// stands, which nothing tells, so this looks for itself.
    fn look_full(&mut self, now: u64) {
        const EACH_MS: u64 = 100;
        if now < self.looked_full + EACH_MS {
            return;
        }
        self.looked_full = now;
        let mut all: Vec<isize> = self.windows.iter().filter(|w| !w.minimised && !w.elsewhere).map(|w| w.id).collect();
        let front = shell::front();
        // It may be one without a button, as many games are.
        all.push(front);
        let filling = taskbar::filling(&all);
        self.filled = filling.iter().find(|f| f.0 == front).map(|f| f.1);
        for (o, id) in self.over.iter_mut().zip(&all) {
            match filling.iter().find(|f| f.0 == *id) {
                Some(f) => (o.rect, o.full) = (f.1, true),
                None => o.full = false,
            }
        }
    }
    /// One look at the pointer and one frame. True when another has to follow at once.
    fn frame(&mut self, now: u64) -> windows::core::Result<bool> {
        let at = pointer();
        let times = self.orders.times;
        let mut busy = false;
        let mut spot = None;
        let mut parts = Vec::new();
        self.look_full(now);
        if !self.animate {
            self.jumps.clear();
        }
        self.jumps.retain(|j| j.height(now).is_some());
        let mut needs = 0;
        // Let go beside the dock, and no window of ours is told of it.
        let pressing = self.pressed.as_ref().filter(|p| p.0 == Button::Left && left_down()).map(|p| p.1.clone());
        if pressing.is_none() {
            self.let_go();
        }
        // A look round the corner and not more: the mark on the icon stays.
        let news = self.attention.iter().any(|a| now < a.1 + PEEK_MS);
        let visits: Vec<Rect> = if taskbar::visiting() { taskbar::bars_now().into_iter().filter_map(|b| b.rect).collect() } else { Vec::new() };
        let on_preview = self.label.is_none() && PREVIEW.with(|p| p.borrow().as_ref().and_then(|p| p.rect).is_some_and(|r| inside(at, r)));
        for (sn, s) in self.strips.iter_mut().enumerate() {
            let (along, across) = s.strip.point(at);
            let here = inside(at, s.strip.screen);
            let full = self.filled == Some(s.strip.screen) || full_screen(&self.over, s.strip.screen);
            let whole = s.model.whole_edge && here && across <= EDGE;
            let mut nodes = Vec::new();
            for (gn, g) in s.groups.iter_mut().enumerate() {
                let rest = &s.layout.groups[gn];
                let place = outer(s.strip.rect(rest.span, s.strip.plate()));
                let shown = if g.now.is_empty() { rest } else { &g.now };
                let hit = if here && g.far > 0.0 { s.strip.hit(shown, at) } else { None };
                let held = hit.is_some() || self.open.as_ref().is_some_and(|(o, _)| o.strip == sn && o.group == gn) || self.pressed.as_ref().is_some_and(|(_, p)| p.strip == sn && p.group == gn);
                // Off it with the button still down it comes up, as letting go there does nothing.
                let mut press = None;
                if let Some((p, sink)) = self.sink.as_mut().filter(|(p, _)| p.strip == sn && p.group == gn) {
                    let on = pressing.as_ref() == Some(p) && hit == Some(p.hit);
                    let far = sink.step(on, now, self.animate);
                    busy |= far.is_some() && sink.moves(on);
                    if let (Hit::Item(n), Some(far)) = (p.hit, far) {
                        press = Some((n, far));
                    }
                    if far.is_none() && pressing.is_none() {
                        self.sink = None;
                    }
                }
                let around = Around {
                    touching: here && (whole || (across <= EDGE && s.zones[gn].is_some_and(|z| along >= z.0 && along <= z.1))) && !rest.is_empty(),
                    held,
                    covered: covered(&self.over, place),
                    full_screen: full,
                    called: self.keys.is_some() || news && g.cells.iter().any(|c| c.0.marks.attention),
                    away: visits.iter().any(|v| overlap(*v, place) > 0),
                };
                let o = g.part.step(now, g.show, around, times, self.animate);
                busy |= o.moving;
                g.far = if rest.is_empty() { 0.0 } else { o.far };
                if g.far > 0.0 || (o.moving && !rest.is_empty()) {
                    // Its own place from the first step to the last, so a notification moves once.
                    parts.push(BarNow { window: g.touch.0 as isize, monitor: s.strip.screen, edge: s.strip.edge, rect: Some(place) });
                }
                if let Some(h) = hit {
                    spot = Some(Spot { strip: sn, group: gn, hit: h });
                }
                // By where the icons rest and not by where they are drawn, or growth would move
                // what it is measured from.
                let over = if here && g.far > 0.0 { s.strip.over(rest, at) } else { None };
                let times = if self.animate { Times { up: s.model.grow_in_ms, down: s.model.grow_out_ms } } else { Times { up: 0, down: 0 } };
                let icons: Vec<bool> = s.strip.groups[gn].items.iter().map(|i| i.icon).collect();
                let (grown, moving) = g.grow.step(&s.strip, rest, &icons, over, now, times);
                busy |= moving;
                g.now = grown;
                if g.far > 0.0 {
                    let cells: Vec<(&Cell, usize)> = g.cells.iter().map(|c| (&c.0, c.2)).collect();
                    let pieces = &s.model.groups[gn].pieces;
                    let jump = |c: &(Cell, Target, usize)| match (&c.1, &c.0.face) {
                        (Target::App(id), Face::Picture(_)) if pieces.get(c.2).is_none_or(|p| p.flag("bounce", true)) => self.jumps.iter().find(|j| j.app == *id).and_then(|j| j.height(now)),
                        _ => None,
                    };
                    let lifts: Vec<f32> = if self.jumps.is_empty() { Vec::new() } else { g.cells.iter().map(|c| jump(c).map_or(0.0, |h| h * scene::JUMP * s.strip.icon)).collect() };
                    busy |= !self.jumps.is_empty() && g.cells.iter().any(|c| jump(c).is_some());
                    let chosen = self.keys.as_ref().and_then(|k| k.at.as_ref()).filter(|at| at.0 == g.id).and_then(|at| g.cells.iter().position(|c| key_of(c) == at.1));
                    scene::Group { id: &g.id, strip: &s.strip, laid: &g.now, cells: &cells, plate: g.plate.as_ref(), under: s.back.as_ref().zip(s.layout.back), pieces: &g.pieces, far: g.far, scale: s.scale, text_size: s.text, ink: g.ink, inks: &g.inks, accent: self.accent, lifts: &lifts, press, chosen, moving: self.animate }.nodes(s.halo, &mut nodes);
                    needs |= g.needs;
                }
                // The part that takes the pointer. Pushed against the edge it still counts.
                let touch = (g.far >= 1.0).then(|| {
                    // Only an icon grows inwards. A wide piece is as long as its words, and its
                    // length is no measure of how far in it comes.
                    let grown = match hit {
                        Some(Hit::Item(n)) if s.strip.groups[gn].items.get(n).is_some_and(|i| i.icon) => g.now.items.get(n).copied().flatten().map(|i| i.1 - i.0),
                        _ => None,
                    };
                    let deep = s.strip.reach(grown);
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
                    // And nothing goes on moving for a strip nobody sees.
                    s.canvas.rest()?;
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
        super::set_parts(parts);
        if std::mem::replace(&mut self.needs, needs) != needs {
            let _ = self.tell.send(Tell::Showing(needs));
        }
        self.point(now, spot, on_preview);
        self.tell_reader();
        Ok(busy)
    }

    /// Follows what the pointer rests on, for the labels and previews.
    fn point(&mut self, now: u64, spot: Option<Spot>, on_preview: bool) {
        if let (Some(was), Some((open, _))) = (&self.label, &self.open) {
            // Such as the volume while the wheel turns.
            if let Some(name) = self.text_of(open).filter(|t| t != was) {
                let spot = open.clone();
                self.show_name(&spot, name);
            }
        }
        // The keyboard says where it is, and the pointer lies somewhere.
        if self.keys.is_some() {
            self.hover = None;
            return;
        }
        let on_item = spot.filter(|s| matches!(s.hit, Hit::Item(_)));
        if on_item != self.hover.as_ref().map(|h| h.0.clone()) {
            self.hover = on_item.map(|s| (s, now));
            self.quiet = None;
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
            let free = self.quiet.as_ref() != Some(&s) && self.pressed.is_none();
            // Its name first, and then its windows in the place of that.
            let named = self.label.is_some() && self.open.as_ref().is_some_and(|o| o.0 == s);
            if free && self.open.is_none() && now >= since + LABEL_MS {
                if let Some(name) = self.label_of(&s) {
                    self.show_name(&s, name);
                }
            }
            if free && now >= since + PREVIEW_MS && (named || self.open.is_none()) && !self.windows_of(&s, false).is_empty() {
                self.show_preview(&s, false);
            }
        }
    }

    fn close_preview(&mut self) {
        (self.open, self.label) = (None, None);
        PREVIEW.with(|p| p.borrow_mut().as_mut().map(|p| p.hide()));
    }

    fn cell(&self, s: &Spot) -> Option<&(Cell, Target, usize)> {
        let Hit::Item(n) = s.hit else { return None };
        self.strips.get(s.strip)?.groups.get(s.group)?.cells.get(n)
    }

    fn app(&self, id: &str) -> Option<App> {
        self.facts.apps.iter().find(|a| a.id == id).cloned()
    }

    /// The name of what the pointer is on, if its piece shows names.
    fn label_of(&self, spot: &Spot) -> Option<String> {
        let (cell, target, piece) = self.cell(spot)?;
        let piece = self.strips[spot.strip].model.groups[spot.group].pieces.get(*piece)?;
        let shows = !matches!(target, Target::App(_)) || piece.word("labels", &pieces::LABELS) == "hover";
        (shows && !cell.name.is_empty()).then(|| self.text_of(spot)).flatten()
    }

    /// The name of a cell, or for the weather all there is to say.
    fn text_of(&self, spot: &Spot) -> Option<String> {
        let (cell, target, piece) = self.cell(spot)?;
        let whole = || pieces::forecast(self.strips[spot.strip].model.groups[spot.group].pieces.get(*piece)?, &self.facts.known);
        (*target == Target::Weather).then(whole).flatten().or_else(|| Some(cell.name.clone()))
    }

    /// The windows of an app, for their pictures.
    fn windows_of(&self, spot: &Spot, asked: bool) -> Vec<(isize, String)> {
        let previews = self.strips.get(spot.strip).and_then(|s| s.groups.get(spot.group)).is_some_and(|g| g.previews);
        match self.cell(spot) {
            Some((_, Target::App(id), _)) if asked || previews => self.app(id).map(|a| a.windows).unwrap_or_default().into_iter().filter_map(|w| self.windows.iter().find(|x| x.id == w)).map(|w| (w.id, w.title.clone())).collect(),
            _ => Vec::new(),
        }
    }

    /// Where an item is drawn now.
    fn drawn(&self, spot: &Spot) -> Option<layout::RectF> {
        let Hit::Item(n) = spot.hit else { return None };
        let s = self.strips.get(spot.strip)?;
        let span = s.groups.get(spot.group)?.now.items.get(n).copied().flatten()?;
        Some(s.strip.rect(span, (s.strip.margin, s.strip.plate().1.max(s.strip.across(s.strip.icon, span.1 - span.0).1))))
    }

    fn show_name(&mut self, spot: &Spot, name: String) {
        let Some(icon) = self.drawn(spot) else { return };
        let s = &self.strips[spot.strip];
        let place = |size: (f32, f32)| beside(&s.strip, icon, size, 8.0 * s.scale);
        PREVIEW.with(|p| {
            if let Some(p) = p.borrow_mut().as_mut() {
                p.label(&name, s.scale, &place);
            }
        });
        (self.open, self.label) = (Some((spot.clone(), None)), Some(name));
    }

    /// The pictures of an app's windows, or its name when it has none.
    fn show_preview(&mut self, spot: &Spot, asked: bool) {
        let windows = self.windows_of(spot, asked);
        if windows.is_empty() {
            let name = self.cell(spot).map(|c| c.0.name.clone()).unwrap_or_default();
            if !name.is_empty() {
                self.show_name(spot, name);
            }
            return;
        }
        let Some(icon) = self.drawn(spot) else { return };
        let s = &self.strips[spot.strip];
        let place = |size: (f32, f32)| beside(&s.strip, icon, size, 8.0 * s.scale);
        let screen = s.strip.screen;
        let room = ((screen.2 - screen.0) * 8 / 10, (screen.3 - screen.1) * 8 / 10);
        let column = matches!(s.strip.edge, taskbar::Edge::Left | taskbar::Edge::Right);
        PREVIEW.with(|p| {
            if let Some(p) = p.borrow_mut().as_mut() {
                p.show(&windows, column, room, s.scale, &place);
            }
        });
        (self.open, self.label) = (Some((spot.clone(), None)), None);
    }

    /// Everything one can press that is in its place now, in the order it lies on the screens,
    /// with the key of its cell.
    fn stops(&self) -> Vec<(Stop, String)> {
        let mut all = Vec::new();
        for (strip, s) in self.strips.iter().enumerate() {
            let mut here = Vec::new();
            for (group, g) in s.groups.iter().enumerate().filter(|(_, g)| g.touch_at.is_some()) {
                for (item, c) in g.cells.iter().enumerate() {
                    let Some(span) = g.now.items.get(item).copied().flatten() else { continue };
                    // Text beside a button has no name of its own.
                    if c.1 != Target::None && !c.0.name.is_empty() {
                        here.push((span.0, Stop { strip, group, item, name: c.0.name.clone() }, key_of(c)));
                    }
                }
            }
            here.sort_by(|a, b| a.0.total_cmp(&b.0));
            all.extend(here.into_iter().map(|h| (h.1, h.2)));
        }
        all
    }

    /// The shortcut brings everything out and takes the keyboard; the second time it gives it back.
    fn keyboard(&mut self, now: u64, shared: &Shared) {
        if shared.called.swap(false, Ordering::SeqCst) {
            if self.keys.is_some() {
                self.leave(true);
            } else if !self.strips.is_empty() {
                self.close_preview();
                self.pressed = None;
                self.keys = Some(Keys { front: unsafe { GetForegroundWindow() } as isize, until: now + CALL_MS, ours: false, at: None });
            }
        }
        let Some(k) = &self.keys else { return };
        let (waits, late) = (k.at.is_none(), !k.ours && now >= k.until);
        if waits {
            let stops = self.stops();
            if !stops.is_empty() {
                return self.go_to(0, &stops, now);
            }
        }
        // An app has the screen to itself, or Windows did not give the keyboard.
        if late {
            self.leave(false);
        }
    }

    fn go_to(&mut self, n: usize, stops: &[(Stop, String)], now: u64) {
        let Some((stop, key)) = stops.get(n) else { return };
        let g = &self.strips[stop.strip].groups[stop.group];
        let (window, id) = (g.touch.0, g.id.clone());
        let Some(k) = &mut self.keys else { return };
        k.at = Some((id, key.clone()));
        unsafe {
            if !k.ours {
                SetForegroundWindow(window);
                k.ours = GetForegroundWindow() == window;
                k.until = now + PEEK_MS;
            }
            SetFocus(window);
        }
        self.show_name(&Spot { strip: stop.strip, group: stop.group, hit: Hit::Item(stop.item) }, stop.name.clone());
        self.tell_reader();
        reader::moved(&self.shared.board, window as isize, key);
    }

    /// The keyboard goes back to the window that had it, if nothing else took it.
    fn leave(&mut self, back: bool) {
        if let Some(k) = self.keys.take() {
            self.close_preview();
            if back && k.at.is_some() {
                unsafe { SetForegroundWindow(k.front as HWND) };
            }
        }
    }

    fn key(&mut self, vk: u16, shift: bool, shared: &Shared) {
        let Some(k) = &self.keys else { return };
        let stops = self.stops();
        let now = k.at.as_ref().and_then(|at| stops.iter().position(|(s, key)| *key == at.1 && self.strips[s.strip].groups[s.group].id == at.0));
        let turned = now.is_some_and(|n| {
            let s = &self.strips[stops[n].0.strip].strip;
            s.mirrored && matches!(s.edge, taskbar::Edge::Top | taskbar::Edge::Bottom)
        });
        let Some(key) = keys::read(vk, shift, turned) else { return };
        match (key, now) {
            (Key::Leave, _) => self.leave(true),
            (Key::Press | Key::Menu, Some(n)) => {
                let stop = &stops[n].0;
                let spot = Spot { strip: stop.strip, group: stop.group, hit: Hit::Item(stop.item) };
                // The pictures of windows are for the pointer. The menu has them as lines.
                let many = matches!(self.cell(&spot), Some((_, Target::App(id), _)) if self.app(id).is_some_and(|a| a.windows.len() > 1));
                self.leave(true);
                let b = if key == Key::Menu || many { Button::Right } else { Button::Left };
                if b == Button::Left {
                    // Enter is a press of the user's too. The dock goes with it, so it is only heard.
                    (self.ask)(Ask::Click(Way::Down));
                    (self.ask)(Ask::Click(Way::Up));
                }
                self.press_at(&spot, b, shared);
            }
            _ => {
                let all: Vec<Stop> = stops.iter().map(|s| s.0.clone()).collect();
                if let Some(to) = keys::go(&all, now, key) {
                    self.go_to(to, &stops, now_ms());
                }
            }
        }
    }

    /// The left button went down on something that can be pressed.
    fn goes_down(&mut self, spot: &Spot) {
        if self.cell(spot).is_some_and(|c| c.1 != Target::None) {
            self.sink = Some((spot.clone(), Sink::new(now_ms())));
            self.owed = true;
            (self.ask)(Ask::Click(Way::Down));
        }
    }

    /// And up again, wherever that was. Heard once for each way down.
    fn let_go(&mut self) {
        if std::mem::take(&mut self.owed) {
            (self.ask)(Ask::Click(Way::Up));
        }
    }

    /// A press without a pointer: in the middle of the item.
    fn press_at(&mut self, spot: &Spot, b: Button, shared: &Shared) {
        if let Some(r) = self.drawn(spot) {
            self.press(spot, b, (((r.0 + r.2) / 2.0) as i32, ((r.1 + r.3) / 2.0) as i32), shared);
        }
    }

    /// Pressed through a screen reader.
    fn press_by_key(&mut self, window: isize, key: &str, shared: &Shared) {
        let found = self.stops().into_iter().find(|(s, k)| k == key && self.strips[s.strip].groups[s.group].touch.0 as isize == window);
        if let Some((s, _)) = found {
            self.press_at(&Spot { strip: s.strip, group: s.group, hit: Hit::Item(s.item) }, Button::Left, shared);
        }
    }

    /// The copy for screen readers. None is made until one has asked.
    fn tell_reader(&self) {
        if !self.shared.board.heard() {
            return;
        }
        let stops = self.stops();
        let mut views = Vec::new();
        for (sn, s) in self.strips.iter().enumerate() {
            for (gn, g) in s.groups.iter().enumerate() {
                let Some(rect) = g.touch_at else { continue };
                let own = |t: &&(Stop, String)| t.0.strip == sn && t.0.group == gn;
                let item = |(stop, key): &(Stop, String)| {
                    let c = &g.cells[stop.item];
                    let at = self.drawn(&Spot { strip: sn, group: gn, hit: Hit::Item(stop.item) }).map_or(rect, outer);
                    reader::Item { key: key.clone(), name: pieces::spoken(&c.0, &c.1), rect: at }
                };
                let model = &s.model.groups[gn];
                let name = [&model.name, &s.model.name].into_iter().find(|n| !n.is_empty()).cloned().unwrap_or_else(|| "Dock".into());
                let chosen = self.keys.as_ref().and_then(|k| k.at.as_ref()).filter(|at| at.0 == g.id).map(|at| at.1.clone());
                views.push(reader::View { window: g.touch.0 as isize, name, rect, items: stops.iter().filter(own).map(item).collect(), chosen });
            }
        }
        self.shared.board.put(views);
    }

    /// A menu at `at` for something on the dock, and which line was chosen. The app that had the
    /// keyboard gets it back, unless what was chosen opens something.
    fn menu(&mut self, owner: HWND, lines: &[&str], at: (i32, i32), opens: impl Fn(usize) -> bool, shared: &Shared) -> Option<usize> {
        self.close_preview();
        // Nothing is drawn while a menu is open, so what was pressed for it is put back up first.
        // If that goes wrong, the next round finds it too.
        if self.sink.take().is_some() {
            let _ = self.frame(now_ms());
        }
        // And its way up is heard now, not when the menu closes.
        self.let_go();
        shared.menu.store(true, Ordering::SeqCst);
        let (chosen, front) = show_menu(owner, lines, at);
        shared.beat.store(now_ms(), Ordering::SeqCst);
        shared.menu.store(false, Ordering::SeqCst);
        if !chosen.is_some_and(opens) {
            unsafe { SetForegroundWindow(front as HWND) };
        }
        chosen
    }

    fn carry_out(&mut self, then: Then, spot: &Spot, at: (i32, i32), shared: &Shared) {
        let what = match then {
            Then::Nothing => return,
            Then::Do(what) => what,
            Then::Menu(lines) => {
                let owner = self.strips[spot.strip].groups[spot.group].touch.0;
                let texts: Vec<String> = lines.iter().map(|l| l.0.replace('&', "&&")).collect();
                let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
                let opens = |n: usize| matches!(lines.get(n), Some((_, Some(Do::Rig(_) | Do::Open(_) | Do::Chord(_) | Do::EmptyBin))));
                let chosen = self.menu(owner, &texts, at, opens, shared);
                let Some(what) = chosen.and_then(|n| lines.get(n)).and_then(|l| l.1.clone()) else { return };
                what
            }
        };
        let _ = self.tell.send(Tell::Do(what, at));
    }

    /// What is in a folder. It was read elsewhere, so the dock may have changed meanwhile.
    fn show_stack(&mut self, stack: Stack, shared: &Shared) {
        let Some(owner) = self.strips.iter().flat_map(|s| &s.groups).map(|g| g.touch.0).next() else { return };
        let names: Vec<String> = stack.lines.iter().map(|l| pieces::cut(&l.0, 60).replace('&', "&&")).collect();
        let mut lines: Vec<&str> = names.iter().map(String::as_str).collect();
        if lines.is_empty() {
            lines.push("Nothing is in it");
        }
        let last = lines.len() + 1;
        lines.extend(["", "Open the folder"]);
        let Some(n) = self.menu(owner, &lines, stack.at, |_| true, shared) else { return };
        let path = if n == last { Some(stack.path.clone()) } else { stack.lines.get(n).map(|l| l.1.clone()) };
        if let Some(path) = path {
            let _ = self.tell.send(Tell::Do(Do::Open(path), stack.at));
        }
    }

    /// An app that is being started jumps until its window is there.
    fn send(&mut self, act: Act, app: App) {
        if act == Act::Start {
            self.jumps.retain(|j| j.app != app.id);
            self.jumps.push(Jump::starts(&app.id, app.windows.len(), now_ms()));
        }
        let _ = self.work.send(Job::Do(act, app));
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
                // At once: a screen may have gone, and all that could be clicked with it.
                let screens = shell::screens();
                if !screens.is_empty() {
                    self.screens = screens;
                }
                let _ = self.work.send(Job::Look);
                return self.build();
            }
            Event::Flash(w) => {
                if w != self.front && !self.attention.iter().any(|x| x.0 == w) {
                    self.attention.push((w, now_ms()));
                    if let Some(a) = self.facts.apps.iter().find(|a| a.windows.contains(&w)) {
                        self.jumps.retain(|j| j.app != a.id);
                        self.jumps.push(Jump::calls(&a.id, now_ms()));
                    }
                    self.refill();
                }
            }
            Event::Up(b, at) if preview => {
                self.quiet = self.hover.as_ref().map(|h| h.0.clone());
                self.press_preview(b, at);
            }
            Event::Key(vk, shift) => self.key(vk, shift, shared),
            Event::Unfocus => self.leave(false),
            Event::Drop(files, at) => {
                let Some(Target::App(id)) = self.spot_of(window, at).and_then(|s| self.cell(&s).map(|c| c.1.clone())) else { return Ok(()) };
                if let Some(app) = self.app(&id).filter(|_| !files.is_empty()) {
                    if app.windows.is_empty() {
                        self.jumps.push(Jump::starts(&app.id, 0, now_ms()));
                    }
                    let _ = self.work.send(Job::Drop(app, files));
                }
            }
            Event::Down(b, at) => {
                self.leave(true);
                self.pressed = self.spot_of(window, at).map(|s| (b, s));
                if let Some((Button::Left, s)) = self.pressed.clone() {
                    self.goes_down(&s);
                }
            }
            Event::Up(b, at) => {
                let was = self.pressed.take();
                // Before anything is opened by it, which may be a menu that stays.
                self.let_go();
                let Some(spot) = self.spot_of(window, at) else { return Ok(()) };
                // As with any button: let go somewhere else and nothing happens.
                if was.is_some_and(|(with, s)| with == b && s == spot) {
                    self.quiet = Some(spot.clone());
                    self.press(&spot, b, at, shared);
                }
            }
            Event::Wheel(by, at) => {
                let Some(spot) = self.spot_of(window, at) else { return Ok(()) };
                let notches = if by.abs() >= 120 { by / 120 } else { by.signum() };
                match self.cell(&spot).map(|c| c.1.clone()) {
                    Some(Target::App(id)) => self.on_app(&id, Press::Wheel(notches), &spot),
                    Some(Target::Tray(id)) => drop(self.tray.send(TrayJob::Act(id, TrayAction::Scroll(notches), at))),
                    Some(target) => {
                        let then = pieces::tap(&target, Tap::Wheel(notches), &self.facts.known);
                        self.carry_out(then, &spot, at, shared);
                    }
                    None => {}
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
                self.send(act, app);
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
                let owner = self.strips[spot.strip].groups[spot.group].touch.0;
                let texts: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
                let chosen = self.menu(owner, &texts, at, |n| lines.get(n).is_some_and(|l| takes_keyboard(&l.act)), shared);
                if let Some(l) = chosen.and_then(|n| lines.get(n)) {
                    self.send(l.act.clone(), app);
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
            (Target::Clock | Target::Start | Target::None, _) => {}
            (target, b) => {
                let tap = match b {
                    Button::Left => Tap::Left,
                    Button::Right => Tap::Right,
                    Button::Middle => Tap::Middle,
                };
                let then = pieces::tap(&target, tap, &self.facts.known);
                self.carry_out(then, spot, at, shared);
            }
        }
    }
}

/// Whether another window gets the keyboard by this. After anything else the app that had it
/// before the menu gets it back.
fn takes_keyboard(act: &Act) -> bool {
    matches!(act, Act::Start | Act::Switch(_))
}

/// Windows' own menu, and the window that was in front before it: a menu has to have the keyboard.
fn show_menu(owner: HWND, lines: &[&str], at: (i32, i32)) -> (Option<usize>, isize) {
    unsafe {
        let front = GetForegroundWindow();
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return (None, front as isize);
        }
        for (n, text) in lines.iter().enumerate() {
            if text.is_empty() {
                AppendMenuW(menu, MF_SEPARATOR, 0, null());
            } else {
                AppendMenuW(menu, MF_STRING, n + 1, wide(text).as_ptr());
            }
        }
        SetForegroundWindow(owner);
        let chosen = TrackPopupMenuEx(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, at.0, at.1, owner, null());
        // Windows asks for this, or the next menu may close by itself.
        PostMessageW(owner, WM_NULL, 0, 0);
        DestroyMenu(menu);
        ((chosen > 0).then(|| chosen as usize - 1), front as isize)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::model::{Group as GroupModel, Piece, Place, Skin, Strip as StripModel};
    use super::*;
    use crate::colour::{Colour, Fill};
    use crate::dock::model::Paint;
    use crate::dock::weather;
    use crate::dock_tray::{Health, TrayChange, TrayIcon};
    use crate::taskbar::stand_ins::{on_private_desktop, StandIns, APP, BAR};
    use crate::taskbar::Edge;
    use std::sync::atomic::{AtomicIsize, AtomicUsize};
    use windows_sys::Win32::System::StationsAndDesktops::SetThreadDesktop;

    static DESKTOP: AtomicIsize = AtomicIsize::new(0);
    static POINTER: Mutex<(i32, i32)> = Mutex::new((0, 0));
    static ROUNDS: AtomicUsize = AtomicUsize::new(0);
    static STALL_MS: AtomicU64 = AtomicU64::new(0);
    static BREAK: AtomicBool = AtomicBool::new(false);
    /// How long the worker's next look and the next start of an app take.
    static WORK_STALL_MS: AtomicU64 = AtomicU64::new(0);
    static LAUNCH_MS: AtomicU64 = AtomicU64::new(0);
    static LAUNCHED: Mutex<Vec<Pin>> = Mutex::new(Vec::new());
    static GONE: AtomicBool = AtomicBool::new(false);
    static NEWS: AtomicUsize = AtomicUsize::new(0);

    pub(super) fn each_look() {
        std::thread::sleep(Duration::from_millis(WORK_STALL_MS.swap(0, Ordering::SeqCst)));
    }

    static DROPPED: Mutex<Vec<(String, Vec<String>)>> = Mutex::new(Vec::new());

    pub(super) fn dropped_on(pin: &Pin, files: &[String]) -> bool {
        locked(&DROPPED).push((pin.id.clone(), files.to_vec()));
        true
    }

    /// A PC that says how often it was asked, and what it was to do.
    struct FakePc;
    static LOOKS: AtomicUsize = AtomicUsize::new(0);
    static SKY: std::sync::LazyLock<weather::Station> = std::sync::LazyLock::new(weather::tests::stand_in);
    static MEASURING: AtomicBool = AtomicBool::new(false);
    static DONE: Mutex<Vec<Do>> = Mutex::new(Vec::new());

    impl Pc for FakePc {
        fn look(&self, needs: u32, k: &mut Known) {
            let n = LOOKS.fetch_add(1, Ordering::SeqCst) as u32;
            if MEASURING.load(Ordering::SeqCst) {
                // The numbers are made up and never the same twice. The volume and what plays are
                // asked of Windows, since asking has its price. Nothing is pressed.
                k.volume = dock_tray::system_state().volume;
                if needs & pc::need::STATS != 0 {
                    k.stats = Some(pc::Stats { cpu: n * 7 % 100, memory: 40 + n % 3, gpu: Some(n * 13 % 100), disk: 60, down: n as u64 * 77_777, up: n as u64 * 3_333 });
                }
                if needs & pc::need::MEDIA != 0 {
                    k.media = pc::playing().or(Some(pc::Media { title: "A song".into(), artist: "Somebody".into(), playing: true, back: true, next: true }));
                }
                return;
            }
            if needs == pc::need::WEATHER {
                k.weather = SKY.look(weather::now(), weather::offset(), &|| true);
                return;
            }
            if needs == pc::need::BIN {
                k.bin = Some(BIN_FULL.load(Ordering::SeqCst));
                return;
            }
            assert_eq!(needs, pc::need::SYSTEM, "only what the pieces show");
            k.volume = Some(dock_tray::Volume { percent: 40 + LOOKS.load(Ordering::SeqCst) as u8 % 2, muted: false });
        }
        fn towns(&self, places: Vec<(i32, i32)>) {
            SKY.want(places);
        }
        fn act(&self, what: Do) -> Result<(), String> {
            locked(&DONE).push(what);
            Ok(())
        }
    }

    /// Whether there is something in the stand-in for the bin.
    static BIN_FULL: AtomicBool = AtomicBool::new(false);
    /// Pictures on a drive that is away take this long, and how many were asked for.
    static AWAY_MS: AtomicU64 = AtomicU64::new(0);
    static AWAY: AtomicUsize = AtomicUsize::new(0);

    pub(super) fn each_picture(far: bool) {
        if far {
            AWAY.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(AWAY_MS.load(Ordering::SeqCst)));
        }
    }

    pub(super) fn launched(pin: &Pin) -> Option<Result<(), String>> {
        std::thread::sleep(Duration::from_millis(LAUNCH_MS.swap(0, Ordering::SeqCst)));
        locked(&LAUNCHED).push(pin.clone());
        Some(Ok(()))
    }

    /// The graphics device was taken away, once.
    pub(in crate::dock) fn device_gone() -> bool {
        GONE.swap(false, Ordering::SeqCst)
    }

    /// One dock at a time: they share the pointer above.
    static ALONE: Mutex<()> = Mutex::new(());

    pub(super) fn enter() {
        assert!(unsafe { SetThreadDesktop(DESKTOP.load(Ordering::SeqCst) as _) } != 0);
    }

    /// The pointer goes up and down in here, wherever it is asked for.
    static SWEEP: Mutex<Option<(Rect, Instant)>> = Mutex::new(None);

    pub(super) fn pointer() -> (i32, i32) {
        if let Some((r, since)) = *locked(&SWEEP) {
            let y = r.1 as f64 + (r.3 - r.1) as f64 * (0.5 + 0.45 * (since.elapsed().as_secs_f64() * 12.0).sin());
            return ((r.0 + r.2) / 2, y as i32);
        }
        *locked(&POINTER)
    }

    pub(super) fn each_round() {
        ROUNDS.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(STALL_MS.swap(0, Ordering::SeqCst)));
        assert!(!BREAK.swap(false, Ordering::SeqCst), "broken on purpose");
    }

    fn point_at(p: (i32, i32)) {
        *locked(&POINTER) = p;
    }

    struct FakeTray;

    impl TraySource for FakeTray {
        fn icons(&self) -> Vec<TrayIcon> {
            ["one", "two"].iter().map(|id| TrayIcon { id: id.to_string(), program: String::new(), tooltip: id.to_string(), picture: None, place: dock_tray::Place::Shown, balloon: None, clickable: true, has_menu: false }).collect()
        }
        fn health(&self) -> Health {
            Health::Good
        }
        fn watch(&self) -> mpsc::Receiver<TrayChange> {
            mpsc::channel().1
        }
        fn act(&self, id: &str, action: TrayAction, _at: (i32, i32)) -> Result<Outcome, String> {
            locked(&TRAYED).push((id.to_string(), action));
            Ok(Outcome::Sent)
        }
        fn open_hidden(&self) -> Result<Outcome, String> {
            Ok(Outcome::Sent)
        }
    }
    static TRAYED: Mutex<Vec<(String, TrayAction)>> = Mutex::new(Vec::new());
    /// The clicks that were asked for. None is played.
    static HEARD: Mutex<Vec<Way>> = Mutex::new(Vec::new());

    fn heard(a: Ask) {
        if let Ask::Click(way) = a {
            locked(&HEARD).push(way);
        }
    }

    const TIMES: HideOptions = HideOptions { reveal_ms: 0, linger_ms: 100, slide_ms: 120 };

    fn glass() -> Skin {
        Skin { back: Paint::Own(Fill::Plain(Colour([200, 40, 40, 160]))), glass: true, radius: 20, border: 2, shadow: 24, glow: 8, ..Skin::none() }
    }

    /// The owner's picture: apps in the middle of the right edge, tray and clock below them.
    fn side(apps: Show, tray: Show) -> Dock {
        let group = |id: &str, place, show, kinds: &[&str]| GroupModel { id: id.into(), name: id.into(), place, show: Some(show), skin: glass(), pieces: kinds.iter().map(|k| Piece::of(k)).collect(), ..GroupModel::default() };
        let groups = vec![group("apps", Place::Center, apps, &["launcher", "apps"]), group("tray", Place::End, tray, &["tray", "clock"])];
        Dock { on: true, strips: vec![StripModel { id: "side".into(), edge: Edge::Right, thickness: 68, icon: 44, grow: 160, groups, ..StripModel::default() }], ..Dock::default() }
    }

    struct Run {
        host: Option<Host>,
        ended: Arc<AtomicBool>,
        screen: Rect,
    }

    impl Run {
        fn start(all: &StandIns, dock: Dock) -> Run {
            DESKTOP.store(all.desktop, Ordering::SeqCst);
            let screen = shell::screens().into_iter().find(|s| s.1).unwrap().0;
            point_at(((screen.0 + screen.2) / 2, (screen.1 + screen.3) / 2));
            locked(&TRAYED).clear();
            locked(&HEARD).clear();
            let ended = Arc::new(AtomicBool::new(false));
            let e = ended.clone();
            let host = Host::start(Orders { dock, times: TIMES }, Arc::new(FakeTray), Arc::new(FakePc), heard, move || e.store(true, Ordering::SeqCst), || NEWS.store(NEWS.load(Ordering::SeqCst) + 1, Ordering::SeqCst)).unwrap();
            Run { host: Some(host), ended, screen }
        }
        fn beats(&self) -> bool {
            self.host.as_ref().unwrap().pulse().beats(now_ms())
        }
        fn usable(&self) -> bool {
            self.host.as_ref().unwrap().pulse().usable()
        }
        fn stop(mut self) {
            self.host.take().unwrap().stop();
            soon("its windows are gone", || shown(TOUCH_CLASS).is_empty() && shown(PAINT_CLASS).is_empty());
        }
    }

    fn soon(what: &str, ok: impl Fn() -> bool) {
        let begun = Instant::now();
        while !ok() {
            assert!(begun.elapsed() < Duration::from_secs(8), "never happened: {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Windows of a class that are in view on this desktop, with where they are.
    fn shown(class: &str) -> Vec<(HWND, Rect)> {
        let (name, mut w, mut all) = (wide(class), null_mut(), Vec::new());
        loop {
            w = unsafe { FindWindowExW(null_mut(), w, name.as_ptr(), null()) };
            if w.is_null() {
                return all;
            }
            let mut r = windows_sys::Win32::Foundation::RECT { left: 0, top: 0, right: 0, bottom: 0 };
            if unsafe { IsWindowVisible(w) != 0 && GetWindowRect(w, &mut r) != 0 } {
                all.push((w, (r.left, r.top, r.right, r.bottom)));
            }
        }
    }

    fn class_at(p: (i32, i32)) -> String {
        let w = unsafe { WindowFromPoint(POINT { x: p.0, y: p.1 }) };
        let mut b = [0u16; 64];
        let n = unsafe { GetClassNameW(w, b.as_mut_ptr(), 64) }.max(0) as usize;
        String::from_utf16_lossy(&b[..n])
    }

    fn middle(r: Rect) -> (i32, i32) {
        ((r.0 + r.2) / 2, (r.1 + r.3) / 2)
    }

    fn app(all: &StandIns, title: &str, r: Rect) -> HWND {
        let w = all.window(APP, WS_OVERLAPPEDWINDOW, r, SW_SHOWNA, true);
        unsafe { SetWindowTextW(w, wide(title).as_ptr()) };
        w
    }

    fn click(w: HWND, at: (i32, i32), down: u32, up: u32) {
        let mut p = POINT { x: at.0, y: at.1 };
        unsafe {
            windows_sys::Win32::Graphics::Gdi::ScreenToClient(w, &mut p);
            let lp = ((p.y as u16 as isize) << 16) | p.x as u16 as isize;
            PostMessageW(w, down, 0, lp);
            PostMessageW(w, up, 0, lp);
        }
    }

    fn with_dock(name: &str, test: impl FnOnce(&StandIns) + Send + 'static) {
        let _one = locked(&ALONE);
        on_private_desktop(name, test);
    }

    #[test]
    fn each_group_comes_at_its_own_part_of_the_edge_and_takes_the_pointer_only_there() {
        with_dock("dock-zones", |all| {
            let run = Run::start(all, side(Show::Hide, Show::Hide));
            let s = run.screen;
            // Not over the whole screen: that is a game, and the dock stays away from one.
            let below = app(all, "Below", (s.0 + 200, s.1, s.2, s.3));
            // No shell here tells of a new window, and a look that came by itself later on would
            // change the apps under what is measured.
            let host = run.host.as_ref().unwrap();
            let _ = host.work.send(Job::Look);
            soon("the dock knows the window", || locked(&host.shared.found).windows.iter().any(|w| w.id == below as isize));
            std::thread::sleep(Duration::from_millis(400));
            assert!(shown(TOUCH_CLASS).is_empty() && shown(PAINT_CLASS).is_empty(), "nothing lies over anything while hidden");

            let middle_y = (s.1 + s.3) / 2;
            point_at((s.2 - 1, middle_y));
            soon("the apps come", || shown(TOUCH_CLASS).len() == 1);
            let apps = shown(TOUCH_CLASS)[0].1;
            assert!(apps.1 < middle_y && apps.3 > middle_y && apps.2 == s.2, "{apps:?}");
            assert_eq!(class_at(middle(apps)), TOUCH_CLASS);
            assert_eq!(class_at((s.2 - 1, middle_y)), TOUCH_CLASS, "pushed against the edge it still counts");
            // The drawing reaches further, for its shadow, and the pointer goes through that.
            // It is another window, shown a moment after the one that takes the pointer.
            soon("its drawing comes", || shown(PAINT_CLASS).len() == 1);
            let paint = shown(PAINT_CLASS)[0].1;
            assert!(paint.0 < apps.0 && paint.1 < apps.1, "{paint:?} around {apps:?}");
            assert_eq!(class_at((apps.0 - 4, middle_y)), APP);
            assert_eq!(class_at((s.2 - 10, apps.1 - 6)), APP);

            point_at((s.2 - 1, s.3 - 2));
            soon("the tray comes and the apps go", || shown(TOUCH_CLASS).len() == 1 && shown(TOUCH_CLASS)[0].1 .1 > apps.3);
            point_at((s.0 + 200, s.1 + 200));
            soon("both are gone", || shown(TOUCH_CLASS).is_empty() && shown(PAINT_CLASS).is_empty());
            all.close(below);
            run.stop();
        });
    }

    #[test]
    fn an_app_that_fills_the_screen_has_it_to_itself() {
        with_dock("dock-game", |all| {
            let run = Run::start(all, side(Show::Always, Show::Always));
            soon("it stands", || shown(TOUCH_CLASS).len() == 2 && shown(PAINT_CLASS).len() == 1);
            let game = all.window(APP, WS_POPUP, run.screen, SW_SHOWNA, true);
            unsafe { SetWindowTextW(game, wide("Game").as_ptr()) };
            soon("it makes way", || shown(TOUCH_CLASS).is_empty() && shown(PAINT_CLASS).is_empty());
            point_at((run.screen.2 - 1, (run.screen.1 + run.screen.3) / 2));
            std::thread::sleep(Duration::from_millis(400));
            assert!(shown(PAINT_CLASS).is_empty(), "not even at a touch of the edge");
            all.close(game);
            soon("it is back", || shown(PAINT_CLASS).len() == 1);
            run.stop();
        });
    }

    #[test]
    fn one_group_gives_way_to_a_window_and_the_other_stays() {
        with_dock("dock-cover", |all| {
            let run = Run::start(all, side(Show::Cover, Show::Always));
            soon("it stands", || shown(TOUCH_CLASS).len() == 2);
            let s = run.screen;
            let mid = (s.1 + s.3) / 2;
            let w = app(all, "Over it", (s.2 - 400, mid - 100, s.2, mid + 100));
            soon("only the apps go", || shown(TOUCH_CLASS).len() == 1 && shown(TOUCH_CLASS)[0].1 .1 > mid);
            unsafe { SetWindowPos(w, null_mut(), s.0 + 50, s.1 + 50, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
            soon("and come back", || shown(TOUCH_CLASS).len() == 2);
            run.stop();
        });
    }

    #[test]
    fn it_grows_shows_windows_and_does_what_is_clicked() {
        with_dock("dock-use", |all| {
            let s = shell::screens().into_iter().find(|s| s.1).unwrap().0;
            let (a, b) = (app(all, "First", (s.0 + 50, s.1 + 50, s.0 + 650, s.1 + 450)), app(all, "Second", (s.0 + 80, s.1 + 80, s.0 + 680, s.1 + 480)));
            let run = Run::start(all, side(Show::Always, Show::Always));
            let apps = || shown(TOUCH_CLASS).into_iter().min_by_key(|t| t.1 .1);
            soon("it stands", || shown(TOUCH_CLASS).len() == 2);
            let (touch, rest) = apps().unwrap();
            // Start, and below it the one app both windows belong to.
            let at = ((rest.0 + rest.2) / 2, rest.1 + (rest.3 - rest.1) * 3 / 4);
            point_at(at);
            soon("it grows", || apps().is_some_and(|t| t.1 .3 - t.1 .1 > rest.3 - rest.1 + 10));
            // Its name first.
            soon("its windows are shown", || shown(PREVIEW_CLASS).first().is_some_and(|p| p.1 .3 - p.1 .1 > 150));
            let preview = shown(PREVIEW_CLASS)[0].1;
            assert!(preview.2 <= rest.0 && preview.3 - preview.1 > 150, "two pictures, beside the dock: {preview:?}");

            // A press on the lower picture brings that window up from where it was put away.
            unsafe { ShowWindow(a, SW_SHOWMINNOACTIVE) };
            unsafe { ShowWindow(b, SW_SHOWMINNOACTIVE) };
            let w = shown(PREVIEW_CLASS)[0].0;
            click(w, (middle(preview).0, preview.3 - 30), WM_LBUTTONDOWN, WM_LBUTTONUP);
            soon("it comes up", || shell::minimised(a as isize) != shell::minimised(b as isize));
            soon("the pictures go", || shown(PREVIEW_CLASS).is_empty());

            // Let go elsewhere and nothing happens.
            unsafe { ShowWindow(a, SW_SHOWMINNOACTIVE) };
            unsafe { ShowWindow(b, SW_SHOWMINNOACTIVE) };
            std::thread::sleep(Duration::from_millis(1200));
            click(touch, at, WM_LBUTTONDOWN, WM_NULL);
            click(touch, (at.0, rest.1 + 20), WM_NULL, WM_LBUTTONUP);
            std::thread::sleep(Duration::from_millis(300));
            assert!(shell::minimised(a as isize) && shell::minimised(b as isize));
            click(touch, at, WM_LBUTTONDOWN, WM_LBUTTONUP);
            soon("a click brings the last one up", || shell::minimised(a as isize) != shell::minimised(b as isize));

            point_at((s.0 + 300, s.1 + 700));
            soon("it is as small as before", || apps().is_some_and(|t| t.1 == rest));

            // A tray icon hears of its click.
            let (tray, r) = shown(TOUCH_CLASS).into_iter().max_by_key(|t| t.1 .1).unwrap();
            click(tray, ((r.0 + r.2) / 2, r.1 + 30), WM_LBUTTONDOWN, WM_LBUTTONUP);
            soon("the tray hears it", || locked(&TRAYED).as_slice() == [("one".to_string(), TrayAction::LeftClick)]);
            run.stop();
        });
    }

    #[test]
    fn a_press_on_an_item_is_heard_going_down_and_coming_up() {
        with_dock("dock-click", |all| {
            let run = Run::start(all, side(Show::Always, Show::Always));
            soon("it stands", || shown(TOUCH_CLASS).len() == 2);
            let (tray, r) = shown(TOUCH_CLASS).into_iter().max_by_key(|t| t.1 .1).unwrap();
            let one = ((r.0 + r.2) / 2, r.1 + 30);
            point_at(one);
            std::thread::sleep(Duration::from_millis(300));
            click(tray, one, WM_MOUSEWHEEL, WM_NULL);
            click(tray, one, WM_MBUTTONDOWN, WM_MBUTTONUP);
            soon("the tray hears the middle button", || locked(&TRAYED).iter().any(|t| t.1 == TrayAction::MiddleClick));
            assert!(locked(&HEARD).is_empty(), "neither the pointer, the wheel nor another button");
            click(tray, one, WM_LBUTTONDOWN, WM_NULL);
            soon("down", || locked(&HEARD).as_slice() == [Way::Down]);
            std::thread::sleep(Duration::from_millis(200));
            assert_eq!(locked(&HEARD).as_slice(), [Way::Down], "not before it is let go");
            click(tray, one, WM_NULL, WM_LBUTTONUP);
            soon("and up", || locked(&HEARD).as_slice() == [Way::Down, Way::Up]);
            // At the end of the group, which has grown meanwhile, there is nothing to press.
            let r = shown(TOUCH_CLASS).into_iter().find(|t| t.0 == tray).unwrap().1;
            click(tray, (one.0, r.1 + 2), WM_LBUTTONDOWN, WM_LBUTTONUP);
            std::thread::sleep(Duration::from_millis(300));
            assert_eq!(locked(&HEARD).len(), 2);
            run.stop();
        });
    }

    /// A volume control in the middle that hides, and nothing else.
    fn only_volume(show: Show) -> Dock {
        let mut dock = side(show, show);
        let mut piece = Piece::of("controls");
        for (key, on) in [("network", false), ("battery", false), ("brightness", false), ("power", false)] {
            piece = piece.with(key, on);
        }
        dock.strips[0].groups.truncate(1);
        dock.strips[0].groups[0].pieces = vec![piece];
        dock
    }

    #[test]
    fn a_hidden_piece_asks_for_nothing_and_one_in_view_does_what_is_pressed() {
        with_dock("dock-pieces", |all| {
            LOOKS.store(0, Ordering::SeqCst);
            locked(&DONE).clear();
            let run = Run::start(all, only_volume(Show::Hide));
            soon("it looks once at first", || LOOKS.load(Ordering::SeqCst) == 1);
            std::thread::sleep(Duration::from_millis(2500));
            assert_eq!(LOOKS.load(Ordering::SeqCst), 1, "and not again while it is hidden");
            let at = (run.screen.2 - 1, (run.screen.1 + run.screen.3) / 2);
            point_at(at);
            soon("it comes, and looks each second", || shown(TOUCH_CLASS).len() == 1 && LOOKS.load(Ordering::SeqCst) >= 3);
            let (touch, r) = shown(TOUCH_CLASS)[0];
            click(touch, middle(r), WM_MBUTTONDOWN, WM_MBUTTONUP);
            soon("the sound is off", || locked(&DONE).as_slice() == [Do::Mute]);
            point_at((run.screen.0 + 200, run.screen.1 + 200));
            soon("it goes", || shown(TOUCH_CLASS).is_empty());
            std::thread::sleep(Duration::from_millis(300));
            let now = LOOKS.load(Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(2200));
            assert_eq!(LOOKS.load(Ordering::SeqCst), now);
            run.stop();
        });
    }

    #[test]
    fn the_shortcut_brings_everything_out_for_the_keyboard() {
        with_dock("dock-keys", |all| {
            locked(&TRAYED).clear();
            let run = Run::start(all, side(Show::Hide, Show::Hide));
            std::thread::sleep(Duration::from_millis(300));
            assert!(shown(TOUCH_CLASS).is_empty());
            let call = || run.host.as_ref().unwrap().pulse().call();
            let key = |k: u16| unsafe { PostMessageW(shown(TOUCH_CLASS)[0].0, WM_KEYDOWN, k as usize, 0) };
            call();
            soon("both groups are there, and the name of the first one", || shown(TOUCH_CLASS).len() == 2 && shown(PREVIEW_CLASS).len() == 1);
            // The next group begins with the first tray icon.
            key(0x09);
            std::thread::sleep(Duration::from_millis(100));
            key(0x0d);
            soon("Enter presses it", || locked(&TRAYED).as_slice() == [("one".to_string(), TrayAction::LeftClick)]);
            assert_eq!(locked(&HEARD).as_slice(), [Way::Down, Way::Up]);
            soon("and all of it goes again", || shown(TOUCH_CLASS).is_empty() && shown(PREVIEW_CLASS).is_empty());
            call();
            soon("once more", || shown(TOUCH_CLASS).len() == 2);
            key(0x1b);
            soon("Escape puts it away", || shown(TOUCH_CLASS).is_empty());
            call();
            soon("a third time", || shown(TOUCH_CLASS).len() == 2);
            call();
            soon("the shortcut itself puts it away too", || shown(TOUCH_CLASS).is_empty());
            run.stop();
        });
    }

    #[test]
    fn a_change_shows_at_once_and_off_is_off() {
        with_dock("dock-change", |all| {
            let run = Run::start(all, side(Show::Always, Show::Always));
            soon("it stands", || shown(TOUCH_CLASS).len() == 2);
            let wide_before = shown(TOUCH_CLASS)[0].1;
            let mut dock = side(Show::Always, Show::Always);
            dock.strips[0].thickness = 120;
            run.host.as_ref().unwrap().give(Orders { dock, times: TIMES });
            soon("it is wider", || shown(TOUCH_CLASS).first().is_some_and(|t| t.1 .2 - t.1 .0 > wide_before.2 - wide_before.0 + 20));
            run.host.as_ref().unwrap().give(Orders { dock: Dock { on: false, ..Dock::default() }, times: TIMES });
            soon("nothing is left", || shown(TOUCH_CLASS).is_empty() && shown(PAINT_CLASS).is_empty());
            assert!(!run.ended.load(Ordering::SeqCst));
            run.stop();
        });
    }

    /// As after a size from inside Explorer: Windows' taskbar cannot be hidden until the next
    /// sign-in, and the dock shares the edge with it.
    #[test]
    fn beside_a_taskbar_that_has_to_stay_it_lies_over_it_only_while_shown() {
        with_dock("dock-both", |all| {
            let s = shell::screens().into_iter().find(|s| s.1).unwrap().0;
            let bar = all.bar(BAR, (s.2 - 48, s.1, s.2, s.3));
            let run = Run::start(all, side(Show::Hide, Show::Hide));
            let at = (s.2 - 1, (s.1 + s.3) / 2);
            std::thread::sleep(Duration::from_millis(300));
            assert_eq!(class_at(at), BAR);
            point_at(at);
            soon("the apps come over it", || class_at(at) == TOUCH_CLASS);
            assert_eq!(class_at((at.0, s.1 + 100)), BAR, "the rest of it can still be used");
            point_at((s.0 + 200, s.1 + 200));
            soon("it is free again", || class_at(at) == BAR);
            assert!(unsafe { IsWindowVisible(bar) } != 0);
            run.stop();
        });
    }

    /// What brings Windows' taskbar back: `beats` says no, or `ended` is called.
    #[test]
    fn a_hang_and_a_fault_are_both_noticed() {
        with_dock("dock-ends", |all| {
            let run = Run::start(all, side(Show::Always, Show::Always));
            soon("it stands", || shown(PAINT_CLASS).len() == 1);
            assert!(run.beats());
            STALL_MS.store(6500, Ordering::SeqCst);
            let begun = Instant::now();
            soon("the hang is noticed", || !run.beats());
            assert!(begun.elapsed() >= Duration::from_millis(4500), "a short wait is no hang");
            assert!(!run.ended.load(Ordering::SeqCst));
            soon("it goes on", || run.beats());
            BREAK.store(true, Ordering::SeqCst);
            soon("the end is told", || run.ended.load(Ordering::SeqCst));
            soon("no window stays", || shown(PAINT_CLASS).is_empty() && shown(TOUCH_CLASS).is_empty());
            assert!(!run.usable());
            run.stop();
        });
    }

    #[test]
    fn a_dock_that_hangs_lets_the_pointer_through() {
        with_dock("dock-harmless", |all| {
            let below = app(all, "Below", (-32000, -32000, -31000, -31000));
            let run = Run::start(all, side(Show::Always, Show::Always));
            soon("it stands", || shown(TOUCH_CLASS).len() == 2);
            let s = run.screen;
            unsafe { SetWindowPos(below, null_mut(), s.0, s.1, s.2 - s.0, s.3 - s.1, SWP_NOZORDER | SWP_NOACTIVATE) };
            let at: Vec<_> = shown(TOUCH_CLASS).iter().map(|t| middle(t.1)).collect();
            STALL_MS.store(4000, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(300));
            assert!(at.iter().all(|p| class_at(*p) == TOUCH_CLASS));
            let pulse = run.host.as_ref().unwrap().pulse();
            let begun = Instant::now();
            pulse.disarm();
            assert!(begun.elapsed() < Duration::from_millis(500), "does not wait for it");
            soon("clicks reach what is below", || at.iter().all(|p| class_at(*p) == APP));
            assert!(begun.elapsed() < Duration::from_millis(2000), "while it still hangs");
            // It is known to be there still, so that no other is started beside it.
            let Run { host, ended, .. } = run;
            let left = host.unwrap().stop();
            assert!(!left.is_empty());
            soon("it ends once it can", || left.iter().all(|t| t.is_finished()));
            assert!(!ended.load(Ordering::SeqCst), "it was let go, so its end is no news");
            soon("no window stays", || shown(PAINT_CLASS).is_empty() && shown(TOUCH_CLASS).is_empty());
        });
    }

    #[test]
    fn a_dock_with_nothing_to_click_says_so() {
        with_dock("dock-bare", |all| {
            let one_screen = shell::screens().len() == 1;
            let with = |change: &dyn Fn(&mut StripModel)| {
                let mut d = side(Show::Hide, Show::Hide);
                change(&mut d.strips[0]);
                Orders { dock: d, times: TIMES }
            };
            // Hidden groups count: they come at a touch.
            let run = Run::start(all, side(Show::Hide, Show::Hide));
            soon("there is something", || run.usable());
            let host = run.host.as_ref().unwrap();
            let bare: [(&str, &dyn Fn(&mut StripModel)); 4] = [
                ("no group", &|s| s.groups.clear()),
                ("empty groups", &|s| s.groups.iter_mut().for_each(|g| g.pieces.clear())),
                ("unknown pieces", &|s| s.groups.iter_mut().for_each(|g| g.pieces = vec![Piece::of("later")])),
                ("no way to an app", &|s| s.groups.iter_mut().for_each(|g| g.pieces = vec![Piece::of("clock"), Piece::of("tray"), Piece::of("bin")])),
            ];
            for (what, change) in bare {
                let before = NEWS.load(Ordering::SeqCst);
                host.give(with(change));
                soon(what, || !run.usable());
                assert!(NEWS.load(Ordering::SeqCst) > before, "{what} is told");
                host.give(with(&|_| ()));
                soon("there is something again", || run.usable());
            }
            // Not how many apps it shows: there is none here that is pinned.
            host.give(with(&|s| s.groups.iter_mut().for_each(|g| g.pieces = vec![Piece::of("apps").with("which", "pinned")])));
            std::thread::sleep(Duration::from_millis(1500));
            assert!(run.usable());
            if one_screen {
                host.give(with(&|s| s.screens = super::super::model::Screens::Others));
                soon("no such screen", || !run.usable());
            }
            run.stop();
        });
    }

    #[test]
    fn a_slow_start_of_an_app_holds_nothing_up_and_a_stuck_worker_is_a_hang() {
        with_dock("dock-worker", |all| {
            let _a = app(all, "First", (50, 50, 650, 450));
            let run = Run::start(all, side(Show::Always, Show::Always));
            let shared = run.host.as_ref().unwrap().shared.clone();
            soon("it knows the app", || !locked(&shared.found).facts.apps.is_empty());
            let known = locked(&shared.found).facts.apps[0].clone();
            LAUNCH_MS.store(3500, Ordering::SeqCst);
            locked(&LAUNCHED).clear();
            let _ = run.host.as_ref().unwrap().work.send(Job::Do(Act::Start, known.clone()));
            for _ in 0..30 {
                std::thread::sleep(Duration::from_millis(100));
                assert!(now_ms().saturating_sub(shared.work_beat.load(Ordering::SeqCst)) < 2500, "the worker goes on");
            }
            soon("the app is started", || locked(&LAUNCHED).iter().any(|p| p.id == known.id));

            WORK_STALL_MS.store(17_000, Ordering::SeqCst);
            let begun = Instant::now();
            while run.beats() {
                assert!(begun.elapsed() < Duration::from_secs(20), "nobody noticed");
                std::thread::sleep(Duration::from_millis(50));
            }
            assert!(begun.elapsed() > Duration::from_secs(13), "a slow look is no hang");
            soon("it goes on", || run.beats());
            run.stop();
        });
    }

    #[test]
    fn a_lost_graphics_device_is_replaced_at_rest() {
        with_dock("dock-device", |all| {
            let run = Run::start(all, side(Show::Always, Show::Always));
            soon("it stands", || shown(PAINT_CLASS).len() == 1);
            std::thread::sleep(Duration::from_millis(500));
            let before = shown(PAINT_CLASS)[0].0;
            GONE.store(true, Ordering::SeqCst);
            // Its strips are made anew, with nobody touching it.
            soon("it is drawn again", || shown(PAINT_CLASS).first().is_some_and(|w| w.0 != before));
            assert!(run.beats() && !run.ended.load(Ordering::SeqCst));
            run.stop();
        });
    }

    #[test]
    fn a_window_that_goes_full_screen_where_it_stands_has_the_screen_at_once() {
        with_dock("dock-in-place", |all| {
            let run = Run::start(all, side(Show::Always, Show::Always));
            let s = run.screen;
            let film = app(all, "Film", (s.0 + 50, s.1 + 50, s.0 + 850, s.1 + 650));
            let shared = run.host.as_ref().unwrap().shared.clone();
            soon("it knows the window", || locked(&shared.found).windows.iter().any(|w| w.id == film as isize));
            soon("it stands", || shown(TOUCH_CLASS).len() == 2);
            std::thread::sleep(Duration::from_millis(300));
            // The worker is busy, so the drawing thread has to see it by itself.
            WORK_STALL_MS.store(3000, Ordering::SeqCst);
            soon("the worker is held up", || WORK_STALL_MS.load(Ordering::SeqCst) == 0);
            let beat = shared.work_beat.load(Ordering::SeqCst);
            unsafe {
                SetWindowLongPtrW(film, GWL_STYLE, (WS_POPUP | WS_VISIBLE) as isize);
                SetWindowPos(film, null_mut(), s.0, s.1, s.2 - s.0, s.3 - s.1, SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
            }
            let begun = Instant::now();
            soon("the dock is gone", || shown(PAINT_CLASS).is_empty() && shown(TOUCH_CLASS).is_empty());
            assert!(begun.elapsed() < Duration::from_millis(600), "{:?}", begun.elapsed());
            soon("the worker goes on", || shared.work_beat.load(Ordering::SeqCst) != beat);
            run.stop();
        });
    }

    #[test]
    fn says_where_it_is_while_it_is_in_view() {
        with_dock("dock-parts", |all| {
            let run = Run::start(all, side(Show::Hide, Show::Always));
            let s = run.screen;
            soon("the tray stands", || crate::dock::parts().len() == 1);
            let p = crate::dock::parts()[0];
            assert_eq!((p.edge, p.monitor), (Edge::Right, s));
            assert!(p.rect.is_some_and(|r| r.2 <= s.2 && r.1 > (s.1 + s.3) / 2), "{p:?}");
            point_at((s.2 - 1, (s.1 + s.3) / 2));
            soon("and the apps", || crate::dock::parts().len() == 2);
            run.stop();
            assert!(crate::dock::parts().is_empty());
        });
    }

    #[test]
    fn only_a_window_that_comes_up_takes_the_keyboard() {
        assert!(takes_keyboard(&Act::Start) && takes_keyboard(&Act::Switch(1)));
        assert!(![Act::Pin, Act::Unpin, Act::Close(vec![1]), Act::Minimise(1), Act::Nothing].iter().any(takes_keyboard));
    }
    /// The picture Windows has of a window: blue, green, red, alpha.
    fn picture_of(w: HWND, r: Rect) -> Option<Vec<u8>> {
        use windows_sys::Win32::Graphics::Gdi::*;
        use windows_sys::Win32::Storage::Xps::PrintWindow;
        const WHOLE_CONTENT: u32 = 2;
        let (width, height) = (r.2 - r.0, r.3 - r.1);
        unsafe {
            let screen = GetDC(null_mut());
            let dc = CreateCompatibleDC(screen);
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: width, biHeight: -height, biPlanes: 1, biBitCount: 32, ..std::mem::zeroed() };
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            let old = SelectObject(dc, bitmap);
            let done = PrintWindow(w, dc, WHOLE_CONTENT) != 0;
            GdiFlush();
            let data = std::slice::from_raw_parts(bits as *const u8, (width * height * 4) as usize).to_vec();
            SelectObject(dc, old);
            DeleteObject(bitmap);
            DeleteDC(dc);
            ReleaseDC(null_mut(), screen);
            done.then_some(data)
        }
    }

    /// Writes a picture to the file that this variable names, if it is set.
    fn keep_picture(name: &str, r: Rect, d: &[u8]) {
        let Ok(to) = std::env::var(name) else { return };
        // A plain bitmap file.
        let (iw, ih, n) = (r.2 - r.0, r.3 - r.1, d.len() as u32);
        let mut f = b"BM".to_vec();
        for v in [54 + n, 0, 54, 40, iw as u32, (-ih) as u32, 1 | 32 << 16, 0, n, 0, 0, 0, 0] {
            f.extend(v.to_le_bytes());
        }
        f.extend(d);
        std::fs::write(to, f).unwrap();
    }

    #[test]
    fn a_picture_is_asked_for_once_for_each_size_and_file() {
        let mut sent = HashMap::new();
        assert!(anew(&mut sent, "app:a", "", 51));
        assert!(!anew(&mut sent, "app:a", "", 51));
        // A larger icon, more growth or another screen: the one for the old size is not used again.
        assert!(anew(&mut sent, "app:a", "", 102) && !anew(&mut sent, "app:a", "", 102));
        assert!(anew(&mut sent, "app:a", r"C:\own.png", 102) && !anew(&mut sent, "app:a", r"C:\own.png", 102));
        assert!(anew(&mut sent, "app:a", "", 102) && anew(&mut sent, "app:b", "", 102));
    }

    #[test]
    fn a_drive_that_is_away_holds_nothing_up() {
        with_dock("dock-away", |all| {
            AWAY_MS.store(6000, Ordering::SeqCst);
            AWAY.store(0, Ordering::SeqCst);
            let mut dock = side(Show::Always, Show::Always);
            // Never looked at: the stand-in for the drive waits, and the dock has gone by then.
            dock.strips[0].groups[0].skin = Skin { picture: r"\\nowhere.invalid\share\a.png".into(), ..glass() };
            let run = Run::start(all, dock);
            soon("the picture is asked for", || AWAY.load(Ordering::SeqCst) == 1);
            let shared = run.host.as_ref().unwrap().shared.clone();
            let begun = Instant::now();
            while begun.elapsed() < Duration::from_millis(3000) {
                let idle = now_ms().saturating_sub(shared.work_beat.load(Ordering::SeqCst));
                assert!(idle < 2500 && run.beats() && run.usable(), "{idle}");
                std::thread::sleep(Duration::from_millis(50));
            }
            assert_eq!(shown(PAINT_CLASS).len(), 1);
            run.stop();
            AWAY_MS.store(0, Ordering::SeqCst);
        });
    }

    #[test]
    fn a_window_that_goes_is_let_go_of_for_screen_readers() {
        with_dock("dock-reader", |all| {
            let run = Run::start(all, side(Show::Always, Show::Always));
            soon("it stands", || shown(TOUCH_CLASS).len() == 2);
            const ROOT: isize = -25;
            for (w, _) in shown(TOUCH_CLASS) {
                assert_ne!(unsafe { SendMessageW(w, WM_GETOBJECT, 0, ROOT) }, 0);
            }
            let before = reader::LET_GO.load(Ordering::SeqCst);
            run.stop();
            soon("both are", || reader::LET_GO.load(Ordering::SeqCst) >= before + 2);
        });
    }

    #[test]
    fn the_weather_is_asked_for_once_it_is_in_view_and_agreed_to() {
        with_dock("dock-weather", |all| {
            let asked = || weather::tests::ASKED.load(Ordering::SeqCst);
            let mut dock = side(Show::Hide, Show::Hide);
            dock.strips[0].groups.truncate(1);
            dock.strips[0].groups[0].pieces = vec![Piece::of("weather").with("town", "Oslo").with("country", "NO").with("lat", 5991).with("lon", 1075)];
            let run = Run::start(all, dock.clone());
            let at = (run.screen.2 - 1, (run.screen.1 + run.screen.3) / 2);
            point_at(at);
            soon("it comes", || shown(TOUCH_CLASS).len() == 1);
            std::thread::sleep(Duration::from_millis(1500));
            assert_eq!(asked(), 0, "nobody agreed to that");
            point_at((run.screen.0 + 200, run.screen.1 + 200));
            soon("it goes", || shown(TOUCH_CLASS).is_empty());
            // Until it is all the way out.
            std::thread::sleep(Duration::from_millis(400));
            dock.weather = true;
            run.host.as_ref().unwrap().give(Orders { dock, times: TIMES });
            std::thread::sleep(Duration::from_millis(1500));
            assert_eq!(asked(), 0, "nor while it is out of view");
            point_at(at);
            soon("it asks and shows it", || asked() == 1 && locked(&run.host.as_ref().unwrap().shared.found).facts.known.weather.iter().any(|w| w.now.is_some()));
            // With the pointer resting on it, the hours and days are beside it.
            soon("it stands", || shown(TOUCH_CLASS).len() == 1);
            std::thread::sleep(Duration::from_millis(600));
            point_at(middle(shown(TOUCH_CLASS)[0].1));
            soon("the forecast is shown", || shown(PREVIEW_CLASS).first().is_some_and(|p| p.1 .3 - p.1 .1 > 200));
            std::thread::sleep(Duration::from_millis(1200));
            for (class, name) in [(PREVIEW_CLASS, "WEATHER_PICTURE"), (PAINT_CLASS, "WEATHER_STRIP")] {
                let (w, r) = shown(class)[0];
                keep_picture(name, r, &picture_of(w, r).unwrap());
            }
            assert_eq!(asked(), 1);
            run.stop();
        });
    }

    /// What Windows will say of a drawn strip without showing it to anyone. Run by hand: it is
    /// a question, and its answer is in docs/DOCK.md.
    #[test]
    #[ignore]
    fn asks_windows_for_the_picture_of_a_strip() {
        with_dock("dock-picture", |all| {
            let s = shell::screens().into_iter().find(|s| s.1).unwrap().0;
            let _behind = app(all, "Behind", s);
            let run = Run::start(all, side(Show::Always, Show::Always));
            soon("it stands", || shown(PAINT_CLASS).len() == 1);
            std::thread::sleep(Duration::from_millis(1500));
            let (w, r) = shown(PAINT_CLASS)[0];
            match picture_of(w, r) {
                None => println!("PICTURE refused"),
                Some(d) => {
                    let lit = d.chunks_exact(4).filter(|p| p[..3] != [0, 0, 0]).count();
                    let red = d.chunks_exact(4).filter(|p| p[2] > 80 && p[2] > p[1].saturating_mul(2)).count();
                    println!("PICTURE {}x{}: {lit} pixels not black, {red} of the red background", r.2 - r.0, r.3 - r.1);
                    keep_picture("DOCK_PICTURE", r, &d);
                }
            }
            run.stop();
        });
    }

    /// A narrow strip with open windows, as it was (an icon of 37 in a strip of 44) and as the
    /// model now makes it. Run by hand; `THIN_BEFORE` and `THIN_AFTER` name the pictures.
    #[test]
    #[ignore]
    fn draws_a_narrow_strip_with_open_windows() {
        with_dock("dock-thin", |all| {
            let s = shell::screens().into_iter().find(|s| s.1).unwrap().0;
            let _open = [app(all, "One", (s.0 + 100, s.1 + 100, s.0 + 500, s.1 + 400)), app(all, "Two", (s.0 + 200, s.1 + 200, s.0 + 600, s.1 + 500))];
            let mut dock = side(Show::Always, Show::Always);
            dock.strips[0].groups.truncate(1);
            dock.strips[0].groups[0].skin = Skin { back: Paint::Own(Fill::Plain(Colour([0x1a, 0x1b, 0x1e, 0xe0]))), radius: 20, border: 1, ..Skin::none() };
            (dock.strips[0].thickness, dock.strips[0].icon, dock.strips[0].margin) = (44, 37, 10);
            for (name, dock) in [("THIN_BEFORE", dock.clone()), ("THIN_AFTER", dock.clean())] {
                let run = Run::start(all, dock);
                soon("it stands", || shown(PAINT_CLASS).len() == 1);
                std::thread::sleep(Duration::from_millis(1500));
                let (w, r) = shown(PAINT_CLASS)[0];
                keep_picture(name, r, &picture_of(w, r).unwrap());
                run.stop();
            }
        });
    }

    /// Two groups that differ only in their corners: the apps with squircles, the tray round.
    /// Run by hand; `SQUIRCLE_PICTURE` names the picture.
    #[test]
    #[ignore]
    fn draws_a_squircle_beside_a_round_group() {
        with_dock("dock-squircle", |all| {
            let mut dock = side(Show::Always, Show::Always);
            let round = Skin { back: Paint::Own(Fill::Plain(Colour([0x1a, 0x1b, 0x1e, 0xff]))), radius: 20, border: 2, border_colour: Paint::Own(Fill::Plain(Colour([255, 255, 255, 0xcc]))), ..Skin::none() };
            dock.strips[0].groups[0].skin = Skin { squircle: true, ..round.clone() };
            dock.strips[0].groups[1].skin = round;
            let run = Run::start(all, dock);
            soon("it stands", || shown(PAINT_CLASS).len() == 1);
            std::thread::sleep(Duration::from_millis(1500));
            let (w, r) = shown(PAINT_CLASS)[0];
            let d = picture_of(w, r).unwrap();
            // Both are there, cut to their shapes: neither is a plain rectangle.
            let lit = d.chunks_exact(4).filter(|p| p[..3] != [0, 0, 0]).count();
            println!("SQUIRCLE {}x{}: {lit} pixels not black", r.2 - r.0, r.3 - r.1);
            assert!(lit > 1000 && !run.ended.load(Ordering::SeqCst));
            keep_picture("SQUIRCLE_PICTURE", r, &d);
            run.stop();
        });
    }

    /// The owner's strip down the right edge with no background: Start on Windows' colours, a
    /// space, a few pinned apps, a divider and the bin. Run by hand. `START_FIRST` and
    /// `START_LATER` name two pictures half a turn of the colours apart, `START_GROWN` one with
    /// the pointer resting on an app, and `START_TRAIL` one just after it went on to another.
    #[test]
    #[ignore]
    fn draws_the_start_key_on_windows_colours_with_a_space_beside_it() {
        with_dock("dock-start", |all| {
            let pin = |path: &str| Pin { id: path.to_lowercase(), name: path.rsplit('\\').next().unwrap().into(), path: path.into(), ..Pin::default() };
            let mut dock = side(Show::Always, Show::Always);
            dock.pins = [r"C:\Windows\explorer.exe", r"C:\Windows\notepad.exe", r"C:\Windows\System32\cmd.exe", r"C:\Windows\regedit.exe", r"C:\Windows\System32\taskmgr.exe"].into_iter().map(pin).collect();
            let s = &mut dock.strips[0];
            (s.thickness, s.margin, s.icon, s.grow, s.reach) = (44, 10, 32, 160, 25);
            s.groups.truncate(1);
            s.groups[0].skin = Skin::none();
            let start = Piece::of("launcher").with("back", "windows").with("motion", "lively");
            s.groups[0].pieces = vec![start, Piece::of("spacer").with("size", 14), Piece::of("apps"), Piece::of("divider"), Piece::of("bin")];
            let run = Run::start(all, dock);
            soon("it stands", || shown(PAINT_CLASS).len() == 1 && shown(TOUCH_CLASS).len() == 1);
            std::thread::sleep(Duration::from_millis(2500));
            let keep = |name: &str| {
                let (w, r) = shown(PAINT_CLASS)[0];
                let d = picture_of(w, r).unwrap();
                keep_picture(name, r, &d);
                (r, d)
            };
            let (r, first) = keep("START_FIRST");
            // Lively is once round in five seconds, so by now each colour is in the corner opposite.
            std::thread::sleep(Duration::from_millis(2500));
            let (_, later) = keep("START_LATER");
            let touch = shown(TOUCH_CLASS)[0].1;
            // The tile is the first thing in the group: its corners, a few pixels in.
            let side = 32;
            let (left, top) = (touch.2 - 10 - 6 - side - r.0, touch.1 + 8 - r.1);
            let at = |d: &[u8], x: i32, y: i32| {
                let i = ((y * (r.2 - r.0) + x) * 4) as usize;
                [d[i + 2], d[i + 1], d[i]]
            };
            for (name, x, y) in [("top left", left + 9, top + 3), ("top right", left + side - 10, top + 3), ("bottom right", left + side - 10, top + side - 4), ("bottom left", left + 9, top + side - 4)] {
                println!("START {name}: {:?} and 2.5 s later {:?}", at(&first, x, y), at(&later, x, y));
            }
            let lit = first.chunks_exact(4).filter(|p| p[..3] != [0, 0, 0]).count();
            assert!(lit > 1000 && !run.ended.load(Ordering::SeqCst));

            // Something is thrown away, and the bin is looked at every second here.
            BIN_FULL.store(true, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(2500));
            let (_, full) = keep("START_BIN_FULL");
            BIN_FULL.store(false, Ordering::SeqCst);
            // The colours behind it go round, so only the points of the signs themselves count.
            let dark = |p: &[u8]| p[..3].iter().all(|v| *v < 0x40);
            let other = |a: &[u8], b: &[u8]| a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(a, b)| dark(a) != dark(b)).count();
            println!("START the bin: {} points of the signs changed by themselves, {} when it was filled", other(&first, &later), other(&later, &full));
            assert!(other(&later, &full) > other(&first, &later) + 20);

            // On the second app, long enough for it to have grown.
            let rest = touch;
            let app = |n: i32| ((rest.0 + rest.2) / 2, rest.1 + 8 + 38 + 20 + n * 38 + 16);
            point_at(app(1));
            soon("it grows", || shown(TOUCH_CLASS)[0].1 .3 - shown(TOUCH_CLASS)[0].1 .1 > rest.3 - rest.1 + 10);
            std::thread::sleep(Duration::from_millis(800));
            keep("START_GROWN");
            point_at(app(4));
            std::thread::sleep(Duration::from_millis(70));
            keep("START_TRAIL");
            // Slowly down over two apps, out of reach of the top: the far end of the row is the
            // top of this window.
            point_at(app(2));
            std::thread::sleep(Duration::from_millis(1200));
            let (mut low, mut high) = (i32::MAX, i32::MIN);
            for y in app(2).1..app(4).1 {
                point_at((app(1).0, y));
                std::thread::sleep(Duration::from_millis(30));
                let top = shown(TOUCH_CLASS)[0].1 .1;
                (low, high) = (low.min(top), high.max(top));
            }
            println!("START the far end of the row lay between {low} and {high} while the pointer crossed two apps");
            point_at(middle(run.screen));
            soon("it is as small as before", || shown(TOUCH_CLASS)[0].1 == rest);
            run.stop();
        });
    }

    #[test]
    fn a_picture_grain_and_the_cassette_are_drawn() {
        with_dock("dock-looks", |all| {
            // Not a file: what the worker would find in one is put in its place below.
            const PATH: &str = r"C:\no such folder\blue.png";
            let mut dock = side(Show::Always, Show::Always);
            let plain = Skin { back: Paint::Own(Fill::Plain(Colour([0, 200, 0, 255]))), ..Skin::none() };
            dock.strips[0].groups.truncate(1);
            dock.strips[0].groups[0].skin = Skin { picture: PATH.into(), noise: 60, cassette: true, radius: 40, ..plain.clone() };
            let run = Run::start(all, dock.clone());
            soon("it stands", || shown(PAINT_CLASS).len() == 1);
            // Counted by what a pixel mostly is.
            let count = || {
                let (w, r) = shown(PAINT_CLASS)[0];
                let d = picture_of(w, r).unwrap();
                let of = |is: &dyn Fn(u8, u8, u8) -> bool| d.chunks_exact(4).filter(|p| is(p[0], p[1], p[2])).count();
                (of(&|b, g, r| b > 120 && g < 90 && r < 90), of(&|b, g, r| g > 120 && b < 90 && r < 90), of(&|b, g, r| (150..170).contains(&b) && (150..170).contains(&g) && (150..170).contains(&r)))
            };
            soon("the background is there, with its frame", || {
                let (blue, green, line) = count();
                green > 1000 && line > 200 && blue < green
            });
            let host = run.host.as_ref().unwrap();
            locked(&host.shared.found).pictures.push((scene::back_picture(PATH), Pixels { width: 2, height: 2, data: [220, 0, 0, 255].repeat(4) }));
            host.shared.wake();
            soon("the picture covers it", || {
                let (blue, green, line) = count();
                blue > 1000 && green < 50 && line > 200
            });
            dock.strips[0].groups[0].skin = plain;
            host.give(Orders { dock, times: TIMES });
            soon("all of it goes again", || {
                let (_, green, line) = count();
                green > 1000 && line < 50
            });
            assert!(!run.ended.load(Ordering::SeqCst));
            run.stop();
        });
    }

    fn cpu_ms() -> u64 {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
        let mut t = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
        let [a, b, c, d] = &mut t;
        unsafe { GetProcessTimes(GetCurrentProcess(), a, b, c, d) };
        let whole = |f: &FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
        (whole(&t[2]) + whole(&t[3])) / 10_000
    }

    fn held_mb() -> f64 {
        let pid = sysinfo::get_current_pid().unwrap();
        let mut s = sysinfo::System::new();
        s.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
        s.process(pid).unwrap().memory() as f64 / 1048576.0
    }

    /// Where the memory goes. Run by hand, once for each DOCK_GPU: software, quiet or unset.
    #[test]
    #[ignore]
    fn measures_what_the_parts_take() {
        with_dock("dock-memory", |all| {
            DESKTOP.store(all.desktop, Ordering::SeqCst);
            std::thread::spawn(|| {
                enter();
                let say = |what: &str| println!("PART {what}: {:.0} MB in memory", held_mb());
                say("nothing");
                let mut p = Painter::new().unwrap();
                say("painter");
                p.measure(&["12:30".to_string()], 14.0);
                say("text");
                register();
                let w = window(PAINT_CLASS, "", WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT).unwrap();
                let mut c = Canvas::new(&p, w as isize).unwrap();
                p.set_picture("x", pieces::start_mark(70, true));
                let node = |id: &str, what| Node { id: id.into(), rect: (0.0, 0.0, 70.0, 70.0), opacity: 1.0, what };
                c.show(&mut p, (0, 0), &[node("a", What::Picture("x".into()))]).unwrap();
                say("one picture");
                drop(c);
                unsafe { DestroyWindow(w) };
                unsafe {
                    let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
                }
                shell::picture("", r"C:\Windows\explorer.exe", "", 140);
                say("icon from Windows");
                drop(p);
                say("painter gone");
            })
            .join()
            .unwrap();
        });
    }

    /// Run by hand, alone: `DOCK_SECONDS=20 cargo test ... --ignored measures --nocapture`.
    #[test]
    #[ignore]
    fn measures_memory_rest_and_frames() {
        with_dock("dock-cost", |all| {
            let secs: u64 = std::env::var("DOCK_SECONDS").ok().and_then(|v| v.parse().ok()).unwrap_or(20);
            let s = shell::screens().into_iter().find(|s| s.1).unwrap().0;
            for n in 0..6 {
                app(all, &format!("App {n}"), (s.0 + 50 + n * 20, s.1 + 50, s.0 + 650, s.1 + 450));
            }
            std::thread::sleep(Duration::from_secs(1));
            let before = held_mb();
            let over = |what: &str, wait: &dyn Fn(u64)| {
                let (cpu, rounds, begun) = (cpu_ms(), ROUNDS.load(Ordering::SeqCst), Instant::now());
                wait(secs);
                let t = begun.elapsed().as_secs_f64();
                println!("COST {what}: {:.2}% of one core, {:.0} rounds a second, {:.1} MB more in memory than without", (cpu_ms() - cpu) as f64 / t / 10.0, (ROUNDS.load(Ordering::SeqCst) - rounds) as f64 / t, held_mb() - before);
            };
            let rest = |n: u64| std::thread::sleep(Duration::from_secs(n));
            let run = Run::start(all, side(Show::Hide, Show::Hide));
            std::thread::sleep(Duration::from_secs(2));
            over("hidden", &rest);
            run.host.as_ref().unwrap().give(Orders { dock: side(Show::Always, Show::Always), times: TIMES });
            std::thread::sleep(Duration::from_secs(2));
            over("standing, nobody near", &rest);
            MEASURING.store(true, Ordering::SeqCst);
            for (what, kind) in [("standing with the player", "media"), ("standing with stats of everything", "stats")] {
                let mut dock = side(Show::Always, Show::Always);
                let piece = ["gpu", "disk", "net"].iter().fold(Piece::of(kind), |p, key| p.with(key, true));
                dock.strips[0].groups[1].pieces.push(piece);
                run.host.as_ref().unwrap().give(Orders { dock, times: TIMES });
                std::thread::sleep(Duration::from_secs(3));
                over(what, &rest);
            }
            println!("COST a player was {}", if pc::playing().is_some() { "there" } else { "not there, a stand-in's title was shown" });
            run.host.as_ref().unwrap().give(Orders { dock: side(Show::Always, Show::Always), times: TIMES });
            std::thread::sleep(Duration::from_secs(2));
            MEASURING.store(false, Ordering::SeqCst);
            let r = shown(TOUCH_CLASS).into_iter().min_by_key(|t| t.1 .1).unwrap().1;
            *locked(&SWEEP) = Some((r, Instant::now()));
            over("pointer going up and down it", &rest);
            *locked(&SWEEP) = None;
            run.stop();
            println!("COST after it is gone: {:.1} MB more", held_mb() - before);
        });
    }
}
