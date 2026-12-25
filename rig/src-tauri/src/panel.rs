//! How the tray panel looks and how large it is. It dresses as a part of the taskbar. All the
//! values are worked out in `look`, so that a Style page has one place to change; ui/look.js
//! turns them into colours that can be read.

use crate::hook::{Look, Shape};
use crate::taskbar::{Edge, Rect};
use crate::{taskbar_look, AppState, TaskbarLook};
use serde::Serialize;
use tauri::{AppHandle, Manager, WebviewWindow};

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct PanelLook {
    /// False: the panel keeps Ace Rig's own theme.
    pub matched: bool,
    pub light: bool,
    /// The panel's colour as #rrggbb. Empty when it is not matched.
    pub colour: String,
    /// The colour is the accent, so the keys and marks take theirs from it.
    pub accent: bool,
    /// The colour chosen for Ace Rig's keys and marks as #rrggbb. Empty for its own.
    pub own: String,
    /// How solid the background is, in percent, as the taskbar has it. The page makes it more
    /// solid where text would be hard to read.
    pub solid: u32,
    /// What is behind it is blurred by Windows.
    pub blur: bool,
    /// Corner radius, in pixels at 100% scaling.
    pub radius: u32,
    /// Strength of the outline, in percent of the text colour.
    pub outline: u32,
    pub dock: bool,
}

/// Windows rounds its own flyouts by this much, and can blur only within it.
const WINDOWS_RADIUS: u32 = 8;

/// `ours` is Ace Rig's own look of the taskbar, while that is in force.
pub fn look(matched: bool, bar: &TaskbarLook, ours: Option<&Look>) -> PanelLook {
    let dock = ours.is_some_and(|l| l.shape == Shape::Dock);
    let radius = ours.filter(|_| dock).map_or(WINDOWS_RADIUS, |l| l.radius.min(28));
    if !matched {
        return PanelLook { matched, light: bar.light, colour: String::new(), accent: false, own: String::new(), solid: 100, blur: false, radius: WINDOWS_RADIUS, outline: 14, dock: false };
    }
    let solid = match ours.and_then(|l| l.opacity) {
        Some(o) => o,
        None if bar.transparent => 78,
        None => 100,
    };
    PanelLook {
        matched,
        light: bar.accent.is_none() && bar.light,
        colour: bar.accent.clone().unwrap_or_else(|| if bar.light { "#f3f3f3" } else { "#1c1c1c" }.into()),
        accent: bar.accent.is_some(),
        own: String::new(),
        solid,
        blur: bar.transparent && solid < 100 && radius == WINDOWS_RADIUS,
        radius,
        outline: if dock { 22 } else { 14 },
        dock,
    }
}

pub fn current(app: &AppHandle) -> PanelLook {
    let (matched, bar, own) = {
        let s = app.state::<AppState>().settings.lock().unwrap().clone();
        (s.match_taskbar, s.taskbar, s.accent)
    };
    // `config` leaves the look out while the taskbar hides, as Explorer does.
    let ours = bar.hook.then(|| bar.config(Edge::Bottom).look);
    let own = crate::colours::own_accent(&own).map_or(String::new(), |c| crate::colour::Colour::rgb(c).write());
    PanelLook { own, ..look(matched, &taskbar_look(), ours.as_ref()) }
}

/// Gives the window the corners and the blur. Asked for often, so it only acts on a change.
#[cfg(windows)]
pub fn dress(w: &WebviewWindow, look: &PanelLook) -> Result<(), String> {
    use std::sync::Mutex;
    use windows_sys::Win32::Graphics::Dwm::*;
    static LAST: Mutex<Option<(PanelLook, bool)>> = Mutex::new(None);
    const NO_BLUR: &str = "this Windows cannot blur behind it";
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, ok)) = last.as_ref().filter(|(l, _)| l == look) {
        return if *ok { Ok(()) } else { Err(NO_BLUR.into()) };
    }
    let h = w.hwnd().map_err(|e| e.to_string())?.0 as *mut std::ffi::c_void;
    let set = |what: i32, value: i32| unsafe { DwmSetWindowAttribute(h, what as u32, &value as *const i32 as *const _, 4) } >= 0;
    let own = look.radius != WINDOWS_RADIUS;
    set(DWMWA_WINDOW_CORNER_PREFERENCE, if own { DWMWCP_DONOTROUND } else { DWMWCP_ROUND });
    set(DWMWA_USE_IMMERSIVE_DARK_MODE as i32, !look.light as i32);
    let blurred = set(DWMWA_SYSTEMBACKDROP_TYPE, if look.blur { DWMSBT_TRANSIENTWINDOW } else { DWMSBT_NONE });
    // Windows draws its shadow around the whole rectangle, which shows at rounder corners.
    let _ = w.set_shadow(!own);
    let ok = blurred || !look.blur;
    *last = Some((look.clone(), ok));
    if ok {
        Ok(())
    } else {
        Err(NO_BLUR.into())
    }
}

#[cfg(not(windows))]
pub fn dress(_w: &WebviewWindow, _look: &PanelLook) -> Result<(), String> {
    Err("only on Windows".into())
}

// ---------- size ----------

const MARGIN: i32 = 8;

/// The size a view of the panel would like, at 100% scaling.
fn wanted(mode: &str) -> (i32, i32) {
    match mode {
        "game" => (340, 400),
        "cpu" | "mem" => (340, 440),
        "taskbar" => (380, 350),
        // What a 1080 high screen has room for at 150%, or nearly.
        _ => (380, 680),
    }
}

/// The part of the screen the panel may use: the work area, less a taskbar that hides, which
/// comes back while the panel is open.
pub fn room(work: Rect, screen: Rect, bar: Option<(Edge, i32)>) -> Rect {
    let mut r = work;
    match bar {
        Some((Edge::Left, t)) => r.0 = r.0.max(screen.0 + t),
        Some((Edge::Right, t)) => r.2 = r.2.min(screen.2 - t),
        Some((Edge::Top, t)) => r.1 = r.1.max(screen.1 + t),
        Some((Edge::Bottom, t)) => r.3 = r.3.min(screen.3 - t),
        None => {}
    }
    r
}

/// The size in screen pixels, never more than there is room for. The page scrolls when it must.
pub fn size(mode: &str, room: Rect, scale: f64) -> (i32, i32) {
    let px = |v: i32| (v as f64 * scale).round() as i32;
    let (w, h) = wanted(mode);
    let fit = |want: i32, space: i32| px(want).min(space - 2 * px(MARGIN)).max(1);
    (fit(w, room.2 - room.0), fit(h, room.3 - room.1))
}

/// Where a question goes that belongs to no edge: the middle of its room.
pub fn middle(size: (i32, i32), room: Rect) -> (i32, i32) {
    inside((room.0 + (room.2 - room.0 - size.0) / 2, room.1 + (room.3 - room.1 - size.1) / 2), size, room)
}

/// Keeps the panel within its room. The top left corner wins if it does not fit.
pub fn inside(at: (i32, i32), size: (i32, i32), room: Rect) -> (i32, i32) {
    (at.0.min(room.2 - size.0).max(room.0), at.1.min(room.3 - size.1).max(room.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(light: bool, accent: Option<&str>, transparent: bool) -> TaskbarLook {
        TaskbarLook { light, accent: accent.map(Into::into), transparent }
    }

    #[test]
    fn the_game_question_fits_in_the_middle_of_any_screen() {
        for (w, h, scale) in [(1366, 768, 1.0), (1280, 720, 1.5), (1920, 1080, 2.25), (3840, 2160, 3.0)] {
            for bar in [None, Some((Edge::Left, 60)), Some((Edge::Bottom, 48)), Some((Edge::Right, 300))] {
                let screen = (-w, 0, 0, h);
                let r = room(screen, screen, bar);
                let s = size("game", r, scale);
                let p = middle(s, r);
                assert!(p.0 >= r.0 && p.1 >= r.1 && p.0 + s.0 <= r.2 && p.1 + s.1 <= r.3, "{w}x{h} {scale} {bar:?}");
                assert!(((p.0 - r.0) - (r.2 - p.0 - s.0)).abs() <= 1);
            }
        }
    }

    #[test]
    fn follows_the_taskbar() {
        let l = look(true, &bar(false, None, true), None);
        assert_eq!((l.colour.as_str(), l.solid, l.blur, l.radius, l.dock), ("#1c1c1c", 78, true, 8, false));
        let l = look(true, &bar(true, None, false), None);
        assert_eq!((l.colour.as_str(), l.light, l.solid, l.blur), ("#f3f3f3", true, 100, false));
        let l = look(true, &bar(true, Some("#7b0e0a"), true), None);
        assert_eq!((l.colour.as_str(), l.light, l.accent), ("#7b0e0a", false, true));
    }

    #[test]
    fn follows_ace_rigs_own_taskbar_look() {
        let dock = Look { shape: Shape::Dock, radius: 18, opacity: Some(55), ..Look::default() };
        let l = look(true, &bar(false, None, true), Some(&dock));
        assert_eq!((l.radius, l.solid, l.blur, l.dock, l.outline), (18, 55, false, true, 22));
        // Windows' own corner can be blurred as well.
        assert!(look(true, &bar(false, None, true), Some(&Look { radius: 8, ..dock.clone() })).blur);
        // The radius belongs to the dock only.
        assert_eq!(look(true, &bar(false, None, true), Some(&Look { shape: Shape::Bar, ..dock })).radius, 8);
    }

    #[test]
    fn keeps_the_apps_theme_when_asked() {
        let l = look(false, &bar(false, Some("#7b0e0a"), true), Some(&Look { shape: Shape::Dock, ..Look::default() }));
        assert_eq!((l.matched, l.colour.as_str(), l.solid, l.blur, l.radius), (false, "", 100, false, 8));
    }

    const EDGES: [Edge; 4] = [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom];

    #[test]
    fn fits_every_screen_scale_and_edge() {
        for (w, h) in [(1024, 600), (1366, 768), (1920, 1080), (2560, 1440), (3840, 2160)] {
            for scale in [1.0, 1.25, 1.5, 2.0, 3.0] {
                for edge in EDGES {
                    for (x, y) in [(0, 0), (-1920, 200)] {
                        let screen = (x, y, x + w, y + h);
                        let r = room(screen, screen, Some((edge, (48.0 * scale) as i32)));
                        for mode in ["menu", "cpu", "game", "taskbar"] {
                            let s = size(mode, r, scale);
                            let p = inside((x + w, y + h), s, r);
                            assert!(p.0 >= r.0 && p.1 >= r.1 && p.0 + s.0 <= r.2 && p.1 + s.1 <= r.3, "{w}x{h} {scale} {edge:?} {mode}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn as_tall_as_it_wants_where_there_is_room() {
        let screen = (0, 0, 2560, 1440);
        let r = room((0, 0, 2560, 1392), screen, Some((Edge::Bottom, 48)));
        assert_eq!(r, (0, 0, 2560, 1392));
        assert_eq!(size("menu", r, 1.0), (380, 680));
        assert_eq!(size("menu", r, 1.5), (570, 1020));
        assert_eq!(size("menu", (0, 0, 1366, 690), 1.0), (380, 674));
        // A toolbar docked elsewhere counts too.
        assert_eq!(room((0, 100, 2560, 1440), screen, Some((Edge::Left, 60))), (60, 100, 2560, 1440));
    }
}
