//! What is dimmed while dialogs of this and of another program come and go, on a private
//! desktop the user never sees. Nothing comes to the front there by itself, so each step says
//! what Windows would have in front. The shades are real ones, and are watched all along.

use super::super::live::{below, engine_with, join_desktop, private, Own};
use super::super::style::live::Other;
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;

fn rig(tools: &[&str]) -> Engine {
    let mut e = engine_with(tools);
    e.dim_alpha = None;
    e.calm.animated = || true;
    e
}

/// The engine's own round for a while, with `front` in front.
fn live_on(e: &mut Engine, ms: u64, front: Win) {
    let until = Instant::now() + Duration::from_millis(ms);
    let mut m: MSG = unsafe { std::mem::zeroed() };
    e.sync(front);
    while Instant::now() < until {
        while unsafe { PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
            match m.message {
                WM_SYNC => e.sync(front),
                WM_TIMER if e.is_quick(m.wParam) => e.beat(front),
                WM_TIMER => e.sync(front),
                _ => {
                    unsafe { DispatchMessageW(&m) };
                }
            }
        }
        std::thread::sleep(Duration::from_millis(3));
    }
}

fn shades(e: &Engine) -> Vec<Win> {
    e.dims.values().map(|d| d.over.0).collect()
}

fn alpha(w: Win) -> u8 {
    if !shown(w) {
        return 0;
    }
    fade_now(w).ok().flatten().map_or(0, |f| f.1)
}

thread_local! {
    static TOLD: RefCell<Vec<(u32, Win)>> = const { RefCell::new(Vec::new()) };
}

unsafe extern "system" fn tell(_: HWINEVENTHOOK, event: u32, w: HWND, object: i32, _: i32, _: u32, _: u32) {
    if object == OBJID_WINDOW {
        TOLD.with(|t| t.borrow_mut().push((event, w as Win)));
    }
}

/// Watches the shades in two ways: another thread looks at them all the time, and Windows tells
/// of each one that is hidden, shown or closed.
struct Watch {
    shades: Vec<Win>,
    over: Arc<AtomicBool>,
    looker: Option<std::thread::JoinHandle<(u32, u8)>>,
    hook: HWINEVENTHOOK,
}

impl Watch {
    fn new(e: &Engine) -> Watch {
        let (shades, over) = (shades(e), Arc::new(AtomicBool::new(false)));
        let (mine, stop) = (shades.clone(), over.clone());
        let looker = std::thread::spawn(move || {
            join_desktop();
            // It has to look all the time. On a busy PC a thread like any other waits its turn,
            // and then it has looked too seldom to say what the shades did.
            unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };
            let (mut looks, mut least) = (0, 255);
            while !stop.load(Ordering::SeqCst) {
                least = mine.iter().map(|w| alpha(*w)).fold(least, u8::min);
                looks += 1;
                std::thread::sleep(Duration::from_millis(1));
            }
            (looks, least)
        });
        TOLD.take();
        let hook = unsafe { SetWinEventHook(EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, std::ptr::null_mut(), Some(tell), 0, GetCurrentThreadId(), WINEVENT_OUTOFCONTEXT) };
        Watch { shades, over, looker: Some(looker), hook }
    }

    /// The least dark any shade was, and what happened to the shades, in order.
    fn end(mut self) -> (u8, Vec<u32>) {
        self.over.store(true, Ordering::SeqCst);
        let (looks, least) = self.looker.take().unwrap().join().unwrap();
        println!("{looks} looks, never below {least}");
        assert!(looks > 20);
        unsafe { UnhookWinEvent(self.hook) };
        (least, TOLD.take().into_iter().filter(|t| self.shades.contains(&t.1)).map(|t| t.0).collect())
    }
}

fn enable(w: Win, on: bool) {
    unsafe { EnableWindow(w as HWND, on as i32) };
}

/// From the top: each of these is above the next, and the shade is below them all.
fn lit(e: &Engine, all: &[Win]) -> bool {
    all.windows(2).all(|p| below(p[0], p[1])) && shades(e).iter().all(|s| below(all[all.len() - 1], *s))
}

/// Which window the border is around.
fn bordered(e: &Engine, w: Win) -> bool {
    let s = &e.border.as_ref().unwrap().strips[0];
    shown(s.0) && below(w, s.0) && bounds(s.0).zip(frame(w)).is_some_and(|(s, f)| s.0 < f.0 && s.0 > f.0 - 60 && s.1 < f.1 && s.1 > f.1 - 60)
}

fn dialog(behind: Win, late: u64) -> Own {
    Own::of("#32770", behind, late, WS_EX_DLGMODALFRAME, WS_POPUP | WS_CAPTION | WS_SYSMENU, (320, 320, 620, 520), true)
}

#[test]
fn no_dialog_lets_the_light_in() {
    private(|| {
        let mut other = Other::new();
        let app = other.open("plain");
        let mut e = rig(&["border", "dim"]);
        live_on(&mut e, 500, app);
        let full = e.darkest();
        assert!(full > 0 && !shades(&e).is_empty() && shades(&e).iter().all(|s| alpha(*s) == full));
        assert!(lit(&e, &[app]) && bordered(&e, app));
        let watch = Watch::new(&e);

        // One of the program itself, with nothing in front for a moment before and after.
        let t = Instant::now();
        enable(app, false);
        live_on(&mut e, 120, 0);
        assert!(bordered(&e, app), "the border waits too");
        let d = other.open(&format!("owned {app} 0"));
        live_on(&mut e, 200, d);
        println!("a dialog of the stand-in took {:?}", t.elapsed());
        assert!(lit(&e, &[d, app]) && bordered(&e, d));
        enable(app, true);
        other.open(&format!("shut {d}"));
        live_on(&mut e, 120, 0);
        assert!(lit(&e, &[app]) && bordered(&e, app), "back to its owner at once");
        live_on(&mut e, 100, app);

        // One of this program that belongs to a window of the other.
        let d = dialog(app, 0);
        assert_ne!(owner(d.w).0, owner(app).0);
        live_on(&mut e, 200, d.w);
        assert!(lit(&e, &[d.w, app]));
        drop(d);
        live_on(&mut e, 100, 0);
        live_on(&mut e, 100, app);

        // A slow one: first nothing, then a window that is not to be seen yet.
        enable(app, false);
        live_on(&mut e, 700, 0);
        let d = other.open(&format!("owned {app} 900"));
        assert!(!shown(d));
        live_on(&mut e, 600, d);
        assert!(!shown(d) && lit(&e, &[app]));
        live_on(&mut e, 700, d);
        assert!(shown(d) && lit(&e, &[d, app]) && bordered(&e, d));

        // More of them, one from the other, and closed again one by one.
        let d2 = dialog(d, 0);
        live_on(&mut e, 60, 0);
        live_on(&mut e, 80, d2.w);
        let d3 = other.open(&format!("owned {} 0", d2.w));
        live_on(&mut e, 80, d3);
        assert!(lit(&e, &[d3, d2.w, d, app]));
        other.open(&format!("shut {d3}"));
        live_on(&mut e, 60, 0);
        assert!(bordered(&e, d2.w));
        live_on(&mut e, 60, d2.w);
        drop(d2);
        live_on(&mut e, 60, 0);
        assert!(bordered(&e, d));
        live_on(&mut e, 60, d);
        enable(app, true);
        other.open(&format!("shut {d}"));
        live_on(&mut e, 60, 0);
        live_on(&mut e, 100, app);
        assert!(lit(&e, &[app]) && bordered(&e, app));

        // A picker nobody owns, while the app waits for it.
        enable(app, false);
        let d = dialog(0, 0);
        live_on(&mut e, 200, d.w);
        assert!(lit(&e, &[d.w, app]), "the app stays lit");
        enable(app, true);
        drop(d);
        live_on(&mut e, 100, 0);
        live_on(&mut e, 100, app);

        // On to another window altogether.
        let next = Own::plain();
        unsafe { SetWindowPos(next.w as HWND, std::ptr::null_mut(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
        live_on(&mut e, 200, next.w);
        assert!(lit(&e, &[next.w]) && shades(&e).iter().all(|s| below(*s, app)), "the earlier one is dimmed");

        let (least, events) = watch.end();
        assert_eq!(least, full, "always as dark as it should be");
        assert!(events.is_empty(), "no shade was hidden, shown or closed: {events:x?}");
        e.undo_all();
        assert!(e.dims.is_empty() && e.quick == (0, 0) && e.hooks.is_empty());
    });
}

#[test]
fn only_the_dialog_is_lit_if_so_chosen() {
    private(|| {
        let app = Own::plain();
        let mut e = rig(&["dim"]);
        e.config.dim_family = false;
        live_on(&mut e, 300, app.w);
        let watch = Watch::new(&e);
        let d = dialog(app.w, 0);
        live_on(&mut e, 200, d.w);
        assert!(lit(&e, &[d.w]) && shades(&e).iter().all(|s| below(*s, app.w)));
        let (least, events) = watch.end();
        assert_eq!((least, events.len()), (e.darkest(), 0));
        e.undo_all();
    });
}

#[test]
fn the_shade_stays_for_menus_and_the_taskbar_and_fades_for_the_desktop() {
    private(|| {
        let app = Own::plain();
        let at = (420, 420, 560, 520);
        let make = |class: &str, behind: Win, ex: u32| Own::of(class, behind, 0, ex, WS_POPUP, at, true);
        let mut over: Vec<Own> = crate::dock::host::CLASSES.iter().map(|c| make(c, 0, WS_EX_TOPMOST)).collect();
        assert!(over.iter().all(|w| !is_app(w.w) && kind(w.w) == Kind::Over), "the dock is known by its own names");
        over.extend([
            make("ForegroundStaging", 0, WS_EX_TOPMOST),
            // Our pop-up, a tool window, and a drop-down of the app.
            make("AceRigToolsTest", 0, WS_EX_TOPMOST),
            make("AceRigToolsTest", 0, WS_EX_TOOLWINDOW),
            make("AceRigToolsTest", app.w, 0),
        ]);
        unsafe { SetWindowPos(app.w as HWND, std::ptr::null_mut(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
        let mut e = rig(&["border", "dim"]);
        live_on(&mut e, 300, app.w);
        let full = e.darkest();
        let watch = Watch::new(&e);
        for w in &over {
            live_on(&mut e, 500, w.w);
            assert!(lit(&e, &[app.w]) && bordered(&e, app.w), "{}", class(w.w));
        }
        let (least, events) = watch.end();
        assert_eq!((least, events), (full, Vec::new()));

        // The desktop is meant, but not before the grace is over. Then it goes bit by bit.
        let desktop = make("Progman", 0, WS_EX_TOOLWINDOW);
        live_on(&mut e, 150, desktop.w);
        let s = shades(&e)[0];
        assert_eq!(alpha(s), full);
        let mut steps = Vec::new();
        for _ in 0..60 {
            live_on(&mut e, 10, desktop.w);
            steps.push(alpha(s));
        }
        println!("{steps:?}");
        assert!(steps.windows(2).all(|p| p[0] >= p[1]) && steps.iter().any(|a| *a > 0 && *a < full) && !shown(s));
        assert!(!shown(e.border.as_ref().unwrap().strips[0].0));
        // Start on an empty desktop brings nothing back.
        live_on(&mut e, 100, over[0].w);
        assert!(!shown(s));

        // Back again bit by bit, or in one go with Windows' animations off.
        e.sync(app.w);
        assert!(alpha(s) < full);
        live_on(&mut e, 300, app.w);
        assert_eq!(alpha(s), full);
        e.calm.animated = || false;
        live_on(&mut e, 450, desktop.w);
        assert!(!shown(s));
        e.sync(app.w);
        assert_eq!(alpha(s), full);
        e.undo_all();
    });
}

#[test]
fn a_game_and_the_switch_clear_at_once() {
    private(|| {
        let app = Own::plain();
        let mut e = rig(&["dim"]);
        live_on(&mut e, 300, app.w);
        let game = Own::new(WS_EX_LAYERED | WS_EX_TRANSPARENT, WS_POPUP, monitors()[0].1, true);
        e.sync(0);
        assert!(shades(&e).iter().all(|s| shown(*s)));
        e.sync(game.w);
        assert!(shades(&e).iter().all(|s| !shown(*s)), "even in the middle of the grace");
        live_on(&mut e, 100, 0);
        assert!(shades(&e).iter().all(|s| !shown(*s)), "and nothing comes back by itself");
        drop(game);
        live_on(&mut e, 300, app.w);
        let all = shades(&e);
        assert!(all.iter().all(|s| shown(*s)));
        e.config.on.clear();
        e.sync(app.w);
        assert!(e.dims.is_empty() && all.iter().all(|s| !alive(*s)) && e.quick == (0, 0));
    });
}

#[test]
fn a_fade_goes_on_from_where_it_is() {
    assert_eq!(toward(0.0, 1.0, 0.0), 0.0);
    assert!((toward(0.0, 1.0, FADE / 2.0) - 0.5).abs() < 0.001);
    assert!((toward(0.5, 0.0, FADE / 4.0) - 0.25).abs() < 0.001);
    assert_eq!((toward(0.9, 1.0, FADE), toward(0.1, 0.0, FADE)), (1.0, 0.0));
    assert!((120.0..=150.0).contains(&FADE) && (250..=400).contains(&(GRACE.as_millis() as u32)));
    assert!(is_picker(r"C:\Windows\System32\PickerHost.exe") && !is_picker(r"C:\x\NotPickerHost.exe"));
}