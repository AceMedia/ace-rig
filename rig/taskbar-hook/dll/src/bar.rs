//! The taskbar's windows: their size and place, and dragging the inner edge.
//! Everything here runs on the taskbar's own thread.

use crate::xaml::{Around, Shown, Xaml};
use crate::{queue_hook, tap, window_proc, Core};
use std::cell::{Cell, RefCell};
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
const BRIDGES: [&str; 2] = ["Windows.UI.Composition.DesktopWindowContentBridge", "AceRigTest.Bridge"];
/// The window its pointer input goes to. Its procedure must never be replaced: InputHost.dll
/// notices and ends the process at the next message (seen in the stand-in on 26300). Its
/// messages are looked at on their way instead, with a WH_GETMESSAGE hook on this thread.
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
    xaml: RefCell<Option<Xaml>>,
    can_dock: Cell<bool>,
    /// The part of the window that shows, for a dock.
    shown: Cell<Option<Shown>>,
    /// The pointer whose right button went down on an empty part.
    right: Cell<Option<u32>>,
    /// The window that gets the island's pointer input, and our hook on this thread.
    input: Cell<usize>,
    queue: Cell<HHOOK>,
    /// How often the elements were looked for without finding them.
    misses: Cell<u32>,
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
            xaml: RefCell::default(),
            can_dock: Cell::default(),
            shown: Cell::default(),
            right: Cell::default(),
            misses: Cell::default(),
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
        self.queue.set(unsafe { SetWindowsHookExW(WH_GETMESSAGE, Some(queue_hook), std::ptr::null_mut(), GetCurrentThreadId()) });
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
        !self.leaving.get() && (self.config.get().thickness != 0 || self.docked())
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
        let bar = if set == 0 { own } else { geom::limit(geom::scale(set, dpi), self.screen(), self.edge(), dpi) };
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
        self.dress();
    }

    fn apply(&self, c: &Core) {
        if self.leaving.get() || self.drag.get().is_some() {
            return;
        }
        if let Some(new) = c.block.read_config() {
            self.config.set(new);
        }
        self.look_inside(c);
        self.place();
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
        if self.xaml.borrow().as_ref().is_some_and(|x| !x.alive()) {
            // Explorer has made its elements again. The old ones need nothing put back.
            self.xaml.replace(None);
            self.misses.set(0);
        }
        let list = c.take_found();
        let missed = list.is_some();
        if let Some(list) = list {
            // Without a connection there is little point in asking many times.
            let step = if list.is_err() { TRIES / 3 } else { 1 };
            match list.and_then(|l| Xaml::find(&l, self.pretend.is_some())) {
                Ok(x) => {
                    let caps = x.caps();
                    let plain = unsafe { GetWindowRgnBox(self.tray, &mut RECT { left: 0, top: 0, right: 0, bottom: 0 }) } == RGN_ERROR;
                    self.can_dock.set(caps & proto::CAP_DOCK != 0 && (plain || self.shown.get().is_some()));
                    let caps = if self.can_dock.get() { caps } else { caps & !proto::CAP_DOCK };
                    c.block.caps.fetch_or(caps | proto::CAP_KNOWN, AcqRel);
                    self.xaml.replace(Some(x));
                    self.misses.set(0);
                }
                // Tried a few more times: Explorer may still be building its taskbar.
                Err(why) => {
                    c.block.remark(&why);
                    self.misses.set(self.misses.get() + step);
                    if self.misses.get() >= TRIES {
                        c.block.caps.fetch_or(proto::CAP_KNOWN, AcqRel);
                    }
                }
            }
        }
        // After a miss the next look waits for the next tick.
        if self.xaml.borrow().is_none() && self.wants_xaml() && !missed && self.misses.get() < TRIES {
            c.look();
        }
    }

    /// Applies the settings to what is inside the bar.
    fn dress(&self) {
        if self.leaving.get() {
            return;
        }
        let around = Around { edge: self.edge(), size: client_size(self.tray), dpi: self.dpi() };
        let Ok(mut x) = self.xaml.try_borrow_mut() else { return };
        let Some(x) = x.as_mut() else { return };
        let mut config = self.config.get();
        config.dock &= self.can_dock.get();
        if let Ok(shown) = x.apply(&config, around) {
            self.show_part(shown);
        }
    }

    /// Cuts the window to the dock's shape. None shows all of it.
    fn show_part(&self, part: Option<Shown>) {
        if self.shown.replace(part) == part {
            return;
        }
        unsafe {
            let shape = match part {
                Some(p) => CreateRoundRectRgn(p.l, p.t, p.r + 1, p.b + 1, p.radius * 2, p.radius * 2),
                None => std::ptr::null_mut(),
            };
            // Windows owns the shape afterwards, unless it was refused.
            if SetWindowRgn(self.tray, shape, 1) == 0 && !shape.is_null() {
                DeleteObject(shape);
            }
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

    /// Follows the right button. True when the message is not for the taskbar.
    fn right_button(&self, c: &Core, id: u32, down: bool, x: i32, y: i32) -> bool {
        if down {
            let ours = self.ours_to_answer(x, y);
            self.right.set(ours.then_some(id));
            return ours;
        }
        if self.right.get() != Some(id) {
            return false;
        }
        self.right.set(None);
        // Lets Ace Rig's menu come to the front; the click went to this process.
        unsafe { AllowSetForegroundWindow(c.block.owner_pid()) };
        c.block.send(proto::EV_MENU, x as u32, y as u32);
        true
    }

    /// Looks at a pointer or mouse message (screen pixels). True when the taskbar is not to
    /// see it.
    fn pointing(&self, c: &Core, m: u32, wp: WPARAM, x: i32, y: i32) -> bool {
        let (id, flags) = (wp as u32 & 0xffff, (wp >> 16) as u32);
        match m {
            WM_POINTERDOWN => return flags & POINTER_MESSAGE_FLAG_SECONDBUTTON != 0 && self.right_button(c, id, true, x, y),
            WM_POINTERUP => return self.right_button(c, id, false, x, y),
            WM_RBUTTONDOWN | WM_NCRBUTTONDOWN => return self.right_button(c, MOUSE, true, x, y),
            WM_RBUTTONUP | WM_NCRBUTTONUP => return self.right_button(c, MOUSE, false, x, y),
            WM_POINTERUPDATE => {
                self.pointer(Some((x, y)));
                return self.right.get() == Some(id);
            }
            WM_MOUSEMOVE => self.pointer(Some((x, y))),
            WM_POINTERCAPTURECHANGED => self.right.set(None),
            WM_POINTERLEAVE | WM_MOUSELEAVE => self.pointer(None),
            _ => {}
        }
        false
    }

    /// A message this thread is about to handle. One that is ours is turned into nothing.
    pub fn queued(&self, c: &Core, m: &mut MSG) {
        if m.hwnd as usize != self.input.get() || m.hwnd.is_null() || self.leaving.get() {
            return;
        }
        let what = m.message.wrapping_sub(if self.pretend.is_some() { proto::STAND_IN_POINTER } else { 0 });
        let pointer = matches!(what, WM_POINTERDOWN | WM_POINTERUP | WM_POINTERUPDATE | WM_POINTERLEAVE | WM_POINTERCAPTURECHANGED);
        let (x, y) = xy(m.lParam);
        if pointer && self.pointing(c, what, m.wParam, x, y) {
            m.message = WM_NULL;
        }
    }

    /// Icons grow under the pointer. None when it has left.
    fn pointer(&self, at: Option<(i32, i32)>) {
        if self.config.get().magnify <= 100 || self.leaving.get() {
            return;
        }
        let r = rect_of(self.tray);
        let around = Around { edge: self.edge(), size: (r.w(), r.h()), dpi: self.dpi() };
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
        let px = geom::limit(geom::dragged(x, y, screen, d.edge, self.gap(), d.grab), screen, d.edge, dpi);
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
            assert!(wp != 0xDEAD || self.pretend.is_none(), "asked for by a test");
            c.block.beat.fetch_add(1, AcqRel);
            if !self.leaving.get() {
                self.find_children();
                if self.drag.get().is_none() {
                    self.look_inside(c);
                    self.dress();
                }
                self.pointer_gone();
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
        let queue = self.queue.replace(std::ptr::null_mut());
        if !queue.is_null() {
            unsafe { UnhookWindowsHookEx(queue) };
        }
        if !self.leaving.replace(true) {
            unsafe { KillTimer(self.tray, TIMER) };
            if let Some(mut x) = self.xaml.take() {
                x.restore();
            }
            tap::disconnect();
            self.show_part(None);
            self.place();
        }
        if self.unhook() {
            c.clean.store(true, Release);
        }
    }
}
