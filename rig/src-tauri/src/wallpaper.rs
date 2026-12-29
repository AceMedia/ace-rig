//! Putting a window behind the desktop icons, as a live wallpaper.
//!
//! Explorer keeps the desktop in a window called Progman. On current Windows 11 the icons
//! (SHELLDLL_DefView) and the picture layer (a WorkerW) are both children of Progman, so a
//! wallpaper window becomes a third child, placed just under the icons. Older builds keep
//! the icons in a separate top-level WorkerW with an empty WorkerW behind it, and the
//! wallpaper goes inside that empty one.
//!
//! Each screen gets a window of its own, filling that screen's whole rectangle. Progman spans
//! every screen, and a child is placed from Progman's own corner, which is the top left of the
//! whole desktop and seldom the main screen's.

use crate::monitors::Place;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Left, top, right and bottom on the desktop, in real pixels.
pub type Rect = (i32, i32, i32, i32);

/// What the wallpaper shows. `kind` is "none", "scene", "video" or "playlist".
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Wallpaper {
    pub kind: String,
    /// A scene name from the app's backgrounds, used when `kind` is "scene".
    pub scene: String,
    /// The full path of a video file, used when `kind` is "video".
    pub video: String,
    /// Scene names and video paths shown in turn, used when `kind` is "playlist".
    pub playlist: Vec<String>,
    /// Minutes each playlist entry stays up.
    pub rotate_mins: u32,
    /// Hold the wallpaper still on a screen while a full-screen app or game covers that screen.
    pub pause_fullscreen: bool,
    /// Hold the wallpaper still while the PC runs on battery.
    pub pause_battery: bool,
    /// The screens that show it, by the lasting ids `monitors::places` gives. Empty is every
    /// screen, also one that is plugged in later.
    pub screens: Vec<String>,
    /// How each scene is set, by scene name. A scene with nothing here is drawn its own way.
    pub tune: BTreeMap<String, Tune>,
}

/// One scene's settings. The numbers are times the scene's own: 1 is as the scene comes, and
/// nothing is the same as 1. An empty colour is the theme's own.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Tune {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed: Option<f64>,
    /// Brightness, or how strong the scene is drawn.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strength: Option<f64>,
    /// How many stars or waves.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// `#rrggbb`, or empty for the theme's accent.
    pub colour: String,
    /// `#rrggbb`, or empty for the theme's second colour.
    pub colour2: String,
}

/// The lowest and highest a scene's number goes. The page's sliders stay well inside this.
pub const TUNE_RANGE: (f64, f64) = (0.1, 4.0);
/// More scenes than the app has, so a settings file cannot grow without end.
const MOST_TUNED: usize = 32;

impl Tune {
    /// Numbers kept in range, a number that says nothing dropped, and colours that are not
    /// `#rrggbb` emptied.
    pub fn tidy(&mut self) {
        for n in [&mut self.speed, &mut self.strength, &mut self.count, &mut self.size] {
            *n = n.filter(|v| v.is_finite() && *v > 0.0).map(|v| v.clamp(TUNE_RANGE.0, TUNE_RANGE.1)).filter(|v| (*v - 1.0).abs() > 0.001);
        }
        for c in [&mut self.colour, &mut self.colour2] {
            let ok = c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit());
            *c = if ok { c.to_ascii_lowercase() } else { String::new() };
        }
    }
}

impl Default for Wallpaper {
    fn default() -> Self {
        Self { kind: "none".into(), scene: String::new(), video: String::new(), playlist: Vec::new(), rotate_mins: 10, pause_fullscreen: true, pause_battery: true, screens: Vec::new(), tune: BTreeMap::new() }
    }
}

impl Wallpaper {
    /// Scene settings checked before they are kept: each one tidied, and those that say
    /// nothing, or sit under a name no scene could have, dropped.
    pub fn tidy(&mut self) {
        self.tune.values_mut().for_each(Tune::tidy);
        let plain = |name: &str| !name.is_empty() && name.len() <= 24 && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        self.tune.retain(|name, t| plain(name) && *t != Tune::default());
        while self.tune.len() > MOST_TUNED {
            self.tune.pop_last();
        }
    }

    pub fn active(&self) -> bool {
        (self.kind == "scene" && !self.scene.is_empty()) || (self.kind == "video" && !self.video.is_empty()) || (self.kind == "playlist" && !self.playlist.is_empty())
    }

    /// The single scene or video to show `elapsed_secs` after the wallpaper started. For a
    /// playlist that is the entry whose turn it is; otherwise it is the wallpaper itself.
    pub fn showing(&self, elapsed_secs: u64) -> Wallpaper {
        if self.kind != "playlist" || self.playlist.is_empty() {
            return self.clone();
        }
        let entry = &self.playlist[playlist_index(self.playlist.len(), elapsed_secs, self.rotate_mins)];
        let video = playable(entry);
        Wallpaper {
            kind: if video { "video" } else { "scene" }.into(),
            scene: if video { String::new() } else { entry.clone() },
            video: if video { entry.clone() } else { String::new() },
            ..self.clone()
        }
    }

    /// Which screens' wallpapers hold still right now, one answer for each of `screens`. The
    /// battery rule and a gaming mode (`by_mode`) hold them all. A full-screen app holds only
    /// the screens it covers: `windows` are the rectangles of the app windows that are up.
    pub fn held(&self, screens: &[Rect], windows: &[Rect], on_battery: bool, by_mode: bool) -> Vec<bool> {
        let all = by_mode || (self.pause_battery && on_battery);
        screens.iter().map(|s| all || (self.pause_fullscreen && windows.iter().any(|w| covers(*w, *s)))).collect()
    }
}

/// The rectangle of each screen that shows the wallpaper: every screen, or the picked ones
/// that are there now. A picked screen that is away gets nothing, and no other screen stands
/// in for it. Two screens showing the same picture count once.
pub fn rooms(picked: &[String], places: &[Place]) -> Vec<Rect> {
    let mut out: Vec<Rect> = Vec::new();
    for p in places {
        let (wide, high) = (p.rect.2 - p.rect.0, p.rect.3 - p.rect.1);
        if (picked.is_empty() || picked.contains(&p.id)) && wide > 0 && high > 0 && !out.contains(&p.rect) {
            out.push(p.rect);
        }
    }
    out
}

/// Where a child window goes to fill `screen`: left, top, width and height, counted from its
/// parent's top left corner, which sits at `origin` on the desktop.
pub fn inside(screen: Rect, origin: (i32, i32)) -> (i32, i32, i32, i32) {
    (screen.0 - origin.0, screen.1 - origin.1, screen.2 - screen.0, screen.3 - screen.1)
}

/// The name of the window for the nth screen. The first keeps the plain name.
pub fn label(n: usize) -> String {
    if n == 0 {
        "wallpaper".into()
    } else {
        format!("wallpaper-{n}")
    }
}

/// Which screen a window of this name is for, or None when it is no wallpaper window.
pub fn slot(label: &str) -> Option<usize> {
    if label == "wallpaper" {
        return Some(0);
    }
    let n = label.strip_prefix("wallpaper-")?;
    n.parse().ok().filter(|i| *i > 0 && self::label(*i) == label)
}

/// Which playlist entry is up. Each stays for `rotate_mins` (at least one minute), in order,
/// starting again from the first after the last.
pub fn playlist_index(len: usize, elapsed_secs: u64, rotate_mins: u32) -> usize {
    if len == 0 {
        return 0;
    }
    ((elapsed_secs / (rotate_mins.max(1) as u64 * 60)) % len as u64) as usize
}

/// Whether a window covers the whole of a screen, wherever on the desktop that screen is.
pub fn covers(window: Rect, screen: Rect) -> bool {
    window.0 <= screen.0 && window.1 <= screen.1 && window.2 >= screen.2 && window.3 >= screen.3
}

/// Window classes that fill the screen but are the desktop itself, not an app.
pub fn desktop_class(class: &str) -> bool {
    matches!(class, "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "XamlExplorerHostIslandWindow" | "Windows.UI.Core.CoreWindow")
}

/// Whether a window with these extended styles (`WS_EX_LAYERED` 0x80000, `WS_EX_TRANSPARENT`
/// 0x20) may be see-through or let clicks pass: an overlay or a shade, which hides nothing.
pub fn see_through(ex_style: u32) -> bool {
    ex_style & (0x0008_0000 | 0x0000_0020) != 0
}

/// A video the webview can play, by its file extension.
pub fn playable(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [".mp4", ".webm", ".mkv", ".mov", ".m4v"].iter().any(|ext| lower.ends_with(ext))
}

pub use os::{app_windows, on_battery, place};

#[cfg(windows)]
mod os {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
    use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, FindWindowExW, FindWindowW, GetClassNameW, GetParent, GetWindowLongPtrW, GetWindowRect, IsIconic, IsWindowVisible, SendMessageTimeoutW, SetParent, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, GWL_STYLE, HWND_BOTTOM, SMTO_NORMAL, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, WS_CHILD, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn child(parent: HWND, after: HWND, class: &str) -> HWND {
        unsafe { FindWindowExW(parent, after, wide(class).as_ptr(), std::ptr::null()) }
    }

    /// The rectangles of the app windows that are up and hide what is behind them, on any
    /// screen: a game, a full-screen video, a maximised window. Not the desktop itself, not a
    /// minimised or cloaked window, and not an overlay that may be seen through.
    pub fn app_windows() -> Vec<super::Rect> {
        unsafe extern "system" fn each(w: HWND, out: LPARAM) -> i32 {
            if IsWindowVisible(w) == 0 || IsIconic(w) != 0 || super::see_through(GetWindowLongPtrW(w, GWL_EXSTYLE) as u32) {
                return 1;
            }
            let mut cloaked = 0u32;
            DwmGetWindowAttribute(w, DWMWA_CLOAKED as u32, (&mut cloaked as *mut u32).cast(), 4);
            let mut name = [0u16; 128];
            let n = GetClassNameW(w, name.as_mut_ptr(), name.len() as i32).max(0) as usize;
            if cloaked != 0 || super::desktop_class(&String::from_utf16_lossy(&name[..n])) {
                return 1;
            }
            let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            if GetWindowRect(w, &mut r) != 0 {
                (*(out as *mut Vec<super::Rect>)).push((r.left, r.top, r.right, r.bottom));
            }
            1
        }
        let mut all: Vec<super::Rect> = Vec::new();
        unsafe { EnumWindows(Some(each), &mut all as *mut _ as LPARAM) };
        all
    }

    /// Whether the PC is running on its battery. A desktop PC never is.
    pub fn on_battery() -> bool {
        let mut s: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
        unsafe { GetSystemPowerStatus(&mut s) != 0 && s.ACLineStatus == 0 }
    }

    /// Where a wallpaper window goes: the window to sit inside, and the one to lie under.
    fn desktop() -> Result<(HWND, HWND), String> {
        let progman = unsafe { FindWindowW(wide("Progman").as_ptr(), std::ptr::null()) };
        if progman.is_null() {
            return Err("The Windows desktop was not found.".into());
        }
        // Asks Explorer to split the desktop into layers. Harmless when it already has.
        let mut reply = 0usize;
        unsafe { SendMessageTimeoutW(progman, 0x052C, 0xD, 1, SMTO_NORMAL, 1000, &mut reply) };

        let icons = child(progman, std::ptr::null_mut(), "SHELLDLL_DefView");
        if !icons.is_null() {
            // Current layout: go inside Progman, directly under the icons.
            return Ok((progman, icons));
        }
        // Older layout: find the top-level WorkerW that holds the icons; the next WorkerW
        // after it is the empty layer meant for this.
        let mut holder: HWND = std::ptr::null_mut();
        loop {
            holder = child(std::ptr::null_mut(), holder, "WorkerW");
            if holder.is_null() || !child(holder, std::ptr::null_mut(), "SHELLDLL_DefView").is_null() {
                break;
            }
        }
        let layer = if holder.is_null() { std::ptr::null_mut() } else { child(std::ptr::null_mut(), holder, "WorkerW") };
        if layer.is_null() {
            return Err("This Windows build lays the desktop out in a way Ace Rig does not know yet.".into());
        }
        Ok((layer, HWND_BOTTOM))
    }

    /// Makes `window` fill `screen`, behind the desktop icons. The first time it is moved in
    /// behind them; after that it is only moved when it is not where it should be, so this is
    /// cheap to ask again and again as screens come, go and move.
    pub fn place(window: *mut c_void, screen: super::Rect) -> Result<(), String> {
        let window = window as HWND;
        unsafe {
            let mut parent = GetParent(window);
            let fresh = parent.is_null();
            if fresh {
                let (inside, under) = desktop()?;
                let style = GetWindowLongPtrW(window, GWL_STYLE) as u32;
                SetWindowLongPtrW(window, GWL_STYLE, ((style & !WS_POPUP) | WS_CHILD) as isize);
                let ex = GetWindowLongPtrW(window, GWL_EXSTYLE) as u32;
                SetWindowLongPtrW(window, GWL_EXSTYLE, (ex | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW) as isize);
                if SetParent(window, inside).is_null() {
                    return Err("Windows would not let the wallpaper sit behind the desktop icons.".into());
                }
                parent = inside;
                // Its place in the pile is settled once, here.
                SetWindowPos(window, under, 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE);
            }
            // A child is placed from its parent's corner, and that is the top left of the whole
            // desktop: left of and above the main screen when a screen sits there.
            let mut origin = POINT { x: 0, y: 0 };
            if ClientToScreen(parent, &mut origin) == 0 {
                return Err("Windows would not say where the desktop begins.".into());
            }
            let mut now = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            GetWindowRect(window, &mut now);
            if fresh || (now.left, now.top, now.right, now.bottom) != screen || IsWindowVisible(window) == 0 {
                let (x, y, w, h) = super::inside(screen, (origin.x, origin.y));
                SetWindowPos(window, std::ptr::null_mut(), x, y, w, h, SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW);
            }
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod os {
    pub fn place(_window: *mut std::ffi::c_void, _screen: super::Rect) -> Result<(), String> {
        Err("Live wallpapers are only available on Windows so far.".into())
    }
    pub fn app_windows() -> Vec<super::Rect> {
        Vec::new()
    }
    pub fn on_battery() -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_needs_a_kind_and_its_value() {
        assert!(!Wallpaper::default().active());
        assert!(!Wallpaper { kind: "scene".into(), ..Default::default() }.active());
        assert!(Wallpaper { kind: "scene".into(), scene: "grid".into(), ..Default::default() }.active());
        assert!(Wallpaper { kind: "video".into(), video: r"D:\v\loop.mp4".into(), ..Default::default() }.active());
        assert!(!Wallpaper { kind: "none".into(), scene: "grid".into(), ..Default::default() }.active());
    }

    #[test]
    fn playlist_takes_turns_and_wraps() {
        assert_eq!(playlist_index(3, 0, 10), 0);
        assert_eq!(playlist_index(3, 599, 10), 0);
        assert_eq!(playlist_index(3, 600, 10), 1);
        assert_eq!(playlist_index(3, 1800, 10), 0);
        assert_eq!(playlist_index(2, 61, 0), 1, "zero minutes counts as one");
        assert_eq!(playlist_index(0, 500, 5), 0);
    }

    #[test]
    fn playlist_shows_scenes_and_videos() {
        let wp = Wallpaper { kind: "playlist".into(), playlist: vec!["grid".into(), r"D:\v\loop.mp4".into()], rotate_mins: 1, ..Default::default() };
        assert!(wp.active());
        let first = wp.showing(0);
        assert_eq!((first.kind.as_str(), first.scene.as_str()), ("scene", "grid"));
        let second = wp.showing(60);
        assert_eq!((second.kind.as_str(), second.video.as_str()), ("video", r"D:\v\loop.mp4"));
        assert!(!Wallpaper { kind: "playlist".into(), ..Default::default() }.active());
        let plain = Wallpaper { kind: "scene".into(), scene: "rain".into(), ..Default::default() };
        assert_eq!(plain.showing(9999), plain);
    }

    #[test]
    fn pause_rules() {
        let (wp, screens) = (Wallpaper::default(), rooms(&[], &desk()));
        let game = [(0, 0, 2560, 1440)];
        assert_eq!(wp.held(&screens, &[], false, false), [false, false, false]);
        assert_eq!(wp.held(&screens, &game, false, false), [true, false, false], "only the screen the game is on");
        assert_eq!(wp.held(&screens, &[], true, false), [true, true, true], "the battery holds them all");
        assert_eq!(wp.held(&screens, &[], false, true), [true, true, true], "and so does a gaming mode");
        let off = Wallpaper { pause_fullscreen: false, pause_battery: false, ..Default::default() };
        assert_eq!(off.held(&screens, &game, true, false), [false, false, false]);
        assert_eq!(off.held(&screens, &game, true, true), [true, true, true], "a mode holds them whatever the rules say");
        assert!(wp.held(&[], &game, true, true).is_empty());
    }

    #[test]
    fn a_full_screen_app_holds_the_screen_it_is_on() {
        let (wp, screens) = (Wallpaper::default(), rooms(&[], &desk()));
        // A video filling the tall screen, left of and above the main one.
        assert_eq!(wp.held(&screens, &[(-2560, -900, 0, 1980)], false, false), [false, true, false]);
        // One on the low wide screen, with a small window on the main screen as well.
        assert_eq!(wp.held(&screens, &[(100, 100, 900, 700), (350, 1440, 2270, 2160)], false, false), [false, false, true]);
        // One on each of two screens, and one window stretched over two of them.
        assert_eq!(wp.held(&screens, &[(0, 0, 2560, 1440), (-2560, -900, 0, 1980)], false, false), [true, true, false]);
        assert_eq!(wp.held(&screens, &[(-2560, -900, 2560, 1980)], false, false), [true, true, false]);
        // A window that only reaches onto a screen, or is on it and smaller, holds nothing.
        assert_eq!(wp.held(&screens, &[(-1000, 0, 1560, 1440), (0, 0, 2560, 1392)], false, false), [false, false, false]);
    }

    #[test]
    fn full_screen_windows() {
        let main = (0, 0, 2560, 1440);
        assert!(covers((0, 0, 2560, 1440), main));
        assert!(covers((-8, -8, 2568, 1448), main), "a maximised borderless window overhangs");
        assert!(!covers((0, 0, 2512, 1440), main), "a maximised window stops at the taskbar");
        // The same on a screen that is not at the corner of the desktop.
        let tall = (-2560, -900, 0, 1980);
        assert!(covers((-2568, -908, 8, 1988), tall) && !covers((-2560, -900, 0, 1932), tall) && !covers(main, tall));
        assert!(desktop_class("Progman") && desktop_class("WorkerW") && !desktop_class("UnrealWindow"));
        // A click-through overlay or a shade over the whole screen hides nothing.
        assert!(see_through(0x0008_0000) && see_through(0x0000_0020 | 0x0000_0080) && !see_through(0x0000_0080 | 0x0800_0000));
    }

    fn screen(id: &str, rect: Rect, main: bool) -> Place {
        Place { id: id.into(), name: "Screen".into(), rect, work: rect, main }
    }

    /// A main screen, a tall one up and to the left of it, and a wide low one underneath.
    fn desk() -> Vec<Place> {
        vec![screen("main", (0, 0, 2560, 1440), true), screen("tall", (-2560, -900, 0, 1980), false), screen("touch", (350, 1440, 2270, 2160), false)]
    }

    #[test]
    fn every_screen_gets_its_whole_rectangle() {
        assert_eq!(rooms(&[], &desk()), [(0, 0, 2560, 1440), (-2560, -900, 0, 1980), (350, 1440, 2270, 2160)]);
        // One screen alone, and none at all.
        assert_eq!(rooms(&[], &desk()[..1]), [(0, 0, 2560, 1440)]);
        assert!(rooms(&[], &[]).is_empty());
    }

    #[test]
    fn picked_screens_only_and_nothing_stands_in() {
        let pick = |ids: &[&str]| ids.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(rooms(&pick(&["tall", "main"]), &desk()), [(0, 0, 2560, 1440), (-2560, -900, 0, 1980)], "in the order of the screens");
        // The tall one is off: the main screen does not get it instead.
        let without: Vec<Place> = desk().into_iter().filter(|p| p.id != "tall").collect();
        assert!(rooms(&pick(&["tall"]), &without).is_empty());
        // And it is back when the screen is.
        assert_eq!(rooms(&pick(&["tall"]), &desk()), [(-2560, -900, 0, 1980)]);
    }

    #[test]
    fn odd_screens_are_left_out() {
        let twice = [screen("a", (0, 0, 1920, 1080), true), screen("b", (0, 0, 1920, 1080), false), screen("flat", (1920, 0, 1920, 1080), false)];
        assert_eq!(rooms(&[], &twice), [(0, 0, 1920, 1080)]);
    }

    #[test]
    fn a_window_is_placed_from_the_corner_of_the_whole_desktop() {
        // The desktop begins at the tall screen's corner, not at the main screen's.
        let origin = (-2560, -900);
        assert_eq!(inside((0, 0, 2560, 1440), origin), (2560, 900, 2560, 1440), "the main screen is not at the corner");
        assert_eq!(inside((-2560, -900, 0, 1980), origin), (0, 0, 2560, 2880), "the tall screen is filled to its foot");
        assert_eq!(inside((350, 1440, 2270, 2160), origin), (2910, 2340, 1920, 720));
        // With nothing left of or above the main screen the two are the same.
        assert_eq!(inside((0, 0, 2560, 1440), (0, 0)), (0, 0, 2560, 1440));
        // Every window ends up exactly on its screen again, wherever the corner is.
        for origin in [(0, 0), (-2560, -900), (-1080, 0), (0, -2160)] {
            for r in rooms(&[], &desk()) {
                let (x, y, w, h) = inside(r, origin);
                assert_eq!((x + origin.0, y + origin.1, x + origin.0 + w, y + origin.1 + h), r);
            }
        }
    }

    #[test]
    fn window_names() {
        assert_eq!((label(0), label(1), label(12)), ("wallpaper".to_string(), "wallpaper-1".to_string(), "wallpaper-12".to_string()));
        for n in 0..20 {
            assert_eq!(slot(&label(n)), Some(n));
        }
        for other in ["main", "popup", "dash", "wallpaper-", "wallpaper-0", "wallpaper-01", "wallpaper-x", "wallpapers", ""] {
            assert_eq!(slot(other), None, "{other}");
        }
    }

    #[test]
    fn scene_settings_are_kept_in_range_and_empty_ones_dropped() {
        let mut wp: Wallpaper = serde_json::from_str(r##"{"kind":"scene","scene":"stars","tune":{
            "stars":{"strength":99,"count":0.01,"speed":1,"size":-2,"colour":"#FF00aa","colour2":"red"},
            "grid":{"speed":1.0,"colour":"nope"},
            "Not A Scene":{"speed":2}}}"##).unwrap();
        wp.tidy();
        let stars = &wp.tune["stars"];
        assert_eq!((stars.strength, stars.count, stars.speed, stars.size), (Some(TUNE_RANGE.1), Some(TUNE_RANGE.0), None, None));
        assert_eq!((stars.colour.as_str(), stars.colour2.as_str()), ("#ff00aa", ""));
        assert_eq!(wp.tune.len(), 1, "a scene set to nothing, and a name no scene has, are dropped");
        // What is kept reads back the same, and a playlist's turn carries the settings along.
        let back: Wallpaper = serde_json::from_str(&serde_json::to_string(&wp).unwrap()).unwrap();
        assert_eq!(back, wp);
        let list = Wallpaper { kind: "playlist".into(), playlist: vec!["stars".into()], tune: wp.tune.clone(), ..Default::default() };
        assert_eq!(list.showing(0).tune, wp.tune);
    }

    #[test]
    fn settings_from_before_have_every_scene_its_own_way() {
        let old: Wallpaper = serde_json::from_str(r#"{"kind":"scene","scene":"stars"}"#).unwrap();
        assert!(old.tune.is_empty());
        assert!(!serde_json::to_string(&Tune::default()).unwrap().contains("speed"));
    }

    #[test]
    fn settings_from_before_mean_every_screen() {
        let old: Wallpaper = serde_json::from_str(r#"{"kind":"scene","scene":"stars"}"#).unwrap();
        assert!(old.screens.is_empty() && old.active());
    }

    #[test]
    fn playable_videos() {
        assert!(playable(r"D:\v\Loop.MP4") && playable("a.webm"));
        assert!(!playable("a.exe") && !playable("a.mp4.txt") && !playable(""));
    }
}
