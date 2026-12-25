//! The library at work on the stand-in taskbar. Nothing here can reach the real one: the
//! stand-in has its own window class, and only `ace-rig.exe` can get the consent without which
//! the library refuses Explorer.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{mpsc, OnceLock};
use std::time::{Duration, Instant};
use taskbar_hook::control::{Event, Follower, Options, Refusal, Session, Target};
use taskbar_hook::geom::{self, Rect};
use taskbar_hook::proto::{held_in, open_of, set_stand_in_work, settled_in, stand_in_work, stop_event, used_in, wide, Block, Config, Messages};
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
            c.args(["build", "-q", "-j", "4", "-p", "ace-taskbar-hook"]).current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/.."));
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
        if more.contains(&"--xaml") {
            h.until("the island is laid out", |h| h.look("Icon2").0[3] > 0);
        }
        h
    }
    fn read(&mut self) -> String {
        let mut s = String::new();
        if self.from.read_line(&mut s).unwrap() == 0 {
            panic!("the stand-in ended: {:?}", self.child.wait());
        }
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
        Options { dir: self.dir.clone(), dll: dll(), healthy: Duration::from_millis(400), hang: Duration::from_secs(20), after: Duration::from_millis(700) }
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
    /// The part of the window that can be seen: left, top, right, bottom in the window.
    fn seen(&mut self) -> Rect {
        let (r, s) = (self.rect(), self.ask("region"));
        let v: Vec<i32> = s.split(' ').filter_map(|n| n.parse().ok()).collect();
        if v.len() == 4 { Rect::new(v[0], v[1], v[2], v[3]) } else { Rect::new(0, 0, r.w(), r.h()) }
    }
    fn is_whole(&mut self) -> bool {
        let (r, s) = (self.rect(), self.seen());
        s.l <= 0 && s.t <= 0 && s.r >= r.w() && s.b >= r.h()
    }
    /// Shorter than the bar, as only a dock is.
    fn is_dock(&mut self) -> bool {
        let (r, s) = (self.rect(), self.seen());
        if r.h() > r.w() { s.h() < r.h() } else { s.w() < r.w() }
    }
    /// The elements that stand for all of the bar reach from one of its sides to the other.
    fn is_filled(&mut self) -> bool {
        let r = self.rect();
        ["Taskbar_TaskbarFrame", "RootGrid", "BackgroundFill"].iter().all(|e| self.look(e).0 == [0, 0, r.w(), r.h()])
    }
    /// The library has done all it is going to: it is gone, or it has to stay and hold the size.
    fn is_out(&mut self) -> bool {
        let pid = self.child.id();
        settled_in(pid) && if used_in(pid) { held_in(pid) && self.ask("hooked") == "true" } else { self.ask("loaded") == "false" }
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

/// Remarks only when they are what is asked for.
fn wait_for(rx: &mpsc::Receiver<Event>, f: impl Fn(&Event) -> bool) -> Event {
    let end = Instant::now() + Duration::from_secs(15);
    loop {
        let e = rx.recv_timeout(end.saturating_duration_since(Instant::now())).expect("the event did not come");
        if !matches!(e, Event::Remark(_)) && f(&e) {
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
    assert!(h.has_file("attempt"), "watched a little longer");
    assert_eq!(h.rect(), NATIVE);
    h.until("out", |h| h.is_out());
    h.until("the watch ends", |h| !h.has_file("attempt"));
    assert!(!h.has_file("tripped"));
    // Explorer has seen a size of ours, so what is in there has to stay, and is all there may be.
    let Err(Refusal::Failed(why)) = Session::start(&h.target(), &h.options(), thick(100), |_| {}) else { panic!() };
    assert!(why.contains("next time you sign in") && !h.has_file("attempt"), "{why}");
}

/// Without a size of ours it leaves Explorer for good, and can come back.
#[test]
fn it_unloads_when_the_size_was_never_ours() {
    let mut h = Host::new("right", &[]);
    for _ in 0..2 {
        let (s, _rx) = h.load(Config { align: 1, ..thick(0) });
        assert_eq!((h.rect(), h.ask("hooked")), (NATIVE, "true".into()));
        s.stop().unwrap();
        h.until("out", |h| h.ask("loaded") == "false");
        assert!(!held_in(h.child.id()) && !used_in(h.child.id()));
    }
}

/// One build of the library in an Explorer, and three loads that use its contents.
#[test]
fn an_explorer_gets_one_build_and_few_loads() {
    let mut h = Host::new("right", &["--xaml"]);
    let aligned = Config { align: 0, ..thick(0) };
    for n in 0..5 {
        let (s, rx) = h.load(aligned);
        if n < 3 {
            known(&s, ALL);
        } else {
            let Event::Unable(why) = wait_for(&rx, |e| *e != Event::Healthy) else { panic!("load {n}") };
            assert!(why.contains("next time you sign in"), "{why}");
            assert_eq!(h.ask("hooked"), "true", "the rest of it works");
        }
        s.stop().unwrap();
        h.until("let go", |h| !held_in(h.child.id()));
    }
    // Ace Rig was updated.
    let other = h.dir.join("other.dll");
    std::fs::write(&other, [std::fs::read(dll()).unwrap(), vec![0]].concat()).unwrap();
    let opt = Options { dll: other.clone(), ..h.options() };
    let Err(Refusal::Failed(why)) = Session::start(&h.target(), &opt, aligned, |_| {}) else { panic!() };
    assert!(why.contains("next time you sign in") && h.ask("hooked") == "false", "{why}");
    // The next Explorer starts afresh.
    let h = Host::new("right", &["--xaml"]);
    let s = Session::start(&h.target(), &Options { dll: other, ..h.options() }, aligned, |_| {}).unwrap();
    known(&s, ALL);
    s.stop().unwrap();
}

/// Explorer never forgets a size of ours. The library keeps the bar and its strip at Windows'
/// own, however it was told to go, for as long as Explorer runs.
#[test]
fn it_holds_the_taskbars_own_size_until_explorer_closes() {
    for edge in ["left", "top", "right", "bottom"] {
        for way in ["stop", "event", "OFF", "panic", "killed", "withdrawn"] {
            let what = format!("{edge}, {way}");
            let mut h = Host::new(edge, &[]);
            let own = h.rect();
            let e = geom::edge_of(own, Rect::new(0, 0, 2560, 1440)).unwrap();
            let strip = |h: &Host| geom::inset(stand_in_work(h.window() as usize).unwrap(), SCREEN, e);
            let mut rig = (way == "killed").then(|| Rig::new(&h, &[]));
            let mut s = rig.is_none().then(|| Session::start(&h.target(), &h.options(), thick(100), |_| {}).unwrap());
            h.until("wider", |h| h.rect() != own);
            set_stand_in_work(h.window() as usize, geom::with_inset(SCREEN, SCREEN, e, 48), false);
            eventually("its strip", || strip(&h) == 100);
            match way {
                "stop" => s.take().unwrap().stop().unwrap(),
                "event" => drop(unsafe { SetEvent(stop_event(h.child.id()).unwrap().0) }),
                "OFF" => std::fs::write(h.dir.join("OFF"), "").unwrap(),
                "panic" => drop(unsafe { PostMessageW(h.window(), Messages::register().tick, 0xDEAD, 0) }),
                "killed" => rig.as_mut().unwrap().kill(),
                _ => s.as_ref().unwrap().apply(thick(0)).unwrap(),
            }
            h.until("its own size", |h| h.rect() == own);
            if way != "withdrawn" {
                h.until("out", |h| h.is_out());
            }
            assert_eq!(h.ask("belief"), "100", "{what}");
            // Whatever makes Explorer lay its taskbar out again.
            for again in ["home", "claim", "home-move", "show 0", "show 1", "claim"] {
                if again == "claim" {
                    set_stand_in_work(h.window() as usize, SCREEN, true);
                } else {
                    h.ask(again);
                }
                for _ in 0..10 {
                    assert!(h.rect() == own, "{what}, {again}: {:?}", h.rect());
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
            eventually("its own strip", || strip(&h) == 48);
            std::thread::sleep(Duration::from_millis(500));
            assert_eq!((h.rect(), strip(&h), h.is_whole(), h.ask("visible")), (own, 48, true, "true".into()), "{what}");
        }
    }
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
fn a_slow_death_or_a_hang_during_the_load_trips_the_guard() {
    for how in ["--die-slowly", "--hang-on-attach"] {
        let h = Host::new("right", &[how]);
        dll(); // Building it takes time of its own.
        let begun = Instant::now();
        let Err(Refusal::Tripped(why)) = Session::start(&h.target(), &h.options(), thick(100), |_| {}) else { panic!("{how}") };
        assert!(why.contains("stopped responding") && begun.elapsed() < Duration::from_secs(6), "{how}: {why}");
        assert!(h.has_file("tripped"), "{how}");
        // Ace Rig starts again, and finds a healthy taskbar.
        let mut next = Host::new("right", &[]);
        let opt = Options { dir: h.dir.clone(), ..next.options() };
        assert!(matches!(Session::start(&next.target(), &opt, thick(100), |_| {}), Err(Refusal::Tripped(_))), "{how}: it stays off");
        assert_eq!(next.ask("loaded"), "false");
    }
}

#[test]
fn a_load_that_was_given_up_does_not_start_later() {
    let mut h = Host::new("right", &[]);
    std::fs::write(h.dir.join("TEST-SLOW-START"), "").unwrap();
    assert!(matches!(Session::start(&h.target(), &h.options(), thick(100), |_| {}), Err(Refusal::Tripped(_))));
    // The answer comes once the library has got to its check.
    assert_eq!((h.ask("hooked"), h.rect()), ("false".into(), NATIVE));
    h.until("out", |h| h.is_out());
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!((h.ask("hooked"), h.rect()), ("false".into(), NATIVE));
}

#[test]
fn a_crash_just_after_leaving_trips_the_guard() {
    let mut h = Host::new("right", &[]);
    let (s, rx) = h.load(thick(100));
    wait_for(&rx, |e| *e == Event::Healthy);
    assert!(!h.has_file("attempt"));
    s.stop().unwrap();
    h.say("crash");
    assert!(matches!(wait_for(&rx, |_| true), Event::Tripped(_)));
    assert!(h.has_file("tripped"));

    // Closed the ordinary way in that time, it is no crash.
    let mut h = Host::new("right", &[]);
    let (s, rx) = h.load(thick(100));
    wait_for(&rx, |e| *e == Event::Healthy);
    s.stop().unwrap();
    assert!(h.has_file("attempt"));
    h.say("exit 1");
    eventually("settled", || !h.has_file("attempt"));
    assert!(!h.has_file("tripped"));

    // And during it: the taskbar goes away while it is asked to put everything back.
    let mut h = Host::new("right", &[]);
    let (s, rx) = h.load(thick(100));
    wait_for(&rx, |e| *e == Event::Healthy);
    h.say("hang 700");
    h.say("crash");
    let _ = s.stop();
    assert!(matches!(wait_for(&rx, |_| true), Event::Tripped(_)));
    assert!(h.has_file("tripped"));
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

/// That is no trip, and the user is told which file does it.
fn kept_off(h: &Host, file: &str) {
    let Err(Refusal::Failed(why)) = Session::start(&h.target(), &h.options(), thick(100), |_| {}) else { panic!() };
    assert!(why.contains(&h.dir.join(file).display().to_string()), "{why}");
    assert!(!h.has_file("tripped"));
}

#[test]
fn kill_switches_work() {
    let mut h = Host::new("right", &[]);
    let (_s, rx) = h.load(thick(100));
    h.until("wider", |h| h.rect() == WIDE);
    let stop = stop_event(h.child.id()).unwrap();
    unsafe { SetEvent(stop.0) };
    assert!(matches!(wait_for(&rx, |e| *e != Event::Healthy), Event::Left(_)));
    h.until("out", |h| h.is_out());
    assert_eq!(h.rect(), NATIVE);
    drop(stop);

    let mut h = Host::new("right", &[]);
    let (_s, rx) = h.load(thick(100));
    h.until("wider", |h| h.rect() == WIDE);
    std::fs::write(h.dir.join("OFF.txt"), "").unwrap();
    assert!(matches!(wait_for(&rx, |e| *e != Event::Healthy), Event::Left(_)));
    h.until("out", |h| h.is_out());
    assert_eq!(h.rect(), NATIVE);
    kept_off(&h, "OFF.txt");
}

/// Ace Rig as a process of its own, and a view of its load that outlives it.
struct Rig {
    child: Child,
    view: Block,
}

#[link(name = "ntdll")]
extern "system" {
    fn NtSuspendProcess(process: HANDLE) -> i32;
}

impl Rig {
    fn new(h: &Host, more: &[&str]) -> Rig {
        let mut child = Command::new(HOST).arg("owner").arg(&h.class).arg(h.child.id().to_string()).arg(&h.dir).arg(dll()).args(more).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let number = line.trim().strip_prefix("loaded ").unwrap_or_else(|| panic!("{line}")).parse().unwrap();
        Rig { child, view: open_of(h.child.id(), number).unwrap() }
    }
    fn kill(&mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
    }
    fn freeze(&self) {
        use std::os::windows::io::AsRawHandle;
        assert_eq!(unsafe { NtSuspendProcess(self.child.as_raw_handle() as HANDLE) }, 0);
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn ace_rig_being_killed_puts_the_bar_back() {
    let mut h = Host::new("right", &[]);
    let mut rig = Rig::new(&h, &[]);
    h.until("wider", |h| h.rect() == WIDE);
    eventually("the work area follows", || rig.view.work() == h.work(100));
    rig.kill();
    h.until("out", |h| h.is_out());
    assert_eq!(h.rect(), NATIVE);
    assert_eq!(rig.view.work(), h.work(48));
}

#[test]
fn someone_watches_when_ace_rig_is_killed() {
    for (last, crash) in [("crash", true), ("exit 1", false), ("rect", false)] {
        let mut h = Host::new("right", &[]);
        let mut rig = Rig::new(&h, &[]);
        eventually("healthy", || !h.has_file("attempt"));
        h.until("wider", |h| h.rect() == WIDE);
        let (dir, taskbar, id) = (h.dir.clone(), h.child.id(), rig.child.id());
        let guard = std::thread::spawn(move || {
            let f = Follower::follow(&dir, id, || Some(taskbar));
            f.see_off(Duration::from_millis(1500));
        });
        std::thread::sleep(Duration::from_millis(300));
        if crash {
            // While it is leaving or just after: both are ours.
            h.say("hang 500");
            rig.kill();
            eventually("on record", || h.has_file("attempt"));
            h.say(last);
        } else {
            rig.kill();
            h.until("out", |h| h.is_out());
            eventually("on record", || h.has_file("attempt"));
            std::thread::sleep(Duration::from_millis(200));
            h.say(last);
        }
        guard.join().unwrap();
        assert_eq!((h.has_file("tripped"), h.has_file("attempt")), (crash, false), "{last}");
    }
}

#[test]
fn a_taskbar_that_a_dead_ace_rig_had_hidden_comes_back() {
    // At rest it is a hidden window in its place; caught sliding, it is off its place.
    for slid in [None, Some(2520), Some(2560)] {
        let mut h = Host::new("right", &[]);
        // While Ace Rig hides it, it never has a size of ours.
        let mut rig = Rig::new(&h, &["plain"]);
        std::thread::sleep(Duration::from_millis(1200));
        h.ask("correcting 0");
        match slid {
            Some(x) => slide(&h, x, SWP_NOSENDCHANGING),
            None => drop(h.ask("show 0")),
        }
        rig.view.set_work(SCREEN);
        std::thread::sleep(Duration::from_millis(1200));
        assert_eq!(rig.view.work(), SCREEN);
        rig.kill();
        h.until("out", |h| h.is_out());
        assert_eq!((h.rect(), h.ask("visible")), (NATIVE, "true".into()), "{slid:?}");
        assert_eq!(rig.view.work(), h.work(48), "{slid:?}");
    }
    // Asked to leave by an Ace Rig that is there, it stays as Ace Rig has it.
    let mut h = Host::new("right", &[]);
    let (s, _rx) = h.load(thick(0));
    h.ask("show 0");
    s.stop().unwrap();
    assert_eq!(h.ask("visible"), "false");
}

/// What Ace Rig's own guard process does may come first. The end is the same.
#[test]
fn it_agrees_with_the_guard_that_was_quicker() {
    let mut h = Host::new("right", &[]);
    let mut rig = Rig::new(&h, &[]);
    eventually("the work area follows", || rig.view.work() == h.work(100));
    h.ask("show 0");
    rig.view.set_work(SCREEN);
    // Busy, so that the library cannot act yet.
    h.say("hang 1500");
    std::thread::sleep(Duration::from_millis(100));
    rig.kill();
    // The guard shows the taskbar and keeps free what it measures now.
    unsafe { ShowWindowAsync(h.window(), SW_SHOWNA) };
    rig.view.set_work(h.work(100));
    assert_eq!(h.read(), "ok");
    h.until("out", |h| h.is_out());
    assert_eq!((h.rect(), h.ask("visible"), rig.view.work()), (NATIVE, "true".into(), h.work(48)));
}

#[test]
fn the_kill_switches_need_no_ace_rig() {
    for file in [true, false] {
        // Frozen: it neither acts nor ends.
        let mut h = Host::new("right", &[]);
        let rig = Rig::new(&h, &[]);
        h.until("wider", |h| h.rect() == WIDE);
        rig.freeze();
        h.ask("show 0");
        let stop = stop_event(h.child.id()).unwrap();
        if file {
            std::fs::write(h.dir.join("OFF"), "").unwrap();
        } else {
            unsafe { SetEvent(stop.0) };
        }
        h.until("out", |h| h.is_out());
        assert_eq!((h.rect(), h.ask("visible")), (NATIVE, "true".into()), "file: {file}");

        // Gone, while the taskbar was busy; then both say the same.
        let mut h = Host::new("right", &[]);
        let mut rig = Rig::new(&h, &[]);
        h.until("wider", |h| h.rect() == WIDE);
        h.say("hang 1500");
        rig.kill();
        let stop = stop_event(h.child.id()).unwrap();
        if file {
            std::fs::write(h.dir.join("OFF"), "").unwrap();
        } else {
            unsafe { SetEvent(stop.0) };
        }
        assert_eq!(h.read(), "ok");
        h.until("out", |h| h.is_out());
        assert_eq!(h.rect(), NATIVE);
        if file {
            kept_off(&h, "OFF");
        }
    }
}

#[test]
fn it_does_not_fight_for_the_work_area_for_ever() {
    let h = Host::new("right", &[]);
    let (s, _rx) = h.load(thick(100));
    let mut taken = 0;
    let mut quiet_since = Instant::now();
    let end = Instant::now() + Duration::from_secs(40);
    while quiet_since.elapsed() < Duration::from_secs(3) {
        assert!(Instant::now() < end, "still fighting after {taken}");
        if s.work_area() == h.work(100) {
            taken += 1;
            s.set_work_area(h.work(48));
            quiet_since = Instant::now();
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!((5..=12).contains(&taken), "{taken}");
    // A change of ours is a new start.
    s.apply(thick(120)).unwrap();
    eventually("the work area follows", || s.work_area() == h.work(120));
    s.stop().unwrap();
    assert_eq!(place_of(&h), NATIVE);
}

/// Moves the bar on the pretend screen as Explorer does, at its own thickness.
fn dock_at(h: &mut Host, r: Rect) {
    assert_eq!(h.ask(&format!("native {} {} {} {}", r.l, r.t, r.r, r.b)), "ok");
}

/// Explorer leaves strips of ours behind, and these come after the bar has moved on.
#[test]
fn no_strip_stays_on_any_edge_that_was_left() {
    use geom::{with_inset, Edge};
    let far = |w: usize, all: &[(Edge, i32)]| {
        set_stand_in_work(w, all.iter().fold(SCREEN, |a, (e, px)| with_inset(a, SCREEN, *e, *px)), false);
    };
    // Twice in a moment.
    let mut h = Host::new("right", &[]);
    let (_s, _rx) = h.load(thick(100));
    let w = h.window() as usize;
    eventually("wider", || stand_in_work(w) == Some(h.work(100)));
    dock_at(&mut h, at_edge("bottom", 48));
    dock_at(&mut h, at_edge("left", 48));
    far(w, &[(Edge::Right, 100), (Edge::Bottom, 100), (Edge::Left, 48)]);
    eventually("only the new one", || stand_in_work(w) == Some(with_inset(SCREEN, SCREEN, Edge::Left, 100)));

    // To the bottom in two calls: its place first, still upright, then its size.
    let mut h = Host::new("right", &[]);
    let (_s, _rx) = h.load(thick(100));
    let w = h.window() as usize;
    eventually("wider", || stand_in_work(w) == Some(h.work(100)));
    dock_at(&mut h, Rect::new(0, 0, 48, 1440));
    dock_at(&mut h, at_edge("bottom", 48));
    far(w, &[(Edge::Right, 100), (Edge::Bottom, 48)]);
    eventually("only the new one", || stand_in_work(w) == Some(with_inset(SCREEN, SCREEN, Edge::Bottom, 100)));

    // Elsewhere for a moment only: what was taken away meanwhile comes back.
    dock_at(&mut h, at_edge("top", 48));
    eventually("none at the bottom", || geom::inset(stand_in_work(w).unwrap(), SCREEN, Edge::Bottom) == 0);
    dock_at(&mut h, at_edge("bottom", 48));
    eventually("there again", || stand_in_work(w) == Some(with_inset(SCREEN, SCREEN, Edge::Bottom, 100)));
    // Hiding gives that space away a moment later. It is not taken back.
    set_stand_in_work(w, SCREEN, false);
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(stand_in_work(w), Some(SCREEN), "given away");
}

/// Explorer may take the strip for any size it ever had from us.
#[test]
fn a_strip_for_an_earlier_size_is_put_right() {
    let h = Host::new("right", &[]);
    let (s, _rx) = h.load(thick(100));
    for px in [100, 80, 64] {
        s.apply(thick(px)).unwrap();
        eventually("its strip", || s.work_area() == h.work(px as i32));
    }
    for px in [100, 80] {
        set_stand_in_work(h.window() as usize, h.work(px), false);
        eventually("put right", || s.work_area() == h.work(64));
    }
    set_stand_in_work(h.window() as usize, h.work(77), false);
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(s.work_area(), h.work(77), "somebody else's");
}

fn place_of(h: &Host) -> Rect {
    let r = unsafe {
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        GetWindowRect(h.window(), &mut r);
        r
    };
    Rect::new(r.left - SCREEN.l, r.top - SCREEN.t, r.right - SCREEN.l, r.bottom - SCREEN.t)
}

#[test]
fn a_panic_inside_ends_the_load_and_nothing_else() {
    let mut h = Host::new("right", &[]);
    let (_s, rx) = h.load(thick(100));
    h.until("wider", |h| h.rect() == WIDE);
    unsafe { PostMessageW(h.window(), Messages::register().tick, 0xDEAD, 0) };
    assert!(matches!(wait_for(&rx, |e| *e != Event::Healthy), Event::Tripped(_)));
    h.until("out", |h| h.is_out());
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
    h.until("out", |h| h.is_out());
    assert_eq!(h.rect(), NATIVE);
}

#[test]
fn it_waits_for_an_open_menu_before_it_unloads() {
    let mut h = Host::new("right", &[]);
    let (s, _rx) = h.load(thick(0));
    // The menu's message loop runs inside a message that came through the library.
    h.say("modal 2500");
    std::thread::sleep(Duration::from_millis(300));
    let begun = Instant::now();
    s.stop().unwrap();
    assert!(begun.elapsed() > Duration::from_millis(1200), "it left under the menu: {:?}", begun.elapsed());
    assert_eq!(h.read(), "ok");
    h.until("out", |h| h.is_out());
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
        let (s, _rx) = h.load(thick(0));
        assert_eq!(h.ask("hooked"), "true");
        s.stop().unwrap();
        h.until("out", |h| h.is_out());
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
    odd.until("out", |h| h.is_out());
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
    h.ask("learns 0");
    h.ask("stubborn 1");
    let (_s, rx) = h.load(thick(100));
    let Event::Tripped(why) = wait_for(&rx, |e| *e != Event::Healthy) else { panic!() };
    assert!(why.contains("own size"), "{why}");
    h.until("out", |h| h.is_out());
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

#[test]
fn a_drag_that_ends_after_it_was_turned_off_leaves_no_size() {
    for cancelled in [false, true] {
        let mut h = Host::new("right", &[]);
        let (s, rx) = h.load(thick(64));
        h.until("64", |h| h.rect().w() == 64);
        let w = h.window();
        unsafe { SendMessageW(w, WM_NCLBUTTONDOWN, HTLEFT as WPARAM, point(SCREEN.l + 2498, SCREEN.t + 700)) };
        drag(&mut h, WM_MOUSEMOVE, 2434, 700);
        assert!(h.rect().w() > 100);
        // As when hiding is turned on. The drag is still going on when that is read.
        s.apply(Config { drag: false, ..thick(0) }).unwrap();
        h.ask("rect");
        if cancelled {
            unsafe { SendMessageW(w, WM_CANCELMODE, 0, 0) };
        } else {
            drag(&mut h, WM_LBUTTONUP, 2434, 700);
        }
        h.until("its own size", |h| h.rect() == NATIVE);
        assert!(!std::iter::from_fn(|| rx.recv_timeout(Duration::from_millis(500)).ok()).any(|e| matches!(e, Event::Resized(_))));
        assert_eq!(h.rect(), NATIVE);
        s.stop().unwrap();
    }
}

#[test]
fn its_own_place_follows_the_screen_while_it_has_our_size() {
    let mut h = Host::new("right", &[]);
    let (s, _rx) = h.load(thick(64));
    h.until("64", |h| h.rect().w() == 64);
    // Windows only ever repeats our size, now on a screen of another height.
    h.ask("remembers 1");
    h.ask("native 2512 0 2560 1080");
    h.until("shorter", |h| h.rect() == Rect::new(2496, 0, 2560, 1080));
    s.stop().unwrap();
    assert_eq!(h.rect(), Rect::new(2512, 0, 2560, 1080));
}

// ---- What can really be seen: the window's shape, and how far its contents reach

/// A thickness, from an edge's side of the pretend screen.
fn at_edge(edge: &str, thick: i32) -> Rect {
    match edge {
        "left" => Rect::new(0, 0, thick, 1440),
        "top" => Rect::new(0, 0, 2560, thick),
        "bottom" => Rect::new(0, 1440 - thick, 2560, 1440),
        _ => Rect::new(2560 - thick, 0, 2560, 1440),
    }
}

/// A place this deep in from the edge, 700 along it.
fn deep(edge: &str, depth: i32) -> (i32, i32) {
    match edge {
        "left" => (depth, 700),
        "top" => (700, depth),
        "bottom" => (700, 1440 - depth),
        _ => (2560 - depth, 700),
    }
}

const EDGES: [&str; 4] = ["right", "left", "bottom", "top"];

#[test]
fn all_of_a_wider_bar_shows_on_every_edge() {
    for (edge, more) in EDGES.into_iter().flat_map(|e| [(e, vec!["--xaml"]), (e, vec!["--xaml", "--nested"])]) {
        let mut h = Host::new(edge, &more);
        let was = h.ask("region");
        let (s, _rx) = h.load(thick(64));
        let good = |h: &mut Host, thick: i32| h.rect() == at_edge(edge, thick) && h.is_whole() && h.is_filled();
        h.until("64, all of it", |h| good(h, 64));
        for again in ["cut", "home", "home-move", "cut"] {
            h.ask(again);
            h.until(again, |h| good(h, 64));
        }
        // Dragged to 90.
        let w = h.window();
        let (x, y) = deep(edge, 61);
        let code = match edge {
            "left" => HTRIGHT,
            "top" => HTBOTTOM,
            "bottom" => HTTOP,
            _ => HTLEFT,
        };
        assert_eq!(hit(w, SCREEN.l + x, SCREEN.t + y), code as isize, "{edge}");
        unsafe { SendMessageW(w, WM_NCLBUTTONDOWN, code as WPARAM, point(SCREEN.l + x, SCREEN.t + y)) };
        for (m, d) in [(WM_MOUSEMOVE, 70), (WM_MOUSEMOVE, 87), (WM_LBUTTONUP, 87)] {
            let (x, y) = deep(edge, d);
            drag(&mut h, m, x, y);
            assert!(h.is_whole(), "{edge}, while dragging");
        }
        h.until("90, all of it", |h| good(h, 90));
        // Thinner than Windows' own as well.
        s.apply(thick(36)).unwrap();
        h.until("36", |h| good(h, 36));
        s.apply(Config::default()).unwrap();
        h.until("Windows' own", |h| good(h, 48) && h.ask("region") == was);
        s.apply(thick(64)).unwrap();
        h.until("64 again", |h| good(h, 64));
        s.stop().unwrap();
        for _ in 0..2 {
            assert_eq!((h.rect(), h.ask("region")), (at_edge(edge, 48), was.clone()), "{edge} {more:?}, gone");
            std::thread::sleep(Duration::from_millis(500));
        }
        assert!(h.is_filled());
    }
}

#[test]
fn a_dock_shows_on_every_edge_whatever_shape_windows_gives() {
    for edge in EDGES {
        let mut h = Host::new(edge, &["--xaml"]);
        let was = h.ask("region");
        let (s, _rx) = h.load(Config { dock: true, align: 1, gap: 8, radius: 18, ..thick(64) });
        known(&s, ALL);
        let long = if matches!(edge, "left" | "right") { 1440 } else { 2560 };
        let (a, b) = ((long - 444) / 2, (long + 444) / 2);
        let want = match edge {
            "left" => Rect::new(8, a, 72, b),
            "top" => Rect::new(a, 8, b, 72),
            "bottom" => Rect::new(a, 0, b, 64),
            _ => Rect::new(0, a, 64, b),
        };
        let good = |h: &mut Host| {
            let s = h.seen();
            h.rect() == at_edge(edge, 72) && h.is_filled() && [s.l - want.l, s.t - want.t, s.r - want.r, s.b - want.b].iter().all(|d| d.abs() <= 1)
        };
        h.until("a dock 64 thick, 8 clear of the edge", good);
        for again in ["cut", "home", "cut"] {
            h.ask(again);
            h.until(again, good);
        }
        s.stop().unwrap();
        assert_eq!((h.rect(), h.ask("region")), (at_edge(edge, 48), was), "{edge}");
    }
}

#[test]
fn every_way_out_leaves_the_right_shape() {
    for dock in [false, true] {
        for way in ["stop", "event", "OFF", "panic", "killed", "late"] {
            let mut h = Host::new("right", &["--xaml"]);
            let mut rig = None;
            let mut session = None;
            let mut keep = None;
            if way == "killed" {
                rig = Some(Rig::new(&h, if dock { &["dock"] } else { &[] }));
            } else {
                let (s, rx) = h.load(Config { dock, ..thick(100) });
                (session, keep) = (Some(s), Some(rx));
            }
            h.until("changed", |h| h.rect().w() >= 100 && h.is_dock() == dock && (dock || h.is_whole()));
            match way {
                "stop" => session.take().unwrap().stop().unwrap(),
                "event" => drop(unsafe { SetEvent(stop_event(h.child.id()).unwrap().0) }),
                "OFF" => std::fs::write(h.dir.join("OFF"), "").unwrap(),
                "panic" => drop(unsafe { PostMessageW(h.window(), Messages::register().tick, 0xDEAD, 0) }),
                "killed" => rig.as_mut().unwrap().kill(),
                // What Explorer does on the way arrives after the bar has gone back.
                _ => {
                    h.ask("late 1");
                    session.take().unwrap().stop().unwrap();
                }
            }
            h.until("unhooked", |h| h.is_out());
            for _ in 0..3 {
                assert_eq!((h.rect(), h.ask("region")), (NATIVE, "0 0 48 1440".into()), "{way}, dock: {dock}");
                std::thread::sleep(Duration::from_millis(250));
            }
            drop((session, keep));
        }
    }
}

#[test]
fn a_window_without_a_shape_has_none_afterwards_and_a_wrong_one_is_not_put_back() {
    let mut h = Host::new("right", &["--xaml", "--no-region"]);
    assert_eq!(h.ask("region"), "none");
    let (s, _rx) = h.load(Config { dock: true, ..thick(64) });
    h.until("a dock", |h| h.is_dock());
    s.apply(thick(64)).unwrap();
    h.until("a bar", |h| h.is_whole() && h.rect().w() == 64);
    s.stop().unwrap();
    assert_eq!(h.ask("region"), "none");

    // What an earlier version left behind: a part of the bar is cut away already.
    let mut h = Host::new("right", &["--xaml"]);
    let cut = unsafe { windows_sys::Win32::Graphics::Gdi::CreateRectRgn(16, 0, 64, 1440) };
    assert!(unsafe { SetWindowRgnOf(h.window(), cut) });
    assert!(!h.is_whole());
    let (s, _rx) = h.load(thick(64));
    h.until("64", |h| h.is_whole() && h.rect().w() == 64);
    s.stop().unwrap();
    assert!(h.rect() == NATIVE && h.is_whole());
}

/// The window belongs to another process, which has to do it.
#[allow(non_snake_case)]
unsafe fn SetWindowRgnOf(w: HWND, r: windows_sys::Win32::Graphics::Gdi::HRGN) -> bool {
    windows_sys::Win32::Graphics::Gdi::SetWindowRgn(w, r, 1) != 0
}

#[test]
fn shapes_are_not_leaked() {
    let mut h = Host::new("right", &["--xaml"]);
    let (s, _rx) = h.load(thick(64));
    h.until("64", |h| h.is_whole() && h.rect().w() == 64);
    let count = |h: &mut Host| h.ask("gdi").parse::<i32>().unwrap();
    let before = count(&mut h);
    for i in 0..200 {
        h.ask(if i % 2 == 0 { "cut" } else { "home" });
        std::thread::sleep(Duration::from_millis(50));
        s.apply(thick(64 + i % 3)).unwrap();
    }
    let after = count(&mut h);
    assert!((after - before).abs() <= 8, "{before} became {after}");
    s.stop().unwrap();
}

/// As seen on the real taskbar: 7 s after leaving, a third of it was still cut away.
#[test]
fn the_shape_of_the_wide_bar_does_not_stay_behind() {
    let mut h = Host::new("right", &["--xaml"]);
    let (s, _rx) = h.load(thick(64));
    h.until("64", |h| h.rect().w() == 64);
    std::thread::sleep(Duration::from_millis(500));
    s.stop().unwrap();
    assert_eq!((h.rect(), h.ask("region")), (NATIVE, "0 0 48 1440".into()));
}

#[test]
fn it_does_not_fight_for_the_shape_for_ever() {
    let mut h = Host::new("right", &["--xaml"]);
    let (_s, rx) = h.load(thick(64));
    h.until("64", |h| h.is_whole() && h.rect().w() == 64);
    for _ in 0..100 {
        h.ask("cut");
    }
    let Event::Tripped(why) = wait_for(&rx, |e| *e != Event::Healthy) else { panic!() };
    assert!(why.contains("own shape"), "{why}");
    h.until("unhooked", |h| h.is_out());
    h.ask("home");
    assert_eq!(h.rect(), NATIVE);
}

#[test]
fn it_lets_go_before_it_is_out_of_memory() {
    let mut h = Host::new("right", &["--xaml"]);
    let mut rig = Rig::new(&h, &["dock"]);
    h.until("a dock", |h| h.is_dock());
    let pid = h.child.id();
    assert!(held_in(pid));
    let begun = Instant::now();
    rig.kill();
    eventually("let go", || settled_in(pid));
    assert!(begun.elapsed() < Duration::from_secs(1), "{:?}", begun.elapsed());
    assert_eq!((h.rect(), h.is_whole()), (NATIVE, true), "only once all is put back");
    std::thread::sleep(Duration::from_secs(2));
    println!("two seconds later still in memory: {}", h.ask("loaded"));

    // The search for the elements hangs: that keeps it in memory, but nobody has to wait.
    let mut h = Host::new("right", &["--xaml"]);
    std::fs::write(h.dir.join("TEST-SLOW-XAML"), "").unwrap();
    let mut rig = Rig::new(&h, &[]);
    std::thread::sleep(Duration::from_millis(700));
    let begun = Instant::now();
    rig.kill();
    let pid = h.child.id();
    eventually("let go", || settled_in(pid));
    assert!(begun.elapsed() < Duration::from_secs(1), "{:?}", begun.elapsed());
    assert_eq!(h.ask("loaded"), "true");
}

#[test]
fn space_that_was_taken_back_many_times_is_put_right_later() {
    let mut h = Host::new("right", &[]);
    let (s, _rx) = h.load(thick(64));
    eventually("the work area follows", || s.work_area() == h.work(64));
    // Someone insists for a while, and then stops.
    let mut taken = 0;
    while taken < 10 {
        if s.work_area() == h.work(64) {
            s.set_work_area(h.work(48));
            taken += 1;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(h.rect().w(), 64);
    let begun = Instant::now();
    eventually("right again", || s.work_area() == h.work(64));
    println!("after {:?}", begun.elapsed());
    s.stop().unwrap();
}

/// Slides the bar to a place in so many milliseconds, in steps as Ace Rig makes them.
fn glide(h: &Host, from: i32, to: i32, ms: u64) {
    let begun = Instant::now();
    loop {
        let part = (begun.elapsed().as_millis() as f64 / ms as f64).min(1.0);
        slide(h, from + ((to - from) as f64 * part) as i32, SWP_NOSENDCHANGING);
        if part >= 1.0 {
            return;
        }
        std::thread::sleep(Duration::from_millis(8));
    }
}

#[test]
fn sliding_again_and_again_is_no_fight_for_the_shape() {
    for (dock, late, ms) in [(false, "late 0", 200), (false, "late 0", 600), (true, "late 0", 600), (false, "late 1", 600)] {
        let mut h = Host::new("right", &["--xaml"]);
        let (s, rx) = h.load(Config { dock, ..thick(100) });
        h.until("changed", |h| h.rect().w() >= 100 && h.is_dock() == dock);
        h.ask("correcting 0");
        h.ask(late);
        let l = h.rect().l;
        for _ in 0..10 {
            glide(&h, l, 2560, ms);
            glide(&h, 2560, l, ms);
        }
        let tripped: Vec<Event> = rx.try_iter().filter(|e| matches!(e, Event::Tripped(_))).collect();
        assert_eq!(tripped, [], "dock: {dock}, {late}, {ms} ms");
        assert_eq!(h.rect().l, l);
        h.until("the right shape at rest", |h| h.is_dock() == dock && (dock || h.is_whole()));
        h.ask("late 0");
        s.stop().unwrap();
        assert_eq!((h.rect(), h.ask("region")), (NATIVE, "0 0 48 1440".into()));
    }
}

// ---- Together with Ace Rig's hiding, which moves the bar from outside

fn slide(h: &Host, x: i32, flags: u32) {
    unsafe { SetWindowPos(h.window(), std::ptr::null_mut(), SCREEN.l + x, SCREEN.t, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | flags) };
}

#[test]
fn sliding_off_the_edge_goes_through() {
    let mut h = Host::new("right", &[]);
    h.ask("learns 0");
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
    let (s, _rx) = h.load(thick(0));
    std::thread::sleep(Duration::from_millis(1200));
    h.ask("show 0");
    s.set_work_area(SCREEN);
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(s.work_area(), SCREEN);
    s.stop().unwrap();
}

/// Without Ace Rig's help: shown with the size Explorer read while the library was there.
#[test]
fn shown_while_it_leaves_the_bar_does_not_get_our_size_again() {
    for edge in ["left", "top", "right", "bottom"] {
        for way in ["stop", "event", "OFF", "panic", "withdrawn"] {
            let mut h = Host::new(edge, &[]);
            let own = h.rect();
            let (s, _rx) = h.load(thick(100));
            h.until("wider", |h| h.rect() != own);
            h.ask("correcting 0");
            h.ask("remembers 1");
            h.ask("show 0");
            let mut s = Some(s);
            match way {
                "stop" => s.take().unwrap().stop().unwrap(),
                "event" => drop(unsafe { SetEvent(stop_event(h.child.id()).unwrap().0) }),
                "OFF" => std::fs::write(h.dir.join("OFF"), "").unwrap(),
                "panic" => drop(unsafe { PostMessageW(h.window(), Messages::register().tick, 0xDEAD, 0) }),
                _ => s.as_ref().unwrap().apply(thick(0)).unwrap(),
            }
            if way != "stop" {
                h.ask("show 1");
            }
            if way != "withdrawn" {
                h.until("unhooked", |h| h.is_out());
            }
            h.until("its own size", |h| h.rect() == own);
            std::thread::sleep(Duration::from_millis(300));
            assert_eq!(h.rect(), own, "{edge}, {way}");
        }
    }
}

/// 72 px were ours at 100 percent. At 150 they are Windows' own.
#[test]
fn a_size_of_ours_is_forgotten_when_the_scaling_changes() {
    let mut h = Host::new("right", &[]);
    let (s, _rx) = h.load(thick(72));
    h.until("72", |h| h.rect().w() == 72);
    h.ask("dpi 144");
    h.ask("native 2488 0 2560 1440");
    h.until("scaled", |h| h.rect().w() == 108);
    s.stop().unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(h.rect(), Rect::new(2488, 0, 2560, 1440));
}

/// Another program has hooked the taskbar over the library, which then has to stay.
#[test]
fn it_waits_quietly_when_it_cannot_leave() {
    let mut h = Host::new("right", &[]);
    let (s, _rx) = h.load(thick(0));
    let view = open_of(h.child.id(), s.number()).unwrap();
    h.ask("over 1");
    std::fs::write(h.dir.join("OFF"), "").unwrap();
    std::thread::sleep(Duration::from_millis(4500));
    // Whoever changes the space now is not corrected.
    view.set_work(h.work(100));
    let before: u32 = h.ask("asked").parse().unwrap();
    std::thread::sleep(Duration::from_secs(3));
    let asked = h.ask("asked").parse::<u32>().unwrap() - before;
    assert!((2..=4).contains(&asked), "asked {asked} times in 3 s");
    assert_eq!((view.work(), h.rect()), (h.work(100), NATIVE));
    h.ask("over 0");
    h.until("out", |h| h.is_out());
}

// ---- 4 to 6. What is inside the bar, on a real XAML island

use taskbar_hook::proto::{CAP_ALIGN, CAP_DOCK, CAP_KNOWN, CAP_MENU};

/// A thickness of its own is not asked for, nor the menu, unless a test does.
fn quiet() -> Config {
    Config { menu: false, ..Default::default() }
}

impl Host {
    /// An element's place in the island, its opacity, and whether its transform is untouched.
    fn look(&mut self, name: &str) -> (Vec<i32>, f64, bool) {
        let s = self.ask(&format!("look {name}"));
        let v: Vec<&str> = s.split(' ').collect();
        assert_eq!(v.len(), 6, "{s}");
        (v[..4].iter().map(|n| n.parse().unwrap()).collect(), v[4].parse().unwrap(), v[5] == "true")
    }
    /// A message to the window that Windows gives the island's pointer input to.
    fn input(&mut self, m: u32, wp: WPARAM, x: i32, y: i32) {
        assert_eq!(self.ask(&format!("input {m} {wp} {x} {y}")), "true");
    }
}

const RIGHT: WPARAM = 0x0020 << 16;

fn known(s: &Session, want: u32) {
    eventually("the elements are found", || s.caps() & CAP_KNOWN != 0);
    assert_eq!(s.caps() & (CAP_MENU | CAP_ALIGN | CAP_DOCK), want, "{}", s.remark());
}

const ALL: u32 = CAP_MENU | CAP_ALIGN | CAP_DOCK;

#[test]
fn right_click_on_empty_space_only() {
    let mut h = Host::new("right", &["--xaml"]);
    let ours = Config { claim: true, ..Config::default() };
    let (s, rx) = h.load(ours);
    known(&s, ALL);
    s.apply(Config { claim: true, ..thick(100) }).unwrap();
    let width = |h: &mut Host| h.look("Taskbar_TaskbarFrame").0[2];
    h.until("the elements fill a wider bar", |h| width(h) == 100 && h.look("SystemTray_SystemTrayFrame").0[2] == 100);
    s.apply(ours).unwrap();
    h.until("and a narrow one again", |h| width(h) == 48 && h.rect() == NATIVE);
    let click = |h: &mut Host, x: i32, y: i32| {
        h.input(WM_POINTERDOWN, RIGHT | 9, x, y);
        h.input(WM_POINTERUPDATE, RIGHT | 9, x, y);
        h.input(WM_POINTERUP, 9, x, y);
        rx.recv_timeout(Duration::from_millis(400)).ok()
    };
    let menu = |x: i32, y: i32| Some(Event::Menu { x: SCREEN.l + x, y: SCREEN.t + y });
    wait_for(&rx, |e| *e == Event::Healthy);
    assert_eq!(click(&mut h, 2530, 200), menu(2530, 200), "empty");
    assert_eq!(click(&mut h, 2530, 720), None, "an icon");
    assert_eq!(click(&mut h, 2530, 1430), None, "the tray");
    assert_eq!(click(&mut h, 2530, 1100), menu(2530, 1100), "empty again");
    h.ask("shift 1");
    assert_eq!(click(&mut h, 2530, 200), None, "with Shift it is Windows' own menu");
    h.ask("shift 0");
    // The taskbar's own menu is asked for by an event inside XAML, after the click.
    let contexts = |h: &mut Host, y: i32| {
        let before: i32 = h.ask("contexts").parse().unwrap();
        for (m, wp) in [(WM_POINTERDOWN, RIGHT | 9), (WM_POINTERUP, 9)] {
            h.input(m, wp, 2530, y);
        }
        assert_eq!(h.ask("context RootGrid"), "ok");
        h.ask("contexts").parse::<i32>().unwrap() - before
    };
    assert_eq!(contexts(&mut h, 200), 0, "ours: the taskbar is not asked");
    assert_eq!(contexts(&mut h, 720), 1, "an icon's");
    h.ask("shift 1");
    assert_eq!(contexts(&mut h, 200), 1, "with Shift");
    h.ask("shift 0");
    s.apply(Config::default()).unwrap();
    assert_eq!(contexts(&mut h, 200), 1, "only watched");
    while rx.recv_timeout(Duration::from_millis(300)).is_ok() {}
    assert_eq!(click(&mut h, 2530, 200), menu(2530, 200), "but still told");
    s.apply(ours).unwrap();
    // The same for ordinary mouse messages, where it can be seen that they get through.
    let w = h.window();
    let send = |m: u32, y: i32| unsafe { SendMessageW(w, m, 0, point(20, y)) };
    send(WM_RBUTTONDOWN, 200);
    send(WM_RBUTTONUP, 200);
    assert_eq!(h.ask("clicks"), "0");
    send(WM_RBUTTONDOWN, 720);
    send(WM_RBUTTONUP, 720);
    assert_eq!(h.ask("clicks"), "1");
    s.apply(Config::default()).unwrap();
    h.ask("rect");
    send(WM_RBUTTONDOWN, 200);
    send(WM_RBUTTONUP, 200);
    assert_eq!(h.ask("clicks"), "2", "only watched, so the taskbar gets it too");
    s.apply(Config { menu: false, ..ours }).unwrap();
    h.ask("rect");
    while rx.recv_timeout(Duration::from_millis(300)).is_ok() {}
    send(WM_RBUTTONDOWN, 200);
    send(WM_RBUTTONUP, 200);
    assert_eq!(h.ask("clicks"), "3", "switched off");
    assert!(rx.recv_timeout(Duration::from_millis(400)).is_err());
    s.stop().unwrap();
    assert_eq!(h.ask("context RootGrid"), "ok");
}

const PARTS: [&str; 6] = ["Taskbar_TaskbarFrame", "RootGrid", "TaskbarFrameRepeater", "SystemTray_SystemTrayFrame", "BackgroundFill", "Icon2"];

fn everything(h: &mut Host) -> String {
    let mut all: Vec<String> = ["rect", "bridge-at", "region", "visible", "moves"].iter().map(|q| h.ask(q)).collect();
    all.extend(PARTS.iter().map(|p| format!("{:?}", h.look(p))));
    all.join("; ")
}

#[test]
fn with_the_defaults_a_load_changes_nothing() {
    for edge in ["right", "bottom"] {
        let mut h = Host::new(edge, &["--xaml"]);
        // Its XAML window is not where one would expect it.
        h.ask("odd");
        std::thread::sleep(Duration::from_millis(300));
        let before = everything(&mut h);
        let (s, _rx) = h.load(Config::default());
        known(&s, ALL);
        let work = s.work_area();
        std::thread::sleep(Duration::from_millis(2500));
        assert_eq!(everything(&mut h), before, "{edge}, loaded");
        assert_eq!(s.work_area(), work);
        s.stop().unwrap();
        assert_eq!(everything(&mut h), before, "{edge}, and gone");
        // A change of ours puts the odd place back as well.
        let at = h.ask("bridge-at");
        let (s, _rx) = h.load(thick(100));
        h.until("the XAML fills it", |h| h.ask("bridge-at") == if edge == "right" { "0 0 100 1440" } else { "0 0 2560 100" });
        s.apply(Config::default()).unwrap();
        h.until("back", |h| h.ask("bridge-at") == at);
        s.apply(thick(100)).unwrap();
        h.until("and again", |h| h.ask("bridge-at") != at);
        s.stop().unwrap();
        assert_eq!(h.ask("bridge-at"), at, "{edge}");
    }
}

#[test]
fn one_step_that_fails_does_not_keep_the_others_from_it() {
    let mut h = Host::new("right", &["--xaml"]);
    let before: Vec<_> = PARTS.iter().map(|p| h.look(p)).collect();
    let (s, rx) = h.load(Config { dock: true, opacity: Some(40), align: 0, ..thick(80) });
    known(&s, ALL);
    h.until("a dock", |h| h.is_dock() && h.look("BackgroundFill").1 == 0.4);
    let tick = Messages::register().tick;
    // Dressing fails once: nothing may stay cut away.
    unsafe { SendMessageW(h.window(), tick, 0xDEAB, 0) };
    h.until("a dock again", |h| h.is_dock());
    unsafe { SendMessageW(h.window(), tick, 0xDEAC, 0) };
    s.stop().unwrap();
    assert_eq!((h.rect(), h.ask("region")), (NATIVE, "0 0 48 1440".into()));
    let mut wrong = 0;
    std::thread::sleep(Duration::from_millis(300));
    for (p, was) in PARTS.iter().zip(&before) {
        wrong += (h.look(p) != *was) as i32;
    }
    assert!(wrong <= 2, "only the one property that failed, and what is inside it: {wrong}");
    assert!(matches!(wait_for(&rx, |e| *e != Event::Healthy), Event::Tripped(_)), "and it is on record");
    assert!(h.has_file("tripped"));
}

#[test]
fn a_failed_dressing_shows_all_of_the_window() {
    let mut h = Host::new("right", &["--xaml"]);
    let (s, _rx) = h.load(Config { dock: true, ..thick(80) });
    known(&s, ALL);
    h.until("a dock", |h| h.is_dock());
    let tick = Messages::register().tick;
    let mut open = false;
    for _ in 0..5 {
        unsafe { SendMessageW(h.window(), tick, 0xDEAB, 0) };
        open |= h.is_whole();
        h.until("a dock again", |h| h.is_dock());
    }
    assert!(open);
    s.stop().unwrap();
}

#[test]
fn a_stuck_search_does_not_hold_up_the_kill_switch() {
    let mut h = Host::new("right", &["--xaml"]);
    std::fs::write(h.dir.join("TEST-SLOW-XAML"), "").unwrap();
    let (s, _rx) = h.load(thick(100));
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!((h.ask("hooked"), h.rect()), ("true".into(), NATIVE), "no other size before what is inside can follow");
    let begun = Instant::now();
    unsafe { SetEvent(stop_event(h.child.id()).unwrap().0) };
    h.until("back", |h| h.rect() == NATIVE && h.ask("hooked") == "false");
    assert!(begun.elapsed() < Duration::from_secs(2), "{:?}", begun.elapsed());
    std::thread::sleep(Duration::from_millis(3500).saturating_sub(begun.elapsed()));
    assert_eq!(h.ask("loaded"), "true", "the search is still in its code");
    drop(s);
    std::fs::remove_file(h.dir.join("TEST-SLOW-XAML")).unwrap();
    // Once it is back a new load works, whether or not the library had left.
    std::thread::sleep(Duration::from_secs(5));
    let (s, _rx) = h.load(Config { align: 0, ..thick(100) });
    known(&s, ALL);
    s.stop().unwrap();
    assert_eq!(h.rect(), NATIVE);
}

#[test]
fn ace_rig_being_killed_undoes_the_xaml_too() {
    let mut h = Host::new("right", &["--xaml"]);
    let before: Vec<_> = PARTS.iter().map(|p| h.look(p)).collect();
    let mut rig = Rig::new(&h, &["dock"]);
    h.until("a dock", |h| h.is_dock());
    h.input(WM_POINTERUPDATE, 1, 2530, 720);
    rig.kill();
    h.until("unhooked", |h| h.is_out());
    assert_eq!((h.rect(), h.ask("region")), (NATIVE, "0 0 48 1440".into()));
    h.until("everything as it was", |h| PARTS.iter().map(|p| h.look(p)).collect::<Vec<_>>() == before);
}

#[test]
fn icons_go_where_they_are_told_on_every_edge() {
    for (edge, vertical) in [("right", true), ("left", true), ("bottom", false), ("top", false)] {
        let mut h = Host::new(edge, &["--xaml"]);
        let before = h.look("TaskbarFrameRepeater");
        assert!(before.2);
        let length = if vertical { 1440 } else { 2560 };
        let (s, _rx) = h.load(Config { align: 0, ..quiet() });
        known(&s, ALL);
        let from = |h: &mut Host| h.look("TaskbarFrameRepeater").0[if vertical { 1 } else { 0 }];
        h.until("start", |h| from(h).abs() <= 1);
        s.apply(Config { align: 2, ..quiet() }).unwrap();
        h.until("end, before the tray", |h| (from(h) - (length - 200 - 220)).abs() <= 1);
        s.apply(Config { align: 1, ..quiet() }).unwrap();
        h.until("centre", |h| (from(h) - (length - 220) / 2).abs() <= 1);
        s.apply(quiet()).unwrap();
        h.until("as Windows has it", |h| h.look("TaskbarFrameRepeater") == before);
        s.apply(Config { align: 0, ..quiet() }).unwrap();
        h.until("start again", |h| from(h).abs() <= 1);
        s.stop().unwrap();
        assert_eq!(h.look("TaskbarFrameRepeater"), before, "{edge}");
    }
}

#[test]
fn a_dock_floats_is_short_and_goes_away_again() {
    let mut h = Host::new("right", &["--xaml"]);
    let parts = ["TaskbarFrameRepeater", "SystemTray_SystemTrayFrame", "BackgroundFill", "Icon2"];
    let before: Vec<_> = parts.iter().map(|p| h.look(p)).collect();
    let dock = Config { dock: true, thickness: 60, gap: 10, radius: 16, opacity: Some(40), ..quiet() };
    let (s, _rx) = h.load(dock);
    known(&s, ALL);
    // 60 and the gap of 10; five icons of 44, a tray of 200, and 8 around each.
    h.until("the window makes room", |h| h.rect() == Rect::new(2490, 0, 2560, 1440));
    let length = 220 + 200 + 24;
    let start = (1440 - length) / 2;
    let near = |h: &mut Host, l: i32, t: i32, r: i32, b: i32| {
        let s = h.ask("region");
        let v: Vec<i32> = s.split(' ').filter_map(|n| n.parse().ok()).collect();
        v.len() == 4 && v.iter().zip([l, t, r, b]).all(|(a, b)| (a - b).abs() <= 1)
    };
    h.until("its shape", |h| near(h, 0, start, 60, start + length));
    h.until("icons inside", |h| (h.look("TaskbarFrameRepeater").0[1] - (start + 8)).abs() <= 1);
    assert!((h.look("SystemTray_SystemTrayFrame").0[1] - (start + 8 + 220 + 8)).abs() <= 1);
    assert_eq!(h.look("BackgroundFill").1, 0.4);
    let middle = |h: &mut Host| {
        let r = h.look("Icon2").0;
        r[0] + r[2]
    };
    h.until("centred in what shows", |h| (middle(h) - 60).abs() <= 2);
    eventually("the work area follows", || s.work_area() == h.work(70));
    s.apply(Config { align: 0, ..dock }).unwrap();
    h.until("at the start", |h| near(h, 0, 10, 60, 10 + length));
    s.apply(Config { align: 2, ..dock }).unwrap();
    h.until("at the end", |h| near(h, 0, 1430 - length, 60, 1430));
    s.apply(quiet()).unwrap();
    h.until("a bar again", |h| h.rect() == NATIVE && h.is_whole());
    s.apply(dock).unwrap();
    h.until("a dock again", |h| near(h, 0, start, 60, start + length));
    s.stop().unwrap();
    assert_eq!((h.rect(), h.ask("region")), (NATIVE, "0 0 48 1440".into()));
    h.until("everything as it was", |h| parts.iter().map(|p| h.look(p)).collect::<Vec<_>>() == before);
}

#[test]
fn icons_grow_under_the_pointer() {
    let mut h = Host::new("right", &["--xaml"]);
    let before: Vec<_> = (0..5).map(|i| h.look(&format!("Icon{i}"))).collect();
    let (s, _rx) = h.load(Config { magnify: 150, ..quiet() });
    known(&s, ALL);
    h.input(WM_POINTERUPDATE, 1, 2530, 720);
    let tall = |h: &mut Host, i: i32| {
        let r = h.look(&format!("Icon{i}")).0;
        r[3] - r[1]
    };
    h.until("the middle one grows", |h| (tall(h, 2) - 66).abs() <= 1);
    let (a, b) = (tall(&mut h, 1), tall(&mut h, 0));
    assert!(a > 50 && a < 66 && b >= 44 && b < a, "{a} {b}");
    let mut last = -10000;
    for i in 0..5 {
        let r = h.look(&format!("Icon{i}")).0;
        assert!(r[1] >= last - 1, "they make room for each other");
        last = r[3];
    }
    h.input(WM_POINTERLEAVE, 1, 0, 0);
    h.until("back", |h| (0..5).map(|i| h.look(&format!("Icon{i}"))).collect::<Vec<_>>() == before);
    s.stop().unwrap();
}

#[test]
fn new_elements_are_found_again() {
    let mut h = Host::new("right", &["--xaml"]);
    let (s, _rx) = h.load(Config { align: 0, ..quiet() });
    known(&s, ALL);
    h.until("start", |h| h.look("TaskbarFrameRepeater").0[1] <= 1);
    assert_eq!(h.ask("renew"), "ok");
    h.until("start, on the new ones", |h| h.look("TaskbarFrameRepeater").0[1] <= 1);
    s.stop().unwrap();
    assert!(h.look("TaskbarFrameRepeater").2);
}

/// Explorer may replace a part of its elements, or take them away for a moment. What was done to
/// those that stay must not pass for their own afterwards.
#[test]
fn what_stays_of_the_elements_goes_back_in_the_end() {
    for more in [vec!["--xaml"], vec!["--xaml", "--nested"]] {
        for how in ["icons", "away", "both"] {
            for dock in [false, true] {
                let mut h = Host::new("right", &more);
                let (fixed, parts) = (h.ask("fixed"), PARTS.map(|p| h.look(p)));
                let (s, _rx) = h.load(Config { dock, opacity: Some(50), ..thick(80) });
                let good = move |h: &mut Host| h.rect().w() >= 80 && h.is_filled() && h.is_dock() == dock && h.look("BackgroundFill").1 == 0.5;
                h.until("changed", good);
                let was = h.look("TaskbarFrameRepeater").2;
                if how != "icons" {
                    assert_eq!(h.ask("contents 0"), "ok");
                    std::thread::sleep(Duration::from_millis(600));
                    assert!(!h.is_dock(), "nothing is cut away without knowing where the icons are");
                    assert_eq!(h.ask("contents 1"), "ok");
                }
                if how != "away" {
                    assert_eq!(h.ask("new-icons"), "ok");
                }
                h.until("changed again", move |h| good(h) && h.look("TaskbarFrameRepeater").2 == was);
                s.stop().unwrap();
                std::thread::sleep(Duration::from_millis(300));
                assert_eq!((h.rect(), h.ask("fixed")), (NATIVE, fixed), "{more:?}, {how}, dock: {dock}");
                assert_eq!(PARTS.map(|p| h.look(p)), parts, "{more:?}, {how}, dock: {dock}");
            }
        }
    }
}

/// Docked at every other edge in turn, with its elements laid out before or after the move.
#[test]
fn another_edge_leaves_nothing_of_the_old_direction() {
    let place = |h: &mut Host, edge: &str, first: bool| {
        let r = at_edge(edge, 48);
        if first {
            h.ask(&format!("native {} {} {} {}", r.l, r.t, r.r, r.b));
            std::thread::sleep(Duration::from_millis(400));
            assert_eq!(h.ask("turn"), "ok");
        } else {
            h.ask(&format!("native {} {} {} {}", r.l, r.t, r.r, r.b));
            assert_eq!(h.ask("turn"), "ok");
        }
    };
    for (more, dock) in [(vec!["--xaml"], false), (vec!["--xaml", "--nested"], false), (vec!["--xaml"], true)] {
        for from in EDGES {
            for to in EDGES.into_iter().filter(|e| *e != from) {
                let own = {
                    let mut h = Host::new(to, &more);
                    (h.rect(), h.ask("fixed"), PARTS.map(|p| h.look(p)))
                };
                let mut h = Host::new(from, &more);
                let (s, _rx) = h.load(Config { dock, ..thick(64) });
                let width = if dock { 72 } else { 64 };
                let good = |edge: &'static str| move |h: &mut Host| h.rect() == at_edge(edge, width) && h.is_filled() && h.is_dock() == dock && (dock || h.is_whole());
                h.until("changed", good(from));
                place(&mut h, to, from < to);
                h.until("the same there", good(to));
                s.stop().unwrap();
                std::thread::sleep(Duration::from_millis(300));
                assert_eq!((h.rect(), h.ask("fixed"), PARTS.map(|p| h.look(p))), own, "{more:?}, dock: {dock}, {from} to {to}");
            }
        }
    }
    // All the way round in one load.
    let mut h = Host::new("right", &["--xaml"]);
    let (fixed, was) = (h.ask("fixed"), h.ask("region"));
    let (s, _rx) = h.load(thick(64));
    for edge in ["bottom", "left", "top", "right"] {
        place(&mut h, edge, true);
        h.until(edge, |h| h.rect() == at_edge(edge, 64) && h.is_filled() && h.is_whole());
    }
    s.stop().unwrap();
    assert_eq!((h.rect(), h.ask("fixed"), h.ask("region")), (NATIVE, fixed, was));
}

/// 100, 125 and 150 percent.
const SCALINGS: [u32; 3] = [96, 120, 144];

/// What Ace Rig asks for with the dock on this edge: each way round has a size of its own.
fn dock_for(edge: &str) -> Config {
    Config { dock: true, align: 1, gap: 8, radius: 18, ..thick(dock_size(edge)) }
}
fn dock_size(edge: &str) -> u32 {
    if matches!(edge, "left" | "right") { 64 } else { 40 }
}

fn number_of(edge: &str) -> geom::Edge {
    geom::edge_of(at_edge(edge, 48), Rect::new(0, 0, 2560, 1440)).unwrap()
}

/// A dock `size` thick at 100 percent, `align`ed on a taskbar this long: what shows is where it
/// should be, its contents reach across it, and windows keep clear of it and of nothing else.
fn is_dock_at(h: &mut Host, dpi: u32, edge: &str, size: u32, length: i32, align: u32) -> bool {
    let px = |v: i32| geom::scale(v as u32, dpi);
    let (thick, gap) = (px(size as i32 + 8), px(8));
    let side = matches!(edge, "left" | "right");
    // Five icons of 44, a tray of 200, and 8 around each.
    let need = px(444);
    let a = match align {
        0 => gap,
        2 => length - gap - need,
        _ => (length - need) / 2,
    };
    let across = if matches!(edge, "left" | "top") { (gap, thick) } else { (0, thick - gap) };
    let want = if side { Rect::new(across.0, a, across.1, a + need) } else { Rect::new(a, across.0, a + need, across.1) };
    let r = at_edge(edge, thick);
    let r = if side { Rect { b: length, ..r } } else { Rect { r: length, ..r } };
    let s = h.seen();
    let near = |a: Rect, b: Rect| [a.l - b.l, a.t - b.t, a.r - b.r, a.b - b.b].iter().all(|d| d.abs() <= 2);
    let icons = h.look("TaskbarFrameRepeater").0;
    let inside = near(s, want) && icons[0] >= s.l - 1 && icons[1] >= s.t - 1 && icons[2] <= s.r + 1 && icons[3] <= s.b + 1;
    let filled = h.look("BackgroundFill").0;
    let work = stand_in_work(h.window() as usize).unwrap();
    h.rect() == r && inside && near(Rect::new(filled[0], filled[1], filled[2], filled[3]), Rect::new(0, 0, r.w(), r.h())) && work == geom::with_inset(SCREEN, SCREEN, number_of(edge), thick)
}

fn at_every_scaling(f: impl Fn(u32) + Sync) {
    std::thread::scope(|s| {
        for dpi in SCALINGS {
            let f = &f;
            s.spawn(move || f(dpi));
        }
    });
}

#[test]
fn no_test_gets_the_consent_for_the_real_taskbar() {
    assert!(taskbar_hook::control::LiveConsent::given().is_none());
}

#[test]
fn a_dock_works_on_every_edge_at_every_scaling() {
    at_every_scaling(|dpi| {
        for edge in EDGES {
            let what = format!("{edge} at {dpi}");
            let own = geom::scale(48, dpi);
            let mut h = Host::new(edge, &["--xaml", "--dpi", &dpi.to_string()]);
            let (fixed, was) = (h.ask("fixed"), h.ask("region"));
            let (s, rx) = h.load(dock_for(edge));
            let strip = geom::with_inset(SCREEN, SCREEN, number_of(edge), own);
            s.set_work_area(strip);
            let (size, side) = (dock_size(edge), matches!(edge, "left" | "right"));
            let long = if side { 1440 } else { 2560 };
            h.until(&what, |h| is_dock_at(h, dpi, edge, size, long, 1));
            for align in [0, 2, 1] {
                s.apply(Config { align, ..dock_for(edge) }).unwrap();
                h.until(&format!("{what}, aligned {align}"), |h| is_dock_at(h, dpi, edge, size, long, align));
            }
            // Dragged by its inner edge, 20 thicker.
            let w = h.window();
            let deep_px = |v: i32| deep(edge, geom::scale(v as u32, dpi) - 2);
            let (x, y) = deep_px(size as i32 + 8);
            let code = match edge {
                "left" => HTRIGHT,
                "top" => HTBOTTOM,
                "bottom" => HTTOP,
                _ => HTLEFT,
            };
            assert_eq!(hit(w, SCREEN.l + x, SCREEN.t + y), code as isize, "{what}");
            unsafe { SendMessageW(w, WM_NCLBUTTONDOWN, code as WPARAM, point(SCREEN.l + x, SCREEN.t + y)) };
            let (x, y) = deep_px(size as i32 + 28);
            for m in [WM_MOUSEMOVE, WM_LBUTTONUP] {
                drag(&mut h, m, x, y);
            }
            let Event::Resized(new) = wait_for(&rx, |e| *e != Event::Healthy) else { panic!("{what}") };
            assert!(new.abs_diff(size + 20) <= 1, "{what}: {new}");
            h.until(&format!("{what}, dragged"), |h| is_dock_at(h, dpi, edge, new, long, 1));
            // The taskbar gets shorter, as on another screen.
            let full = at_edge(edge, own);
            let short = if side { Rect { b: 1080, ..full } } else { Rect { r: 1920, ..full } };
            h.ask(&format!("native {} {} {} {}", short.l, short.t, short.r, short.b));
            h.until(&format!("{what}, shorter"), |h| is_dock_at(h, dpi, edge, new, long * 3 / 4, 1));
            h.ask(&format!("native {} {} {} {}", full.l, full.t, full.r, full.b));
            h.until(&format!("{what}, as long as before"), |h| is_dock_at(h, dpi, edge, new, long, 1));
            // A bar again, and in the end as Windows has it.
            s.apply(Config { dock: false, ..dock_for(edge) }).unwrap();
            h.until(&format!("{what}, a bar"), |h| h.rect() == at_edge(edge, geom::scale(size, dpi)) && h.is_whole());
            s.apply(dock_for(edge)).unwrap();
            h.until(&format!("{what}, again"), |h| is_dock_at(h, dpi, edge, size, long, 1));
            s.stop().unwrap();
            h.until("Windows' own", |h| h.rect() == at_edge(edge, own) && stand_in_work(h.window() as usize) == Some(strip));
            assert_eq!((h.ask("fixed"), h.ask("region")), (fixed, was), "{what}");
        }
    });
}

/// Each of the twelve ways, with the new size asked for just before the move, as Ace Rig does it.
/// The taskbar makes its new strip, but leaves the old one, whose thickness is not its own.
#[test]
fn a_dock_goes_from_any_edge_to_any_other() {
    at_every_scaling(|dpi| {
        let own = geom::scale(48, dpi);
        let args = ["--xaml", "--dpi", &dpi.to_string()];
        let long = |edge| if matches!(edge, "left" | "right") { 1440 } else { 2560 };
        for from in EDGES {
            for to in EDGES.into_iter().filter(|e| *e != from) {
                let what = format!("{from} to {to} at {dpi}");
                let fresh = {
                    let mut h = Host::new(to, &args);
                    std::thread::sleep(Duration::from_millis(200));
                    (h.rect(), h.ask("fixed"), h.ask("region"), PARTS.map(|p| h.look(p)))
                };
                let mut h = Host::new(from, &args);
                let (s, rx) = h.load(dock_for(from));
                s.set_work_area(geom::with_inset(SCREEN, SCREEN, number_of(from), own));
                h.until(&what, |h| is_dock_at(h, dpi, from, dock_size(from), long(from), 1));
                s.apply(dock_for(to)).unwrap();
                let r = at_edge(to, own);
                h.ask(&format!("native {} {} {} {}", r.l, r.t, r.r, r.b));
                let w = h.window() as usize;
                set_stand_in_work(w, geom::with_inset(stand_in_work(w).unwrap(), SCREEN, number_of(to), own), false);
                assert_eq!(h.ask("turn"), "ok");
                h.until(&format!("{what}, there"), |h| is_dock_at(h, dpi, to, dock_size(to), long(to), 1));
                std::thread::sleep(Duration::from_millis(700));
                assert!(is_dock_at(&mut h, dpi, to, dock_size(to), long(to), 1), "{what}, and it stays so");
                no_trouble(&rx);
                s.stop().unwrap();
                h.until(&format!("{what}, Windows' own"), |h| stand_in_work(h.window() as usize) == Some(geom::with_inset(SCREEN, SCREEN, number_of(to), own)));
                std::thread::sleep(Duration::from_millis(300));
                assert_eq!((h.rect(), h.ask("fixed"), h.ask("region"), PARTS.map(|p| h.look(p))), fresh, "{what}");
            }
        }
    });
}

#[test]
fn contents_that_do_not_follow_end_the_size() {
    // One cannot be made wider, the other is made narrow again all the time.
    for (more, say, words) in [(vec!["--xaml", "--bound"], "insist 0", "do not fill it"), (vec!["--xaml"], "insist 1", "its own size")] {
        for dock in [false, true] {
            let mut h = Host::new("right", &more);
            let (fixed, was) = (h.ask("fixed"), h.ask("region"));
            let (s, rx) = h.load(Config { dock, ..thick(64) });
            h.until("tried", |h| h.rect().w() >= 64);
            h.ask(say);
            let Event::Unable(why) = wait_for(&rx, |e| *e != Event::Healthy) else { panic!() };
            assert!(why.contains(words), "{why}");
            h.until("Windows' own", |h| h.rect() == NATIVE && h.ask("region") == was);
            eventually("the work area too", || s.work_area() == h.work(48));
            // It stays that way until another size is asked for.
            s.apply(Config { dock, opacity: Some(70), ..thick(64) }).unwrap();
            std::thread::sleep(Duration::from_millis(1500));
            assert_eq!((h.rect(), s.caps() & CAP_DOCK), (NATIVE, 0));
            assert_eq!(hit(h.window(), SCREEN.l + 2514, SCREEN.t + 700), HTCLIENT as isize, "nor can it be dragged");
            h.ask("insist 0");
            if say == "insist 1" {
                s.apply(Config { dock, ..thick(90) }).unwrap();
                assert_eq!(wait_for(&rx, |e| *e != Event::Healthy), Event::Able);
                h.until("this time it does", |h| h.rect().w() >= 90 && h.is_filled());
            }
            s.stop().unwrap();
            assert_eq!((h.rect(), h.ask("fixed"), h.ask("region")), (NATIVE, fixed, was), "{more:?}, dock: {dock}");
        }
    }
}

/// The contents are as wide as they were told, but XAML's own element around them is not.
#[test]
fn contents_that_are_cut_off_end_the_size() {
    let mut h = Host::new("right", &["--xaml"]);
    let fixed = h.ask("fixed");
    let (s, rx) = h.load(thick(64));
    h.until("64", |h| h.rect().w() == 64 && h.is_filled());
    std::thread::sleep(Duration::from_millis(500));
    no_trouble(&rx);
    assert_eq!(h.ask("bound 48"), "ok");
    let Event::Unable(why) = wait_for(&rx, |e| *e != Event::Healthy) else { panic!() };
    assert!(why.contains("do not fill it"), "{why}");
    h.until("Windows' own", |h| h.rect() == NATIVE);
    assert_eq!(h.ask("bound 0"), "ok");
    s.stop().unwrap();
    assert_eq!(h.ask("fixed"), fixed);
}

#[test]
fn an_element_that_never_filled_the_bar_need_not_do_so_now() {
    let mut h = Host::new("right", &["--xaml", "--inset"]);
    let (s, rx) = h.load(thick(64));
    h.until("64", |h| h.rect().w() == 64);
    let end = Instant::now() + Duration::from_secs(5);
    let mut remarks = Vec::new();
    while Instant::now() < end {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Event::Remark(r)) => remarks.push(r),
            Ok(e) => assert_eq!(e, Event::Healthy),
            Err(_) => {}
        }
    }
    assert_eq!(h.rect().w(), 64);
    assert!(remarks.iter().filter(|r| r.contains("size of their own")).count() == 1, "{remarks:?}");
    s.stop().unwrap();
}

fn no_trouble(rx: &mpsc::Receiver<Event>) {
    let bad: Vec<Event> = rx.try_iter().filter(|e| matches!(e, Event::Unable(_) | Event::Tripped(_))).collect();
    assert_eq!(bad, []);
}

/// As at every start: Ace Rig hides the taskbar first. Nobody lays a hidden one out, so its
/// contents follow only some time after it is shown.
#[test]
fn a_hidden_bar_is_not_judged() {
    for (off, invisible) in [(true, true), (false, true), (true, false)] {
        for dock in [false, true] {
            let what = format!("off: {off}, invisible: {invisible}, dock: {dock}");
            let mut h = Host::new("right", &["--xaml", "--bound"]);
            let (fixed, was) = (h.ask("fixed"), h.ask("region"));
            h.ask("correcting 0");
            if off {
                slide(&h, 2560, SWP_NOSENDCHANGING);
            }
            if invisible {
                h.ask("show 0");
            }
            let (s, rx) = h.load(Config { dock, ..thick(64) });
            let gap = if dock { 8 } else { 0 };
            h.until(&what, |h| h.rect().w() == 64 + gap);
            std::thread::sleep(Duration::from_millis(4500));
            // Another size while it is hidden.
            s.apply(Config { dock, ..thick(90) }).unwrap();
            h.until(&what, |h| h.rect().w() == 90 + gap);
            std::thread::sleep(Duration::from_millis(4500));
            no_trouble(&rx);
            if invisible {
                h.ask("show 1");
            }
            if off {
                glide(&h, 2560, 2470 - gap, 200);
            }
            std::thread::sleep(Duration::from_millis(1500));
            no_trouble(&rx);
            assert_eq!(h.ask("room 1000"), "ok");
            h.until(&what, |h| h.rect() == Rect::new(2470 - gap, 0, 2560, 1440) && h.is_filled() && h.is_dock() == dock);
            std::thread::sleep(Duration::from_millis(3500));
            no_trouble(&rx);
            assert_eq!(h.rect().w(), 90 + gap);
            s.stop().unwrap();
            h.ask("room 48");
            assert_eq!((h.rect(), h.ask("fixed"), h.ask("region")), (NATIVE, fixed, was), "{what}");
        }
    }
    // Once shown it is judged like any other.
    let mut h = Host::new("right", &["--xaml", "--bound"]);
    h.ask("show 0");
    let (_s, rx) = h.load(thick(64));
    h.until("64", |h| h.rect().w() == 64);
    std::thread::sleep(Duration::from_millis(3500));
    no_trouble(&rx);
    h.ask("show 1");
    let begun = Instant::now();
    assert!(matches!(wait_for(&rx, |e| *e != Event::Healthy), Event::Unable(_)));
    assert!(begun.elapsed() > Duration::from_millis(2500), "{:?}", begun.elapsed());
    h.until("Windows' own", |h| h.rect() == NATIVE);
}

/// Explorer lays its contents out anew when the size changes and when the bar moves.
#[test]
fn undoing_the_width_counts_only_while_the_bar_rests() {
    for slides in [false, true] {
        let mut h = Host::new("right", &["--xaml"]);
        let (s, rx) = h.load(thick(100));
        h.until("100", |h| h.rect() == WIDE && h.is_filled());
        h.ask("correcting 0");
        h.ask("insist 1");
        let begun = Instant::now();
        let mut i = 0;
        while begun.elapsed() < Duration::from_secs(8) {
            i += 1;
            if slides {
                glide(&h, 2460, 2560, 300);
                glide(&h, 2560, 2460, 300);
            } else {
                s.apply(thick(100 + i % 2 * 20)).unwrap();
                std::thread::sleep(Duration::from_millis(900));
            }
        }
        no_trouble(&rx);
        h.ask("insist 0");
        s.apply(thick(100)).unwrap();
        h.until("100", |h| h.rect() == WIDE && h.is_filled());
        s.stop().unwrap();
    }
}

#[test]
fn a_size_withdrawn_during_a_drag_goes_when_it_ends() {
    for end in [WM_LBUTTONUP, WM_CANCELMODE] {
        let mut h = Host::new("right", &["--xaml", "--bound"]);
        let (s, rx) = h.load(thick(64));
        h.until("64", |h| h.rect().w() == 64);
        unsafe { SendMessageW(h.window(), WM_NCLBUTTONDOWN, HTLEFT as WPARAM, point(SCREEN.l + 2498, SCREEN.t + 700)) };
        drag(&mut h, WM_MOUSEMOVE, 2472, 700);
        assert_eq!(h.rect().w(), 90);
        h.ask("correcting 0");
        // Held still, until Explorer does something that makes the library look.
        std::thread::sleep(Duration::from_millis(3300));
        h.ask("cut");
        assert!(matches!(wait_for(&rx, |e| *e != Event::Healthy), Event::Unable(_)));
        std::thread::sleep(Duration::from_millis(300));
        drag(&mut h, end, 2472, 700);
        h.until("Windows' own", |h| h.rect() == NATIVE && h.is_whole());
        s.stop().unwrap();
    }
}

/// The contents go away between the search and its answer. What it found is no use then.
#[test]
fn elements_that_are_gone_again_are_not_taken() {
    let mut told = 0;
    for delay in (0..10).map(|i| i * 100) {
        let mut h = Host::new("right", &["--xaml"]);
        let fixed = h.ask("fixed");
        let (s, _rx) = h.load(thick(80));
        std::thread::sleep(Duration::from_millis(delay));
        assert_eq!(h.ask("contents 0"), "ok");
        if s.caps() & CAP_KNOWN == 0 {
            told += 1;
            let end = Instant::now() + Duration::from_millis(1500);
            while Instant::now() < end {
                assert_eq!((s.caps() & CAP_KNOWN, h.rect()), (0, NATIVE), "gone after {delay} ms");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        assert_eq!(h.ask("contents 1"), "ok");
        h.until("found", |h| h.rect().w() == 80 && h.is_filled());
        s.stop().unwrap();
        assert_eq!((h.rect(), h.ask("fixed")), (NATIVE, fixed));
    }
    assert!(told > 2, "{told}");

    // Away at the very moment the answer comes.
    let mut h = Host::new("right", &["--xaml"]);
    let fixed = h.ask("fixed");
    h.ask("renewing 1");
    let (s, _rx) = h.load(thick(80));
    let end = Instant::now() + Duration::from_secs(4);
    while Instant::now() < end {
        assert_eq!((s.caps() & CAP_KNOWN, h.rect()), (0, NATIVE), "taken before it was loaded");
        std::thread::sleep(Duration::from_millis(20));
    }
    println!("{}", s.remark());
    h.ask("renewing 0");
    h.until("found", |h| h.rect().w() == 80 && h.is_filled());
    s.stop().unwrap();
    assert_eq!((h.rect(), h.ask("fixed")), (NATIVE, fixed));
}

/// A long drag never gives the elements time to follow.
#[test]
fn a_long_drag_is_no_failure() {
    let mut h = Host::new("right", &["--xaml"]);
    let (s, rx) = h.load(thick(100));
    h.until("100", |h| h.rect().w() == 100 && h.is_filled());
    unsafe { SendMessageW(h.window(), WM_NCLBUTTONDOWN, HTLEFT as WPARAM, point(SCREEN.l + 2462, SCREEN.t + 700)) };
    let begun = Instant::now();
    let mut i = 0;
    while begun.elapsed() < Duration::from_secs(5) {
        i += 1;
        drag(&mut h, WM_MOUSEMOVE, 2462 - i % 90, 700);
        std::thread::sleep(Duration::from_millis(5));
    }
    drag(&mut h, WM_LBUTTONUP, 2412, 700);
    h.until("150", |h| h.rect().w() == 150 && h.is_filled());
    assert!(!rx.try_iter().any(|e| matches!(e, Event::Unable(_) | Event::Tripped(_))));
    s.stop().unwrap();
    assert_eq!(h.rect(), NATIVE);
}

#[test]
fn a_file_keeps_it_out_of_the_xaml() {
    let mut h = Host::new("right", &["--xaml"]);
    std::fs::write(h.dir.join("NO-XAML"), "").unwrap();
    let (s, rx) = h.load(Config { dock: true, align: 0, ..thick(100) });
    known(&s, 0);
    let Event::Unable(why) = wait_for(&rx, |e| *e != Event::Healthy) else { panic!() };
    assert!(why.contains("NO-XAML"), "{why}");
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!((h.rect(), h.ask("region"), s.work_area()), (NATIVE, "0 0 48 1440".into(), h.work(48)), "all of it or nothing");
    assert_eq!(hit(h.window(), SCREEN.l + 2514, SCREEN.t + 700), HTCLIENT as isize, "nor can it be dragged");
    s.stop().unwrap();
    h.until("and it unloads", |h| h.is_out());
}

/// They were there once, so they are looked for again, whatever the last search ended with.
#[test]
fn elements_that_were_known_are_looked_for_again_later() {
    let mut h = Host::new("right", &["--xaml"]);
    let (s, _rx) = h.load(thick(80));
    h.until("found", |h| h.rect().w() == 80 && h.is_filled());
    std::fs::write(h.dir.join("NO-XAML"), "").unwrap();
    assert_eq!(h.ask("renew"), "ok");
    h.until("given up", |h| h.rect() == NATIVE);
    std::fs::remove_file(h.dir.join("NO-XAML")).unwrap();
    let begun = Instant::now();
    while !(h.rect().w() == 80 && h.is_filled()) {
        assert!(begun.elapsed() < Duration::from_secs(45), "never looked again");
        std::thread::sleep(Duration::from_millis(200));
    }
    s.stop().unwrap();
    assert_eq!(h.rect(), NATIVE);
}

#[test]
fn many_loads_with_xaml_leak_nothing() {
    let mut h = Host::new("right", &["--xaml"]);
    std::fs::write(h.dir.join("TEST-MANY-LOADS"), "").unwrap();
    let before = h.look("TaskbarFrameRepeater");
    let cycle = |h: &mut Host| {
        let (s, _rx) = h.load(Config { align: 0, ..thick(0) });
        known(&s, ALL);
        h.until("moved up", |h| h.look("TaskbarFrameRepeater") != before);
        s.stop().unwrap();
        h.until("laid out as before", |h| h.look("TaskbarFrameRepeater") == before);
    };
    for _ in 0..5 {
        cycle(&mut h);
    }
    let count: i32 = h.ask("handles").parse().unwrap();
    for _ in 0..50 {
        cycle(&mut h);
    }
    std::thread::sleep(Duration::from_millis(500));
    let after: i32 = h.ask("handles").parse().unwrap();
    // Fewer is fine: Windows ends threads of its own after a minute.
    assert!(after - count <= 5, "{count} handles became {after}; still loaded: {}", h.ask("loaded"));
    println!("handles {count} -> {after}, still loaded: {}", h.ask("loaded"));
}
