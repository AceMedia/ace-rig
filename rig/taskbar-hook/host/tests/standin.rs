//! The library at work on the stand-in taskbar. Nothing here can reach the real one: the
//! stand-in has its own window class, and the library refuses Explorer without a consent
//! that only a file in the real state folder can give.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{mpsc, OnceLock};
use std::time::{Duration, Instant};
use taskbar_hook::control::{Event, Options, Refusal, Session, Target};
use taskbar_hook::geom::Rect;
use taskbar_hook::proto::{stop_event, wide, Config, Messages};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Threading::SetEvent;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const SCREEN: Rect = Rect::new(-12000, -9000, -9440, -7560);
const HOST: &str = env!("CARGO_BIN_EXE_taskbar-host");

fn dll() -> PathBuf {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT
        .get_or_init(|| {
            let mut c = Command::new(env!("CARGO"));
            c.args(["build", "-q", "-j", "5", "-p", "ace-taskbar-hook"]).current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/.."));
            if !cfg!(debug_assertions) {
                c.arg("--release");
            }
            assert!(c.status().unwrap().success());
            let p = PathBuf::from(HOST).with_file_name("ace_taskbar_hook.dll");
            assert!(p.is_file(), "{}", p.display());
            p
        })
        .clone()
}

struct Host {
    child: Child,
    to: ChildStdin,
    from: BufReader<ChildStdout>,
    class: String,
    dir: PathBuf,
}

impl Host {
    fn new(edge: &str, more: &[&str]) -> Host {
        static N: AtomicU32 = AtomicU32::new(0);
        let class = format!("AceRigTest.Tray.{}.{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed));
        let dir = std::env::temp_dir().join(&class);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut child = Command::new(HOST).args(["bar", &class, edge]).args(more).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
        let mut h = Host { to: child.stdin.take().unwrap(), from: BufReader::new(child.stdout.take().unwrap()), child, class, dir };
        assert!(h.read().starts_with("ready"));
        h
    }
    fn read(&mut self) -> String {
        let mut s = String::new();
        self.from.read_line(&mut s).unwrap();
        s.trim().to_string()
    }
    fn say(&mut self, what: &str) {
        writeln!(self.to, "{what}").unwrap();
        self.to.flush().unwrap();
    }
    fn ask(&mut self, what: &str) -> String {
        self.say(what);
        self.read()
    }
    /// The bar's rectangle, counted from the pretend screen's corner.
    fn rect(&mut self) -> Rect {
        let v: Vec<i32> = self.ask("rect").split(' ').map(|n| n.parse().unwrap()).collect();
        Rect::new(v[0], v[1], v[2], v[3])
    }
    fn target(&self) -> Target {
        Target::StandIn { class: self.class.clone(), pid: self.child.id(), screen: SCREEN }
    }
    fn options(&self) -> Options {
        Options { dir: self.dir.clone(), dll: dll(), healthy: Duration::from_millis(400), hang: Duration::from_secs(20) }
    }
    fn load(&self, config: Config) -> (Session, mpsc::Receiver<Event>) {
        let (tx, rx) = mpsc::channel();
        let s = Session::start(&self.target(), &self.options(), config, move |e| drop(tx.send(e))).unwrap();
        s.set_work_area(self.work(48));
        (s, rx)
    }
    /// The pretend work area with `px` taken off on the right.
    fn work(&self, px: i32) -> Rect {
        Rect { r: SCREEN.r - px, ..SCREEN }
    }
    fn window(&self) -> HWND {
        unsafe { FindWindowW(wide(&self.class).as_ptr(), std::ptr::null()) }
    }
    fn until(&mut self, what: &str, f: impl Fn(&mut Host) -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !f(self) {
            assert!(Instant::now() < end, "waited in vain: {what}; the bar is at {:?}", self.rect());
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    fn has_file(&self, name: &str) -> bool {
        self.dir.join(name).exists()
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn thick(px: u32) -> Config {
    Config { thickness: px, ..Default::default() }
}

const NATIVE: Rect = Rect::new(2512, 0, 2560, 1440);
const WIDE: Rect = Rect::new(2460, 0, 2560, 1440);

fn eventually(what: &str, f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !f() {
        assert!(Instant::now() < end, "waited in vain: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn wait_for(rx: &mpsc::Receiver<Event>, f: impl Fn(&Event) -> bool) -> Event {
    let end = Instant::now() + Duration::from_secs(15);
    loop {
        let e = rx.recv_timeout(end.saturating_duration_since(Instant::now())).expect("the event did not come");
        if f(&e) {
            return e;
        }
    }
}

// ---- 1. The safety shell

#[test]
fn loads_changes_and_puts_everything_back() {
    let mut h = Host::new("right", &[]);
    assert_eq!(h.rect(), NATIVE);
    let (s, rx) = h.load(Config::default());
    assert!(h.has_file("attempt"));
    assert_eq!(h.ask("hooked"), "true");
    assert_eq!(h.rect(), NATIVE, "the defaults change nothing");
    wait_for(&rx, |e| *e == Event::Healthy);
    assert!(!h.has_file("attempt"));
    s.apply(thick(100)).unwrap();
    h.until("wider", |h| h.rect() == WIDE);
    s.stop().unwrap();
    assert_eq!(h.rect(), NATIVE);
    assert_eq!((h.ask("hooked"), h.ask("loaded")), ("false".into(), "false".into()));
    let (s, _rx) = h.load(thick(100));
    h.until("wider again", |h| h.rect() == WIDE);
    s.stop().unwrap();
    assert_eq!(h.rect(), NATIVE);
}

#[test]
fn dying_during_the_load_trips_the_guard() {
    let mut h = Host::new("right", &["--die-on-attach"]);
    let (tx, rx) = mpsc::channel();
    // It is told either at once or a moment later, depending on how far the load had come.
    match Session::start(&h.target(), &h.options(), thick(100), move |e| drop(tx.send(e))) {
        Err(e) => assert!(matches!(e, Refusal::Tripped(_)), "{e:?}"),
        Ok(s) => {
            assert!(matches!(wait_for(&rx, |_| true), Event::Tripped(_)));
            drop(s);
        }
    }
    let _ = h.child.wait();
    let mut again = Host::new("right", &[]);
    let opt = Options { dir: h.dir.clone(), ..again.options() };
    assert!(matches!(Session::start(&again.target(), &opt, thick(100), |_| {}), Err(Refusal::Tripped(_))), "it stays off");
    assert_eq!(again.ask("loaded"), "false");
}

#[test]
fn a_crash_trips_the_guard_and_an_ordinary_restart_does_not() {
    let mut h = Host::new("right", &[]);
    let (_s, rx) = h.load(thick(100));
    h.say("exit 1");
    assert!(matches!(wait_for(&rx, |e| *e != Event::Healthy), Event::Tripped(_)), "too soon after loading");
    assert!(h.has_file("tripped"));

    let mut h = Host::new("right", &[]);
    let (_s, rx) = h.load(thick(100));
    wait_for(&rx, |e| *e == Event::Healthy);
    h.say("crash");
    assert!(matches!(wait_for(&rx, |_| true), Event::Tripped(_)));

    let mut h = Host::new("right", &[]);
    let (_s, rx) = h.load(thick(100));
    wait_for(&rx, |e| *e == Event::Healthy);
    h.say("exit 1");
    assert_eq!(wait_for(&rx, |_| true), Event::Closed);
    assert!(!h.has_file("tripped") && !h.has_file("attempt"));
}

#[test]
fn kill_switches_work() {
    let mut h = Host::new("right", &[]);
    let (_s, rx) = h.load(thick(100));
    h.until("wider", |h| h.rect() == WIDE);
    let stop = stop_event(h.child.id()).unwrap();
    unsafe { SetEvent(stop.0) };
    assert!(matches!(wait_for(&rx, |e| *e != Event::Healthy), Event::Left(_)));
    h.until("out", |h| h.ask("loaded") == "false");
    assert_eq!(h.rect(), NATIVE);
    drop(stop);

    let (_s, rx) = h.load(thick(100));
    h.until("wider", |h| h.rect() == WIDE);
    std::fs::write(h.dir.join("OFF.txt"), "").unwrap();
    assert!(matches!(wait_for(&rx, |e| *e != Event::Healthy), Event::Left(_)));
    h.until("out", |h| h.ask("loaded") == "false");
    assert_eq!(h.rect(), NATIVE);
    assert!(matches!(Session::start(&h.target(), &h.options(), thick(100), |_| {}), Err(Refusal::Tripped(_))));
}

#[test]
fn ace_rig_being_killed_puts_the_bar_back() {
    let mut h = Host::new("right", &[]);
    let mut rig = Command::new(HOST).arg("owner").arg(&h.class).arg(h.child.id().to_string()).arg(&h.dir).arg(dll()).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut line = String::new();
    BufReader::new(rig.stdout.take().unwrap()).read_line(&mut line).unwrap();
    assert_eq!(line.trim(), "loaded");
    h.until("wider", |h| h.rect() == WIDE);
    rig.kill().unwrap();
    rig.wait().unwrap();
    h.until("out", |h| h.ask("loaded") == "false");
    assert_eq!(h.rect(), NATIVE);
}

#[test]
fn a_panic_inside_ends_the_load_and_nothing_else() {
    let mut h = Host::new("right", &[]);
    let (_s, rx) = h.load(thick(100));
    h.until("wider", |h| h.rect() == WIDE);
    unsafe { PostMessageW(h.window(), Messages::register().tick, 0xDEAD, 0) };
    assert!(matches!(wait_for(&rx, |e| *e != Event::Healthy), Event::Tripped(_)));
    h.until("out", |h| h.ask("loaded") == "false");
    assert_eq!(h.rect(), NATIVE);
}

#[test]
fn a_hanging_taskbar_trips_the_guard_and_is_put_back_later() {
    let mut h = Host::new("right", &[]);
    let (tx, rx) = mpsc::channel();
    let opt = Options { hang: Duration::from_millis(2500), ..h.options() };
    let _s = Session::start(&h.target(), &opt, thick(100), move |e| drop(tx.send(e))).unwrap();
    h.until("wider", |h| h.rect() == WIDE);
    h.say("hang 6000");
    assert!(matches!(wait_for(&rx, |e| *e != Event::Healthy), Event::Tripped(_)));
    assert_eq!(h.read(), "ok");
    h.until("out", |h| h.ask("loaded") == "false");
    assert_eq!(h.rect(), NATIVE);
}

#[test]
fn it_waits_for_an_open_menu_before_it_unloads() {
    let mut h = Host::new("right", &[]);
    let (s, _rx) = h.load(thick(100));
    h.until("wider", |h| h.rect() == WIDE);
    // The menu's message loop runs inside a message that came through the library.
    h.say("modal 2500");
    std::thread::sleep(Duration::from_millis(300));
    let begun = Instant::now();
    s.stop().unwrap();
    assert!(begun.elapsed() > Duration::from_millis(1200), "it left under the menu: {:?}", begun.elapsed());
    assert_eq!(h.read(), "ok");
    h.until("out", |h| h.ask("loaded") == "false");
    assert_eq!(h.rect(), NATIVE);
}

#[test]
fn closing_the_taskbar_window_is_survived() {
    let mut h = Host::new("right", &[]);
    let (_s, rx) = h.load(thick(100));
    wait_for(&rx, |e| *e == Event::Healthy);
    h.say("close");
    let e = wait_for(&rx, |_| true);
    assert!(matches!(e, Event::Closed | Event::Left(_)), "{e:?}");
}

#[test]
fn fifty_loads_leak_nothing() {
    let mut h = Host::new("right", &[]);
    let cycle = |h: &mut Host| {
        let (s, _rx) = h.load(thick(100));
        assert_eq!(h.rect(), WIDE);
        s.stop().unwrap();
        assert_eq!(h.rect(), NATIVE);
        h.until("out", |h| h.ask("loaded") == "false");
    };
    for _ in 0..5 {
        cycle(&mut h);
    }
    let before: i32 = h.ask("handles").parse().unwrap();
    for _ in 0..50 {
        cycle(&mut h);
    }
    std::thread::sleep(Duration::from_millis(200));
    let after: i32 = h.ask("handles").parse().unwrap();
    assert!((after - before).abs() <= 3, "{before} handles became {after}");
}

#[test]
fn what_it_does_not_know_is_refused() {
    let h = Host::new("right", &[]);
    let class = |c: &str, pid| Target::StandIn { class: c.into(), pid, screen: SCREEN };
    let refused = |t: Target| matches!(Session::start(&t, &h.options(), thick(100), |_| {}), Err(Refusal::Unsupported(_)));
    assert!(refused(class("Shell_TrayWnd", h.child.id())));
    assert!(refused(class("AceRigTest.Nothing", h.child.id())));
    assert!(refused(class(&h.class, std::process::id())), "another process's window");
    // A screen on which this bar is not along an edge of a plausible size.
    let mut odd = Host::new("right", &[]);
    odd.ask("native 0 0 300 1440");
    assert!(matches!(Session::start(&odd.target(), &odd.options(), thick(100), |_| {}), Err(Refusal::Unsupported(_))));
    assert_eq!(odd.ask("hooked"), "false");
    odd.until("out", |h| h.ask("loaded") == "false");
    assert!(!odd.has_file("attempt"));
}

// ---- 3. Thickness and dragging

#[test]
fn every_edge_grows_inwards() {
    for (edge, want) in [("left", Rect::new(0, 0, 100, 1440)), ("top", Rect::new(0, 0, 2560, 100)), ("bottom", Rect::new(0, 1340, 2560, 1440))] {
        let mut h = Host::new(edge, &[]);
        let before = h.rect();
        let (s, _rx) = h.load(thick(100));
        h.until(edge, |h| h.rect() == want);
        s.stop().unwrap();
        assert_eq!(h.rect(), before);
    }
}

#[test]
fn it_holds_its_size_against_the_taskbars_own_moves() {
    let mut h = Host::new("right", &[]);
    let (s, _rx) = h.load(thick(100));
    for what in ["home", "home-move", "home"] {
        h.ask(what);
        assert_eq!(h.rect(), WIDE, "{what}");
    }
    assert_eq!(h.ask("bridge"), "100 1440", "the XAML fills it");
    eventually("the work area follows", || s.work_area() == h.work(100));
    // Docked at another edge meanwhile: it follows, and that is where it goes back to.
    h.ask("native 0 0 48 1440");
    assert_eq!(h.rect(), Rect::new(0, 0, 100, 1440));
    s.stop().unwrap();
    assert_eq!(h.rect(), Rect::new(0, 0, 48, 1440));
}

#[test]
fn it_gives_up_when_the_taskbar_insists() {
    let mut h = Host::new("right", &[]);
    h.ask("stubborn 1");
    let (_s, rx) = h.load(thick(100));
    let Event::Tripped(why) = wait_for(&rx, |e| *e != Event::Healthy) else { panic!() };
    assert!(why.contains("own size"), "{why}");
    h.until("out", |h| h.ask("loaded") == "false");
    assert_eq!(h.rect(), NATIVE);
}

fn point(x: i32, y: i32) -> LPARAM {
    ((y as u16 as u32) << 16 | x as u16 as u32) as LPARAM
}

fn hit(w: HWND, x: i32, y: i32) -> isize {
    unsafe { SendMessageW(w, WM_NCHITTEST, 0, point(x, y)) }
}

/// Moves the pretend pointer to a place on the pretend screen, button held.
fn drag(h: &mut Host, m: u32, x: i32, y: i32) {
    let r = h.rect();
    unsafe { SendMessageW(h.window(), m, 1, point(x - r.l, y - r.t)) };
}

#[test]
fn dragging_the_edge_resizes() {
    let mut h = Host::new("right", &[]);
    let (s, rx) = h.load(thick(0));
    let w = h.window();
    let bridge = unsafe { FindWindowExW(w, std::ptr::null_mut(), wide("AceRigTest.Bridge").as_ptr(), std::ptr::null()) };
    let (x, y) = (SCREEN.l + 2514, SCREEN.t + 700);
    assert_eq!(hit(bridge, x, y), HTTRANSPARENT as isize, "the XAML lets the edge through");
    assert_eq!(hit(w, x, y), HTLEFT as isize);
    assert_eq!(hit(w, x + 20, y), HTCLIENT as isize);
    unsafe { SendMessageW(w, WM_NCLBUTTONDOWN, HTLEFT as WPARAM, point(x, y)) };
    drag(&mut h, WM_MOUSEMOVE, 2480, 700);
    assert_eq!(h.rect().w(), 82);
    assert_eq!(s.work_area(), h.work(48), "windows are left alone until the end");
    drag(&mut h, WM_MOUSEMOVE, 100, 700);
    assert_eq!(h.rect().w(), 400, "no wider than this");
    drag(&mut h, WM_MOUSEMOVE, 2559, 700);
    assert_eq!(h.rect().w(), 32, "and no narrower");
    drag(&mut h, WM_MOUSEMOVE, 2434, 700);
    drag(&mut h, WM_LBUTTONUP, 2434, 700);
    assert_eq!(h.rect().w(), 128);
    assert_eq!(wait_for(&rx, |e| *e != Event::Healthy), Event::Resized(128));
    eventually("the work area follows", || s.work_area() == h.work(128));
    assert_eq!(h.ask("downs"), "0", "the taskbar never saw the press");

    // What Ace Rig does next: the same setting again. No second event.
    s.apply(thick(128)).unwrap();
    h.ask("home");
    assert_eq!(h.rect().w(), 128);
    assert!(!std::iter::from_fn(|| rx.recv_timeout(Duration::from_millis(400)).ok()).any(|e| matches!(e, Event::Resized(_))));

    // Cancelled: back to where it was.
    let x = SCREEN.l + 2434;
    unsafe { SendMessageW(w, WM_NCLBUTTONDOWN, HTLEFT as WPARAM, point(x, y)) };
    drag(&mut h, WM_MOUSEMOVE, 2300, 700);
    unsafe { SendMessageW(w, WM_CANCELMODE, 0, 0) };
    assert_eq!(h.rect().w(), 128);

    s.apply(Config { drag: false, ..thick(128) }).unwrap();
    h.ask("home");
    assert_eq!(hit(w, x, y), HTCLIENT as isize, "switched off");
    s.stop().unwrap();
    assert_eq!(h.rect(), NATIVE);
}

// ---- Together with Ace Rig's hiding, which moves the bar from outside

fn slide(h: &Host, x: i32, flags: u32) {
    unsafe { SetWindowPos(h.window(), std::ptr::null_mut(), SCREEN.l + x, SCREEN.t, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | flags) };
}

#[test]
fn sliding_off_the_edge_goes_through() {
    let mut h = Host::new("right", &[]);
    let (s, _rx) = h.load(thick(100));
    eventually("the work area follows", || s.work_area() == h.work(100));
    h.ask("correcting 0");
    s.set_work_area(SCREEN);
    for x in [2470, 2500, 2540, 2559, 2560] {
        slide(&h, x, SWP_NOSENDCHANGING);
        assert_eq!(h.rect(), Rect::new(x, 0, x + 100, 1440));
    }
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(h.rect().l, 2560, "it does not come back by itself");
    assert_eq!(s.work_area(), SCREEN, "the whole screen stays with the windows");
    s.apply(thick(140)).unwrap();
    h.until("a new size while hidden", |h| h.rect() == Rect::new(2560, 0, 2700, 1440));
    for x in [2520, 2420] {
        slide(&h, x, SWP_NOSENDCHANGING);
        assert_eq!(h.rect().l, x);
    }
    s.stop().unwrap();
    assert_eq!(h.rect(), NATIVE);
}

#[test]
fn hold_keeps_it_hidden_and_is_off_unless_asked_for() {
    let mut h = Host::new("right", &[]);
    let (s, _rx) = h.load(thick(100));
    h.until("wider", |h| h.rect() == WIDE);
    slide(&h, 2560, SWP_NOSENDCHANGING);
    h.until("the taskbar brings itself back", |h| h.rect() == WIDE);
    s.hold_hidden(true).unwrap();
    h.ask("rect");
    slide(&h, 2560, SWP_NOSENDCHANGING);
    h.ask("home");
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(h.rect().l, 2560);
    // With it on, a plain move is not refused either.
    slide(&h, 2510, 0);
    assert_eq!(h.rect().l, 2510);
    slide(&h, 2460, 0);
    assert_eq!(h.rect(), WIDE);
    h.ask("home");
    assert_eq!(h.rect(), WIDE);
    slide(&h, 2560, 0);
    s.hold_hidden(false).unwrap();
    h.until("released", |h| h.rect() == WIDE);
    slide(&h, 2560, SWP_NOSENDCHANGING);
    s.stop().unwrap();
    h.until("home in the end", |h| h.rect() == NATIVE);
}

#[test]
fn a_hidden_window_keeps_the_whole_screen_free() {
    let mut h = Host::new("right", &[]);
    let (s, _rx) = h.load(thick(100));
    eventually("the work area follows", || s.work_area() == h.work(100));
    h.ask("show 0");
    s.set_work_area(SCREEN);
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(s.work_area(), SCREEN);
    s.set_work_area(h.work(48));
    h.ask("show 1");
    eventually("back to its own space", || s.work_area() == h.work(100));
    s.stop().unwrap();
}
