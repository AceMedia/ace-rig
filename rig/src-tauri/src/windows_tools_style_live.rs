//! The look on windows of another program, which is this test program run again, on a private
//! desktop the user never sees. A window there can still be asked for its picture, frame and
//! all, so what a setting does is seen and not only what Windows answers.
//!
//! With ACE_RIG_TEST_PICTURES set to a folder, the pictures are kept there.

use super::super::live::*;
use super::*;
use crate::style::Edge;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use windows_sys::Win32::Graphics::Dwm::DWMWA_CLOAK;
use windows_sys::Win32::Graphics::Gdi::{CreateCompatibleBitmap, GetDC, GetDIBits, ReleaseDC, WHITE_BRUSH};
use windows_sys::Win32::Storage::Xps::PrintWindow;

const DESKTOP: &str = "ACE_RIG_TEST_DESKTOP";
const KINDS: [&str; 6] = ["plain", "own-frame", "dialog", "popup", "tool", "stuck"];

/// A window that draws its own title bar, as browsers and many apps do: Windows is told that
/// all of it is the inside.
fn own_frame(at: Rect) -> Win {
    unsafe extern "system" fn proc(w: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
        if m == WM_NCCALCSIZE && a != 0 {
            return 0;
        }
        DefWindowProcW(w, m, a, b)
    }
    let (tell, told) = channel();
    std::thread::spawn(move || unsafe {
        join_desktop();
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let name = wide("AceRigStyleTest");
        let mut c: WNDCLASSW = std::mem::zeroed();
        c.lpfnWndProc = Some(proc);
        c.hInstance = GetModuleHandleW(std::ptr::null());
        c.lpszClassName = name.as_ptr();
        c.hbrBackground = GetStockObject(WHITE_BRUSH);
        RegisterClassW(&c);
        let w = CreateWindowExW(WS_EX_NOACTIVATE, name.as_ptr(), wide("Ace Rig test").as_ptr(), WS_OVERLAPPEDWINDOW, at.0, at.1, at.2 - at.0, at.3 - at.1, std::ptr::null_mut(), std::ptr::null_mut(), c.hInstance, std::ptr::null());
        SetWindowPos(w, std::ptr::null_mut(), 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        ShowWindow(w, SW_SHOWNOACTIVATE);
        let _ = tell.send(w as Win);
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 {
            DispatchMessageW(&m);
        }
    });
    told.recv().unwrap()
}

/// Not a test: the other program. It opens windows of the kinds it is told, a line at a time,
/// and ends with its input.
#[test]
#[ignore]
fn be_another_program() {
    let Ok(desktop) = std::env::var(DESKTOP) else { return };
    join_named(&desktop);
    let (mut held, mut n) = (Vec::new(), 0);
    for line in std::io::stdin().lines().map_while(Result::ok) {
        n += 1;
        let at = (200 + n * 30, 200 + n * 20, 700 + n * 30, 550 + n * 20);
        let w = match line.trim() {
            "own-frame" => own_frame(at),
            "close" => {
                held.clear();
                0
            }
            // "shut 123" closes that one, "owned 123 0" opens a dialog that belongs to it, seen
            // after so many milliseconds.
            line if line.starts_with("shut ") => {
                let w: Win = line[5..].parse().unwrap();
                held.retain(|o: &Own| o.w != w);
                0
            }
            line if line.starts_with("owned ") => {
                let mut n = line[6..].split(' ').map(|n| n.parse::<Win>().unwrap());
                held.push(Own::of("#32770", n.next().unwrap(), n.next().unwrap() as u64, WS_EX_DLGMODALFRAME, WS_POPUP | WS_CAPTION | WS_SYSMENU, at, true));
                held.last().unwrap().w
            }
            "stuck-until-told" => {
                held.push(Own::stuck_until_told(WS_OVERLAPPEDWINDOW, at));
                held.last().unwrap().w
            }
            "wake" => {
                super::super::live::WAKE.store(true, std::sync::atomic::Ordering::SeqCst);
                0
            }
            kind => {
                let (ex, st, pump) = match kind {
                    "dialog" => (WS_EX_DLGMODALFRAME, WS_POPUP | WS_CAPTION | WS_SYSMENU, true),
                    "popup" => (0, WS_POPUP | WS_BORDER, true),
                    "tool" => (WS_EX_TOOLWINDOW, WS_OVERLAPPEDWINDOW, true),
                    "stuck" => (0, WS_OVERLAPPEDWINDOW, false),
                    _ => (0, WS_OVERLAPPEDWINDOW, true),
                };
                held.push(Own::new(ex, st, at, pump));
                held.last().unwrap().w
            }
        };
        println!("\nwindow {w}");
    }
}

/// Not a test: an Ace Rig that dresses windows and then never gets to undress them.
#[test]
#[ignore]
fn be_an_ace_rig_that_crashes() {
    let Ok(desktop) = std::env::var(DESKTOP) else { return };
    join_named(&desktop);
    let mut e = engine_with(&[]);
    e.style.file = std::env::var("ACE_RIG_TEST_LIST").unwrap().into();
    e.dress(full());
    println!("\nwindow {}", e.style.worn.len());
    std::thread::sleep(Duration::from_secs(60));
}

pub fn again(test: &str) -> Command {
    use std::os::windows::process::CommandExt;
    let mut c = Command::new(std::env::current_exe().unwrap());
    c.args(["--ignored", "--nocapture", "--exact"]).arg(format!("windows_tools::os::{test}"));
    c.env(DESKTOP, desktop_name()).creation_flags(0x0800_0000).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    c
}

pub struct Other {
    child: Child,
    tell: Option<ChildStdin>,
    says: std::io::Lines<BufReader<std::process::ChildStdout>>,
}

impl Other {
    pub fn run(mut c: Command) -> Other {
        let mut child = c.spawn().unwrap();
        Other { tell: child.stdin.take(), says: BufReader::new(child.stdout.take().unwrap()).lines(), child }
    }
    pub fn new() -> Other {
        Other::run(again("style::live::be_another_program"))
    }
    pub fn number(&mut self) -> isize {
        self.says.by_ref().map_while(Result::ok).find_map(|l| l.strip_prefix("window ")?.trim().parse().ok()).unwrap()
    }
    pub fn open(&mut self, kind: &str) -> Win {
        writeln!(self.tell.as_mut().unwrap(), "{kind}").unwrap();
        self.number()
    }
}

impl Drop for Other {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn full() -> Dress {
    let red = Paint::Rgb([0xff, 0, 0]);
    Dress {
        active: Edge { on: true, colour: red, fade_to: Paint::Nothing, thickness: 3, glow: 6, follow: true, line: red },
        others: Edge { on: true, colour: Paint::Rgb([0, 0, 0xff]), fade_to: Paint::Nothing, thickness: 2, glow: 0, follow: true, line: Paint::Nothing },
        corners: Some(3),
        dark: Some(true),
        backdrop: Some(2),
        title: Paint::Rgb([0, 0x80, 0]),
        text: red,
        buttons: None,
        skip: Vec::new(),
    }
}

/// A window as Windows draws it: its size and pixels, as 0xAARRGGBB.
pub fn picture(w: Win) -> (i32, i32, Vec<u32>) {
    let r = bounds(w).unwrap();
    let (cw, ch) = (r.2 - r.0, r.3 - r.1);
    let mut px = vec![0u32; (cw * ch) as usize];
    let mut info: BITMAPINFO = unsafe { std::mem::zeroed() };
    info.bmiHeader = BITMAPINFOHEADER { biSize: 40, biWidth: cw, biHeight: -ch, biPlanes: 1, biBitCount: 32, ..unsafe { std::mem::zeroed() } };
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let (dc, bmp) = (CreateCompatibleDC(screen), CreateCompatibleBitmap(screen, cw, ch));
        let old = SelectObject(dc, bmp);
        // 2: also what DWM draws.
        assert!(PrintWindow(w as HWND, dc, 2) != 0);
        SelectObject(dc, old);
        GetDIBits(dc, bmp, 0, ch as u32, px.as_mut_ptr().cast(), &mut info, DIB_RGB_COLORS);
        DeleteObject(bmp);
        DeleteDC(dc);
        ReleaseDC(std::ptr::null_mut(), screen);
    }
    (cw, ch, px)
}

pub fn keep(name: &str, (w, h, px): &(i32, i32, Vec<u32>)) {
    let Ok(dir) = std::env::var("ACE_RIG_TEST_PICTURES") else { return };
    let mut f = b"BM".to_vec();
    f.extend((54 + px.len() as u32 * 4).to_le_bytes());
    f.extend([0; 4]);
    f.extend(54u32.to_le_bytes());
    f.extend(40u32.to_le_bytes());
    f.extend(w.to_le_bytes());
    f.extend((-h).to_le_bytes());
    f.extend([1, 0, 32, 0]);
    f.extend([0; 24]);
    px.iter().for_each(|p| f.extend(p.to_le_bytes()));
    std::fs::write(Path::new(&dir).join(format!("{name}.bmp")), f).unwrap();
}

/// How many pixels of a picture changed, and how many are nearly this colour now.
fn compare(a: &(i32, i32, Vec<u32>), b: &(i32, i32, Vec<u32>), rgb: u32) -> (usize, usize) {
    let near = |p: u32| (0..3).all(|i| ((p >> (i * 8) & 255) as i32 - (rgb >> (i * 8) & 255) as i32).abs() < 40);
    (a.2.iter().zip(&b.2).filter(|(a, b)| a != b).count(), b.2.iter().filter(|p| near(**p)).count())
}

/// Each setting on each kind of window of another program, looked at.
#[test]
fn what_windows_lets_another_program_change() {
    private(|| {
        let mut other = Other::new();
        // What it is, the value, and a colour it should bring.
        let tries = [("dark", DARK, 1, 0x202020), ("square", CORNERS, 1, 0), ("small", CORNERS, 3, 0), ("line", LINE, 0x0000ff, 0xff0000), ("title", TITLE, 0x00ff00, 0x00ff00), ("text", TEXT, 0xff00ff, 0xff00ff), ("mica", BACKDROP, 2, 0), ("acrylic", BACKDROP, 3, 0), ("tabbed", BACKDROP, 4, 0)];
        for kind in KINDS.into_iter().filter(|k| *k != "tool") {
            let w = other.open(kind);
            assert_ne!(owner(w).0, std::process::id());
            std::thread::sleep(Duration::from_millis(500));
            let before = picture(w);
            keep(&format!("{kind}-0"), &before);
            for (name, what, v, rgb) in tries {
                let was = get(w, what);
                let t = Instant::now();
                set(w, what, v);
                let took = t.elapsed();
                std::thread::sleep(Duration::from_millis(450));
                let after = picture(w);
                keep(&format!("{kind}-{name}"), &after);
                let (changed, coloured) = compare(&before, &after, rgb);
                println!("{kind:10} {name:8} told {:?} changed {changed:6} coloured {coloured:6} in {took:?}", get(w, what));
                assert!(took < Duration::from_millis(50), "{kind} {name} took {took:?}");
                if kind == "plain" && ["dark", "title"].contains(&name) {
                    assert!(coloured > 1000, "{name} is seen");
                }
                set(w, what, was.unwrap_or(usual(what)));
                std::thread::sleep(Duration::from_millis(450));
                let (left, _) = compare(&before, &picture(w), 0);
                println!("{:19} put back, {left} pixels differ", "");
                assert_eq!(get(w, what), was);
            }
        }
    });
}

#[test]
fn a_look_goes_on_and_comes_off() {
    private(|| {
        let mut other = Other::new();
        let [plain, own_frame, dialog, popup, tool, stuck] = KINDS.map(|k| other.open(k));
        let own = Own::plain();
        // One that had chosen its own corners and dark title bar.
        set(plain, CORNERS, 1);
        set(plain, DARK, 1);
        let state = |w| [DARK, CORNERS, BACKDROP].map(|a| get(w, a));
        let before = [plain, own_frame, dialog, popup, tool, stuck, own.w].map(state);
        let mut e = engine_with(&[]);
        let t = Instant::now();
        e.style.dress(full());
        ALL.set(true);
        e.sync(plain);
        println!("dressed in {:?}", t.elapsed());
        assert!(t.elapsed() < Duration::from_millis(900), "a stuck program holds nothing up");
        for w in [plain, own_frame, dialog, stuck, own.w] {
            assert_eq!(state(w), [Some(1), Some(3), Some(2)]);
        }
        assert_eq!((state(popup), state(tool)), (before[3], before[4]), "no frame, or a tool: left alone");
        assert!(e.border.as_ref().unwrap().strips.iter().all(|s| shown(s.0) && below(plain, s.0)));
        assert_eq!(e.style.lines.keys().copied().collect::<HashSet<_>>(), HashSet::from([own_frame, dialog, stuck, own.w]));
        for (w, b) in &e.style.lines {
            b.strips.iter().for_each(harmless);
            assert!(shown(b.strips[0].0) && below(*w, b.strips[0].0));
        }
        assert_eq!(read_saved::<List>(&e.style.file).unwrap().windows.len(), 5, "written down");

        // Part of it off again: only that goes back.
        e.style.dress(Dress { corners: None, ..full() });
        ALL.set(true);
        e.sync(plain);
        assert_eq!((state(plain), state(dialog)), ([Some(1), Some(1), Some(2)], [Some(1), Some(0), Some(2)]));

        // This very program is one to leave alone, and the windows are all its.
        let exe = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().to_lowercase();
        assert!(programs().is_empty() || programs() == [exe.clone()]);
        e.style.dress(Dress { skip: vec![exe], ..full() });
        ALL.set(true);
        e.sync(plain);
        assert_eq!([plain, own_frame, dialog, popup, tool, stuck, own.w].map(state), before);
        assert!(e.style.lines.is_empty() && !e.border.as_ref().is_some_and(|b| shown(b.strips[0].0)));
        assert!(!e.style.file.exists());

        e.style.dress(full());
        ALL.set(true);
        e.sync(own.w);
        assert_ne!(state(plain), before[0]);
        e.undo_all();
        assert_eq!([plain, own_frame, dialog, popup, tool, stuck, own.w].map(state), before, "as Windows had them");
        assert!(!e.style.file.exists() && e.border.is_none() && e.hooks.is_empty() && e.timer == 0);
    });
}

#[test]
fn outlines_keep_up_with_windows() {
    private(|| {
        let mut other = Other::new();
        let (a, b) = (other.open("plain"), other.open("own-frame"));
        let mut e = engine_with(&[]);
        let want = Dress { active: full().active, others: full().others, ..Dress::default() };
        e.style.dress(Dress { active: Edge { line: Paint::Windows, ..want.active }, others: Edge { line: Paint::Windows, ..want.others }, ..want });
        e.sync(a);
        assert!(e.style.worn.is_empty() && !e.style.file.exists(), "outlines alone change no window");
        let left = |e: &Engine, w: Win| bounds(e.style.lines[&w].strips[0].0).unwrap().0;
        let from = left(&e, b);
        place(b, None, bounds(b).map(|r| (r.0 + 40, r.1 + 10, r.2 + 90, r.3 + 10))).unwrap();
        pump(500, || e.sync(a));
        assert_eq!(left(&e, b), from + 40, "moves with its window");

        // Coming to the front and going back.
        e.sync(b);
        assert!(!e.style.lines.contains_key(&b) && e.style.lines.contains_key(&a));
        assert!(below(b, e.border.as_ref().unwrap().strips[0].0));
        e.sync(a);

        // A new window is noticed, and so is one that closes.
        let c = other.open("dialog");
        pump(500, || e.sync(a));
        assert!(shown(e.style.lines[&c].strips[0].0));
        let strip = e.style.lines[&c].strips[0].0;
        unsafe { ShowWindowAsync(b as HWND, SW_MAXIMIZE) };
        pump(700, || e.sync(a));
        assert!(maximised(b) && !shown(e.style.lines[&b].strips[0].0), "not when maximised");
        unsafe { ShowWindowAsync(b as HWND, SW_SHOWMINNOACTIVE) };
        pump(700, || e.sync(a));
        assert!(minimised(b) && e.style.lines.get(&b).is_none_or(|l| !shown(l.strips[0].0)));
        unsafe { ShowWindowAsync(b as HWND, SW_SHOWNOACTIVATE) };
        pump(700, || e.sync(a));
        assert!(!minimised(b) && e.style.lines.get(&b).is_some_and(|l| shown(l.strips[0].0) != maximised(b)));

        // With nothing moving, one round must not lead to the next.
        let mut rounds = 0;
        pump(600, || {
            rounds += 1;
            e.sync(a)
        });
        assert!(rounds <= 2, "{rounds} rounds while nothing moved");

        // A full-screen program in front hides every outline.
        let game = Own::new(WS_EX_LAYERED | WS_EX_TRANSPARENT, WS_POPUP, monitors()[0].1, true);
        ALL.set(true);
        e.sync(game.w);
        assert!(e.style.lines.values().flat_map(|b| &b.strips).all(|s| !shown(s.0)));
        drop(game);
        assert_eq!(other.open("close"), 0);
        pump(500, || e.sync(0));
        assert!(!alive(strip) && !e.style.lines.contains_key(&a) && !e.style.lines.contains_key(&c));
        e.undo_all();
        assert!(e.style.lines.is_empty() && e.hooks.is_empty());
    });
}

#[test]
fn the_look_and_the_border_tool_share_one_border() {
    private(|| {
        let own = Own::plain();
        let mut e = engine_with(&["border"]);
        e.sync(own.w);
        let line = |e: &Engine| e.border.as_ref().unwrap().drawn.unwrap().3;
        let tools = line(&e);
        assert_eq!((tools.width, tools.glow, tools.radius), (3, 14, 8.0));
        e.style.dress(Dress { corners: Some(1), ..full() });
        ALL.set(true);
        e.sync(own.w);
        assert_eq!((line(&e).width, line(&e).glow, line(&e).radius, line(&e).from), (3, 6, 0.0, [255, 0, 0]), "square like the window");
        assert!(!e.style.lines.contains_key(&own.w), "and only one");
        e.style.dress(Dress::default());
        e.sync(own.w);
        assert_eq!(line(&e), tools, "the tool's again");
        e.undo_all();
    });
}

/// A window that becomes a full-screen game gets its own frame back while it is one.
#[test]
fn a_window_that_goes_full_screen_is_let_go() {
    private(|| {
        let own = Own::new(0, WS_POPUP | WS_THICKFRAME, (300, 300, 700, 600), true);
        let mut e = engine_with(&[]);
        e.dress(full());
        assert_eq!(get(own.w, CORNERS), Some(3));
        let was = bounds(own.w).unwrap();
        place(own.w, None, Some(monitors()[0].1)).unwrap();
        assert!(soon(|| is_game(own.w)));
        ALL.set(true);
        e.sync(0);
        assert_eq!((get(own.w, CORNERS), e.style.worn.len()), (Some(0), 0));
        place(own.w, None, Some(was)).unwrap();
        assert!(soon(|| !is_game(own.w)));
        ALL.set(true);
        e.sync(0);
        assert_eq!(get(own.w, CORNERS), Some(3));
        e.undo_all();
    });
}

/// A cloaked window is what one on another virtual desktop is. One of a program with more
/// rights is only marked as such here: no such program is started.
#[test]
fn cloaked_windows_wait_and_elevated_ones_are_left_alone() {
    private(|| {
        let (away, elevated) = (Own::plain(), Own::plain());
        let cloak = |on: i32| unsafe { DwmSetWindowAttribute(away.w as HWND, DWMWA_CLOAK as u32, &on as *const i32 as *const _, 4) };
        assert_eq!(cloak(1), 0);
        assert!(soon(|| cloaked(away.w)));
        let mut e = engine_with(&[]);
        e.style.known.insert(elevated.w, Known { owner: owner(elevated.w), ours_to_change: false, exe: "elevated.exe".into() });
        e.dress(full());
        let seen = |e: &Engine, w: Win| (get(w, CORNERS), e.style.lines.get(&w).is_some_and(|b| shown(b.strips[0].0)));
        assert_eq!((seen(&e, away.w), seen(&e, elevated.w)), ((Some(0), false), (Some(0), false)));
        assert_eq!(cloak(0), 0);
        assert!(soon(|| !cloaked(away.w)));
        ALL.set(true);
        e.sync(0);
        assert_eq!((seen(&e, away.w), seen(&e, elevated.w)), ((Some(3), true), (Some(0), false)));
        // In front it gets no outline either.
        e.sync(elevated.w);
        assert!(!e.border.as_ref().is_some_and(|b| shown(b.strips[0].0)));
        e.undo_all();
        assert_eq!(get(away.w, CORNERS), Some(0));
    });
}

#[test]
fn a_program_that_insists_has_its_way() {
    private(|| {
        let own = Own::plain();
        let mut e = engine_with(&[]);
        e.dress(Dress { corners: Some(3), ..Dress::default() });
        for round in 1..=PATIENCE {
            set(own.w, CORNERS, 1);
            ALL.set(true);
            e.sync(0);
            assert_eq!(get(own.w, CORNERS), Some(if round < PATIENCE { 3 } else { 1 }));
        }
        ALL.set(true);
        e.sync(0);
        e.undo_all();
        assert_eq!(get(own.w, CORNERS), Some(1), "the program's own choice stays");
    });
}

#[test]
fn nothing_is_changed_that_could_not_be_put_back() {
    private(|| {
        let own = Own::plain();
        for broken in [true, false] {
            let mut e = engine_with(&[]);
            if broken {
                e.style.guard = || Err("no guard".into());
            } else {
                e.style.file = std::env::temp_dir().join("acerig-no-such-folder-\u{1}").join("x.json");
            }
            e.dress(full());
            assert_eq!((get(own.w, CORNERS), e.style.worn.len()), (Some(0), 0));
            assert!(e.style.trouble().unwrap().contains("Only the outlines"));
            assert!(e.style.lines.contains_key(&own.w));
            e.undo_all();
        }
    });
}

#[test]
fn a_list_that_makes_no_sense_is_said() {
    let folder = std::env::temp_dir().join(format!("acerig-style-lost-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("style-windows.json");
    let names = || std::fs::read_dir(&folder).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect::<Vec<_>>();
    assert_eq!(recover(&file, None), None, "no list is nothing to say");
    for broken in [&b""[..], b"{\"by\": 7, \"windows\": [{\"window\"", b"[]7"] {
        std::fs::write(&file, broken).unwrap();
        // The guard leaves it for the next Ace Rig, which says so and keeps it out of the way.
        assert!(recover(&file, Some(7)).is_some());
        assert_eq!(std::fs::read(&file).unwrap(), broken);
        assert!(recover(&file, None).unwrap().contains("Close and open"));
        assert!(!file.exists() && names().iter().all(|n| n.contains("unreadable")) && !names().is_empty());
        assert_eq!(recover(&file, None), None, "said once");
    }
    write_saved(&file, &List { by: 7, windows: Vec::new() }).unwrap();
    assert_eq!((recover(&file, Some(8)), file.exists()), (None, true));
    assert_eq!((recover(&file, Some(7)), file.exists()), (None, false));
    std::fs::remove_dir_all(&folder).unwrap();
    // Said beside whatever else is wrong, and a change of the look does not take it away.
    private(|| {
        let mut e = engine_with(&[]);
        assert_eq!(e.style.trouble(), None);
        e.style.lost = Some(LOST);
        e.style.dress(Dress::default());
        assert_eq!(e.style.trouble().as_deref(), Some(LOST));
        e.style.trouble = Some("More.".into());
        assert!(e.style.trouble().unwrap().ends_with(" More."));
        e.undo_all();
    });
}

/// The page says that a look was not put on. Then it must not turn up a little later either.
#[test]
fn a_look_that_came_too_late_is_taken_back() {
    private(|| {
        let own = Own::plain();
        let (hold, held) = channel::<()>();
        // The thread is kept busy by what it does after a shortcut.
        start_with(Config::default(), muted_file(), move |_, _| {
            let _ = held.recv_timeout(Duration::from_secs(5));
        });
        let thread = LINK.lock().unwrap().as_ref().unwrap().thread;
        assert!(unsafe { PostThreadMessageW(thread, WM_HOTKEY, 1, 0) } != 0);
        let want = Dress { corners: Some(3), ..Dress::default() };
        let answer = change_over(Duration::from_millis(200), want.clone(), Dress::default(), Work::Dress);
        assert!(answer.unwrap_err().contains("too long"));
        hold.send(()).unwrap();
        // Behind both looks in the queue.
        assert!(run("pin").is_err());
        assert_eq!(get(own.w, CORNERS), Some(0));
        // In time it goes on, and stopping takes it off.
        super::super::dress(want, Dress::default()).unwrap();
        assert_eq!(get(own.w, CORNERS), Some(3));
        super::super::stop();
        assert_eq!(get(own.w, CORNERS), Some(0));
    });
}

/// The real thing end to end: another program's windows, an Ace Rig that is killed, and the
/// guard, which is waiting for that before it happens.
#[test]
fn a_crash_leaves_windows_as_they_were() {
    private(|| {
        let mut other = Other::new();
        let (a, b) = (other.open("plain"), other.open("own-frame"));
        set(a, CORNERS, 1);
        std::thread::sleep(Duration::from_millis(400));
        let before = picture(a);
        let file = std::env::temp_dir().join(format!("acerig-style-crash-{}.json", std::process::id()));
        let mut c = again("style::live::be_an_ace_rig_that_crashes");
        c.env("ACE_RIG_TEST_LIST", &file);
        let mut rig = Other::run(c);
        assert_eq!(rig.number(), 2);
        assert_eq!((get(a, CORNERS), get(b, DARK)), (Some(3), Some(1)));
        let (pid, list) = (rig.child.id(), file.clone());
        let waiting = std::thread::spawn(move || {
            join_desktop();
            guard(pid, &list)
        });
        std::thread::sleep(Duration::from_millis(400));
        assert!(!waiting.is_finished() && get(a, CORNERS) == Some(3), "the guard waits");
        drop(rig);
        waiting.join().unwrap();
        assert_eq!([a, b].map(|w| [DARK, CORNERS, BACKDROP].map(|x| get(w, x))), [[Some(0), Some(1), Some(0)], [Some(0); 3]]);
        assert!(!file.exists());
        std::thread::sleep(Duration::from_millis(600));
        println!("{} pixels differ from before", compare(&before, &picture(a), 0).0);

        // A list of a later Ace Rig is not the guard's business, but it is the next one's.
        let mut e = engine_with(&[]);
        e.style.file = file.clone();
        e.dress(full());
        guard(1, &file);
        assert!(file.exists() && get(a, CORNERS) == Some(3));
        e.style.worn.clear();
        recover(&file, None);
        assert_eq!((get(a, CORNERS), file.exists()), (Some(1), false));
        e.undo_all();
    });
}

/// What it costs when nothing happens. Prints; run it by name with --nocapture.
#[test]
#[ignore]
fn the_cost_at_rest() {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetThreadTimes, OpenThread, THREAD_QUERY_LIMITED_INFORMATION};
    private(|| {
        let mut other = Other::new();
        for i in 0..20 {
            other.open(if i % 2 == 0 { "plain" } else { "own-frame" });
        }
        let spent = |t: u32| unsafe {
            let h = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, t);
            let (mut a, mut b, mut k, mut u): (FILETIME, FILETIME, FILETIME, FILETIME) = std::mem::zeroed();
            assert!(GetThreadTimes(h, &mut a, &mut b, &mut k, &mut u) != 0);
            CloseHandle(h);
            (k.dwLowDateTime as u64 + u.dwLowDateTime as u64) as f64 / 10_000.0
        };
        start_with(Config::default(), muted_file(), |_, _| {});
        let thread = LINK.lock().unwrap().as_ref().unwrap().thread;
        for (name, d) in [("off", Dress::default()), ("frames only", Dress { active: Edge::default(), others: Edge::default(), ..full() }), ("frames and outlines", full())] {
            super::super::dress(d, Dress::default()).unwrap();
            std::thread::sleep(Duration::from_secs(2));
            let from = spent(thread);
            std::thread::sleep(Duration::from_secs(20));
            println!("{name}: {:.1} ms of processor time in 20 s", spent(thread) - from);
        }
        super::super::stop();
        let mut e = engine_with(&[]);
        e.dress(full());
        let t = Instant::now();
        for _ in 0..100 {
            ALL.set(true);
            e.sync(0);
        }
        println!("one look at all {} windows: {:?}", windows().len(), t.elapsed() / 100);
        let w = *e.style.lines.keys().next().unwrap();
        let f = frame(w).unwrap();
        let mut b = Border::new().unwrap();
        let t = Instant::now();
        for i in 0..20 {
            b.show(w, (0, 0, 1800 + i, 1200), e.style.line_of(w, full().active, [0; 3]).unwrap());
        }
        println!("drawing an outline for 1800 x 1200 anew: {:?} ({f:?})", t.elapsed() / 20);
        e.undo_all();
    });
}