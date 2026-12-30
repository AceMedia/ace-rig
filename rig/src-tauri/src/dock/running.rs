//! Starts, watches and ends the dock, and sees to it that there is always a dock or a taskbar.
//!
//! A small thread of its own, the keeper, looks at the dock once a second while it is wanted. It
//! also has the emergency shortcut. It never takes the lock on the host or on the settings, nor
//! asks a window anything: what may wait is done on threads made for it.

use super::host::{Ask, Host, Orders};
use super::live::{due, note, Falls, Live};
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
/// A dock that took too long to open has had its second try.
static LATE: AtomicBool = AtomicBool::new(false);
static TRIAL: Mutex<Option<u64>> = Mutex::new(None);
const TRIAL_MS: u64 = 20_000;
/// The note is there.
static NOTED: AtomicBool = AtomicBool::new(false);
/// Another program has the emergency shortcut.
static TAKEN: AtomicBool = AtomicBool::new(false);
/// The key the shortcut is to have, and the one the keeper has registered now.
static KEY: AtomicU32 = AtomicU32::new(0);
static HELD: Mutex<Option<u32>> = Mutex::new(None);
/// The same for the shortcut that brings the dock out. 0 is none.
static REVEAL: AtomicU32 = AtomicU32::new(0);
static REVEAL_TAKEN: AtomicBool = AtomicBool::new(false);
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
    KEY.store(model::escape_key(&dock.escape), Ordering::SeqCst);
    REVEAL.store(keys::reveal_key(&dock.reveal), Ordering::SeqCst);
    poke();
    let orders = Orders { dock, times: bar::times(app) };
    match (&*host, on) {
        (Some((_, h)), true) => h.give(orders),
        (None, true) => {
            if let Err(e) = begin(app, &mut host, orders) {
                let was = locked(&ERROR).replace(e.clone());
                if was.as_ref() != Some(&e) {
                    log(&format!("it did not start: {e}"));
                }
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
                // Not in one line: that would hold the lock while it waits.
                let left = h.stop();
                locked(&LEFT).extend(left);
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
    if QUITTING.load(Ordering::SeqCst) {
        clear_note();
        return Err("Ace Rig is on its way out.".into());
    }
    let (id, kept) = (NEXT.fetch_add(1, Ordering::SeqCst), orders.dock.kept);
    let (asks, ends) = (app.clone(), app.clone());
    match Host::start(orders, source(), Arc::new(pc::Real::new(app)), move |a| answer(&asks, a), move || fell(&ends, id), poke) {
        Ok(h) => {
            // From here on it is watched. One that has ended meanwhile is found by the keeper.
            locked(&LIVE).put(id, h.pulse(), now_ms());
            *host = Some((id, h));
            *locked(&ERROR) = None;
            LATE.store(false, Ordering::SeqCst);
            if !kept {
                locked(&TRIAL).get_or_insert(now_ms() + TRIAL_MS);
            }
            poke();
            Ok(())
        }
        Err(f) => {
            locked(&LEFT).extend(f.left);
            clear_note();
            match once_more(f.late && kept, &LATE, now_ms()) {
                Some(at) => {
                    *locked(&RETRY) = Some(at);
                    Err(format!("The dock did not start: {}. It is tried once more in half a minute.", f.why))
                }
                None => Err(format!("The dock did not start: {}.", f.why)),
            }
        }
    }
}

/// When to try a dock again that took too long to open: once, and only one that was there before.
/// A first try has someone in front of it, who is told and can try again.
fn once_more(late: bool, had: &AtomicBool, now: u64) -> Option<u64> {
    (late && !had.swap(true, Ordering::SeqCst)).then_some(now + 30_000)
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
                let left = host.take().map(|(_, h)| h.stop()).unwrap_or_default();
                locked(&LEFT).extend(left);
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

/// The taskbar instead of the dock, now. Waits neither for the settings nor for the dock, so it
/// comes before anything that does.
fn let_go() {
    BLOCKED.store(true, Ordering::SeqCst);
    WANTED.store(false, Ordering::SeqCst);
    let dock = locked(&LIVE).take(None);
    settle();
    let Some((_, dock)) = dock else { return };
    dock.disarm();
    room::want(Vec::new());
    taskbar::set_tuck(taskbar::Tuck::No);
    taskbar::restore();
}

/// Turns the dock off for the user, also in the settings. `why` is shown on its page.
pub fn switch_off(app: &AppHandle, why: Option<String>) {
    let_go();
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
    *locked(&ERROR) = why.clone();
    apply(app);
    // A start that was under way has wiped it.
    *locked(&ERROR) = why;
    announce(app);
}

/// The user turned it on: a clean start, with 20 seconds of its own. Not if it was on already.
pub fn unblock(was_on: bool) {
    if was_on && !BLOCKED.load(Ordering::SeqCst) {
        return;
    }
    BLOCKED.store(false, Ordering::SeqCst);
    *locked(&FALLS) = Falls(0);
    LATE.store(false, Ordering::SeqCst);
    // The shortcut may have been pressed while the dock was starting, which set the time after it.
    (*locked(&ERROR), *locked(&TRIAL), *locked(&RETRY)) = (None, None, None);
}

/// The user turned it off.
pub fn turned_off() {
    (*locked(&ERROR), *locked(&TRIAL), *locked(&RETRY)) = (None, None, None);
}

/// The first try was answered with yes. False if that came too late.
pub fn kept() -> bool {
    if BLOCKED.load(Ordering::SeqCst) {
        return false;
    }
    *locked(&TRIAL) = None;
    true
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

/// Whether another program has the shortcut. While the dock is off nobody holds it here, so this
/// tries it for a moment.
pub fn key_taken(name: &str) -> bool {
    if wanted() {
        return TAKEN.load(Ordering::SeqCst);
    }
    const TRY: i32 = 2;
    let key = model::escape_key(name);
    let held = locked(&HELD);
    if *held == Some(key) {
        return false;
    }
    let free = register(TRY, key);
    if free {
        unsafe { UnregisterHotKey(std::ptr::null_mut(), TRY) };
    }
    !free
}

/// For the thread that calls it.
fn register(id: i32, key: u32) -> bool {
    unsafe { RegisterHotKey(std::ptr::null_mut(), id, MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT, key) != 0 }
}

/// Whether another program has the shortcut that brings the dock out. Known while the dock is on.
pub fn reveal_taken() -> bool {
    wanted() && REVEAL_TAKEN.load(Ordering::SeqCst)
}

/// Gives up the shortcut `held` for `want`, where that is free. Again each time while it is not.
fn hold_reveal(held: &mut u32, want: u32) -> bool {
    const ID: i32 = 3;
    unsafe {
        if *held != 0 && *held != want {
            UnregisterHotKey(std::ptr::null_mut(), ID);
            *held = 0;
        }
        if want != 0 && *held == 0 && RegisterHotKey(std::ptr::null_mut(), ID, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, want) != 0 {
            *held = want;
        }
    }
    *held != want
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
    const ID: i32 = 1;
    const LOOK_MS: u32 = 1000;
    session::watch(session_ends);
    unsafe {
        // Asking for a message gives the thread a queue, so that it can be woken.
        let mut m: MSG = std::mem::zeroed();
        PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
        KEEPER.store(GetCurrentThreadId(), Ordering::SeqCst);
    }
    let mut reveal = 0;
    loop {
        let taken = hold_reveal(&mut reveal, if wanted() { REVEAL.load(Ordering::SeqCst) } else { 0 });
        if REVEAL_TAKEN.swap(taken, Ordering::SeqCst) != taken {
            let app = app.clone();
            std::thread::spawn(move || announce(&app));
        }
        let want = wanted().then(|| KEY.load(Ordering::SeqCst));
        {
            let mut held = locked(&HELD);
            if held.is_some() && *held != want {
                unsafe { UnregisterHotKey(std::ptr::null_mut(), ID) };
                *held = None;
            }
            if let Some(key) = want {
                if held.is_none() && register(ID, key) {
                    *held = Some(key);
                }
                let taken = held.is_none();
                if TAKEN.swap(taken, Ordering::SeqCst) != taken {
                    drop(held);
                    say_taken(app, taken);
                }
            }
        }
        let (mut pressed, mut called) = (false, false);
        unsafe {
            MsgWaitForMultipleObjectsEx(0, std::ptr::null(), if want.is_some() { LOOK_MS } else { u32::MAX }, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            let mut m: MSG = std::mem::zeroed();
            while PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                let key = m.message == WM_HOTKEY;
                pressed |= key && m.wParam == ID as usize;
                called |= key && m.wParam != ID as usize;
                DispatchMessageW(&m);
            }
        }
        if pressed {
            emergency(app);
        } else if wanted() {
            if called {
                locked(&LIVE).call();
            }
            look(app);
        }
    }
}

/// The page shows whether the shortcut works. A dock that starts in the background, as at sign-in,
/// has no page to say so, and gets one notice.
fn say_taken(app: &AppHandle, taken: bool) {
    static SAID: AtomicBool = AtomicBool::new(false);
    let app = app.clone();
    std::thread::spawn(move || {
        announce(&app);
        let dock = saved(&app);
        // At a first try the question says it.
        if !taken || !dock.kept || SAID.swap(true, Ordering::SeqCst) {
            return;
        }
        let text = format!("Another program uses {}, so it does not turn the dock off. You can choose another shortcut on the Dock page.", dock.escape);
        log(&text);
        // Right after signing in, the taskbar may not take one yet.
        for _ in 0..3 {
            if crate::notify::say(&app, "The dock's emergency shortcut is taken", &text).is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_secs(10));
        }
    });
}

/// Windows is signing out, restarting or shutting down. That is no crash, however soon it comes.
fn session_ends() {
    QUITTING.store(true, Ordering::SeqCst);
    if NOTED.load(Ordering::SeqCst) {
        clear_note();
    }
}

/// Windows says that the session ends only to windows, and ends the program right after. So the
/// keeper has one, which is never shown.
mod session {
    use std::cell::Cell;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    thread_local!(static ENDS: Cell<Option<fn()>> = const { Cell::new(None) });

    unsafe extern "system" fn proc(w: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        // 0 when another program has stopped it.
        if m == WM_ENDSESSION && wp != 0 {
            if let Some(ends) = ENDS.get() {
                ends();
            }
            return 0;
        }
        DefWindowProcW(w, m, wp, lp)
    }

    /// Calls `ends` on this thread, which has to look at its messages. A window only for messages
    /// would not be told.
    pub fn watch(ends: fn()) -> HWND {
        ENDS.set(Some(ends));
        let class: Vec<u16> = "AceRigDockKeeper\0".encode_utf16().collect();
        unsafe {
            let own = GetModuleHandleW(std::ptr::null());
            let c = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: own, lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
            RegisterClassW(&c);
            CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, class.as_ptr(), std::ptr::null(), WS_POPUP, 0, 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut(), own, std::ptr::null())
        }
    }
}

/// The way back that needs no window, neither of Windows nor of ours.
fn emergency(app: &AppHandle) {
    let_go();
    // Whatever there was to let go of.
    taskbar::restore();
    let app = app.clone();
    std::thread::spawn(move || {
        let key = saved(&app).escape;
        switch_off(&app, Some(format!("You turned the dock off with {key}.")));
    });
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
    if due(&mut locked(&TRIAL), now, true) {
        let_go();
        let app = app.clone();
        std::thread::spawn(move || switch_off(&app, Some("The dock was turned off again, because \"Keep this dock?\" was not answered within 20 seconds.".into())));
    } else if due(&mut locked(&RETRY), now, !left_over()) {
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
        // The settings may be in use while they are written, so they are read where that may wait.
        Ask::Click(way) => {
            let app = app.clone();
            return click::play(way, move || {
                let state = app.state::<AppState>();
                let s = locked(&state.settings);
                s.click_sounds.then_some(s.click_volume)
            });
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_start_has_20_seconds_of_its_own() {
        // Pressed while the dock was starting: the start set the time after it was let go.
        BLOCKED.store(true, Ordering::SeqCst);
        *locked(&TRIAL) = Some(1);
        assert!(!kept(), "too late to keep it");
        unblock(false);
        assert_eq!(trial(), None);
        assert!(!BLOCKED.load(Ordering::SeqCst));
        // Turned on twice: the time goes on.
        *locked(&TRIAL) = Some(now_ms() + 5000);
        unblock(true);
        assert!(trial().is_some());
        assert!(kept() && trial().is_none());
    }

    #[test]
    fn a_dock_that_opens_too_late_is_tried_once_more() {
        let had = AtomicBool::new(false);
        assert_eq!(once_more(false, &had, 5), None, "another reason");
        let mut at = once_more(true, &had, 5);
        assert_eq!(at, Some(30_005));
        // The keeper's clock, and not before the threads of the first try have ended.
        assert!(!due(&mut at, 30_004, true) && !due(&mut at, 30_005, false) && due(&mut at, 30_005, true));
        assert_eq!(once_more(true, &had, 40_000), None, "once");
    }

    #[test]
    fn the_end_of_the_session_is_told_once_it_is_certain() {
        thread_local!(static TOLD: std::cell::Cell<u32> = const { std::cell::Cell::new(0) });
        crate::taskbar::stand_ins::on_private_desktop("dock-session", |_| {
            let w = session::watch(|| TOLD.set(TOLD.get() + 1));
            assert!(!w.is_null());
            unsafe {
                assert_eq!(IsWindowVisible(w), 0);
                assert_ne!(SendMessageW(w, WM_QUERYENDSESSION, 0, 0), 0, "it does not hold Windows up");
                SendMessageW(w, WM_ENDSESSION, 0, 0);
                assert_eq!(TOLD.get(), 0, "another program stopped it");
                SendMessageW(w, WM_ENDSESSION, 1, 0);
                assert_eq!(TOLD.get(), 1);
                DestroyWindow(w);
            }
        });
    }
}
