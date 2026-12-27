//! Which windows count as in front. While a dialog opens, Windows has for a moment nothing in
//! front, or something that is not to be seen yet. Whatever is drawn around the window in front
//! stays as it is through that, and so it does while a menu, Start or the taskbar is in use.

use super::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;

/// How long nothing proper may be in front before that is taken as meant.
pub const GRACE: Duration = Duration::from_millis(300);
/// How long the shade takes to come or go, in milliseconds.
const FADE: f32 = 140.0;
/// How often to step a fade, and how often to look again during the grace.
pub const STEP: u32 = 15;
pub const LOOK: u32 = 40;

/// Menus, tooltips and drop-downs. None of them is a change of window.
const FLIMSY: [&str; 6] = ["#32768", "tooltips_class32", "ComboLBox", "SysShadow", "Xaml_WindowedPopupClass", "TaskListThumbnailWnd"];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// This window is in use.
    Window(Win),
    /// Start, the taskbar, a menu, our own pop-up or dock: over the window in use, not instead.
    Over,
    /// Nothing yet, or a window that is not to be seen yet.
    Passing,
    Desktop,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shades {
    /// Just below this window.
    Under(Win),
    /// Left where they are.
    Stay,
    /// Fading out.
    Gone,
    /// Away at once: a game or a presentation has the screen.
    Cleared,
}

pub struct Seen {
    /// The window to treat as the one in front, or 0.
    pub front: Win,
    pub shades: Shades,
}

pub struct Calm {
    /// The window in use and the ones it belongs to, the nearest first, each with its thread.
    lit: Vec<(Win, (u32, u32))>,
    on: bool,
    until: Option<Instant>,
    /// Pickers without an owner, each with the window that was in use when it came.
    kin: Vec<(Win, Win)>,
    asked: Win,
    /// Whether Windows' own animations are on.
    pub animated: fn() -> bool,
}

fn animated() -> bool {
    let mut on = 1i32;
    unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&mut on as *mut i32).cast(), 0) };
    on != 0
}

fn owned_by(w: Win) -> Win {
    unsafe { GetWindow(w as HWND, GW_OWNER) as Win }
}

/// The windows a window belongs to that can be seen, whichever program they are of. Some
/// programs have a hidden one in between.
fn owners(w: Win) -> Vec<Win> {
    let (mut all, mut at) = (Vec::new(), owned_by(w));
    for _ in 0..16 {
        if at == 0 || at == w || all.contains(&at) {
            break;
        }
        if is_app(at) && shown(at) && !flimsy(at) {
            all.push(at);
        }
        at = owned_by(at);
    }
    all
}

fn flimsy(w: Win) -> bool {
    let ((st, ex), c) = (style(w), class(w));
    ex & WS_EX_TOOLWINDOW != 0 || FLIMSY.contains(&c.as_str()) || c.ends_with("DropDown") || (st & (WS_CAPTION | WS_THICKFRAME) == 0 && owned_by(w) != 0)
}

/// Ace Rig's pop-up: always on top and of a fixed size, unlike its main window.
fn our_popup(w: Win) -> bool {
    owner(w).0 == unsafe { GetCurrentProcessId() } && on_top(w) && style(w).0 & WS_THICKFRAME == 0
}

fn kind(w: Win) -> Kind {
    if w == 0 || !alive(w) {
        return Kind::Passing;
    }
    if matches!(class(w).as_str(), "Progman" | "WorkerW") {
        return Kind::Desktop;
    }
    if !shown(w) || !bounds(w).is_some_and(|r| r.2 > r.0 && r.3 > r.1) {
        return Kind::Passing;
    }
    if !is_app(w) || our_popup(w) {
        return Kind::Over;
    }
    if flimsy(w) {
        return owners(w).first().map_or(Kind::Over, |o| Kind::Window(*o));
    }
    Kind::Window(w)
}

/// The file picker of apps from the Store runs in a program of its own.
fn is_picker(exe: &str) -> bool {
    exe.rsplit('\\').next().is_some_and(|n| n.eq_ignore_ascii_case("PickerHost.exe"))
}

/// Whether it takes no input, as when a dialog of its own is open or on the way.
fn waits(w: Win) -> bool {
    let enabled = unsafe { IsWindowEnabled(w as HWND) };
    enabled == 0
}

/// Whether a window without an owner came for the one that was in use before it.
fn came_for(w: Win, before: Win) -> bool {
    (waits(before) && class(w) == "#32770") || sound::app(w).is_some_and(|e| is_picker(&e))
}

/// Where a fade is after some more milliseconds.
fn toward(level: f32, goal: f32, ms: f32) -> f32 {
    let step = ms / FADE;
    if level < goal {
        (level + step).min(goal)
    } else {
        (level - step).max(goal)
    }
}

impl Calm {
    pub fn new() -> Calm {
        Calm { lit: Vec::new(), on: false, until: None, kin: Vec::new(), asked: 0, animated }
    }

    pub fn forget(&mut self) {
        self.lit.clear();
        (self.on, self.until) = (false, None);
    }

    /// Whether to look again before anything else happens.
    pub fn pending(&self) -> bool {
        self.until.is_some()
    }

    /// `quiet` is for a game or presentation, `family` for keeping owners lit.
    pub fn see(&mut self, front: Win, quiet: bool, family: bool, now: Instant) -> Seen {
        if quiet {
            self.forget();
            return Seen { front, shades: Shades::Cleared };
        }
        // Once a dialog has closed, the window it belonged to is next.
        self.lit.retain(|(w, who)| owner(*w) == *who && shown(*w));
        let kind = kind(front);
        if let Kind::Window(w) = kind {
            self.lit = self.family(w).into_iter().map(|w| (w, owner(w))).collect();
            (self.on, self.until) = (true, None);
            return self.light(family);
        }
        if !self.on {
            return Seen { front: 0, shades: Shades::Gone };
        }
        let first = self.lit.first().map(|l| l.0);
        let holds = first.is_some_and(|w| match kind {
            Kind::Over => true,
            // It takes no input, so its dialog is on the way, however slow.
            Kind::Passing => waits(w),
            _ => false,
        });
        if holds {
            self.until = None;
            return self.light(family);
        }
        if now < *self.until.get_or_insert(now + GRACE) {
            return if first.is_some() { self.light(family) } else { Seen { front: 0, shades: Shades::Stay } };
        }
        self.forget();
        Seen { front: 0, shades: Shades::Gone }
    }

    fn light(&self, family: bool) -> Seen {
        let front = self.lit[0].0;
        Seen { front, shades: Shades::Under(if family { self.lowest() } else { front }) }
    }

    /// The furthest owner with no other program's window in between, which would be lit too.
    fn lowest(&self) -> Win {
        let all: Vec<Win> = self.lit.iter().map(|l| l.0).collect();
        let mut low = all[0];
        if all.len() == 1 {
            return low;
        }
        let order = windows();
        let at = |w: Win| order.iter().position(|x| *x == w);
        let stranger = |w: &Win| is_app(*w) && shown(*w) && !on_top(*w) && style(*w).1 & (WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT) == 0 && !all.contains(w) && !owners(*w).iter().any(|o| all.contains(o));
        for next in &all[1..] {
            let (Some(a), Some(b)) = (at(low), at(*next)) else { break };
            if b > a {
                if order[a + 1..b].iter().any(stranger) {
                    break;
                }
                low = *next;
            }
        }
        low
    }

    fn family(&mut self, w: Win) -> Vec<Win> {
        let mut all = vec![w];
        all.extend(owners(w));
        let root = all[all.len() - 1];
        self.kin.retain(|k| alive(k.0) && alive(k.1));
        // Asked once, when it comes: later another window may have been in front of it.
        if self.asked != root {
            self.asked = root;
            let before = self.lit.iter().map(|l| l.0).find(|b| !all.contains(b));
            if let Some(b) = before.filter(|b| !self.kin.iter().any(|k| k.0 == root) && came_for(root, *b)) {
                self.kin.push((root, b));
            }
        }
        if let Some((_, b)) = self.kin.iter().find(|k| k.0 == root && shown(k.1)).copied() {
            for w in std::iter::once(b).chain(owners(b)) {
                if !all.contains(&w) {
                    all.push(w);
                }
            }
        }
        all
    }
}

#[derive(Debug, PartialEq)]
pub enum Set {
    There,
    /// The window it goes under has just closed. The next look has another.
    Later,
    /// Windows does not have it there. Left where it was, it could lie over the window in use.
    Refused,
}

/// Puts a shade down. Once more before it gives up, as going without it shows.
pub fn set_down(mut put: impl FnMut() -> bool, gone: impl Fn() -> bool) -> Set {
    for _ in 0..2 {
        if put() {
            return Set::There;
        }
        if gone() {
            return Set::Later;
        }
    }
    Set::Refused
}

/// The dark over one screen.
pub struct Shade {
    pub over: Overlay,
    level: f32,
    goal: f32,
    at: Instant,
}

impl Shade {
    pub fn new(now: Instant) -> Result<Shade, String> {
        Ok(Shade { over: Overlay::new()?, level: 0.0, goal: 0.0, at: now })
    }

    pub fn aim(&mut self, goal: f32, now: Instant) {
        if goal != self.goal {
            (self.goal, self.at) = (goal, now);
        }
    }

    pub fn clear(&mut self) {
        self.over.hide();
        (self.level, self.goal) = (0.0, 0.0);
    }

    /// Goes on with the fade, or straight to its end if there is to be none. Answers whether
    /// there is more to come. `full` is how solid it is at the end.
    pub fn step(&mut self, now: Instant, fade: bool, full: u8) -> bool {
        let ms = now.saturating_duration_since(self.at).as_secs_f32() * 1000.0;
        self.level = if fade { toward(self.level, self.goal, ms) } else { self.goal };
        self.at = now;
        let alpha = (self.level * full as f32).round() as u8;
        if !matches!(fade_now(self.over.0), Ok(Some((_, a, LWA_ALPHA))) if a == alpha) {
            unsafe { SetLayeredWindowAttributes(self.over.0 as HWND, 0, alpha, LWA_ALPHA) };
        }
        if self.level == 0.0 && self.goal == 0.0 {
            self.over.hide();
        }
        self.level != self.goal
    }
}

#[cfg(test)]
#[test]
fn a_shade_that_is_refused_is_tried_once_more_then_taken_away() {
    let tries = std::cell::Cell::new(0);
    let on = |n: u32| {
        tries.set(0);
        let tries = &tries;
        move || {
            tries.set(tries.get() + 1);
            tries.get() == n
        }
    };
    assert_eq!((set_down(on(1), || false), tries.get()), (Set::There, 1));
    assert_eq!((set_down(on(2), || false), tries.get()), (Set::There, 2));
    assert_eq!((set_down(on(9), || false), tries.get()), (Set::Refused, 2));
    assert_eq!((set_down(on(9), || true), tries.get()), (Set::Later, 1));
}

#[cfg(test)]
#[path = "windows_tools_calm_live.rs"]
mod live;