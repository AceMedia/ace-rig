//! The taskbar's windows: their size and place, and dragging the inner edge.
//! Everything here runs on the taskbar's own thread.

use crate::{window_proc, Core};
use std::cell::{Cell, RefCell};
use std::sync::atomic::Ordering::*;
use taskbar_hook::geom::{self, Edge, Rect};
use taskbar_hook::proto::{self, Block, Config};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// The window that carries the taskbar's XAML, and the one its pointer input goes to.
const BRIDGES: [&str; 2] = ["Windows.UI.Composition.DesktopWindowContentBridge", "AceRigTest.Bridge"];
const INPUTS: [&str; 1] = ["Windows.UI.Input.InputSite.WindowClass"];
/// How deep the strip along the inner edge is that can be dragged, at 100% scaling.
const GRIP: u32 = 6;
const LEFT_BUTTON: WPARAM = 1;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Tray,
    Bridge,
    Input,
}

struct Hooked {
    window: usize,
    old: isize,
    kind: Kind,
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
    drag: Cell<Option<Drag>>,
    leaving: Cell<bool>,
    /// When corrections started, and how many there were.
    fight: Cell<(u64, u32)>,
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
            drag: Cell::default(),
            leaving: Cell::new(false),
            fight: Cell::default(),
        };
        let (at, screen, dpi) = (b.native.get(), b.screen(), b.dpi());
        let edge = geom::edge_of(at, screen).ok_or("The taskbar is not along a screen edge.")?;
        let thick = geom::thickness_of(at, edge);
        if !(geom::scale(20, dpi)..=geom::scale(120, dpi)).contains(&thick) {
            return Err(format!("The taskbar has an unexpected size ({thick} px)."));
        }
        // It may be hidden just now. What is remembered is its place when it shows.
        b.native.set(geom::docked(at, screen, edge));
        block.native.store(geom::unscale(thick, dpi), Relaxed);
        Ok(b)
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
            return 96;
        }
        unsafe { GetDpiForWindow(self.tray) }.max(96)
    }

    /// Hooks the windows and applies the settings.
    pub fn begin(&self, c: &Core) {
        self.hook(self.tray, Kind::Tray);
        self.find_children();
        c.block.caps.fetch_or(proto::CAP_THICKNESS, AcqRel);
        self.apply(c);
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
                self.hook(w, Kind::Bridge);
            } else if INPUTS.contains(&class.as_str()) {
                self.hook(w, Kind::Input);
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
        !self.leaving.get() && self.config.get().thickness != 0
    }

    fn thickness(&self) -> i32 {
        if !self.changed() {
            return self.native_thickness();
        }
        let dpi = self.dpi();
        geom::limit(geom::scale(self.config.get().thickness, dpi), self.screen(), self.edge(), dpi)
    }

    /// Where the bar goes when Windows wants it at `wanted`.
    fn target(&self, wanted: Rect) -> Rect {
        let screen = self.screen();
        match geom::edge_of(wanted, screen) {
            Some(edge) => geom::place(wanted, screen, edge, self.thickness(), None),
            None => wanted,
        }
    }

    /// Puts the bar where the settings say, sliding it neither in nor out.
    fn place(&self) {
        let (now, screen, edge) = (rect_of(self.tray), self.screen(), self.edge());
        let mut from = self.native.get();
        if geom::slid_away(now, screen, edge) {
            // Hidden: change its size only, and take its place along the edge from Windows.
            let n = from;
            from = if edge.vertical() { Rect { t: n.t, b: n.b, ..now } } else { Rect { l: n.l, r: n.r, ..now } };
        }
        let to = self.target(from);
        if to != now {
            self.exact.set(Some(to));
            unsafe { SetWindowPos(self.tray, std::ptr::null_mut(), to.l, to.t, to.w(), to.h(), SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER) };
            self.exact.set(None);
        }
        self.fit_children();
    }

    fn apply(&self, c: &Core) {
        if self.leaving.get() || self.drag.get().is_some() {
            return;
        }
        if let Some(new) = c.block.read_config() {
            self.config.set(new);
        }
        self.place();
        if self.changed() && geom::thickness_of(rect_of(self.tray), self.edge()) != self.thickness() {
            self.undone(c);
        }
        self.publish(c);
    }

    /// The XAML must fill the bar at whatever size it has.
    fn fit_children(&self) {
        let (cx, cy) = client_size(self.tray);
        let all: Vec<usize> = self.hooked.borrow().iter().filter(|h| h.kind == Kind::Bridge).map(|h| h.window).collect();
        for w in all {
            let at = rect_of(w as HWND);
            if (at.w(), at.h()) != (cx, cy) {
                unsafe { SetWindowPos(w as HWND, std::ptr::null_mut(), 0, 0, cx, cy, SWP_NOZORDER | SWP_NOACTIVATE) };
            }
        }
    }

    /// Tells the worker what space to keep. Not while dragging: windows would jump along.
    fn publish(&self, c: &Core) {
        if self.drag.get().is_some() || self.leaving.get() {
            return;
        }
        let edge = self.edge();
        let shown = unsafe { IsWindowVisible(self.tray) } != 0 && !geom::slid_away(rect_of(self.tray), self.screen(), edge);
        if c.work.publish(edge, self.thickness(), self.native_thickness(), shown) {
            c.nudge();
        }
    }

    fn in_grip(&self, x: i32, y: i32) -> Option<Edge> {
        if !self.config.get().drag || self.leaving.get() {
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
        let px = geom::limit(geom::dragged(x, y, screen, d.edge, 0, d.grab), screen, d.edge, dpi);
        let mut cfg = self.config.get();
        cfg.thickness = geom::unscale(px, dpi).clamp(geom::MIN_THICKNESS, geom::MAX_THICKNESS);
        if cfg != self.config.get() {
            self.config.set(cfg);
            self.place();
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
            self.place();
        } else if cfg.thickness != d.was {
            // Kept in the block as well, so that a later look at it does not undo the drag.
            c.block.write_config(cfg);
            c.block.send(proto::EV_RESIZED, cfg.thickness, 0);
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
        if m == WM_NCHITTEST {
            let (x, y) = xy(lp);
            let edge = self.in_grip(x, y)?;
            // The XAML windows let the pointer through to the taskbar window itself.
            return Some(if kind == Kind::Tray { Self::grip_code(edge) as LRESULT } else { HTTRANSPARENT as LRESULT });
        }
        if kind != Kind::Tray {
            return None;
        }
        if m == c.messages.apply {
            self.apply(c);
            return Some(0);
        }
        if m == c.messages.tick {
            assert!(wp != 0xDEAD || self.pretend.is_none(), "asked for by a test");
            c.block.beat.fetch_add(1, AcqRel);
            if !self.leaving.get() {
                self.find_children();
                self.publish(c);
            }
            return Some(1);
        }
        if m == c.messages.detach {
            self.detach(c);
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
                self.publish(c);
            }
            (Some(Kind::Tray), WM_SHOWWINDOW) => self.publish(c),
            (Some(Kind::Bridge), WM_WINDOWPOSCHANGING) if self.changed() => {
                let p = unsafe { &mut *(lp as *mut WINDOWPOS) };
                if p.flags & SWP_NOSIZE == 0 {
                    (p.x, p.y) = (0, 0);
                    (p.cx, p.cy) = client_size(self.tray);
                }
            }
            _ => {}
        }
    }

    /// Decides where a move of the bar ends up.
    fn moving(&self, c: &Core, p: &mut WINDOWPOS, asked: Option<Asked>) {
        let put = |p: &mut WINDOWPOS, r: Rect| {
            (p.x, p.y, p.cx, p.cy) = (r.l, r.t, r.w(), r.h());
            p.flags &= !(SWP_NOMOVE | SWP_NOSIZE);
        };
        if let Some(r) = self.exact.get() {
            return put(p, r);
        }
        if self.leaving.get() {
            return;
        }
        let now = rect_of(self.tray);
        let (screen, edge) = (self.screen(), self.edge());
        let hold = c.block.hold.load(Acquire) == 1;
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
        if !outside && hold && geom::slid_away(now, screen, edge) && !hidden {
            return put(p, now);
        }
        // Remember where Windows wants it, as that is what it goes back to. A size that is
        // ours is only Windows repeating what it read from the window.
        let ours = self.changed() && geom::thickness_of(wanted, to_edge) == self.thickness();
        if !outside && !hidden && (!ours || to_edge != edge) {
            self.native.set(wanted);
        }
        if self.changed() {
            put(p, self.target(wanted));
        }
    }

    /// Puts the taskbar back as Windows had it. Repeated until every hook is out.
    fn detach(&self, c: &Core) {
        self.drag_end(c, false);
        if !self.leaving.replace(true) {
            self.place();
        }
        if self.unhook() {
            c.clean.store(true, Release);
        }
    }
}
