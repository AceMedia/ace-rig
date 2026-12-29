//! Checks against windows made here, on a private desktop the user never sees. The one that
//! needs a real screen for its picture runs only when asked for, and is over in a second.

use super::*;
use std::sync::atomic::{AtomicIsize, Ordering};
use windows_sys::Win32::System::StationsAndDesktops::{CloseDesktop, CreateDesktopW, GetThreadDesktop, OpenDesktopW, SetThreadDesktop};
use windows_sys::Win32::Graphics::Gdi::{BitBlt, GetDC, GetDIBits, CreateCompatibleBitmap, ReleaseDC, SRCCOPY};

/// The private desktop in use. 0 is the real one.
static DESKTOP: AtomicIsize = AtomicIsize::new(0);
static TURN: Mutex<()> = Mutex::new(());
static NAME: Mutex<String> = Mutex::new(String::new());

/// Threads start on the real desktop, so each one that makes or changes windows calls this.
pub fn join_desktop() {
    let d = DESKTOP.load(Ordering::SeqCst);
    if d != 0 {
        assert!(unsafe { SetThreadDesktop(d as _) } != 0);
    }
}

/// Tests change no window of the owner's: this stops one that is not on a private desktop.
pub fn only_in_private() {
    let here = unsafe { GetThreadDesktop(GetCurrentThreadId()) } as isize;
    assert!(here != 0 && here == DESKTOP.load(Ordering::SeqCst), "not on the private desktop");
}

/// The name of the private desktop in use, for another program to join it by.
pub fn desktop_name() -> String {
    NAME.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Puts this program on the private desktop of the one that started it.
pub fn join_named(name: &str) {
    let d = unsafe { OpenDesktopW(wide(name).as_ptr(), 0, 0, 0x1000_0000) };
    assert!(!d.is_null(), "there is no such desktop");
    DESKTOP.store(d as isize, Ordering::SeqCst);
    join_desktop();
}

/// Runs a test on a private desktop, one at a time. Its windows go with it, even if it fails.
pub fn private(test: impl FnOnce() + Send + 'static) {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    static N: AtomicIsize = AtomicIsize::new(0);
    let name = format!("AceRigTools-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst));
    *NAME.lock().unwrap_or_else(|e| e.into_inner()) = name.clone();
    let name = wide(&name);
    let d = unsafe { CreateDesktopW(name.as_ptr(), std::ptr::null(), std::ptr::null(), 0, 0x1000_0000, std::ptr::null()) };
    assert!(!d.is_null(), "could not make a private desktop");
    DESKTOP.store(d as isize, Ordering::SeqCst);
    let ran = std::thread::spawn(move || {
        join_desktop();
        test();
    })
    .join();
    DESKTOP.store(0, Ordering::SeqCst);
    unsafe { CloseDesktop(d) };
    if let Err(e) = ran {
        std::panic::resume_unwind(e);
    }
}

/// Lets the windows that are stuck until told answer again.
pub static WAKE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A window with a thread of its own, as another program's would have.
pub struct Own {
    pub w: Win,
    thread: u32,
}

impl Own {
    pub fn new(ex: u32, st: u32, r: Rect, pump: bool) -> Own {
        Own::of("AceRigToolsTest", 0, 0, ex, st, r, pump)
    }
    /// One of a certain class, which belongs to `behind` if that is not 0, and is seen only
    /// after `late` milliseconds.
    pub fn of(class: &str, behind: Win, late: u64, ex: u32, st: u32, r: Rect, pump: bool) -> Own {
        Own::made(class, behind, late, ex, st, r, Duration::from_secs(if pump { 0 } else { 4 }), false)
    }
    /// One that answers nothing until `WAKE` says so, where four seconds would be a race with
    /// what is asked of it.
    pub fn stuck_until_told(st: u32, r: Rect) -> Own {
        Own::made("AceRigToolsTest", 0, 0, 0, st, r, Duration::ZERO, true)
    }
    fn made(class: &str, behind: Win, late: u64, ex: u32, st: u32, r: Rect, stuck: Duration, until_told: bool) -> Own {
        let class = class.to_string();
        let (tell, told) = channel();
        std::thread::spawn(move || unsafe {
            join_desktop();
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            unsafe extern "system" fn proc(w: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
                DefWindowProcW(w, m, a, b)
            }
            let name = wide(&class);
            let mut c: WNDCLASSW = std::mem::zeroed();
            c.lpfnWndProc = Some(proc);
            c.hInstance = GetModuleHandleW(std::ptr::null());
            c.lpszClassName = name.as_ptr();
            c.hbrBackground = GetStockObject(windows_sys::Win32::Graphics::Gdi::WHITE_BRUSH);
            // Windows' own classes, such as that of dialogs, are there already.
            if !class.starts_with('#') {
                RegisterClassW(&c);
            }
            let w = CreateWindowExW(ex | WS_EX_NOACTIVATE, name.as_ptr(), wide("Ace Rig test").as_ptr(), st, r.0, r.1, r.2 - r.0, r.3 - r.1, behind as HWND, std::ptr::null_mut(), c.hInstance, std::ptr::null());
            if ex & WS_EX_LAYERED != 0 {
                SetLayeredWindowAttributes(w, 0, if st & WS_POPUP != 0 { 0 } else { 200 }, LWA_ALPHA);
            }
            if late == 0 {
                ShowWindow(w, SW_SHOWNOACTIVATE);
            }
            let _ = tell.send((w as Win, GetCurrentThreadId()));
            if late > 0 {
                std::thread::sleep(Duration::from_millis(late));
                ShowWindow(w, SW_SHOWNOACTIVATE);
            }
            std::thread::sleep(stuck);
            while until_told && !WAKE.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(20));
            }
            let mut m: MSG = std::mem::zeroed();
            while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 {
                DispatchMessageW(&m);
            }
            DestroyWindow(w);
        });
        let (w, thread) = told.recv().unwrap();
        std::thread::sleep(Duration::from_millis(150));
        Own { w, thread }
    }
    pub fn plain() -> Own {
        let a = monitors()[0].2;
        Own::new(0, WS_OVERLAPPEDWINDOW, (a.0 + 200, a.1 + 200, a.0 + 700, a.1 + 550), true)
    }
}

impl Drop for Own {
    fn drop(&mut self) {
        unsafe { PostThreadMessageW(self.thread, WM_QUIT, 0, 0) };
        std::thread::sleep(Duration::from_millis(100));
    }
}

pub fn engine_with(tools: &[&str]) -> Engine {
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let mut e = Engine::new(muted_file());
    // Not through `apply`, which would mark whatever window the owner has in front.
    e.config.on = tools.iter().map(|t| t.to_string()).collect();
    e.dim_alpha = Some(0);
    e
}

/// A list of muted programs of the tests' own, never the real one.
pub fn muted_file() -> PathBuf {
    std::env::temp_dir().join(format!("acerig-tools-muted-{}.json", std::process::id()))
}

pub fn pump(ms: u64, mut on_sync: impl FnMut()) {
    let until = Instant::now() + Duration::from_millis(ms);
    let mut m: MSG = unsafe { std::mem::zeroed() };
    while Instant::now() < until {
        while Instant::now() < until && unsafe { PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
            if m.message == WM_SYNC {
                on_sync();
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub fn below(upper: Win, lower: Win) -> bool {
    let all = windows();
    let at = |w| all.iter().position(|x| *x == w);
    at(upper).is_some() && at(lower).is_some() && at(upper) < at(lower)
}

pub fn harmless(o: &Overlay) {
    let ex = style(o.0).1;
    let want = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
    assert_eq!(ex & want, want);
    assert_ne!(unsafe { GetForegroundWindow() } as Win, o.0);
}

#[test]
fn pin_shows_a_mark_that_follows_and_goes() {
    private(|| {
        let (own, mut e) = (Own::plain(), engine_with(&["pin"]));
        e.act("pin", own.w).unwrap();
        assert!(on_top(own.w));
        let mark = e.marks[&own.w].overlay.0;
        harmless(&e.marks[&own.w].overlay);
        assert!(shown(mark) && below(mark, own.w));
        let from = bounds(mark).unwrap();
        place(own.w, None, bounds(own.w).map(|r| (r.0 + 40, r.1 + 30, r.2 + 40, r.3 + 30))).unwrap();
        pump(400, || e.sync(0));
        assert_eq!(bounds(mark).unwrap(), (from.0 + 40, from.1 + 30, from.2 + 40, from.3 + 30));
        e.act("pin", own.w).unwrap();
        assert!(!on_top(own.w) && !alive(mark) && e.touched.is_empty());
        e.act("pin", own.w).unwrap();
        e.undo_all();
        assert!(soon(|| !on_top(own.w)) && e.marks.is_empty() && e.hooks.is_empty());
        let top = Own::new(WS_EX_TOPMOST, WS_OVERLAPPEDWINDOW, (300, 300, 600, 500), true);
        let mut e = engine_with(&["pin"]);
        assert!(e.act("pin", top.w).is_err());
        e.undo_all();
        assert!(on_top(top.w), "a window that was on top by itself stays so");
    });
}

#[test]
fn fading_goes_back_exactly() {
    private(|| {
        let (own, mut e) = (Own::plain(), engine_with(&["opacity"]));
        let ex = style(own.w).1;
        e.act("clearer", own.w).unwrap();
        assert_eq!(style(own.w).1, ex);
        e.act("fainter", own.w).unwrap();
        e.act("fainter", own.w).unwrap();
        assert_eq!(fade_now(own.w).unwrap().unwrap().1, (80 * 255 / 100) as u8);
        for _ in 0..12 {
            e.act("fainter", own.w).unwrap();
        }
        assert_eq!(fade_now(own.w).unwrap().unwrap().1, (FAINTEST * 255 / 100) as u8);
        e.undo("opacity");
        assert_eq!((style(own.w).1, e.touched.len()), (ex, 0));
        e.act("fainter", own.w).unwrap();
        e.act("clearer", own.w).unwrap();
        assert_eq!((style(own.w).1, e.touched.len()), (ex, 0));

        let own = Own::new(WS_EX_LAYERED, WS_OVERLAPPEDWINDOW, (300, 300, 700, 600), true);
        let before = fade_now(own.w).unwrap();
        assert_eq!(before.unwrap().1, 200);
        e.act("fainter", own.w).unwrap();
        assert_ne!(fade_now(own.w).unwrap(), before);
        e.undo_all();
        assert_eq!(fade_now(own.w).unwrap(), before);
    });
}

#[test]
fn layouts_land_and_come_back() {
    private(|| {
        let (own, mut e) = (Own::plain(), engine_with(&["snap"]));
        let start = bounds(own.w).unwrap();
        let area = monitors().iter().find(|m| m.0 == monitor_of(own.w)).unwrap().2;
        let gap = (8.0 * scale(own.w)).round() as i32;
        for a in ACTIONS.iter().filter(|a| a.1 == "snap" && !["next_monitor", "restore"].contains(&a.0)) {
            e.act(a.0, own.w).unwrap();
            assert_eq!(frame(own.w), layout(a.0, area, gap), "{}", a.0);
        }
        e.act("restore", own.w).unwrap();
        assert!(soon(|| bounds(own.w) == Some(start)), "{:?} {start:?}", bounds(own.w));
        assert!(e.act("restore", own.w).is_err());

        // Turning the tool off puts it back, unless it was moved by hand since.
        e.act("centre", own.w).unwrap();
        e.undo("snap");
        assert!(soon(|| bounds(own.w) == Some(start)));
        e.act("centre", own.w).unwrap();
        let hand = (start.0 + 50, start.1 + 50, start.2, start.3);
        place(own.w, None, Some(hand)).unwrap();
        assert!(soon(|| bounds(own.w) == Some(hand)));
        e.undo_all();
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(bounds(own.w), Some(hand));

        // A maximised window is maximised again.
        let mut e = engine_with(&["snap"]);
        unsafe { ShowWindowAsync(own.w as HWND, SW_MAXIMIZE) };
        assert!(soon(|| maximised(own.w)));
        e.act("left_third", own.w).unwrap();
        assert!(!maximised(own.w));
        e.undo_all();
        assert!(soon(|| maximised(own.w)));

        // One that cannot be resized is centred in its space instead.
        let fixed = Own::new(0, WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU, (300, 300, 640, 520), true);
        let mut e = engine_with(&["snap"]);
        let size = bounds(fixed.w).map(|r| (r.2 - r.0, r.3 - r.1));
        e.act("right_third", fixed.w).unwrap();
        assert_eq!(bounds(fixed.w).map(|r| (r.2 - r.0, r.3 - r.1)), size);

        println!("screens: {}", monitors().len());
        if monitors().len() > 1 {
            let was = monitor_of(fixed.w);
            e.act("next_monitor", fixed.w).unwrap();
            assert_ne!(monitor_of(fixed.w), was);
        }
    });
}

#[test]
fn border_and_dim_sit_under_the_window() {
    private(|| {
        let a = monitors()[0].2;
        let back = Own::new(0, WS_OVERLAPPEDWINDOW, (a.0 + 100, a.1 + 100, a.0 + 800, a.1 + 650), true);
        let (own, mut e) = (Own::plain(), engine_with(&["border", "dim"]));
        // Over the backdrop, so the picture below shows nothing but windows made here.
        unsafe { SetWindowPos(own.w as HWND, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
        unsafe { SetWindowPos(back.w as HWND, own.w as HWND, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
        e.sync(own.w);
        std::thread::sleep(Duration::from_millis(300));
        let f = frame(own.w).unwrap();
        for s in &e.border.as_ref().unwrap().strips {
            harmless(s);
            assert!(shown(s.0) && below(own.w, s.0));
        }
        let top = bounds(e.border.as_ref().unwrap().strips[0].0).unwrap();
        assert!(top.0 < f.0 && top.1 < f.1 && top.2 > f.2);
        assert_eq!(e.dims.len(), monitors().len());
        let games = games();
        for (m, d) in e.dims.iter().map(|(m, d)| (m, &d.over)) {
            harmless(d);
            assert_eq!(shown(d.0), !games.contains(m));
            assert!(!on_top(d.0), "dimming must stay under the taskbar");
        }
        // Moving the window moves the border.
        place(own.w, None, bounds(own.w).map(|r| (r.0 + 25, r.1, r.2 + 25, r.3))).unwrap();
        pump(400, || e.sync(own.w));
        assert_eq!(bounds(e.border.as_ref().unwrap().strips[0].0).unwrap().0, top.0 + 25);

        // With nothing moving, one round must not lead to the next.
        let mut rounds = 0;
        pump(400, || {
            rounds += 1;
            e.sync(own.w)
        });
        assert!(rounds <= 2, "{rounds} rounds while nothing moved");

        // A full-screen app in front hides everything. This one is see-through and unnoticed.
        let whole = monitors()[0].1;
        let game = Own::new(WS_EX_LAYERED | WS_EX_TRANSPARENT, WS_POPUP, whole, true);
        assert!(is_game(game.w));
        e.sync(game.w);
        assert!(e.border.as_ref().unwrap().strips.iter().chain(e.dims.values().map(|d| &d.over)).all(|o| !shown(o.0)));
        drop(game);
        e.sync(own.w);
        assert!(shown(e.border.as_ref().unwrap().strips[0].0));
        e.undo_all();
        assert!(e.border.is_none() && e.dims.is_empty() && e.hooks.is_empty() && e.timer == 0);
    });
}

/// The only test on the real desktop: a border and a mark on a window made here, for a second.
/// Set ACE_RIG_TEST_PICTURE to the BMP to write.
#[test]
#[ignore]
fn take_a_picture() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let Ok(out) = std::env::var("ACE_RIG_TEST_PICTURE") else { return };
    let a = monitors()[0].2;
    let back = Own::new(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, WS_POPUP, (a.0 + 100, a.1 + 100, a.0 + 700, a.1 + 500), true);
    let own = Own::new(0, WS_OVERLAPPEDWINDOW, (a.0 + 180, a.1 + 180, a.0 + 600, a.1 + 420), true);
    let mut e = engine_with(&["pin", "border"]);
    // Not through `act`, whose last step would put the border on the owner's window.
    pin(own.w, true).unwrap();
    e.touched.insert(own.w, Touched { owner: owner(own.w), pinned: true, ..Default::default() });
    e.sync(own.w);
    std::thread::sleep(Duration::from_millis(250));
    let ours = [own.w, back.w].contains(&(unsafe { GetForegroundWindow() } as Win));
    let f = frame(own.w).unwrap();
    picture((f.0 - 40, f.1 - 40, f.2 + 40, f.3 + 40), &out);
    e.undo_all();
    assert!(!ours, "the test took the focus");
}

/// Saves a part of the screen as a BMP.
fn picture(r: Rect, to: &str) {
    let (w, h) = (r.2 - r.0, r.3 - r.1);
    let mut px = vec![0u8; (w * h * 4) as usize];
    let mut info: BITMAPINFO = unsafe { std::mem::zeroed() };
    info.bmiHeader = BITMAPINFOHEADER { biSize: 40, biWidth: w, biHeight: h, biPlanes: 1, biBitCount: 32, ..unsafe { std::mem::zeroed() } };
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let (dc, bmp) = (CreateCompatibleDC(screen), CreateCompatibleBitmap(screen, w, h));
        let old = SelectObject(dc, bmp);
        BitBlt(dc, 0, 0, w, h, screen, r.0, r.1, SRCCOPY);
        SelectObject(dc, old);
        GetDIBits(dc, bmp, 0, h as u32, px.as_mut_ptr().cast(), &mut info, DIB_RGB_COLORS);
        DeleteObject(bmp);
        DeleteDC(dc);
        ReleaseDC(std::ptr::null_mut(), screen);
    }
    let mut f = b"BM".to_vec();
    f.extend((54 + px.len() as u32).to_le_bytes());
    f.extend([0; 4]);
    f.extend(54u32.to_le_bytes());
    f.extend(40u32.to_le_bytes());
    f.extend(w.to_le_bytes());
    f.extend(h.to_le_bytes());
    f.extend([1, 0, 32, 0]);
    f.extend([0; 24]);
    f.extend(px);
    std::fs::write(to, f).unwrap();
}

#[test]
fn a_stuck_program_holds_nothing_up() {
    private(|| {
        let own = Own::new(0, WS_OVERLAPPEDWINDOW, (300, 300, 700, 600), false);
        let mut e = engine_with(&["pin", "snap", "opacity", "border"]);
        for a in ["pin", "left_third", "fainter"] {
            let t = Instant::now();
            // Not through `act`, whose last step would put the border on the owner's window.
            assert_eq!(ready(own.w), Err(STUCK.into()), "{a}");
            assert!(e.act(a, own.w).is_err());
            assert!(t.elapsed() < Duration::from_millis(900), "{a} took {:?}", t.elapsed());
        }
        let t = Instant::now();
        e.sync(own.w);
        e.undo_all();
        assert!(t.elapsed() < Duration::from_millis(900));
    });
}

#[test]
fn a_shortcut_someone_else_has_is_refused() {
    private(|| {
        let mut e = engine_with(&[]);
        let (tell, told) = channel::<bool>();
        let (free, freed) = channel::<()>();
        let other = std::thread::spawn(move || unsafe {
            let _ = tell.send(RegisterHotKey(std::ptr::null_mut(), 1, CTRL | ALT | SHIFT | WIN | MOD_NOREPEAT, 0x86) != 0);
            let _ = freed.recv();
            UnregisterHotKey(std::ptr::null_mut(), 1);
        });
        assert!(told.recv().unwrap());
        let mut c = Config::default();
        c.change("key:pin", &json!("Ctrl+Alt+Shift+Win+F22")).unwrap();
        e.apply(c.clone(), false).unwrap();
        let mut clash = c.clone();
        clash.change("key:pin", &json!("Ctrl+Alt+Shift+Win+F23")).unwrap();
        let said = e.apply(clash.clone(), false).unwrap_err();
        assert!(said.contains("already used"), "{said}");
        assert_eq!((&e.config, e.keys["pin"].vk), (&c, 0x85), "the old one still works");
        assert_eq!(e.apply(clash.clone(), true).unwrap().len(), 1, "at start it is only reported");
        free.send(()).unwrap();
        other.join().unwrap();
        e.apply(Config::default(), false).unwrap();
        e.apply(clash, false).unwrap();
        assert_eq!(e.keys.len(), 1);
        e.undo_all();
        let k = Keys::parse("Ctrl+Alt+Shift+Win+F23").unwrap();
        assert!(Engine::register("pin", &k).is_ok(), "given back");
        Engine::unregister("pin");
    });
}

/// Opens a sound stream that never plays anything, to have something to mute.
fn silent_stream() -> windows::Win32::Media::Audio::IAudioClient {
    use windows::Win32::Media::Audio::{eConsole, eRender, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_SHAREMODE_SHARED};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
        let c: IAudioClient = all.GetDefaultAudioEndpoint(eRender, eConsole).unwrap().Activate(CLSCTX_ALL, None).unwrap();
        let format = c.GetMixFormat().unwrap();
        c.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 1_000_000, 0, format, None).unwrap();
        CoTaskMemFree(Some(format as *const _));
        c
    }
}

/// Why no sound can be played here, if none can: no device to play it on, or no sound service.
/// It opens no stream, so this program still has no sound of its own afterwards.
fn no_sound_here() -> Option<String> {
    use windows::Win32::Media::Audio::{eConsole, eRender, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED};
    let look = || -> windows::core::Result<()> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let c: IAudioClient = all.GetDefaultAudioEndpoint(eRender, eConsole)?.Activate(CLSCTX_ALL, None)?;
            CoTaskMemFree(Some(c.GetMixFormat()? as *const _));
            Ok(())
        }
    };
    look().err().map(|e| format!("{} ({:#x})", e.message(), e.code().0))
}

/// Not a test: the program with sound that `Player` runs. It ends with its input.
#[test]
#[ignore]
fn be_a_player() {
    if std::env::var("ACE_RIG_TEST_PLAYER").is_ok() {
        let _stream = silent_stream();
        println!("ready");
        let _ = std::io::stdin().read_line(&mut String::new());
    }
}

/// This test program run again without a window, holding a stream until it is dropped.
struct Player(std::process::Child);

impl Player {
    fn new() -> Player {
        use std::io::{BufRead, BufReader};
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.args(["--ignored", "--nocapture", "--exact", "windows_tools::os::live::be_a_player"]);
        c.env("ACE_RIG_TEST_PLAYER", "1").creation_flags(0x0800_0000).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut p = Player(c.spawn().unwrap());
        let out = BufReader::new(p.0.stdout.take().unwrap());
        assert!(out.lines().map_while(Result::ok).any(|l| l.contains("ready")));
        p
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn mute_only_this_program() {
    if let Some(why) = no_sound_here() {
        println!("skipped: this needs something to play sound on, and this PC has nothing: {why}");
        return;
    }
    private(|| {
        let own = Own::plain();
        let exe = sound::app(own.w).unwrap();
        let mut e = engine_with(&["mute"]);
        assert!(e.act("mute", own.w).unwrap_err().contains("no sound"));
        let one = Player::new();
        assert_eq!(sound::states(&exe), [false]);
        e.act("mute", own.w).unwrap();
        assert_eq!(sound::states(&exe), [true]);
        e.act("mute", own.w).unwrap();
        assert_eq!((sound::states(&exe), e.muted.len()), (vec![false], 0));

        // Muted by someone else, or by a run that is forgotten: the shortcut still unmutes.
        e.act("mute", own.w).unwrap();
        e.muted.clear();
        e.act("mute", own.w).unwrap();
        assert_eq!(sound::states(&exe), [false]);

        // Closed while muted, then the tools stop: Windows starts it muted the next time.
        e.act("mute", own.w).unwrap();
        drop(one);
        assert!(soon(|| sound::states(&exe).is_empty()));
        e.undo_all();
        assert_eq!((e.muted.len(), e.owed.len()), (0, 1));
        drop(e);
        let two = Player::new();
        assert_eq!(sound::states(&exe), [true], "this is what has to be put right");
        let mut e = Engine::new(muted_file());
        assert_eq!(e.owed.len(), 1, "remembered on disk");
        e.pay();
        assert_eq!((sound::states(&exe), e.owed.len(), e.owed_timer), (vec![false], 0, 0));
        assert!(Engine::new(muted_file()).owed.is_empty());
        drop(two);

        // It comes back while the tools are running, found by the timer's look.
        e.config.on.insert("mute".into());
        let three = Player::new();
        e.act("mute", own.w).unwrap();
        drop(three);
        assert!(soon(|| sound::states(&exe).is_empty()));
        e.undo("mute");
        assert!(e.owed_timer != 0);
        let _four = Player::new();
        assert_eq!(sound::states(&exe), [true]);
        e.pay();
        assert_eq!((sound::states(&exe), e.owed_timer), (vec![false], 0));
        let _ = std::fs::remove_file(muted_file());
    });
}

#[test]
fn stuck_windows_do_not_use_up_the_time_to_stop() {
    private(|| {
        let mut e = engine_with(&["pin", "opacity", "snap"]);
        let well = Own::plain();
        let (start, ex) = (bounds(well.w).unwrap(), style(well.w).1);
        e.act("centre", well.w).unwrap();
        e.act("fainter", well.w).unwrap();
        e.act("pin", well.w).unwrap();
        let stuck: Vec<Own> = (0..8).map(|i| Own::new(0, WS_OVERLAPPEDWINDOW, (300 + i, 300, 700, 600), false)).collect();
        for s in &stuck {
            let snap = Snap { before: start, placement: placement(s.w).unwrap(), placed: bounds(s.w).unwrap() };
            e.touched.insert(s.w, Touched { owner: owner(s.w), pinned: true, faded: Some((None, 50)), snap: Some(snap) });
        }
        let t = Instant::now();
        e.undo_all();
        assert!(t.elapsed() < Duration::from_millis(2500), "took {:?}", t.elapsed());
        assert_eq!(style(well.w).1 & !WS_EX_TOPMOST, ex);
        assert!(soon(|| bounds(well.w) == Some(start) && !on_top(well.w)));
    });
}
#[test]
fn the_thread_starts_answers_and_ends() {
    private(|| {
        start_with(Config::default(), muted_file(), |_, _| {});
        let mut c = Config::default();
        c.change("gap", &json!(3)).unwrap();
        apply(c, Config::default()).unwrap();
        assert!(problems().is_empty());
        assert!(run("pin").unwrap_err().contains("Turn on"));
        let t = Instant::now();
        stop();
        stop();
        assert!(t.elapsed() < Duration::from_secs(1));
        assert!(run("pin").is_err());
    });
}

/// The page says that a setting was not changed. Then it must not change a little later either.
#[test]
fn a_setting_that_came_too_late_is_taken_back() {
    private(|| {
        let (hold, held) = channel::<()>();
        // The thread is kept busy by what it does after a shortcut.
        start_with(Config::default(), muted_file(), move |_, _| {
            let _ = held.recv_timeout(Duration::from_secs(5));
        });
        let thread = LINK.lock().unwrap().as_ref().unwrap().thread;
        assert!(unsafe { PostThreadMessageW(thread, WM_HOTKEY, 1, 0) } != 0);
        let mut new = Config::default();
        new.change("pin", &json!(true)).unwrap();
        let answer = change_over(Duration::from_millis(200), new.clone(), Config::default(), Work::Apply);
        assert!(answer.unwrap_err().contains("too long"));
        hold.send(()).unwrap();
        // Behind both in the queue.
        assert!(run("pin").unwrap_err().contains("Turn on"), "still off");
        apply(new, Config::default()).unwrap();
        assert!(!run("pin").is_err_and(|e| e.contains("Turn on")), "in time it goes on");
        stop();
    });
}

/// The eyedropper, told what to do by messages to its own window. The screen is made up: a
/// desktop that is not shown cannot be read.
#[test]
fn the_eyedropper_opens_answers_and_goes() {
    private(|| {
        let find = |c: &str| unsafe { FindWindowW(wide(c).as_ptr(), std::ptr::null()) } as Win;
        let pretend: fn((i32, i32), i32) -> Result<Vec<[u8; 3]>, String> = |_, across| Ok(vec![[255, 79, 216]; (across * across) as usize]);
        let own = Own::plain();
        let ways: [(&str, u32, WPARAM, bool); 6] = [
            ("Escape", WM_KEYDOWN, 0x1b, false),
            ("the right button", WM_RBUTTONUP, 0, false),
            ("another window coming to the front", WM_ACTIVATE, 0, false),
            ("a press", WM_LBUTTONUP, 0, true),
            ("Enter", WM_KEYDOWN, 0x0d, true),
            ("a key that means nothing, then Escape", WM_KEYDOWN, 0x41, false),
        ];
        for (what, message, key, answers) in ways {
            let picking = std::thread::spawn(move || crate::eyedropper::pick_after(join_desktop, Some(pretend), crate::eyedropper::LONGEST));
            // Our own window has to answer meanwhile, as that of any program does.
            let asked = Instant::now();
            while !shown(find("AceRigMagnifier")) {
                assert!(asked.elapsed() < Duration::from_secs(3), "{what}: it did not open");
                pump(10, || {});
            }
            let (cover, glass) = (find("AceRigEyedropper"), find("AceRigMagnifier"));
            let ex = |w: Win| unsafe { GetWindowLongPtrW(w as HWND, GWL_EXSTYLE) } as u32;
            assert!(ex(cover) & WS_EX_TRANSPARENT == 0, "a press must not reach what is under it");
            assert!(ex(glass) & (WS_EX_TRANSPARENT | WS_EX_NOACTIVATE) == WS_EX_TRANSPARENT | WS_EX_NOACTIVATE);
            let mut kept_out = [0u32; 2];
            unsafe {
                GetWindowDisplayAffinity(cover as HWND, &mut kept_out[0]);
                GetWindowDisplayAffinity(glass as HWND, &mut kept_out[1]);
            }
            println!("{what}: open after {:?}, left out of pictures of the screen: {kept_out:?}", asked.elapsed());
            assert!(asked.elapsed() < Duration::from_millis(1500), "{what}: not held up by text input");
            assert!(crate::eyedropper::pick_after(join_desktop, Some(pretend), crate::eyedropper::LONGEST).is_err(), "one at a time");
            assert!(matches!(fade_now(cover), Ok(Some((_, 1, LWA_ALPHA)))), "and it takes the press");
            unsafe { PostMessageW(cover as HWND, message, key, 0) };
            if message == WM_LBUTTONUP {
                // The release of a press that began before the cover was there.
                std::thread::sleep(Duration::from_millis(150));
                assert!(alive(cover) && !picking.is_finished(), "a release alone picks nothing");
                unsafe {
                    PostMessageW(cover as HWND, WM_LBUTTONDOWN, 1, 0);
                    PostMessageW(cover as HWND, WM_LBUTTONUP, 0, 0);
                }
            }
            if key == 0x41 {
                std::thread::sleep(Duration::from_millis(150));
                assert!(alive(cover), "still there");
                unsafe { PostMessageW(cover as HWND, WM_KEYDOWN, 0x1b, 0) };
            }
            while !picking.is_finished() {
                pump(10, || {});
            }
            assert_eq!(picking.join().unwrap().unwrap(), answers.then_some([255, 79, 216]), "{what}");
            assert!(!alive(cover) && !alive(glass), "{what}");
        }
        // A screen that cannot be read is said, not taken for a change of mind.
        let refused = std::thread::spawn(|| crate::eyedropper::pick_after(join_desktop, Some(|_, _| Err("no".into())), crate::eyedropper::LONGEST));
        while !refused.is_finished() {
            pump(10, || {});
        }
        assert_eq!(refused.join().unwrap(), Err("no".into()));
        assert_eq!(find("AceRigEyedropper"), 0);
        // Forgotten, it goes by itself.
        let asked = Instant::now();
        let forgotten = std::thread::spawn(move || crate::eyedropper::pick_after(join_desktop, Some(pretend), Duration::from_millis(400)));
        while !forgotten.is_finished() {
            assert!(asked.elapsed() < Duration::from_secs(4), "it stayed");
            pump(10, || {});
        }
        assert!(asked.elapsed() >= Duration::from_millis(400));
        assert_eq!((forgotten.join().unwrap(), find("AceRigEyedropper")), (Ok(None), 0));
        assert!(alive(own.w));
    });
}

#[test]
fn the_eyedropper_does_not_stay_behind_or_for_long() {
    use crate::eyedropper::{over, LONGEST};
    let now = Instant::now();
    let until = now + LONGEST;
    assert_eq!(LONGEST, Duration::from_secs(60));
    assert!(!over(true, true, now, until) && !over(false, false, now, until), "it may still be on its way to the front");
    assert!(over(true, false, now, until), "another window is in front");
    assert!(over(true, true, until, until) && over(false, false, until, until));
}
