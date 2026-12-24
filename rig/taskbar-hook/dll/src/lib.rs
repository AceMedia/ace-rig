//! The library that is loaded into the taskbar's process.
//!
//! Rules it lives by:
//! - It changes nothing until every check in `start` has passed.
//! - Every way in from Windows counts itself in `INSIDE` and catches panics.
//! - A worker thread waits for the kill switch, for Ace Rig's end and for the OFF file. Any
//!   of them puts the taskbar back, on the taskbar's own thread, and then unloads.
//! - The worker never calls into the taskbar's XAML itself: that can hang, and is done by a
//!   second thread, the scout.
//! - It is only unloaded when no window leads to it, the scout has ended, no object of ours is
//!   held by anyone, and the taskbar's thread has provably left its code. If that cannot be
//!   shown, it stays in memory doing nothing.

#![allow(linker_messages)] // About exporting the two COM entry points by name.

mod bar;
mod tap;
mod work;
mod xaml;

use bar::Bar;
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicPtr, AtomicU32, Ordering::*};
use std::sync::Mutex;
use taskbar_hook::proto::{self, Block, Handle, Messages};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::LibraryLoader::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const IDLE: u32 = 0;
const BUSY: u32 = 1;
static PHASE: AtomicU32 = AtomicU32::new(IDLE);
static CORE: AtomicPtr<Core> = AtomicPtr::new(std::ptr::null_mut());
static INSIDE: AtomicI32 = AtomicI32::new(0);
static ATTACH: AtomicU32 = AtomicU32::new(0);

/// Counts a call from Windows into this library for as long as it runs.
struct Inside;
impl Inside {
    fn enter() -> Self {
        INSIDE.fetch_add(1, SeqCst);
        Inside
    }
}
impl Drop for Inside {
    fn drop(&mut self) {
        INSIDE.fetch_sub(1, SeqCst);
    }
}

/// One load. Made on the taskbar's thread, freed by the worker once nothing can reach it.
struct Core {
    block: Block,
    stop: Handle,
    owner: Handle,
    thread: Handle,
    nudge: Handle,
    messages: Messages,
    tray: usize,
    /// The taskbar thread has put everything back.
    clean: AtomicBool,
    /// Says to other programs that the taskbar is not as Windows had it.
    held: Mutex<Option<Handle>>,
    /// It is leaving without Ace Rig having asked for it, so nobody else may be there to show
    /// a taskbar that Ace Rig had hidden.
    rescue: AtomicBool,
    work: work::Wanted,
    /// How many lessons it took, see `teach`.
    lessons: AtomicU32,
    /// The worker is to look for the taskbar's elements, and what it found.
    look: AtomicBool,
    found: Mutex<Option<Result<Vec<u64>, String>>>,
    /// Used on the taskbar's thread only, apart from `screen`.
    bar: Bar,
}
unsafe impl Sync for Core {}

impl Core {
    /// Gives up: says why, and has the worker take everything out.
    fn fault(&self, why: &str) {
        if self.block.state.load(Acquire) == proto::STATE_ON {
            self.block.set_state(proto::STATE_FAULT, why);
        }
        self.leave();
    }
    fn leave(&self) {
        unsafe { SetEvent(self.stop.0) };
    }
    fn nudge(&self) {
        unsafe { SetEvent(self.nudge.0) };
    }
    fn look(&self) {
        self.look.store(true, Release);
        self.nudge();
    }
    fn take_found(&self) -> Option<Result<Vec<u64>, String>> {
        self.found.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

fn core() -> Option<&'static Core> {
    unsafe { CORE.load(Acquire).as_ref() }
}

/// Runs `f`; a panic ends the whole load instead of reaching Explorer.
fn guarded<R>(f: impl FnOnce() -> R) -> Option<R> {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(r) => Some(r),
        Err(_) => {
            if let Some(c) = core() {
                c.fault("The taskbar part had an internal error.");
            }
            None
        }
    }
}

/// The hook procedure. Installed by Ace Rig on the taskbar's thread just long enough to
/// deliver one message.
///
/// # Safety
/// Called by Windows as a WH_CALLWNDPROC hook.
#[no_mangle]
pub unsafe extern "system" fn ace_taskbar_hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    let _inside = Inside::enter();
    if code >= 0 && l != 0 {
        guarded(|| {
            let m = &*(l as *const CWPSTRUCT);
            if ATTACH.load(Relaxed) == 0 {
                ATTACH.store(Messages::register().attach, Relaxed);
            }
            if m.message == ATTACH.load(Relaxed) && m.message != 0 {
                attach(m.hwnd, m.wParam as u64);
            }
        });
    }
    CallNextHookEx(std::ptr::null_mut(), code, w, l)
}

fn attach(window: HWND, nonce: u64) {
    let Ok(block) = proto::open(nonce, window as usize as u32) else {
        return;
    };
    if PHASE.compare_exchange(IDLE, BUSY, SeqCst, SeqCst).is_err() {
        block.set_state(proto::STATE_REFUSED, "An earlier copy of the taskbar part is still in Explorer. Try again in a moment.");
        return;
    }
    if let Err((block, why)) = start(window, block) {
        block.set_state(proto::STATE_REFUSED, &why);
        PHASE.store(IDLE, SeqCst);
    }
}

fn explorer() -> bool {
    let mut buf = [0u16; 1024];
    let n = unsafe { GetModuleFileNameW(std::ptr::null_mut(), buf.as_mut_ptr(), 1024) } as usize;
    String::from_utf16_lossy(&buf[..n.min(1024)]).to_lowercase().ends_with("\\explorer.exe")
}

fn has(dir: &str, files: &[&str]) -> bool {
    files.iter().any(|f| std::path::Path::new(dir).join(f).exists())
}

/// Lets a test make a step take long. Only in the stand-in.
fn dawdle(block: &Block, file: &str) {
    if !block.live() && has(&block.dir(), &[file]) {
        unsafe { Sleep(6000) };
    }
}

/// Every reason not to touch this window. None when all is well.
fn objection(window: HWND, block: &Block) -> Option<&'static str> {
    let mut pid = 0;
    let thread = unsafe { GetWindowThreadProcessId(window, &mut pid) };
    let class = bar::class_of(window);
    let real = class == proto::LIVE_CLASS;
    if unsafe { thread != GetCurrentThreadId() || pid != GetCurrentProcessId() } {
        Some("The message came to the wrong thread.")
    } else if class != block.class() {
        Some("The window is not the one that was asked for.")
    } else if (real || explorer()) && !block.live() {
        Some("The real taskbar was not allowed.")
    } else if block.live() && !(real && explorer()) {
        Some("This is not the Windows taskbar.")
    } else if has(&block.dir(), &proto::OFF_FILES) {
        Some("The file OFF keeps it off.")
    } else {
        None
    }
}

fn start(window: HWND, block: Block) -> Result<(), (Block, String)> {
    if let Some(why) = objection(window, &block) {
        return Err((block, why.into()));
    }
    unsafe {
        let made = (|| {
            let owner = Handle(OpenProcess(PROCESS_SYNCHRONIZE, 0, block.owner_pid()));
            let thread = Handle(OpenThread(THREAD_SYNCHRONIZE, 0, GetCurrentThreadId()));
            let nudge = Handle(CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()));
            if owner.0.is_null() || thread.0.is_null() || nudge.0.is_null() {
                return Err(proto::last("Watching Ace Rig"));
            }
            let stop = proto::stop_event(GetCurrentProcessId())?;
            dawdle(&block, "TEST-SLOW-START");
            ResetEvent(stop.0);
            // Ace Rig gives a load up by first cancelling the block and then setting the event.
            // Either the event is set after this, or the block is seen to be cancelled here.
            if !block.valid() {
                return Err("Ace Rig had given up waiting.".into());
            }
            let config = block.read_config().ok_or("The settings were not understood.")?;
            let bar = Bar::new(window, &block, config)?;
            Ok((owner, thread, nudge, stop, bar, proto::hold()?))
        })();
        let (owner, thread, nudge, stop, bar, held) = match made {
            Ok(m) => m,
            Err(e) => return Err((block, e)),
        };

        // From here the library holds itself in memory.
        let mut module = std::ptr::null_mut();
        let here = ace_taskbar_hook as *const () as *const u16;
        if GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, here, &mut module) == 0 {
            return Err((block, proto::last("GetModuleHandleEx")));
        }
        let core = Box::into_raw(Box::new(Core {
            block,
            stop,
            owner,
            thread,
            nudge,
            messages: Messages::register(),
            tray: window as usize,
            clean: AtomicBool::new(false),
            held: Mutex::new(Some(held)),
            rescue: AtomicBool::new(false),
            work: work::Wanted::default(),
            lessons: AtomicU32::new(0),
            look: AtomicBool::new(false),
            found: Mutex::default(),
            bar,
        }));
        CORE.store(core, Release);
        // Suspended until the windows are hooked, so that it cannot leave before that.
        let thread = CreateThread(std::ptr::null(), 0, Some(worker), module, CREATE_SUSPENDED, std::ptr::null_mut());
        if thread.is_null() {
            CORE.store(std::ptr::null_mut(), Release);
            let core = Box::from_raw(core);
            FreeLibrary(module); // The hook that called us still holds one.
            return Err((core.block, "A thread could not be started.".into()));
        }
        let thread = Handle(thread);
        let c = &*core;
        if c.block.valid() {
            c.block.set_state(proto::STATE_ON, "");
            guarded(|| c.bar.begin(c));
        } else {
            c.leave(); // Nothing was changed yet.
        }
        ResumeThread(thread.0);
        Ok(())
    }
}

/// Sees the messages the taskbar's thread takes from its queue.
unsafe extern "system" fn queue_hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    let _inside = Inside::enter();
    if code == HC_ACTION as i32 && w == PM_REMOVE as usize && l != 0 {
        guarded(|| {
            if let Some(c) = core() {
                c.bar.queued(c, &*(l as *const MSG));
            }
        });
    }
    CallNextHookEx(std::ptr::null_mut(), code, w, l)
}

/// What the taskbar's windows call instead of their own procedure. It may be unwound through
/// by Explorer's own exceptions, hence "system-unwind"; our own panics never get this far.
unsafe extern "system-unwind" fn window_proc(w: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let _inside = Inside::enter();
    let Some((c, old)) = core().and_then(|c| Some((c, c.bar.old_proc(w)?))) else {
        return DefWindowProcW(w, m, wp, lp);
    };
    let mut before = bar::Before::default();
    if let Some(Some(answer)) = guarded(|| c.bar.before(c, w, m, wp, lp, &mut before)) {
        return answer;
    }
    let answer = CallWindowProcW(old, w, m, wp, lp);
    guarded(|| c.bar.after(c, w, m, lp, &before));
    answer
}

#[link(name = "user32")]
extern "system-unwind" {
    fn CallWindowProcW(old: isize, w: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT;
}

/// Sends a message to the taskbar and waits up to `ms` for the answer.
fn ask(c: &Core, m: u32, ms: u32) -> bool {
    ask_with(c, m, 0, ms)
}

fn ask_with(c: &Core, m: u32, wp: WPARAM, ms: u32) -> bool {
    let mut answer = 0;
    unsafe { SendMessageTimeoutW(c.tray as HWND, m, wp, 0, SMTO_ABORTIFHUNG | SMTO_BLOCK, ms, &mut answer) != 0 }
}

unsafe extern "system" fn worker(module: *mut c_void) -> u32 {
    if catch_unwind(|| run(module)).unwrap_or(false) {
        FreeLibraryAndExitThread(module, 0);
    }
    // Something may still lead here: stay in memory, doing nothing.
    0
}

/// Hands the taskbar's thread what was found.
fn tell(c: &Core, found: Result<Vec<u64>, String>) {
    *c.found.lock().unwrap_or_else(|e| e.into_inner()) = Some(found);
    unsafe { PostMessageW(c.tray as HWND, c.messages.apply, 0, 0) };
}

/// The thread that looks for the taskbar's elements. Windows gives no time limit for those
/// calls, so the worker must not make them: it is the one that has to react.
unsafe extern "system" fn scouting(module: *mut c_void) -> u32 {
    let _ = catch_unwind(|| {
        // The worker frees the core only after this thread has ended.
        let Some(c) = core() else { return };
        dawdle(&c.block, "TEST-SLOW-XAML");
        let ready = if tap::connected() { Ok(()) } else { tap::connect(module) };
        let found = ready.and_then(|_| tap::elements());
        if found.is_err() {
            Sleep(300);
        }
        tell(c, found);
    });
    0
}

/// The scout, while there is one, and when it left.
#[derive(Default)]
struct Scout(Option<(Handle, std::time::Instant)>);

impl Scout {
    /// True once no scout is out any more. Waits up to `ms`.
    fn back(&mut self, ms: u32) -> bool {
        if self.0.as_ref().is_some_and(|(h, _)| unsafe { WaitForSingleObject(h.0, ms) } != WAIT_OBJECT_0) {
            return false;
        }
        self.0 = None;
        true
    }

    /// Looks for the taskbar's elements, when asked to.
    fn look(&mut self, c: &Core, module: *mut c_void, dir: &str) {
        if !c.look.load(Acquire) {
            return;
        }
        if has(dir, &proto::NO_XAML_FILES) {
            c.look.store(false, Release);
            return tell(c, Err("Switched off by the file NO-XAML.".into()));
        }
        if !self.back(0) {
            // One is enough. When it takes very long, go on without the XAML for now.
            if self.0.as_ref().is_some_and(|(_, since)| since.elapsed().as_secs() >= 15) {
                c.look.store(false, Release);
                tell(c, Err("Windows does not answer when asked for the taskbar's elements.".into()));
            }
            return;
        }
        c.look.store(false, Release);
        let thread = unsafe { CreateThread(std::ptr::null(), 0, Some(scouting), module, 0, std::ptr::null_mut()) };
        if thread.is_null() {
            return tell(c, Err("A thread could not be started.".into()));
        }
        self.0 = Some((Handle(thread), std::time::Instant::now()));
    }
}

/// Brings Explorer to believe in its own thickness again after it has had one of ours. It keeps
/// one of its own, and uses it whenever something makes it lay its taskbar out anew. True when
/// it was seen to use its own twice running, or never reacted at all.
///
/// Three things are tried, each once. What else could be done from in here is not known, so
/// after that, on the way out, the library stays and holds the size, and looks again now and
/// then: undisturbed, Explorer was seen to come round by itself.
fn teach(c: &Core, leaving: bool, why: &str) -> bool {
    let thread_ended = || unsafe { WaitForSingleObject(c.thread.0, 0) == WAIT_OBJECT_0 };
    let asked_out = || unsafe { WaitForSingleObject(c.stop.0, 0) == WAIT_OBJECT_0 || WaitForSingleObject(c.owner.0, 0) == WAIT_OBJECT_0 };
    let over = || unsafe { IsWindow(c.tray as HWND) } == 0 || thread_ended() || (!leaving && (asked_out() || has(&c.block.dir(), &proto::OFF_FILES)));
    let (mut own, mut silent, mut lessons, mut pause) = (0, 0, 0, 1u32);
    let mut ever_ours = false;
    loop {
        ask(c, c.messages.tick, 500); // Says that the taskbar is alive.
        let belief = work::probe(c, silent > 0, over);
        if leaving {
            // The shape, and a size Explorer took without asking.
            ask(c, c.messages.detach, 500);
        }
        match belief {
            work::Belief::Stopped => return false,
            work::Belief::Own => {
                (own, silent) = (own + 1, 0);
                if own >= 2 {
                    c.lessons.store(lessons, Release);
                    return true;
                }
                continue;
            }
            work::Belief::Silent => {
                silent += 1;
                if silent < 2 {
                    continue;
                }
                if !ever_ours {
                    return true;
                }
            }
            work::Belief::Ours => {
                (own, silent, ever_ours) = (0, 0, true);
                if lessons < bar::LESSONS {
                    lessons += 1;
                    ask_with(c, c.messages.teach, lessons as WPARAM, 1000);
                    continue;
                }
            }
        }
        if !leaving {
            return false;
        }
        if c.block.state.load(Acquire) == proto::STATE_ON {
            let why = format!("{why} Explorer still uses the size the taskbar had, so the taskbar part stays and holds Windows' own until it stops.");
            c.block.set_state(proto::STATE_OFF, why.trim());
        }
        // The taskbar is as it was, so nobody need wait.
        c.block.out.store(1, Release);
        for _ in 0..pause * 5 {
            if over() {
                return false;
            }
            unsafe { Sleep(200) };
        }
        pause = (pause * 2).min(30);
        ask(c, c.messages.detach, 500);
    }
}

/// Watches until it is time to leave, then takes everything out. True when the library may
/// be freed.
fn run(module: *mut c_void) -> bool {
    let Some(c) = core() else { return false };
    let dir = c.block.dir();
    let mut scout = Scout::default();
    let why = loop {
        let signals = [c.stop.0, c.owner.0, c.nudge.0];
        match unsafe { WaitForMultipleObjects(3, signals.as_ptr(), 0, if tap::connected() { 250 } else { 1000 }) } {
            WAIT_OBJECT_0 => break "",
            1 => break "Ace Rig closed.",
            2 => {
                work::settle(c, false);
                scout.look(c, module, &dir);
            }
            WAIT_TIMEOUT => {
                if has(&dir, &proto::OFF_FILES) {
                    break "The file OFF took it out.";
                }
                if unsafe { IsWindow(c.tray as HWND) } == 0 {
                    break "The taskbar closed.";
                }
                ask(c, c.messages.tick, 500);
                work::settle(c, false);
                scout.look(c, module, &dir);
                if c.work.unlearned.swap(false, SeqCst) {
                    // The size was withdrawn, and the library stays.
                    c.block.settling.store(1, Release);
                    let learned = teach(c, false, "");
                    ask_with(c, c.messages.teach, if learned { bar::LEARNED } else { bar::TIRED }, 1000);
                    if !learned {
                        c.block.remark("Explorer still uses the size the taskbar had. It is held at Windows' own.");
                    }
                    c.block.settling.store(0, Release);
                }
            }
            _ => {
                c.fault("Waiting failed.");
                break "";
            }
        }
    };

    c.rescue.store(c.block.asked.load(Acquire) != 1, Release);
    c.block.settling.store(1, Release);

    let thread_ended = || unsafe { WaitForSingleObject(c.thread.0, 0) == WAIT_OBJECT_0 };
    let window_there = || unsafe { IsWindow(c.tray as HWND) != 0 };
    let mut wait = 20;
    let mut since: Option<std::time::Instant> = None;
    // First everything goes back; the hooks stay, so that Explorer can be watched.
    while !c.bar.leaving() && window_there() && !thread_ended() {
        if !ask(c, c.messages.detach, 2000) || !c.bar.leaving() {
            unsafe { Sleep(wait) };
            wait = (wait * 2).min(1000);
        }
    }
    work::settle(c, true);
    if c.work.ours.load(SeqCst) != 0 {
        teach(c, true, why);
    }
    wait = 20;
    while !c.clean.load(Acquire) && window_there() && !thread_ended() {
        if !ask_with(c, c.messages.detach, bar::LET_GO, 2000) || !c.clean.load(Acquire) {
            // Hung, or someone else has hooked the window over us and must go first.
            unsafe { Sleep(wait) };
            let soon = since.get_or_insert_with(std::time::Instant::now).elapsed().as_secs() < 2;
            wait = (wait * 2).min(if soon { 60 } else { 1000 });
            if soon {
                work::settle(c, true);
            }
        }
    }
    work::settle(c, true);
    drop(c.held.lock().unwrap_or_else(|e| e.into_inner()).take());

    if !scout.back(3000) {
        // Everything is as it was, so Ace Rig need not wait. But the scout is still in our code
        // and uses the core: both stay until it is back, however long that takes.
        if c.block.state.load(Acquire) == proto::STATE_ON {
            c.block.set_state(proto::STATE_OFF, why);
        }
        c.block.out.store(1, Release);
        scout.back(INFINITE);
    }
    tap::disconnect(); // In case the site came late.

    // Out of every call that was already on its way, including ones waiting underneath an
    // open menu or dialog. Then one more answer from the thread: it handles messages only
    // outside our code, so the very last instructions have run as well.
    while INSIDE.load(SeqCst) != 0 && !thread_ended() {
        unsafe { Sleep(20) };
    }
    let left = thread_ended() || (window_there() && (0..30).any(|_| ask(c, WM_NULL, 1000)));
    if c.block.state.load(Acquire) == proto::STATE_ON {
        let n = c.lessons.load(Acquire);
        let told = if n > 0 { format!("{why} Explorer took its own size back after lesson {n}.") } else { why.into() };
        c.block.set_state(proto::STATE_OFF, told.trim());
    }
    if left {
        // Before `out`, so that a new load straight afterwards is not turned away.
        let old = CORE.swap(std::ptr::null_mut(), SeqCst);
        let core = unsafe { Box::from_raw(old) };
        let Core { block, .. } = *core;
        PHASE.store(IDLE, SeqCst);
        block.out.store(1, Release);
    } else {
        c.block.out.store(1, Release);
    }
    // XAML may still hold an object of ours, which leads to our code.
    let held = || tap::OBJECTS.load(SeqCst) != 0;
    for _ in 0..100 {
        if !held() {
            break;
        }
        unsafe { Sleep(20) };
    }
    // The last one's release may be on its way out.
    unsafe { Sleep(50) };
    left && !held()
}
