//! A stand-in for the Windows taskbar: a window that behaves like it in the ways that matter
//! here, far outside the visible desktop. It reads one command per line and answers each
//! with one line.
//!
//! `taskbar-host bar <class> <edge>` is the taskbar.
//! `taskbar-host owner <class> <pid> <dir> <dll>` plays Ace Rig, so that a test can kill it.
//! It answers with the number of its load.

mod island;

use std::cell::Cell;
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::*};
use std::sync::mpsc;
use std::time::Duration;
use taskbar_hook::control::{Options, Session, Target};
use taskbar_hook::geom::{edge_of, inset, with_inset, Rect};
use taskbar_hook::proto::{set_stand_in_work, stand_in_work, STAND_IN_CLAIMED, wide, Config, Messages, STAND_IN_POINTER};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::{CreateRectRgn, GetWindowRgnBox, SetWindowRgn, HRGN, RGN_ERROR};
use windows_sys::Win32::System::LibraryLoader::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// The pretend screen, small enough for the 16-bit coordinates in mouse messages.
const SCREEN: Rect = Rect::new(-12000, -9000, -9440, -7560);
const COMMAND: u32 = WM_APP + 1;
/// Sets the shape in `lp`.
const SHAPE: u32 = WM_APP + 2;

thread_local! {
    static NATIVE: Cell<Rect> = const { Cell::new(Rect::new(0, 0, 0, 0)) };
    /// Undoes sizes behind the back of WM_WINDOWPOSCHANGING.
    static STUBBORN: Cell<bool> = const { Cell::new(false) };
    /// Refuses moves from outside, as the real one does.
    static CORRECTING: Cell<bool> = const { Cell::new(true) };
    /// Its XAML window does not quite fill it.
    static ODD: Cell<bool> = const { Cell::new(false) };
    /// It cuts its window to its own thickness, as Explorer was seen to do.
    static CUTS: Cell<bool> = const { Cell::new(true) };
    /// It does so a moment late, for the size the window had before.
    static LATE: Cell<bool> = const { Cell::new(false) };
    static LAST: Cell<Rect> = const { Cell::new(Rect::new(0, 0, 0, 0)) };
    /// The thickness it had when it was last in view. When it is shown it takes that again, as
    /// Explorer was seen to do. 0: it always knows better.
    static MEMORY: Cell<i32> = const { Cell::new(0) };
    /// As seen on the real one: the thickness that another program gave it while it was in
    /// view. From then on it goes back to that, with its strip, whenever its strip is taken, and
    /// it never comes to believe in its real one again. 0: it only knows its real one.
    static BELIEF: Cell<i32> = const { Cell::new(0) };
    /// It does as said there. Off for tests of something else.
    static LEARNS: Cell<bool> = const { Cell::new(true) };
    /// It keeps giving its contents their own thickness.
    static INSISTS: Cell<bool> = const { Cell::new(false) };
    /// It takes its contents away just before the library's message for new findings comes, and
    /// puts them back after it.
    static RENEWS: Cell<bool> = const { Cell::new(false) };
}
/// How often anything asked for a move of the bar or of what is in it.
static STRIPS: AtomicU32 = AtomicU32::new(0);
static MOVES: AtomicU32 = AtomicU32::new(0);
/// What happens on the message `DIE_ON`: 0 a sudden end, 1 a slow crash, 2 a hang.
static DIE_HOW: AtomicU32 = AtomicU32::new(0);
static BRIDGE: AtomicUsize = AtomicUsize::new(0);
static DIE_ON: AtomicU32 = AtomicU32::new(0);
/// Messages that got through to the taskbar itself.
static RIGHT_CLICKS: AtomicU32 = AtomicU32::new(0);
static BUTTON_DOWNS: AtomicU32 = AtomicU32::new(0);

/// What the window did before another program hooked it over the library, and how often the
/// library was asked to leave since.
static UNDER: AtomicUsize = AtomicUsize::new(0);
static ASKED: AtomicU32 = AtomicU32::new(0);

unsafe extern "system" fn over(w: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    ASKED.fetch_add((m == Messages::register().detach) as u32, Relaxed);
    CallWindowProcW(Some(std::mem::transmute::<usize, unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>(UNDER.load(Relaxed))), w, m, wp, lp)
}

type Order = (String, mpsc::Sender<String>);

fn rect_of(w: HWND) -> Rect {
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe { GetWindowRect(w, &mut r) };
    Rect::new(r.left, r.top, r.right, r.bottom)
}

fn show(r: Rect) -> String {
    format!("{} {} {} {}", r.l - SCREEN.l, r.t - SCREEN.t, r.r - SCREEN.l, r.b - SCREEN.t)
}

/// The shape Explorer gives a window at this place: its own thickness, on the screen's side,
/// and no more than is on the screen.
fn band(at: Rect) -> HRGN {
    let (n, cx, cy) = (NATIVE.get(), at.w(), at.h());
    let b = if n.h() > n.w() {
        let from = if n.l == SCREEN.l { 0 } else { cx - n.w() };
        Rect::new(from, 0, from + n.w(), cy)
    } else {
        let from = if n.t == SCREEN.t { 0 } else { cy - n.h() };
        Rect::new(0, from, cx, from + n.h())
    };
    let (l, t) = (b.l.max(SCREEN.l - at.l), b.t.max(SCREEN.t - at.t));
    let (r, b) = (b.r.min(SCREEN.r - at.l), b.b.min(SCREEN.b - at.t));
    unsafe { CreateRectRgn(l, t, r.max(l), b.max(t)) }
}

const LATE_SHAPE: usize = 2;
const LAY_OUT: usize = 3;
const FIT: usize = 4;

/// The window has the size it believes in, but what is inside has its real one. Then it does not
/// let anyone move or hide the bar.
fn torn() -> bool {
    let (n, b) = (NATIVE.get(), rect_of(BRIDGE.load(Relaxed) as HWND));
    BELIEF.get() != 0 && BELIEF.get() != n.w().min(n.h()) && b.w().min(b.h()) == n.w().min(n.h())
}

fn learn(w: HWND) {
    let r = rect_of(w);
    BELIEF.set(r.w().min(r.h()));
}

/// Back to the size it believes in, and the strip for it.
fn lay_out(w: HWND) {
    let r = remembered();
    unsafe { SetWindowPos(w, std::ptr::null_mut(), r.l, r.t, r.w(), r.h(), SWP_NOZORDER | SWP_NOACTIVATE) };
    if let Some(work) = stand_in_work(w as usize) {
        let edge = edge_of(r, SCREEN).unwrap();
        set_stand_in_work(w as usize, with_inset(work, SCREEN, edge, BELIEF.get()), false);
        STRIPS.fetch_add(1, Relaxed);
    }
}

/// Its place at the thickness it remembers.
fn remembered() -> Rect {
    let (mut r, m) = (NATIVE.get(), MEMORY.get().max(BELIEF.get()));
    if m > 0 && r.h() > r.w() {
        if r.l == SCREEN.l { r.r = r.l + m } else { r.l = r.r - m }
    } else if m > 0 {
        if r.t == SCREEN.t { r.b = r.t + m } else { r.t = r.b - m }
    }
    r
}

fn cut(w: HWND) {
    let r = rect_of(w);
    LAST.set(r);
    if CUTS.get() {
        unsafe { SetWindowRgn(w, band(r), 1) };
    }
}

fn go_home(w: HWND, more: u32) {
    let n = NATIVE.get();
    unsafe { SetWindowPos(w, std::ptr::null_mut(), n.l, n.t, n.w(), n.h(), SWP_NOZORDER | SWP_NOACTIVATE | more) };
}

unsafe extern "system" fn tray_proc(w: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if m != 0 && m == DIE_ON.load(Relaxed) {
        match DIE_HOW.load(Relaxed) {
            0 => drop(TerminateProcess(GetCurrentProcess(), 1)),
            // As with error reporting, which first writes the whole process to disk.
            1 => {
                std::thread::sleep(Duration::from_secs(7));
                TerminateProcess(GetCurrentProcess(), 0xC000_0005);
            }
            _ => std::thread::sleep(Duration::from_secs(600)),
        }
    }
    match m {
        WM_WINDOWPOSCHANGING => {
            MOVES.fetch_add(1, Relaxed);
            // Whatever is asked, the taskbar answers with its own rectangle.
            let p = &mut *(lp as *mut WINDOWPOS);
            let n = remembered();
            if p.flags & (SWP_NOSIZE | SWP_NOMOVE) != SWP_NOSIZE | SWP_NOMOVE {
                (p.x, p.y, p.cx, p.cy) = (n.l, n.t, n.w(), n.h());
            } else if MEMORY.get() > 0 && p.flags & SWP_SHOWWINDOW != 0 {
                (p.x, p.y, p.cx, p.cy) = (n.l, n.t, n.w(), n.h());
                p.flags &= !(SWP_NOSIZE | SWP_NOMOVE);
            }
            return 0;
        }
        WM_WINDOWPOSCHANGED => {
            // It lays its XAML out for the size it believes it has.
            let n = NATIVE.get();
            lay(n);
            let r = rect_of(w);
            if MEMORY.get() > 0 && IsWindowVisible(w) != 0 {
                MEMORY.set(r.w().min(r.h()));
            }
            let before = LAST.get();
            let p = &*(lp as *const WINDOWPOS);
            let asked = p.flags & SWP_NOSENDCHANGING == 0;
            let resized = (r.w(), r.h()) != (before.w(), before.h());
            if LEARNS.get() && asked && resized && IsWindowVisible(w) != 0 && r.w().min(r.h()) != n.w().min(n.h()) {
                learn(w);
            }
            if BELIEF.get() != 0 {
                if resized {
                    SetTimer(w, LATE_SHAPE, 330, None);
                }
                if torn() && (p.flags & SWP_HIDEWINDOW != 0 || (!asked && r != remembered())) {
                    let n = remembered();
                    SetWindowPos(w, std::ptr::null_mut(), n.l, n.t, n.w(), n.h(), SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW);
                    SetTimer(w, LAY_OUT, 1, None);
                }
            }
            if CUTS.get() && r != before {
                LAST.set(r);
                let moved = (r.w(), r.h()) == (before.w(), before.h());
                if LATE.get() {
                    PostMessageW(w, SHAPE, 0, band(before) as LPARAM);
                } else if moved || (r.w(), r.h()) != (n.w(), n.h()) {
                    // Seen on the real one: back at its own size it keeps the shape it had.
                    cut(w);
                }
            }
            if STUBBORN.get() && rect_of(w) != n {
                go_home(w, SWP_NOSENDCHANGING);
            }
            return 0;
        }
        STAND_IN_CLAIMED if BELIEF.get() != 0 => {
            let n = NATIVE.get();
            if stand_in_work(w as usize).is_some_and(|a| inset(a, SCREEN, edge_of(n, SCREEN).unwrap()) < n.w().min(n.h())) {
                SetTimer(w, LAY_OUT, 140, None);
            }
            return 0;
        }
        WM_TIMER if wp == LATE_SHAPE => {
            KillTimer(w, LATE_SHAPE);
            cut(w);
            return 0;
        }
        WM_TIMER if wp == LAY_OUT => {
            KillTimer(w, LAY_OUT);
            if BELIEF.get() != 0 {
                lay_out(w);
            }
            return 0;
        }
        WM_TIMER if wp == FIT => {
            let r = rect_of(BRIDGE.load(Relaxed) as HWND);
            let _ = island::fit(r.w(), r.h());
            return 0;
        }
        WM_TIMER => {
            if INSISTS.get() {
                let _ = island::insist(NATIVE.get().h() > NATIVE.get().w());
            }
            if CORRECTING.get() && rect_of(w) != NATIVE.get() {
                go_home(w, 0);
            }
            return 0;
        }
        WM_RBUTTONUP | WM_NCRBUTTONUP | WM_CONTEXTMENU => {
            RIGHT_CLICKS.fetch_add(1, Relaxed);
            return 0;
        }
        WM_LBUTTONDOWN | WM_NCLBUTTONDOWN => {
            BUTTON_DOWNS.fetch_add(1, Relaxed);
            return 0;
        }
        SHAPE => {
            SetWindowRgn(w, lp as HRGN, 1);
            return 0;
        }
        COMMAND => {
            let (line, reply) = *Box::from_raw(lp as *mut Order);
            let _ = reply.send(obey(w, &line));
            return 0;
        }
        WM_DESTROY => PostQuitMessage(0),
        _ => {}
    }
    DefWindowProcW(w, m, wp, lp)
}

/// Puts the XAML window into a bar of this size.
fn lay(n: Rect) {
    let odd = ODD.get() as i32;
    unsafe { SetWindowPos(BRIDGE.load(Relaxed) as HWND, std::ptr::null_mut(), 0, odd, n.w(), n.h() - odd, SWP_NOZORDER | SWP_NOACTIVATE) };
}

unsafe extern "system" fn plain(w: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if m == WM_WINDOWPOSCHANGING {
        MOVES.fetch_add(1, Relaxed);
    }
    DefWindowProcW(w, m, wp, lp)
}

fn pump(until: Option<Duration>) {
    let begun = std::time::Instant::now();
    unsafe {
        let mut m: MSG = std::mem::zeroed();
        while until.is_none_or(|d| begun.elapsed() < d) {
            if GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) <= 0 {
                return;
            }
            let away = RENEWS.get() && m.message == Messages::register().apply;
            if away {
                let _ = island::contents(false);
            }
            TranslateMessage(&m);
            DispatchMessageW(&m);
            if away {
                let _ = island::contents(true);
            }
        }
    }
}

fn obey(w: HWND, line: &str) -> String {
    let mut words = line.split_whitespace();
    let word = words.next().unwrap_or("");
    let n: Vec<i32> = words.filter_map(|v| v.parse().ok()).collect();
    let arg = |i: usize| n.get(i).copied().unwrap_or(0);
    unsafe {
        match word {
            "rect" => show(rect_of(w)),
            "bridge" => {
                let r = rect_of(BRIDGE.load(Relaxed) as HWND);
                format!("{} {}", r.w(), r.h())
            }
            "bridge-at" => {
                let (r, bar) = (rect_of(BRIDGE.load(Relaxed) as HWND), rect_of(w));
                format!("{} {} {} {}", r.l - bar.l, r.t - bar.t, r.w(), r.h())
            }
            "odd" => {
                ODD.set(true);
                lay(NATIVE.get());
                "ok".into()
            }
            "moves" => MOVES.load(Relaxed).to_string(),
            "visible" => (IsWindowVisible(w) != 0).to_string(),
            "context" => island::context(line.split_whitespace().nth(1).unwrap_or("")).map_or_else(|e| format!("error {e}"), |_| "ok".into()),
            "contexts" => island::CONTEXTS.load(Relaxed).to_string(),
            // Explorer's own moves: whole, and without a size.
            "cut" => {
                cut(w);
                "ok".into()
            }
            "late" => {
                LATE.set(arg(0) == 1);
                "ok".into()
            }
            "gdi" => GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS).to_string(),
            "home" => {
                go_home(w, 0);
                "ok".into()
            }
            "home-move" => {
                go_home(w, SWP_NOSIZE);
                "ok".into()
            }
            // The user docks the taskbar somewhere else, or Windows changes its size.
            "native" => {
                NATIVE.set(Rect::new(SCREEN.l + arg(0), SCREEN.t + arg(1), SCREEN.l + arg(2), SCREEN.t + arg(3)));
                go_home(w, 0);
                cut(w);
                "ok".into()
            }
            "stubborn" => {
                STUBBORN.set(arg(0) == 1);
                "ok".into()
            }
            "correcting" => {
                CORRECTING.set(arg(0) == 1);
                "ok".into()
            }
            "show" => {
                ShowWindow(w, if arg(0) == 1 { SW_SHOWNA } else { SW_HIDE });
                "ok".into()
            }
            "hang" => {
                std::thread::sleep(Duration::from_millis(arg(0) as u64));
                "ok".into()
            }
            // A menu's own message loop, running underneath whatever is on the stack.
            "modal" => {
                pump(Some(Duration::from_millis(arg(0) as u64)));
                "ok".into()
            }
            "shift" => {
                let mut keys = [0u8; 256];
                GetKeyboardState(keys.as_mut_ptr());
                keys[VK_SHIFT as usize] = if arg(0) == 1 { 0x80 } else { 0 };
                SetKeyboardState(keys.as_ptr());
                "ok".into()
            }
            // A substitute for a pointer message. Place on the pretend screen.
            "input" => {
                let to = FindWindowExW(BRIDGE.load(Relaxed) as HWND, std::ptr::null_mut(), wide("Windows.UI.Input.InputSite.WindowClass").as_ptr(), std::ptr::null());
                let (x, y) = (SCREEN.l + arg(2), SCREEN.t + arg(3));
                let posted = PostMessageW(to, STAND_IN_POINTER + arg(0) as u32, arg(1) as WPARAM, ((y as u16 as u32) << 16 | x as u16 as u32) as LPARAM);
                if posted == 0 { return format!("refused {}", GetLastError()); }
                "true".into()
            }
            "look" => island::look(line.split_whitespace().nth(1).unwrap_or("")).unwrap_or_else(|e| format!("error {e}")),
            "renew" => island::renew(NATIVE.get().h() > NATIVE.get().w()).map_or_else(|e| format!("error {e}"), |_| "ok".into()),
            // The taskbar's contents after it was docked elsewhere: the same elements, laid out anew.
            "turn" => island::turn(NATIVE.get().h() > NATIVE.get().w()).map_or_else(|e| format!("error {e}"), |_| "ok".into()),
            "new-icons" => island::new_icons(NATIVE.get().h() > NATIVE.get().w()).map_or_else(|e| format!("error {e}"), |_| "ok".into()),
            "contents" => island::contents(arg(0) == 1).map_or_else(|e| format!("error {e}"), |_| "ok".into()),
            "room" => island::room(arg(0)).map_or_else(|e| format!("error {e}"), |_| "ok".into()),
            "bound" => island::bound(arg(0)).map_or_else(|e| format!("error {e}"), |_| "ok".into()),
            "fixed" => island::fixed().unwrap_or_else(|e| format!("error {e}")),
            "renewing" => {
                RENEWS.set(arg(0) == 1);
                "ok".into()
            }
            "learns" => {
                LEARNS.set(arg(0) == 1);
                "ok".into()
            }
            "belief" => BELIEF.get().to_string(),
            "strips" => STRIPS.load(Relaxed).to_string(),
            "remembers" => {
                let r = rect_of(w);
                MEMORY.set(if arg(0) == 1 { r.w().min(r.h()) } else { 0 });
                "ok".into()
            }
            "over" => {
                if arg(0) == 1 {
                    UNDER.store(GetWindowLongPtrW(w, GWLP_WNDPROC) as usize, Relaxed);
                    SetWindowLongPtrW(w, GWLP_WNDPROC, over as *const () as isize);
                } else {
                    SetWindowLongPtrW(w, GWLP_WNDPROC, UNDER.load(Relaxed) as isize);
                }
                "ok".into()
            }
            "asked" => ASKED.load(Relaxed).to_string(),
            "dpi" => {
                SetPropW(w, wide(taskbar_hook::proto::STAND_IN_DPI).as_ptr(), arg(0) as usize as HANDLE);
                "ok".into()
            }
            "insist" => {
                INSISTS.set(arg(0) == 1);
                "ok".into()
            }
            "region" => {
                let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
                match GetWindowRgnBox(w, &mut r) {
                    RGN_ERROR => "none".into(),
                    _ => format!("{} {} {} {}", r.left, r.top, r.right, r.bottom),
                }
            }
            "clicks" => RIGHT_CLICKS.load(Relaxed).to_string(),
            "downs" => BUTTON_DOWNS.load(Relaxed).to_string(),
            "handles" => {
                let mut n = 0;
                GetProcessHandleCount(GetCurrentProcess(), &mut n);
                n.to_string()
            }
            "loaded" => (!GetModuleHandleW(wide("ace_taskbar_hook.dll").as_ptr()).is_null()).to_string(),
            "hooked" => {
                let own = tray_proc as *const () as isize;
                (GetWindowLongPtrW(w, GWLP_WNDPROC) != own).to_string()
            }
            "crash" => {
                std::ptr::null_mut::<u8>().write_volatile(1);
                "alive".into()
            }
            "exit" => {
                TerminateProcess(GetCurrentProcess(), arg(0) as u32);
                String::new()
            }
            "close" => {
                DestroyWindow(w);
                "ok".into()
            }
            _ => "what?".into(),
        }
    }
}

fn class(name: &str, f: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT) {
    let name = wide(name);
    unsafe {
        let mut c: WNDCLASSW = std::mem::zeroed();
        c.lpfnWndProc = Some(f);
        c.hInstance = GetModuleHandleW(std::ptr::null());
        c.lpszClassName = name.as_ptr();
        assert!(RegisterClassW(&c) != 0);
    }
}

fn window(name: &str, parent: HWND, r: Rect) -> HWND {
    let style = if parent.is_null() { WS_POPUP } else { WS_CHILD | WS_VISIBLE };
    let ex = if parent.is_null() { WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE } else { 0 };
    let w = unsafe { CreateWindowExW(ex, wide(name).as_ptr(), std::ptr::null(), style, r.l, r.t, r.w(), r.h(), parent, std::ptr::null_mut(), GetModuleHandleW(std::ptr::null()), std::ptr::null()) };
    assert!(!w.is_null(), "no window of class {name}");
    w
}

fn bar(name: &str, edge: &str) {
    let s = SCREEN;
    let args: Vec<String> = std::env::args().collect();
    // Its scaling: everything is that much larger, also what is inside.
    let dpi = args.iter().position(|a| a == "--dpi").map_or(96, |i| args[i + 1].parse().unwrap());
    let own = 48 * dpi / 96;
    let native = match edge {
        "left" => Rect { r: s.l + own, ..s },
        "top" => Rect { b: s.t + own, ..s },
        "bottom" => Rect { t: s.b - own, ..s },
        _ => Rect { l: s.r - own, ..s },
    };
    NATIVE.set(native);
    class(name, tray_proc);
    for c in ["Bridge", "Start", "TrayNotifyWnd", "ReBarWindow32", "MSTaskSwWClass", "MSTaskListWClass"] {
        class(&format!("AceRigTest.{c}"), plain);
    }
    let w = window(name, std::ptr::null_mut(), native);
    unsafe { SetPropW(w, wide(taskbar_hook::proto::STAND_IN_DPI).as_ptr(), dpi as usize as HANDLE) };
    let (cx, cy) = (native.w(), native.h());
    let at = |t: i32, len: i32| if cx < cy { Rect::new(0, t, cx, t + len) } else { Rect::new(t, 0, t + len, cy) };
    let bridge = if std::env::args().any(|a| a == "--xaml") {
        let b = island::start(w, cx < cy, dpi as f64 / 96.0).expect("no XAML island");
        unsafe { SetWindowPos(b, std::ptr::null_mut(), 0, 0, cx, cy, SWP_SHOWWINDOW) };
        b
    } else {
        window("AceRigTest.Bridge", w, Rect::new(0, 0, cx, cy))
    };
    BRIDGE.store(bridge as usize, Relaxed);
    window("AceRigTest.Start", w, at(400, 48));
    window("AceRigTest.TrayNotifyWnd", w, at(1100, 300));
    let list = window("AceRigTest.ReBarWindow32", w, at(448, 260));
    let list = window("AceRigTest.MSTaskSwWClass", list, at(0, 260));
    window("AceRigTest.MSTaskListWClass", list, at(0, 260));
    unsafe {
        ShowWindow(w, SW_SHOWNA);
        SetTimer(w, 1, 300, None);
        if dpi != 96 {
            SetTimer(w, FIT, 30, None);
        }
    }
    for (how, flag) in (0..).zip(["--die-on-attach", "--die-slowly", "--hang-on-attach"]) {
        if std::env::args().any(|a| a == flag) {
            DIE_HOW.store(how, Relaxed);
            DIE_ON.store(Messages::register().attach, Relaxed);
        }
    }
    CUTS.set(!std::env::args().any(|a| a == "--no-region"));
    cut(w);
    let to = w as usize;
    std::thread::spawn(move || {
        println!("ready {}", std::process::id());
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            let (tx, rx) = mpsc::channel();
            let order: Box<Order> = Box::new((line, tx));
            // Posted, so that moves it leads to are the window's own, not another thread's.
            unsafe { PostMessageW(to as HWND, COMMAND, 0, Box::into_raw(order) as LPARAM) };
            println!("{}", rx.recv().unwrap_or_default());
            let _ = std::io::stdout().flush();
        }
        // The test has ended, one way or another.
        std::process::exit(0);
    });
    pump(None);
}

fn owner(args: &[String]) {
    let target = Target::StandIn { class: args[0].clone(), pid: args[1].parse().unwrap(), screen: SCREEN };
    let opt = Options { dir: args[2].clone().into(), dll: args[3].clone().into(), healthy: Duration::from_millis(300), hang: Duration::from_secs(5), after: Duration::from_secs(1) };
    let thickness = if args.last().is_some_and(|a| a == "plain") { 0 } else { 100 };
    let s = Session::start(&target, &opt, Config { thickness, dock: args.last().is_some_and(|a| a == "dock"), magnify: 150, ..Default::default() }, |_| {});
    match &s {
        Ok(s) => {
            s.set_work_area(Rect { r: SCREEN.r - 48, ..SCREEN });
            println!("loaded {}", s.number());
        }
        Err(e) => println!("failed {e:?}"),
    }
    let _ = std::io::stdin().lock().lines().next();
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("bar") => bar(&args[1], &args[2]),
        Some("owner") => owner(&args[1..]),
        _ => eprintln!("taskbar-host bar <class> <edge> | owner <class> <pid> <dir> <dll>"),
    }
}
