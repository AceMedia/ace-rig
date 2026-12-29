//! Hiding the Windows taskbar fully, on any screen edge and on every monitor.
//!
//! At rest the taskbar window is hidden (SW_HIDE) at its own place, not parked off screen:
//! - Explorer was seen putting a moved taskbar back within 1.5 s. A parked one would pop into
//!   view each time; a hidden one cannot.
//! - "Just past the edge" is on screen when another monitor sits there.
//! - Its position still says where it docks, so its edge and thickness are read fresh every
//!   time instead of being remembered. Both can change while it is hidden.
//! - After a crash, showing the window is the whole repair.
//!
//! It is off its place only while it slides, a fraction of a second. If Explorer fights a
//! slide, the taskbar goes straight to where it was going.
//!
//! What frees the strip is not the hiding but two further steps: the monitor's work area is
//! widened, which only new maximised windows notice, and windows that were already maximised
//! are re-fitted one by one. The work area is widened without telling anyone, because
//! Explorer answers an announcement by taking its strip back.
//!
//! Nothing here waits for another program: every request to a foreign window is posted.

use crate::dock::{room, visit};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

static HIDE: AtomicBool = AtomicBool::new(false);
/// Which watcher is current. An older one stops at its next step.
static TURN: AtomicU64 = AtomicU64::new(0);
/// Held while the taskbar is being changed. Never held while asking about the tray menu: that
/// waits for the main thread, which may itself be in `restore`.
static ACTING: Mutex<()> = Mutex::new(());
static REVEAL_MS: AtomicU32 = AtomicU32::new(40);
static LINGER_MS: AtomicU32 = AtomicU32::new(250);
static SLIDE_MS: AtomicU32 = AtomicU32::new(160);
/// Keeps the taskbars in view until this time, on the `now_ms` clock.
static SHOW_UNTIL: AtomicU64 = AtomicU64::new(0);

/// How far the taskbar is out of use.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Tuck {
    /// It hides, and a touch of its edge brings it back.
    #[default]
    No,
    /// Ace Rig's own dock stands in for it. It comes only for its keyboard shortcuts and for a
    /// visit to its tray.
    Away,
    /// The same, and it still comes with Start and search.
    WithStart,
}

static TUCK: Mutex<Tuck> = Mutex::new(Tuck::No);
/// The dock asked for a visit to the tray, and whether one is going on.
static VISIT: AtomicBool = AtomicBool::new(false);
static VISITING: AtomicBool = AtomicBool::new(false);

/// Where a taskbar sits, from its rectangle on a screen of the given size.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

/// Rectangles are (left, top, right, bottom).
pub type Rect = (i32, i32, i32, i32);

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct HideOptions {
    /// How long the pointer rests on the screen edge before the taskbar comes back.
    pub reveal_ms: u32,
    /// How long the taskbar stays after the pointer leaves it.
    pub linger_ms: u32,
    /// How long it takes to slide in or out. 0 turns the animation off.
    pub slide_ms: u32,
}

impl Default for HideOptions {
    fn default() -> Self {
        HideOptions { reveal_ms: 40, linger_ms: 250, slide_ms: 160 }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BarInfo {
    pub monitor: Rect,
    pub primary: bool,
    pub edge: Edge,
    /// Where it sits when shown.
    pub rect: Rect,
    pub on_screen: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Monitor {
    rect: Rect,
    work: Rect,
    primary: bool,
}

// ---------- decisions ----------

/// The edge of `screen` a taskbar belongs to. A dock may float clear of it, so this goes by
/// the nearer side rather than by touching.
fn edge_of(bar: Rect, screen: Rect) -> Edge {
    if bar.2 - bar.0 < bar.3 - bar.1 {
        if bar.0 + bar.2 < screen.0 + screen.2 {
            Edge::Left
        } else {
            Edge::Right
        }
    } else if bar.1 + bar.3 < screen.1 + screen.3 {
        Edge::Top
    } else {
        Edge::Bottom
    }
}

/// The strip along the whole screen edge that brings a hidden taskbar back.
fn trigger(edge: Edge, screen: Rect) -> Rect {
    const DEPTH: i32 = 2;
    match edge {
        Edge::Left => (screen.0, screen.1, screen.0 + DEPTH, screen.3),
        Edge::Right => (screen.2 - DEPTH, screen.1, screen.2, screen.3),
        Edge::Top => (screen.0, screen.1, screen.2, screen.1 + DEPTH),
        Edge::Bottom => (screen.0, screen.3 - DEPTH, screen.2, screen.3),
    }
}

/// The taskbar and any gap between it and the screen edge.
fn reach(bar: Rect, edge: Edge, screen: Rect) -> Rect {
    match edge {
        Edge::Left => (screen.0, bar.1, bar.2, bar.3),
        Edge::Right => (bar.0, bar.1, screen.2, bar.3),
        Edge::Top => (bar.0, screen.1, bar.2, bar.3),
        Edge::Bottom => (bar.0, bar.1, bar.2, screen.3),
    }
}

/// The work area with the taskbar's strip added. The other sides stay, so a toolbar some
/// other program docked there keeps its room.
fn claim(work: Rect, edge: Edge, screen: Rect) -> Rect {
    match edge {
        Edge::Left => (screen.0, work.1, work.2, work.3),
        Edge::Right => (work.0, work.1, screen.2, work.3),
        Edge::Top => (work.0, screen.1, work.2, work.3),
        Edge::Bottom => (work.0, work.1, work.2, screen.3),
    }
}

/// The work area with the taskbar's strip taken off. Doing it twice changes nothing.
fn give_back(work: Rect, bar: Rect, edge: Edge) -> Rect {
    match edge {
        Edge::Left => (work.0.max(bar.2), work.1, work.2, work.3),
        Edge::Right => (work.0, work.1, work.2.min(bar.0), work.3),
        Edge::Top => (work.0, work.1.max(bar.3), work.2, work.3),
        Edge::Bottom => (work.0, work.1, work.2, work.3.min(bar.1)),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Docked,
    /// Windows' own auto-hide has slid it away, leaving a sliver. It takes no strip.
    Tucked,
    /// Off its screen, where nothing will bring it back.
    Lost,
}

fn place_of(bar: Rect, edge: Edge, screen: Rect) -> Place {
    const SLIVER: i32 = 8;
    if bar.0 >= screen.0 && bar.1 >= screen.1 && bar.2 <= screen.2 && bar.3 <= screen.3 {
        return Place::Docked;
    }
    let seen = match edge {
        Edge::Left => bar.2 - screen.0,
        Edge::Right => screen.2 - bar.0,
        Edge::Top => bar.3 - screen.1,
        Edge::Bottom => screen.3 - bar.1,
    };
    if overlap(bar, screen) > 0 && seen <= SLIVER {
        Place::Tucked
    } else {
        Place::Lost
    }
}

/// Where a taskbar sits when shown: where it is, or flush with its edge if that is off screen.
fn home(bar: Rect, edge: Edge, screen: Rect) -> Rect {
    if place_of(bar, edge, screen) == Place::Docked {
        return bar;
    }
    let (w, h) = (bar.2 - bar.0, bar.3 - bar.1);
    let along = |at: i32, len: i32, from: i32, to: i32| if at >= from && at + len <= to { at } else { from };
    let (x, y) = match edge {
        Edge::Left => (screen.0, along(bar.1, h, screen.1, screen.3)),
        Edge::Right => (screen.2 - w, along(bar.1, h, screen.1, screen.3)),
        Edge::Top => (along(bar.0, w, screen.0, screen.2), screen.1),
        Edge::Bottom => (along(bar.0, w, screen.0, screen.2), screen.3 - h),
    };
    (x, y, x + w, y + h)
}

/// A taskbar's place flush with its edge, at the size it has now.
fn flush(bar: Rect, edge: Edge, screen: Rect) -> Rect {
    let r = home(bar, edge, screen);
    let (dx, dy) = match edge {
        Edge::Left => (screen.0 - r.0, 0),
        Edge::Right => (screen.2 - r.2, 0),
        Edge::Top => (0, screen.1 - r.1),
        Edge::Bottom => (0, screen.3 - r.3),
    };
    (r.0 + dx, r.1 + dy, r.2 + dx, r.3 + dy)
}

fn size(r: Rect) -> (i32, i32) {
    (r.2 - r.0, r.3 - r.1)
}

pub(crate) fn inside(p: (i32, i32), r: Rect) -> bool {
    p.0 >= r.0 && p.0 < r.2 && p.1 >= r.1 && p.1 < r.3
}

pub(crate) fn overlap(a: Rect, b: Rect) -> i64 {
    let w = a.2.min(b.2) as i64 - a.0.max(b.0) as i64;
    let h = a.3.min(b.3) as i64 - a.1.max(b.1) as i64;
    w.max(0) * h.max(0)
}

/// The monitor holding most of a rectangle.
fn monitor_of(r: Rect, monitors: &[Monitor]) -> Option<Monitor> {
    monitors.iter().copied().filter(|m| overlap(r, m.rect) > 0).max_by_key(|m| overlap(r, m.rect))
}

/// The monitor a taskbar belongs to. The main one, when off every screen, belongs to the
/// primary monitor; another one to whichever monitor is nearest.
fn monitor_for_bar(bar: Rect, main: bool, monitors: &[Monitor]) -> Option<Monitor> {
    let away = |m: &Monitor| {
        let dx = (m.rect.0 - bar.2).max(bar.0 - m.rect.2).max(0) as i64;
        let dy = (m.rect.1 - bar.3).max(bar.1 - m.rect.3).max(0) as i64;
        dx * dx + dy * dy
    };
    monitor_of(bar, monitors)
        .or_else(|| monitors.iter().copied().find(|m| main && m.primary))
        .or_else(|| monitors.iter().copied().min_by_key(away))
}

/// Where a maximised window belongs, or None if it should be left alone. `area` is the work
/// area it should fill and `edge` the taskbar's side, the only side that is ever changed.
/// Maximised windows hang over their area by a border; the other sides show how much.
fn refit(win: Rect, edge: Edge, area: Rect) -> Option<Rect> {
    const BORDER: std::ops::RangeInclusive<i32> = -2..=48;
    const SLACK: i32 = 2;
    let over = [area.0 - win.0, area.1 - win.1, win.2 - area.2, win.3 - area.3];
    let (side, opposite, room) = match edge {
        Edge::Left => (0, 2, area.2 - area.0),
        Edge::Top => (1, 3, area.3 - area.1),
        Edge::Right => (2, 0, area.2 - area.0),
        Edge::Bottom => (3, 1, area.3 - area.1),
    };
    // A window that does not fill the other sides limits its own size.
    if (0..4).any(|i| i != side && !BORDER.contains(&over[i])) {
        return None;
    }
    let off = over[opposite] - over[side];
    if off.abs() <= SLACK || off.abs() > room / 2 {
        return None;
    }
    Some(match edge {
        Edge::Left => (win.0 - off, win.1, win.2, win.3),
        Edge::Top => (win.0, win.1 - off, win.2, win.3),
        Edge::Right => (win.0, win.1, win.2 + off, win.3),
        Edge::Bottom => (win.0, win.1, win.2, win.3 + off),
    })
}

/// What decides whether a window may be re-fitted.
#[derive(Clone, Copy, Debug)]
struct Traits {
    visible: bool,
    maximised: bool,
    minimised: bool,
    /// It has a title bar or a sizing border. Full-screen and borderless windows have neither.
    framed: bool,
    /// On another virtual desktop, or a suspended app.
    cloaked: bool,
    hung: bool,
}

/// `all` takes in windows on other virtual desktops, for when there is no second chance.
fn may_refit(t: Traits, all: bool) -> bool {
    t.visible && t.maximised && t.framed && !t.minimised && (all || !t.cloaked) && !t.hung
}

/// Full screen, as opposed to maximised, which covers the monitor too once the taskbar hides.
fn is_full_screen(win: Rect, screen: Rect, maximised: bool, framed: bool) -> bool {
    win.0 <= screen.0 && win.1 <= screen.1 && win.2 >= screen.2 && win.3 >= screen.3 && !(maximised && framed)
}

/// How far out the taskbar is, from the share of the slide done. Quick at the screen edge and
/// gentle at its place, in both directions, so turning round midway does not jump.
pub(crate) fn ease(done: f32) -> f32 {
    1.0 - (1.0 - done.clamp(0.0, 1.0)).powi(3)
}

/// The taskbar part of the way in: 0 is just past the screen edge, 1 is its own place.
fn slid(home: Rect, edge: Edge, screen: Rect, out: f32) -> Rect {
    let part = |whole: i32| (whole as f32 * (1.0 - out)).round() as i32;
    let (dx, dy) = match edge {
        Edge::Left => (-part(home.2 - screen.0), 0),
        Edge::Right => (part(screen.2 - home.0), 0),
        Edge::Top => (0, -part(home.3 - screen.1)),
        Edge::Bottom => (0, part(screen.3 - home.1)),
    };
    (home.0 + dx, home.1 + dy, home.2 + dx, home.3 + dy)
}

/// Whether the taskbar can slide off its edge without crossing another monitor.
fn has_room(home: Rect, edge: Edge, screen: Rect, monitors: &[Monitor]) -> bool {
    let away = slid(home, edge, screen, 0.0);
    monitors.iter().all(|m| m.rect == screen || overlap(away, m.rect) == 0)
}

/// How far a point is from a rectangle, along the worse axis.
pub(crate) fn distance(p: (i32, i32), r: Rect) -> i32 {
    (r.0 - p.0).max(p.0 - r.2 + 1).max(r.1 - p.1).max(p.1 - r.3 + 1).max(0)
}

/// How soon to look again.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Pace {
    /// With the next frame: something is sliding.
    Frame,
    /// A taskbar is out, or the pointer is moving near an edge that brings one.
    Quick,
    Idle,
}

fn is_bar(class: &str) -> bool {
    matches!(class, "Shell_TrayWnd" | "Shell_SecondaryTrayWnd")
}

/// Start, search, the notification centre and the tray overflow bring the taskbar with them.
fn brings_bar(class: &str) -> bool {
    matches!(class, "Windows.UI.Core.CoreWindow" | "TopLevelWindowForOverflowXamlIsland" | "NotifyIconOverflowWindow")
}

/// Previews, jump lists and menus of the taskbar keep it, but do not bring it: the same kinds
/// of window also serve Alt+Tab.
fn keeps_bar(class: &str) -> bool {
    brings_bar(class) || matches!(class, "XamlExplorerHostIslandWindow" | "TaskListThumbnailWnd" | "Xaml_WindowedPopupClass")
}

/// When one taskbar should be in view. Times are milliseconds on any steady clock.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Reveal {
    touched: Option<u64>,
    until: u64,
}

impl Reveal {
    /// `touching`: the pointer is on the screen edge. `holding`: something keeps the taskbar.
    pub(crate) fn step(&mut self, now: u64, touching: bool, holding: bool, shown: bool, o: HideOptions) -> bool {
        let since = if touching { Some(*self.touched.get_or_insert(now)) } else { None };
        self.touched = since;
        let ripe = since.is_some_and(|t| shown || now.saturating_sub(t) >= o.reveal_ms as u64);
        if holding || ripe {
            self.until = now + o.linger_ms as u64;
            return true;
        }
        now < self.until
    }
}

/// The registry's number for each edge.
fn edge_number(edge: Edge) -> u32 {
    match edge {
        Edge::Left => 0,
        Edge::Top => 1,
        Edge::Right => 2,
        Edge::Bottom => 3,
    }
}

fn edge_from_number(n: u32) -> Option<Edge> {
    [Edge::Left, Edge::Top, Edge::Right, Edge::Bottom].into_iter().find(|e| edge_number(*e) == n)
}

pub(crate) fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

// ---------- interface ----------

pub fn hidden() -> bool {
    HIDE.load(Ordering::SeqCst)
}

pub fn set_hide_options(o: HideOptions) {
    REVEAL_MS.store(o.reveal_ms, Ordering::SeqCst);
    LINGER_MS.store(o.linger_ms, Ordering::SeqCst);
    SLIDE_MS.store(o.slide_ms, Ordering::SeqCst);
}

fn hide_options() -> HideOptions {
    HideOptions { reveal_ms: REVEAL_MS.load(Ordering::SeqCst), linger_ms: LINGER_MS.load(Ordering::SeqCst), slide_ms: SLIDE_MS.load(Ordering::SeqCst) }
}

fn acting() -> std::sync::MutexGuard<'static, ()> {
    ACTING.lock().unwrap_or_else(|e| e.into_inner())
}

/// Turns full hiding on or off. `popup_open` tells the watcher whether the tray menu is open.
pub fn set_hidden(on: bool, popup_open: impl Fn() -> bool + Send + 'static) {
    if !on {
        return restore();
    }
    let turn = {
        let _acting = acting();
        if HIDE.swap(true, Ordering::SeqCst) {
            return;
        }
        os::mark(true);
        TURN.fetch_add(1, Ordering::SeqCst) + 1
    };
    let current = move || TURN.load(Ordering::SeqCst) == turn;
    // Asking about the tray menu waits for Ace Rig's main thread, so it has a thread of its
    // own: a busy window must not hold up the taskbar.
    let popup = Arc::new(AtomicBool::new(false));
    let seen = popup.clone();
    std::thread::spawn(move || {
        while current() {
            seen.store(popup_open(), Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(150));
        }
    });
    std::thread::spawn(move || os::watch(&os::Live, &current, &popup));
}

/// Whether our own dock stands in for the taskbar. Only matters while it hides.
pub fn set_tuck(t: Tuck) {
    *TUCK.lock().unwrap_or_else(|e| e.into_inner()) = t;
}

fn tuck() -> Tuck {
    *TUCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Brings the tucked-away taskbar out for its tray. See `dock::visit` for when it goes again.
pub fn visit_tray() {
    VISITING.store(true, Ordering::SeqCst);
    VISIT.store(true, Ordering::SeqCst);
}

pub fn visiting() -> bool {
    VISITING.load(Ordering::SeqCst)
}

/// Puts the taskbar, the work area and maximised windows back. Safe to call at any time and
/// more than once.
pub fn restore() {
    let _acting = acting();
    TURN.fetch_add(1, Ordering::SeqCst);
    HIDE.store(false, Ordering::SeqCst);
    os::restore(&os::Live);
    os::mark(false);
}

/// Puts right what an earlier run left behind if it ended without `restore`: a taskbar that is
/// invisible or off screen, and its strip. Does nothing while another Ace Rig is hiding it.
pub fn recover() {
    let _acting = acting();
    if !os::marked() {
        // What this process knows may be older than the note.
        room::reload();
        os::restore(&os::Live);
    }
}

const GUARD_ARG: &str = "--taskbar-guard";

/// Starts a second, windowless Ace Rig that waits for this one to end, however it ends, and
/// then brings the taskbar back. Without it a crash, or Windows closing a hung Ace Rig,
/// leaves the taskbar hidden until Ace Rig is started again. It also watches how Explorer
/// gets on when the part inside it leaves without an Ace Rig to see that.
pub fn start_guard() -> std::io::Result<()> {
    static GUARD: Guard = Guard::new(GUARD_ARG, "taskbar guard");
    GUARD.start()
}

/// One guard: a windowless Ace Rig started with `arg` and the number of this one, which it waits
/// for. The taskbar has one, and the look of windows another.
pub struct Guard {
    arg: &'static str,
    /// What the log calls it.
    name: &'static str,
    child: Mutex<Option<std::process::Child>>,
    /// Its last start failed, so the log is owed a line when it runs after all.
    failed: AtomicBool,
}

impl Guard {
    pub const fn new(arg: &'static str, name: &'static str) -> Guard {
        Guard { arg, name, child: Mutex::new(None), failed: AtomicBool::new(false) }
    }

    /// Does nothing while the one started here is alive. No other counts: a guard left by the
    /// version before watches the Ace Rig before, and is no program of this one.
    pub fn start(&self) -> std::io::Result<()> {
        let mut child = self.child.lock().unwrap_or_else(|e| e.into_inner());
        if child.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None))) {
            return Ok(());
        }
        let pid = std::process::id().to_string();
        let run = |program: &std::path::Path| std::process::Command::new(program).arg(self.arg).arg(&pid).spawn();
        let started = std::env::current_exe().and_then(|own| match std::env::var_os("LOCALAPPDATA") {
            Some(base) => started_from(&own, &std::path::PathBuf::from(base).join("AceRig"), run, std::thread::sleep),
            None => run(&own).map(|c| (c, None)),
        });
        let (new, earlier) = started.inspect_err(|_| self.failed.store(true, Ordering::SeqCst))?;
        *child = Some(new);
        // What did not work at first is worth a line, but it is no failure.
        match (earlier, self.failed.swap(false, Ordering::SeqCst)) {
            (Some(e), _) => guard_note(&format!("the {} needed another attempt to start: {e}", self.name)),
            (None, true) => guard_note(&format!("the {} started after all", self.name)),
            (None, false) => {}
        }
        Ok(())
    }

    /// Ends it: nothing is left for it to put back.
    pub fn stop(&self) {
        if let Some(mut c) = self.child.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// Adds a line to Ace Rig's log. Tests keep out of the real one.
fn guard_note(text: &str) {
    if !cfg!(test) {
        crate::game::log(&crate::data_dir(), &format!("guard: {text}"));
    }
}

/// How long to wait before each further attempt, in milliseconds. What is in the way is gone in a
/// moment, another Ace Rig at the same file or a scanner reading the new copy, and whoever asks
/// must not be held up.
const GUARD_WAITS_MS: [u64; 3] = [40, 80, 160];

/// Both guards run from the one copy. Started together, one wrote the file the other was
/// starting, or cleared it away: so one at a time, from the copy to the start.
static GUARD_FILE: Mutex<()> = Mutex::new(());

/// Starts a guard from its copy in `folder`. With what was started comes the failure of the
/// attempt before, if it took more than one.
fn started_from<T>(own: &std::path::Path, folder: &std::path::Path, start: impl FnMut(&std::path::Path) -> std::io::Result<T>, wait: impl FnMut(Duration)) -> std::io::Result<(T, Option<std::io::Error>)> {
    let _one = GUARD_FILE.lock().unwrap_or_else(|e| e.into_inner());
    start_from_copy(|| guard_copy(own, folder), start, wait)
}

/// Makes the copy and starts it, and does both again after a wait if either fails: a copy that
/// was there may be gone by the time it is started.
fn start_from_copy<T>(mut copy: impl FnMut() -> std::io::Result<std::path::PathBuf>, mut start: impl FnMut(&std::path::Path) -> std::io::Result<T>, mut wait: impl FnMut(Duration)) -> std::io::Result<(T, Option<std::io::Error>)> {
    let (mut earlier, mut waits) = (None, GUARD_WAITS_MS.iter());
    loop {
        match copy().and_then(|program| start(&program)) {
            Ok(started) => return Ok((started, earlier)),
            Err(e) => match waits.next() {
                Some(ms) => {
                    earlier = Some(e);
                    wait(Duration::from_millis(*ms));
                }
                None => return Err(e),
            },
        }
    }
}

/// A copy of `own` in `folder` that can be run, under a name of its own: whatever ends every
/// `ace-rig.exe`, such as an installer closing a hung one, then leaves the guard alone. A file
/// that is the same program already is left as it is, in use or not. One that is another version
/// and still in use, by an earlier guard that is finishing, leaves the second name.
/// Never `own` itself: that guard would end together with Ace Rig when it matters.
fn guard_copy(own: &std::path::Path, folder: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
    const NAMES: [&str; 2] = ["taskbar-guard.exe", "taskbar-guard-2.exe"];
    std::fs::create_dir_all(folder)?;
    let ours = std::fs::read(own)?;
    let same = |copy: &std::path::Path| copy.metadata().is_ok_and(|m| m.len() == ours.len() as u64) && std::fs::read(copy).is_ok_and(|b| b == ours);
    let mut result = Err(std::io::ErrorKind::NotFound.into());
    for copy in NAMES.map(|n| folder.join(n)) {
        // Not written again when it need not be: a guard may run from it.
        result = if same(&copy) { Ok(copy) } else { std::fs::copy(own, &copy).map(|_| copy) };
        if result.is_ok() {
            break;
        }
    }
    if let Ok(used) = &result {
        // One that still runs cannot be deleted. The next start tries again.
        for old in NAMES.map(|n| folder.join(n)).iter().filter(|p| *p != used) {
            let _ = std::fs::remove_file(old);
        }
    }
    result
}

/// Runs as that guard when started as one. True means the work is done and the caller must
/// not start the app.
pub fn ran_as_guard() -> bool {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some(GUARD_ARG) {
        return false;
    }
    if let Some(pid) = args.next().and_then(|a| a.parse::<u32>().ok()) {
        let see_off = crate::hook::follow(pid);
        // The part inside Explorer notices the end too. It puts back the taskbar's own size
        // first, so that what is measured here is what stays.
        crate::hook::wait_until_out();
        // Leaves it alone if Ace Rig has already been started again and is hiding it.
        recover();
        // Time for the requests this posted, and the thread that tells Explorer.
        std::thread::sleep(Duration::from_millis(1500));
        see_off();
        // Explorer had some seconds to undo that, and the library may have been late.
        recover();
    }
    true
}

/// Whether the taskbar answers just now. Changing a tray icon waits for it, for seconds if need
/// be, and does so on the thread that runs our windows. So ask first, from another thread.
pub fn answers() -> bool {
    os::answers(&os::Live)
}

/// The same for a window class of one's choice.
pub fn answers_as(class: &str) -> bool {
    os::answers_as(class)
}

/// Every taskbar, one per monitor that has one.
pub fn bars() -> Vec<BarInfo> {
    os::bars()
}

/// A taskbar as it stands this moment, for what has to keep clear of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BarNow {
    pub window: isize,
    pub monitor: Rect,
    pub edge: Edge,
    /// None while it is out of view.
    pub rect: Option<Rect>,
}

/// Of two places of the same taskbar, the one that comes further into the screen.
fn further_in(edge: Edge, a: Rect, b: Rect) -> Rect {
    let first = match edge {
        Edge::Left => a.2 >= b.2,
        Edge::Right => a.0 <= b.0,
        Edge::Top => a.3 >= b.3,
        Edge::Bottom => a.1 <= b.1,
    };
    if first {
        a
    } else {
        b
    }
}

/// Every taskbar as it stands. For one that Ace Rig is moving, the place to keep clear of: where
/// it is about to be on its way in, and where it still is on its way out.
pub fn bars_now() -> Vec<BarNow> {
    os::bars_now(&os::Live)
}

/// The screen that the app in front fills, as a game does.
pub fn full_screen_in_front() -> Option<Rect> {
    os::full_screen_in_front()
}

/// Those of the given windows that fill a screen, each with that screen. Waits for nobody.
pub fn filling(windows: &[isize]) -> Vec<(isize, Rect)> {
    os::filling(windows)
}

/// Every window that fills its screen, in front or not.
pub fn full_screen_windows() -> Vec<isize> {
    os::full_screen_windows()
}

/// Moves the taskbar to another edge of the screen.
pub fn set_edge(edge: Edge) -> Result<(), String> {
    os::save_edge(edge)?;
    if hidden() {
        // Shows where it went, and lets Explorer lay it out in view.
        SHOW_UNTIL.store(now_ms() + 2000, Ordering::SeqCst);
    }
    os::nudge();
    Ok(())
}

#[cfg(all(test, windows))]
pub(crate) use os::stand_ins;

#[cfg(windows)]
mod os {
    use super::*;
    use std::collections::HashMap;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT};
    use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO};
    use windows_sys::Win32::System::Threading::{CreateMutexW, OpenMutexW};
    use windows_sys::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_LWIN, VK_RWIN};
    use windows_sys::Win32::UI::Shell::{SHAppBarMessage, ABM_GETSTATE, ABS_AUTOHIDE, APPBARDATA};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    const TASKBAR_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
    const MARK: &str = r"Local\AceRigTaskbarHidden";
    /// The right to wait on a mutex, enough to see that it exists.
    const SYNCHRONIZE: u32 = 0x0010_0000;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Real pixels on every monitor, whatever each one's scaling, for as long as this lives.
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

    /// The desktop as this module sees it. Tests replace the parts that would touch the real one.
    pub trait Desk {
        /// The window classes of the main taskbar and of those on other monitors.
        fn classes(&self) -> [&'static str; 2] {
            ["Shell_TrayWnd", "Shell_SecondaryTrayWnd"]
        }
        fn monitors(&self) -> Vec<Monitor> {
            monitors()
        }
        /// Sets the work area of the monitor holding `r`, telling nobody.
        fn set_work(&self, r: Rect) {
            let mut want = RECT { left: r.0, top: r.1, right: r.2, bottom: r.3 };
            unsafe { SystemParametersInfoW(SPI_SETWORKAREA, 0, &mut want as *mut RECT as *mut _, 0) };
        }
        /// Tells every window that work areas changed, without waiting for any.
        fn announce(&self) {
            unsafe { SendNotifyMessageW(HWND_BROADCAST, WM_SETTINGCHANGE, SPI_SETWORKAREA as usize, 0) };
        }
        fn pointer(&self) -> (i32, i32) {
            let mut p = POINT { x: 0, y: 0 };
            unsafe { GetCursorPos(&mut p) };
            (p.x, p.y)
        }
        fn button_down(&self) -> bool {
            (unsafe { GetAsyncKeyState(VK_LBUTTON as i32) }) < 0
        }
        fn win_key_down(&self) -> bool {
            [VK_LWIN, VK_RWIN].iter().any(|k| (unsafe { GetAsyncKeyState(*k as i32) }) < 0)
        }
        /// How long this taskbar must have answered steadily before anything is done to it (ms).
        /// One of an Explorer that has only just started was seen to hang when it was slid away.
        fn trial_ms(&self, w: HWND) -> u64 {
            match taskbar_hook::guard::age(pid_of(w)) {
                Some(age) if age >= Duration::from_secs(60) => 0,
                _ => 5_000,
            }
        }
        /// Windows' own "animation effects" setting.
        fn animations(&self) -> bool {
            let mut on = 1i32;
            unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &mut on as *mut i32 as *mut _, 0) };
            on != 0
        }
        fn foreground(&self) -> HWND {
            unsafe { GetForegroundWindow() }
        }
        /// Whether the app in front has a menu open.
        fn menu_open(&self) -> bool {
            let mut info: GUITHREADINFO = unsafe { std::mem::zeroed() };
            info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
            let thread = unsafe { GetWindowThreadProcessId(self.foreground(), null_mut()) };
            thread != 0 && unsafe { GetGUIThreadInfo(thread, &mut info) } != 0 && info.flags & (GUI_INMENUMODE | GUI_POPUPMENUMODE) != 0
        }
        /// The edge chosen in Windows' settings.
        fn saved_edge(&self) -> Option<Edge> {
            let key = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER).open_subkey(TASKBAR_KEY).ok()?;
            edge_from_number(key.get_value("TaskbarLocation").ok()?)
        }
        /// Windows' own auto-hide. Explorer has to answer, so a thread asks and we wait only a
        /// moment. Its saved setting (StuckRects3) is no substitute: it was seen saying "on"
        /// while the taskbar's auto-hide was off.
        fn auto_hide(&self) -> bool {
            let (send, answer) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let mut data: APPBARDATA = unsafe { std::mem::zeroed() };
                data.cbSize = std::mem::size_of::<APPBARDATA>() as u32;
                let _ = send.send((unsafe { SHAppBarMessage(ABM_GETSTATE, &mut data) }) as u32 & ABS_AUTOHIDE != 0);
            });
            answer.recv_timeout(Duration::from_millis(300)).unwrap_or(false)
        }
        /// Asks Explorer to lay its taskbar out again.
        fn nudge(&self) {
            nudge()
        }
    }

    pub struct Live;
    impl Desk for Live {}

    fn tuple(r: RECT) -> Rect {
        (r.left, r.top, r.right, r.bottom)
    }

    fn monitors() -> Vec<Monitor> {
        unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> i32 {
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(m, &mut info) != 0 {
                (*(out as *mut Vec<Monitor>)).push(Monitor { rect: tuple(info.rcMonitor), work: tuple(info.rcWork), primary: info.dwFlags & MONITORINFOF_PRIMARY != 0 });
            }
            1
        }
        let mut all: Vec<Monitor> = Vec::new();
        unsafe { EnumDisplayMonitors(null_mut(), null(), Some(each), &mut all as *mut _ as LPARAM) };
        all
    }

    fn top_windows() -> Vec<HWND> {
        unsafe extern "system" fn each(w: HWND, out: LPARAM) -> i32 {
            (*(out as *mut Vec<HWND>)).push(w);
            1
        }
        let mut all: Vec<HWND> = Vec::new();
        unsafe { EnumWindows(Some(each), &mut all as *mut _ as LPARAM) };
        all
    }

    fn rect_of(w: HWND) -> Option<Rect> {
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        (unsafe { GetWindowRect(w, &mut r) } != 0).then(|| tuple(r))
    }

    fn class_of(w: HWND) -> String {
        let mut buf = [0u16; 96];
        let n = unsafe { GetClassNameW(w, buf.as_mut_ptr(), buf.len() as i32) }.max(0) as usize;
        String::from_utf16_lossy(&buf[..n])
    }

    fn pid_of(w: HWND) -> u32 {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(w, &mut pid) };
        pid
    }

    fn visible(w: HWND) -> bool {
        unsafe { IsWindowVisible(w) != 0 }
    }

    fn traits_of(w: HWND) -> Traits {
        let style = unsafe { GetWindowLongW(w, GWL_STYLE) } as u32;
        let mut cloaked = 0u32;
        unsafe { DwmGetWindowAttribute(w, DWMWA_CLOAKED as u32, &mut cloaked as *mut u32 as *mut _, 4) };
        Traits {
            visible: style & WS_VISIBLE != 0,
            maximised: style & WS_MAXIMIZE != 0,
            minimised: style & WS_MINIMIZE != 0,
            framed: style & WS_CAPTION == WS_CAPTION || style & WS_THICKFRAME != 0,
            cloaked: cloaked != 0,
            hung: unsafe { IsHungAppWindow(w) } != 0,
        }
    }

    /// One taskbar as it is right now.
    #[derive(Clone, Copy)]
    pub struct Bar {
        pub window: HWND,
        pub main: bool,
        pub monitor: Monitor,
        pub edge: Edge,
        pub place: Place,
        pub home: Rect,
        pub visible: bool,
    }

    pub fn find_bars(desk: &dyn Desk) -> Vec<Bar> {
        let monitors = desk.monitors();
        let mut all = Vec::new();
        for (class, main) in desk.classes().into_iter().zip([true, false]) {
            let class = wide(class);
            let mut window = null_mut();
            loop {
                window = unsafe { FindWindowExW(null_mut(), window, class.as_ptr(), null()) };
                if window.is_null() {
                    break;
                }
                let Some(r) = rect_of(window).filter(|r| r.2 > r.0 && r.3 > r.1) else { continue };
                let Some(monitor) = monitor_for_bar(r, main, &monitors) else { continue };
                let mut edge = edge_of(r, monitor.rect);
                if place_of(r, edge, monitor.rect) == Place::Lost {
                    // Its position says little now, so ask the settings, if the shape agrees.
                    let upright = |e: Edge| matches!(e, Edge::Left | Edge::Right);
                    edge = desk.saved_edge().filter(|e| upright(*e) == upright(edge)).unwrap_or(edge);
                }
                all.push(Bar { window, main, monitor, edge, place: place_of(r, edge, monitor.rect), home: home(r, edge, monitor.rect), visible: visible(window) });
            }
        }
        all
    }

    /// Asks for a move without the message that lets Explorer refuse it.
    fn move_to(w: HWND, r: Rect, after: HWND, flags: u32) {
        let flags = flags | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOSENDCHANGING | SWP_ASYNCWINDOWPOS;
        unsafe { SetWindowPos(w, after, r.0, r.1, 0, 0, flags) };
    }

    /// Puts a taskbar that is off its screen back at its edge.
    fn bring_home(bar: &Bar) {
        if bar.place == Place::Lost {
            move_to(bar.window, bar.home, null_mut(), SWP_NOZORDER);
        }
    }

    /// Shows a taskbar as it is. With ShowWindow Explorer is asked first, and may answer with
    /// another size.
    fn show(w: HWND) {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSENDCHANGING | SWP_ASYNCWINDOWPOS | SWP_SHOWWINDOW;
        unsafe { SetWindowPos(w, null_mut(), 0, 0, 0, 0, flags) };
    }

    /// Hides a taskbar at the given place, in one step so it is never seen there. Like `show`,
    /// without asking Explorer: told by ShowWindow, it was seen taking its strip back twice.
    /// Only ShowWindow takes the keyboard from it, though, so one `in_front` is told that way.
    fn hide_at(w: HWND, r: Rect, in_front: bool) {
        if in_front {
            unsafe { ShowWindowAsync(w, SW_HIDE) };
        }
        move_to(w, r, null_mut(), SWP_NOZORDER | SWP_HIDEWINDOW);
    }

    /// Explorer drops its taskbar behind windows that cover the whole monitor, and maximised
    /// ones now do.
    fn raise(bar: &Bar) {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOSENDCHANGING | SWP_ASYNCWINDOWPOS;
        unsafe { SetWindowPos(bar.window, HWND_TOPMOST, 0, 0, 0, 0, flags) };
    }

    fn on_top(w: HWND) -> bool {
        (unsafe { GetWindowLongW(w, GWL_EXSTYLE) }) as u32 & WS_EX_TOPMOST != 0
    }

    /// Windows that did not take their new size: how often they were asked, and when last.
    /// Some limit themselves, and those of elevated programs refuse.
    pub type Asked = HashMap<isize, (u32, u64)>;

    /// Fits maximised windows to the given work areas, one per monitor with its taskbar's edge.
    /// The monitor's work area has to be right first: Windows cuts windows down to it.
    pub fn refit_windows(desk: &dyn Desk, areas: &[(Rect, Edge, Rect)], asked: &mut Asked, now: u64, all: bool) {
        const TRIES: u32 = 3;
        const FORGET_MS: u64 = 30_000;
        /// Time to act on a request before it is repeated.
        const WAIT_MS: u64 = 300;
        asked.retain(|_, (_, at)| now.saturating_sub(*at) < FORGET_MS);
        if areas.is_empty() {
            return;
        }
        let monitors = desk.monitors();
        for w in top_windows() {
            // Cheapest question first: few windows are maximised.
            if unsafe { IsZoomed(w) } == 0 || !may_refit(traits_of(w), all) {
                continue;
            }
            let Some(r) = rect_of(w) else { continue };
            let Some(m) = monitor_of(r, &monitors) else { continue };
            let Some((_, edge, area)) = areas.iter().find(|a| a.0 == m.rect) else { continue };
            // With room taken for a dock more than one side may be off, and `refit` minds only one.
            let dock = room::wanted(m.rect) != [0; 4];
            let to = room::refit(r, &room::olds(m.rect), *area).or_else(|| if dock { None } else { refit(r, *edge, *area) });
            let Some(to) = to else {
                asked.remove(&(w as isize));
                continue;
            };
            let entry = asked.entry(w as isize).or_insert((0, now));
            if entry.0 >= TRIES || (entry.0 > 0 && now < entry.1 + WAIT_MS) {
                continue;
            }
            *entry = (entry.0 + 1, now);
            let flags = SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
            if unsafe { SetWindowPos(w, null_mut(), to.0, to.1, to.2 - to.0, to.3 - to.1, flags) } == 0 {
                entry.0 = TRIES;
            }
        }
    }

    /// The true places and edges of taskbars that are sliding, for `restore` to use midway.
    static SLIDING: Mutex<Vec<(isize, Rect, Edge)>> = Mutex::new(Vec::new());

    fn sliding() -> std::sync::MutexGuard<'static, Vec<(isize, Rect, Edge)>> {
        SLIDING.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Taskbars on their way, and the place of each to keep clear of. Their windows are not asked:
    /// read halfway through a move they seem to be somewhere else.
    static GOING: Mutex<Vec<BarNow>> = Mutex::new(Vec::new());

    fn going() -> std::sync::MutexGuard<'static, Vec<BarNow>> {
        GOING.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Tells the notifications what to keep clear of, so that they move in the same step.
    fn tell(bar: &Bar, to: Rect) {
        {
            let mut all = going();
            all.retain(|b| b.window != bar.window as isize);
            all.push(BarNow { window: bar.window as isize, monitor: bar.monitor.rect, edge: bar.edge, rect: Some(to) });
        }
        crate::notify::wake();
    }

    /// How a taskbar on its way in has waited for notifications to make room.
    #[derive(Clone, Copy, Default)]
    struct Wait {
        /// Since when it waits now, if it does.
        since: Option<u64>,
        /// How long it waited the times before.
        spent: u64,
    }

    /// Whether a taskbar on its way in should wait another step, because a notification has not
    /// left `to` yet. Its program may be slow, so not for long: counted is the time it waits, over
    /// the whole way in. Counted from the first wait on, a notification that fell behind later was
    /// not waited for at all.
    fn must_wait(held: &mut Option<Wait>, now: u64, to: Rect) -> bool {
        const LONGEST_MS: u64 = 60;
        if !crate::notify::in_the_way(to) {
            // It has made room. What is left of the time is for the next wait.
            if let Some(wait) = held {
                if let Some(since) = wait.since.take() {
                    wait.spent += now.saturating_sub(since);
                }
            }
            return false;
        }
        let wait = held.get_or_insert_default();
        let since = *wait.since.get_or_insert(now);
        wait.spent + now.saturating_sub(since) < LONGEST_MS
    }

    /// It has arrived, so its window says where it is.
    fn arrived(w: HWND) {
        let was = {
            let mut all = going();
            let n = all.len();
            all.retain(|b| b.window != w as isize);
            n != all.len()
        };
        if was {
            crate::notify::wake();
        }
    }

    pub fn bars_now(desk: &dyn Desk) -> Vec<BarNow> {
        let _px = RealPixels::new();
        let going = going().clone();
        let real = |w: HWND| rect_of(w).filter(|_| visible(w));
        find_bars(desk)
            .into_iter()
            .map(|b| match going.iter().find(|g| g.window == b.window as isize) {
                Some(g) => *g,
                None => BarNow { window: b.window as isize, monitor: b.monitor.rect, edge: b.edge, rect: real(b.window) },
            })
            .collect()
    }

    /// The screen an app's window fills. The desktop and the taskbar's own windows do not count.
    fn fills(w: HWND, monitors: &[Monitor]) -> Option<Rect> {
        let r = rect_of(w)?;
        let screen = monitor_of(r, monitors)?.rect;
        // The cheap part first: most windows are smaller.
        if !is_full_screen(r, screen, false, false) {
            return None;
        }
        let (class, t) = (class_of(w), traits_of(w));
        let shell = is_bar(&class) || keeps_bar(&class) || matches!(class.as_str(), "Progman" | "WorkerW") || crate::dash::is(w as isize);
        (!shell && is_full_screen(r, screen, t.maximised, t.framed)).then_some(screen)
    }

    pub fn full_screen_in_front() -> Option<Rect> {
        let _px = RealPixels::new();
        let front = unsafe { GetForegroundWindow() };
        if front.is_null() {
            return None;
        }
        fills(front, &monitors())
    }

    pub fn filling(windows: &[isize]) -> Vec<(isize, Rect)> {
        let _px = RealPixels::new();
        let monitors = monitors();
        windows.iter().filter_map(|w| Some((*w, fills(*w as HWND, &monitors)?))).collect()
    }

    pub fn full_screen_windows() -> Vec<isize> {
        let _px = RealPixels::new();
        let monitors = monitors();
        let there = |w: &HWND| visible(*w) && fills(*w, &monitors).is_some() && !traits_of(*w).cloaked;
        top_windows().into_iter().filter(there).map(|w| w as isize).collect()
    }

    /// A taskbar on its way in or out.
    struct Slide {
        bar: Bar,
        /// Where it was last told to go, and when.
        asked: Rect,
        at: u64,
        /// It has obeyed since, so finding it at home again means that it was put back.
        moved: bool,
        put_back: u32,
        /// It is out of view and has been told to hide and go home.
        leaving: bool,
    }

    /// Explorer keeps taking its strip back. It gets its way for longer and longer.
    #[derive(Default)]
    struct Patience {
        tries: u32,
        at: u64,
    }

    /// Into Ace Rig's log: what Explorer does cannot be seen in any other way afterwards.
    fn note(what: &str) {
        if !cfg!(test) {
            crate::game::log(&crate::data_dir(), &format!("taskbar: {what}"));
        }
    }

    impl Patience {
        /// Tries in a row before the first pause, which doubles from then on.
        const FREE: u32 = 5;
        const PAUSE_MS: u64 = 2_000;
        const LONGEST_MS: u64 = 60_000;
        /// What lasted this long starts the count again.
        const HELD_MS: u64 = 5_000;

        fn pause(&self) -> u64 {
            match self.tries.checked_sub(Self::FREE) {
                None => 0,
                Some(n) => (Self::PAUSE_MS << n.min(5)).min(Self::LONGEST_MS),
            }
        }
        /// Whether to do it now. Then it counts.
        fn again(&mut self, now: u64) -> bool {
            if self.tries > 0 && now < self.at + self.pause() {
                return false;
            }
            // The pause itself does not mean that it held.
            if now >= self.at + self.pause() + Self::HELD_MS {
                self.tries = 0;
            }
            (self.tries, self.at) = (self.tries + 1, now);
            if self.tries == Self::FREE {
                note("Explorer keeps taking the taskbar's strip back, so Ace Rig waits longer between tries.");
            }
            true
        }
    }

    #[derive(Default)]
    struct Track {
        /// It has passed its trial. Until then: how long that is, since when it has answered
        /// every time, and when to ask again.
        steady: bool,
        trial: Option<u64>,
        since: Option<u64>,
        ask_at: u64,
        claiming: Patience,
        reveal: Reveal,
        /// The share of the slide done: 0 away, 1 in view.
        done: f32,
        stepped: u64,
        slide: Option<Slide>,
        /// Its waits for a notification to make room, since the first.
        held: Option<Wait>,
        /// Slides in a row that Explorer spoiled, and until when not to try another.
        spoiled: u32,
        plain_until: u64,
    }

    impl Track {
        fn is_steady(&mut self, desk: &dyn Desk, w: HWND, now: u64) -> bool {
            const ASK_MS: u64 = 500;
            if !self.steady && now >= self.ask_at {
                self.ask_at = now + ASK_MS;
                let trial = *self.trial.get_or_insert_with(|| desk.trial_ms(w));
                self.since = if window_answers(w) { self.since.or(Some(now)) } else { None };
                self.steady = self.since.is_some_and(|s| now >= s + trial);
            }
            self.steady
        }

        /// Brings the taskbar one frame closer to being in view, or away.
        fn drive(&mut self, bar: &Bar, now: u64, want: bool, slide_ms: u32, in_front: bool) {
            /// The first frame moves at once instead of waiting for time to pass.
            const FIRST_MS: u64 = 8;
            const GIVE_UP_MS: u64 = 500;
            /// Being put back this often ends a slide.
            const PUT_BACK: u32 = 3;
            const AHEAD_MS: f32 = 8.0;
            let w = bar.window;
            if unsafe { IsHungAppWindow(w) } != 0 {
                return;
            }
            let slide_ms = if now < self.plain_until { 0 } else { slide_ms };
            if self.slide.is_none() {
                self.done = if bar.visible { 1.0 } else { 0.0 };
                if want == bar.visible {
                    arrived(w);
                    self.held = None;
                    if want {
                        bring_home(bar);
                    }
                    return;
                }
                if want {
                    // Explorer may well want its strip as its bar comes and goes.
                    self.claiming = Patience::default();
                }
                if slide_ms == 0 {
                    if want {
                        tell(bar, bar.home);
                        if must_wait(&mut self.held, now, bar.home) {
                            return;
                        }
                        bring_home(bar);
                        show(w);
                        raise(bar);
                    } else {
                        // Until it is gone.
                        tell(bar, bar.home);
                        hide_at(w, bar.home, in_front);
                    }
                    return;
                }
                self.stepped = now.saturating_sub(FIRST_MS);
                sliding().push((w as isize, bar.home, bar.edge));
                self.slide = Some(Slide { bar: *bar, asked: bar.home, at: now, moved: false, put_back: 0, leaving: false });
            }
            let Some(s) = &mut self.slide else { return };
            let is_at = rect_of(w).unwrap_or(s.bar.home);
            if size(is_at) != size(s.bar.home) {
                // The part inside Explorer gave it another size on the way.
                s.bar.home = flush(is_at, s.bar.edge, s.bar.monitor.rect);
                (s.asked, s.moved) = (is_at, false);
                sliding().iter_mut().filter(|e| e.0 == w as isize).for_each(|e| e.1 = s.bar.home);
            }
            let home = s.bar.home;
            let shown = visible(w);

            if s.leaving {
                if (is_at == home && !shown) || now > s.at + GIVE_UP_MS {
                    self.finish(w);
                }
                return;
            }
            s.moved |= s.asked != home && is_at == s.asked;
            let put_back = s.moved && s.asked != home && is_at == home;
            if put_back {
                s.put_back += 1;
                s.moved = false;
            }
            let spoiled = s.put_back >= PUT_BACK;
            if spoiled {
                s.put_back = 0;
                self.spoiled += 1;
                if self.spoiled >= 2 {
                    self.spoiled = 0;
                    self.plain_until = now + 60_000;
                }
            }
            let part = if slide_ms == 0 || spoiled { 1.0 } else { now.saturating_sub(self.stepped) as f32 / slide_ms as f32 };
            self.stepped = now;
            let done = self.done;
            self.done = (done + if want { part } else { -part }).clamp(0.0, 1.0);

            if self.done <= 0.0 && !want {
                if shown {
                    tell(&s.bar, is_at);
                }
                hide_at(w, home, in_front);
                (s.asked, s.at, s.leaving) = (home, now, true);
                return;
            }
            if self.done >= 1.0 && want && shown && is_at == home {
                return self.finish(w);
            }
            // One request at a time, or a slow Explorer would play them all back late.
            let waiting = is_at != s.asked && !put_back && now < s.at + 32;
            let to = slid(home, s.bar.edge, s.bar.monitor.rect, ease(self.done));
            if waiting || (to == is_at && shown) {
                return;
            }
            // Notifications make room before it comes, and follow it out.
            if want {
                let ahead = if slide_ms > 0 { AHEAD_MS / slide_ms as f32 } else { 0.0 };
                let next = slid(home, s.bar.edge, s.bar.monitor.rect, ease(self.done + ahead));
                tell(&s.bar, if shown { further_in(s.bar.edge, next, is_at) } else { next });
                if must_wait(&mut self.held, now, to) {
                    self.done = done;
                    return;
                }
            } else if shown {
                tell(&s.bar, is_at);
            }
            if shown {
                move_to(w, to, null_mut(), SWP_NOZORDER);
            } else {
                move_to(w, to, HWND_TOPMOST, SWP_SHOWWINDOW);
            }
            (s.asked, s.at) = (to, now);
        }

        fn finish(&mut self, w: HWND) {
            self.slide = None;
            self.held = None;
            sliding().retain(|s| s.0 != w as isize);
            arrived(w);
        }
    }

    /// A work area with the dock's room taken from it. Without a dock it stays as it is.
    fn with_room(work: Rect, screen: Rect) -> Rect {
        let (had, wants) = (room::had(screen), room::wanted(screen));
        if had == [0; 4] && wants == [0; 4] {
            return work;
        }
        room::fit(work, screen, had, wants)
    }

    /// Notes the room before it is taken. Without the note a crash would leave it taken.
    fn take_room(screen: Rect, was: Rect, area: Rect) -> bool {
        let wants = room::wanted(screen);
        if wants != [0; 4] || room::had(screen) != [0; 4] {
            room::remember(screen, was);
            room::remember(screen, area);
        }
        room::note(screen, wants)
    }

    /// Keeps the taskbars hidden, one step at a time.
    #[derive(Default)]
    pub struct Watcher {
        looked: Option<u64>,
        fit_at: u64,
        tracks: HashMap<isize, Track>,
        /// The edges that bring a taskbar back, as last seen.
        strips: Vec<Rect>,
        pointer: (i32, i32),
        /// Nothing shows, slides or waits, so a glance at the pointer is enough.
        resting: bool,
        /// Explorer may take its strip back until about then, so there is no resting yet.
        settled_at: u64,
        front: isize,
        win_key_at: Option<u64>,
        /// The taskbar has the keyboard (Win+T, Win+B): where the pointer was then.
        keyboard: Option<(i32, i32)>,
        /// The taskbar the pointer took hold of; dragging may lead off it.
        grip: Option<isize>,
        asked: Asked,
        pub tuck: Tuck,
        /// A visit to the tray, and the window that was in front when it began.
        visit: Option<(visit::Visit, isize)>,
    }

    impl Watcher {
        pub fn begin_visit(&mut self, desk: &dyn Desk, now: u64) {
            self.visit = Some((visit::Visit::begin(now), desk.foreground() as isize));
        }

        pub fn visiting(&self) -> bool {
            self.visit.is_some()
        }

        pub fn step(&mut self, desk: &dyn Desk, now: u64, popup: bool, show_until: u64, options: HideOptions) -> Pace {
            const LOOK_MS: u64 = 200;
            const FIT_MS: u64 = 1000;
            const NEAR: i32 = 150;
            let _px = RealPixels::new();
            let at = desk.pointer();
            if desk.win_key_down() {
                self.win_key_at = Some(now);
            }
            let front = desk.foreground();
            let regular = self.looked.is_none_or(|t| now >= t + LOOK_MS);
            let away = self.strips.iter().map(|s| distance(at, *s)).min().unwrap_or(i32::MAX);
            if self.resting && self.visit.is_none() && !regular && away > 0 && front as isize == self.front && now >= show_until {
                let moving = std::mem::replace(&mut self.pointer, at) != at;
                return if moving && away < NEAR { Pace::Quick } else { Pace::Idle };
            }
            if regular {
                self.looked = Some(now);
            }

            let monitors = desk.monitors();
            let bars = find_bars(desk);
            // Explorer may have restarted: its old windows are gone.
            self.tracks.retain(|w, t| {
                let there = bars.iter().any(|b| b.window as isize == *w);
                if !there && t.slide.is_some() {
                    t.finish(*w as HWND);
                }
                there
            });

            let down = desk.button_down();
            if !down {
                self.grip = None;
            }
            let (class, front_rect) = if front.is_null() { (String::new(), None) } else { (class_of(front), rect_of(front)) };
            let front_monitor = front_rect.and_then(|r| monitor_of(r, &monitors)).map(|m| m.rect);
            // Shell windows outlive their use: closed ones stay behind, cloaked or empty.
            let flyout_open = keeps_bar(&class) && front_rect.is_some_and(|r| r.2 > r.0 && r.3 > r.1) && {
                let t = traits_of(front);
                t.visible && !t.cloaked
            };
            let bar_in_front = bars.iter().any(|b| b.window == front);
            // A menu a program draws itself: a window without a frame that has come to the front.
            let popup_in_front = self.visit.is_some_and(|(_, before)| before != front as isize) && !front.is_null() && !bar_in_front && {
                let t = traits_of(front);
                t.visible && !t.cloaked && !t.framed
            };
            let touchable = self.tuck == Tuck::No;
            if front as isize != self.front {
                self.front = front as isize;
                let by_key = self.win_key_at.is_some_and(|t| now < t + 1000);
                self.keyboard = (bar_in_front && by_key).then_some(at);
            }
            // Merely being in front does not keep the taskbar: it stays in front after a click.
            if self.keyboard.is_some_and(|p| (p.0 - at.0).abs().max((p.1 - at.1).abs()) > 8) {
                self.keyboard = None;
            }
            let full_screen = |screen: Rect| {
                let shell = bar_in_front || crate::dash::is(front as isize) || is_bar(&class) || keeps_bar(&class) || matches!(class.as_str(), "Progman" | "WorkerW");
                !shell
                    && front_rect.is_some_and(|r| {
                        let t = traits_of(front);
                        is_full_screen(r, screen, t.maximised, t.framed)
                    })
            };

            let mut areas = Vec::new();
            let mut claimed = false;
            self.strips.clear();
            for found in &bars {
                let id = found.window as isize;
                let track = self.tracks.entry(id).or_default();
                if !track.is_steady(desk, found.window, now) {
                    continue;
                }
                // Midway, its position does not say where it belongs.
                let bar = &Bar { visible: found.visible, ..track.slide.as_ref().map_or(*found, |s| s.bar) };
                let screen = bar.monitor.rect;
                let now_at = if track.slide.is_some() { slid(bar.home, bar.edge, screen, ease(track.done)) } else { bar.home };
                let on_bar = bar.visible && inside(at, screen) && inside(at, reach(now_at, bar.edge, screen));
                if down && on_bar && self.grip.is_none() {
                    self.grip = Some(id);
                }
                let here = front_monitor.map_or(bar.main, |m| m == screen);
                let flyout = flyout_open && here && ((brings_bar(&class) && self.tuck != Tuck::Away) || (bar.visible && front_rect.is_some_and(|r| near(bar, r))));
                let keyboard = self.keyboard.is_some() && front == bar.window;
                let pointer = on_bar || self.grip == Some(id) || (bar.visible && inside(at, screen) && over_flyout(bar, at));
                let full = full_screen(screen);
                let visit = bar.main
                    && self.visit.as_mut().is_some_and(|(v, _)| {
                        let beside = popup_in_front && front_rect.is_some_and(|r| near(bar, r));
                        v.step(now, visit::Around { pointer, menu: desk.menu_open(), popup: beside || (flyout_open && here), full_screen: full })
                    });
                if bar.main && !visit {
                    self.visit = None;
                }
                // The tray menu opens beside the dock, so it no longer needs the taskbar.
                let holding = pointer || flyout || keyboard || visit || (popup && bar.main && touchable) || now < show_until;
                let strip = trigger(bar.edge, screen);
                if touchable {
                    self.strips.push(strip);
                }
                let want = track.reveal.step(now, touchable && !full && inside(at, strip), holding, bar.visible, options);
                let slides = options.slide_ms > 0 && has_room(bar.home, bar.edge, screen, &monitors) && desk.animations();
                track.drive(bar, now, want, if slides { options.slide_ms } else { 0 }, front == bar.window);
                if want && bar.visible && regular && !on_top(bar.window) {
                    raise(bar);
                }

                // The same whether the taskbar shows or not, so nothing resizes as it comes and
                // goes. Explorer takes the strip back now and then: after a display change, a
                // move to another edge, or a restart.
                let work = monitors.iter().find(|m| m.rect == screen).map_or(bar.monitor.work, |m| m.work);
                let area = with_room(claim(work, bar.edge, screen), screen);
                let mut ours = true;
                if area != work {
                    // Explorer may insist on its strip. Then it keeps it for a while, and the
                    // windows are left as they are instead of changing size with it.
                    if track.claiming.again(now) && take_room(screen, work, area) {
                        desk.set_work(area);
                        claimed = true;
                    } else {
                        ours = false;
                    }
                }
                // A running full-screen game is not disturbed; the next look comes after it.
                if !full && ours {
                    areas.push((screen, bar.edge, area));
                }
            }
            // A strip may also stand on a screen without a taskbar.
            for m in monitors.iter().filter(|m| regular && !bars.iter().any(|b| b.monitor.rect == m.rect)) {
                if room::had(m.rect) == [0; 4] && room::wanted(m.rect) == [0; 4] {
                    continue;
                }
                let area = with_room(m.work, m.rect);
                if area != m.work && take_room(m.rect, m.work, area) {
                    desk.set_work(area);
                    claimed = true;
                }
                if !full_screen(m.rect) {
                    areas.push((m.rect, Edge::Bottom, area));
                }
            }
            if claimed || now >= self.fit_at {
                refit_windows(desk, &areas, &mut self.asked, now, false);
                // Soon again after a change, for any window that missed it.
                self.fit_at = now + if claimed { FIT_MS / 3 } else { FIT_MS };
            }
            let sliding = self.tracks.values().any(|t| t.slide.is_some());
            if sliding {
                self.settled_at = now + 600;
            }
            self.resting = !sliding && now >= self.settled_at && bars.iter().all(|b| !b.visible) && self.tracks.values().all(|t| t.reveal.touched.is_none() && t.held.is_none());
            match (sliding, self.resting) {
                (true, _) => Pace::Frame,
                (_, false) => Pace::Quick,
                _ => Pace::Idle,
            }
        }
    }

    /// Hides the taskbars until `current` says otherwise.
    pub fn watch(desk: &dyn Desk, current: &dyn Fn() -> bool, popup: &AtomicBool) {
        let mut watcher = Watcher::default();
        VISIT.store(false, Ordering::SeqCst);
        VISITING.store(false, Ordering::SeqCst);
        loop {
            let pace = {
                let _acting = acting();
                if !current() {
                    return;
                }
                watcher.tuck = tuck();
                if VISIT.swap(false, Ordering::SeqCst) {
                    watcher.begin_visit(desk, now_ms());
                }
                let pace = watcher.step(desk, now_ms(), popup.load(Ordering::SeqCst), SHOW_UNTIL.load(Ordering::SeqCst), hide_options());
                if !watcher.visiting() && !VISIT.load(Ordering::SeqCst) {
                    VISITING.store(false, Ordering::SeqCst);
                }
                pace
            };
            // For frames, a timer rather than DwmFlush: that waits for the next composed frame,
            // however long that takes, and a stall here would leave the taskbar stuck midway.
            std::thread::sleep(Duration::from_millis(match pace {
                Pace::Frame => 5,
                Pace::Quick => 10,
                Pace::Idle => 25,
            }));
        }
    }
    fn near(bar: &Bar, r: Rect) -> bool {
        let h = bar.home;
        overlap(r, (h.0 - 24, h.1 - 24, h.2 + 24, h.3 + 24)) > 0
    }

    /// The pointer is on something the taskbar opened: a preview, a jump list or a menu.
    fn over_flyout(bar: &Bar, at: (i32, i32)) -> bool {
        let w = unsafe { GetAncestor(WindowFromPoint(POINT { x: at.0, y: at.1 }), GA_ROOT) };
        if w.is_null() || w == bar.window {
            return false;
        }
        let class = class_of(w);
        if class == "#32768" {
            // Any program's menu, so only one that touches the taskbar counts.
            return rect_of(w).is_some_and(|r| near(bar, r));
        }
        pid_of(w) == pid_of(bar.window) && keeps_bar(&class)
    }

    pub fn restore(desk: &dyn Desk) {
        let _px = RealPixels::new();
        let mut areas = Vec::new();
        let auto_hide = desk.auto_hide();
        let (mut changed, mut lost) = (false, false);
        // The dock's room first, so that what follows starts from a work area without it.
        room::want(Vec::new());
        let taken = room::taken();
        for m in desk.monitors() {
            let Some(r) = taken.iter().find(|r| r.screen == m.rect) else { continue };
            let area = room::fit(m.work, m.rect, r.sides, [0; 4]);
            room::remember(m.rect, m.work);
            if area != m.work {
                desk.set_work(area);
                changed = true;
            }
        }
        for mut bar in find_bars(desk) {
            arrived(bar.window);
            let mut midway = sliding();
            if let Some(i) = midway.iter().position(|s| s.0 == bar.window as isize) {
                // Not lost, only caught sliding. Its size may be another by now.
                let (_, was, edge) = midway.remove(i);
                let now = rect_of(bar.window).unwrap_or(was);
                bar.home = if size(now) == size(was) { was } else { flush(now, edge, bar.monitor.rect) };
                (bar.edge, bar.place) = (edge, Place::Docked);
                move_to(bar.window, bar.home, null_mut(), SWP_NOZORDER);
            } else if bar.place == Place::Docked && bar.home != flush(bar.home, bar.edge, bar.monitor.rect) {
                // Sent to the place it had at another size.
                bar.home = flush(bar.home, bar.edge, bar.monitor.rect);
                move_to(bar.window, bar.home, null_mut(), SWP_NOZORDER);
            }
            drop(midway);
            if bar.place == Place::Tucked && !auto_hide {
                // Only Windows' own auto-hide leaves a sliver on purpose.
                bar.place = Place::Lost;
            }
            bring_home(&bar);
            lost |= bar.place == Place::Lost;
            // Even if it looks visible: a request to hide it may still be on its way.
            show(bar.window);
            let area = if auto_hide { bar.monitor.work } else { give_back(bar.monitor.work, bar.home, bar.edge) };
            if area != bar.monitor.work {
                desk.set_work(area);
                changed = true;
            }
            areas.push((bar.monitor.rect, bar.edge, area));
        }
        for r in &taken {
            // Screens without a taskbar.
            if let Some(m) = desk.monitors().iter().find(|m| m.rect == r.screen && !areas.iter().any(|a| a.0 == m.rect)) {
                areas.push((m.rect, Edge::Bottom, m.work));
            }
            room::note(r.screen, [0; 4]);
        }
        refit_windows(desk, &areas, &mut Asked::new(), 0, true);
        if changed {
            desk.announce();
        }
        if lost {
            desk.nudge();
        }
    }

    pub fn bars() -> Vec<BarInfo> {
        let _px = RealPixels::new();
        find_bars(&Live).into_iter().map(|b| BarInfo { monitor: b.monitor.rect, primary: b.monitor.primary, edge: b.edge, rect: b.home, on_screen: b.visible && b.place == Place::Docked }).collect()
    }

    pub fn answers(desk: &dyn Desk) -> bool {
        answers_as(desk.classes()[0])
    }

    pub fn answers_as(class: &str) -> bool {
        let w = unsafe { FindWindowW(wide(class).as_ptr(), null()) };
        !w.is_null() && window_answers(w)
    }

    fn window_answers(w: HWND) -> bool {
        const PATIENCE_MS: u32 = 250;
        let answer = unsafe { SendMessageTimeoutW(w, WM_NULL, 0, 0, SMTO_ABORTIFHUNG | SMTO_BLOCK, PATIENCE_MS, null_mut()) };
        answer != 0
    }

    pub fn save_edge(edge: Edge) -> Result<(), String> {
        let (key, _) = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER).create_subkey(TASKBAR_KEY).map_err(|e| format!("could not open the taskbar settings: {e}"))?;
        key.set_value("TaskbarLocation", &edge_number(edge)).map_err(|e| format!("could not save the taskbar's edge: {e}"))
    }

    /// Asks Explorer to read its taskbar settings again. The message carries text, which
    /// Windows will not post, so a thread of its own does the waiting.
    pub fn nudge() {
        std::thread::spawn(|| {
            let what = wide("TraySettings");
            unsafe { SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, what.as_ptr() as LPARAM, SMTO_ABORTIFHUNG, 1000, null_mut()) };
        });
    }

    /// A named mutex says that a live process is hiding the taskbar. Windows drops it when the
    /// process ends, however it ends.
    pub fn mark(on: bool) {
        static HELD: Mutex<isize> = Mutex::new(0);
        let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
        if on && *held == 0 {
            *held = unsafe { CreateMutexW(null(), 0, wide(MARK).as_ptr()) } as isize;
        } else if !on && *held != 0 {
            unsafe { CloseHandle(*held as _) };
            *held = 0;
        }
    }

    pub fn marked() -> bool {
        let h = unsafe { OpenMutexW(SYNCHRONIZE, 0, wide(MARK).as_ptr()) };
        if h.is_null() {
            return false;
        }
        unsafe { CloseHandle(h) };
        true
    }

    /// Runs the real code against stand-in windows on a private desktop: nothing appears on
    /// screen, and the real taskbar, windows and work area are never touched.
    #[cfg(test)]
    pub(crate) mod stand_ins {
        use super::*;
        use std::cell::{Cell, RefCell};
        use std::sync::mpsc;
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows_sys::Win32::UI::Input::Ime::{ImmDisableIME, ImmDisableTextFrameService};
        use windows_sys::Win32::System::StationsAndDesktops::{CloseDesktop, CreateDesktopW, SetThreadDesktop};

        pub(crate) const BAR: &str = "AceRigStandInBar";
        const BAR_2: &str = "AceRigStandInBar2";
        pub(crate) const APP: &str = "AceRigStandInApp";
        /// What Start's window is called.
        const START: &str = "Windows.UI.Core.CoreWindow";
        const GENERIC_ALL: u32 = 0x1000_0000;

        /// What stand-in taskbars went through: the window, its left side, whether it shows, and
        /// whether ShowWindow told it. Noted by the window itself, so nothing is missed.
        static NOTED: Mutex<Vec<(isize, i32, bool, bool)>> = Mutex::new(Vec::new());

        /// Refuses to be moved or resized, as Explorer's taskbar does.
        unsafe extern "system" fn bar_proc(w: HWND, msg: u32, wp: usize, lp: isize) -> isize {
            if msg == WM_WINDOWPOSCHANGED || (msg == WM_SHOWWINDOW && lp == 0) {
                let shown = if msg == WM_SHOWWINDOW { wp != 0 } else { visible(w) };
                NOTED.lock().unwrap().push((w as isize, rect_of(w).unwrap().0, shown, msg == WM_SHOWWINDOW));
            }
            if msg == WM_WINDOWPOSCHANGING {
                (*(lp as *mut WINDOWPOS)).flags |= SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER;
                return 0;
            }
            // Clicked on an empty part.
            if msg == WM_APP + 1 {
                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(w);
            }
            // From now on it goes back to where it is now every `wp` milliseconds.
            if msg == WM_APP {
                let r = rect_of(w).unwrap();
                SetWindowLongPtrW(w, GWLP_USERDATA, ((r.0 as isize) << 32) | (r.1 as u32 as isize));
                SetTimer(w, 1, wp as u32, None);
            }
            if msg == WM_TIMER {
                let at = GetWindowLongPtrW(w, GWLP_USERDATA);
                SetWindowPos(w, null_mut(), (at >> 32) as i32, at as i32, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSENDCHANGING);
            }
            app_proc(w, msg, wp, lp)
        }

        /// Every finished move of a stand-in: when, which, where to and whether it shows. The
        /// window notes it itself, so nothing is read halfway. Last, where the one it is paired
        /// with was at that moment, and whether that showed.
        static MOVES: Mutex<Vec<(Instant, isize, Rect, bool, Option<(Rect, bool)>)>> = Mutex::new(Vec::new());
        /// A taskbar and a notification that must not lie over each other.
        static PAIRS: Mutex<Vec<(isize, isize)>> = Mutex::new(Vec::new());

        /// Where another thread's window is and whether it shows, both of the same moment.
        fn as_it_is(w: HWND) -> Option<(Rect, bool)> {
            loop {
                let (once, again) = ((rect_of(w)?, visible(w)), (rect_of(w)?, visible(w)));
                if once == again {
                    return Some(once);
                }
            }
        }

        unsafe extern "system" fn app_proc(w: HWND, msg: u32, wp: usize, lp: isize) -> isize {
            if msg == WM_WINDOWPOSCHANGED {
                // The order of the notes is not the order of the moves: a window has moved before
                // its thread gets to note it, and on a busy PC the other one's note can come in
                // between. So the other is looked at from here, where this one cannot move.
                let me = w as isize;
                let other = PAIRS.lock().unwrap().iter().find_map(|p| if p.0 == me { Some(p.1) } else if p.1 == me { Some(p.0) } else { None });
                let other = other.and_then(|o| as_it_is(o as HWND));
                let mut all = MOVES.lock().unwrap();
                all.push((Instant::now(), me, rect_of(w).unwrap(), visible(w), other));
            }
            if msg == WM_DESTROY {
                PostQuitMessage(0);
            }
            DefWindowProcW(w, msg, wp, lp)
        }

        pub(crate) struct StandIns {
            pub(crate) desktop: isize,
            open: RefCell<Vec<(HWND, std::thread::JoinHandle<()>)>>,
        }

        impl StandIns {
            /// A window of its own thread, like another program's. One that is not `answering`
            /// never reads its messages.
            pub(crate) fn window(&self, class: &'static str, style: u32, r: Rect, show: SHOW_WINDOW_CMD, answering: bool) -> HWND {
                let desktop = self.desktop;
                let (tell, told) = mpsc::channel();
                let thread = std::thread::spawn(move || unsafe {
                    assert!(SetThreadDesktop(desktop as _) != 0);
                    // Like a program on a PC with time to spare, however busy this one is with other
                    // tests: what is measured here is Ace Rig, not how long a stand-in waits its turn.
                    prompt();
                    let _px = RealPixels::new();
                    let (name, module) = (wide(class), GetModuleHandleW(null()));
                    let mut c: WNDCLASSW = std::mem::zeroed();
                    c.lpfnWndProc = Some(if class == APP { app_proc } else { bar_proc });
                    c.hInstance = module;
                    c.lpszClassName = name.as_ptr();
                    RegisterClassW(&c);
                    let w = CreateWindowExW(0, name.as_ptr(), null(), style, r.0, r.1, r.2 - r.0, r.3 - r.1, null_mut(), null_mut(), module, null());
                    assert!(!w.is_null());
                    ShowWindow(w, show);
                    tell.send(w as isize).unwrap();
                    if !answering {
                        std::thread::sleep(Duration::from_millis(1500));
                    }
                    let mut m: MSG = std::mem::zeroed();
                    while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
                        DispatchMessageW(&m);
                    }
                });
                let w = told.recv().unwrap() as HWND;
                self.open.borrow_mut().push((w, thread));
                w
            }

            pub(crate) fn bar(&self, class: &'static str, r: Rect) -> HWND {
                self.window(class, WS_POPUP, r, SW_SHOWNA, true)
            }

            /// A maximised window that ends where `r` does.
            fn maximised(&self, r: Rect) -> HWND {
                let w = self.window(APP, WS_OVERLAPPEDWINDOW, (100, 100, 700, 500), SW_SHOWMAXIMIZED, true);
                put(w, r);
                w
            }

            pub(crate) fn close(&self, w: HWND) {
                let mut open = self.open.borrow_mut();
                let i = open.iter().position(|o| o.0 == w).unwrap();
                unsafe { PostMessageW(w, WM_CLOSE, 0, 0) };
                let thread = open.remove(i).1;
                // Not for ever: Windows' own input threads can get stuck on a closing desktop.
                for _ in 0..400 {
                    if thread.is_finished() {
                        return thread.join().unwrap();
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }

        fn put(w: HWND, r: Rect) {
            unsafe { SetWindowPos(w, null_mut(), r.0, r.1, r.2 - r.0, r.3 - r.1, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSENDCHANGING) };
            assert_eq!(rect_of(w), Some(r));
        }

        fn normal_position(w: HWND) -> Rect {
            let mut p: WINDOWPLACEMENT = unsafe { std::mem::zeroed() };
            p.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
            unsafe { GetWindowPlacement(w, &mut p) };
            tuple(p.rcNormalPosition)
        }

        struct FakeDesk {
            monitors: RefCell<Vec<Monitor>>,
            pointer: Cell<(i32, i32)>,
            /// Replaces `pointer` with one that moves by itself.
            script: RefCell<Option<Box<dyn Fn() -> (i32, i32)>>>,
            win_key: Cell<bool>,
            down: Cell<bool>,
            front: Cell<HWND>,
            announced: Cell<u32>,
            nudged: Cell<u32>,
            trial: Cell<u64>,
        }

        impl FakeDesk {
            fn new(monitors: Vec<Monitor>) -> Self {
                FakeDesk { monitors: RefCell::new(monitors), pointer: Cell::new((400, 400)), script: RefCell::new(None), win_key: Cell::new(false), down: Cell::new(false), front: Cell::new(null_mut()), announced: Cell::new(0), nudged: Cell::new(0), trial: Cell::new(0) }
            }
            fn work(&self, i: usize) -> Rect {
                self.monitors.borrow()[i].work
            }
        }

        impl Desk for FakeDesk {
            fn trial_ms(&self, _: HWND) -> u64 {
                self.trial.get()
            }
            fn classes(&self) -> [&'static str; 2] {
                [BAR, BAR_2]
            }
            fn monitors(&self) -> Vec<Monitor> {
                self.monitors.borrow().clone()
            }
            fn set_work(&self, r: Rect) {
                let at = monitor_of(r, &self.monitors()).unwrap().rect;
                self.monitors.borrow_mut().iter_mut().find(|m| m.rect == at).unwrap().work = r;
            }
            fn announce(&self) {
                self.announced.set(self.announced.get() + 1);
            }
            fn pointer(&self) -> (i32, i32) {
                self.script.borrow().as_ref().map_or(self.pointer.get(), |s| s())
            }
            fn win_key_down(&self) -> bool {
                self.win_key.get()
            }
            fn animations(&self) -> bool {
                true
            }
            fn button_down(&self) -> bool {
                self.down.get()
            }
            fn foreground(&self) -> HWND {
                self.front.get()
            }
            fn saved_edge(&self) -> Option<Edge> {
                None
            }
            fn auto_hide(&self) -> bool {
                false
            }
            fn nudge(&self) {
                self.nudged.set(self.nudged.get() + 1);
            }
        }

        /// Lets this thread run when it wants to, ahead of the other tests' threads.
        pub(crate) fn prompt() {
            use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};
            unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };
        }

        pub(crate) fn on_private_desktop(name: &str, test: impl FnOnce(&StandIns) + Send + 'static) {
            let name = wide(&format!("AceRigTest-{}-{name}", std::process::id()));
            let run = std::thread::spawn(move || unsafe {
                // No text input here, so Windows need not start its services on this desktop.
                ImmDisableTextFrameService(u32::MAX);
                ImmDisableIME(u32::MAX);
                let desktop = CreateDesktopW(name.as_ptr(), null(), null(), 0, GENERIC_ALL, null());
                assert!(!desktop.is_null(), "could not make a private desktop");
                assert!(SetThreadDesktop(desktop) != 0);
                let _px = RealPixels::new();
                let all = StandIns { desktop: desktop as isize, open: RefCell::default() };
                test(&all);
                let open: Vec<HWND> = all.open.borrow().iter().map(|o| o.0).collect();
                open.into_iter().for_each(|w| all.close(w));
                CloseDesktop(desktop);
            });
            if let Err(e) = run.join() {
                std::panic::resume_unwind(e);
            }
        }

        /// Requests are posted, so give the stand-ins a moment to act on them.
        fn soon(what: &str, ok: impl Fn() -> bool) {
            let start = Instant::now();
            while !ok() {
                assert!(start.elapsed() < Duration::from_secs(5), "never happened: {what}");
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        /// Waits for a maximised window to go from filling one area to filling another. When the
        /// real work area changes, Windows re-fits every maximised window, this one included;
        /// then it starts over.
        fn fits(w: HWND, from: Rect, to: Rect, mut again: impl FnMut()) {
            let start = Instant::now();
            while rect_of(w) != Some(grow(to, 8)) {
                assert!(start.elapsed() < Duration::from_secs(5), "still {:?}", rect_of(w));
                if rect_of(w) != Some(grow(from, 8)) {
                    put(w, grow(from, 8));
                    again();
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        /// The stand-ins' whole screen. It is the real work area, because Windows cuts a
        /// maximised window down to that whenever something moves it.
        fn real_screen() -> Rect {
            monitors().into_iter().find(|m| m.primary).unwrap().work
        }

        fn grow(r: Rect, by: i32) -> Rect {
            (r.0 - by, r.1 - by, r.2 + by, r.3 + by)
        }

        #[test]
        fn hides_reveals_and_restores_on_every_edge() {
            on_private_desktop("edges", |all| {
                let s = real_screen();
                let centre = ((s.0 + s.2) / 2, (s.1 + s.3) / 2);
                for (edge, bar_at, less, touch) in [
                    (Edge::Right, (s.2 - 48, s.1, s.2, s.3), (s.0, s.1, s.2 - 48, s.3), (s.2 - 1, centre.1)),
                    (Edge::Left, (s.0, s.1, s.0 + 90, s.3), (s.0 + 90, s.1, s.2, s.3), (s.0, centre.1)),
                    (Edge::Top, (s.0, s.1, s.2, s.1 + 48), (s.0, s.1 + 48, s.2, s.3), (centre.0, s.1)),
                    (Edge::Bottom, (s.0, s.3 - 48, s.2, s.3), (s.0, s.1, s.2, s.3 - 48), (centre.0, s.3 - 1)),
                ] {
                    let desk = FakeDesk::new(vec![Monitor { rect: s, work: less, primary: true }]);
                    desk.pointer.set(centre);
                    let bar = all.bar(BAR, bar_at);
                    let max = all.maximised(grow(less, 8));
                    let was_normal = normal_position(max);
                    let normal = all.window(APP, WS_OVERLAPPEDWINDOW, (120, 130, 720, 530), SW_SHOWNOACTIVATE, true);
                    let small = all.window(APP, WS_OVERLAPPEDWINDOW, (120, 130, 720, 530), SW_SHOWMINNOACTIVE, true);
                    let borderless = all.window(APP, WS_POPUP, less, SW_SHOWNOACTIVATE, true);
                    let others = [normal, small, borderless].map(|w| (w, rect_of(w)));

                    let mut w = Watcher::default();
                    let o = HideOptions { reveal_ms: 150, linger_ms: 600, slide_ms: 0 };
                    w.step(&desk, 1000, false, 0, o);
                    soon("hidden", || !visible(bar));
                    fits(max, less, s, || {
                        w = Watcher::default();
                        w.step(&desk, 1000, false, 0, o);
                    });
                    assert_eq!(desk.work(0), s, "{edge:?}");
                    assert!(unsafe { IsZoomed(max) } != 0);
                    assert_eq!(normal_position(max), was_normal);

                    desk.pointer.set(touch);
                    w.step(&desk, 2000, false, 0, o);
                    assert!(!visible(bar));
                    w.step(&desk, 2150, false, 0, o);
                    soon("back in view, over the rest", || visible(bar) && on_top(bar));
                    // Onto the taskbar, then off it.
                    desk.pointer.set(((bar_at.0 + bar_at.2) / 2, (bar_at.1 + bar_at.3) / 2));
                    w.step(&desk, 9000, false, 0, o);
                    desk.pointer.set(centre);
                    w.step(&desk, 9500, false, 0, o);
                    std::thread::sleep(Duration::from_millis(50));
                    assert!(visible(bar));
                    assert_eq!(rect_of(max), Some(grow(s, 8)), "nothing resizes as it comes and goes");
                    w.step(&desk, 9600, false, 0, o);
                    soon("gone again", || !visible(bar));

                    // Explorer takes its strip back.
                    desk.set_work(less);
                    put(max, grow(less, 8));
                    w.step(&desk, 9850, false, 0, o);
                    fits(max, less, s, || {
                        w = Watcher::default();
                        w.step(&desk, 9850, false, 0, o);
                    });
                    assert_eq!(desk.work(0), s);
                    assert_eq!(desk.announced.get(), 0);

                    restore(&desk);
                    soon("restored", || visible(bar));
                    fits(max, s, less, || restore(&desk));
                    assert_eq!((desk.work(0), desk.announced.get()), (less, 1));
                    restore(&desk);
                    assert_eq!((desk.work(0), desk.announced.get()), (less, 1));
                    for (w, r) in others {
                        assert_eq!(rect_of(w), r, "{edge:?}");
                    }
                    [bar, max, normal, small, borderless].into_iter().for_each(|w| all.close(w));
                }
            });
        }

        #[test]
        fn each_monitor_has_its_own_taskbar() {
            on_private_desktop("monitors", |all| {
                let s = real_screen();
                // To the left and higher, so every coordinate on it is negative.
                let far = (s.0 - 1920, s.1 - 1300, s.0, s.1 - 100);
                // Windows puts a maximised window back on a real screen when it is moved to where there
                // is none, so the stand-in monitor has to lie on a real one.
                let real = monitors();
                if !real.iter().any(|m| !m.primary && overlap(m.rect, far) > 0) {
                    println!("skipped: this needs a second screen up and to the left of the main one, and this PC has {} screen(s) with none there", real.len());
                    return;
                }
                let desk = FakeDesk::new(vec![
                    Monitor { rect: far, work: (far.0, far.1, far.2, far.3 - 72), primary: false },
                    Monitor { rect: s, work: (s.0 + 48, s.1, s.2, s.3), primary: true },
                ]);
                let main = all.bar(BAR, (s.0, s.1, s.0 + 48, s.3));
                let other = all.bar(BAR_2, (far.0, far.3 - 72, far.2, far.3));
                let max = all.maximised((far.0 - 11, far.1 - 11, far.2 + 11, far.3 - 72 + 11));
                let bars = find_bars(&desk);
                assert_eq!(bars.iter().map(|b| (b.main, b.edge, b.monitor.primary)).collect::<Vec<_>>(), [(true, Edge::Left, true), (false, Edge::Bottom, false)]);

                let (mut w, o) = (Watcher::default(), HideOptions { reveal_ms: 0, linger_ms: 100, slide_ms: 0 });
                w.step(&desk, 1000, false, 0, o);
                soon("both hidden", || !visible(main) && !visible(other));
                soon("filled", || rect_of(max) == Some(grow(far, 11)));
                assert_eq!((desk.work(0), desk.work(1)), (far, s));
                desk.pointer.set((far.0 + 500, far.3 - 1));
                w.step(&desk, 2000, false, 0, o);
                soon("the touched one shows", || visible(other));
                assert!(!visible(main));
                restore(&desk);
                soon("both back", || visible(main) && visible(other));
                soon("fits again", || rect_of(max) == Some((far.0 - 11, far.1 - 11, far.2 + 11, far.3 - 72 + 11)));
                assert_eq!((desk.work(0), desk.work(1)), ((far.0, far.1, far.2, far.3 - 72), (s.0 + 48, s.1, s.2, s.3)));
            });
        }

        #[test]
        fn mends_what_a_crash_left() {
            on_private_desktop("crash", |all| {
                let s = real_screen();
                let docked = (s.2 - 48, s.1, s.2, s.3);
                let less = (s.0, s.1, s.2 - 48, s.3);
                let desk = FakeDesk::new(vec![Monitor { rect: s, work: s, primary: true }]);
                let bar = all.bar(BAR, docked);
                let max = all.maximised(grow(s, 8));
                unsafe { ShowWindow(bar, SW_HIDE) };
                restore(&desk);
                soon("visible", || visible(bar) && rect_of(max) == Some(grow(less, 8)));
                assert_eq!((desk.work(0), desk.nudged.get()), (less, 0));

                put(bar, (s.2, s.1, s.2 + 48, s.3));
                desk.set_work(s);
                restore(&desk);
                soon("on screen", || rect_of(bar) == Some(docked));
                assert_eq!((desk.work(0), desk.nudged.get()), (less, 1));
            });
        }

        #[test]
        fn follows_a_new_taskbar_a_new_edge_and_a_game() {
            on_private_desktop("changes", |all| {
                let s = real_screen();
                let less = (s.0, s.1, s.2 - 48, s.3);
                let desk = FakeDesk::new(vec![Monitor { rect: s, work: less, primary: true }]);
                let (mut w, o) = (Watcher::default(), HideOptions { reveal_ms: 0, linger_ms: 100, slide_ms: 0 });
                let old = all.bar(BAR, (s.2 - 48, s.1, s.2, s.3));
                w.step(&desk, 0, false, 0, o);
                soon("hidden", || !visible(old));
                // Explorer restarts, and comes back at the bottom, thicker.
                all.close(old);
                w.step(&desk, 250, false, 0, o);
                let bar = all.bar(BAR, (s.0, s.3 - 80, s.2, s.3));
                desk.set_work((s.0, s.1, s.2, s.3 - 80));
                desk.trial.set(300);
                w.step(&desk, 500, false, 0, o);
                std::thread::sleep(Duration::from_millis(100));
                assert_eq!((visible(bar), desk.work(0).3), (true, s.3 - 80), "left alone at first");
                w.step(&desk, 1000, false, 0, o);
                soon("the new one hides", || !visible(bar));
                assert_eq!(desk.work(0), s);

                // The old edge is dead, the new one works, unless a game fills the screen.
                desk.pointer.set((s.2 - 1, s.1 + 200));
                w.step(&desk, 1500, false, 0, o);
                assert!(w.tracks.values().all(|t| t.reveal.touched.is_none()));
                let game = all.window(APP, WS_POPUP, s, SW_SHOWNOACTIVATE, true);
                desk.pointer.set((s.0 + 200, s.3 - 1));
                desk.front.set(game);
                w.step(&desk, 2000, false, 0, o);
                assert!(w.tracks.values().all(|t| t.reveal.touched.is_none()));
                desk.front.set(null_mut());
                w.step(&desk, 3000, false, 0, o);
                soon("shown", || visible(bar));
                // Dragging off it keeps it.
                desk.down.set(true);
                w.step(&desk, 3050, false, 0, o);
                desk.pointer.set((s.0 + 200, s.1 + 200));
                w.step(&desk, 9000, false, 0, o);
                std::thread::sleep(Duration::from_millis(50));
                assert!(visible(bar));
                desk.down.set(false);
                w.step(&desk, 9200, false, 0, o);
                soon("let go", || !visible(bar));
            });
        }

        /// Steps the watcher through `ms` of its own time, with a moment for each request.
        fn pass(w: &mut Watcher, desk: &FakeDesk, now: &mut u64, ms: u64, o: HideOptions) {
            for _ in 0..ms / 10 {
                *now += 10;
                w.step(desk, *now, false, 0, o);
                std::thread::sleep(Duration::from_millis(2));
            }
        }

        #[test]
        fn turns_round_midway_and_can_be_put_back_midway() {
            on_private_desktop("midway", |all| {
                let s = real_screen();
                let docked = (s.2 - 60, s.1, s.2, s.3);
                let desk = FakeDesk::new(vec![Monitor { rect: s, work: s, primary: true }]);
                let bar = all.bar(BAR, docked);
                let o = HideOptions { reveal_ms: 0, linger_ms: 0, slide_ms: 200 };
                let (mut w, mut now) = (Watcher::default(), 1000);
                let done = |w: &Watcher| w.tracks[&(bar as isize)].done;
                pass(&mut w, &desk, &mut now, 100, o);
                let before = done(&w);
                assert!(before > 0.3 && before < 0.7, "{before}");
                assert!(rect_of(bar).unwrap().0 > docked.0);
                desk.pointer.set((s.2 - 1, s.1 + 300));
                pass(&mut w, &desk, &mut now, 10, o);
                assert!((done(&w) - before - 0.05).abs() < 0.01);
                pass(&mut w, &desk, &mut now, 300, o);
                assert_eq!(rect_of(bar), Some(docked));
                assert!(visible(bar) && w.tracks[&(bar as isize)].slide.is_none());

                desk.pointer.set((s.0 + 300, s.1 + 300));
                pass(&mut w, &desk, &mut now, 100, o);
                assert_ne!(rect_of(bar), Some(docked));
                restore(&desk);
                soon("home from midway", || visible(bar) && rect_of(bar) == Some(docked));
                assert_eq!((desk.work(0), desk.nudged.get()), ((s.0, s.1, s.2 - 60, s.3), 0));
            });
        }

        /// Explorer takes its strip back whenever its bar comes and goes. That is no quarrel, but
        /// doing so all the time is.
        #[test]
        fn the_strip_is_claimed_at_once_however_often_the_bar_comes_and_goes() {
            on_private_desktop("claims", |all| {
                let s = real_screen();
                let less = (s.0, s.1, s.2 - 48, s.3);
                let desk = FakeDesk::new(vec![Monitor { rect: s, work: less, primary: true }]);
                desk.pointer.set((s.0 + 300, s.1 + 300));
                let bar = all.bar(BAR, (s.2 - 48, s.1, s.2, s.3));
                let (mut w, mut now) = (Watcher::default(), 1000);
                let o = HideOptions { reveal_ms: 0, linger_ms: 0, slide_ms: 0 };
                pass(&mut w, &desk, &mut now, 300, o);
                assert!(!visible(bar));
                for i in 0..12 {
                    desk.pointer.set(if i % 2 == 0 { (s.2 - 1, s.1 + 300) } else { (s.0 + 300, s.1 + 300) });
                    pass(&mut w, &desk, &mut now, 100, o);
                    desk.set_work(less);
                    pass(&mut w, &desk, &mut now, 300, o);
                    assert_eq!((visible(bar), desk.work(0)), (i % 2 == 0, s), "visit {i}");
                }
                let mut taken = 0;
                for _ in 0..60 {
                    taken += (desk.work(0) == s) as u32;
                    desk.set_work(less);
                    pass(&mut w, &desk, &mut now, 300, o);
                }
                assert!((5..=12).contains(&taken), "claimed {taken} times in 18 s");
            });
        }

        /// Told by ShowWindow, Explorer takes its strip back, and so does this bar.
        #[test]
        fn hiding_is_one_step_that_explorer_is_not_asked_about() {
            on_private_desktop("one-step", |all| {
                let s = real_screen();
                let (home, less) = (s.2 - 48, (s.0, s.1, s.2 - 48, s.3));
                let desk = FakeDesk::new(vec![Monitor { rect: s, work: less, primary: true }]);
                let bar = all.bar(BAR, (home, s.1, s.2, s.3));
                let max = all.maximised(grow(less, 8));
                let (mut w, mut now) = (Watcher::default(), 1000);
                for slide_ms in [100, 0] {
                    let o = HideOptions { reveal_ms: 0, linger_ms: 0, slide_ms };
                    desk.pointer.set((s.2 - 1, s.1 + 300));
                    pass(&mut w, &desk, &mut now, 400, o);
                    assert!(visible(bar) && rect_of(bar).unwrap().0 == home);
                    fits(max, less, s, || pass(&mut w, &desk, &mut now, 1000, o));
                    NOTED.lock().unwrap().retain(|n| n.0 != bar as isize);
                    desk.pointer.set((s.0 + 300, s.1 + 300));
                    for _ in 0..100 {
                        pass(&mut w, &desk, &mut now, 10, o);
                        let told = NOTED.lock().unwrap().iter().any(|n| n.0 == bar as isize && !n.2 && n.3);
                        if told {
                            desk.set_work(less);
                        }
                        assert_eq!(desk.work(0), s, "the strip came back, sliding for {slide_ms} ms");
                    }
                    assert_eq!((visible(bar), rect_of(bar).unwrap().0, rect_of(max)), (false, home, Some(grow(s, 8))));
                    let seen: Vec<_> = NOTED.lock().unwrap().iter().filter(|n| n.0 == bar as isize).map(|n| (n.1, n.2)).collect();
                    let left = seen.iter().position(|n| n.0 != home).unwrap_or(0);
                    assert!(!seen[left..].contains(&(home, true)), "seen at home while leaving: {seen:?}");
                    assert_eq!(left > 0 || seen[0].0 != home, slide_ms > 0, "{seen:?}");
                }
            });
        }

        /// Clicked on an empty part, the bar has the keyboard. Hidden in one step it would keep it,
        /// and what is typed next would go nowhere.
        #[test]
        fn a_bar_in_front_lets_go_of_the_keyboard_as_it_hides() {
            on_private_desktop("keyboard", |all| {
                let s = real_screen();
                let (home, less) = (s.2 - 48, (s.0, s.1, s.2 - 48, s.3));
                let desk = FakeDesk::new(vec![Monitor { rect: s, work: less, primary: true }]);
                let bar = all.bar(BAR, (home, s.1, s.2, s.3));
                let has_keyboard = || unsafe {
                    let mut g: GUITHREADINFO = std::mem::zeroed();
                    g.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
                    assert!(GetGUIThreadInfo(GetWindowThreadProcessId(bar, null_mut()), &mut g) != 0);
                    g.hwndFocus == bar
                };
                let (mut w, mut now) = (Watcher::default(), 1000);
                for slide_ms in [100, 0] {
                    let o = HideOptions { reveal_ms: 0, linger_ms: 0, slide_ms };
                    desk.pointer.set((s.2 - 1, s.1 + 300));
                    pass(&mut w, &desk, &mut now, 400, o);
                    unsafe { SendMessageW(bar, WM_APP + 1, 0, 0) };
                    desk.front.set(bar);
                    assert!(visible(bar) && has_keyboard());
                    desk.pointer.set((s.0 + 300, s.1 + 300));
                    pass(&mut w, &desk, &mut now, 400, o);
                    assert_eq!((visible(bar), rect_of(bar).unwrap().0, desk.work(0)), (false, home, s));
                    assert!(!has_keyboard(), "sliding for {slide_ms} ms");
                    desk.front.set(null_mut());
                }
            });
        }
        /// Explorer insists on its strip, so Ace Rig waits. Windows must not go back and forth.
        #[test]
        fn windows_keep_their_size_while_explorer_holds_the_strip() {
            on_private_desktop("holds", |all| {
                let s = real_screen();
                let less = (s.0, s.1, s.2 - 48, s.3);
                let desk = FakeDesk::new(vec![Monitor { rect: s, work: less, primary: true }]);
                desk.pointer.set((s.0 + 300, s.1 + 300));
                let bar = all.bar(BAR, (s.2 - 48, s.1, s.2, s.3));
                let max = all.maximised(grow(less, 8));
                let (mut w, mut now) = (Watcher::default(), 1000);
                let o = HideOptions { reveal_ms: 0, linger_ms: 0, slide_ms: 0 };
                pass(&mut w, &desk, &mut now, 400, o);
                assert!(!visible(bar));
                fits(max, less, s, || pass(&mut w, &desk, &mut now, 1000, o));
                let mut held = 0;
                for _ in 0..40 {
                    desk.set_work(less);
                    pass(&mut w, &desk, &mut now, 300, o);
                    held += (desk.work(0) == less) as u32;
                    assert_eq!(rect_of(max), Some(grow(s, 8)), "after {held} looks with the strip held");
                }
                assert!(held > 20, "{held}");
                // Explorer lets go, and all is as it was.
                desk.set_work(s);
                pass(&mut w, &desk, &mut now, 1500, o);
                assert_eq!((desk.work(0), rect_of(max)), (s, Some(grow(s, 8))));
            });
        }

        #[test]
        fn being_in_front_does_not_keep_it() {
            on_private_desktop("front", |all| {
                let s = real_screen();
                let desk = FakeDesk::new(vec![Monitor { rect: s, work: s, primary: true }]);
                let bar = all.bar(BAR, (s.2 - 48, s.1, s.2, s.3));
                let start = all.window(START, WS_POPUP, (s.0 + 500, s.1 + 200, s.0 + 900, s.1 + 700), SW_SHOWNA, true);
                let o = HideOptions { reveal_ms: 0, linger_ms: 50, slide_ms: 50 };
                let (mut w, mut now) = (Watcher::default(), 1000);
                desk.pointer.set((s.2 - 1, s.1 + 300));
                pass(&mut w, &desk, &mut now, 200, o);
                assert!(visible(bar));
                // Clicked, so it is in front; then the pointer leaves.
                desk.front.set(bar);
                desk.pointer.set((s.0 + 300, s.1 + 300));
                pass(&mut w, &desk, &mut now, 300, o);
                assert!(!visible(bar));
                // Start brings it, whether the pointer is there or not, until it closes.
                desk.front.set(start);
                pass(&mut w, &desk, &mut now, 500, o);
                assert!(visible(bar));
                unsafe { ShowWindow(start, SW_HIDE) };
                pass(&mut w, &desk, &mut now, 300, o);
                assert!(!visible(bar));
                // Win+T gives it the keyboard until the pointer moves.
                desk.win_key.set(true);
                pass(&mut w, &desk, &mut now, 20, o);
                desk.win_key.set(false);
                desk.front.set(bar);
                pass(&mut w, &desk, &mut now, 2000, o);
                assert!(visible(bar));
                desk.pointer.set((s.0 + 350, s.1 + 300));
                pass(&mut w, &desk, &mut now, 300, o);
                assert!(!visible(bar));
            });
        }

        /// With our own dock on, the taskbar only comes for its shortcuts and its tray.
        #[test]
        fn tucked_away_it_comes_for_its_tray_and_leaves_the_windows_alone() {
            on_private_desktop("tucked", |all| {
                let s = real_screen();
                let docked = (s.2 - 48, s.1, s.2, s.3);
                let desk = FakeDesk::new(vec![Monitor { rect: s, work: s, primary: true }]);
                let bar = all.bar(BAR, docked);
                let start = all.window(START, WS_POPUP, (s.0 + 500, s.1 + 200, s.0 + 900, s.1 + 700), SW_SHOWNA, true);
                let menu = all.window(APP, WS_POPUP, (s.2 - 300, s.1 + 200, s.2 - 60, s.1 + 500), SW_SHOWNA, true);
                let o = HideOptions { reveal_ms: 0, linger_ms: 50, slide_ms: 50 };
                let (mut w, mut now) = (Watcher { tuck: Tuck::Away, ..Watcher::default() }, 1000);
                let away = (s.0 + 300, s.1 + 300);
                desk.pointer.set(away);
                pass(&mut w, &desk, &mut now, 300, o);
                desk.pointer.set((s.2 - 1, s.1 + 300));
                pass(&mut w, &desk, &mut now, 500, o);
                assert!(!visible(bar), "its edge belongs to the dock now");
                desk.front.set(start);
                pass(&mut w, &desk, &mut now, 300, o);
                assert!(!visible(bar), "Start opens without it");
                w.tuck = Tuck::WithStart;
                pass(&mut w, &desk, &mut now, 300, o);
                assert!(visible(bar));
                w.tuck = Tuck::Away;
                desk.front.set(null_mut());
                desk.pointer.set(away);
                pass(&mut w, &desk, &mut now, 300, o);
                assert!(!visible(bar));

                w.begin_visit(&desk, now);
                pass(&mut w, &desk, &mut now, 300, o);
                assert!(visible(bar) && w.visiting());
                // The user goes there and clicks; the program shows a menu of its own beside it.
                desk.pointer.set((s.2 - 20, s.1 + 300));
                pass(&mut w, &desk, &mut now, 5000, o);
                desk.pointer.set((s.2 - 200, s.1 + 300));
                desk.front.set(menu);
                pass(&mut w, &desk, &mut now, 3000, o);
                assert!(visible(bar) && w.visiting());
                assert_eq!(desk.work(0), s, "no strip is taken meanwhile");
                desk.front.set(null_mut());
                desk.pointer.set(away);
                pass(&mut w, &desk, &mut now, 1200, o);
                assert!(!visible(bar) && !w.visiting());
            });
        }

        /// A strip that always shows keeps maximised windows beside it, on every edge, and gives
        /// the room back when the dock goes, also after a crash.
        #[test]
        fn windows_make_room_for_a_dock_and_get_it_back() {
            on_private_desktop("room", |all| {
                let s = real_screen();
                let o = HideOptions { reveal_ms: 0, linger_ms: 0, slide_ms: 0 };
                for crash in [false, true] {
                    for (sides, area) in [([0, 32, 0, 0], (s.0, s.1 + 32, s.2, s.3)), ([0, 32, 76, 0], (s.0, s.1 + 32, s.2 - 76, s.3)), ([0, 0, 0, 48], (s.0, s.1, s.2, s.3 - 48))] {
                        let docked = (s.0, s.3 - 60, s.2, s.3);
                        let before = (s.0, s.1, s.2, docked.1);
                        let desk = FakeDesk::new(vec![Monitor { rect: s, work: before, primary: true }]);
                        let bar = all.bar(BAR, docked);
                        let w = all.maximised(grow(before, 8));
                        room::want(vec![room::Room { screen: s, sides }]);
                        let (mut watcher, mut now) = (Watcher { tuck: Tuck::Away, ..Watcher::default() }, 1000);
                        pass(&mut watcher, &desk, &mut now, 1500, o);
                        assert!(!visible(bar));
                        assert_eq!(desk.work(0), area, "{sides:?}");
                        fits(w, before, area, || pass(&mut watcher, &desk, &mut now, 1500, o));
                        // Explorer takes its strip back while the dock stands: it is claimed again.
                        desk.set_work((s.0, area.1, s.2, docked.1));
                        pass(&mut watcher, &desk, &mut now, 1500, o);
                        assert_eq!(desk.work(0), area, "claimed again");
                        if crash {
                            // Only the note is left of it. The guard has nothing else either.
                            drop(watcher);
                            room::want(Vec::new());
                            room::reload();
                            assert_eq!(room::had(s), sides);
                        }
                        restore(&desk);
                        assert_eq!(desk.work(0), before, "{sides:?}");
                        soon("the taskbar is back", || visible(bar) && rect_of(bar) == Some(docked));
                        assert!(room::taken().is_empty());
                        all.close(w);
                        all.close(bar);
                    }
                }
            });
        }

        // ---- Together with the part inside Explorer, on the stand-in taskbar of `taskbar-hook`.
        // That one is a process of its own, far outside the visible desktop.

        const FAR: Rect = (-12000, -9000, -9440, -7560);
        const EDGE: (i32, i32) = (-9441, -8300);
        const AWAY: (i32, i32) = (-11000, -8300);

        /// The fake desk with the other stand-in's taskbar on it. The stand-in, the library and
        /// Ace Rig share one work area, as on a real desktop.
        struct Both {
            desk: FakeDesk,
            class: &'static str,
            window: HWND,
        }
        impl Both {
            fn work(&self) -> Rect {
                let r = taskbar_hook::proto::stand_in_work(self.window as usize).unwrap();
                (r.l, r.t, r.r, r.b)
            }
        }

        impl Desk for Both {
            fn trial_ms(&self, w: HWND) -> u64 {
                self.desk.trial_ms(w)
            }
            fn classes(&self) -> [&'static str; 2] {
                [self.class, "AceRigTest.None"]
            }
            fn monitors(&self) -> Vec<Monitor> {
                let mut all = self.desk.monitors();
                all[0].work = self.work();
                all
            }
            fn set_work(&self, r: Rect) {
                taskbar_hook::proto::set_stand_in_work(self.window as usize, taskbar_hook::geom::Rect::new(r.0, r.1, r.2, r.3), true);
            }
            fn announce(&self) {}
            fn pointer(&self) -> (i32, i32) {
                self.desk.pointer()
            }
            fn win_key_down(&self) -> bool {
                false
            }
            fn animations(&self) -> bool {
                true
            }
            fn button_down(&self) -> bool {
                self.desk.button_down()
            }
            fn foreground(&self) -> HWND {
                null_mut()
            }
            fn saved_edge(&self) -> Option<Edge> {
                None
            }
            fn auto_hide(&self) -> bool {
                false
            }
            fn nudge(&self) {}
        }

        use crate::bar::Bar as Choice;
        use crate::hook::{self, Align, Look, Shape};

        /// Ace Rig with these settings, and an Explorer that never forgets a size.
        struct Pair {
            host: hook::Host,
            both: Both,
            watcher: Option<Watcher>,
            begun: Instant,
            window: HWND,
            choice: Choice,
        }

        const OWN_WORK: Rect = (FAR.0, FAR.1, FAR.2 - 48, FAR.3);

        impl Pair {
            fn new(name: &str, choice: Choice) -> Pair {
                let mut p = Pair::beside(hook::Host::new(name, &[]), choice);
                p.choose(p.choice.clone());
                p
            }
            fn beside(mut host: hook::Host, choice: Choice) -> Pair {
                // It does not put itself right, so that every wrong place shows.
                host.ask("correcting 0");
                let class: &'static str = Box::leak(host.class().into_boxed_str());
                let desk = FakeDesk::new(vec![Monitor { rect: FAR, work: OWN_WORK, primary: true }]);
                desk.pointer.set(AWAY);
                let window = unsafe { FindWindowW(wide(class).as_ptr(), null()) };
                let both = Both { desk, class, window };
                both.set_work(OWN_WORK);
                Pair { host, both, watcher: None, begun: Instant::now(), window, choice }
            }
            /// As Ace Rig's own commands do it.
            fn choose(&mut self, c: Choice) {
                self.choice = c;
                if self.choice.hook {
                    hook::enable(&self.choice.config(Edge::Right)).unwrap();
                    // A new load starts with the whole screen.
                    if self.both.work() == FAR && self.watcher.is_none() {
                        self.both.set_work(OWN_WORK);
                    }
                } else {
                    hook::disable().unwrap();
                }
                self.host.ask("rect");
            }
            /// In real time, as the stand-in's clock is.
            fn live(&mut self, ms: u64) {
                let begun = Instant::now();
                while begun.elapsed() < Duration::from_millis(ms) {
                    if crate::bar::hides(&self.choice) {
                        let now = 1000 + self.begun.elapsed().as_millis() as u64;
                        self.watcher.get_or_insert_default().step(&self.both, now, false, 0, HideOptions { reveal_ms: 0, linger_ms: 0, slide_ms: 160 });
                    } else if self.watcher.take().is_some() {
                        restore(&self.both);
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            /// Its place counted from the edge: how far in it reaches, and its thickness.
            fn at(&self) -> (i32, i32) {
                let r = rect_of(self.window).unwrap();
                (FAR.2 - r.0, r.2 - r.0)
            }
            fn come(&mut self) {
                self.both.desk.pointer.set(EDGE);
                self.live(500);
                assert_eq!((self.at(), visible(self.window)), ((48, 48), true), "in view");
            }
            fn go(&mut self) {
                self.both.desk.pointer.set(AWAY);
                self.live(700);
                assert!(!visible(self.window), "out of view");
            }
            /// What Ace Rig does on its way out, also for an update.
            fn quit(&mut self) {
                hook::disable().unwrap();
                if self.watcher.take().is_some() {
                    restore(&self.both);
                }
            }
            /// The library notices the end by itself, and the guard process helps.
            fn killed(&mut self) {
                use taskbar_hook::proto::stop_event;
                self.watcher = None;
                assert!(unsafe { windows_sys::Win32::System::Threading::SetEvent(stop_event(pid_of(self.window)).unwrap().0) } != 0);
                hook::wait_until_out();
                for _ in 0..2 {
                    restore(&self.both);
                    std::thread::sleep(Duration::from_millis(500));
                }
            }
            /// A visible bar at its own width, with its own strip, and it stays like that.
            fn is_windows_own(&mut self, what: &str) {
                let begun = Instant::now();
                let mut good: Option<Instant> = None;
                while good.is_none_or(|t| t.elapsed() < Duration::from_millis(1500)) {
                    let now = (self.at(), visible(self.window), self.both.work());
                    if now == ((48, 48), true, OWN_WORK) {
                        good.get_or_insert_with(Instant::now);
                    } else {
                        assert!(good.is_none() && begun.elapsed() < Duration::from_secs(5), "{what}: {now:?}, had been right: {}", good.is_some());
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        }

        fn sized() -> Choice {
            Choice { hook: true, size_side: 64, ..Default::default() }
        }
        fn hiding() -> Choice {
            Choice { hide: true, ..Default::default() }
        }

        /// Both switched on, as a settings file may still have it.
        #[test]
        fn hiding_with_the_part_inside_never_gets_a_size() {
            let _alone = hook::ALONE.lock().unwrap_or_else(|e| e.into_inner());
            let _px = RealPixels::new();
            let look = Look { shape: Shape::Dock, magnify: 150, opacity: Some(60), ..Look::default() };
            let mut p = Pair::new("both", Choice { hide: true, align: Align::Center, look, ..sized() });
            p.live(1500);
            for _ in 0..3 {
                p.go();
                assert_eq!(p.both.work(), FAR, "windows have the whole screen");
                p.come();
                assert_eq!(p.both.work(), FAR);
            }
            p.go();
            p.live(2500);
            assert_eq!((visible(p.window), p.both.work(), p.host.ask("belief"), hook::used()), (false, FAR, "0".into(), false));
            // The kill switch shows it in case nobody is there. Ace Rig is, and hides it again.
            hook::set_off(true);
            let start = Instant::now();
            while p.host.ask("hooked") == "true" {
                assert!(start.elapsed() < Duration::from_secs(8));
                p.live(50);
            }
            hook::set_off(false);
            p.live(1200);
            assert_eq!((visible(p.window), p.both.work()), (false, FAR));
            p.quit();
            p.is_windows_own("quit");
            assert_eq!(p.host.ask("loaded"), "false");
        }

        /// Then hiding waits for the next Explorer, and leaves this one alone.
        #[test]
        fn hiding_waits_for_a_new_explorer_after_a_size() {
            let _alone = hook::ALONE.lock().unwrap_or_else(|e| e.into_inner());
            let _px = RealPixels::new();
            let mut p = Pair::new("waits", sized());
            p.live(1500);
            assert_eq!((p.at(), p.both.work()), ((64, 64), (FAR.0, FAR.1, FAR.2 - 64, FAR.3)));
            assert!(hook::used() && !hook::stays());
            let before: u32 = p.host.ask("strips").parse().unwrap();
            p.choose(Choice { hide: true, ..sized() });
            p.live(300);
            p.is_windows_own("hide on");
            assert_eq!(p.host.ask("strips").parse::<u32>().unwrap(), before, "nobody makes Explorer lay itself out");
            // Ace Rig starts anew, and the library from before is still in there.
            p.quit();
            p.is_windows_own("quit");
            assert!(hook::used() && hook::stays());
            assert!(hook::enable(&p.choice.config(Edge::Right)).unwrap_err().contains("next time you sign in"));
            assert_eq!(hook::status(), hook::HookStatus::Off, "no trip");
            p.live(500);
            p.is_windows_own("the next Ace Rig");
            // The user signs out and in.
            p.host.say("exit 0");
            soon("closed", || unsafe { IsWindow(p.window) } == 0);
            drop(p);
            std::thread::sleep(Duration::from_millis(300));
            assert_eq!(hook::status(), hook::HookStatus::Off, "an ordinary end");
            let mut p = Pair::new("after", Choice { hide: true, ..sized() });
            p.live(1200);
            assert_eq!((visible(p.window), p.both.work()), (false, FAR));
            p.quit();
            p.is_windows_own("in the end");
        }

        /// An Explorer that has only just started may hang if its taskbar is moved at once.
        #[test]
        fn hiding_leaves_a_new_taskbar_alone_until_it_answers_steadily() {
            let _alone = hook::ALONE.lock().unwrap_or_else(|e| e.into_inner());
            let _px = RealPixels::new();
            let mut p = Pair::beside(hook::Host::new("young", &[]), hiding());
            assert!(Live.trial_ms(p.window) >= 5_000, "its process is young");
            p.both.desk.trial.set(2_000);
            let untouched = |p: &mut Pair, ms: u64| {
                let until = Instant::now() + Duration::from_millis(ms);
                while Instant::now() < until {
                    p.live(20);
                    assert_eq!((p.at(), visible(p.window), p.both.work()), ((48, 48), true, OWN_WORK));
                }
            };
            untouched(&mut p, 1_200);
            // Silent for a moment, so it all starts again.
            p.host.say("hang 900");
            untouched(&mut p, 2_300);
            p.live(1_800);
            assert_eq!((visible(p.window), p.both.work()), (false, FAR));
            p.quit();
            p.is_windows_own("quit");
        }

        #[test]
        fn every_end_leaves_the_taskbar_as_windows_has_it() {
            let _alone = hook::ALONE.lock().unwrap_or_else(|e| e.into_inner());
            let _px = RealPixels::new();
            let dock = Choice { look: Look { shape: Shape::Dock, ..Look::default() }, ..sized() };
            let both = Choice { hide: true, ..sized() };
            let cases: [(&str, Vec<Choice>); 9] = [
                ("hide", vec![hiding()]),
                ("hide-part", vec![Choice { hook: true, ..hiding() }]),
                ("both", vec![both.clone()]),
                ("size", vec![sized()]),
                ("dock", vec![dock]),
                ("size-hide", vec![sized(), both.clone()]),
                ("size-none", vec![sized(), Choice { size_side: 0, ..sized() }]),
                ("size-off-hide", vec![sized(), hiding()]),
                ("hide-size", vec![both, sized()]),
            ];
            for (name, choices) in &cases {
                for killed in [false, true] {
                    let what = format!("{name}, killed: {killed}");
                    let mut p = Pair::new(&what.replace([',', ':', ' '], "-"), choices[0].clone());
                    p.live(1300);
                    for c in &choices[1..] {
                        p.choose(c.clone());
                        p.live(1300);
                    }
                    if killed { p.killed() } else { p.quit() }
                    p.is_windows_own(&what);
                    hook::disable().unwrap();
                }
            }
        }
        /// Ace Rig's own repair, coming late, must not put back the strip of a narrower bar.
        #[test]
        fn a_late_repair_leaves_the_space_of_a_wider_bar() {
            let _alone = crate::hook::ALONE.lock().unwrap_or_else(|e| e.into_inner());
            let _px = RealPixels::new();
            let mut p = Pair::new("late", sized());
            p.live(1300);
            assert!(answers(&p.both));
            let wide = (FAR.0, FAR.1, FAR.2 - 64, FAR.3);
            for work in [wide, FAR] {
                p.both.set_work(work);
                restore(&p.both);
                std::thread::sleep(Duration::from_millis(300));
                assert_eq!((p.both.work(), p.at()), (wide, (64, 64)));
            }
            crate::hook::disable().unwrap();
        }

        #[test]
        fn a_busy_taskbar_does_not_answer() {
            let _alone = crate::hook::ALONE.lock().unwrap_or_else(|e| e.into_inner());
            let mut p = Pair::new("busy", Choice { hook: true, ..Default::default() });
            p.host.say("hang 1500");
            std::thread::sleep(Duration::from_millis(100));
            let begun = Instant::now();
            assert!(!answers(&p.both) && begun.elapsed() < Duration::from_millis(700), "{:?}", begun.elapsed());
            crate::hook::disable().unwrap();
        }

        #[test]
        fn quitting_midway_leaves_a_taskbar_in_its_place() {
            let _alone = crate::hook::ALONE.lock().unwrap_or_else(|e| e.into_inner());
            let _px = RealPixels::new();
            for ms in [30, 80, 130, 180, 230] {
                // On its way out, on its way in, and hidden.
                let both = Choice { hook: true, ..hiding() };
                let mut p = Pair::new(&format!("out{ms}"), both.clone());
                p.live(ms);
                p.quit();
                p.is_windows_own("on its way out");
                p.choose(both);
                p.go();
                p.both.desk.pointer.set(EDGE);
                p.live(ms);
                p.quit();
                p.is_windows_own("on its way in");
            }
        }

        /// The real loop in real time, watched from outside. `snap` puts the bar back that often.
        fn time_a_visit(all: &StandIns, snap: Option<u32>) -> (u128, u128, u128, usize) {
            let s = real_screen();
            let docked = (s.2 - 48, s.1, s.2, s.3);
            let bar = all.bar(BAR, docked);
            let desk = FakeDesk::new(vec![Monitor { rect: s, work: s, primary: true }]);
            if let Some(ms) = snap {
                unsafe { SendMessageW(bar, WM_APP, ms as usize, 0) };
            }
            // Hidden by now; then on the edge from 1.0 s to 2.0 s.
            let start = Instant::now();
            let (touch, leave, end) = (1000, 2000, 3000);
            desk.script.replace(Some(Box::new(move || {
                let t = start.elapsed().as_millis();
                if (touch..leave).contains(&t) { (s.2 - 1, s.1 + 300) } else { (s.0 + 300, s.1 + 300) }
            })));
            let id = bar as isize;
            let eye = std::thread::spawn(move || {
                let _px = RealPixels::new();
                let mut seen: Vec<(u128, i32, bool)> = Vec::new();
                while start.elapsed().as_millis() < end {
                    // In this order: it is moved first and shown second.
                    let shown = visible(id as HWND);
                    let now = (rect_of(id as HWND).unwrap().0, shown);
                    if seen.last().is_none_or(|l| (l.1, l.2) != now) {
                        seen.push((start.elapsed().as_millis(), now.0, now.1));
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                seen
            });
            watch(&desk, &|| start.elapsed().as_millis() < end, &AtomicBool::new(false));
            let seen = eye.join().unwrap();
            let first = seen.iter().find(|x| x.0 >= touch && x.2).unwrap_or_else(|| panic!("never came: {seen:?}")).0 - touch;
            let full = seen.iter().find(|x| x.0 >= touch && x.2 && x.1 == docked.0).unwrap_or_else(|| panic!("never fully shown: {seen:?}")).0 - touch;
            let gone = seen.iter().find(|x| x.0 >= leave && !x.2).unwrap_or_else(|| panic!("never left: {seen:?}")).0 - leave;
            let frames = seen.iter().filter(|x| x.2 && (touch..touch + full).contains(&x.0)).count();
            assert!(!visible(bar), "it stays away");
            all.close(bar);
            (first, full, gone, frames)
        }

        #[test]
        fn comes_and_goes_quickly_in_real_time() {
            let _quiet = crate::hook::ALONE.lock().unwrap_or_else(|e| e.into_inner());
            on_private_desktop("time", |all| {
                for snap in [None, Some(700), Some(20)] {
                    let (first, full, gone, frames) = time_a_visit(all, snap);
                    println!("put back every {snap:?} ms: first frame {first} ms after the touch, fully shown {full} ms, gone {gone} ms after leaving, {frames} positions on the way in");
                    // Loose, for a busy machine.
                    assert!(first < 400 && full < 900 && gone < 900);
                }
            });
        }

        /// Real pointer and window look-ups, but stand-in taskbars and no changes.
        struct ReadOnly;
        impl Desk for ReadOnly {
            fn classes(&self) -> [&'static str; 2] {
                [BAR, BAR_2]
            }
            fn set_work(&self, _: Rect) {}
            /// While a new taskbar is on trial it shows, and that is no rest.
            fn trial_ms(&self, _: HWND) -> u64 {
                0
            }
        }

        #[test]
        fn costs_little_at_rest() {
            use windows_sys::Win32::System::Threading::GetCurrentThread;
            use windows_sys::Win32::System::WindowsProgramming::QueryThreadCycleTime;
            on_private_desktop("cost", |all| {
                let s = real_screen();
                all.bar(BAR, (s.2 - 48, s.1, s.2, s.3));
                let cycles = || {
                    let mut c = 0u64;
                    unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut c) };
                    c
                };
                // How many cycles this thread gets through in a fully busy 200 ms.
                let (from, start) = (cycles(), Instant::now());
                while start.elapsed() < Duration::from_millis(200) {}
                let busy = (cycles() - from) as f64 / 0.2;
                let (from, start) = (cycles(), Instant::now());
                watch(&ReadOnly, &|| start.elapsed() < Duration::from_secs(3), &AtomicBool::new(false));
                let share = (cycles() - from) as f64 / 3.0 / busy * 100.0;
                println!("at rest: {share:.3}% of one core");
                assert!(share < 5.0);
            });
        }

        #[test]
        fn never_waits_for_a_stuck_program() {
            on_private_desktop("stuck", |all| {
                let s = real_screen();
                let desk = FakeDesk::new(vec![Monitor { rect: s, work: s, primary: true }]);
                let less = (s.0, s.1, s.2 - 48, s.3);
                let bar = all.window(BAR, WS_POPUP, (s.2 - 48, s.1, s.2, s.3), SW_SHOWNA, false);
                let stuck = all.window(APP, WS_OVERLAPPEDWINDOW | WS_MAXIMIZE, grow(less, 8), SW_SHOWNA, false);
                assert!(unsafe { IsZoomed(stuck) } != 0);
                let start = Instant::now();
                let mut w = Watcher::default();
                for n in 0..10 {
                    w.step(&desk, n * 50, false, 0, HideOptions::default());
                }
                restore(&desk);
                assert!(start.elapsed() < Duration::from_millis(700), "{:?}", start.elapsed());
                // It ends shown, although it was asked to hide before it was asked to show.
                std::thread::sleep(Duration::from_millis(2000));
                assert!(visible(bar));
            });
        }

        #[test]
        fn the_mark_lasts_as_long_as_the_hiding() {
            // Another copy may really be hiding the taskbar.
            if !marked() {
                mark(true);
                assert!(marked());
                mark(false);
                assert!(!marked());
            }
        }

        /// A taskbar that waits for a notification to make room must not go back to resting: its
        /// next look would come a fifth of a second later.
        #[test]
        fn a_bar_that_waits_for_a_notification_looks_again_soon() {
            use crate::notify::{followers, Choice};
            on_private_desktop("notify-wait", |all| {
                let s = followers::main_screen().rect;
                let desk = FakeDesk::new(vec![Monitor { rect: s, work: s, primary: true }]);
                desk.pointer.set(((s.0 + s.2) / 2, (s.1 + s.3) / 2));
                let home = (s.2 - 48, s.1, s.2, s.3);
                let bar = all.bar(BAR, home);
                let (mut w, mut now) = (Watcher::default(), 1000);
                let o = HideOptions { reveal_ms: 0, linger_ms: 0, slide_ms: 0 };
                pass(&mut w, &desk, &mut now, 2000, o);
                assert!(!visible(bar) && w.resting);
                // Its program sleeps, so it stays where it is.
                let note = all.window(APP, WS_POPUP, (s.2 - 396, s.3 - 200, s.2, s.3), SW_SHOWNA, false);
                let sight = followers::Shadow { popups: vec![note as isize], bars: Box::new(|| super::bars_now(&ReadOnly)), game: Arc::default(), full: None };
                followers::with_follower(all, sight, Choice::default(), |_| {
                    soon("it is followed", || crate::notify::in_the_way(home));
                    // The tray menu brings the bar, with the pointer far from every edge.
                    now += 1000;
                    let pace = w.step(&desk, now, true, 0, o);
                    assert!(!visible(bar), "it waits");
                    assert_eq!((pace, w.resting), (Pace::Quick, false));
                    // Well before the next regular look, and past the longest wait.
                    w.step(&desk, now + 70, true, 0, o);
                    soon("in view", || visible(bar));
                });
            });
        }

        /// Hiding is off and the taskbar always shows, so no watcher runs: the follower alone has
        /// to keep notifications off it, wherever Windows puts them.
        #[test]
        fn a_taskbar_that_always_shows_is_never_covered() {
            use crate::notify::{followers, Choice, Spot};
            on_private_desktop("notify-shown", |all| {
                assert!(!super::super::hidden(), "nothing hides the taskbar here");
                let (s, work) = (followers::main_screen().rect, followers::main_screen().work);
                // The follower may be quicker than a second look, so this does not check the place.
                let windows_puts = |w: HWND, r: Rect| unsafe { SetWindowPos(w, null_mut(), r.0, r.1, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSENDCHANGING) };
                let docked = (s.2 - 48, s.1, s.2, s.3);
                let bar = all.bar(BAR, docked);
                // Over the bar, and beside it without a gap, as when Windows knows its strip.
                let (over, beside) = ((s.2 - 396, s.3 - 200, s.2, s.3), (s.2 - 444, s.3 - 200, s.2 - 48, s.3));
                let top = (s.2 - 396, s.1, s.2, s.1 + 200);
                for (own, spot, at_top) in [(over, Spot::Auto, false), (beside, Spot::Auto, false), (top, Spot::Auto, true), (over, Spot::TopRight, true), (beside, Spot::TopRight, true)] {
                    let what = format!("{own:?}, {spot:?}");
                    let note = all.window(APP, WS_POPUP, own, SW_HIDE, true);
                    let sight = followers::Shadow { popups: vec![note as isize], bars: Box::new(|| super::bars_now(&ReadOnly)), game: Arc::default(), full: None };
                    followers::with_follower(all, sight, Choice { spot, ..Choice::default() }, |_| {
                        let clear = || {
                            let r = rect_of(note).unwrap();
                            // Some padding, on this side and at the top or bottom. There it is counted from
                            // what the real taskbar has reserved, which the stand-in at the side leaves be.
                            let (side, end) = (docked.0 - r.2, if at_top { r.1 - work.1 } else { work.3 - r.3 });
                            overlap(r, docked) == 0 && side == end && (8..=48).contains(&side)
                        };
                        // Twice, since Windows uses one window for all of them.
                        for _ in 0..2 {
                            unsafe { ShowWindow(note, SW_SHOWNA) };
                            soon(&what, clear);
                            // It stays there, and again after Windows has put it back once.
                            std::thread::sleep(Duration::from_millis(300));
                            assert!(clear(), "{what}");
                            windows_puts(note, own);
                            soon(&what, clear);
                            unsafe { ShowWindow(note, SW_HIDE) };
                            std::thread::sleep(Duration::from_millis(50));
                            windows_puts(note, own);
                        }
                    });
                    assert_eq!((rect_of(bar), visible(bar)), (Some(docked), true), "the taskbar is left alone");
                    all.close(note);
                }
            });
        }
        #[test]
        fn finds_full_screen_windows_behind_others() {
            on_private_desktop("full", |all| {
                let s = crate::notify::followers::main_screen().rect;
                let game = all.window(APP, WS_POPUP, s, SW_SHOWNOACTIVATE, true) as isize;
                let small = all.window(APP, WS_POPUP, (s.0, s.1, s.2, s.3 - 48), SW_SHOWNOACTIVATE, true) as isize;
                let hidden = all.window(APP, WS_POPUP, s, SW_HIDE, true) as isize;
                let found = super::full_screen_windows();
                assert!(found.contains(&game) && !found.contains(&small) && !found.contains(&hidden));
            });
        }

        /// How often a notification and a bar lay over each other after a finished move, for how
        /// long in all, and how deep at most.
        fn overlaps(bar: HWND, note: HWND) -> (usize, Duration, i32) {
            let all = MOVES.lock().unwrap();
            let ours: Vec<_> = all.iter().filter(|m| m.1 == bar as isize || m.1 == note as isize).collect();
            let (mut times, mut long, mut worst) = (0, Duration::ZERO, 0);
            for (i, m) in ours.iter().enumerate() {
                // Both as they were when this move was done, and both in view.
                let (Some(b), Some(n)) = (m.3.then_some(m.2), m.4.and_then(|o| o.1.then_some(o.0))) else { continue };
                let deep = (n.2.min(b.2) - n.0.max(b.0)).min(n.3.min(b.3) - n.1.max(b.1));
                if deep > 0 {
                    times += 1;
                    worst = worst.max(deep);
                    long += ours.get(i + 1).map_or(Duration::ZERO, |next| next.0 - m.0);
                }
            }
            (times, long, worst)
        }

        /// The real watcher and the real follower together: a notification is up while the
        /// taskbar comes and goes, sliding or at once, and with the keyboard in the bar or not.
        #[test]
        fn a_notification_moves_with_the_bar_and_back() {
            use crate::notify::{followers, Choice};
            on_private_desktop("notify-slide", |all| {
                // The watcher's steps come from this thread, and they are timed.
                prompt();
                let s = followers::main_screen().rect;
                let mid = ((s.0 + s.2) / 2, (s.1 + s.3) / 2);
                let mut wrong = Vec::new();
                for (edge, thick, slide_ms, keyboard) in [
                    (Edge::Right, 48, 160, false),
                    (Edge::Right, 300, 160, false),
                    (Edge::Right, 300, 160, true),
                    (Edge::Right, 48, 0, false),
                    (Edge::Right, 48, 0, true),
                    (Edge::Left, 90, 160, false),
                    (Edge::Top, 48, 160, false),
                    (Edge::Bottom, 48, 160, true),
                ] {
                    let (docked, touch) = match edge {
                        Edge::Right => ((s.2 - thick, s.1, s.2, s.3), (s.2 - 1, mid.1)),
                        Edge::Left => ((s.0, s.1, s.0 + thick, s.3), (s.0, mid.1)),
                        Edge::Top => ((s.0, s.1, s.2, s.1 + thick), (mid.0, s.1)),
                        Edge::Bottom => ((s.0, s.3 - thick, s.2, s.3), (mid.0, s.3 - 1)),
                    };
                    // Where Windows has it: over that edge.
                    let own = match edge {
                        Edge::Left => (s.0, s.3 - 200, s.0 + 396, s.3),
                        Edge::Top => (s.2 - 396, s.1, s.2, s.1 + 200),
                        _ => (s.2 - 396, s.3 - 200, s.2, s.3),
                    };
                    let what = format!("{edge:?} {thick}, {slide_ms} ms, keyboard {keyboard}");
                    let desk = FakeDesk::new(vec![Monitor { rect: s, work: s, primary: true }]);
                    desk.pointer.set(mid);
                    let bar = all.bar(BAR, docked);
                    let note = all.window(APP, WS_POPUP, own, SW_HIDE, true);
                    PAIRS.lock().unwrap().push((bar as isize, note as isize));
                    let o = HideOptions { reveal_ms: 0, linger_ms: 0, slide_ms };
                    let (mut w, begun) = (Watcher::default(), Instant::now());
                    // For so long, and then until it has `come`. The bar, the follower and the
                    // notification each have a thread of their own, and a busy PC lets them wait.
                    let mut run = |ms: u64, come: &dyn Fn() -> bool| {
                        let start = Instant::now();
                        while start.elapsed() < Duration::from_millis(ms) || !come() {
                            assert!(start.elapsed() < Duration::from_secs(5), "never happened: {what}");
                            w.step(&desk, 1000 + begun.elapsed().as_millis() as u64, false, 0, o);
                            std::thread::sleep(Duration::from_millis(5));
                        }
                    };
                    run(400, &|| !visible(bar));
                    assert!(!visible(bar), "{what}");
                    let sight = followers::Shadow { popups: vec![note as isize], bars: Box::new(|| super::bars_now(&ReadOnly)), game: Arc::default(), full: None };
                    followers::with_follower(all, sight, Choice::default(), |_| {
                        unsafe { ShowWindow(note, SW_SHOWNA) };
                        run(150, &|| rect_of(note) != Some(own));
                        let resting = rect_of(note).unwrap();
                        assert_ne!(resting, own);
                        let moved = |r: Rect| (r.0 - resting.0).abs() + (r.1 - resting.1).abs();
                        for _ in 0..4 {
                            desk.pointer.set(touch);
                            run(350, &|| (rect_of(bar), visible(bar)) == (Some(docked), true) && rect_of(note).is_some_and(|r| overlap(r, docked) == 0 && moved(r) == thick));
                            assert_eq!((rect_of(bar), visible(bar)), (Some(docked), true), "{what}");
                            let beside = rect_of(note).unwrap();
                            assert_eq!(overlap(beside, docked), 0, "{what}");
                            assert_eq!(moved(beside), thick, "{what}");
                            if keyboard {
                                unsafe { SendMessageW(bar, WM_APP + 1, 0, 0) };
                                desk.front.set(bar);
                            }
                            desk.pointer.set(mid);
                            run(350, &|| !visible(bar) && rect_of(note) == Some(resting));
                            desk.front.set(null_mut());
                            assert!(!visible(bar), "{what}");
                            assert_eq!(rect_of(note), Some(resting), "{what}: back where it was");
                        }
                    });
                    let (times, long, worst) = overlaps(bar, note);
                    PAIRS.lock().unwrap().retain(|p| *p != (bar as isize, note as isize));
                    println!("{what}: over the bar after {times} moves, {long:?} in all, at most {worst} px");
                    if times > 0 {
                        wrong.push(what);
                    }
                    [bar, note].into_iter().for_each(|w| all.close(w));
                }
                assert!(wrong.is_empty(), "over the bar: {wrong:?}");
            });
        }
        /// Looks only.
        #[test]
        fn reads_the_real_taskbars() {
            for b in bars() {
                println!("{b:?}");
                assert!(inside((b.rect.0, b.rect.1), b.monitor));
            }
        }
    }
}

#[cfg(not(windows))]
mod os {
    use super::{BarInfo, Edge};
    use std::sync::atomic::AtomicBool;

    pub struct Live;
    pub fn watch(_desk: &Live, _current: &dyn Fn() -> bool, _popup: &AtomicBool) {}
    pub fn restore(_desk: &Live) {}
    pub fn bars() -> Vec<BarInfo> {
        Vec::new()
    }
    pub fn bars_now(_desk: &Live) -> Vec<BarNow> {
        Vec::new()
    }
    pub fn full_screen_in_front() -> Option<Rect> {
        None
    }
    pub fn filling(_windows: &[isize]) -> Vec<(isize, Rect)> {
        Vec::new()
    }
    pub fn full_screen_windows() -> Vec<isize> {
        Vec::new()
    }
    pub fn save_edge(_edge: Edge) -> Result<(), String> {
        Err("Only Windows has this taskbar.".into())
    }
    pub fn nudge() {}
    pub fn mark(_on: bool) {}

    pub fn marked() -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = (0, 0, 2560, 1440);

    #[cfg(windows)]
    #[test]
    fn the_guard_never_runs_from_our_own_file() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = std::env::temp_dir().join(format!("ace-guard-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (own, folder) = (dir.join("ace-rig.exe"), dir.join("AceRig"));
        let (first, second) = (folder.join("taskbar-guard.exe"), folder.join("taskbar-guard-2.exe"));
        // A program that runs can be read, but neither written nor deleted.
        let running = |p: &std::path::Path| std::fs::OpenOptions::new().read(true).share_mode(1).open(p).unwrap();
        std::fs::write(&own, "one").unwrap();
        assert_eq!(guard_copy(&own, &folder).unwrap(), first);
        let old = running(&first);
        assert_eq!(guard_copy(&own, &folder).unwrap(), first, "the same program");
        std::fs::write(&own, "two").unwrap();
        assert_eq!(guard_copy(&own, &folder).unwrap(), second);
        assert_eq!((std::fs::read(&first).unwrap(), std::fs::read(&second).unwrap()), (b"one".to_vec(), b"two".to_vec()));
        let newer = running(&second);
        std::fs::write(&own, "three").unwrap();
        assert!(guard_copy(&own, &folder).is_err(), "neither is free");
        drop(old);
        assert_eq!(guard_copy(&own, &folder).unwrap(), first);
        assert!(second.exists(), "it still runs");
        drop(newer);
        assert_eq!(guard_copy(&own, &folder).unwrap(), first);
        assert!(!second.exists(), "cleaned up");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A folder for one test with Ace Rig's program in it, and where its guards go.
    #[cfg(windows)]
    fn guard_place(test: &str, program: &[u8]) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("ace-guard-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let own = dir.join("ace-rig.exe");
        std::fs::write(&own, program).unwrap();
        (dir.clone(), own, dir.join("AceRig"))
    }

    /// Starts a program as far as its file goes: it must be there, and nobody may be writing it.
    /// While it runs it can be read, but neither written nor deleted.
    #[cfg(windows)]
    fn run_guard(p: &std::path::Path) -> std::io::Result<(std::path::PathBuf, std::fs::File)> {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::OpenOptions::new().read(true).share_mode(1).open(p).map(|f| (p.to_path_buf(), f))
    }

    #[cfg(windows)]
    const IN_USE: Option<i32> = Some(32);

    #[cfg(windows)]
    #[test]
    fn a_guard_starts_at_once_beside_one_of_the_version_before_and_with_one_of_its_own() {
        let (dir, own, folder) = guard_place("beside", b"one");
        let (first, second) = (folder.join("taskbar-guard.exe"), folder.join("taskbar-guard-2.exe"));
        let never = |_| panic!("nothing to wait for");
        // A clean start: not even the folder is there.
        let (old, earlier) = started_from(&own, &folder, run_guard, never).unwrap();
        assert!(old.0 == first && earlier.is_none());
        // The installer has put a new Ace Rig there, and the old guard has not ended yet.
        std::fs::write(&own, "two").unwrap();
        let (taskbar, earlier) = started_from(&own, &folder, run_guard, never).unwrap();
        assert!(taskbar.0 == second && earlier.is_none());
        assert_eq!(std::fs::read(&second).unwrap(), b"two", "the guard is the program that asked for it");
        // The other guard of the new one runs from the same file, which is in use by now.
        let (style, earlier) = started_from(&own, &folder, run_guard, never).unwrap();
        assert!(style.0 == second && earlier.is_none());
        drop((old, taskbar, style));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn with_both_names_in_use_it_tries_a_few_times_and_fails_only_if_none_gets_free() {
        let (dir, own, folder) = guard_place("both", b"one");
        let (first, second) = (folder.join("taskbar-guard.exe"), folder.join("taskbar-guard-2.exe"));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(&first, "older").unwrap();
        std::fs::write(&second, "old").unwrap();
        let (older, old) = (run_guard(&first).unwrap(), run_guard(&second).unwrap());
        let waited = std::cell::RefCell::new(Vec::new());
        let failed = started_from(&own, &folder, run_guard, |d| waited.borrow_mut().push(d.as_millis() as u64)).unwrap_err();
        assert_eq!(failed.raw_os_error(), IN_USE);
        assert_eq!(*waited.borrow(), GUARD_WAITS_MS, "and it does not wait for long");
        assert!(GUARD_WAITS_MS.iter().sum::<u64>() <= 300);
        // The older one ends during the first wait.
        let mut older = Some(older);
        let (new, earlier) = started_from(&own, &folder, run_guard, |_| drop(older.take())).unwrap();
        assert_eq!(new.0, first);
        assert_eq!(earlier.unwrap().raw_os_error(), IN_USE, "what was in the way, for the log");
        assert_eq!(std::fs::read(&first).unwrap(), b"one");
        drop((old, new));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_copy_that_is_gone_when_it_is_to_start_is_made_again() {
        let (dir, own, folder) = guard_place("gone", b"one");
        let first = folder.join("taskbar-guard.exe");
        // Another Ace Rig tidies it away between the copy and the start, once.
        let mut tidied = false;
        let start = |p: &std::path::Path| {
            if !std::mem::replace(&mut tidied, true) {
                std::fs::remove_file(p).unwrap();
            }
            run_guard(p)
        };
        let mut waits = 0;
        let (new, earlier) = started_from(&own, &folder, start, |_| waits += 1).unwrap();
        assert_eq!(earlier.unwrap().kind(), std::io::ErrorKind::NotFound);
        assert!(new.0 == first && waits == 1 && std::fs::read(&first).unwrap() == b"one");
        drop(new);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn two_guards_started_in_the_same_moment_both_run_from_the_one_copy() {
        // Large enough that writing it takes a while, as the real one does.
        let program: Vec<u8> = (0..4_000_000u32).map(|n| (n % 251) as u8).collect();
        let (dir, own, folder) = guard_place("pair", &program);
        let first = folder.join("taskbar-guard.exe");
        for round in 0..20 {
            let _ = std::fs::remove_dir_all(&folder);
            let go = std::sync::Barrier::new(2);
            let start = || {
                go.wait();
                started_from(&own, &folder, run_guard, |_| panic!("neither is in the other's way"))
            };
            let (a, b) = std::thread::scope(|s| {
                let (a, b) = (s.spawn(start), s.spawn(start));
                (a.join().unwrap(), b.join().unwrap())
            });
            for (guard, earlier) in [a.unwrap(), b.unwrap()] {
                assert!(guard.0 == first && earlier.is_none(), "round {round}");
            }
            assert_eq!(std::fs::read(&first).unwrap(), program, "round {round}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_start_that_fails_is_tried_again_from_the_copy_and_the_last_failure_is_the_answer() {
        use std::io::{Error, ErrorKind};
        // Whether the copy and the start work, attempt by attempt.
        let run = |copies: &[bool], starts: &[bool]| {
            let (mut copies, mut starts) = (copies.iter(), starts.iter());
            let (mut copied, mut waits) = (0, Vec::new());
            let copy = || {
                copied += 1;
                if *copies.next().unwrap() { Ok(std::path::PathBuf::from("guard")) } else { Err(Error::new(ErrorKind::PermissionDenied, format!("copy {copied}"))) }
            };
            let mut began = 0;
            let start = |_: &std::path::Path| {
                began += 1;
                if *starts.next().unwrap() { Ok(began) } else { Err(Error::new(ErrorKind::NotFound, format!("start {began}"))) }
            };
            let done = start_from_copy(copy, start, |d| waits.push(d.as_millis() as u64));
            (done.map(|(n, e)| (n, e.map(|e| e.to_string()))).map_err(|e| e.to_string()), copied, waits)
        };
        assert_eq!(run(&[true], &[true]), (Ok((1, None)), 1, vec![]));
        // In use at first, and free a moment later.
        assert_eq!(run(&[false, true], &[true]), (Ok((1, Some("copy 1".into()))), 2, vec![40]));
        // Copied, gone before it started, and copied again.
        assert_eq!(run(&[true, true, true], &[false, false, true]), (Ok((3, Some("start 2".into()))), 3, vec![40, 80]));
        assert_eq!(run(&[false, true, false, true], &[false, false]), (Err("start 2".into()), 4, vec![40, 80, 160]));
        assert_eq!(run(&[false; 4], &[]), (Err("copy 4".into()), 4, vec![40, 80, 160]));
    }
    /// A second monitor to the left and higher up, at another scaling.
    const FAR: Rect = (-3840, -500, 0, 1660);

    fn mon(rect: Rect, primary: bool) -> Monitor {
        Monitor { rect, work: rect, primary }
    }

    /// A 60 px taskbar on each edge.
    fn each_edge(s: Rect) -> [(Edge, Rect, Rect); 4] {
        [
            (Edge::Left, (s.0, s.1, s.0 + 60, s.3), (s.0 + 60, s.1, s.2, s.3)),
            (Edge::Right, (s.2 - 60, s.1, s.2, s.3), (s.0, s.1, s.2 - 60, s.3)),
            (Edge::Top, (s.0, s.1, s.2, s.1 + 60), (s.0, s.1 + 60, s.2, s.3)),
            (Edge::Bottom, (s.0, s.3 - 60, s.2, s.3), (s.0, s.1, s.2, s.3 - 60)),
        ]
    }

    #[test]
    fn edges_and_work_areas_on_any_monitor() {
        for s in [SCREEN, FAR] {
            for (edge, bar, less) in each_edge(s) {
                assert_eq!(edge_of(bar, s), edge);
                assert_eq!(place_of(bar, edge, s), Place::Docked);
                assert_eq!(claim(less, edge, s), s);
                assert_eq!(give_back(s, bar, edge), less);
                assert_eq!(give_back(less, bar, edge), less);
                let t = trigger(edge, s);
                assert!(overlap(t, bar) > 0 && ((t.2 - t.0) == 2 || (t.3 - t.1) == 2));
            }
        }
        // A toolbar docked at the top by another program keeps its room.
        assert_eq!(claim((0, 30, 2512, 1440), Edge::Right, SCREEN), (0, 30, 2560, 1440));
    }

    #[test]
    fn a_dock_floats_clear_of_its_edge() {
        let dock = (2480, 300, 2552, 1100);
        assert_eq!(edge_of(dock, SCREEN), Edge::Right);
        assert_eq!(give_back(SCREEN, dock, Edge::Right), (0, 0, 2480, 1440));
        assert!(inside((2559, 700), reach(dock, Edge::Right, SCREEN)) && !inside((2559, 200), reach(dock, Edge::Right, SCREEN)));
        // The whole edge still brings it back.
        assert!(inside((2559, 5), trigger(Edge::Right, SCREEN)));
    }

    #[test]
    fn finds_and_mends_a_lost_taskbar() {
        for s in [SCREEN, FAR] {
            for (edge, bar, _) in each_edge(s) {
                let push = |d: i32| match edge {
                    Edge::Left => (bar.0 - d, bar.1, bar.2 - d, bar.3),
                    Edge::Right => (bar.0 + d, bar.1, bar.2 + d, bar.3),
                    Edge::Top => (bar.0, bar.1 - d, bar.2, bar.3 - d),
                    Edge::Bottom => (bar.0, bar.1 + d, bar.2, bar.3 + d),
                };
                assert_eq!(place_of(push(60), edge, s), Place::Lost);
                assert_eq!(place_of(push(30), edge, s), Place::Lost);
                assert_eq!(place_of(push(58), edge, s), Place::Tucked);
                assert_eq!(home(push(60), edge, s), bar);
                assert_eq!(home(push(58), edge, s), bar);
            }
        }
        assert_eq!(home((-32000, -32000, -31952, -30560), Edge::Right, SCREEN), (2512, 0, 2560, 1440));
    }

    #[test]
    fn picks_the_monitor() {
        let all = [mon(FAR, false), mon(SCREEN, true)];
        assert_eq!(monitor_of((-8, -8, 2520, 1448), &all).unwrap().rect, SCREEN);
        assert_eq!(monitor_of((-3848, -508, 8, 1668), &all).unwrap().rect, FAR);
        assert_eq!(monitor_of((-32000, -32000, -31840, -31972), &all), None);
        assert_eq!(monitor_for_bar((2560, 0, 2608, 1440), true, &all).unwrap().rect, SCREEN);
        assert_eq!(monitor_for_bar((-3900, -500, -3840, 1660), false, &all).unwrap().rect, FAR);
        assert_eq!(monitor_for_bar((0, 0, 48, 1440), true, &[]), None);
    }

    #[test]
    fn refits_maximised_windows_both_ways() {
        // The case seen on the owner's screen.
        assert_eq!(refit((-8, -8, 2520, 1448), Edge::Right, SCREEN), Some((-8, -8, 2568, 1448)));
        for s in [SCREEN, FAR] {
            for (edge, _, less) in each_edge(s) {
                for border in [0, 8, 13] {
                    let grow = |r: Rect| (r.0 - border, r.1 - border, r.2 + border, r.3 + border);
                    assert_eq!(refit(grow(less), edge, s), Some(grow(s)));
                    assert_eq!(refit(grow(s), edge, less), Some(grow(less)));
                    assert_eq!(refit(grow(s), edge, s), None);
                }
            }
        }
        // It limits its own height, or its width.
        assert_eq!(refit((-8, -8, 2520, 900), Edge::Right, SCREEN), None);
        assert_eq!(refit((-8, -8, 1000, 1448), Edge::Right, SCREEN), None);
    }

    #[test]
    fn leaves_other_windows_alone() {
        let max = Traits { visible: true, maximised: true, minimised: false, framed: true, cloaked: false, hung: false };
        assert!(may_refit(max, false));
        assert!(may_refit(Traits { cloaked: true, ..max }, true), "the last pass takes in other desktops");
        for no in [
            Traits { visible: false, ..max },
            Traits { maximised: false, ..max },
            Traits { minimised: true, ..max },
            Traits { framed: false, ..max },
            Traits { cloaked: true, ..max },
            Traits { hung: true, ..max },
        ] {
            assert!(!may_refit(no, false), "{no:?}");
        }
    }

    #[test]
    fn full_screen_is_not_maximised() {
        assert!(is_full_screen(SCREEN, SCREEN, false, false));
        assert!(is_full_screen(SCREEN, SCREEN, true, false));
        assert!(!is_full_screen((-8, -8, 2568, 1448), SCREEN, true, true));
        assert!(!is_full_screen((-8, -8, 2520, 1448), SCREEN, true, true));
        assert!(!is_full_screen(SCREEN, FAR, false, false));
    }

    #[test]
    fn slides_to_its_own_edge() {
        for s in [SCREEN, FAR] {
            for (edge, bar, _) in each_edge(s) {
                assert_eq!(slid(bar, edge, s, 1.0), bar);
                assert_eq!(overlap(slid(bar, edge, s, 0.0), s), 0);
                let half = overlap(slid(bar, edge, s, 0.5), s) as f64 / overlap(bar, s) as f64;
                assert!((half - 0.5).abs() < 0.01, "{edge:?}");
            }
        }
        // A dock's gap is part of the way.
        assert_eq!(slid((2480, 300, 2552, 1100), Edge::Right, SCREEN, 0.0), (2560, 300, 2632, 1100));
        assert!(ease(0.0) == 0.0 && ease(1.0) == 1.0);
        assert!((0..100).all(|i| ease(i as f32 / 100.0) <= ease((i + 1) as f32 / 100.0)));
    }

    #[test]
    fn does_not_slide_across_another_monitor() {
        let all = [mon(FAR, false), mon(SCREEN, true)];
        assert!(!has_room((0, 0, 48, 1440), Edge::Left, SCREEN, &all));
        assert!(has_room((2512, 0, 2560, 1440), Edge::Right, SCREEN, &all));
        assert!(!has_room((-48, -500, 0, 1660), Edge::Right, FAR, &all));
        assert!(has_room((-3840, 1600, 0, 1660), Edge::Bottom, FAR, &all));
    }

    #[test]
    fn measures_the_way_to_an_edge() {
        let t = trigger(Edge::Right, SCREEN);
        assert_eq!([(2559, 5), (2557, 5), (2000, 5), (2559, 1449)].map(|p| distance(p, t)), [0, 1, 558, 10]);
    }

    #[test]
    fn reveals_after_a_rest_and_lingers() {
        let o = HideOptions { reveal_ms: 150, linger_ms: 600, slide_ms: 0 };
        let mut r = Reveal::default();
        assert!(!r.step(1000, false, false, true, o), "goes at once when hiding starts");
        assert!(!r.step(1050, true, false, false, o));
        assert!(!r.step(1150, true, false, false, o));
        assert!(r.step(1200, true, false, false, o), "150 ms on the edge");
        assert!(r.step(1799, false, false, true, o));
        assert!(!r.step(1800, false, false, true, o), "600 ms after leaving");
        // Brushing past, twice, does not add up.
        assert!(!r.step(3000, true, false, false, o));
        assert!(!r.step(3100, false, false, false, o));
        assert!(!r.step(3200, true, false, false, o));
        // Start opening shows it without a wait, and back on the edge keeps it.
        assert!(r.step(5000, false, true, false, o));
        assert!(r.step(5500, true, false, true, o));
        assert!(r.step(6000, false, false, true, o));
        let quick = HideOptions { reveal_ms: 0, linger_ms: 0, slide_ms: 0 };
        let mut r = Reveal::default();
        assert!(r.step(10, true, false, false, quick) && !r.step(11, false, false, true, quick));
    }

    #[test]
    fn edge_names_and_numbers() {
        assert_eq!(serde_json::to_string(&Edge::Left).unwrap(), "\"left\"");
        assert_eq!(serde_json::from_str::<Edge>("\"bottom\"").unwrap(), Edge::Bottom);
        assert_eq!([0, 1, 2, 3, 4].map(edge_from_number), [Some(Edge::Left), Some(Edge::Top), Some(Edge::Right), Some(Edge::Bottom), None]);
    }
}