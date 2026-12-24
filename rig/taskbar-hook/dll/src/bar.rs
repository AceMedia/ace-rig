//! The taskbar's windows: their size and place, and dragging the inner edge.
//! Everything here runs on the taskbar's own thread.

use crate::xaml::{Around, Shown, Xaml};
use crate::{guarded, queue_hook, tap, window_proc, Core};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering::*;
use taskbar_hook::geom::{self, Edge, Rect};
use taskbar_hook::proto::{self, Block, Config};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// The window that carries the taskbar's XAML.
const BRIDGES: [&str; 2] = ["Windows.UI.Composition.DesktopWindowContentBridge", PLAIN];
/// The stand-in's when it runs without XAML: an empty window, which fills any size.
const PLAIN: &str = "AceRigTest.Bridge";
/// The window its pointer input goes to. Its procedure must never be replaced: InputHost.dll
/// notices and ends the process at the next message (seen in the stand-in on 26300). Its
/// messages are only looked at on their way, with a WH_GETMESSAGE hook on this thread, and
/// always reach it unchanged.
const INPUT: &str = "Windows.UI.Input.InputSite.WindowClass";
/// How deep the strip along the inner edge is that can be dragged, at 100% scaling.
const GRIP: u32 = 6;
const LEFT_BUTTON: WPARAM = 1;
const WM_MOUSELEAVE: u32 = 0x02A3;
/// Our timer on the taskbar window, for growing icons.
const TIMER: usize = 0xACE1;
/// How often to look for the taskbar's elements before settling for size alone.
const TRIES: u32 = 12;
/// Stands for the mouse where Windows sends mouse messages instead of pointer messages.
const MOUSE: u32 = u32::MAX;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Tray,
    Bridge,
}

struct Hooked {
    window: usize,
    old: isize,
    kind: Kind,
}

/// Whether the taskbar's own menu is to stay closed just now, because the right-click that
/// asks for it was ours. Called on the taskbar's thread.
pub fn claimed() -> bool {
    crate::core().is_some_and(|c| c.bar.clicked.get().is_some_and(|at| unsafe { GetTickCount64() } - at < 700))
}

#[derive(Clone, Copy)]
struct Drag {
    edge: Edge,
    grab: i32,
    /// The setting to go back to when it is cancelled.
    was: u32,
}

/// What a message asked for before the taskbar's own procedure had its say.
#[derive(Default)]
pub struct Before {
    asked: Option<Asked>,
}

#[derive(Clone, Copy)]
struct Asked {
    x: i32,
    y: i32,
    cx: i32,
    cy: i32,
    flags: u32,
}

/// A window's shape. Freed when dropped.
struct Shape(HRGN);

impl Drop for Shape {
    fn drop(&mut self) {
        unsafe { DeleteObject(self.0) };
    }
}

impl Shape {
    fn whole(size: (i32, i32)) -> Shape {
        Shape(unsafe { CreateRectRgn(0, 0, size.0, size.1) })
    }
    fn round(p: Shown) -> Shape {
        Shape(unsafe { CreateRoundRectRgn(p.l, p.t, p.r + 1, p.b + 1, p.radius * 2, p.radius * 2) })
    }
    /// A copy of the window's. None when it has none, and all of it shows.
    fn of(w: HWND) -> Option<Shape> {
        let s = Shape::whole((0, 0));
        (unsafe { GetWindowRgn(w, s.0) } != RGN_ERROR).then_some(s)
    }
    fn is(&self, other: &Shape) -> bool {
        unsafe { EqualRgn(self.0, other.0) != 0 }
    }
    fn copy(&self) -> Shape {
        let s = Shape::whole((0, 0));
        unsafe { CombineRgn(s.0, self.0, std::ptr::null_mut(), RGN_COPY) };
        s
    }
    /// Whether it reaches every side of a window of this size.
    fn covers(&self, size: (i32, i32)) -> bool {
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        let kind = unsafe { GetRgnBox(self.0, &mut r) };
        kind != RGN_ERROR && r.left <= 0 && r.top <= 0 && r.right >= size.0 && r.bottom >= size.1
    }
}

/// A window's shape, None for none, and the window's size at the time.
type ShapeAt = (Option<Shape>, (i32, i32));

fn alike(a: &Option<Shape>, b: &Option<Shape>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.is(b),
        (a, b) => a.is_none() && b.is_none(),
    }
}

/// The kinds of lesson there are, and what else the message for them may say.
pub const LESSONS: u32 = 3;
pub const TIRED: WPARAM = 8;
pub const LEARNED: WPARAM = 9;
/// With the message to leave: the hooks may go as well.
pub const LET_GO: WPARAM = 1;

pub struct Bar {
    tray: HWND,
    /// Stand-in only.
    pretend: Option<Rect>,
    hooked: RefCell<Vec<Hooked>>,
    config: Cell<Config>,
    /// Where Windows itself wants the bar when it is fully shown.
    native: Cell<Rect>,
    /// Set while this library moves the bar.
    exact: Cell<Option<Rect>>,
    /// That move has been seen: another one now is Explorer's answer to it.
    exact_seen: Cell<bool>,
    drag: Cell<Option<Drag>>,
    leaving: Cell<bool>,
    /// When corrections started, and how many there were.
    fight: Cell<(u64, u32)>,
    xaml: RefCell<Option<Xaml>>,
    can_dock: Cell<bool>,
    /// What is inside the bar can follow a size of ours.
    can_size: Cell<bool>,
    plain: Cell<bool>,
    /// The part of the window that shows, for a dock.
    shown: Cell<Option<Shown>>,
    /// The window's shape is ours to keep right.
    shaping: Cell<bool>,
    /// The shape Windows had given the window, and for what size.
    first: RefCell<Option<ShapeAt>>,
    /// Windows gives this window a shape.
    shaped: Cell<bool>,
    /// The shape last set here, and where the window was then.
    set: RefCell<(Option<Shape>, Rect)>,
    /// Set while this library changes the shape.
    cutting: Cell<bool>,
    /// When Windows began to set its own again, and how often it has.
    tug: Cell<(u64, u32)>,
    /// Asked to leave this many times.
    asked_out: Cell<u32>,
    /// It was hidden, and is shown only to get Explorer used to its own size.
    shown_for_it: Cell<bool>,
    /// For how many ticks the bar has been without a size of ours, and that it was tried.
    without: Cell<u32>,
    tired: Cell<bool>,
    /// Thicknesses of ours that Explorer may have read from the window, and will use again.
    used: RefCell<HashSet<i32>>,
    /// For how many ticks the bar has been in view at the right size.
    calm: Cell<u32>,
    /// The scaling for which those hold, and the one `native` was measured at.
    used_dpi: Cell<u32>,
    native_dpi: Cell<u32>,
    /// The pointer whose right button went down on an empty part.
    right: Cell<Option<u32>>,
    /// When the last such click ended.
    clicked: Cell<Option<u64>>,
    /// The bar's size or place is ours just now.
    touched: Cell<bool>,
    /// Where Windows wants the XAML windows inside the bar, for those that were moved.
    bridges: RefCell<HashMap<usize, Rect>>,
    /// Set while this library moves one of them.
    fitting: Cell<bool>,
    /// The scout was asked to look, and has not answered.
    looking: Cell<bool>,
    /// Set by a test: the next time the elements are dressed counts as failed.
    spoil: Cell<bool>,
    /// The window that gets the island's pointer input, and our hook on this thread.
    input: Cell<usize>,
    queue: Cell<HHOOK>,
    /// How often the elements were looked for without finding them.
    misses: Cell<u32>,
    /// There are elements to search, and when the search among them was given up.
    had: Cell<bool>,
    gave_up: Cell<u64>,
    /// The contents did not follow a size of ours, so it stays Windows' own until another is
    /// asked for.
    unfit: Cell<bool>,
}

pub fn class_of(w: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(w, buf.as_mut_ptr(), 128) }.max(0) as usize;
    String::from_utf16_lossy(&buf[..n])
}

fn rect_of(w: HWND) -> Rect {
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe { GetWindowRect(w, &mut r) };
    Rect::new(r.left, r.top, r.right, r.bottom)
}

fn client_size(w: HWND) -> (i32, i32) {
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe { GetClientRect(w, &mut r) };
    (r.right, r.bottom)
}

fn xy(lp: LPARAM) -> (i32, i32) {
    ((lp & 0xffff) as i16 as i32, ((lp >> 16) & 0xffff) as i16 as i32)
}

/// Whether the message being handled was sent by another thread, as Ace Rig's moves are. A
/// move the taskbar makes while it answers such a message is still its own.
fn from_outside() -> bool {
    crate::INSIDE.load(SeqCst) <= 1 && unsafe { InSendMessageEx(std::ptr::null()) } & ISMEX_SEND != 0
}

impl Bar {
    /// Checks that the taskbar is one that can be worked on. Changes nothing.
    pub fn new(tray: HWND, block: &Block, config: Config) -> Result<Bar, String> {
        let b = Bar {
            tray,
            pretend: (!block.live()).then(|| block.screen()),
            hooked: RefCell::default(),
            config: Cell::new(config),
            native: Cell::new(rect_of(tray)),
            exact: Cell::default(),
            exact_seen: Cell::default(),
            drag: Cell::default(),
            leaving: Cell::new(false),
            fight: Cell::default(),
            xaml: RefCell::default(),
            can_dock: Cell::default(),
            can_size: Cell::default(),
            plain: Cell::default(),
            shown: Cell::default(),
            shaping: Cell::default(),
            first: RefCell::default(),
            shaped: Cell::default(),
            set: RefCell::default(),
            cutting: Cell::default(),
            tug: Cell::default(),
            asked_out: Cell::default(),
            shown_for_it: Cell::default(),
            without: Cell::default(),
            tired: Cell::default(),
            used: RefCell::default(),
            calm: Cell::default(),
            used_dpi: Cell::default(),
            native_dpi: Cell::default(),
            right: Cell::default(),
            clicked: Cell::default(),
            touched: Cell::default(),
            bridges: RefCell::default(),
            fitting: Cell::default(),
            looking: Cell::default(),
            spoil: Cell::default(),
            misses: Cell::default(),
            had: Cell::default(),
            gave_up: Cell::default(),
            unfit: Cell::default(),
            input: Cell::default(),
            queue: Cell::new(std::ptr::null_mut()),
        };
        let (at, screen, dpi) = (b.native.get(), b.screen(), b.dpi());
        let edge = geom::edge_of(at, screen).ok_or("The taskbar is not along a screen edge.")?;
        let thick = geom::thickness_of(at, edge);
        if !(geom::scale(20, dpi)..=geom::scale(120, dpi)).contains(&thick) {
            return Err(format!("The taskbar has an unexpected size ({thick} px)."));
        }
        // It may be hidden just now. What is remembered is its place when it shows.
        b.native.set(geom::docked(at, screen, edge));
        b.native_dpi.set(dpi);
        block.native.store(geom::unscale(thick, dpi), Relaxed);
        b.clip();
        Ok(b)
    }

    /// Everything has been put back. For the worker, which may read it a moment late.
    pub fn leaving(&self) -> bool {
        self.asked_out.get() > 0
    }

    /// May be called from the worker as well.
    pub fn screen(&self) -> Rect {
        if let Some(r) = self.pretend {
            return r;
        }
        unsafe {
            let m = MonitorFromWindow(self.tray, MONITOR_DEFAULTTOPRIMARY);
            let mut i: MONITORINFO = std::mem::zeroed();
            i.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            GetMonitorInfoW(m, &mut i);
            let r = i.rcMonitor;
            Rect::new(r.left, r.top, r.right, r.bottom)
        }
    }

    fn dpi(&self) -> u32 {
        if self.pretend.is_some() {
            return taskbar_hook::sizes::stand_in_dpi(self.tray as usize);
        }
        unsafe { GetDpiForWindow(self.tray) }.max(96)
    }

    /// Hooks the windows and applies the settings.
    pub fn begin(&self, c: &Core) {
        self.hook(self.tray, Kind::Tray);
        self.find_children();
        self.queue.set(unsafe { SetWindowsHookExW(WH_GETMESSAGE, Some(queue_hook), std::ptr::null_mut(), GetCurrentThreadId()) });
        self.allow_size(c, self.plain.get());
        self.apply(c);
    }

    fn allow_size(&self, c: &Core, on: bool) {
        self.can_size.set(on);
        if on {
            c.block.caps.fetch_or(proto::CAP_THICKNESS, AcqRel);
        } else {
            c.block.caps.fetch_and(!proto::CAP_THICKNESS, AcqRel);
        }
    }

    pub fn old_proc(&self, w: HWND) -> Option<isize> {
        self.hooked.borrow().iter().find(|h| h.window == w as usize).map(|h| h.old)
    }

    fn kind(&self, w: HWND) -> Option<Kind> {
        self.hooked.borrow().iter().find(|h| h.window == w as usize).map(|h| h.kind)
    }

    fn hook(&self, w: HWND, kind: Kind) {
        if self.kind(w).is_some() || self.hooked.borrow().len() >= 16 {
            return;
        }
        unsafe {
            let old = GetWindowLongPtrW(w, GWLP_WNDPROC);
            if old == 0 {
                return;
            }
            // Listed first: the new procedure needs it from its first call.
            self.hooked.borrow_mut().push(Hooked { window: w as usize, old, kind });
            if SetWindowLongPtrW(w, GWLP_WNDPROC, window_proc as *const () as isize) == 0 {
                self.hooked.borrow_mut().retain(|h| h.window != w as usize);
            }
        }
    }

    /// Finds the XAML windows. Explorer may make them again, so this is repeated.
    fn find_children(&self) {
        unsafe extern "system" fn each(w: HWND, out: LPARAM) -> BOOL {
            (*(out as *mut Vec<HWND>)).push(w);
            1
        }
        let mut all: Vec<HWND> = Vec::new();
        unsafe { EnumChildWindows(self.tray, Some(each), &mut all as *mut Vec<HWND> as LPARAM) };
        let thread = |w: HWND| unsafe { GetWindowThreadProcessId(w, std::ptr::null_mut()) };
        let mine = thread(self.tray);
        for w in all.into_iter().filter(|&w| thread(w) == mine) {
            let class = class_of(w);
            if BRIDGES.contains(&class.as_str()) && unsafe { GetParent(w) } == self.tray {
                self.plain.set(class == PLAIN);
                self.hook(w, Kind::Bridge);
            } else if class == INPUT {
                self.input.set(w as usize);
            }
        }
    }

    /// Gives every window its own procedure back. False when someone else has hooked one
    /// after us: taking ours out from under them would leave them calling freed code.
    fn unhook(&self) -> bool {
        let ours = window_proc as *const () as isize;
        let all: Vec<(usize, isize)> = self.hooked.borrow().iter().map(|h| (h.window, h.old)).collect();
        for (window, old) in all {
            let w = window as HWND;
            let done = unsafe { IsWindow(w) == 0 || (GetWindowLongPtrW(w, GWLP_WNDPROC) == ours && SetWindowLongPtrW(w, GWLP_WNDPROC, old) != 0) };
            if done {
                self.hooked.borrow_mut().retain(|h| h.window != window);
            }
        }
        self.hooked.borrow().is_empty()
    }

    fn edge(&self) -> Edge {
        geom::edge_of(self.native.get(), self.screen()).unwrap_or(Edge::Bottom)
    }

    fn native_thickness(&self) -> i32 {
        geom::thickness_of(self.native.get(), self.edge())
    }

    fn changed(&self) -> bool {
        !self.leaving.get() && ((self.config.get().thickness != 0 && self.can_size.get()) || self.docked())
    }

    fn docked(&self) -> bool {
        self.config.get().dock && self.can_dock.get()
    }

    /// The dock's distance from the edge, in real pixels.
    fn gap(&self) -> i32 {
        if self.docked() {
            geom::scale(self.config.get().gap, self.dpi())
        } else {
            0
        }
    }

    fn thickness(&self) -> i32 {
        let (own, set, dpi) = (self.native_thickness(), self.config.get().thickness, self.dpi());
        if !self.changed() {
            return own;
        }
        let bar = if set == 0 || !self.can_size.get() { own } else { geom::limit(geom::scale(set, dpi), self.screen(), self.edge(), dpi) };
        // A dock's window reaches to the screen's edge; the gap is a part that does not show.
        bar + self.gap()
    }

    /// Where the bar goes when Windows wants it at `wanted`.
    fn target(&self, wanted: Rect) -> Rect {
        let screen = self.screen();
        match geom::edge_of(wanted, screen) {
            Some(edge) => geom::place(wanted, screen, edge, self.thickness()),
            None => wanted,
        }
    }

    /// Puts the bar where the settings say, sliding it neither in nor out. With `rescue` one
    /// that Ace Rig had slid out comes back in. A bar that is not ours to move stays alone.
    fn place(&self, rescue: bool) {
        let (now, screen, edge) = (rect_of(self.tray), self.screen(), self.edge());
        let away = geom::slid_away(now, screen, edge);
        // Windows' own auto-hide leaves a sliver, and is right to.
        let hidden = unsafe { IsWindowVisible(self.tray) } == 0;
        let rescue = rescue && away && (hidden || !geom::tucked(now, screen, edge));
        self.remember_ours();
        if !self.changed() && !self.touched.get() && !rescue {
            self.fit_children();
            return self.dress();
        }
        let mut from = self.native.get();
        if away && !rescue {
            // Hidden: change its size only, and take its place along the edge from Windows.
            let n = from;
            from = if edge.vertical() { Rect { t: n.t, b: n.b, ..now } } else { Rect { l: n.l, r: n.r, ..now } };
        }
        let to = self.target(from);
        if to != now {
            self.put(to, 0);
        }
        self.touched.set(self.changed());
        self.fit_children();
        self.dress();
    }

    fn put(&self, to: Rect, more: u32) {
        self.exact_seen.set(false);
        self.exact.set(Some(to));
        unsafe { SetWindowPos(self.tray, std::ptr::null_mut(), to.l, to.t, to.w(), to.h(), SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | more) };
        self.exact.set(None);
    }

    /// Explorer got its idea of the size from a window that changed in view. So the window
    /// changes in view once more, and ends at Windows' own size. The second time as if the
    /// user had dragged the edge, the third time with a word that its settings have changed.
    fn lesson(&self, kind: u32) {
        let own = geom::docked(self.native.get(), self.screen(), self.edge());
        if unsafe { IsWindowVisible(self.tray) } == 0 {
            self.shown_for_it.set(true);
        }
        let send = |m: u32, lp: LPARAM| unsafe { SendMessageW(self.tray, m, 0, lp) };
        if kind == 2 {
            send(WM_ENTERSIZEMOVE, 0);
        }
        self.put(geom::place(own, self.screen(), self.edge(), self.native_thickness() + 1), SWP_SHOWWINDOW);
        self.put(own, 0);
        match kind {
            2 => drop(send(WM_EXITSIZEMOVE, 0)),
            3 => drop(send(WM_SETTINGCHANGE, proto::wide("TraySettings").as_ptr() as LPARAM)),
            _ => {}
        }
        self.fit_children();
        // Explorer may have cut it for the size in between.
        self.shaping.set(true);
        self.dress();
    }

    /// Explorer reads its own size from the window, now or when it next shows it.
    fn remember_ours(&self) {
        self.same_scaling();
        if self.changed() {
            let ours = self.thickness();
            if ours != self.native_thickness() {
                self.used.borrow_mut().insert(ours);
            }
            self.tired.set(false);
            if let Some(c) = crate::core() {
                c.work.ours.store(if ours == self.native_thickness() { 0 } else { ours }, SeqCst);
            }
            // Not while Windows' own is still the one of another scaling.
            if let Some(c) = crate::core().filter(|_| self.native_dpi.get() == self.dpi()) {
                let own = self.native_thickness();
                if (c.block.own_px.load(Acquire), c.block.our_px.load(Acquire), c.block.px_dpi.load(Acquire)) != (own, ours, self.dpi()) {
                    c.block.px_dpi.store(0, SeqCst);
                    c.block.own_px.store(own, SeqCst);
                    c.block.our_px.store(ours, SeqCst);
                    c.block.px_dpi.store(self.dpi(), SeqCst);
                }
            }
        }
    }

    /// At another scaling the same number of pixels may well be Windows' own, and everything
    /// remembered is as much larger or smaller.
    fn same_scaling(&self) {
        let dpi = self.dpi();
        let was = self.used_dpi.replace(dpi);
        if was == dpi || was == 0 {
            return;
        }
        if self.native_dpi.replace(dpi) != dpi {
            let (native, edge) = (self.native.get(), self.edge());
            let own = geom::rescale(geom::thickness_of(native, edge), was, dpi);
            self.native.set(geom::docked(geom::place(native, self.screen(), edge, own), self.screen(), edge));
        }
        let mut used = self.used.borrow_mut();
        *used = used.iter().map(|px| geom::rescale(*px, was, dpi)).collect();
        if self.changed() {
            used.insert(self.thickness());
        }
        if let Some(c) = crate::core() {
            let ours = c.work.ours.load(SeqCst);
            c.work.ours.store(geom::rescale(ours, was, dpi), SeqCst);
        }
    }

    /// Whether this thickness is one Explorer got from us, not one of its own.
    fn is_ours(&self, thick: i32) -> bool {
        self.same_scaling();
        thick != self.native_thickness() && self.used.borrow().contains(&thick)
    }

    /// Once the bar has been in view for a while, Explorer has seen the size it has now, and an
    /// earlier one means nothing any more.
    fn forget_ours(&self) {
        let right = self.in_view() && geom::thickness_of(rect_of(self.tray), self.edge()) == self.thickness();
        self.calm.set(if right { self.calm.get() + 1 } else { 0 });
        // Only a size of ours. That Explorer is back at its own has to be seen.
        if self.calm.get() == 12 && self.changed() {
            self.used.borrow_mut().clear();
            self.remember_ours();
        }
        let without = !self.changed() && self.drag.get().is_none() && !self.used.borrow().is_empty();
        self.without.set(if without { self.without.get() + 1 } else { 0 });
        if self.without.get() >= 2 && !self.tired.get() {
            if let Some(c) = crate::core() {
                c.work.unlearned.store(true, SeqCst);
                self.without.set(0);
            }
        }
    }

    fn apply(&self, c: &Core) {
        if self.leaving.get() || self.drag.get().is_some() {
            return;
        }
        if let Some(new) = c.block.read_config() {
            let was = self.config.replace(new);
            if (was.thickness, was.dock, was.gap) != (new.thickness, new.dock, new.gap) && self.unfit.replace(false) {
                if let Some(caps) = self.xaml.try_borrow().ok().and_then(|x| Some(x.as_ref()?.caps())) {
                    self.allow(c, caps);
                }
            }
        }
        self.look_inside(c);
        self.place(false);
        if self.changed() && geom::thickness_of(rect_of(self.tray), self.edge()) != self.thickness() {
            self.undone(c);
        }
        self.publish(c);
    }

    /// Whether anything asked for needs the taskbar's XAML.
    fn wants_xaml(&self) -> bool {
        let c = self.config.get();
        c.thickness != 0 || c.menu || c.align < 3 || c.dock || c.magnify > 100 || c.opacity.is_some()
    }

    /// Takes in what the worker found, and asks it to look when there is a need.
    fn look_inside(&self, c: &Core) {
        let old = match self.xaml.try_borrow_mut() {
            Ok(mut x) if x.as_ref().is_some_and(|x| !x.alive()) => x.take(),
            Ok(_) => None,
            Err(_) => return, // Called from underneath our own work on the elements.
        };
        if let Some(mut old) = old {
            // Explorer has made its elements again, but perhaps not all of them, or has only
            // taken them away for a moment. What we did to them must not pass for its own.
            guarded(|| old.restore());
            self.shown.set(None);
            self.misses.set(0);
        }
        if self.misses.get() >= TRIES && self.had.get() && unsafe { GetTickCount64() } - self.gave_up.get() > 30_000 {
            self.misses.set(TRIES - 1); // They may have come, or come back.
        }
        let list = c.take_found();
        let missed = list.is_some();
        if missed {
            self.looking.set(false);
        }
        // With the elements at hand, a late answer has nothing to add.
        if let Some(list) = list.filter(|_| self.xaml.borrow().is_none()) {
            // Without a connection there is little point in asking many times.
            let step = if list.is_err() { TRIES / 3 } else { 1 };
            if list.is_ok() {
                self.had.set(true);
            }
            match list.and_then(|l| Xaml::find(&l, self.pretend.is_some())) {
                Ok(x) => {
                    self.allow(c, x.caps());
                    self.xaml.replace(Some(x));
                    self.misses.set(0);
                }
                // Tried a few more times: Explorer may still be building its taskbar.
                Err(why) => {
                    c.block.remark(&why);
                    self.misses.set(self.misses.get() + step);
                    if self.misses.get() >= TRIES {
                        // Half a change is worse than none: what is inside would stay as it is.
                        self.allow_size(c, self.plain.get());
                        self.can_dock.set(false);
                        self.gave_up.set(unsafe { GetTickCount64() });
                        c.block.caps.fetch_or(proto::CAP_KNOWN, AcqRel);
                    }
                }
            }
        }
        // After a miss the next look waits for the next tick.
        if self.xaml.borrow().is_none() && self.wants_xaml() && !missed && !self.looking.get() && self.misses.get() < TRIES {
            self.looking.set(true);
            c.look();
        }
    }

    /// Takes in what can be done with the elements that were found.
    fn allow(&self, c: &Core, caps: u32) {
        let caps = if self.unfit.get() { caps & !proto::CAP_DOCK } else { caps };
        self.can_dock.set(caps & proto::CAP_DOCK != 0);
        if caps & proto::CAP_DOCK == 0 {
            c.block.caps.fetch_and(!proto::CAP_DOCK, AcqRel);
        }
        self.allow_size(c, !self.unfit.get());
        c.block.caps.fetch_or(caps | proto::CAP_KNOWN, AcqRel);
    }

    /// What is inside does not follow. A bar whose contents do not fill it is worse than one
    /// of Windows' own size.
    fn withdraw(&self, c: &Core) {
        self.unfit.set(true);
        self.shown.set(None);
        self.allow(c, c.block.caps.load(Acquire) & !proto::CAP_THICKNESS);
        // The bar is put back from its own message: this may be in the middle of moving it.
        unsafe { PostMessageW(self.tray, c.messages.apply, 0, 0) };
    }

    /// Applies the settings to what is inside the bar, and to the window's shape.
    fn dress(&self) {
        if !self.leaving.get() {
            self.dress_inside();
        }
        self.clip();
    }

    fn dress_inside(&self) {
        let around = self.around(client_size(self.tray));
        let Ok(mut x) = self.xaml.try_borrow_mut() else { return };
        let Some(x) = x.as_mut() else {
            // A dock's shape without knowing where its icons are would hide some.
            return self.shown.set(None);
        };
        let mut config = self.config.get();
        config.dock &= self.can_dock.get();
        let shown = if self.spoil.take() { Err(windows_core::Error::empty()) } else { x.apply(&config, around) };
        // Without knowing where the icons are, a part of the window that is cut away could be
        // the one that holds them. So all of it shows.
        self.shown.set(shown.unwrap_or(None));
        if let (Some(why), Some(c)) = (x.complaint(), crate::core()) {
            c.block.remark(&why.what);
            if why.hopeless && self.changed() {
                self.withdraw(c);
            }
        }
    }

    /// All of the bar is on the screen, as far as it goes: neither hidden nor sliding.
    fn in_view(&self) -> bool {
        unsafe { IsWindowVisible(self.tray) != 0 && !geom::slid_away(rect_of(self.tray), self.screen(), self.edge()) }
    }

    fn around(&self, size: (i32, i32)) -> Around {
        let r = rect_of(self.tray);
        Around { edge: self.edge(), size, dpi: self.dpi(), resized: self.changed(), own: self.native_thickness(), at: (r.l, r.t), shown: self.in_view() }
    }

    /// Keeps the window's shape right. Explorer cuts its taskbar to the thickness it believes
    /// in, and does so again now and then, so a bar of another size would lose a part. While
    /// the size is ours the shape shows all of the bar, or the dock; afterwards it is what
    /// Windows had, or all of the bar where that does not fit any more.
    fn clip(&self) {
        let r = rect_of(self.tray);
        let size = (r.w(), r.h());
        if size.0 <= 0 || size.1 <= 0 {
            return;
        }
        let now = Shape::of(self.tray);
        let changed = self.changed();
        if !changed && !self.shaping.get() {
            // Not ours. Only remember it.
            if !self.leaving.get() {
                self.shaped.set(now.is_some());
                let fits = now.as_ref().is_none_or(|s| s.covers(size));
                self.first.replace(fits.then_some((now, size)));
            }
            return;
        }
        let began = !self.shaping.replace(true);
        // Explorer cuts its bar anew whenever it moves, as in every step of a slide. Only what
        // it does to a bar that stays where it is can go on for ever.
        if self.set.borrow().1 != r {
            self.tug.set((0, 0));
        }
        let foreign = began || !alike(&now, &self.set.borrow().0);
        if foreign {
            self.shaped.set(now.is_some());
            if !began && self.set.borrow().1 == r {
                self.tugged();
            }
        }
        let show_all = |now: Option<Shape>| if now.as_ref().is_none_or(|s| s.covers(size)) { now } else { Some(Shape::whole(size)) };
        if changed {
            let want = match self.shown.get().filter(|_| self.docked()) {
                Some(p) => Some(Shape::round(p)),
                None if self.shaped.get() || now.is_some() => Some(Shape::whole(size)),
                None => None,
            };
            return self.cut(want, r);
        }
        let first = self.first.borrow_mut().take();
        let want = match &first {
            Some((s, was)) if *was == size && (s.is_some() || !self.shaped.get()) => first.as_ref().and_then(|f| f.0.as_ref()).map(Shape::copy),
            // One of ours may reach further than the bar does now.
            _ if self.shaped.get() => show_all(now.filter(|_| foreign)).or_else(|| Some(Shape::whole(size))),
            _ => None,
        };
        self.first.replace(first);
        self.cut(want, r);
        // Its size may come only a moment later.
        if !self.leaving.get() && geom::thickness_of(r, self.edge()) == self.native_thickness() {
            self.shaping.set(false);
        }
    }

    /// Gives the window a shape, unless it has it. None shows all of it.
    fn cut(&self, want: Option<Shape>, at: Rect) {
        if !alike(&want, &Shape::of(self.tray)) {
            // Windows owns the shape afterwards, unless it was refused. Explorer is not told:
            // it would set its own again at once.
            let given = want.as_ref().map(Shape::copy);
            self.cutting.set(true);
            let done = unsafe { SetWindowRgn(self.tray, given.as_ref().map_or(std::ptr::null_mut(), |s| s.0), 1) } != 0;
            self.cutting.set(false);
            if done {
                std::mem::forget(given);
            }
        }
        self.set.replace((want, at));
    }

    /// Explorer has set its own shape again although nothing had moved.
    fn tugged(&self) {
        let now = unsafe { GetTickCount64() };
        let (since, n) = self.tug.get();
        let (since, n) = if now - since > 4000 { (now, 1) } else { (since, n + 1) };
        self.tug.set((since, n));
        if let Some(c) = crate::core().filter(|_| n == 60) {
            c.fault("Windows keeps cutting the taskbar back to its own shape.");
        }
    }

    /// Whether a right-click here belongs to Ace Rig (screen pixels).
    fn ours_to_answer(&self, x: i32, y: i32) -> bool {
        if !self.config.get().menu || self.leaving.get() {
            return false;
        }
        let shift = unsafe { GetKeyState(VK_SHIFT as i32) < 0 || (self.pretend.is_none() && GetAsyncKeyState(VK_SHIFT as i32) < 0) };
        let at = rect_of(self.tray);
        !shift && self.xaml.try_borrow().is_ok_and(|b| b.as_ref().is_some_and(|i| i.is_empty(x - at.l, y - at.t, self.dpi())))
    }

    /// Follows the right button. True when it was an empty part and so ours.
    fn right_button(&self, c: &Core, id: u32, down: bool, x: i32, y: i32) -> bool {
        if down {
            self.clicked.set(None);
            let ours = self.ours_to_answer(x, y);
            self.right.set(ours.then_some(id));
            return ours;
        }
        if self.right.get() != Some(id) {
            return false;
        }
        self.right.set(None);
        self.clicked.set(Some(unsafe { GetTickCount64() }));
        // Lets Ace Rig's menu come to the front; the click went to this process.
        unsafe { AllowSetForegroundWindow(c.block.owner_pid()) };
        c.block.send(proto::EV_MENU, x as u32, y as u32);
        true
    }

    /// Looks at a pointer or mouse message (screen pixels). True for an ordinary mouse message
    /// that the taskbar is not to see. Pointer messages always go on: InputHost keeps count.
    fn pointing(&self, c: &Core, m: u32, wp: WPARAM, x: i32, y: i32) -> bool {
        let (id, flags) = (wp as u32 & 0xffff, (wp >> 16) as u32);
        match m {
            WM_POINTERDOWN if flags & POINTER_MESSAGE_FLAG_SECONDBUTTON != 0 => {
                self.right_button(c, id, true, x, y);
            }
            WM_POINTERUP => {
                self.right_button(c, id, false, x, y);
            }
            WM_RBUTTONDOWN | WM_NCRBUTTONDOWN => return self.right_button(c, MOUSE, true, x, y) && self.config.get().claim,
            WM_RBUTTONUP | WM_NCRBUTTONUP => return self.right_button(c, MOUSE, false, x, y) && self.config.get().claim,
            WM_POINTERUPDATE => self.pointer(Some((x, y))),
            WM_MOUSEMOVE => self.pointer(Some((x, y))),
            WM_POINTERCAPTURECHANGED => self.right.set(None),
            WM_POINTERLEAVE | WM_MOUSELEAVE => self.pointer(None),
            _ => {}
        }
        false
    }

    /// A message this thread is about to handle. It is only looked at.
    pub fn queued(&self, c: &Core, m: &MSG) {
        if m.hwnd as usize != self.input.get() || m.hwnd.is_null() || self.leaving.get() {
            return;
        }
        let what = m.message.wrapping_sub(if self.pretend.is_some() { proto::STAND_IN_POINTER } else { 0 });
        let pointer = matches!(what, WM_POINTERDOWN | WM_POINTERUP | WM_POINTERUPDATE | WM_POINTERLEAVE | WM_POINTERCAPTURECHANGED);
        let (x, y) = xy(m.lParam);
        if pointer {
            self.pointing(c, what, m.wParam, x, y);
        }
    }

    /// Icons grow under the pointer. None when it has left.
    fn pointer(&self, at: Option<(i32, i32)>) {
        if self.config.get().magnify <= 100 || self.leaving.get() {
            return;
        }
        let r = rect_of(self.tray);
        let around = self.around((r.w(), r.h()));
        let at = at.map(|(x, y)| (x - r.l, y - r.t));
        let go = self.xaml.try_borrow_mut().is_ok_and(|mut b| b.as_mut().is_some_and(|x| x.point(at, around)));
        if go {
            unsafe { SetTimer(self.tray, TIMER, 15, None) };
        }
    }

    /// In case Windows did not say that the pointer left.
    fn pointer_gone(&self) {
        let mut p = POINT { x: 0, y: 0 };
        if self.pretend.is_none() && unsafe { GetCursorPos(&mut p) } != 0 && !geom::inside(p.x, p.y, rect_of(self.tray)) {
            self.pointer(None);
        }
    }

    fn grow_step(&self) {
        let more = self.xaml.try_borrow_mut().is_ok_and(|mut b| b.as_mut().is_some_and(|x| x.step()));
        if !more {
            unsafe { KillTimer(self.tray, TIMER) };
        }
        self.dress();
    }

    /// Where a window is inside the bar.
    fn inside_bar(&self, w: HWND) -> Rect {
        let at = rect_of(w);
        let mut p = POINT { x: at.l, y: at.t };
        unsafe { ScreenToClient(self.tray, &mut p) };
        Rect::new(p.x, p.y, p.x + at.w(), p.y + at.h())
    }

    /// The XAML must fill a bar whose size is ours. Otherwise it goes back to where it was.
    fn fit_children(&self) {
        let all: Vec<usize> = self.hooked.borrow().iter().filter(|h| h.kind == Kind::Bridge).map(|h| h.window).collect();
        for w in all {
            let now = self.inside_bar(w as HWND);
            let to = if self.changed() {
                let (cx, cy) = client_size(self.tray);
                Rect::new(0, 0, cx, cy)
            } else {
                let Some(own) = self.bridges.borrow_mut().remove(&w) else { continue };
                own
            };
            if now == to {
                continue;
            }
            if self.changed() {
                self.bridges.borrow_mut().entry(w).or_insert(now);
            }
            self.fitting.set(true);
            unsafe { SetWindowPos(w as HWND, std::ptr::null_mut(), to.l, to.t, to.w(), to.h(), SWP_NOZORDER | SWP_NOACTIVATE) };
            self.fitting.set(false);
        }
    }

    /// Explorer moves its XAML window. While the bar's size is ours the window fills the bar,
    /// and where Explorer wanted it is kept for later.
    fn bridge_moving(&self, w: HWND, p: &mut WINDOWPOS) {
        if self.fitting.get() || p.flags & (SWP_NOMOVE | SWP_NOSIZE) == SWP_NOMOVE | SWP_NOSIZE {
            return;
        }
        let mut all = self.bridges.borrow_mut();
        if !self.changed() {
            // It is where Explorer wants it now, so nothing is left to put back.
            all.remove(&(w as usize));
            return;
        }
        let mut own = all.get(&(w as usize)).copied().unwrap_or_else(|| self.inside_bar(w));
        if p.flags & SWP_NOMOVE == 0 {
            own = Rect::new(p.x, p.y, p.x + own.w(), p.y + own.h());
        }
        if p.flags & SWP_NOSIZE == 0 {
            (own.r, own.b) = (own.l + p.cx, own.t + p.cy);
        }
        all.insert(w as usize, own);
        (p.x, p.y) = (0, 0);
        (p.cx, p.cy) = client_size(self.tray);
        p.flags &= !(SWP_NOMOVE | SWP_NOSIZE);
    }

    /// Tells the worker what space to keep. Not while dragging: windows would jump along.
    fn publish(&self, c: &Core) {
        if self.drag.get().is_some() || self.leaving.get() {
            return;
        }
        let edge = self.edge();
        if c.work.publish(edge, self.thickness(), self.native_thickness(), self.in_view()) {
            c.nudge();
        }
    }

    fn in_grip(&self, x: i32, y: i32) -> Option<Edge> {
        if !self.config.get().drag || self.leaving.get() || !self.can_size.get() {
            return None;
        }
        let (at, screen, edge) = (rect_of(self.tray), self.screen(), self.edge());
        let grip = geom::grip(at, edge, geom::scale(GRIP, self.dpi()));
        (!geom::slid_away(at, screen, edge) && geom::inside(x, y, grip)).then_some(edge)
    }

    /// What Windows calls the inner edge.
    fn grip_code(edge: Edge) -> u32 {
        match edge {
            Edge::Left => HTRIGHT,
            Edge::Right => HTLEFT,
            Edge::Top => HTBOTTOM,
            Edge::Bottom => HTTOP,
        }
    }

    fn drag_to(&self, x: i32, y: i32) {
        let Some(d) = self.drag.get() else { return };
        let (screen, dpi) = (self.screen(), self.dpi());
        let px = geom::limit(geom::dragged(x, y, screen, d.edge, self.gap(), d.grab), screen, d.edge, dpi);
        let mut cfg = self.config.get();
        cfg.thickness = geom::unscale(px, dpi).clamp(geom::MIN_THICKNESS, geom::MAX_THICKNESS);
        if cfg != self.config.get() {
            self.config.set(cfg);
            self.place(false);
        }
    }

    fn drag_end(&self, c: &Core, keep: bool) {
        let Some(d) = self.drag.take() else { return };
        unsafe {
            if GetCapture() == self.tray {
                ReleaseCapture();
            }
        }
        let mut cfg = self.config.get();
        if !keep {
            cfg.thickness = d.was;
            self.config.set(cfg);
            self.place(false);
        } else if cfg.thickness != d.was {
            // Kept in the block as well, so that a later look at it does not undo the drag.
            c.block.write_config(cfg);
            c.block.send(proto::EV_RESIZED, cfg.thickness, 0);
        }
        if self.unfit.get() {
            // The size was withdrawn on the way, which could not be done then.
            unsafe { PostMessageW(self.tray, c.messages.apply, 0, 0) };
        }
        self.publish(c);
    }

    /// Counts how often Explorer undid the size. Giving up beats an endless tug of war.
    fn undone(&self, c: &Core) {
        let now = unsafe { GetTickCount64() };
        let (since, n) = self.fight.get();
        let (since, n) = if now - since > 4000 { (now, 1) } else { (since, n + 1) };
        self.fight.set((since, n));
        if n > 12 {
            c.fault("Windows keeps putting the taskbar back to its own size.");
        } else {
            unsafe { PostMessageW(self.tray, c.messages.apply, 0, 0) };
        }
    }

    /// Before the window's own procedure. Some(answer) keeps the message from it.
    pub fn before(&self, c: &Core, w: HWND, m: u32, wp: WPARAM, lp: LPARAM, b: &mut Before) -> Option<LRESULT> {
        let kind = self.kind(w)?;
        if self.cutting.get() && kind == Kind::Tray && matches!(m, WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED) {
            return Some(0);
        }
        if m == WM_NCHITTEST {
            let (x, y) = xy(lp);
            let edge = self.in_grip(x, y)?;
            // The XAML windows let the pointer through to the taskbar window itself.
            return Some(if kind == Kind::Tray { Self::grip_code(edge) as LRESULT } else { HTTRANSPARENT as LRESULT });
        }
        let (x, y) = xy(lp);
        let mut p = POINT { x, y };
        if matches!(m, WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MOUSEMOVE) {
            unsafe { ClientToScreen(w, &mut p) };
        }
        if self.drag.get().is_none() && self.pointing(c, m, wp, p.x, p.y) {
            return Some(0);
        }
        if kind != Kind::Tray {
            return None;
        }
        if m == WM_TIMER && wp == TIMER {
            self.grow_step();
            return Some(0);
        }
        if m == c.messages.apply {
            self.apply(c);
            return Some(0);
        }
        if m == c.messages.tick {
            if self.pretend.is_some() {
                assert!(wp != 0xDEAD, "asked for by a test");
                crate::xaml::SABOTAGE.fetch_or(wp == 0xDEAC, SeqCst);
                self.spoil.set(wp == 0xDEAB);
            }
            c.block.beat.fetch_add(1, AcqRel);
            if !self.leaving.get() {
                self.remember_ours();
                self.forget_ours();
                self.find_children();
                if self.drag.get().is_none() {
                    let could = self.can_size.get();
                    self.look_inside(c);
                    if could != self.can_size.get() {
                        self.place(false);
                    } else {
                        self.dress();
                    }
                }
                self.pointer_gone();
                self.publish(c);
            }
            return Some(1);
        }
        if m == c.messages.detach {
            self.detach(c, wp == LET_GO);
            return Some(1);
        }
        if m == c.messages.teach {
            if wp == TIRED {
                self.tired.set(true);
            } else if wp != LEARNED {
                self.lesson(wp as u32);
                return Some(1);
            } else if !self.changed() {
                self.used.borrow_mut().clear();
                c.work.ours.store(0, SeqCst);
                self.hide_again();
            }
            return Some(1);
        }
        match m {
            WM_WINDOWPOSCHANGING => {
                let p = unsafe { &*(lp as *const WINDOWPOS) };
                b.asked = Some(Asked { x: p.x, y: p.y, cx: p.cx, cy: p.cy, flags: p.flags });
            }
            WM_SETCURSOR => {
                let edge = self.edge();
                if w == wp as HWND && self.config.get().drag && lp as u32 & 0xffff == Self::grip_code(edge) {
                    let shape = if edge.vertical() { IDC_SIZEWE } else { IDC_SIZENS };
                    unsafe { SetCursor(LoadCursorW(std::ptr::null_mut(), shape)) };
                    return Some(1);
                }
            }
            WM_NCLBUTTONDOWN => {
                let (x, y) = xy(lp);
                let edge = self.in_grip(x, y)?;
                let grab = self.thickness() - geom::dragged(x, y, self.screen(), edge, 0, 0);
                self.pointer(None);
                self.drag.set(Some(Drag { edge, grab, was: self.config.get().thickness }));
                unsafe { SetCapture(self.tray) };
                return Some(0);
            }
            WM_MOUSEMOVE | WM_LBUTTONUP if self.drag.get().is_some() => {
                let (x, y) = xy(lp);
                let mut p = POINT { x, y };
                unsafe { ClientToScreen(self.tray, &mut p) };
                if m == WM_LBUTTONUP {
                    self.drag_to(p.x, p.y);
                    self.drag_end(c, true);
                } else if wp & LEFT_BUTTON == 0 {
                    // The release went elsewhere: stay at the size it has.
                    self.drag_end(c, true);
                } else {
                    self.drag_to(p.x, p.y);
                }
                return Some(0);
            }
            WM_CAPTURECHANGED if lp as HWND != self.tray => self.drag_end(c, true),
            WM_CANCELMODE => self.drag_end(c, false),
            _ => {}
        }
        None
    }

    /// After the window's own procedure, which may have changed what `lp` points at.
    pub fn after(&self, c: &Core, w: HWND, m: u32, lp: LPARAM, b: &Before) {
        if m == WM_NCDESTROY {
            self.hooked.borrow_mut().retain(|h| h.window != w as usize);
            if w == self.tray {
                // The window's own procedure needs no putting back any more.
                self.leaving.set(true);
                unsafe { UnhookWindowsHookEx(self.queue.replace(std::ptr::null_mut())) };
                self.xaml.replace(None);
                tap::disconnect();
                c.clean.store(self.hooked.borrow().is_empty(), Release);
                c.leave();
            }
            return;
        }
        match (self.kind(w), m) {
            (Some(Kind::Tray), WM_WINDOWPOSCHANGING) => self.moving(c, unsafe { &mut *(lp as *mut WINDOWPOS) }, b.asked),
            (Some(Kind::Tray), WM_WINDOWPOSCHANGED) if self.exact.get().is_none() => {
                if self.changed() {
                    if geom::thickness_of(rect_of(self.tray), self.edge()) != self.thickness() {
                        self.undone(c);
                    }
                    self.fit_children();
                }
                self.dress();
                self.publish(c);
            }
            (Some(Kind::Tray), WM_SHOWWINDOW) => self.publish(c),
            (Some(Kind::Bridge), WM_WINDOWPOSCHANGING) => self.bridge_moving(w, unsafe { &mut *(lp as *mut WINDOWPOS) }),
            _ => {}
        }
    }

    /// Explorer asked for this thickness. Kept as it was asked, whatever becomes of it.
    fn heard(&self, c: &Core, thick: i32) {
        if self.is_ours(thick) {
            c.work.asked_ours.fetch_add(1, SeqCst);
        } else if thick == self.native_thickness() {
            c.work.asked_own.fetch_add(1, SeqCst);
        }
    }

    fn hide_again(&self) {
        if self.shown_for_it.take() {
            unsafe { ShowWindow(self.tray, SW_HIDE) };
        }
    }

    /// Decides where a move of the bar ends up.
    fn moving(&self, c: &Core, p: &mut WINDOWPOS, asked: Option<Asked>) {
        let put = |p: &mut WINDOWPOS, r: Rect| {
            (p.x, p.y, p.cx, p.cy) = (r.l, r.t, r.w(), r.h());
            p.flags &= !(SWP_NOMOVE | SWP_NOSIZE);
        };
        if let Some(r) = self.exact.get() {
            if self.exact_seen.replace(true) && p.flags & SWP_NOSIZE == 0 {
                self.heard(c, geom::thickness_of(Rect::new(0, 0, p.cx, p.cy), self.edge()));
            }
            return put(p, r);
        }
        let leaving = self.leaving.get();
        let now = rect_of(self.tray);
        let (screen, edge) = (self.screen(), self.edge());
        let hold = !leaving && c.block.hold.load(Acquire) == 1;
        let outside = from_outside();
        let size = (now.w(), now.h());
        if outside {
            // Ace Rig sliding the bar out or in: its size stays, so it goes through as it
            // is. The taskbar may have refused it; with `hold` on, what was asked counts.
            if let Some(a) = asked.filter(|a| hold && a.flags & SWP_NOMOVE == 0) {
                if a.flags & SWP_NOSIZE != 0 || (a.cx, a.cy) == size {
                    return put(p, Rect::new(a.x, a.y, a.x + size.0, a.y + size.1));
                }
            }
            if p.flags & SWP_NOSIZE != 0 || (p.cx, p.cy) == size {
                return;
            }
        }
        if p.flags & SWP_NOMOVE != 0 && p.flags & SWP_NOSIZE != 0 {
            return;
        }
        let own = self.native_thickness();
        let mut wanted = now;
        if p.flags & SWP_NOMOVE == 0 {
            (wanted.l, wanted.t) = (p.x, p.y);
        }
        let (cx, cy) = match (p.flags & SWP_NOSIZE == 0, edge.vertical()) {
            (true, _) => (p.cx, p.cy),
            // Explorer moves the bar as if it still had its own thickness.
            (false, true) => (own, size.1),
            (false, false) => (size.0, own),
        };
        (wanted.r, wanted.b) = (wanted.l + cx, wanted.t + cy);
        let Some(to_edge) = geom::edge_of(wanted, screen) else { return };
        let hidden = geom::slid_away(wanted, screen, to_edge);
        // A size that is ours is only Windows repeating what it once read from the window. It
        // does so even after the bar has gone back, above all when a hidden bar is shown.
        let ours = self.is_ours(geom::thickness_of(wanted, to_edge));
        if !outside && p.flags & SWP_NOSIZE == 0 {
            self.heard(c, geom::thickness_of(wanted, to_edge));
        }
        let as_own = if ours { geom::place(wanted, screen, to_edge, own) } else { wanted };
        if leaving {
            if ours {
                put(p, as_own);
            }
            return;
        }
        if !outside && hold && geom::slid_away(now, screen, edge) && !hidden {
            return put(p, now);
        }
        // Remember where Windows wants it, as that is what it goes back to.
        if !outside && !hidden && (!ours || to_edge != edge) {
            self.native.set(as_own);
            self.native_dpi.set(self.dpi());
        }
        if self.changed() {
            self.touched.set(true);
            put(p, self.target(wanted));
        } else if ours {
            put(p, as_own);
        }
    }

    /// Puts the taskbar back as Windows had it. Repeated until every hook is out, which waits
    /// for `let_go`.
    fn detach(&self, c: &Core, let_go: bool) {
        if self.xaml.try_borrow_mut().is_err() {
            // Called from underneath our own work on the elements. The worker asks again.
            return;
        }
        if !self.leaving.replace(true) {
            // Each step on its own: whatever goes wrong in one, the others still run. After
            // `leaving` nothing here is changed any more, so what they put back stays.
            guarded(|| {
                let queue = self.queue.replace(std::ptr::null_mut());
                if !queue.is_null() {
                    unsafe { UnhookWindowsHookEx(queue) };
                }
            });
            guarded(|| unsafe {
                KillTimer(self.tray, TIMER);
                if self.drag.take().is_some() && GetCapture() == self.tray {
                    ReleaseCapture();
                }
            });
            guarded(|| {
                if let Some(mut x) = self.xaml.take() {
                    x.restore();
                }
            });
            guarded(tap::disconnect);
            self.shown.set(None);
            let rescue = c.rescue.load(Acquire);
            guarded(|| self.place(rescue));
            guarded(|| unsafe {
                if rescue && IsWindowVisible(self.tray) == 0 {
                    ShowWindow(self.tray, SW_SHOWNA);
                }
            });
        } else if self.is_ours(geom::thickness_of(rect_of(self.tray), self.edge())) {
            // Explorer has given it our size again, without asking.
            c.work.asked_ours.fetch_add(1, SeqCst);
            self.touched.set(true);
            guarded(|| self.place(false));
        }
        guarded(|| self.clip());
        // The worker asks again in a moment. What Explorer still had on its way when the bar
        // went back, and may have cut it to a size that is gone, has come by then.
        if self.asked_out.replace(self.asked_out.get() + 1) == 0 || !let_go {
            return;
        }
        if !c.rescue.load(Acquire) {
            // Ace Rig is there and wants it hidden.
            self.hide_again();
        }
        if self.unhook() {
            c.clean.store(true, Release);
        }
    }
}
