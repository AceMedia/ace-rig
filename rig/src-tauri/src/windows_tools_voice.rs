//! The Windows half of the voice typing button: one thread that owns the button, follows the
//! window it is shown for and presses the shortcut. The thread is only there while the button
//! is on and an app is chosen. What it decides is in `dictate.rs`.
//!
//! The button is one of the overlay windows, made so that it takes clicks. Like the others it
//! never becomes the window in front, so the app keeps the keyboard and its text caret, and
//! the shortcut lands where the user was typing.

use super::*;
use crate::dictate::{self, Above, Dictate, Look, Why};

thread_local! {
    /// The window the button is shown for, for the hook to know its events by.
    static AIM: Cell<Win> = const { Cell::new(0) };
    static ASKED: Cell<bool> = const { Cell::new(false) };
}

/// Windows calls this on the button's own thread. It only leaves a note, once.
unsafe extern "system" fn stirred(_: HWINEVENTHOOK, event: u32, w: HWND, object: i32, _: i32, _: u32, _: u32) {
    let ours = event == EVENT_SYSTEM_FOREGROUND || (object == OBJID_WINDOW && w as Win == AIM.get());
    if ours && !ASKED.replace(true) {
        PostThreadMessageW(GetCurrentThreadId(), WM_SYNC, 0, 0);
    }
}

/// A microphone: white on a disc in the accent colour, or bare in an app's own grey so that it
/// sits among that app's icons. Lighter with the pointer over it, darker while held down.
fn mic(size: i32, look: Look, rgb: [u8; 3], over: bool, down: bool) -> Vec<u32> {
    let s = size as f32;
    let shade = |c: [u8; 3]| if down { blend(c, [0, 0, 0], 0.35) } else if over { blend(c, [255, 255, 255], 0.18) } else { c };
    // The bare one is the size of the icons it sits among, not of the disc.
    let grow = if look == Look::Disc { 1.0 } else { 1.25 };
    let ink = match look {
        Look::Disc => [255, 255, 255],
        Look::Light => if down { [130, 134, 140] } else if over { [240, 241, 243] } else { [181, 186, 193] },
        Look::Dark => if down { [120, 122, 130] } else if over { [30, 31, 34] } else { [78, 80, 88] },
    };
    let mut px = Vec::with_capacity((size * size) as usize);
    for y in 0..size {
        for x in 0..size {
            let (x, y) = ((x as f32 + 0.5) / s * 24.0 - 12.0, (y as f32 + 0.5) / s * 24.0 - 12.0);
            let soft = |d: f32| (0.5 - d * s / 24.0).clamp(0.0, 1.0);
            let far = x.hypot(y);
            let (disc, rim) = (soft(far - 11.5), soft(10.6 - far));
            // The picture sits a little above the middle, as its foot is lighter than its head.
            let (x, y) = (x * grow, y * grow + 0.5);
            let soft = |d: f32| (0.5 - d / grow * s / 24.0).clamp(0.0, 1.0);
            let head = soft(x.hypot(y - y.clamp(-5.0, 0.0)) - 2.6);
            let cradle = soft(((x.hypot(y) - 4.7).abs() - 0.7).max(-y));
            let stem = soft((x.abs() - 0.7).max((y - 6.2).abs() - 1.5));
            let foot = soft((x.abs() - 3.0).max((y - 7.6).abs() - 0.7));
            let drawn = head.max(cradle).max(stem).max(foot);
            px.push(match look {
                // A darker edge, so it is seen on a background of its own colour.
                Look::Disc => pixel(blend(blend(shade(rgb), [0, 0, 0], rim * 0.3), ink, drawn), disc),
                // All but nothing behind the picture: enough for the whole square to take a click.
                _ if drawn < 0.01 => 0x0100_0000,
                _ => pixel(ink, drawn),
            });
        }
    }
    px
}
/// The windows that lie above `w`, other than the button itself and those that clicks and
/// looks pass through.
fn above(w: Win, me: Win) -> Vec<Above> {
    let real = |x: &Win| *x != me && shown(*x) && style(*x).1 & WS_EX_TRANSPARENT == 0;
    let seen = |x: Win| Some(Above { rect: frame(x).filter(|r| r.2 > r.0 && r.3 > r.1)?, layered: style(x).1 & WS_EX_LAYERED != 0 });
    windows().into_iter().take_while(|x| *x != w).filter(real).filter_map(seen).collect()
}

struct Button {
    overlay: Overlay,
    config: Dictate,
    /// The window it is shown for, or 0 while it is hidden.
    target: Win,
    /// Why it is hidden, if it is.
    why: Option<Why>,
    down: bool,
    /// The pointer is over it.
    over: bool,
    look: Look,
    /// What it was last drawn as: its size, look and colour, with the pointer over it, held down.
    drawn: Option<(i32, Look, [u8; 3], bool, bool)>,
    /// The followed thread and its hook.
    hook: Option<(u32, HWINEVENTHOOK)>,
    /// Presses the shortcut. Tests put a stand-in here, so that none of them starts voice
    /// typing on the owner's desktop.
    press: fn(&str) -> Result<(), String>,
}

impl Button {
    fn new(config: Dictate) -> Result<Button, String> {
        Ok(Button { overlay: Overlay::pressable()?, config, target: 0, why: None, down: false, over: false, look: Look::Disc, drawn: None, hook: None, press: crate::deck::press })
    }

    /// Where the button goes for `w` being the window in front, or why it is hidden.
    fn find(&self, w: Win) -> Result<(Rect, Look), Why> {
        if !is_app(w) || !shown(w) {
            return Err(Why::NoWindow);
        }
        let program = sound::app(w).ok_or(Why::NotChosen)?;
        let app = self.config.chosen(&program).ok_or(Why::NotChosen)?;
        let (Some(f), Some((screen, _))) = (frame(w), monitor(monitor_of(w) as HMONITOR)) else { return Err(Why::NoWindow) };
        dictate::place(app, f, screen, scale(w), is_game(w) || screen_taken(), &above(w, self.overlay.0)).map(|r| (r, app.look))
    }

    /// Puts the button where it belongs, for `front` being the window in front.
    fn sync(&mut self, front: Win) {
        ASKED.set(false);
        let at = self.find(front);
        self.target = if at.is_ok() { front } else { 0 };
        self.why = at.err();
        match at {
            Ok((r, look)) => {
                self.look = look;
                self.paint(r.2 - r.0);
                self.overlay.show(TOPMOST, r);
            }
            Err(_) => {
                (self.down, self.over) = (false, false);
                self.overlay.hide();
            }
        }
        self.follow();
    }

    fn paint(&mut self, size: i32) {
        let now = (size, self.look, accent(), self.over, self.down);
        if self.drawn != Some(now) {
            self.overlay.paint((size, size), &mic(size, now.1, now.2, now.3, now.4));
            self.drawn = Some(now);
        }
    }

    /// Listens for the window the button is on: a move, a change of size, its end.
    fn follow(&mut self) {
        AIM.set(self.target);
        let thread = Some(owner(self.target).1).filter(|t| self.target != 0 && *t != 0);
        if self.hook.map(|h| h.0) == thread {
            return;
        }
        if let Some((_, h)) = self.hook.take() {
            unsafe { UnhookWinEvent(h) };
        }
        self.hook = thread.map(|t| (t, unsafe { SetWinEventHook(EVENT_OBJECT_DESTROY, EVENT_OBJECT_UNCLOAKED, std::ptr::null_mut(), Some(stirred), 0, t, WINEVENT_OUTOFCONTEXT) }));
    }

    /// The button was pressed (1), let go of on it (2) or let go of elsewhere (0), or the
    /// pointer came over it (3) or left it (4).
    fn pressed(&mut self, what: usize, front: Win) {
        match what {
            3 => self.over = true,
            4 => self.over = false,
            _ => self.down = what == 1,
        }
        if let Some((size, ..)) = self.drawn.filter(|_| self.target != 0) {
            self.paint(size);
        }
        if what != 2 {
            return;
        }
        // Only for the app the button is on, and only while it still has the keyboard.
        if self.target == 0 || front != self.target {
            return note("voice typing button: the app was no longer in front, so nothing was pressed");
        }
        if let Err(e) = (self.press)(dictate::SHORTCUT) {
            note(&format!("voice typing button: {e}"));
        }
    }
}

impl Drop for Button {
    fn drop(&mut self) {
        if let Some((_, h)) = self.hook.take() {
            unsafe { UnhookWinEvent(h) };
        }
        AIM.set(0);
    }
}

/// The way to the button's thread. `None` tells it to end.
struct Wire {
    work: Sender<Option<Dictate>>,
    thread: u32,
}

static WIRE: Mutex<Option<Wire>> = Mutex::new(None);

/// Changes over to `config`. The thread is started when there is something to show the button
/// for, and ended when there is not.
pub fn apply(config: Dictate) {
    let mut held = WIRE.lock().unwrap_or_else(|e| e.into_inner());
    let want = config.runs().then(|| config.clone());
    let told = held.as_ref().is_some_and(|l| l.work.send(want.clone()).is_ok() && unsafe { PostThreadMessageW(l.thread, WM_WORK, 0, 0) } != 0);
    if want.is_none() {
        *held = None;
        return;
    }
    if told {
        return;
    }
    let (work, inbox) = channel();
    let (ready, is_ready) = channel();
    std::thread::spawn(move || run(config, inbox, ready));
    *held = is_ready.recv_timeout(Duration::from_secs(5)).ok().map(|thread| Wire { work, thread });
}

fn run(config: Dictate, inbox: Receiver<Option<Dictate>>, ready: Sender<u32>) {
    #[cfg(test)]
    live::join_desktop();
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // Makes the queue the messages below are posted to.
        let mut m: MSG = std::mem::zeroed();
        PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
        let _ = ready.send(GetCurrentThreadId());
        let mut b = match Button::new(config) {
            Ok(b) => b,
            Err(e) => return note(&format!("voice typing button: {e}")),
        };
        let in_front = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, std::ptr::null_mut(), Some(stirred), 0, 0, WINEVENT_OUTOFCONTEXT);
        // Catches what sends no event, such as a game going full screen without moving, or
        // another window coming to lie over the button.
        let timer = SetTimer(std::ptr::null_mut(), 0, 1000, None);
        b.sync(front());
        'all: while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 {
            match m.message {
                WM_SYNC | WM_TIMER if m.hwnd.is_null() => b.sync(front()),
                WM_PRESSED if m.hwnd.is_null() => b.pressed(m.wParam, front()),
                WM_WORK if m.hwnd.is_null() => {
                    while let Ok(c) = inbox.try_recv() {
                        match c {
                            Some(c) => b.config = c,
                            None => break 'all,
                        }
                    }
                    b.sync(front());
                }
                _ => {
                    TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
        }
        KillTimer(std::ptr::null_mut(), timer);
        UnhookWinEvent(in_front);
    }
}

/// The programs with a window open now, by the name Task Manager shows.
pub fn programs() -> Vec<String> {
    let ours = unsafe { GetCurrentProcessId() };
    let suits = |w: &Win| is_app(*w) && shown(*w) && style(*w).1 & WS_EX_TOOLWINDOW == 0 && owner(*w).0 != ours && unsafe { GetWindowTextLengthW(*w as HWND) } > 0;
    let names = windows().into_iter().filter(suits).filter_map(sound::app).filter_map(|p| p.rsplit('\\').next().map(String::from));
    names.collect::<BTreeSet<_>>().into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dictate::App;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT};

    static PRESSES: AtomicUsize = AtomicUsize::new(0);

    fn counted(text: &str) -> Result<(), String> {
        assert_eq!(text, "Win+H");
        PRESSES.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    /// This program, as the windows the tests make belong to it.
    fn me() -> String {
        std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().into_owned()
    }

    fn button_for(app: App) -> Button {
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let mut b = Button::new(Dictate { on: true, apps: vec![app] }).unwrap();
        b.press = counted;
        b
    }

    #[test]
    fn the_picture_is_a_white_microphone_on_a_disc() {
        let blue = [0, 120, 212];
        let m = mic(24, Look::Disc, blue, false, false);
        assert_eq!((m.len(), m[0]), (576, 0), "nothing in the corners");
        assert_eq!(m[24 * 9 + 12], 0xffff_ffff, "the head of the microphone");
        assert_eq!(m[24 * 12 + 2] >> 24, 0xff, "the disc is solid");
        assert_ne!(m[24 * 12 + 2], mic(24, Look::Disc, blue, false, true)[24 * 12 + 2], "darker while held down");
        assert_ne!(m[24 * 12 + 2], mic(24, Look::Disc, blue, true, false)[24 * 12 + 2], "lighter under the pointer");
        assert_eq!(mic(54, Look::Disc, [1, 2, 3], false, false).len(), 54 * 54);
        // The bare one has no disc, only its picture in the app's grey, and still takes a click
        // anywhere in its square.
        let bare = mic(36, Look::Light, blue, false, false);
        assert_eq!((bare[0], bare[36 * 18 + 2]), (0x0100_0000, 0x0100_0000));
        assert_eq!(bare[36 * 15 + 18], 0xffb5_bac1, "the head, in the grey of a dark app's icons");
        assert_eq!(mic(36, Look::Light, blue, true, false)[36 * 15 + 18], 0xfff0_f1f3);
        assert_eq!(mic(36, Look::Dark, blue, false, false)[36 * 15 + 18], 0xff4e_5058);
    }

    #[test]
    fn the_button_shows_over_a_chosen_app_follows_it_and_hides() {
        live::private(|| {
            let own = live::Own::plain();
            let app = App { process: me(), ..App::default() };
            let mut b = button_for(app.clone());
            let o = b.overlay.0;
            assert!(!shown(o), "nothing is shown before there is a window to show it for");
            b.sync(own.w);
            let ex = style(o).1;
            assert!(shown(o) && on_top(o) && b.target == own.w && b.why.is_none());
            assert!(ex & WS_EX_NOACTIVATE != 0 && ex & WS_EX_TRANSPARENT == 0, "takes clicks, never the keyboard");
            assert!(!is_app(o), "the window tools leave it alone");
            let screen = monitor(monitor_of(own.w) as HMONITOR).unwrap().0;
            let at = dictate::spot(frame(own.w).unwrap(), screen, &app, scale(own.w)).unwrap();
            assert_eq!(bounds(o), Some(at));
            assert_eq!(b.hook.map(|h| h.0), Some(owner(own.w).1), "it listens to that window's thread");

            // It follows the window.
            place(own.w, None, bounds(own.w).map(|r| (r.0 + 40, r.1 + 30, r.2 + 40, r.3 + 30))).unwrap();
            assert!(soon(|| frame(own.w).is_some_and(|f| dictate::spot(f, screen, &app, scale(own.w)) == Some((at.0 + 40, at.1 + 30, at.2 + 40, at.3 + 30)))));
            live::pump(300, || b.sync(own.w));
            b.sync(own.w);
            assert_eq!(bounds(o), Some((at.0 + 40, at.1 + 30, at.2 + 40, at.3 + 30)));
            let at = bounds(o).unwrap();

            // Held down it is drawn darker. Let go of on it, it presses the shortcut once, and
            // only while its app is still the one in front.
            b.pressed(3, own.w);
            assert_eq!(b.drawn.map(|d| (d.3, d.4)), Some((true, false)), "lighter under the pointer");
            b.pressed(1, own.w);
            assert_eq!(b.drawn.map(|d| (d.1, d.4)), Some((Look::Disc, true)));
            b.pressed(2, own.w);
            b.pressed(0, own.w);
            b.pressed(4, own.w);
            assert_eq!((b.drawn.map(|d| (d.3, d.4)), PRESSES.load(Ordering::SeqCst)), (Some((false, false)), 1));
            b.config.apps[0].look = Look::Light;
            b.sync(own.w);
            assert_eq!(b.drawn.map(|d| d.1), Some(Look::Light), "the look is the app's own");
            b.pressed(1, own.w);
            b.pressed(0, own.w);
            b.pressed(2, 0);
            assert_eq!(PRESSES.load(Ordering::SeqCst), 1, "let go of elsewhere, or the app gone from the front");

            // Another window over its place hides it, and it is back when that one goes.
            let over = live::Own::new(WS_EX_TOPMOST, WS_POPUP, (at.0 - 20, at.1 - 20, at.2 + 20, at.3 + 20), true);
            assert!(shown(over.w) && live::below(over.w, own.w));
            b.sync(own.w);
            assert!(!shown(o) && b.why == Some(Why::Covered) && b.target == 0 && b.hook.is_none());
            drop(over);
            b.sync(own.w);
            assert!(shown(o) && bounds(o) == Some(at));

            // Not for an app that is switched off, not chosen, or with the whole thing off.
            for change in [|d: &mut Dictate| d.apps[0].on = false, |d: &mut Dictate| d.apps[0].process = "some-other-program".into(), |d: &mut Dictate| d.on = false] {
                let before = b.config.clone();
                change(&mut b.config);
                b.sync(own.w);
                assert!(!shown(o) && b.why == Some(Why::NotChosen));
                b.config = before;
                b.sync(own.w);
                assert!(shown(o));
            }
            b.pressed(2, own.w);
            assert_eq!(PRESSES.load(Ordering::SeqCst), 2);

            // Not for a window too small to hold it, nor one that fills the screen as a game does.
            let small = live::Own::new(0, WS_POPUP, (300, 300, 360, 360), true);
            b.sync(small.w);
            assert!(!shown(o) && b.why == Some(Why::Small));
            let game = live::Own::new(0, WS_POPUP, screen, true);
            assert!(is_game(game.w));
            b.sync(game.w);
            assert!(!shown(o) && b.why == Some(Why::FullScreen));
            drop(game);

            // Nor when no app window is in front, or the app is minimised.
            b.sync(own.w);
            assert!(shown(o));
            b.sync(0);
            assert!(!shown(o) && b.why == Some(Why::NoWindow));
            b.sync(own.w);
            unsafe { ShowWindowAsync(own.w as HWND, SW_SHOWMINNOACTIVE) };
            assert!(soon(|| minimised(own.w)));
            b.sync(own.w);
            assert!(!shown(o) && b.why == Some(Why::NoWindow) && b.hook.is_none());
            drop(b);
            assert!(!alive(o));
        });
    }

    #[test]
    fn the_thread_is_only_there_while_an_app_is_chosen() {
        live::private(|| {
            let alive_now = || WIRE.lock().unwrap().as_ref().map(|l| l.thread);
            let gone = |t: u32| soon(|| unsafe { PostThreadMessageW(t, WM_NULL, 0, 0) } == 0);
            apply(Dictate::default());
            apply(Dictate { on: true, apps: Vec::new() });
            apply(Dictate { on: false, apps: vec![App { process: "no-such-program".into(), ..App::default() }] });
            assert_eq!(alive_now(), None, "off, or with nothing chosen, nothing runs");
            let chosen = Dictate { on: true, apps: vec![App { process: "no-such-program".into(), ..App::default() }] };
            apply(chosen.clone());
            let thread = alive_now().expect("it runs once an app is chosen");
            apply(Dictate { apps: vec![App { process: "another".into(), ..App::default() }], ..chosen.clone() });
            assert_eq!(alive_now(), Some(thread), "a change goes to the thread that is there");
            apply(Dictate { on: false, ..chosen });
            assert!(alive_now().is_none() && gone(thread), "and it ends when the button is turned off");
        });
    }

    /// What the test window was told about clicks and coming to the front.
    static HEARD: Mutex<Vec<u32>> = Mutex::new(Vec::new());

    /// A window as another program has it: it can come to the front, and has a box to type in.
    fn typing_window(r: Rect) -> (Win, Win, u32) {
        let (tell, told) = channel();
        std::thread::spawn(move || unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            unsafe extern "system" fn proc(w: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
                if [WM_MOUSEACTIVATE, WM_PARENTNOTIFY, WM_ACTIVATE, WM_NCACTIVATE].contains(&m) {
                    HEARD.lock().unwrap().push(m);
                }
                DefWindowProcW(w, m, a, b)
            }
            let here = GetModuleHandleW(std::ptr::null());
            let name = wide("AceRigVoiceTest");
            let mut c: WNDCLASSW = std::mem::zeroed();
            c.lpfnWndProc = Some(proc);
            c.hInstance = here;
            c.lpszClassName = name.as_ptr();
            c.hbrBackground = GetStockObject(windows_sys::Win32::Graphics::Gdi::WHITE_BRUSH);
            RegisterClassW(&c);
            let w = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, name.as_ptr(), wide("Ace Rig test").as_ptr(), WS_POPUP | WS_CAPTION | WS_VISIBLE, r.0, r.1, r.2 - r.0, r.3 - r.1, std::ptr::null_mut(), std::ptr::null_mut(), here, std::ptr::null());
            let mut c = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            GetClientRect(w, &mut c);
            let edit = CreateWindowExW(0, wide("EDIT").as_ptr(), std::ptr::null(), WS_CHILD | WS_VISIBLE, 0, 0, c.right, c.bottom, w, std::ptr::null_mut(), here, std::ptr::null());
            let _ = tell.send((w as Win, edit as Win, GetCurrentThreadId()));
            let mut m: MSG = std::mem::zeroed();
            while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
            DestroyWindow(w);
        });
        told.recv().unwrap()
    }

    /// A real click with the left button at a point of the screen, only if `on` is what is there.
    fn click(at: (i32, i32), on: Win) {
        unsafe {
            SetCursorPos(at.0, at.1);
            std::thread::sleep(Duration::from_millis(80));
            // Something may hold the pointer where it is, as a game does.
            let mut now = POINT { x: 0, y: 0 };
            GetCursorPos(&mut now);
            assert_eq!((now.x, now.y), at, "the pointer could not be put there, so nothing was clicked");
            assert_eq!(WindowFromPoint(POINT { x: at.0, y: at.1 }) as Win, on, "something else is at that place, so nothing was clicked");
            let one = |flags| INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 } } };
            let both = [one(MOUSEEVENTF_LEFTDOWN), one(MOUSEEVENTF_LEFTUP)];
            assert_eq!(SendInput(2, both.as_ptr(), std::mem::size_of::<INPUT>() as i32), 2);
        }
    }

    /// (the window with the keyboard, the one with the caret) on a thread.
    fn keyboard_of(thread: u32) -> (Win, Win) {
        let mut g: GUITHREADINFO = unsafe { std::mem::zeroed() };
        g.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        unsafe { GetGUIThreadInfo(thread, &mut g) };
        (g.hwndFocus as Win, g.hwndCaret as Win)
    }

    /// By hand: `cargo test --lib a_real_click -- --ignored`. On the real desktop, for about a
    /// second: a small window of the test's own comes to the front with a box to type in, the
    /// button over it is clicked with the real pointer, and a letter is typed. The pointer is
    /// put back. It clicks nothing but its own two windows, and does not start voice typing.
    #[test]
    #[ignore]
    fn a_real_click_on_the_button_leaves_the_keyboard_and_the_caret_with_the_app() {
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let (mut pointer, before) = (POINT { x: 0, y: 0 }, unsafe { GetForegroundWindow() });
        unsafe { GetCursorPos(&mut pointer) };
        let area = monitors()[0].2;
        let (app, edit, thread) = typing_window((area.0 + 80, area.1 + 80, area.0 + 480, area.1 + 330));
        let result = std::panic::catch_unwind(|| {
            // A click in the box brings the window to the front, as a person's would.
            let r = bounds(edit).unwrap();
            click((r.0 + 30, r.1 + 30), edit);
            let came = (0..5).any(|_| soon(|| front() == app && keyboard_of(thread) == (edit, edit)));
            assert!(came, "the test window did not come to the front: in front is {:?} ({}), the keyboard is with {:?}, wanted {app:?} and {edit:?}, and the window heard {:x?}", front(), class(front()), keyboard_of(thread), HEARD.lock().unwrap());

            let (tell, told) = channel();
            let (ready, is_ready) = channel();
            std::thread::spawn(move || unsafe {
                SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
                let mut b = Button::new(Dictate { on: true, apps: vec![App { process: me(), x: 8, y: 8, ..App::default() }] }).unwrap();
                b.press = counted;
                b.sync(app);
                let _ = ready.send((b.overlay.0, bounds(b.overlay.0), GetCurrentThreadId()));
                let mut m: MSG = std::mem::zeroed();
                while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 {
                    match m.message {
                        WM_PRESSED if m.hwnd.is_null() => {
                            // As the real thread does it: with the window that is in front now.
                            b.pressed(m.wParam, front());
                            let _ = tell.send(m.wParam);
                        }
                        _ => {
                            DispatchMessageW(&m);
                        }
                    }
                }
            });
            let (button, at, button_thread) = is_ready.recv().unwrap();
            let at = at.expect("the button is not shown over the test window");
            assert!(shown(button));
            let was = PRESSES.load(Ordering::SeqCst);
            click(((at.0 + at.2) / 2, (at.1 + at.3) / 2), button);
            let heard: Vec<usize> = (0..12).map_while(|_| told.recv_timeout(Duration::from_millis(700)).ok()).collect();
            let after = (front(), keyboard_of(thread), PRESSES.load(Ordering::SeqCst) - was);
            // Typed now, a letter must land in the box.
            let typed = if after.0 == app { crate::deck::press("A") } else { Err("not typed".into()) };
            std::thread::sleep(Duration::from_millis(200));
            let mut text = [0u16; 8];
            let n = unsafe { GetWindowTextW(edit as HWND, text.as_mut_ptr(), 8) }.max(0) as usize;
            unsafe { PostThreadMessageW(button_thread, WM_QUIT, 0, 0) };
            println!("heard {heard:?}, in front {:?}, keyboard {:?}, presses {}, typed {typed:?} {:?}", after.0 == app, after.1 == (edit, edit), after.2, String::from_utf16_lossy(&text[..n]));
            assert_eq!(heard.iter().filter(|h| **h < 3).collect::<Vec<_>>(), [&1, &2, &0], "down, let go on the button, and the pointer given back");
            assert_eq!(after, (app, (edit, edit), 1), "the app keeps the front, the keyboard and the caret, and the shortcut is pressed once");
            assert_eq!((typed, String::from_utf16_lossy(&text[..n]).to_lowercase()), (Ok(()), "a".to_string()), "what is typed next lands in the app");
        });
        unsafe {
            PostThreadMessageW(thread, WM_QUIT, 0, 0);
            SetCursorPos(pointer.x, pointer.y);
            std::thread::sleep(Duration::from_millis(150));
            if !before.is_null() {
                SetForegroundWindow(before);
            }
        }
        if let Err(e) = result {
            std::panic::resume_unwind(e);
        }
    }
}
