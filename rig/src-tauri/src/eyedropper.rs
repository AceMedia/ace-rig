//! Takes a colour from anywhere on the screen.
//!
//! Two windows of our own: one over every screen that nobody can see, so the press that picks a
//! colour does not also press what is under it, and a magnifier beside the pointer. What is
//! read of the screen is the small square in the magnifier. It stays in memory, is written over
//! by the next one, and only the one colour is answered.

/// Pixels of the screen across the magnifier. Odd, so that one is in the middle.
const ACROSS: i32 = 15;
type Rgb = [u8; 3];

const LETTERS: [(char, [u8; 5]); 17] = [
    ('0', [7, 5, 5, 5, 7]), ('1', [2, 6, 2, 2, 7]), ('2', [7, 1, 7, 4, 7]), ('3', [7, 1, 7, 1, 7]), ('4', [5, 5, 7, 1, 1]), ('5', [7, 4, 7, 1, 7]),
    ('6', [7, 4, 7, 5, 7]), ('7', [7, 1, 1, 2, 2]), ('8', [7, 5, 7, 5, 7]), ('9', [7, 5, 7, 1, 7]), ('A', [7, 5, 7, 5, 5]), ('B', [6, 5, 6, 5, 6]),
    ('C', [7, 4, 4, 4, 7]), ('D', [6, 5, 5, 5, 6]), ('E', [7, 4, 7, 4, 7]), ('F', [7, 4, 7, 4, 4]), ('#', [5, 7, 5, 7, 5]),
];

/// The magnifier for a square of the screen: (width, height, 0xAARRGGBB). `zoom` is the size of
/// one of its pixels.
fn magnifier(square: &[Rgb], zoom: i32) -> (i32, i32, Vec<u32>) {
    let solid = |c: Rgb| 0xff00_0000 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32;
    let (dark, light) = (solid([12, 12, 15]), solid([255; 3]));
    let rim = (zoom / 4).max(1);
    let (glass, label) = (ACROSS * zoom, zoom * 3);
    let (w, h) = (glass + 4 * rim, glass + label + 5 * rim);
    let mut px = vec![dark; (w * h) as usize];
    let mut fill = |x: i32, y: i32, wide: i32, tall: i32, c: u32| {
        for y in y.max(0)..(y + tall).min(h) {
            for x in x.max(0)..(x + wide).min(w) {
                px[(y * w + x) as usize] = c;
            }
        }
    };
    // A light line inside a dark one shows on any background.
    fill(rim, rim, w - 2 * rim, h - 2 * rim, light);
    let at = 2 * rim;
    for (i, c) in square.iter().enumerate() {
        fill(at + i as i32 % ACROSS * zoom, at + i as i32 / ACROSS * zoom, zoom, zoom, solid(*c));
    }
    let (chosen, half) = (square[square.len() / 2], ACROSS / 2);
    let (cx, cy) = (at + half * zoom, at + half * zoom);
    for (out, c) in [(2 * rim, dark), (rim, light)] {
        fill(cx - out, cy - out, zoom + 2 * out, rim, c);
        fill(cx - out, cy + zoom + out - rim, zoom + 2 * out, rim, c);
        fill(cx - out, cy - out, rim, zoom + 2 * out, c);
        fill(cx + zoom + out - rim, cy - out, rim, zoom + 2 * out, c);
    }
    // The colour itself, with its number on it in black or white.
    let top = at + glass + rim;
    fill(at, top, glass, label, solid(chosen));
    let ink = if crate::colour::contrast([255; 3], chosen) >= 4.5 { light } else { solid([0; 3]) };
    let dot = (label / 8).max(1);
    let text = format!("#{:02X}{:02X}{:02X}", chosen[0], chosen[1], chosen[2]);
    let (mut x, y) = (at + (glass - (text.len() as i32 * 4 - 1) * dot) / 2, top + (label - 5 * dot) / 2);
    for l in text.chars() {
        let rows = LETTERS.iter().find(|(c, _)| *c == l).map_or([0; 5], |(_, r)| *r);
        for (n, row) in rows.iter().enumerate() {
            (0..3).filter(|b| row >> (2 - b) & 1 == 1).for_each(|b| fill(x + b * dot, y + n as i32 * dot, dot, dot, ink));
        }
        x += 4 * dot;
    }
    (w, h, px)
}

/// Where the magnifier goes: down and right of the pointer, or on the other side near an edge.
/// Never over the square it shows.
fn beside(p: (i32, i32), size: (i32, i32), screen: (i32, i32, i32, i32), gap: i32) -> (i32, i32) {
    let one = |p: i32, size: i32, from: i32, to: i32| if p + gap + size <= to { p + gap } else { (p - gap - size).max(from) };
    (one(p.0, size.0, screen.0, screen.2), one(p.1, size.1, screen.1, screen.3))
}

#[cfg(not(windows))]
pub fn pick() -> Result<Option<Rgb>, String> {
    Err("This only works on Windows.".into())
}

#[cfg(windows)]
pub use os::pick;
#[cfg(all(test, windows))]
pub use os::{over, pick_after, LONGEST};

#[cfg(windows)]
mod os {
    use super::*;
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
    use windows_sys::Win32::Graphics::Dwm::DwmFlush;
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, MDT_EFFECTIVE_DPI};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    static OPEN: AtomicBool = AtomicBool::new(false);
    /// Nobody takes this long. It covers the whole screen, so it must not stay by mistake.
    pub const LONGEST: Duration = Duration::from_secs(60);
    /// Opening is said in the notes when it takes longer than this, step by step.
    const SLOW: Duration = Duration::from_millis(500);
    /// Shows the windows, once messages are being answered.
    const WM_OPEN: u32 = WM_APP + 1;

    /// A square of the screen, so many pixels across, with this point in the middle.
    pub type Screen = fn((i32, i32), i32) -> Result<Vec<Rgb>, String>;

    struct Picking {
        screen: Screen,
        cover: HWND,
        glass: HWND,
        /// Our windows are left out of what is read, so the colours are exact.
        unseen: bool,
        /// Not on a desktop that is not shown, where nothing can be in front.
        real: bool,
        /// The main button went down on the cover. The release of a press that began elsewhere,
        /// such as on the key that opened it, picks nothing.
        pressed: bool,
        /// Up, and in front if it can be.
        open: bool,
        until: Instant,
        /// Some(Ok(None)): the user changed their mind.
        done: Option<Result<Option<Rgb>, String>>,
    }

    thread_local!(static NOW: RefCell<Option<Picking>> = const { RefCell::new(None) });

    #[link(name = "imm32")]
    extern "system" {
        fn ImmDisableIME(thread: u32) -> i32;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    fn pointer() -> (i32, i32) {
        let mut p = POINT { x: 0, y: 0 };
        unsafe { GetCursorPos(&mut p) };
        (p.x, p.y)
    }

    /// A square of the screen, `across` wide with `at` in the middle. Black beyond the edge.
    fn read(at: (i32, i32), across: i32) -> Result<Vec<Rgb>, String> {
        let mut px = vec![0u32; (across * across) as usize];
        let ok = unsafe {
            let screen = GetDC(std::ptr::null_mut());
            let (dc, bmp) = (CreateCompatibleDC(screen), CreateCompatibleBitmap(screen, across, across));
            let old = SelectObject(dc, bmp);
            let copied = BitBlt(dc, 0, 0, across, across, screen, at.0 - across / 2, at.1 - across / 2, SRCCOPY) != 0;
            SelectObject(dc, old);
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: across, biHeight: -across, biPlanes: 1, biBitCount: 32, ..std::mem::zeroed() };
            let got = copied && GetDIBits(dc, bmp, 0, across as u32, px.as_mut_ptr().cast(), &mut info, DIB_RGB_COLORS) != 0;
            DeleteObject(bmp);
            DeleteDC(dc);
            ReleaseDC(std::ptr::null_mut(), screen);
            got
        };
        if !ok {
            return Err("Windows did not let Ace Rig read the screen.".into());
        }
        Ok(px.into_iter().map(|c| [(c >> 16) as u8, (c >> 8) as u8, c as u8]).collect())
    }

    fn end(answer: Result<Option<Rgb>, String>) {
        NOW.with_borrow_mut(|n| {
            if let Some(n) = n.as_mut().filter(|n| n.done.is_none()) {
                n.done = Some(answer);
            }
        });
        unsafe { PostQuitMessage(0) };
    }

    fn take() {
        let Some((cover, glass, unseen, read)) = NOW.with_borrow(|n| n.as_ref().map(|n| (n.cover, n.glass, n.unseen, n.screen))) else { return };
        let at = pointer();
        if !unseen {
            // The cover dims by one part in 255. Without it the colour is the real one.
            unsafe {
                ShowWindow(glass, SW_HIDE);
                SetLayeredWindowAttributes(cover, 0, 0, LWA_ALPHA);
                DwmFlush();
                DwmFlush();
            }
        }
        end(read(at, 1).map(|c| c.first().copied()));
    }

    /// Whether to go away: the time is up, or another window is in front and has the keyboard.
    pub fn over(open: bool, in_front: bool, now: Instant, until: Instant) -> bool {
        now >= until || (open && !in_front)
    }

    /// Brings the windows up. Coming to the front can take seconds, so until that is done the
    /// cover is quite clear and presses go through it to what is there.
    fn show(cover: HWND) {
        let Some((glass, real)) = NOW.with_borrow(|n| n.as_ref().filter(|n| n.done.is_none()).map(|n| (n.glass, n.real))) else { return };
        let (mut last, mut steps) = (Instant::now(), Vec::new());
        let mut step = |what: &'static str| {
            steps.push((what, last.elapsed()));
            last = Instant::now();
        };
        unsafe {
            follow();
            step("draw");
            if NOW.with_borrow(|n| n.as_ref().is_none_or(|n| n.done.is_some())) {
                // The screen could not be read.
                return;
            }
            ShowWindow(cover, SW_SHOWNOACTIVATE);
            step("show");
            let front = SetForegroundWindow(cover) != 0 || !real;
            step("come to the front");
            SetFocus(cover);
            step("take the keyboard");
            if !front {
                // Without the keyboard there would be no Escape.
                return end(Err("Windows did not let Ace Rig come to the front. Try again.".into()));
            }
            // All but clear: a window that is quite clear lets the press through.
            SetLayeredWindowAttributes(cover, 0, 1, LWA_ALPHA);
            step("cover");
            follow();
            ShowWindow(glass, SW_SHOWNOACTIVATE);
            step("magnifier");
        }
        NOW.with_borrow_mut(|n| n.iter_mut().for_each(|n| n.open = true));
        if steps.iter().map(|s| s.1).sum::<Duration>() > SLOW {
            let steps: Vec<String> = steps.iter().map(|(what, t)| format!("{what} {} ms", t.as_millis())).collect();
            let line = format!("the eyedropper was slow to open: {}", steps.join(", "));
            #[cfg(test)]
            println!("{line}");
            #[cfg(not(test))]
            crate::windows_tools::note(&line);
        }
    }

    fn tick(cover: HWND) {
        let Some((real, open, until)) = NOW.with_borrow(|n| n.as_ref().map(|n| (n.real, n.open, n.until))) else { return };
        let in_front = !real || unsafe { GetForegroundWindow() } == cover;
        if over(open, in_front, Instant::now(), until) {
            end(Ok(None));
        } else if open {
            // The screen may change under a pointer that is still.
            follow();
        }
    }

    /// Moves the magnifier to the pointer and draws what is there now.
    fn follow() {
        let Some((glass, read)) = NOW.with_borrow(|n| n.as_ref().map(|n| (n.glass, n.screen))) else { return };
        let p = pointer();
        unsafe {
            let monitor = MonitorFromPoint(POINT { x: p.0, y: p.1 }, MONITOR_DEFAULTTONEAREST);
            let mut m: MONITORINFO = std::mem::zeroed();
            m.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            GetMonitorInfoW(monitor, &mut m);
            let (mut dpi, mut other) = (96, 96);
            GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut other);
            let zoom = (10 * dpi as i32 / 96).max(6);
            let square = match read(p, ACROSS) {
                Ok(s) => s,
                Err(e) => return end(Err(e)),
            };
            let (w, h, px) = magnifier(&square, zoom);
            let r: RECT = m.rcMonitor;
            let to = beside(p, (w, h), (r.left, r.top, r.right, r.bottom), ACROSS + zoom);
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..std::mem::zeroed() };
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            if !bmp.is_null() && !bits.is_null() {
                std::ptr::copy_nonoverlapping(px.as_ptr(), bits as *mut u32, px.len());
                let old = SelectObject(dc, bmp);
                let (at, size, from) = (POINT { x: to.0, y: to.1 }, SIZE { cx: w, cy: h }, POINT { x: 0, y: 0 });
                let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
                UpdateLayeredWindow(glass, std::ptr::null_mut(), &at, &size, dc, &from, 0, &blend, ULW_ALPHA);
                SelectObject(dc, old);
                DeleteObject(bmp);
            }
            DeleteDC(dc);
        }
    }

    unsafe extern "system" fn cover(w: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
        match m {
            // On release, so that nothing under it gets half a click.
            WM_LBUTTONDOWN => NOW.with_borrow_mut(|n| n.iter_mut().for_each(|n| n.pressed = true)),
            WM_LBUTTONUP if NOW.with_borrow(|n| n.as_ref().is_some_and(|n| n.pressed)) => take(),
            WM_RBUTTONUP | WM_CLOSE => end(Ok(None)),
            WM_ACTIVATE if a & 0xffff == WA_INACTIVE as usize => end(Ok(None)),
            WM_OPEN => show(w),
            WM_TIMER => tick(w),
            WM_MOUSEMOVE => follow(),
            WM_KEYDOWN => {
                let step = if GetKeyState(VK_SHIFT as i32) < 0 { 10 } else { 1 };
                let by = |x: i32, y: i32| {
                    let p = pointer();
                    SetCursorPos(p.0 + x * step, p.1 + y * step);
                    follow();
                };
                match a as u16 {
                    VK_ESCAPE => end(Ok(None)),
                    VK_RETURN | VK_SPACE => take(),
                    VK_LEFT => by(-1, 0),
                    VK_RIGHT => by(1, 0),
                    VK_UP => by(0, -1),
                    VK_DOWN => by(0, 1),
                    _ => {}
                }
            }
            _ => return DefWindowProcW(w, m, a, b),
        }
        0
    }

    /// `pretend` stands in for the screen in tests. Out of sight there is no keyboard either.
    fn run(pretend: Option<Screen>, longest: Duration) -> Result<Option<Rgb>, String> {
        let failed = |what: &str| format!("Windows did not make the {what}: {}", std::io::Error::last_os_error());
        unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            // No text is typed here. Setting up text input can hold the first window that gets the
            // keyboard for two seconds. Only this thread, and only before it has a window.
            ImmDisableIME(0);
            let here = GetModuleHandleW(std::ptr::null());
            let (name, plain) = (wide("AceRigEyedropper"), wide("AceRigMagnifier"));
            let mut c: WNDCLASSW = std::mem::zeroed();
            c.lpfnWndProc = Some(cover);
            (c.hInstance, c.lpszClassName) = (here, name.as_ptr());
            (c.hCursor, c.hbrBackground) = (LoadCursorW(std::ptr::null_mut(), IDC_CROSS), GetStockObject(BLACK_BRUSH));
            // Both fail when they are there already, which is fine.
            RegisterClassW(&c);
            c.lpfnWndProc = Some(DefWindowProcW);
            c.lpszClassName = plain.as_ptr();
            RegisterClassW(&c);
            let m = |n| GetSystemMetrics(n);
            let title = wide("Pick a colour. Arrow keys move, Enter picks, Escape cancels.");
            let over = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW, name.as_ptr(), title.as_ptr(), WS_POPUP, m(SM_XVIRTUALSCREEN), m(SM_YVIRTUALSCREEN), m(SM_CXVIRTUALSCREEN), m(SM_CYVIRTUALSCREEN), std::ptr::null_mut(), std::ptr::null_mut(), here, std::ptr::null());
            if over.is_null() {
                return Err(failed("eyedropper"));
            }
            // Owned by the cover, so it is above it and goes with it.
            let ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
            let glass = CreateWindowExW(ex, plain.as_ptr(), std::ptr::null(), WS_POPUP, 0, 0, 0, 0, over, std::ptr::null_mut(), here, std::ptr::null());
            if glass.is_null() {
                let e = failed("magnifier");
                DestroyWindow(over);
                return Err(e);
            }
            // Stops the taskbar taking the cover for a full-screen app and stepping aside.
            SetPropW(over, wide("NonRudeHWND").as_ptr(), 1 as _);
            // Quite clear until it can answer: see `show`.
            SetLayeredWindowAttributes(over, 0, 0, LWA_ALPHA);
            let unseen = SetWindowDisplayAffinity(over, WDA_EXCLUDEFROMCAPTURE) != 0 && SetWindowDisplayAffinity(glass, WDA_EXCLUDEFROMCAPTURE) != 0;
            NOW.set(Some(Picking { screen: pretend.unwrap_or(read), cover: over, glass, unseen, real: pretend.is_none(), pressed: false, open: false, until: Instant::now() + longest, done: None }));
            // Shown from the loop, so that messages are answered from the first moment.
            let ready = SetTimer(over, 1, 50, None) != 0 && PostMessageW(over, WM_OPEN, 0, 0) != 0;
            let mut msg: MSG = std::mem::zeroed();
            if ready {
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    DispatchMessageW(&msg);
                }
            }
            let answer = NOW.take().and_then(|n| n.done);
            DestroyWindow(over);
            if ready { answer.unwrap_or(Ok(None)) } else { Err(failed("eyedropper")) }
        }
    }

    /// Waits until the user has picked a colour or changed their mind.
    pub fn pick() -> Result<Option<Rgb>, String> {
        pick_after(|| {}, None, LONGEST)
    }

    /// `first` runs on the thread of the windows, before they are made.
    pub fn pick_after(first: fn(), pretend: Option<Screen>, longest: Duration) -> Result<Option<Rgb>, String> {
        if OPEN.swap(true, Ordering::SeqCst) {
            return Err("The eyedropper is already open.".into());
        }
        // A thread of its own: its windows and their messages end with it.
        let done = std::thread::spawn(move || {
            first();
            run(pretend, longest)
        })
        .join().unwrap_or_else(|_| Err("The eyedropper stopped unexpectedly.".into()));
        OPEN.store(false, Ordering::SeqCst);
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_middle_is_what_is_picked() {
        let mut square = vec![[200, 200, 200]; (ACROSS * ACROSS) as usize];
        square[(ACROSS * ACROSS / 2) as usize] = [255, 79, 216];
        for zoom in [6, 10, 15, 20] {
            let (w, h, px) = magnifier(&square, zoom);
            assert_eq!(px.len(), (w * h) as usize);
            assert!(px.iter().all(|p| p >> 24 == 255));
            let at = 2 * (zoom / 4).max(1);
            let middle = at + ACROSS / 2 * zoom + zoom / 2;
            assert_eq!(px[(middle * w + middle) as usize], 0xffff_4fd8, "seen in the glass");
            assert_eq!(px[((h - at - 1) * w + at) as usize], 0xffff_4fd8, "and under its number");
            assert!(px[((h - at - zoom * 3) * w) as usize..].iter().filter(|p| **p == 0xff00_0000).count() > 20, "the number can be read");
        }
    }

    #[test]
    fn stays_on_the_screen_and_off_the_pointer() {
        let (size, screen, gap) = ((170, 200), (-1920, 0, 0, 1080), 25);
        for p in [(-1920, 0), (-1, 0), (-1, 1079), (-1920, 1079), (-960, 540)] {
            let (x, y) = beside(p, size, screen, gap);
            assert!(x >= screen.0 && y >= screen.1 && x + size.0 <= screen.2 && y + size.1 <= screen.3, "{p:?}");
            let far = |p: i32, from: i32, size: i32| from > p + ACROSS / 2 || from + size <= p - ACROSS / 2;
            assert!(far(p.0, x, size.0) || far(p.1, y, size.1), "{p:?}");
        }
    }

    #[test]
    fn every_letter_of_a_colour_can_be_drawn() {
        assert!("#0123456789ABCDEF".chars().all(|c| LETTERS.iter().any(|l| l.0 == c)));
    }
}