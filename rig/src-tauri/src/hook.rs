//! The part of Ace Rig that works inside Explorer, seen from Ace Rig's side.
//!
//! Windows 11 refuses to resize its taskbar from outside, so a small library is loaded into
//! Explorer to do it. This module loads it, watches it and takes it out again. It is off
//! unless the user turns it on, and it must fail safe: see `HookStatus::Tripped`.

use serde::{Deserialize, Serialize};

/// Where the icons sit along the taskbar. On a side taskbar, Start is the top.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    /// Left as Windows places them.
    #[default]
    Windows,
    Start,
    Center,
    End,
}

/// The taskbar's shape. `Dock` floats clear of the edge, only as long as its icons need.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Shape {
    #[default]
    Bar,
    Dock,
}

/// How the taskbar looks. Sizes are pixels at 100% scaling.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Look {
    pub shape: Shape,
    /// Dock only: the space between the dock and the screen edge.
    pub gap: u32,
    /// Dock only: how round the corners are.
    pub radius: u32,
    /// How large an icon grows under the pointer, in percent. 100 turns it off.
    pub magnify: u32,
    /// The background's strength, in percent. None keeps Windows' own background.
    pub opacity: Option<u32>,
}

impl Default for Look {
    fn default() -> Self {
        Look { shape: Shape::Bar, gap: 8, radius: 16, magnify: 100, opacity: None }
    }
}

/// What the library is asked to do. The defaults leave the taskbar as Windows draws it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct HookConfig {
    /// Thickness in pixels at 100% scaling: width on a side taskbar. 0 keeps Windows' own.
    pub thickness: u32,
    pub align: Align,
    pub look: Look,
    /// The taskbar's inner edge can be dragged to resize it.
    pub drag_resize: bool,
    /// A right-click on an empty part of the taskbar opens Ace Rig's menu.
    pub context_menu: bool,
}

impl Default for HookConfig {
    fn default() -> Self {
        HookConfig { thickness: 0, align: Align::Windows, look: Look::default(), drag_resize: true, context_menu: true }
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum HookStatus {
    Off,
    On,
    /// The crash guard turned it off. It stays off until the user turns it on again.
    Tripped { reason: String },
    Unsupported { reason: String },
}

/// Sent back from inside Explorer.
#[derive(Clone, Debug, PartialEq)]
pub enum HookEvent {
    /// The user finished dragging the edge: the new thickness at 100% scaling.
    Resized(u32),
    /// Right-click on an empty part of the taskbar, in screen pixels.
    ContextMenu { x: i32, y: i32 },
    /// The status changed without being asked to, for example the crash guard tripped.
    Status(HookStatus),
}

/// What the library is doing, or why it is not.
pub fn status() -> HookStatus {
    os::status()
}

/// Sets the one listener for events. Called once, at start. It is called on a thread of its
/// own and may call `enable` and `disable`.
pub fn listen(on_event: impl Fn(HookEvent) + Send + Sync + 'static) {
    os::listen(Box::new(on_event));
}

/// Loads the library and applies `config`; applies `config` again if it is already loaded.
/// Only for the user's own click on the switch: it also clears an earlier trip.
pub fn enable(config: &HookConfig) -> Result<(), String> {
    os::enable(config)
}

/// The same for every other occasion, such as the start of Ace Rig or a changed setting. After
/// a trip, also one before a restart of Ace Rig, it refuses and loads nothing.
pub fn resume(config: &HookConfig) -> Result<(), String> {
    os::resume(config)
}

/// Waits up to a minute until Explorer has finished building its taskbar, as after signing in,
/// and answers promptly. False when it still does not: loading now would look like a hang. When
/// the real taskbar may not be touched anyway it is true at once, and loading says why.
pub fn wait_until_ready() -> bool {
    os::wait_until_ready()
}

/// For the guard process: waits until the Ace Rig with this process id has ended. What it
/// returns is to be run last. It takes some seconds, and sees to it that an Explorer that
/// crashes over the library's leaving goes on record.
pub fn follow(rig: u32) -> Box<dyn FnOnce()> {
    os::follow(rig)
}

/// Why the taskbar keeps its size and shape although the library is on and was asked to change
/// them, or why it was not loaded again after a restart of Explorer. None when there is nothing
/// to say.
pub fn shortfall() -> Option<String> {
    os::shortfall()
}

/// Whether this Explorer has had a taskbar size of ours, or has a library that may have given it
/// one. It was seen to bring that size and its strip back whenever the taskbar is hidden, and to
/// forget it only by restarting.
pub fn used() -> bool {
    os::used()
}

/// Whether a library that is not at work for this Ace Rig is in Explorer. Once Explorer has had a
/// size of ours the library stays until Explorer closes, and holds Windows' own.
pub fn stays() -> bool {
    os::stays()
}

/// Why some of it works only after the next sign-in, though no library stays: this Explorer has had
/// another version of it, or its contents were changed often enough.
pub fn later() -> Option<&'static str> {
    os::later()
}

/// The first of those: then nothing can be loaded at all.
pub fn outdated() -> bool {
    os::outdated()
}

/// Whether the kill switch file keeps the library out. That is no trip.
pub fn switched_off() -> bool {
    off_file().is_some()
}

/// Where that file is, if there is one.
pub fn off_file() -> Option<std::path::PathBuf> {
    os::off_file()
}

/// Takes it away. Only for the user's own click, after they were told what it is.
pub fn clear_off() -> Result<(), String> {
    os::clear_off()
}

/// Passes on whether the user has agreed to the part inside Explorer, as saved in the settings.
/// Without that nothing is ever loaded, whoever asks.
pub fn allow(yes: bool) {
    os::allow(yes);
}

/// Why it was not loaded when `wait_until_ready` waited in vain.
pub const TOO_BUSY: &str = "The Windows taskbar was too busy after the start. Turn this off and on again to try once more.";

/// Waits a few seconds at most until the library that an ended Ace Rig had loaded has put the
/// taskbar back. Returns at once when there is none, or only one that has let go already.
pub fn wait_until_out() {
    os::wait_until_out();
}

/// Puts the taskbar back as Windows draws it and takes the library out of Explorer. Safe to
/// call when nothing is loaded. An earlier trip stays on record.
pub fn disable() -> Result<(), String> {
    os::disable()
}

/// Internal, and off unless asked for: while on, Explorer cannot bring back a taskbar that
/// Ace Rig has slid off its edge. Moves that Ace Rig makes always go through. It ends with
/// the load, and does nothing when nothing is loaded.
#[allow(dead_code)]
pub fn hold_hidden(on: bool) -> Result<(), String> {
    os::hold_hidden(on)
}

#[cfg(not(windows))]
mod os {
    use super::*;
    pub fn hold_hidden(_: bool) -> Result<(), String> {
        Ok(())
    }
    pub fn status() -> HookStatus {
        HookStatus::Unsupported { reason: "This needs Windows.".into() }
    }
    pub fn listen(_: Box<dyn Fn(HookEvent) + Send + Sync>) {}
    pub fn enable(_: &HookConfig) -> Result<(), String> {
        Err("This needs Windows.".into())
    }
    pub fn resume(_: &HookConfig) -> Result<(), String> {
        Err("This needs Windows.".into())
    }
    pub fn wait_until_out() {}
    pub fn wait_until_ready() -> bool {
        true
    }
    pub fn shortfall() -> Option<String> {
        None
    }
    pub fn used() -> bool {
        false
    }
    pub fn stays() -> bool {
        false
    }
    pub fn later() -> Option<&'static str> {
        None
    }
    pub fn outdated() -> bool {
        false
    }
    pub fn off_file() -> Option<std::path::PathBuf> {
        None
    }
    pub fn clear_off() -> Result<(), String> {
        Ok(())
    }
    pub fn allow(_: bool) {}
    pub fn follow(_: u32) -> Box<dyn FnOnce()> {
        Box::new(|| {})
    }
    pub fn disable() -> Result<(), String> {
        Ok(())
    }
}

#[cfg(windows)]
mod os {
    use super::*;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::{mpsc, Mutex, MutexGuard, OnceLock};
    use std::time::{Duration, Instant};
    use taskbar_hook::control::{self, Event, Options, Refusal, Session, Target};
    use taskbar_hook::guard::Guard;
    use taskbar_hook::proto::{self, Config};

    const LIBRARY: &str = "ace_taskbar_hook.dll";
    /// With this file in the state folder, Windows' own menu stays closed after a right-click on
    /// an empty part of the taskbar. Without it such a click is only watched, and both open. It
    /// becomes the usual way once it has been seen to work on a real taskbar.
    const TAKE_MENU_FILES: [&str; 2] = ["TAKE-MENU", "TAKE-MENU.txt"];
    /// After this many ordinary Explorer restarts in ten minutes it is not loaded again.
    const RESTARTS: usize = 3;

    fn config(c: &HookConfig) -> Config {
        Config {
            thickness: c.thickness,
            align: match c.align {
                Align::Start => 0,
                Align::Center => 1,
                Align::End => 2,
                Align::Windows => 3,
            },
            dock: c.look.shape == Shape::Dock,
            gap: c.look.gap,
            radius: c.look.radius,
            magnify: c.look.magnify,
            opacity: c.look.opacity,
            drag: c.drag_resize,
            menu: c.context_menu,
            claim: false,
        }
        .tidy()
    }

    fn settings(dir: &Path, c: &HookConfig) -> Config {
        Config { claim: TAKE_MENU_FILES.iter().any(|f| dir.join(f).exists()), ..config(c) }
    }

    /// The crash guard's marker, the kill switch file and the copy of the library in use.
    fn state_dir() -> PathBuf {
        if cfg!(test) {
            return std::env::temp_dir().join(format!("ace-hook-state-{}", std::process::id()));
        }
        PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("AceRig").join("hook")
    }

    /// The stand-in taskbar and the library that a test uses.
    #[cfg(test)]
    static STAND_IN: Mutex<Option<(Target, PathBuf)>> = Mutex::new(None);

    static ALLOWED: AtomicBool = AtomicBool::new(false);

    pub fn allow(yes: bool) {
        ALLOWED.store(yes, Ordering::SeqCst);
    }

    /// The taskbar to load into, if the user has agreed to that. Every load and every wait for
    /// one gets it here. Tests get the stand-in or nothing.
    fn target() -> Result<Target, String> {
        if !ALLOWED.load(Ordering::SeqCst) {
            return Err("Ace Rig has not been allowed to work inside Explorer yet.".into());
        }
        #[cfg(test)]
        return lock(&STAND_IN).as_ref().map(|s| s.0.clone()).ok_or_else(|| "A test never gets the real taskbar.".into());
        #[cfg(not(test))]
        control::LiveConsent::given().map(Target::Live).ok_or_else(|| "Only the installed Ace Rig may work inside Explorer. This copy was not built for the installer (--features installer).".into())
    }

    /// Whether this Windows has a taskbar that the library can work on. Looks only.
    fn check() -> Result<(), Refusal> {
        #[cfg(test)]
        return lock(&STAND_IN).as_ref().map_or(Ok(()), |s| control::process(&s.0).map(drop));
        #[cfg(not(test))]
        control::check_live()
    }

    /// Explorer keeps the file it loaded open, so it gets a copy: an update can then replace
    /// the installed one. The copy is named after its content and checked every time.
    fn library(dir: &Path) -> Result<PathBuf, String> {
        let from = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name(LIBRARY);
        #[cfg(test)]
        let from = lock(&STAND_IN).as_ref().map_or(from, |s| s.1.clone());
        let bytes = std::fs::read(from).map_err(|_| "The taskbar library is missing from this installation.")?;
        let to = dir.join(format!("ace_taskbar_hook-{:016x}.dll", control::build_of(&bytes)));
        if std::fs::read(&to).ok().as_deref() != Some(&bytes) {
            std::fs::create_dir_all(dir).and_then(|_| std::fs::write(&to, &bytes)).map_err(|e| format!("The taskbar library could not be copied: {e}"))?;
        }
        // Copies of earlier versions. One that Explorer still has open cannot be deleted.
        for old in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
            if old != to && old.extension().is_some_and(|e| e == "dll") {
                let _ = std::fs::remove_file(old);
            }
        }
        Ok(to)
    }

    #[derive(Default)]
    struct Work {
        session: Option<Session>,
        config: HookConfig,
        /// Goes up with every enable and disable, so that a waiting reload can tell it is late.
        turn: u64,
        restarts: Vec<Instant>,
        /// Why size and shape cannot be changed, as the library said.
        unable: Option<String>,
        /// Explorer was restarted, and its taskbar did not get ready in time.
        too_busy: bool,
    }

    struct Hub {
        work: Mutex<Work>,
        /// The last thing that is worth saying while nothing is loaded.
        status: Mutex<Option<HookStatus>>,
        events: Mutex<mpsc::Sender<(u64, Event)>>,
    }

    fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
        m.lock().unwrap_or_else(|e| e.into_inner())
    }

    static LISTENER: OnceLock<Box<dyn Fn(HookEvent) + Send + Sync>> = OnceLock::new();

    pub fn listen(f: Box<dyn Fn(HookEvent) + Send + Sync>) {
        let _ = LISTENER.set(f);
        tidy(&state_dir());
    }

    /// Files that an earlier version kept there and nothing reads any more.
    fn tidy(dir: &Path) {
        for f in ["sizes", "sizes.new", "restarting", "ALLOW-LIVE", "ALLOW-LIVE.txt"] {
            let _ = std::fs::remove_file(dir.join(f));
        }
    }

    /// Into Ace Rig's log. A test has one of its own.
    fn note(what: &str) {
        let dir = if cfg!(test) { state_dir() } else { crate::data_dir() };
        crate::game::log(&dir, &format!("taskbar: inside Explorer: {what}"));
    }

    fn tell(e: HookEvent) {
        if let HookEvent::Status(s) = &e {
            *lock(&hub().status) = Some(s.clone());
        }
        if let Some(f) = LISTENER.get() {
            f(e);
        }
    }

    fn hub() -> &'static Hub {
        static HUB: OnceLock<Hub> = OnceLock::new();
        HUB.get_or_init(|| {
            let (tx, rx) = mpsc::channel::<(u64, Event)>();
            // Its own thread, so that a listener may call back in here.
            std::thread::spawn(move || {
                for (turn, e) in rx {
                    heard(turn, e);
                }
            });
            Hub { work: Mutex::default(), status: Mutex::default(), events: Mutex::new(tx) }
        })
    }

    fn heard(turn: u64, e: Event) {
        match e {
            Event::Resized(px) => {
                let mut w = lock(&hub().work);
                if !w.config.drag_resize {
                    // Turned off while the drag was ending. What it wrote goes again.
                    if let Some(s) = w.session.as_ref().filter(|s| s.running()) {
                        let _ = s.apply(settings(&state_dir(), &w.config));
                    }
                    return;
                }
                w.config.thickness = px;
                drop(w);
                tell(HookEvent::Resized(px));
            }
            Event::Menu { x, y } => tell(HookEvent::ContextMenu { x, y }),
            Event::Healthy => {}
            Event::Remark(what) => note(&what),
            Event::Unable(_) | Event::Able => {
                let mut w = lock(&hub().work);
                if w.turn != turn {
                    return;
                }
                w.unable = if let Event::Unable(why) = e { Some(why) } else { None };
                drop(w);
                if status() == HookStatus::On {
                    // Not kept as the last status, as it is not one that lasts.
                    if let Some(f) = LISTENER.get() {
                        f(HookEvent::Status(HookStatus::On));
                    }
                }
            }
            Event::Left(why) => {
                note(&why);
                tell(HookEvent::Status(HookStatus::Off))
            }
            Event::Tripped(reason) => tell(HookEvent::Status(HookStatus::Tripped { reason })),
            Event::Closed => {
                tell(HookEvent::Status(HookStatus::Off));
                std::thread::spawn(move || reload(turn));
            }
        }
    }

    /// Waits for a taskbar that can be worked on. False when there is none within a minute, or
    /// none that may be touched.
    fn ready() -> bool {
        /// An Explorer that has run this long is done with its taskbar.
        const OLD: Duration = Duration::from_secs(30);
        let begun = Instant::now();
        while begun.elapsed() < Duration::from_secs(60) {
            let Ok(t) = target() else { return false };
            if let Ok(pid) = control::process(&t) {
                if taskbar_hook::guard::age(pid).is_none_or(|a| a <= OLD) {
                    // Its window comes first, the rest a little later.
                    std::thread::sleep(Duration::from_secs(4));
                }
                if at_ease(&t) && control::process(&t) == Ok(pid) {
                    return true;
                }
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        false
    }

    /// Whether the taskbar answers promptly several times in a row. Explorer is busy after
    /// signing in, and a load that waits for it for too long counts as a hang.
    fn at_ease(t: &Target) -> bool {
        const IN_A_ROW: u32 = 5;
        let class = match t {
            Target::StandIn { class, .. } => class.as_str(),
            Target::Live(_) => proto::LIVE_CLASS,
        };
        (0..IN_A_ROW).all(|i| {
            if i > 0 {
                std::thread::sleep(Duration::from_millis(400));
            }
            crate::taskbar::answers_as(class)
        })
    }

    pub fn wait_until_ready() -> bool {
        target().is_err() || ready()
    }

    /// Explorer was restarted the ordinary way: load again once its taskbar is back.
    fn reload(turn: u64) {
        let is_ready = ready();
        reload_now(turn, is_ready);
    }

    fn reload_now(turn: u64, is_ready: bool) {
        let dir = state_dir();
        let mut w = lock(&hub().work);
        if w.turn != turn {
            return;
        }
        if !is_ready {
            // Without consent it is not a matter of waiting.
            w.too_busy = target().is_ok();
            drop(w);
            tell(HookEvent::Status(HookStatus::Off));
        } else {
            w.restarts.retain(|t| t.elapsed() < Duration::from_secs(600));
            if w.restarts.len() >= RESTARTS {
                let reason = "Windows Explorer restarted several times in a few minutes.".to_string();
                Guard::new(&dir).trip(&reason);
                drop(w);
                return tell(HookEvent::Status(HookStatus::Tripped { reason }));
            }
            w.restarts.push(Instant::now());
            let c = w.config.clone();
            let _ = load(&mut w, &dir, &c);
            drop(w);
            tell(HookEvent::Status(status()));
        }
    }

    /// The process that shows the taskbar. Looks only.
    fn explorer() -> Option<u32> {
        #[cfg(test)]
        return match &*lock(&STAND_IN) {
            Some((Target::StandIn { pid, .. }, _)) => Some(*pid),
            _ => None,
        };
        #[cfg(not(test))]
        control::taskbar_process()
    }

    pub fn used() -> bool {
        explorer().is_some_and(proto::used_in) || stays()
    }

    pub fn stays() -> bool {
        static LAST: AtomicBool = AtomicBool::new(false);
        // Busy: it is being loaded or taken out just now, and the last answer has to do.
        let Ok(w) = hub().work.try_lock() else { return LAST.load(Ordering::SeqCst) };
        let now = !w.session.as_ref().is_some_and(Session::running) && explorer().is_some_and(proto::held_in);
        LAST.store(now, Ordering::SeqCst);
        now
    }

    /// The Explorer that was found to have had another build.
    static OTHER: AtomicU32 = AtomicU32::new(0);

    pub fn outdated() -> bool {
        let pid = OTHER.load(Ordering::SeqCst);
        pid != 0 && explorer() == Some(pid)
    }

    pub fn later() -> Option<&'static str> {
        if outdated() {
            return Some(control::OTHER_BUILD);
        }
        let w = hub().work.try_lock().ok()?;
        let spent = w.session.as_ref().is_some_and(Session::running) && w.unable.as_ref().is_some_and(|u| u.contains(proto::SPENT));
        spent.then_some(proto::SPENT)
    }

    pub fn off_file() -> Option<PathBuf> {
        Guard::new(&state_dir()).off_file()
    }

    pub fn clear_off() -> Result<(), String> {
        Guard::new(&state_dir()).clear_off()
    }

    fn load(w: &mut Work, dir: &Path, c: &HookConfig) -> Result<(), String> {
        w.session = None;
        w.unable = None;
        w.too_busy = false;
        w.turn += 1;
        let turn = w.turn;
        w.config = c.clone();
        let result = target().map_err(Refusal::Failed).and_then(|t| {
            let dll = library(dir).map_err(Refusal::Failed)?;
            let opt = Options { dir: dir.into(), dll, healthy: Duration::from_secs(20), hang: Duration::from_secs(8), after: Duration::from_secs(5) };
            let events = lock(&hub().events).clone();
            Session::start(&t, &opt, settings(dir, c), move |e| drop(events.send((turn, e))))
        });
        let other = matches!(&result, Err(Refusal::Failed(why)) if why == control::OTHER_BUILD);
        OTHER.store(explorer().filter(|_| other).unwrap_or(0), Ordering::SeqCst);
        let (status, answer) = match result {
            Ok(s) => {
                w.session = Some(s);
                (None, Ok(()))
            }
            Err(Refusal::Tripped(reason)) => (Some(HookStatus::Tripped { reason: reason.clone() }), Err(reason)),
            Err(Refusal::Unsupported(reason)) => (Some(HookStatus::Unsupported { reason: reason.clone() }), Err(reason)),
            Err(Refusal::Failed(reason)) => (Some(HookStatus::Off), Err(reason)),
        };
        *lock(&hub().status) = status;
        answer
    }

    pub fn status() -> HookStatus {
        // Busy loading or leaving: say what was known last rather than wait.
        if let Ok(w) = hub().work.try_lock() {
            if w.session.as_ref().is_some_and(Session::running) {
                return HookStatus::On;
            }
        }
        if let Some(s) = lock(&hub().status).clone() {
            return s;
        }
        let dir = state_dir();
        if let Some(reason) = Guard::new(&dir).tripped() {
            return HookStatus::Tripped { reason };
        }
        match check() {
            Err(Refusal::Unsupported(reason)) => HookStatus::Unsupported { reason },
            _ => HookStatus::Off,
        }
    }

    pub fn shortfall() -> Option<String> {
        let w = hub().work.try_lock().ok()?;
        if w.too_busy {
            return Some(TOO_BUSY.into());
        }
        let s = w.session.as_ref()?;
        if !s.running() {
            // It left by itself.
            return Guard::new(&state_dir()).kept_off();
        }
        let asked = w.config.thickness != 0 || w.config.look.shape == Shape::Dock;
        w.unable.as_ref().filter(|_| asked).map(|why| format!("The taskbar keeps Windows' own size and shape, because its contents could not follow. {why}"))
    }

    pub fn enable(c: &HookConfig) -> Result<(), String> {
        start(c, true)
    }

    pub fn resume(c: &HookConfig) -> Result<(), String> {
        start(c, false)
    }

    /// `clicked`: the user has just turned it on. Nothing else may undo a trip.
    fn start(c: &HookConfig, clicked: bool) -> Result<(), String> {
        let mut w = lock(&hub().work);
        let dir = state_dir();
        if let Some(s) = w.session.as_ref().filter(|s| s.running()) {
            let result = s.apply(settings(&dir, c));
            w.config = c.clone();
            return result;
        }
        let guard = Guard::new(&dir);
        if clicked {
            guard.clear_trip();
            w.restarts.clear();
        } else if let Some(reason) = guard.tripped() {
            *lock(&hub().status) = Some(HookStatus::Tripped { reason: reason.clone() });
            return Err(reason);
        }
        load(&mut w, &dir, c)
    }

    pub fn follow(rig: u32) -> Box<dyn FnOnce()> {
        let f = control::Follower::follow(&state_dir(), rig, explorer);
        Box::new(move || f.see_off(Duration::from_secs(5)))
    }

    pub fn wait_until_out() {
        let begun = Instant::now();
        while explorer().is_some_and(|pid| !proto::settled_in(pid)) && begun.elapsed() < Duration::from_secs(4) {
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    pub fn disable() -> Result<(), String> {
        let mut w = lock(&hub().work);
        w.turn += 1;
        w.too_busy = false;
        let Some(s) = w.session.take() else { return Ok(()) };
        if s.running() {
            *lock(&hub().status) = Some(HookStatus::Off);
        }
        s.stop()
    }

    pub fn hold_hidden(on: bool) -> Result<(), String> {
        lock(&hub().work).session.as_ref().map_or(Ok(()), |s| s.hold_hidden(on))
    }

    #[cfg(test)]
    pub fn set_off(on: bool) {
        let file = state_dir().join("OFF");
        if on {
            std::fs::create_dir_all(state_dir()).and_then(|_| std::fs::write(file, "")).unwrap();
        } else {
            let _ = std::fs::remove_file(file);
        }
    }

    #[cfg(test)]
    pub mod tests {
        use super::*;

        use std::io::{BufRead, BufReader, Write};
        use std::process::{Child, Command, Stdio};
        use taskbar_hook::geom::Rect;

        /// Builds the stand-in and the library once for this test program and copies them. Another
        /// program that runs beside it may build them anew at any time, and what was loaded into a
        /// stand-in before would then count as another version.
        fn built() -> PathBuf {
            static COPY: OnceLock<PathBuf> = OnceLock::new();
            let copy = COPY.get_or_init(|| {
                let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../taskbar-hook");
                let built = Command::new(env!("CARGO")).args(["build", "-q", "-j", "4", "--locked", "-p", "taskbar-host", "-p", "ace-taskbar-hook"]).env_remove("CARGO_TARGET_DIR").current_dir(&root).status().unwrap();
                assert!(built.success());
                let to = std::env::temp_dir().join(format!("ace-hook-built-{}", std::process::id()));
                std::fs::create_dir_all(&to).unwrap();
                for f in ["taskbar-host.exe", LIBRARY] {
                    std::fs::copy(root.join("target/debug").join(f), to.join(f)).unwrap();
                }
                to
            });
            copy.clone()
        }

        /// The stand-in taskbar of `../taskbar-hook`, as a process of its own.
        pub struct Host(Child, BufReader<std::process::ChildStdout>);

        impl Host {
            /// Its window class.
            pub fn class(&self) -> String {
                match &*lock(&STAND_IN) {
                    Some((Target::StandIn { class, .. }, _)) => class.clone(),
                    _ => unreachable!(),
                }
            }
            pub fn new(name: &str, more: &[&str]) -> Host {
                let dir = built();
                let class = format!("AceRigTest.Rig.{}.{name}", std::process::id());
                let mut child = Command::new(dir.join("taskbar-host.exe")).args(["bar", &class, "right"]).args(more).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
                let mut from = BufReader::new(child.stdout.take().unwrap());
                let mut line = String::new();
                from.read_line(&mut line).unwrap();
                assert!(line.starts_with("ready"), "{line}");
                let target = Target::StandIn { class, pid: child.id(), screen: Rect::new(-12000, -9000, -9440, -7560) };
                *lock(&STAND_IN) = Some((target, dir.join(LIBRARY)));
                allow(true);
                Host(child, from)
            }
            pub fn say(&mut self, what: &str) {
                writeln!(self.0.stdin.as_mut().unwrap(), "{what}").unwrap();
            }
            pub fn ask(&mut self, what: &str) -> String {
                self.say(what);
                let mut line = String::new();
                self.1.read_line(&mut line).unwrap();
                line.trim().into()
            }
        }

        impl Drop for Host {
            fn drop(&mut self) {
                let mut now = lock(&STAND_IN);
                // Not the one that has replaced it.
                if matches!(&*now, Some((Target::StandIn { pid, .. }, _)) if *pid == self.0.id()) {
                    *now = None;
                }
                drop(now);
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        #[test]
        fn a_late_drag_does_not_bring_a_size_back() {
            let _alone = lock(&super::super::ALONE);
            let dir = afresh();
            let mut h = Host::new("late-drag", &[]);
            enable(&HookConfig { thickness: 100, ..HookConfig::default() }).unwrap();
            until("wider", || h.ask("bridge") == "100 1440");
            let turn = lock(&hub().work).turn;
            heard(turn, Event::Resized(90));
            assert_eq!(lock(&hub().work).config.thickness, 90, "a drag counts");
            enable(&HookConfig { drag_resize: false, ..HookConfig::default() }).unwrap();
            // The library wrote its size over the new settings as the drag ended.
            lock(&hub().work).session.as_ref().unwrap().apply(Config { thickness: 64, ..Config::default() }).unwrap();
            until("the drag's size", || h.ask("bridge") == "64 1440");
            heard(turn, Event::Resized(64));
            assert_eq!(lock(&hub().work).config.thickness, 0, "a new Explorer would get it");
            until("its own", || h.ask("bridge") == "48 1440");
            disable().unwrap();
            drop(h);
            let _ = std::fs::remove_dir_all(dir);
        }

        #[test]
        fn a_busy_moment_does_not_change_whether_it_stays() {
            let _alone = lock(&super::super::ALONE);
            let dir = afresh();
            let mut h = Host::new("busy-stays", &[]);
            enable(&HookConfig { thickness: 100, ..HookConfig::default() }).unwrap();
            until("wider", || h.ask("bridge") == "100 1440");
            for stay in [false, true] {
                if stay {
                    disable().unwrap();
                }
                assert_eq!(stays(), stay);
                let busy = lock(&hub().work);
                assert_eq!(std::thread::spawn(stays).join().unwrap(), stay);
                drop(busy);
            }
            drop(h);
            assert!(!stays());
            let _ = std::fs::remove_dir_all(dir);
        }

        /// After an update, and after many changes of the contents.
        #[test]
        fn what_waits_for_the_next_sign_in_is_said() {
            let _alone = lock(&super::super::ALONE);
            let dir = afresh();
            let aligned = HookConfig { align: Align::Start, ..HookConfig::default() };
            let mut h = Host::new("later", &["--xaml"]);
            for n in 0..4 {
                assert_eq!((enable(&aligned), later()), (Ok(()), None));
                if n < 3 {
                    until("counted", || lock(&hub().work).session.as_ref().unwrap().caps() & proto::CAP_KNOWN != 0);
                } else {
                    until("said", || later().is_some_and(|w| w.contains("next time you sign in")));
                    assert_eq!((status(), outdated()), (HookStatus::On, false));
                }
                disable().unwrap();
                until("let go", || !proto::held_in(explorer().unwrap()));
            }
            assert_eq!(later(), None, "turned off");
            // The installed library is another one now.
            let new = dir.join("new.bin");
            let old = lock(&STAND_IN).as_ref().unwrap().1.clone();
            std::fs::write(&new, [std::fs::read(old).unwrap(), vec![0]].concat()).unwrap();
            lock(&STAND_IN).as_mut().unwrap().1 = new.clone();
            assert!(resume(&aligned).unwrap_err().contains("next time you sign in"));
            assert_eq!((status(), outdated(), later().is_some(), h.ask("hooked")), (HookStatus::Off, true, true, "false".into()));
            drop(h);
            let h = Host::new("next", &[]);
            assert_eq!((outdated(), later()), (false, None), "a new Explorer");
            lock(&STAND_IN).as_mut().unwrap().1 = new;
            assert_eq!(resume(&aligned), Ok(()));
            disable().unwrap();
            drop(h);
            let _ = std::fs::remove_dir_all(dir);
        }

        #[test]
        fn the_off_file_is_no_trip() {
            let _alone = lock(&super::super::ALONE);
            let dir = afresh();
            let file = dir.join("OFF").display().to_string();
            let mut h = Host::new("off", &[]);
            enable(&HookConfig::default()).unwrap();
            set_off(true);
            until("left", || shortfall().is_some_and(|s| s.contains(&file)));
            until("out", || h.ask("loaded") == "false");
            for load in [enable, resume] {
                assert!(load(&HookConfig::default()).unwrap_err().contains(&file));
                assert_eq!((status(), super::super::switched_off()), (HookStatus::Off, true));
            }
            assert_eq!(clear_off(), Ok(()));
            assert_eq!((resume(&HookConfig::default()), status(), super::super::off_file()), (Ok(()), HookStatus::On, None));
            disable().unwrap();
            drop(h);
            let _ = std::fs::remove_dir_all(dir);
        }

        #[test]
        fn old_files_are_removed() {
            let dir = std::env::temp_dir().join(format!("ace-hook-old-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            for f in ["sizes", "restarting", "OFF", "ALLOW-LIVE", "ALLOW-LIVE.txt"] {
                std::fs::write(dir.join(f), "").unwrap();
            }
            tidy(&dir);
            let left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|f| f.unwrap().file_name()).collect();
            assert_eq!(left, ["OFF"]);
            std::fs::remove_dir_all(dir).unwrap();
        }

        /// Forgets what an earlier test left: the last status, in memory, and its files.
        fn afresh() -> PathBuf {
            let dir = state_dir();
            Guard::new(&dir).clear_trip();
            lock(&hub().work).session = None;
            *lock(&hub().status) = None;
            dir
        }

        fn until(what: &str, mut f: impl FnMut() -> bool) {
            let begun = Instant::now();
            while !f() {
                assert!(begun.elapsed() < Duration::from_secs(12), "waited in vain: {what}");
                std::thread::sleep(Duration::from_millis(30));
            }
        }

        #[test]
        fn waits_for_a_taskbar_that_is_still_being_built() {
            let _alone = lock(&super::super::ALONE);
            let begun = Instant::now();
            assert!(wait_until_ready());
            assert!(begun.elapsed() < Duration::from_secs(1), "nothing may be touched, so nothing to wait for");
            let nowhere = Target::StandIn { class: "AceRigTest.Not.There".into(), pid: std::process::id(), screen: Rect::default() };
            *lock(&STAND_IN) = Some((nowhere, PathBuf::new()));
            allow(true);
            let waiting = std::thread::spawn(ready);
            std::thread::sleep(Duration::from_millis(1500));
            assert!(!waiting.is_finished());
            let h = Host::new("late", &[]);
            let there = Instant::now();
            assert!(waiting.join().unwrap());
            assert!(there.elapsed() > Duration::from_secs(3), "and a little longer: {:?}", there.elapsed());
            drop(h);
        }

        #[test]
        fn a_busy_taskbar_is_not_ready_yet() {
            let _alone = lock(&super::super::ALONE);
            let mut h = Host::new("busy", &[]);
            let t = target().unwrap();
            assert!(at_ease(&t));
            // Busy now and then, as while signing in: one prompt answer says little.
            let begun = Instant::now();
            let waiting = std::thread::spawn(ready);
            std::thread::sleep(Duration::from_millis(3500));
            for _ in 0..3 {
                h.ask("hang 900");
                std::thread::sleep(Duration::from_millis(500));
            }
            let calm = begun.elapsed();
            assert!(!waiting.is_finished());
            assert!(waiting.join().unwrap());
            assert!(begun.elapsed() > calm + Duration::from_secs(1), "{:?} after {calm:?}", begun.elapsed());
        }

        #[test]
        fn a_restarted_explorer_that_stays_busy_is_reported() {
            let _alone = lock(&super::super::ALONE);
            let h = Host::new("restart", &[]);
            let turn = lock(&hub().work).turn;
            reload_now(turn + 1, false);
            assert_eq!(shortfall(), None, "something else happened meanwhile");
            reload_now(turn, false);
            assert_eq!((status(), shortfall()), (HookStatus::Off, Some(TOO_BUSY.into())));
            assert_eq!(enable(&HookConfig::default()), Ok(()));
            assert_eq!((status(), shortfall()), (HookStatus::On, None), "a click tries again");
            disable().unwrap();
            let turn = lock(&hub().work).turn;
            reload_now(turn, false);
            disable().unwrap();
            assert_eq!(shortfall(), None, "turned off, so nothing is wrong");
            drop(h);
            *lock(&hub().status) = None;
            let _ = std::fs::remove_dir_all(state_dir());
        }

        #[test]
        fn contents_that_do_not_follow_are_reported_and_logged() {
            let _alone = lock(&super::super::ALONE);
            let dir = state_dir();
            let mut h = Host::new("bound", &["--xaml", "--bound"]);
            assert_eq!(enable(&HookConfig { thickness: 64, ..HookConfig::default() }), Ok(()));
            until("reported", || shortfall().is_some_and(|s| s.contains("do not fill it")));
            until("Windows' own size", || h.ask("bridge") == "48 1440");
            assert_eq!(status(), HookStatus::On);
            until("logged", || std::fs::read_to_string(dir.join("rig.log")).is_ok_and(|s| s.contains("inside Explorer: The taskbar's contents do not fill it")));
            disable().unwrap();
            drop(h);
            let _ = std::fs::remove_dir_all(dir);
        }

        #[test]
        fn it_says_so_when_the_size_cannot_be_changed() {
            let _alone = lock(&super::super::ALONE);
            let dir = state_dir();
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("NO-XAML"), "").unwrap();
            let mut h = Host::new("unable", &["--xaml"]);
            assert_eq!(enable(&HookConfig::default()), Ok(()));
            until("found out", || lock(&hub().work).unable.is_some());
            assert_eq!(shortfall(), None, "nothing was asked for that needs it");
            assert_eq!(enable(&HookConfig { thickness: 100, ..HookConfig::default() }), Ok(()));
            assert!(shortfall().unwrap().contains("NO-XAML"));
            assert_eq!((status(), h.ask("bridge")), (HookStatus::On, "48 1440".into()));
            disable().unwrap();
            assert_eq!(shortfall(), None);
            drop(h);
            let _ = std::fs::remove_dir_all(dir);
        }

        #[test]
        fn only_a_click_loads_it_again_after_a_trip() {
            let _alone = lock(&super::super::ALONE);
            let dir = afresh();
            let wide = HookConfig { thickness: 100, ..HookConfig::default() };
            let trip = |s: HookStatus| matches!(s, HookStatus::Tripped { .. });

            let mut h = Host::new("a", &[]);
            assert_eq!(resume(&wide), Ok(()), "nothing is wrong yet");
            until("wider", || h.ask("bridge") == "100 1440");
            assert_eq!(status(), HookStatus::On);
            h.say("crash");
            until("noticed", || trip(status()));
            drop(h);

            // The taskbar is well again, but nobody has asked.
            let mut h = Host::new("b", &[]);
            assert!(resume(&wide).is_err());
            // After a restart of Ace Rig only the files know.
            *lock(&hub().status) = None;
            lock(&hub().work).session = None;
            assert!(resume(&wide).is_err() && trip(status()));
            assert_eq!(h.ask("loaded"), "false");
            assert_eq!(enable(&wide), Ok(()), "a click");
            until("wider", || h.ask("bridge") == "100 1440");
            assert_eq!(resume(&HookConfig { thickness: 120, ..wide.clone() }), Ok(()), "a setting while it is on");
            until("wider still", || h.ask("bridge") == "120 1440");
            assert_eq!(disable(), Ok(()));
            assert_eq!((h.ask("bridge"), status()), ("48 1440".into(), HookStatus::Off));
            // A crash that comes a little after the library has left still counts.
            h.say("crash");
            until("noticed", || trip(status()));
            assert!(resume(&wide).is_err());
            drop(h);

            // One that never answers, or takes its time to crash.
            for how in ["--hang-on-attach", "--die-slowly"] {
                let h = Host::new(how, &[how]);
                assert!(enable(&wide).is_err() && trip(status()), "{how}");
                assert!(resume(&wide).is_err() && Guard::new(&dir).tripped().is_some(), "{how}");
                drop(h);
            }

            // A trip that Ace Rig did not live to see: the marker is all there is.
            let mut h = Host::new("c", &[]);
            Guard::new(&dir).clear_trip();
            *lock(&hub().status) = None;
            std::fs::write(dir.join("attempt"), format!("{} 12345 {} loading", std::process::id(), i64::MAX)).unwrap();
            assert!(resume(&wide).is_err() && trip(status()));
            assert_eq!(h.ask("loaded"), "false");
            drop(h);
            *lock(&hub().status) = None;
            let _ = std::fs::remove_dir_all(dir);
        }

        #[test]
        fn the_menu_is_only_taken_when_that_is_asked_for() {
            let dir = std::env::temp_dir().join(format!("ace-hook-menu-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let claim = || settings(&dir, &HookConfig::default()).claim;
            assert!(!claim());
            std::fs::write(dir.join("TAKE-MENU.txt"), "").unwrap();
            assert!(claim());
            std::fs::remove_dir_all(dir).unwrap();
        }

        #[test]
        fn a_trip_stays_until_it_is_turned_on_again() {
            let _alone = lock(&super::super::ALONE);
            let dir = afresh();
            let guard = Guard::new(&dir);
            guard.trip("because");
            assert_eq!(disable(), Ok(()), "always called at exit");
            assert_eq!(status(), HookStatus::Tripped { reason: "because".into() });
            assert_eq!(resume(&HookConfig::default()), Err("because".into()), "not by itself");
            assert!(enable(&HookConfig::default()).is_err(), "not allowed in a test");
            assert_eq!(guard.tripped(), None, "but the user asked, so the trip is cleared");
            assert_eq!(status(), HookStatus::Off);
            assert_eq!(disable(), Ok(()));
            std::fs::remove_dir_all(dir).unwrap();
        }

        #[test]
        fn settings_reach_the_library_unchanged() {
            let c = config(&HookConfig::default());
            assert_eq!(c, Config::default(), "both sides mean the same by default");
            assert_eq!((c.align, c.thickness, c.dock, c.opacity), (3, 0, false, None));
            let c = config(&HookConfig { align: Align::Center, look: Look { shape: Shape::Dock, opacity: Some(30), ..Look::default() }, ..HookConfig::default() });
            assert_eq!((c.align, c.dock, c.opacity), (1, true, Some(30)));
        }

        #[test]
        fn a_test_can_never_reach_the_real_taskbar() {
            let _alone = lock(&super::super::ALONE);
            allow(true);
            assert!(target().is_err() && control::LiveConsent::given().is_none());
            allow(false);
        }

        /// A click, a changed setting, the start of Ace Rig and an Explorer that came back.
        #[test]
        fn nothing_is_loaded_without_the_users_yes() {
            let _alone = lock(&super::super::ALONE);
            let dir = afresh();
            let mut h = Host::new("no-yes", &[]);
            allow(false);
            let c = HookConfig { thickness: 100, ..HookConfig::default() };
            for load in [enable, resume] {
                assert!(load(&c).unwrap_err().contains("not been allowed"));
                assert_eq!(status(), HookStatus::Off, "an ordinary off, not an unsupported PC");
            }
            assert!(wait_until_ready(), "nothing to wait for");
            let turn = lock(&hub().work).turn;
            reload_now(turn, true);
            assert_eq!((status(), h.ask("loaded"), h.ask("bridge")), (HookStatus::Off, "false".into(), "48 1440".into()));
            allow(true);
            assert_eq!((enable(&c), status()), (Ok(()), HookStatus::On));
            disable().unwrap();
            drop(h);
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

#[cfg(all(test, windows))]
pub use os::{set_off, tests::Host};

/// Tests that use the one hub or the stand-in taskbar take turns, and so does one that takes
/// the time: the stand-in is built by its test, which keeps the PC busy.
#[cfg(test)]
pub static ALONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_names_the_settings_file_uses() {
        let c: HookConfig = serde_json::from_str(r#"{"thickness":80,"align":"windows","look":{"shape":"dock"}}"#).unwrap();
        assert_eq!((c.align, c.look.shape, c.look.radius, c.drag_resize), (Align::Windows, Shape::Dock, 16, true));
        assert_eq!(HookConfig::default().align, Align::Windows);
        assert_eq!(serde_json::to_string(&Align::Windows).unwrap(), "\"windows\"");
        let s = serde_json::to_value(HookStatus::Tripped { reason: "x".into() }).unwrap();
        assert_eq!(s["state"], "tripped");
    }

    #[test]
    fn disable_is_safe_when_nothing_is_loaded() {
        let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
        for _ in 0..3 {
            assert_eq!(disable(), Ok(()));
        }
    }
}
