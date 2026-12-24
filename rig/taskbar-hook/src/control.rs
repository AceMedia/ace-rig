//! Ace Rig's side: loads the library into the taskbar's process, watches it, takes it out.
//!
//! Loading uses SetWindowsHookEx on the taskbar's one thread, for the moment it takes to
//! deliver one message. The library then holds itself in and the hook is removed.

use crate::geom::Rect;
use crate::guard::Guard;
use crate::proto::{self, wide, Block, Config, Handle, Messages, Setup};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::*};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::LibraryLoader::*;
use windows_sys::Win32::System::SystemInformation::GetWindowsDirectoryW;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// The name of the library's hook procedure.
pub const EXPORT: &str = "ace_taskbar_hook";
/// The owner's agreement to touch the real taskbar, as a file in the state folder.
pub const LIVE_FILE: &str = "ALLOW-LIVE";

/// Proof that the owner agreed to use the real taskbar. There is no other way to get one.
#[derive(Clone)]
pub struct LiveConsent(());

impl LiveConsent {
    pub fn from_file(dir: &Path) -> Option<Self> {
        ["", ".txt"].iter().any(|e| dir.join(format!("{LIVE_FILE}{e}")).exists()).then_some(LiveConsent(()))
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
        Target::Live(_) => {
            let all = windows_of_class(std::ptr::null_mut(), proto::LIVE_CLASS);
            let [w] = all[..] else {
                return no("There is not exactly one Windows taskbar.");
            };
            let (pid, tid) = owner_of(w);
            if !image_of(pid).is_some_and(|p| p.eq_ignore_ascii_case(&explorer())) {
                return no("The taskbar does not belong to Windows Explorer.");
            }
            for child in ["Windows.UI.Composition.DesktopWindowContentBridge", "Start", "TrayNotifyWnd", "ReBarWindow32"] {
                let found = windows_of_class(w, child);
                if found.len() != 1 || owner_of(found[0]) != (pid, tid) {
                    return Err(Refusal::Unsupported(format!("This version of Windows builds its taskbar another way ({child}).")));
                }
            }
            Ok((w, pid, tid, proto::LIVE_CLASS.into()))
        }
    }
}

/// Whether the target looks like something the library can work on. Changes nothing.
pub fn check(target: &Target) -> Result<(), Refusal> {
    find(target).map(|_| ())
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
}

/// The library at work in one process.
pub struct Session {
    loaded: Arc<Loaded>,
    guard: Arc<Mutex<Guard>>,
    watcher: Option<std::thread::JoinHandle<()>>,
}

fn nonce() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    // Seeded by the system's random numbers.
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u32(std::process::id());
    h.finish() | 1
}

/// Delivers the one message that makes the library attach.
fn deliver(dll: &Path, window: HWND, thread: u32, attach: u32, nonce: u64) -> Result<(), String> {
    let path = wide(&dll.to_string_lossy());
    unsafe {
        let module = LoadLibraryExW(path.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32);
        if module.is_null() {
            return Err(proto::last("Loading the taskbar library"));
        }
        let result = (|| {
            let name = format!("{EXPORT}\0");
            let proc = GetProcAddress(module, name.as_ptr()).ok_or("The taskbar library is not the right one.")?;
            let proc: HOOKPROC = Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "system" fn(i32, WPARAM, LPARAM) -> LRESULT>(proc));
            let hook = SetWindowsHookExW(WH_CALLWNDPROC, proc, module, thread);
            if hook.is_null() {
                return Err(proto::last("SetWindowsHookEx"));
            }
            let mut answer = 0;
            let sent = SendMessageTimeoutW(window, attach, nonce as WPARAM, 0, SMTO_ABORTIFHUNG, 4000, &mut answer);
            let failure = (sent == 0).then(|| proto::last("Reaching the taskbar"));
            UnhookWindowsHookEx(hook);
            failure.map_or(Ok(()), Err)
        })();
        FreeLibrary(module);
        result
    }
}

impl Session {
    pub fn start(target: &Target, opt: &Options, config: Config, on_event: impl Fn(Event) + Send + 'static) -> Result<Session, Refusal> {
        let guard = Guard::new(&opt.dir);
        if guard.switched_off() {
            return Err(Refusal::Tripped(format!("The file OFF in {} keeps it off. Delete it to use this again.", opt.dir.display())));
        }
        if let Some(why) = guard.tripped() {
            return Err(Refusal::Tripped(why));
        }
        if !opt.dll.is_absolute() || !opt.dll.is_file() {
            return Err(Refusal::Failed("The taskbar library is missing from this installation.".into()));
        }
        let (window, pid, thread, class) = find(target)?;
        let fail = Refusal::Failed;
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
        let setup = Setup { live: matches!(target, Target::Live(_)), target_pid: pid, window: window as usize as u32, class: &class, dir: &dir, screen, work: screen, config };
        let block = proto::create(number, &setup).map_err(fail)?;
        let messages = Messages::register();

        guard.begin(pid).map_err(fail)?;
        // The library itself refuses while an earlier copy is still leaving, so a signal
        // left over from that copy is cleared by the library, not here.
        if let Err(e) = deliver(&opt.dll, window, thread, messages.attach, number) {
            unsafe { SetEvent(stop.0) };
            unsafe { WaitForSingleObject(process.0, 300) };
            if gone(&process) {
                let why = "Windows Explorer closed while the taskbar part was being loaded.";
                guard.trip(why);
                return Err(Refusal::Tripped(why.into()));
            }
            // The message may still arrive later; the library looks at this first.
            block.cancel();
            guard.end();
            return Err(fail(e));
        }
        match block.state.load(Acquire) {
            proto::STATE_ON => {}
            proto::STATE_REFUSED => {
                guard.end();
                return Err(Refusal::Unsupported(block.reason()));
            }
            _ => {
                unsafe { SetEvent(stop.0) };
                block.cancel();
                guard.end();
                return Err(fail("The taskbar library did not answer.".into()));
            }
        }
        let loaded = Arc::new(Loaded { window: window as usize, block, stop, process, messages, leaving: AtomicBool::new(false), done: AtomicBool::new(false) });
        let guard = Arc::new(Mutex::new(guard));
        let (l, g, o) = (loaded.clone(), guard.clone(), opt.clone());
        let watcher = std::thread::spawn(move || watch(&l, &g, &o, &on_event));
        Ok(Session { loaded, guard, watcher: Some(watcher) })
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

    /// Asks the library to put everything back and leave, and waits for it.
    pub fn stop(mut self) -> Result<(), String> {
        self.leave()
    }

    fn leave(&mut self) -> Result<(), String> {
        let l = &self.loaded;
        let over = l.done.load(Acquire);
        l.leaving.store(true, Release);
        unsafe { SetEvent(l.stop.0) };
        let left = || l.block.out.load(Acquire) == 1 || gone(&l.process);
        let until = Instant::now() + Duration::from_secs(8);
        while !left() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        let ok = left();
        l.done.store(true, Release);
        if let Some(w) = self.watcher.take() {
            // The listener may itself be what is calling this.
            if w.thread().id() != std::thread::current().id() {
                let _ = w.join();
            }
        }
        if ok {
            // When it had already ended by itself, the watcher dealt with the marker.
            if !over {
                self.guard.lock().unwrap_or_else(|e| e.into_inner()).end();
            }
            Ok(())
        } else {
            Err("The taskbar has not answered yet. It is put back as soon as it does.".into())
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if self.watcher.is_some() {
            let _ = self.leave();
        }
    }
}

fn gone(process: &Handle) -> bool {
    unsafe { WaitForSingleObject(process.0, 0) == WAIT_OBJECT_0 }
}

fn watch(l: &Loaded, guard: &Mutex<Guard>, opt: &Options, on_event: &dyn Fn(Event)) {
    let guard = || guard.lock().unwrap_or_else(|e| e.into_inner());
    let begun = Instant::now();
    let mut healthy = false;
    let mut seen = 0;
    let (mut beat, mut beat_at) = (l.block.beat.load(Relaxed), Instant::now());
    let end = |e: Event| {
        l.done.store(true, Release);
        on_event(e);
    };
    while !l.done.load(Acquire) {
        unsafe { WaitForSingleObject(l.process.0, 50) };
        for (kind, a, b) in l.block.receive(&mut seen) {
            match kind {
                proto::EV_RESIZED if (crate::geom::MIN_THICKNESS..=crate::geom::MAX_THICKNESS).contains(&a) => on_event(Event::Resized(a)),
                proto::EV_MENU => on_event(Event::Menu { x: a as i32, y: b as i32 }),
                _ => {}
            }
        }
        if gone(&l.process) {
            let mut code = 0;
            unsafe { GetExitCodeProcess(l.process.0, &mut code) };
            // An NTSTATUS error code means it crashed, however long it had been running.
            if !healthy || code >= 0xC000_0000 {
                let why = "Windows Explorer closed or restarted while the taskbar part was loaded.";
                guard().trip(why);
                return end(Event::Tripped(why.into()));
            }
            guard().end();
            return end(Event::Closed);
        }
        if l.leaving.load(Acquire) {
            std::thread::sleep(Duration::from_millis(5));
            continue;
        }
        match l.block.state.load(Acquire) {
            proto::STATE_OFF => {
                guard().end();
                return end(Event::Left(l.block.reason()));
            }
            proto::STATE_FAULT => {
                let why = l.block.reason();
                guard().trip(&why);
                return end(Event::Tripped(why));
            }
            _ => {}
        }
        let now = l.block.beat.load(Relaxed);
        if now != beat {
            (beat, beat_at) = (now, Instant::now());
        } else if beat_at.elapsed() > opt.hang {
            unsafe { SetEvent(l.stop.0) };
            let why = "The taskbar stopped responding while the taskbar part was loaded.";
            guard().trip(why);
            return end(Event::Tripped(why.into()));
        }
        if !healthy && begun.elapsed() > opt.healthy {
            healthy = true;
            guard().end();
            on_event(Event::Healthy);
        }
    }
}
