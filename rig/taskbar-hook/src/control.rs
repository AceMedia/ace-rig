//! Ace Rig's side: loads the library into the taskbar's process, watches it, takes it out.
//!
//! Loading uses SetWindowsHookEx on the taskbar's one thread, for the moment it takes to
//! deliver one message. The library then holds itself in and the hook is removed.

use crate::geom::Rect;
use crate::guard::{self, Guard, Mark};
use crate::proto::{self, wide, Block, Config, Handle, Messages, Setup};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::*};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::LibraryLoader::*;
use windows_sys::Win32::System::SystemInformation::GetWindowsDirectoryW;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTime;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// The name of the library's hook procedure.
pub const EXPORT: &str = "ace_taskbar_hook";
/// The only program that may touch the real taskbar. Tests and the stand-in have other names.
const PROGRAM: &str = "ace-rig.exe";

/// Why it cannot be loaded into an Explorer that it could not leave.
pub const STAYS: &str = "The taskbar part from before is still in Windows Explorer. It works again the next time you sign in to Windows.";

/// Why another build cannot follow the one that Explorer has had.
pub const OTHER_BUILD: &str = "Ace Rig has changed since you signed in, and Windows Explorer has had the taskbar part of the version before. Size, alignment and shape work again the next time you sign in to Windows.";

/// Lets a build of Ace Rig that is not for the installer use the real taskbar, when set to 1.
const DEVELOPER: &str = "ACE_RIG_DEV_EXPLORER";

/// Tells one build of the library from another.
pub fn build_of(dll: &[u8]) -> u64 {
    dll.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100_0000_01b3)).max(1)
}

/// Whether the program in this file may use the real taskbar. `installer`: built with the feature
/// of that name.
fn may(program: &Path, debug: bool, installer: bool, switched: bool) -> bool {
    program.file_name().is_some_and(|f| f.eq_ignore_ascii_case(PROGRAM)) && (installer && !debug || switched)
}

/// Says that the user agreed to use the real taskbar. There is no other way to load into it.
#[derive(Clone)]
pub struct LiveConsent(());

impl LiveConsent {
    /// To be called only with the user's saved yes. Any program but Ace Rig itself, such as
    /// every test, gets none, and one not built for the installer (feature `installer`) only with
    /// a switch of its own: it shares the saved yes with the installed one.
    pub fn given() -> Option<Self> {
        let switched = std::env::var_os(DEVELOPER).is_some_and(|v| v == "1");
        may(&std::env::current_exe().ok()?, cfg!(debug_assertions), cfg!(feature = "installer"), switched).then_some(LiveConsent(()))
    }
}

#[derive(Clone)]
pub enum Target {
    /// A window of the test host, with a pretend screen.
    StandIn { class: String, pid: u32, screen: Rect },
    Live(LiveConsent),
}

#[derive(Clone)]
pub struct Options {
    /// Where the crash guard and the kill switch keep their files.
    pub dir: PathBuf,
    pub dll: PathBuf,
    /// How long it must run well before the crash guard is satisfied.
    pub healthy: Duration,
    /// How long the taskbar's thread may be silent before the library is told to leave.
    pub hang: Duration,
    /// How long a crash still counts as ours after the library has left.
    pub after: Duration,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// The crash guard, or the kill switch file.
    Tripped(String),
    /// Not the taskbar this was made for. Nothing was changed.
    Unsupported(String),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Resized(u32),
    Menu { x: i32, y: i32 },
    /// It ran long enough: the crash guard is satisfied.
    Healthy,
    /// The taskbar's size and shape cannot be changed, and why. They stay as Windows has them.
    Unable(String),
    /// Now they can, after all.
    Able,
    /// Something the library noticed, for a log. Each is told once.
    Remark(String),
    /// The library took itself out, without a crash.
    Left(String),
    /// Explorer closed the ordinary way (a restart by the user). Safe to load again.
    Closed,
    Tripped(String),
}

fn owner_of(w: HWND) -> (u32, u32) {
    let mut pid = 0;
    let tid = unsafe { GetWindowThreadProcessId(w, &mut pid) };
    (pid, tid)
}

fn image_of(pid: u32) -> Option<String> {
    unsafe {
        let h = Handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid));
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        if h.0.is_null() || QueryFullProcessImageNameW(h.0, 0, buf.as_mut_ptr(), &mut n) == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..n as usize]))
    }
}

fn explorer() -> String {
    let mut buf = [0u16; 300];
    let n = unsafe { GetWindowsDirectoryW(buf.as_mut_ptr(), 300) } as usize;
    format!("{}\\explorer.exe", String::from_utf16_lossy(&buf[..n.min(300)]))
}

fn windows_of_class(parent: HWND, class: &str) -> Vec<HWND> {
    let name = wide(class);
    let mut out = Vec::new();
    let mut at = std::ptr::null_mut();
    loop {
        at = unsafe { FindWindowExW(parent, at, name.as_ptr(), std::ptr::null()) };
        if at.is_null() || out.len() >= 32 {
            return out;
        }
        out.push(at);
    }
}

/// Finds the one window to work on, or says why not. Looks only; changes nothing.
fn find(target: &Target) -> Result<(HWND, u32, u32, String), Refusal> {
    let no = |s: &str| Err(Refusal::Unsupported(s.to_string()));
    match target {
        Target::StandIn { class, pid, .. } => {
            if class.eq_ignore_ascii_case(proto::LIVE_CLASS) {
                return no("A test may not use the real taskbar's window class.");
            }
            if image_of(*pid).is_none_or(|p| p.to_lowercase().ends_with("\\explorer.exe")) {
                return no("A test may not use Windows Explorer.");
            }
            let Some(w) = windows_of_class(std::ptr::null_mut(), class).into_iter().find(|&w| owner_of(w).0 == *pid) else {
                return no("The stand-in taskbar was not found.");
            };
            Ok((w, *pid, owner_of(w).1, class.clone()))
        }
        Target::Live(_) => find_live(),
    }
}

/// The real taskbar. What may only be a matter of waiting is not called unsupported.
fn find_live() -> Result<(HWND, u32, u32, String), Refusal> {
    let no = |s: &str| Err(Refusal::Unsupported(s.to_string()));
    let all = windows_of_class(std::ptr::null_mut(), proto::LIVE_CLASS);
    let w = match all[..] {
        [w] => w,
        [] => return Err(Refusal::Failed("Windows shows no taskbar just now.".into())),
        _ => return no("There is more than one Windows taskbar on the main screen."),
    };
    let (pid, tid) = owner_of(w);
    if !image_of(pid).is_some_and(|p| p.eq_ignore_ascii_case(&explorer())) {
        return no("The taskbar does not belong to Windows Explorer.");
    }
    for child in ["Windows.UI.Composition.DesktopWindowContentBridge", "Start", "TrayNotifyWnd", "ReBarWindow32"] {
        let found = windows_of_class(w, child);
        if found.len() != 1 || owner_of(found[0]) != (pid, tid) {
            if guard::age(pid).is_none_or(|a| a < Duration::from_secs(30)) {
                return Err(Refusal::Failed("Windows is still building its taskbar.".into()));
            }
            return Err(Refusal::Unsupported(format!("This version of Windows builds its taskbar another way ({child}).")));
        }
    }
    Ok((w, pid, tid, proto::LIVE_CLASS.into()))
}

/// Whether the library could work on the real taskbar, consent or not. Looks only.
pub fn check_live() -> Result<(), Refusal> {
    find_live().map(|_| ())
}

/// Which process the target's taskbar is in, or why it cannot be worked on. Changes nothing.
pub fn process(target: &Target) -> Result<u32, Refusal> {
    find(target).map(|f| f.1)
}

/// The process that shows the real taskbar. Looks only.
pub fn taskbar_process() -> Option<u32> {
    windows_of_class(std::ptr::null_mut(), proto::LIVE_CLASS).first().map(|&w| owner_of(w).0)
}

struct Loaded {
    window: usize,
    block: Block,
    stop: Handle,
    process: Handle,
    messages: Messages,
    /// Set by `stop`, so that the watcher does not report what was asked for.
    leaving: AtomicBool,
    done: AtomicBool,
    pid: u32,
    number: u64,
    guard: Guard,
    /// The crash guard's marker, while there is one of ours.
    mark: Mutex<Option<Mark>>,
}

impl Loaded {
    fn mark(&self) -> std::sync::MutexGuard<'_, Option<Mark>> {
        self.mark.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// From here until some time after it has left, a crash counts as ours again.
    fn mark_leaving(&self) {
        if shutting_down() {
            // Explorer is about to close whatever happens here.
            return self.unmark();
        }
        if let Some(new) = self.guard.begin_leaving(self.pid) {
            *self.mark() = Some(new);
        }
    }
    /// It went well.
    fn unmark(&self) {
        if let Some(m) = self.mark().take() {
            self.guard.end(&m);
        }
    }
    fn out(&self) -> bool {
        self.block.out.load(Acquire) == 1
    }
}

/// The library at work in one process.
pub struct Session {
    loaded: Arc<Loaded>,
    watcher: Option<std::thread::JoinHandle<()>>,
}

fn nonce() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    // Seeded by the system's random numbers.
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u32(std::process::id());
    h.finish() | 1
}

/// The library, loaded into this process so that its hook procedure can be named.
struct Library {
    module: HMODULE,
    proc: HOOKPROC,
}

impl Library {
    fn load(dll: &Path) -> Result<Self, String> {
        let path = wide(&dll.to_string_lossy());
        unsafe {
            let module = LoadLibraryExW(path.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32);
            if module.is_null() {
                return Err(proto::last("Loading the taskbar library"));
            }
            let mut l = Library { module, proc: None };
            let proc = GetProcAddress(module, format!("{EXPORT}\0").as_ptr()).ok_or("The taskbar library is not the right one.")?;
            l.proc = Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "system" fn(i32, WPARAM, LPARAM) -> LRESULT>(proc));
            Ok(l)
        }
    }

    /// Delivers the one message that makes the library attach. None when nothing could be sent.
    fn deliver(&self, window: HWND, thread: u32, attach: u32, nonce: u64) -> Option<Result<(), String>> {
        unsafe {
            let hook = SetWindowsHookExW(WH_CALLWNDPROC, self.proc, self.module, thread);
            if hook.is_null() {
                return None;
            }
            let mut answer = 0;
            let sent = SendMessageTimeoutW(window, attach, nonce as WPARAM, 0, SMTO_ABORTIFHUNG, 4000, &mut answer);
            let failure = (sent == 0).then(|| proto::last("Reaching the taskbar"));
            UnhookWindowsHookEx(hook);
            Some(failure.map_or(Ok(()), Err))
        }
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        unsafe { FreeLibrary(self.module) };
    }
}

/// Windows is signing out or shutting down, so Explorer closes too.
fn shutting_down() -> bool {
    unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) != 0 }
}

impl Session {
    pub fn start(target: &Target, opt: &Options, config: Config, on_event: impl Fn(Event) + Send + 'static) -> Result<Session, Refusal> {
        let guard = Guard::new(&opt.dir);
        if let Some(why) = guard.kept_off() {
            return Err(Refusal::Failed(why));
        }
        if let Some(why) = guard.tripped() {
            return Err(Refusal::Tripped(why));
        }
        if !opt.dll.is_absolute() || !opt.dll.is_file() {
            return Err(Refusal::Failed("The taskbar library is missing from this installation.".into()));
        }
        let (window, pid, thread, class) = find(target)?;
        let fail = Refusal::Failed;
        // Of whatever version: two would undo each other's work.
        if proto::held_in(pid) {
            return Err(fail(if proto::settled_in(pid) { STAYS } else { "An earlier copy of the taskbar part is still leaving Explorer. Try again in a moment." }.into()));
        }
        let build = std::fs::read(&opt.dll).map(|b| build_of(&b)).map_err(|e| fail(format!("The taskbar library could not be read: {e}")))?;
        if proto::build_in(pid).is_some_and(|had| had != build) {
            return Err(fail(OTHER_BUILD.into()));
        }
        let process = Handle(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, pid) });
        if process.0.is_null() {
            return Err(fail(proto::last("OpenProcess")));
        }
        let stop = proto::stop_event(pid).map_err(fail)?;
        let screen = match target {
            Target::StandIn { screen, .. } => *screen,
            Target::Live(_) => Rect::default(),
        };
        let number = nonce();
        let dir = opt.dir.to_string_lossy();
        let setup = Setup { live: matches!(target, Target::Live(_)), target_pid: pid, build, window: window as usize as u32, class: &class, dir: &dir, screen, work: screen, config };
        let block = proto::create(number, &setup).map_err(fail)?;
        let messages = Messages::register();

        let library = Library::load(&opt.dll).map_err(fail)?;

        let mark = guard.begin(pid).map_err(fail)?;
        // From here on only a refusal, which changed nothing, takes the marker away. Anything
        // else may be the start of a hang, or of a crash that takes its time.
        let given_up = |why: &str| {
            // Before the event, so that a library that attaches late sees one or the other.
            block.cancel();
            unsafe { SetEvent(stop.0) };
            unsafe { WaitForSingleObject(process.0, 300) };
            let why = if gone(&process) { "Windows Explorer closed while the taskbar part was being loaded." } else { why };
            guard.trip(why);
            Refusal::Tripped(why.into())
        };
        // The library itself refuses while an earlier copy is still leaving, so a signal
        // left over from that copy is cleared by the library, not here.
        match library.deliver(window, thread, messages.attach, number) {
            Some(Ok(())) => {}
            Some(Err(_)) => return Err(given_up("The taskbar stopped responding while the taskbar part was being loaded.")),
            None => {
                let why = proto::last("SetWindowsHookEx");
                guard.end(&mark); // Nothing was loaded.
                return Err(fail(why));
            }
        }
        match block.state.load(Acquire) {
            proto::STATE_NEW => return Err(given_up("The taskbar part did not answer after it was loaded.")),
            proto::STATE_REFUSED => {
                guard.end(&mark);
                return Err(Refusal::Unsupported(block.reason()));
            }
            // If it has ended already, the watcher sees that.
            _ => {}
        }
        let loaded = Arc::new(Loaded {
            window: window as usize,
            block,
            stop,
            process,
            messages,
            leaving: AtomicBool::new(false),
            done: AtomicBool::new(false),
            pid,
            number,
            guard,
            mark: Mutex::new(Some(mark)),
        });
        let (l, o) = (loaded.clone(), opt.clone());
        let watcher = std::thread::spawn(move || watch(&l, &o, &on_event));
        Ok(Session { loaded, watcher: Some(watcher) })
    }

    /// For tests: finds this load's shared memory with `proto::open_of`.
    pub fn number(&self) -> u64 {
        self.loaded.number
    }

    pub fn running(&self) -> bool {
        !self.loaded.done.load(Acquire)
    }

    fn poke(&self) -> Result<(), String> {
        if !self.running() {
            return Err("The taskbar part is no longer loaded.".into());
        }
        let ok = unsafe { PostMessageW(self.loaded.window as HWND, self.loaded.messages.apply, 0, 0) };
        (ok != 0).then_some(()).ok_or_else(|| proto::last("Reaching the taskbar"))
    }

    pub fn apply(&self, config: Config) -> Result<(), String> {
        self.loaded.block.write_config(config);
        self.poke()
    }

    /// Internal, off unless asked for. While on, a taskbar that Ace Rig slid off its edge
    /// stays there: moves that Explorer itself makes are held back, Ace Rig's are not.
    pub fn hold_hidden(&self, on: bool) -> Result<(), String> {
        self.loaded.block.hold.store(on as u32, Release);
        self.poke()
    }

    /// The CAP_ flags.
    pub fn caps(&self) -> u32 {
        self.loaded.block.caps.load(Acquire)
    }

    /// The library's last remark, for a log.
    pub fn remark(&self) -> String {
        self.loaded.block.reason()
    }

    /// Stand-in only: the pretend work area.
    pub fn work_area(&self) -> Rect {
        self.loaded.block.work()
    }
    pub fn set_work_area(&self, r: Rect) {
        self.loaded.block.set_work(r);
    }

    /// Asks the library to put everything back and leave, and waits for that. A crash shortly
    /// afterwards is still noticed: the watcher stays a little longer, and the marker tells the
    /// next start if Ace Rig closes before that.
    pub fn stop(mut self) -> Result<(), String> {
        self.leave()
    }

    fn leave(&mut self) -> Result<(), String> {
        if self.watcher.take().is_none() {
            return Ok(());
        }
        let l = &self.loaded;
        if l.done.load(Acquire) {
            return Ok(()); // It had already ended by itself, and the watcher deals with that.
        }
        l.mark_leaving();
        l.block.asked.store(1, Release);
        l.leaving.store(true, Release);
        unsafe { SetEvent(l.stop.0) };
        let left = || l.out() || gone(&l.process);
        let until = Instant::now() + Duration::from_secs(8);
        while !left() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        let ok = left();
        l.done.store(true, Release);
        ok.then_some(()).ok_or_else(|| "The taskbar has not answered yet. It is put back as soon as it does.".into())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.leave();
    }
}

fn gone(process: &Handle) -> bool {
    unsafe { WaitForSingleObject(process.0, 0) == WAIT_OBJECT_0 }
}

/// An NTSTATUS error code: the process ended by a crash. Only for one that has ended.
fn crashed(process: &Handle) -> bool {
    let mut code = 0;
    unsafe { GetExitCodeProcess(process.0, &mut code) != 0 && code >= 0xC000_0000 }
}

/// Time during which the PC was awake.
fn awake() -> Duration {
    let mut t = 0;
    unsafe { QueryUnbiasedInterruptTime(&mut t) };
    Duration::from_nanos(t.saturating_mul(100))
}

/// Tells a taskbar that hangs from one, or an Ace Rig, that only slept.
struct Pulse {
    beat: u32,
    since: Duration,
    looked: Duration,
}

impl Pulse {
    /// Looks are far closer together than this unless everything stood still.
    const GAP: Duration = Duration::from_secs(2);

    fn new(beat: u32, now: Duration) -> Self {
        Pulse { beat, since: now, looked: now }
    }
    /// How long the taskbar has been silent while it could have been heard.
    fn silent(&mut self, beat: u32, now: Duration) -> Duration {
        if beat != self.beat || now.saturating_sub(self.looked) > Self::GAP {
            (self.beat, self.since) = (beat, now);
        }
        self.looked = now;
        now.saturating_sub(self.since)
    }
}

/// Stands by in a process of its own, for the case that Ace Rig is ended and cannot see how
/// Explorer gets on with the library's leaving.
pub struct Follower {
    guard: Guard,
    explorer: Option<(u32, Handle)>,
    loaded: bool,
    mark: Option<Mark>,
}

impl Follower {
    /// Returns once process `rig` has ended. `find` says which process the taskbar is in.
    pub fn follow(dir: &Path, rig: u32, find: impl Fn() -> Option<u32>) -> Follower {
        let mut f = Follower { guard: Guard::new(dir), explorer: None, loaded: false, mark: None };
        let rig = Handle(unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, rig) });
        loop {
            // Held on to, so that it can still say how it ended.
            if f.explorer.as_ref().is_none_or(|(_, h)| gone(h)) {
                let open = |pid| (pid, Handle(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, pid) }));
                f.explorer = find().map(open).filter(|(_, h)| !h.0.is_null());
            }
            f.loaded = f.explorer.as_ref().is_some_and(|(pid, _)| !proto::settled_in(*pid));
            if rig.0.is_null() || unsafe { WaitForSingleObject(rig.0, 1000) } != WAIT_TIMEOUT {
                break;
            }
        }
        if let Some((pid, _)) = &f.explorer {
            f.loaded |= !proto::settled_in(*pid);
            f.mark = f.guard.current(*pid);
            if f.mark.is_none() && f.loaded && !shutting_down() {
                f.mark = f.guard.begin_leaving(*pid);
            }
        }
        f
    }

    /// Watches Explorer until the library has been gone for `after`, and settles the marker.
    pub fn see_off(self, after: Duration) {
        let Some((pid, process)) = &self.explorer else { return };
        if !self.loaded && self.mark.is_none() {
            return;
        }
        let settle = || {
            if let Some(m) = &self.mark {
                self.guard.end(m);
            }
        };
        let begun = Instant::now();
        let mut out_at: Option<Instant> = None;
        while out_at.is_none_or(|t| t.elapsed() < after) {
            unsafe { WaitForSingleObject(process.0, 50) };
            // A new Ace Rig has loaded it again, and looks after that itself.
            if self.mark.as_ref().is_some_and(|m| self.guard.replaced(m)) {
                return;
            }
            if gone(process) {
                if crashed(process) || (out_at.is_none() && !shutting_down()) {
                    self.guard.trip("Windows Explorer closed while the taskbar part was leaving, after Ace Rig had ended.");
                } else {
                    settle();
                }
                return;
            }
            if out_at.is_none() && proto::settled_in(*pid) {
                out_at = Some(Instant::now());
            }
            if out_at.is_none() && begun.elapsed() > Duration::from_secs(600) {
                return; // The marker says the rest.
            }
        }
        settle();
    }
}

/// Follows one load to its end, and Explorer for a little longer.
fn watch(l: &Loaded, opt: &Options, on_event: &dyn Fn(Event)) {
    let begun = awake();
    let mut healthy = false;
    let mut seen = 0;
    let mut able = true;
    let mut heard = String::new();
    let mut told: Vec<String> = Vec::new();
    let mut pulse = Pulse::new(l.block.beat.load(Relaxed), begun);
    let end = |e: Event| {
        l.done.store(true, Release);
        on_event(e);
    };
    let tripped = |why: &str| {
        l.guard.trip(why);
        end(Event::Tripped(why.into()));
    };
    let crashed = || crashed(&l.process);
    loop {
        unsafe { WaitForSingleObject(l.process.0, 50) };
        let leaving = l.leaving.load(Acquire);
        if !leaving {
            for (kind, a, b) in l.block.receive(&mut seen) {
                match kind {
                    proto::EV_RESIZED if (crate::geom::MIN_THICKNESS..=crate::geom::MAX_THICKNESS).contains(&a) => on_event(Event::Resized(a)),
                    proto::EV_MENU => on_event(Event::Menu { x: a as i32, y: b as i32 }),
                    _ => {}
                }
            }
        }
        if gone(&l.process) {
            // However long it had been running, a crash is a crash.
            if !crashed() && leaving && l.out() {
                return l.unmark(); // Closed the ordinary way, after everything was put back.
            }
            if !crashed() && (shutting_down() || (healthy && !leaving)) {
                l.unmark();
                return end(Event::Closed);
            }
            return tripped(if leaving {
                "Windows Explorer closed or restarted while the taskbar part was being taken out."
            } else {
                "Windows Explorer closed or restarted while the taskbar part was loaded."
            });
        }
        if leaving {
            break;
        }
        match l.block.state.load(Acquire) {
            proto::STATE_OFF => {
                l.mark_leaving();
                end(Event::Left(l.block.reason()));
                break;
            }
            proto::STATE_FAULT => return tripped(&l.block.reason()),
            _ => {}
        }
        // Read twice the same: it may be in the middle of being written.
        let now = l.block.reason();
        if l.block.state.load(Acquire) == proto::STATE_ON && now == heard && !now.is_empty() && told.len() < 20 && !told.contains(&now) {
            told.push(now.clone());
            on_event(Event::Remark(now.clone()));
        }
        heard = now;
        let caps = l.block.caps.load(Acquire);
        let can = caps & proto::CAP_THICKNESS != 0;
        // Until the search has ended nothing is certain.
        if can != able && (can || caps & proto::CAP_KNOWN != 0) {
            able = can;
            on_event(if can { Event::Able } else { Event::Unable(l.block.reason()) });
        }
        let now = awake();
        if pulse.silent(l.block.beat.load(Relaxed), now) > opt.hang {
            unsafe { SetEvent(l.stop.0) };
            return tripped("The taskbar stopped responding while the taskbar part was loaded.");
        }
        if !healthy && now.saturating_sub(begun) > opt.healthy {
            healthy = true;
            l.unmark();
            on_event(Event::Healthy);
        }
    }
    // It is leaving, or has just left. What was called last may still go wrong.
    let mut out_at: Option<Instant> = None;
    while out_at.is_none_or(|t| t.elapsed() < opt.after) {
        unsafe { WaitForSingleObject(l.process.0, 50) };
        if gone(&l.process) {
            // Restarted by the user, for one. While the library is still in there, though, that
            // may be how a hang was ended.
            if !crashed() && (shutting_down() || out_at.is_some() || l.out()) {
                break;
            }
            return tripped("Windows Explorer closed or restarted while the taskbar part was being taken out, or just after.");
        }
        if out_at.is_none() && l.out() {
            if l.block.state.load(Acquire) == proto::STATE_FAULT {
                return tripped(&l.block.reason());
            }
            out_at = Some(Instant::now());
        }
    }
    l.unmark();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_installers_build_needs_no_switch() {
        let rig = Path::new("C:\\x\\Ace-Rig.exe");
        assert!(may(rig, false, true, false), "the installed one");
        for (debug, installer) in [(true, false), (true, true), (false, false)] {
            assert!(!may(rig, debug, installer, false), "the saved yes is for the installed one");
            assert!(may(rig, debug, installer, true));
        }
        for other in ["C:\\x\\ace_rig_lib-1.exe", "C:\\ace-rig.exe\\x.exe", "C:\\"] {
            assert!(!may(Path::new(other), false, true, true), "{other}");
        }
    }

    #[test]
    fn sleep_is_not_a_hang() {
        let ms = Duration::from_millis;
        let mut p = Pulse::new(1, ms(0));
        for t in (50..3000).step_by(50) {
            assert_eq!(p.silent(1, ms(t)), ms(t), "silence adds up");
        }
        assert_eq!(p.silent(2, ms(3000)), ms(0), "heard");
        assert_eq!(p.silent(2, ms(4000)), ms(1000));
        // The PC slept, or Ace Rig was held up: nobody was listening.
        assert_eq!(p.silent(2, ms(3_600_000)), ms(0));
        assert_eq!(p.silent(2, ms(3_600_050)), ms(50));
        for t in (3_600_100..3_610_000).step_by(100) {
            p.silent(2, ms(t));
        }
        assert!(p.silent(2, ms(3_610_000)) > ms(8000), "a real hang after waking still counts");
        let (a, b) = (awake(), Instant::now());
        std::thread::sleep(ms(60));
        assert!(awake() - a >= ms(40) && awake() - a <= b.elapsed() + ms(40));
    }
}
