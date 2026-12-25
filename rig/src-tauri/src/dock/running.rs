//! Starts, watches and ends the dock, and sees to it that there is always a dock or a taskbar.
//!
//! A small thread of its own, the keeper, looks at the dock once a second while it is wanted. It
//! also has the emergency shortcut. It never takes the lock on the host or on the settings, nor
//! asks a window anything: what may wait is done on threads made for it.

use super::host::{Ask, Host, Orders};
use super::live::{note, Falls, Live};
use super::*;
use crate::dock_tray::{Options, TrayReader, TraySource};
use crate::taskbar::{self, now_ms};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicU64};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// The running dock with its number. Held while one starts or ends, which can take seconds.
static HOST: Mutex<Option<(u64, Host)>> = Mutex::new(None);
/// The same dock for a quick look. Never held for longer than that.
static LIVE: Mutex<Live> = Mutex::new(Live::new());
static NEXT: AtomicU64 = AtomicU64::new(1);
/// Threads of a dock that would not end. There is no new one before they have.
static LEFT: Mutex<Vec<JoinHandle<()>>> = Mutex::new(Vec::new());
static FALLS: Mutex<Falls> = Mutex::new(Falls(0));
static WANTED: AtomicBool = AtomicBool::new(false);
/// Turned off by Ace Rig or the shortcut. Only the user's own switch lifts it, even if the
/// settings could not be written.
static BLOCKED: AtomicBool = AtomicBool::new(false);
/// When to try again, on the `now_ms` clock, and when the first try ends without an answer.
static RETRY: Mutex<Option<u64>> = Mutex::new(None);
static TRIAL: Mutex<Option<u64>> = Mutex::new(None);
const TRIAL_MS: u64 = 20_000;
/// The note is there.
static NOTED: AtomicBool = AtomicBool::new(false);
/// Another program has the emergency shortcut.
static TAKEN: AtomicBool = AtomicBool::new(false);
static KEEPER: AtomicU32 = AtomicU32::new(0);

/// Where the tray icons come from. Another source takes its place here.
fn source() -> Arc<dyn TraySource> {
    Arc::new(TrayReader::start(Options::default()))
}

fn note_file() -> PathBuf {
    crate::data_dir().join("dock-trying")
}

fn clear_note() {
    NOTED.store(false, Ordering::SeqCst);
    note::clear(&note_file());
}

/// Notes whether the dock stands. The only place that does, always with the lock on `LIVE`, so it
/// cannot say yes to a dock that has gone. True when that has changed.
fn settle() -> bool {
    let live = locked(&LIVE);
    let now = live.stands() && WANTED.load(Ordering::SeqCst) && !BLOCKED.load(Ordering::SeqCst) && !QUITTING.load(Ordering::SeqCst);
    STANDS.swap(now, Ordering::SeqCst) != now
}

/// The taskbar follows, on a thread of its own: it asks Explorer things.
fn tell(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        if let Err(e) = bar::dock_changed(&app) {
            log(&format!("the taskbar did not follow: {e}"));
        }
        announce(&app);
    });
}

fn left_over() -> bool {
    let mut left = locked(&LEFT);
    left.retain(|t| !t.is_finished());
    !left.is_empty()
}

/// Makes what runs match what is saved.
pub fn apply(app: &AppHandle) {
    let mut host = locked(&HOST);
    let dock = saved(app);
    let on = dock.on && !QUITTING.load(Ordering::SeqCst) && !BLOCKED.load(Ordering::SeqCst);
    WANTED.store(on, Ordering::SeqCst);
    poke();
    let orders = Orders { dock, times: bar::times(app) };
    match (&*host, on) {
        (Some((_, h)), true) => h.give(orders),
        (None, true) => {
            if let Err(e) = begin(app, &mut host, orders) {
                log(&format!("it did not start: {e}"));
                *locked(&ERROR) = Some(e);
            }
            settle();
        }
        (Some(_), false) => {
            // The taskbar first, so there is always one of the two.
            locked(&LIVE).take(None);
            settle();
            room::want(Vec::new());
            if !QUITTING.load(Ordering::SeqCst) {
                let _ = bar::dock_changed(app);
            }
            if let Some((_, h)) = host.take() {
                locked(&LEFT).extend(h.stop());
            }
            clear_note();
        }
        (None, false) => {
            settle();
        }
    }
    drop(host);
    if QUITTING.load(Ordering::SeqCst) {
        return;
    }
    if let Err(e) = bar::dock_changed(app) {
        log(&format!("the taskbar did not follow: {e}"));
    }
}

fn begin(app: &AppHandle, host: &mut Option<(u64, Host)>, orders: Orders) -> Result<(), String> {
    // Nothing starts without the one that brings the taskbar back and has the shortcut.
    ensure_keeper(app).map_err(|e| format!("The dock did not start: {e}."))?;
    let begun = Instant::now();
    while left_over() {
        if begun.elapsed() > Duration::from_secs(2) {
            *locked(&RETRY) = Some(now_ms() + 2000);
            return Err("The dock from before has stopped answering and has not ended yet. It is tried again once it has.".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    note::write(&note_file()).map_err(|e| format!("The dock did not start: {e}."))?;
    NOTED.store(true, Ordering::SeqCst);
    let (id, kept) = (NEXT.fetch_add(1, Ordering::SeqCst), orders.dock.kept);
    let (asks, ends) = (app.clone(), app.clone());
    match Host::start(orders, source(), move |a| answer(&asks, a), move || fell(&ends, id), poke) {
        Ok(h) => {
            // From here on it is watched. One that has ended meanwhile is found by the keeper.
            locked(&LIVE).put(id, h.pulse(), now_ms());
            *host = Some((id, h));
            *locked(&ERROR) = None;
            if !kept {
                locked(&TRIAL).get_or_insert(now_ms() + TRIAL_MS);
            }
            poke();
            Ok(())
        }
        Err(f) => {
            locked(&LEFT).extend(f.left);
            clear_note();
            Err(format!("The dock did not start: {}.", f.why))
        }
    }
}

/// The dock `id` ended by itself or hangs. The taskbar comes back first. Then the dock is tried
/// again a few times. Called on the dock's own thread too, so it does not wait.
fn fell(app: &AppHandle, id: u64) {
    let Some((_, dock)) = locked(&LIVE).take(Some(id)) else { return };
    dock.disarm();
    settle();
    room::want(Vec::new());
    let app = app.clone();
    std::thread::spawn(move || {
        let _ = bar::dock_changed(&app);
        {
            let mut host = locked(&HOST);
            if host.as_ref().is_some_and(|h| h.0 == id) {
                locked(&LEFT).extend(host.take().map(|(_, h)| h.stop()).unwrap_or_default());
            }
        }
        if QUITTING.load(Ordering::SeqCst) {
            return;
        }
        if locked(&FALLS).again() {
            *locked(&RETRY) = Some(now_ms() + 2000);
            announce(&app);
        } else {
            let why = locked(&ERROR).clone().unwrap_or_default();
            switch_off(&app, Some(format!("The dock was turned off, because it ended by itself three times. {why}")));
        }
        poke();
    });
}

/// Turns the dock off for the user, also in the settings. `why` is shown on its page.
pub fn switch_off(app: &AppHandle, why: Option<String>) {
    BLOCKED.store(true, Ordering::SeqCst);
    settle();
    (*locked(&TRIAL), *locked(&RETRY)) = (None, None);
    if let Some(w) = &why {
        log(w);
    }
    let saved = update(app, |d| {
        d.on = false;
        Ok(())
    });
    if let Err(e) = saved {
        log(&format!("that it is off could not be saved: {e}"));
    }
    *locked(&ERROR) = why;
    apply(app);
    announce(app);
}

/// The user turned it on: a clean start.
pub fn unblock() {
    BLOCKED.store(false, Ordering::SeqCst);
    *locked(&FALLS) = Falls(0);
    (*locked(&ERROR), *locked(&RETRY)) = (None, None);
}

/// The user turned it off.
pub fn turned_off() {
    (*locked(&ERROR), *locked(&TRIAL), *locked(&RETRY)) = (None, None, None);
}

/// The first try was answered with yes.
pub fn kept() {
    *locked(&TRIAL) = None;
}

/// How many seconds are left to answer "Keep this dock?".
pub fn trial() -> Option<u64> {
    locked(&TRIAL).map(|end| end.saturating_sub(now_ms()).div_ceil(1000))
}

pub fn wanted() -> bool {
    WANTED.load(Ordering::SeqCst)
}

pub fn bare() -> bool {
    locked(&LIVE).bare()
}

pub fn key_taken() -> bool {
    TAKEN.load(Ordering::SeqCst)
}

/// When Ace Rig starts.
pub fn start(app: &AppHandle) {
    let dock = saved(app);
    if !dock.on {
        note::clear(&note_file());
        return;
    }
    let why = if note::there(&note_file()) {
        Some("The dock is off, because Ace Rig ended unexpectedly soon after the dock had started. You can turn it on again.")
    } else if !dock.kept {
        Some("The dock is off, because Ace Rig ended before you had answered \"Keep this dock?\".")
    } else {
        None
    };
    if why.is_some() {
        // At once, so that nothing starts it meanwhile.
        BLOCKED.store(true, Ordering::SeqCst);
    }
    let app = app.clone();
    std::thread::spawn(move || match why {
        Some(w) => switch_off(&app, Some(w.into())),
        None => {
            apply(&app);
            announce(&app);
        }
    });
}

/// On the way out. The caller has set `QUITTING`.
pub fn stop() {
    WANTED.store(false, Ordering::SeqCst);
    locked(&LIVE).take(None);
    settle();
    if NOTED.load(Ordering::SeqCst) {
        clear_note();
    }
    // Without waiting for a change that is under way: `bar::stop` still has to come.
    let host = HOST.try_lock().ok().and_then(|mut h| h.take());
    if let Some((_, h)) = host {
        h.stop();
    }
}

// ---------- the keeper ----------

/// Something changed that it should look at now.
fn poke() {
    let t = KEEPER.load(Ordering::SeqCst);
    if t != 0 {
        unsafe { PostThreadMessageW(t, WM_NULL, 0, 0) };
    }
}

fn ensure_keeper(app: &AppHandle) -> Result<(), String> {
    static UP: Mutex<bool> = Mutex::new(false);
    let mut up = locked(&UP);
    if !*up {
        let app = app.clone();
        std::thread::Builder::new().name("dock-keeper".into()).spawn(move || keep(&app)).map_err(|e| format!("nothing could watch over it ({e})"))?;
        *up = true;
    }
    Ok(())
}

/// Never ends. While the dock is off it sleeps without a timer, and has no shortcut.
fn keep(app: &AppHandle) {
    const KEY: i32 = 1;
    const D: u32 = b'D' as u32;
    const LOOK_MS: u32 = 1000;
    unsafe {
        // Asking for a message gives the thread a queue, so that it can be woken.
        let mut m: MSG = std::mem::zeroed();
        PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
        KEEPER.store(GetCurrentThreadId(), Ordering::SeqCst);
    }
    let mut have = false;
    loop {
        let want = wanted();
        if want && !have {
            have = unsafe { RegisterHotKey(std::ptr::null_mut(), KEY, MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT, D) } != 0;
            if TAKEN.swap(!have, Ordering::SeqCst) == have {
                tell(app);
            }
        } else if !want && have {
            unsafe { UnregisterHotKey(std::ptr::null_mut(), KEY) };
            have = false;
        }
        let mut pressed = false;
        unsafe {
            MsgWaitForMultipleObjectsEx(0, std::ptr::null(), if want { LOOK_MS } else { u32::MAX }, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            let mut m: MSG = std::mem::zeroed();
            while PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                pressed |= m.message == WM_HOTKEY;
            }
        }
        if pressed {
            emergency(app);
        } else if wanted() {
            look(app);
        }
    }
}

/// The way back that needs no window, neither of Windows nor of ours.
fn emergency(app: &AppHandle) {
    BLOCKED.store(true, Ordering::SeqCst);
    WANTED.store(false, Ordering::SeqCst);
    let dock = locked(&LIVE).take(None);
    if let Some((_, d)) = dock {
        d.disarm();
    }
    settle();
    room::want(Vec::new());
    // Straight to it, before anything that could wait for the settings or for the dock.
    taskbar::restore();
    let app = app.clone();
    std::thread::spawn(move || switch_off(&app, Some(format!("You turned the dock off with {ESCAPE}."))));
}

fn look(app: &AppHandle) {
    let now = now_ms();
    let (lost, over) = {
        let mut live = locked(&LIVE);
        (live.lost(now), live.over())
    };
    if let Some(id) = lost {
        if !over {
            log("it does not answer any more");
            *locked(&ERROR) = Some("The dock stopped answering.".into());
        }
        fell(app, id);
    }
    if settle() {
        tell(app);
    }
    let age = locked(&LIVE).age(now);
    if let Some(age) = age {
        locked(&FALLS).stood(age);
        if age >= note::KEPT_MS && NOTED.load(Ordering::SeqCst) {
            clear_note();
        }
    }
    let due = |when: &Mutex<Option<u64>>| locked(when).take_if(|t| now >= *t).is_some();
    if due(&TRIAL) {
        let app = app.clone();
        std::thread::spawn(move || switch_off(&app, Some("The dock was turned off again, because \"Keep this dock?\" was not answered within 20 seconds.".into())));
    } else if due(&RETRY) {
        let app = app.clone();
        std::thread::spawn(move || {
            apply(&app);
            announce(&app);
        });
    }
}

// ---------- what the dock asks for ----------

fn answer(app: &AppHandle, a: Ask) {
    let done = match a {
        Ask::Problem(e) => {
            log(&e);
            *locked(&ERROR) = Some(e);
            return announce(app);
        }
        Ask::Pin(p) => update(app, |d| {
            if !d.pins.iter().any(|x| apps::same(&x.id, &p.id)) {
                d.pins.push(p);
            }
            Ok(())
        }),
        Ask::Unpin(id) => update(app, |d| {
            d.pins.retain(|p| !apps::same(&p.id, &id));
            Ok(())
        }),
    };
    if let Err(e) = done {
        *locked(&ERROR) = Some(e);
    }
    // The worker thread asks, and `apply` talks to it.
    let app = app.clone();
    std::thread::spawn(move || {
        apply(&app);
        announce(&app);
    });
}
