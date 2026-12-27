//! What Ace Rig and the library say to each other: one block of shared memory per load.
//!
//! The block has a name nobody can guess (it holds a random number), only this user may open
//! it, and each side checks what it reads. Every field is an atomic, so a torn or hostile
//! value can be wrong but never undefined behaviour.

use crate::geom::{Rect, MAX_THICKNESS, MIN_THICKNESS};
use std::sync::atomic::{AtomicI32, AtomicU16, AtomicU32, AtomicU64, Ordering::*};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::Authorization::*;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const MAGIC: u32 = u32::from_le_bytes(*b"AceT");
/// Raise this whenever `Shared` or the meaning of a field changes.
pub const VERSION: u32 = 7;

/// The class of the real taskbar. Anything of this class counts as live.
pub const LIVE_CLASS: &str = "Shell_TrayWnd";
/// Set only when the owner agreed to use the real taskbar.
pub const FLAG_LIVE: u32 = 1;

pub const STATE_NEW: u32 = 0;
pub const STATE_ON: u32 = 1;
pub const STATE_OFF: u32 = 2;
/// Refused before anything was changed.
pub const STATE_REFUSED: u32 = 3;
/// Something went wrong while running. It is taking itself out.
pub const STATE_FAULT: u32 = 4;

/// What the library can do on this taskbar, found out after loading. A size of its own needs
/// the taskbar's XAML: without that, what is inside would keep Windows' size.
pub const CAP_THICKNESS: u32 = 1;
pub const CAP_MENU: u32 = 2;
pub const CAP_ALIGN: u32 = 4;
pub const CAP_DOCK: u32 = 8;
/// The search for the taskbar's XAML has ended, so the flags above are final.
pub const CAP_KNOWN: u32 = 16;

pub const EV_RESIZED: u32 = 1;
pub const EV_MENU: u32 = 2;

const EVENTS: usize = 64;
const CONFIG: usize = 10;
const REASON: usize = 600;
const CLASS: usize = 64;
const DIR: usize = 400;

/// Files looked for in the state folder. Either one keeps the library out, and takes it out
/// within a second. The second name is what Explorer makes when it hides file extensions.
pub const OFF_FILES: [&str; 2] = ["OFF", "OFF.txt"];
/// With one of these there, the taskbar's XAML is not touched. Then hardly anything works, not
/// even another size.
pub const NO_XAML_FILES: [&str; 2] = ["NO-XAML", "NO-XAML.txt"];

#[repr(C)]
pub struct Shared {
    magic: AtomicU32,
    version: AtomicU32,
    size: AtomicU32,
    pub flags: AtomicU32,
    nonce: AtomicU64,
    /// Which build of the library was sent.
    build: AtomicU64,
    owner_pid: AtomicU32,
    target_pid: AtomicU32,
    window: AtomicU32,
    /// Stand-in only: its pretend screen and work area.
    screen: [AtomicI32; 4],
    work: [AtomicI32; 4],
    class: [AtomicU16; CLASS],
    dir: [AtomicU16; DIR],

    config_turn: AtomicU32,
    config: [AtomicU32; CONFIG],
    /// See `control::Session::hold_hidden`.
    pub hold: AtomicU32,
    /// 1 when Ace Rig itself asks the library to leave. Without it something has gone wrong,
    /// and a taskbar that Ace Rig had hidden is shown.
    pub asked: AtomicU32,

    pub state: AtomicU32,
    /// 1 once everything was put back. The library may remain, see `settled_in`.
    pub out: AtomicU32,
    pub caps: AtomicU32,
    /// Counts up from the taskbar's own thread, so it stops when that thread hangs.
    pub beat: AtomicU32,
    pub native: AtomicU32,
    reason: [AtomicU16; REASON],
    sent: AtomicU32,
    events: [[AtomicU32; 4]; EVENTS],
}

/// The configuration as numbers, in the shape both sides check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    /// 0 keeps Windows' own.
    pub thickness: u32,
    /// 0 start, 1 centre, 2 end, 3 wherever Windows puts them.
    pub align: u32,
    pub dock: bool,
    pub gap: u32,
    pub radius: u32,
    pub magnify: u32,
    pub opacity: Option<u32>,
    pub drag: bool,
    /// Report a right-click on an empty part.
    pub menu: bool,
    /// Also ask the taskbar not to open its own menu there. Off: the click is only watched.
    pub claim: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config { thickness: 0, align: 3, dock: false, gap: 8, radius: 16, magnify: 100, opacity: None, drag: true, menu: true, claim: false }
    }
}

impl Config {
    /// Brings every value into the range the library accepts.
    pub fn tidy(mut self) -> Self {
        if self.thickness != 0 {
            self.thickness = self.thickness.clamp(MIN_THICKNESS, MAX_THICKNESS);
        }
        self.align = self.align.min(3);
        self.gap = self.gap.min(100);
        self.radius = self.radius.min(200);
        self.magnify = self.magnify.clamp(100, 200);
        self.opacity = self.opacity.map(|o| o.min(100));
        self
    }

    fn pack(self) -> [u32; CONFIG] {
        [
            self.thickness,
            self.align,
            self.dock as u32,
            self.gap,
            self.radius,
            self.magnify,
            self.opacity.unwrap_or(u32::MAX),
            self.drag as u32,
            self.menu as u32,
            self.claim as u32,
        ]
    }

    /// None when any value is out of range: the receiver then keeps what it had.
    fn unpack(v: [u32; CONFIG]) -> Option<Self> {
        let flag = |n: u32| (n <= 1).then_some(n == 1);
        let c = Config {
            thickness: v[0],
            align: v[1],
            dock: flag(v[2])?,
            gap: v[3],
            radius: v[4],
            magnify: v[5],
            opacity: (v[6] != u32::MAX).then_some(v[6]),
            drag: flag(v[7])?,
            menu: flag(v[8])?,
            claim: flag(v[9])?,
        };
        (c == c.tidy()).then_some(c)
    }
}

fn put(to: &[AtomicU16], s: &str) {
    let mut n = 0;
    for u in s.encode_utf16().take(to.len() - 1) {
        to[n].store(u, Relaxed);
        n += 1;
    }
    to[n].store(0, Release);
}

fn get(from: &[AtomicU16]) -> String {
    let v: Vec<u16> = from.iter().map(|a| a.load(Relaxed)).take_while(|&u| u != 0).collect();
    String::from_utf16_lossy(&v)
}

fn put_rect(to: &[AtomicI32; 4], r: Rect) {
    for (a, v) in to.iter().zip([r.l, r.t, r.r, r.b]) {
        a.store(v, Relaxed);
    }
}

fn get_rect(from: &[AtomicI32; 4]) -> Rect {
    let v = |i: usize| from[i].load(Relaxed);
    Rect::new(v(0), v(1), v(2), v(3))
}

impl Shared {
    /// Makes the block unusable, for a load that was given up.
    pub fn cancel(&self) {
        self.magic.store(0, Release);
    }
    /// False once the load was given up.
    pub fn valid(&self) -> bool {
        self.magic.load(Acquire) == MAGIC
    }
    pub fn live(&self) -> bool {
        self.flags.load(Relaxed) & FLAG_LIVE != 0
    }
    pub fn owner_pid(&self) -> u32 {
        self.owner_pid.load(Relaxed)
    }
    pub fn build(&self) -> u64 {
        self.build.load(Relaxed)
    }
    pub fn class(&self) -> String {
        get(&self.class)
    }
    pub fn dir(&self) -> String {
        get(&self.dir)
    }
    pub fn screen(&self) -> Rect {
        get_rect(&self.screen)
    }
    pub fn work(&self) -> Rect {
        let there = (!self.live()).then(|| stand_in_work(self.window.load(Relaxed) as usize)).flatten();
        there.unwrap_or_else(|| get_rect(&self.work))
    }
    pub fn set_work(&self, r: Rect) {
        put_rect(&self.work, r);
        if !self.live() {
            set_stand_in_work(self.window.load(Relaxed) as usize, r, true);
        }
    }
    pub fn reason(&self) -> String {
        get(&self.reason)
    }

    /// Something worth knowing while it stays on, such as why the XAML was not found.
    pub fn remark(&self, what: &str) {
        put(&self.reason, what);
    }

    pub fn set_state(&self, state: u32, reason: &str) {
        put(&self.reason, reason);
        self.state.store(state, Release);
    }

    pub fn write_config(&self, c: Config) {
        self.config_turn.fetch_add(1, AcqRel); // odd: being written
        for (a, v) in self.config.iter().zip(c.tidy().pack()) {
            a.store(v, SeqCst);
        }
        self.config_turn.fetch_add(1, AcqRel);
    }

    pub fn read_config(&self) -> Option<Config> {
        for _ in 0..100 {
            let before = self.config_turn.load(SeqCst);
            let v = std::array::from_fn(|i| self.config[i].load(SeqCst));
            if before & 1 == 0 && before == self.config_turn.load(SeqCst) {
                return Config::unpack(v);
            }
            std::hint::spin_loop();
        }
        None
    }

    /// Library side. Only its one window thread sends.
    pub fn send(&self, kind: u32, a: u32, b: u32) {
        let n = self.sent.load(Relaxed);
        let slot = &self.events[n as usize % EVENTS];
        for (s, v) in slot.iter().zip([kind, a, b, n]) {
            s.store(v, Relaxed);
        }
        self.sent.store(n.wrapping_add(1), Release);
    }

    /// Ace Rig's side: what was sent since `seen`. The oldest are dropped when it fell behind.
    pub fn receive(&self, seen: &mut u32) -> Vec<(u32, u32, u32)> {
        let sent = self.sent.load(Acquire);
        let waiting = sent.wrapping_sub(*seen).min(EVENTS as u32);
        let out = (0..waiting)
            .map(|i| {
                let slot = &self.events[sent.wrapping_sub(waiting - i) as usize % EVENTS];
                (slot[0].load(Relaxed), slot[1].load(Relaxed), slot[2].load(Relaxed))
            })
            .collect();
        *seen = sent;
        out
    }
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A property of a stand-in's window: the scaling it pretends to have.
pub const STAND_IN_DPI: &str = "AceRigTest.Dpi";

pub fn stand_in_dpi(window: usize) -> u32 {
    (unsafe { GetPropW(window as HWND, wide(STAND_IN_DPI).as_ptr()) } as usize as u32).max(96)
}

const STAND_IN_WORK: &str = "AceRigTest.Work";
/// Tells the stand-in that its work area was changed. WM_SETTINGCHANGE cannot be posted.
pub const STAND_IN_CLAIMED: u32 = WM_APP + 3;

/// The pretend work area, kept at the stand-in's window, where every process finds the same.
pub fn stand_in_work(window: usize) -> Option<Rect> {
    let v = unsafe { GetPropW(window as HWND, wide(STAND_IN_WORK).as_ptr()) } as u64;
    let n = |i: u32| (v >> (16 * i)) as i16 as i32;
    (v != 0).then(|| Rect::new(n(0), n(1), n(2), n(3)))
}

/// `tell`: the stand-in hears of it, as Explorer does when someone else changes the real one.
pub fn set_stand_in_work(window: usize, r: Rect, tell: bool) {
    let v = [r.l, r.t, r.r, r.b].iter().rev().fold(0u64, |v, n| v << 16 | *n as u16 as u64);
    unsafe {
        SetPropW(window as HWND, wide(STAND_IN_WORK).as_ptr(), v as HANDLE);
        if tell {
            PostMessageW(window as HWND, STAND_IN_CLAIMED, 0, 0);
        }
    }
}

/// A closed-on-drop kernel handle.
pub struct Handle(pub HANDLE);
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CloseHandle(self.0) };
        }
    }
}

/// The shared block, mapped into this process.
pub struct Block {
    at: *mut Shared,
    _file: Handle,
}
unsafe impl Send for Block {}
unsafe impl Sync for Block {}
impl std::ops::Deref for Block {
    type Target = Shared;
    fn deref(&self) -> &Shared {
        unsafe { &*self.at }
    }
}
impl Drop for Block {
    fn drop(&mut self) {
        unsafe { UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.at.cast() }) };
    }
}

fn block_name(pid: u32, nonce: u64) -> Vec<u16> {
    wide(&format!("Local\\AceRig.Taskbar.{pid}.{nonce:016x}"))
}

/// The kill switch: setting this event takes the library out of process `pid`, whether or
/// not Ace Rig is running.
pub fn stop_event_name(pid: u32) -> String {
    format!("Local\\AceRig.Taskbar.Stop.{pid}")
}

/// Gives only this user access. Kept alive while the attributes are used.
struct OnlyMe {
    sd: PSECURITY_DESCRIPTOR,
}
impl OnlyMe {
    fn new() -> Result<Self, String> {
        unsafe {
            let mut token = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err(last("OpenProcessToken"));
            }
            let token = Handle(token);
            let mut buf = [0u64; 32];
            let mut n = 0;
            if GetTokenInformation(token.0, TokenUser, buf.as_mut_ptr().cast(), 256, &mut n) == 0 {
                return Err(last("GetTokenInformation"));
            }
            let user = &*(buf.as_ptr() as *const TOKEN_USER);
            let mut sid = std::ptr::null_mut();
            if ConvertSidToStringSidW(user.User.Sid, &mut sid) == 0 {
                return Err(last("ConvertSidToStringSid"));
            }
            let len = (0..).take_while(|&i| *sid.add(i) != 0).count();
            let text = String::from_utf16_lossy(std::slice::from_raw_parts(sid, len));
            LocalFree(sid.cast());
            let mut sd = std::ptr::null_mut();
            let rule = wide(&format!("D:P(A;;GA;;;{text})"));
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(rule.as_ptr(), SDDL_REVISION_1, &mut sd, std::ptr::null_mut()) == 0 {
                return Err(last("security descriptor"));
            }
            Ok(OnlyMe { sd })
        }
    }
    fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: self.sd, bInheritHandle: 0 }
    }
}
impl Drop for OnlyMe {
    fn drop(&mut self) {
        unsafe { LocalFree(self.sd) };
    }
}

pub fn last(what: &str) -> String {
    format!("{what} failed (error {})", unsafe { GetLastError() })
}

/// What a new block starts with.
pub struct Setup<'a> {
    pub live: bool,
    pub target_pid: u32,
    pub build: u64,
    pub window: u32,
    pub class: &'a str,
    pub dir: &'a str,
    pub screen: Rect,
    pub work: Rect,
    pub config: Config,
}

pub fn create(nonce: u64, s: &Setup) -> Result<Block, String> {
    if s.dir.encode_utf16().count() >= DIR || s.class.encode_utf16().count() >= CLASS {
        return Err("The state folder's path is too long.".into());
    }
    let mine = OnlyMe::new()?;
    let sa = mine.attributes();
    let size = std::mem::size_of::<Shared>();
    unsafe {
        let file = CreateFileMappingW(INVALID_HANDLE_VALUE, &sa, PAGE_READWRITE, 0, size as u32, block_name(s.target_pid, nonce).as_ptr());
        let existed = GetLastError() == ERROR_ALREADY_EXISTS;
        if file.is_null() {
            return Err(last("CreateFileMapping"));
        }
        let file = Handle(file);
        if existed {
            return Err("The shared memory's name was already taken.".into());
        }
        let at = MapViewOfFile(file.0, FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, size).Value as *mut Shared;
        if at.is_null() {
            return Err(last("MapViewOfFile"));
        }
        let b = Block { at, _file: file };
        b.version.store(VERSION, Relaxed);
        b.size.store(size as u32, Relaxed);
        b.flags.store(if s.live { FLAG_LIVE } else { 0 }, Relaxed);
        b.nonce.store(nonce, Relaxed);
        b.build.store(s.build, Relaxed);
        b.owner_pid.store(GetCurrentProcessId(), Relaxed);
        b.target_pid.store(s.target_pid, Relaxed);
        b.window.store(s.window, Relaxed);
        put(&b.class, s.class);
        put(&b.dir, s.dir);
        put_rect(&b.screen, s.screen);
        put_rect(&b.work, s.work);
        b.write_config(s.config);
        if !s.live {
            b.set_work(s.work);
        }
        b.magic.store(MAGIC, Release);
        Ok(b)
    }
}

/// The library's side: opens the block and checks that it was meant for this process and
/// this window, by this version.
pub fn open(nonce: u64, window: u32) -> Result<Block, String> {
    let b = open_of(unsafe { GetCurrentProcessId() }, nonce)?;
    if b.window.load(Relaxed) == window {
        Ok(b)
    } else {
        Err("The shared memory is for another window.".into())
    }
}

/// The block of a load in process `me`.
pub fn open_of(me: u32, nonce: u64) -> Result<Block, String> {
    let size = std::mem::size_of::<Shared>();
    unsafe {
        let file = OpenFileMappingW(FILE_MAP_READ | FILE_MAP_WRITE, 0, block_name(me, nonce).as_ptr());
        if file.is_null() {
            return Err(last("OpenFileMapping"));
        }
        let file = Handle(file);
        // Fails when the block is smaller than what is asked for.
        let at = MapViewOfFile(file.0, FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, size).Value as *mut Shared;
        if at.is_null() {
            return Err(last("MapViewOfFile"));
        }
        let b = Block { at, _file: file };
        let ok = b.magic.load(Acquire) == MAGIC
            && b.version.load(Relaxed) == VERSION
            && b.size.load(Relaxed) as usize == size
            && b.nonce.load(Relaxed) == nonce
            && b.target_pid.load(Relaxed) == me
            && b.owner_pid.load(Relaxed) != 0;
        if ok {
            Ok(b)
        } else {
            Err("The shared memory does not match this library.".into())
        }
    }
}

/// Windows lets no program post pointer messages. In the stand-in, each has a substitute this
/// much higher. The library only knows them there.
pub const STAND_IN_POINTER: u32 = 0x8200;

fn held_name(pid: u32) -> Vec<u16> {
    wide(&format!("Local\\AceRig.Taskbar.Held.{pid}"))
}

/// An event only this user may open, which stays until it is signalled again.
fn event(name: &[u16]) -> Result<Handle, String> {
    let mine = OnlyMe::new()?;
    let h = unsafe { CreateEventW(&mine.attributes(), 1, 0, name.as_ptr()) };
    (!h.is_null()).then_some(Handle(h)).ok_or_else(|| last("CreateEvent"))
}

fn open_event(name: &[u16]) -> Option<Handle> {
    let h = unsafe { OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, 0, name.as_ptr()) };
    (!h.is_null()).then_some(Handle(h))
}

/// Made by the library in its own process before it changes anything, and closed once it has let
/// go of the taskbar. That it is then still in memory does not matter to anyone. Signalled when
/// everything is put back but the library has to stay.
pub fn hold() -> Result<Handle, String> {
    event(&held_name(unsafe { GetCurrentProcessId() }))
}

/// Whether the library in process `pid` still has hold of the taskbar.
pub fn held_in(pid: u32) -> bool {
    open_event(&held_name(pid)).is_some()
}

/// Whether process `pid` has its taskbar as Windows made it: no library has hold of it, or only
/// one that keeps it like that.
pub fn settled_in(pid: u32) -> bool {
    open_event(&held_name(pid)).is_none_or(|h| unsafe { WaitForSingleObject(h.0, 0) } == WAIT_OBJECT_0)
}

fn used_name(pid: u32) -> Vec<u16> {
    wide(&format!("Local\\AceRig.Taskbar.Used.{pid}"))
}

/// Notes in this process that its taskbar has had a size of ours. The note lasts as long as the
/// process does, whatever becomes of the library and of Ace Rig.
pub fn mark_used() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if let Ok(h) = event(&used_name(unsafe { GetCurrentProcessId() })) {
            std::mem::forget(h);
        }
    });
}

/// Whether the taskbar of process `pid` has had a size of ours. Explorer then goes back to that
/// size until it closes.
pub fn used_in(pid: u32) -> bool {
    open_event(&used_name(pid)).is_some()
}

/// Loads into one Explorer that may use its XAML. Each leaves something of Windows' diagnostics
/// behind in there, and nobody has tried many of them on a real one.
pub const CONTENT_LOADS: u32 = 3;
/// What is said after those.
pub const SPENT: &str = "The taskbar's contents have been changed and put back several times since you signed in. Size, alignment and shape work again the next time you sign in to Windows.";

/// What a process has had of the library.
#[repr(C)]
struct Loads {
    build: AtomicU64,
    contents: AtomicU32,
}

/// Looks at that note of process `pid`. With `make` it is made if need be; like the one of
/// `mark_used` it then lasts as long as this process does.
fn loads<R>(pid: u32, make: bool, f: impl FnOnce(&Loads) -> R) -> Option<R> {
    let (name, size) = (wide(&format!("Local\\AceRig.Taskbar.Loads.{pid}")), std::mem::size_of::<Loads>());
    let mine = OnlyMe::new().ok()?;
    unsafe {
        let file = if make {
            CreateFileMappingW(INVALID_HANDLE_VALUE, &mine.attributes(), PAGE_READWRITE, 0, size as u32, name.as_ptr())
        } else {
            OpenFileMappingW(FILE_MAP_READ | FILE_MAP_WRITE, 0, name.as_ptr())
        };
        let new = make && GetLastError() != ERROR_ALREADY_EXISTS;
        if file.is_null() {
            return None;
        }
        let file = Handle(file);
        let at = MapViewOfFile(file.0, FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, size);
        if at.Value.is_null() {
            return None;
        }
        let r = f(&*(at.Value as *const Loads));
        UnmapViewOfFile(at);
        if new {
            std::mem::forget(file);
        }
        Some(r)
    }
}

/// Notes in this process which build of the library it has. False when it has had another.
pub fn note_build(build: u64) -> bool {
    loads(unsafe { GetCurrentProcessId() }, true, |l| l.build.compare_exchange(0, build, SeqCst, SeqCst).map_or_else(|had| had == build, |_| true)).unwrap_or(false)
}

/// The build of the library that process `pid` has had, if any.
pub fn build_in(pid: u32) -> Option<u64> {
    loads(pid, false, |l| l.build.load(SeqCst)).filter(|b| *b != 0)
}

/// Counts a load of this process that uses the taskbar's XAML. False when there were enough.
pub fn use_contents() -> bool {
    // Only the library's one worker asks, so nothing comes between.
    let count = |l: &Loads| {
        let had = l.contents.load(SeqCst);
        l.contents.store((had + 1).min(CONTENT_LOADS), SeqCst);
        had < CONTENT_LOADS
    };
    loads(unsafe { GetCurrentProcessId() }, true, count).unwrap_or(false)
}

/// Creates or opens the kill switch of process `pid`.
pub fn stop_event(pid: u32) -> Result<Handle, String> {
    let mine = OnlyMe::new()?;
    let sa = mine.attributes();
    let h = unsafe { CreateEventW(&sa, 1, 0, wide(&stop_event_name(pid)).as_ptr()) };
    if h.is_null() {
        Err(last("CreateEvent"))
    } else {
        Ok(Handle(h))
    }
}

/// The messages sent to the taskbar window, as registered with Windows.
#[derive(Clone, Copy)]
pub struct Messages {
    pub attach: u32,
    pub apply: u32,
    pub tick: u32,
    pub detach: u32,
}

impl Messages {
    pub fn register() -> Self {
        let m = |s: &str| unsafe { RegisterWindowMessageW(wide(s).as_ptr()) };
        Messages { attach: m("AceRig.Taskbar.Attach.1"), apply: m("AceRig.Taskbar.Apply.1"), tick: m("AceRig.Taskbar.Tick.1"), detach: m("AceRig.Taskbar.Detach.1") }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(config: Config) -> Setup<'static> {
        Setup { live: false, target_pid: std::process::id(), build: 1, window: 7, class: "Test", dir: "C:\\x", screen: Rect::new(0, 0, 10, 10), work: Rect::new(0, 0, 9, 10), config }
    }

    #[test]
    fn both_sides_agree() {
        let cfg = Config { thickness: 80, opacity: Some(40), dock: true, ..Default::default() };
        let a = create(0x51, &setup(cfg)).unwrap();
        let b = open(0x51, 7).unwrap();
        assert_eq!(b.read_config(), Some(cfg));
        assert_eq!((b.class(), b.dir(), b.live()), ("Test".into(), "C:\\x".into(), false));
        let mut seen = 0;
        b.send(EV_RESIZED, 90, 0);
        b.send(EV_MENU, -5i32 as u32, 6);
        assert_eq!(a.receive(&mut seen), vec![(EV_RESIZED, 90, 0), (EV_MENU, -5i32 as u32, 6)]);
        assert!(a.receive(&mut seen).is_empty());
        for i in 0..100 {
            b.send(EV_RESIZED, i, 0);
        }
        let late = a.receive(&mut seen);
        assert_eq!((late.len(), late[0].1, late[63].1), (64, 36, 99));
    }

    #[test]
    fn refuses_what_does_not_match() {
        let a = create(0x52, &setup(Config::default())).unwrap();
        assert!(create(0x52, &setup(Config::default())).is_err(), "the name is taken");
        assert!(open(0x52, 8).is_err(), "another window");
        assert!(open(0x53, 7).is_err(), "another number");
        a.version.store(VERSION + 1, Relaxed);
        assert!(open(0x52, 7).is_err(), "another version");
    }

    #[test]
    fn bad_settings_are_not_accepted() {
        let good = Config::default().pack();
        assert!(Config::unpack(good).is_some());
        for (i, v) in [(0, 5), (0, 9999), (1, 4), (2, 2), (3, 5000), (5, 50), (5, 900), (6, 101), (7, 9)] {
            let mut bad = good;
            bad[i] = v;
            assert_eq!(Config::unpack(bad), None, "field {i} = {v}");
        }
        assert_eq!(Config { thickness: 5, magnify: 0, ..Default::default() }.tidy().thickness, MIN_THICKNESS);
    }
}
