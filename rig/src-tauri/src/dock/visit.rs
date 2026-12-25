//! A visit to Windows' own tray. Some things only Windows' taskbar can do for a tray icon: its
//! menu, double and middle clicks, and anything on a hidden icon. For those the tucked-away
//! taskbar comes out for as long as it is needed, and goes away again by itself.
//!
//! What is promised, as this is used many times a day:
//! - It comes out at once, on the edge where Windows has it, over the windows. No window moves
//!   and no strip is taken: the work area is held as it is the whole time.
//! - Whatever of the dock lies in the same place slides away first, and comes back after.
//! - The pointer ends up on the icon, unless the user has already moved it.
//! - It stays while the pointer is on it or on what it opened, and while a menu is open, also one
//!   the program draws itself. Then it goes, without a click anywhere else.

use crate::taskbar::{distance, Rect};

/// How long it waits for the user to do something with it.
const GRACE_MS: u64 = 4_000;
/// Between a click and the menu it opens, or from the taskbar to a flyout, nothing holds it.
const LINGER_MS: u64 = 700;
/// A menu that is stuck does not keep it out for ever.
const LONGEST_MS: u64 = 5 * 60_000;
/// Less than this and the icon is close enough: the pointer stays where the user has it.
const CLOSE: i32 = 60;

#[derive(Clone, Copy, Debug, Default)]
pub struct Around {
    /// The pointer is on the taskbar, or on a flyout or menu of it.
    pub pointer: bool,
    /// The app in front has a menu open.
    pub menu: bool,
    /// Something that came to the front since the visit began lies beside the taskbar: Windows'
    /// flyouts, and programs that draw their own menu.
    pub popup: bool,
    pub full_screen: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Visit {
    began: u64,
    until: u64,
}

impl Visit {
    pub fn begin(now: u64) -> Visit {
        Visit { began: now, until: now + GRACE_MS }
    }

    /// Whether the taskbar stays out. Once it says no, the visit is over.
    pub fn step(&mut self, now: u64, a: Around) -> bool {
        if a.full_screen || now >= self.began + LONGEST_MS {
            return false;
        }
        if a.pointer || a.menu || a.popup {
            self.until = now + LINGER_MS;
        }
        now < self.until
    }
}

/// Where to put the pointer: on the icon, or None to leave it. `icon` is what the tray source
/// said, `bar` where the taskbar stands, `was` and `is` the pointer at the click and now.
pub fn pointer_to(icon: Option<Rect>, bar: Rect, was: (i32, i32), is: (i32, i32), button_down: bool) -> Option<(i32, i32)> {
    const MOVED: i32 = 12;
    if button_down || (was.0 - is.0).abs().max((was.1 - is.1).abs()) > MOVED {
        return None;
    }
    let icon = icon?;
    if distance(is, icon) <= CLOSE {
        return None;
    }
    let to = ((icon.0 + icon.2) / 2, (icon.1 + icon.3) / 2);
    // An answer from before the taskbar moved is worth nothing.
    (distance(to, bar) == 0).then_some(to)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Around = Around { pointer: false, menu: false, popup: false, full_screen: false };

    /// The time it goes, when `around` says what happens at each moment.
    fn goes_at(around: impl Fn(u64) -> Around) -> u64 {
        let mut v = Visit::begin(0);
        (0..).step_by(10).find(|t| !v.step(*t, around(*t))).unwrap()
    }

    #[test]
    fn it_waits_for_the_user_and_then_goes() {
        assert_eq!(goes_at(|_| NONE), GRACE_MS);
        // The pointer comes, a click opens a menu a little later, and something is chosen.
        let end = goes_at(|t| match t {
            500..=1500 => Around { pointer: true, ..NONE },
            1900..=9000 => Around { menu: true, ..NONE },
            _ => NONE,
        });
        assert_eq!(end, 9000 + LINGER_MS);
        // The same for a flyout, however long it is used.
        assert_eq!(goes_at(|t| Around { popup: t <= 60_000, ..NONE }), 60_000 + LINGER_MS);
    }

    #[test]
    fn it_goes_soon_after_the_pointer_leaves() {
        assert_eq!(goes_at(|t| Around { pointer: t <= 1000, ..NONE }), 1000 + LINGER_MS);
    }

    #[test]
    fn a_game_or_a_stuck_menu_ends_it() {
        assert_eq!(goes_at(|t| Around { full_screen: t >= 200, pointer: true, ..NONE }), 200);
        assert_eq!(goes_at(|_| Around { menu: true, ..NONE }), LONGEST_MS);
    }

    #[test]
    fn the_pointer_is_brought_to_the_icon_only_when_that_helps() {
        let (bar, icon) = ((2512, 0, 2560, 1440), (2520, 1000, 2552, 1032));
        let click = (1300, 1400);
        assert_eq!(pointer_to(Some(icon), bar, click, click, false), Some((2536, 1016)));
        // It has moved on, a button is held, or it is near already.
        assert_eq!(pointer_to(Some(icon), bar, click, (1350, 1400), false), None);
        assert_eq!(pointer_to(Some(icon), bar, click, click, true), None);
        assert_eq!(pointer_to(Some(icon), bar, (2500, 1050), (2500, 1050), false), None);
        // Nothing is known, or what is known is old.
        assert_eq!(pointer_to(None, bar, click, click, false), None);
        assert_eq!(pointer_to(Some((100, 100, 130, 130)), bar, click, click, false), None);
    }
}
