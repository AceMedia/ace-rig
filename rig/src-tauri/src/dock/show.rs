//! When each group of a strip is in view, and how far it has slid.
//!
//! A touched edge, the wait before showing and the time it stays use the taskbar's own `Reveal`
//! and its saved times, so the dock feels the way the hidden taskbar did.

use super::model::Show;
use crate::taskbar::{ease, overlap, HideOptions, Rect, Reveal};

/// What is going on around one group at one moment.
#[derive(Clone, Copy, Debug, Default)]
pub struct Around {
    /// The pointer is on this group's part of the screen edge.
    pub touching: bool,
    /// The pointer is on the group, or a menu, preview or drag of it is open.
    pub held: bool,
    /// A window lies over its place.
    pub covered: bool,
    /// An app fills this screen, as a game or a video does.
    pub full_screen: bool,
    /// The shortcut asked for everything, or an app wants attention.
    pub called: bool,
    /// Windows' own taskbar is out at this place, so that the user can reach a tray icon.
    pub away: bool,
}

/// A value on its way between 0 and 1 in a set time. It can turn round at any moment.
#[derive(Clone, Copy, Debug, Default)]
pub struct Ramp {
    done: f32,
    at: Option<u64>,
}

impl Ramp {
    pub fn step(&mut self, now: u64, up: bool, whole_ms: u32) -> f32 {
        let goal = if up { 1.0 } else { 0.0 };
        if self.done == goal || whole_ms == 0 {
            (self.done, self.at) = (goal, None);
            return goal;
        }
        // The first step only starts the clock: the time spent at rest does not count.
        let Some(at) = self.at.replace(now) else { return self.done };
        let by = now.saturating_sub(at) as f32 / whole_ms as f32;
        self.done = if up { (self.done + by).min(1.0) } else { (self.done - by).max(0.0) };
        if self.done == goal {
            self.at = None;
        }
        self.done
    }

    pub fn moving(&self) -> bool {
        self.at.is_some()
    }

    pub fn value(&self) -> f32 {
        self.done
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Part {
    reveal: Reveal,
    slide: Ramp,
}

/// What to do with a group at this moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Out {
    /// 0 is out of view, 1 is in its place.
    pub far: f32,
    /// Something is still changing, so look again with the next frame.
    pub moving: bool,
}

impl Part {
    pub fn step(&mut self, now: u64, show: Show, a: Around, o: HideOptions, animate: bool) -> Out {
        if a.full_screen {
            // Out of a game's way in one step. A slide would be drawn over it.
            *self = Part::default();
            return Out { far: 0.0, moving: false };
        }
        let shown = self.slide.value() > 0.0;
        let asked = self.reveal.step(now, a.touching && !a.away, ((a.held && shown) || a.called) && !a.away, shown, o);
        let want = !a.away
            && match show {
                Show::Always => true,
                Show::Cover => !a.covered || asked,
                Show::Hide => asked,
            };
        let done = self.slide.step(now, want, if animate { o.slide_ms } else { 0 });
        Out { far: ease(done), moving: self.slide.moving() }
    }

    /// It is waiting to come or to go, so it is worth looking again soon.
    pub fn waiting(&self, now: u64) -> bool {
        self.reveal.pending(now)
    }
}

/// A window as far as it matters for a dock, from the top down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Over {
    pub rect: Rect,
    /// It fills its screen without a frame.
    pub full: bool,
}

/// Whether any window lies over a place.
pub fn covered(windows: &[Over], place: Rect) -> bool {
    windows.iter().any(|w| overlap(w.rect, place) > 0)
}

/// Whether a full-screen app is what one sees on a screen. A small window on top of it, such as
/// a chat over a game, does not change that; one over most of it does.
pub fn full_screen(windows: &[Over], screen: Rect) -> bool {
    let whole = overlap(screen, screen);
    for w in windows {
        let part = overlap(w.rect, screen);
        if part > 0 && w.full && part == whole {
            return true;
        }
        if part * 2 >= whole {
            return false;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const O: HideOptions = HideOptions { reveal_ms: 40, linger_ms: 250, slide_ms: 160 };
    const NONE: Around = Around { touching: false, held: false, covered: false, full_screen: false, called: false, away: false };

    /// Runs for `ms` in steps of 5 ms and gives the last answer.
    fn run(p: &mut Part, now: &mut u64, ms: u64, show: Show, a: Around) -> Out {
        let end = *now + ms;
        let mut out = p.step(*now, show, a, O, true);
        while *now < end {
            *now += 5;
            out = p.step(*now, show, a, O, true);
        }
        out
    }

    #[test]
    fn it_comes_with_a_touch_and_goes_again() {
        let (mut p, mut now) = (Part::default(), 0);
        let touch = Around { touching: true, ..NONE };
        assert_eq!(run(&mut p, &mut now, 1000, Show::Hide, NONE).far, 0.0);
        // Brushing past the edge is not enough.
        assert_eq!(run(&mut p, &mut now, 30, Show::Hide, touch).far, 0.0);
        assert_eq!(run(&mut p, &mut now, 300, Show::Hide, NONE).far, 0.0);
        let out = run(&mut p, &mut now, 250, Show::Hide, touch);
        assert_eq!(out, Out { far: 1.0, moving: false });
        // On it for a while, then off: it stays a moment and slides out.
        run(&mut p, &mut now, 3000, Show::Hide, Around { held: true, ..NONE });
        assert_eq!(run(&mut p, &mut now, 200, Show::Hide, NONE).far, 1.0);
        let out = run(&mut p, &mut now, 120, Show::Hide, NONE);
        assert!(out.moving && out.far > 0.0 && out.far < 1.0);
        assert_eq!(run(&mut p, &mut now, 200, Show::Hide, NONE), Out { far: 0.0, moving: false });
    }

    #[test]
    fn turning_round_does_not_jump() {
        let (mut p, mut now) = (Part::default(), 0);
        let mut last = run(&mut p, &mut now, 80, Show::Always, NONE).far;
        assert!(last > 0.0 && last < 1.0);
        for _ in 0..200 {
            now += 5;
            let far = p.step(now, Show::Hide, NONE, O, true).far;
            assert!((far - last).abs() < 0.12, "{last} to {far}");
            last = far;
        }
        assert_eq!(last, 0.0);
    }

    #[test]
    fn a_pointer_where_it_would_be_does_not_bring_it() {
        let (mut p, mut now) = (Part::default(), 0);
        assert_eq!(run(&mut p, &mut now, 2000, Show::Hide, Around { held: true, ..NONE }).far, 0.0);
    }

    #[test]
    fn always_and_when_covered() {
        let (mut p, mut now) = (Part::default(), 0);
        let over = Around { covered: true, ..NONE };
        assert_eq!(run(&mut p, &mut now, 300, Show::Always, over).far, 1.0);
        let mut p = Part::default();
        assert_eq!(run(&mut p, &mut now, 300, Show::Cover, NONE).far, 1.0);
        assert_eq!(run(&mut p, &mut now, 300, Show::Cover, over).far, 0.0);
        // A touch brings it over the window.
        assert_eq!(run(&mut p, &mut now, 300, Show::Cover, Around { touching: true, ..over }).far, 1.0);
    }

    #[test]
    fn it_makes_way_for_windows_own_taskbar_and_comes_back() {
        for show in [Show::Always, Show::Cover, Show::Hide] {
            let (mut p, mut now) = (Part::default(), 0);
            run(&mut p, &mut now, 300, show, Around { called: true, ..NONE });
            // Even with the pointer still on it, where it was clicked.
            let away = Around { away: true, held: true, touching: true, ..NONE };
            assert_eq!(run(&mut p, &mut now, 400, show, away).far, 0.0);
            let back = run(&mut p, &mut now, 400, show, NONE).far;
            assert_eq!(back, if show == Show::Hide { 0.0 } else { 1.0 });
        }
    }

    #[test]
    fn never_over_a_game() {
        for show in [Show::Always, Show::Cover, Show::Hide] {
            let (mut p, mut now) = (Part::default(), 0);
            run(&mut p, &mut now, 300, show, Around { called: true, ..NONE });
            let game = Around { full_screen: true, touching: true, held: true, called: true, covered: true, away: false };
            assert_eq!(p.step(now + 1, show, game, O, true), Out { far: 0.0, moving: false });
        }
    }

    #[test]
    fn no_animation_is_one_step() {
        let mut p = Part::default();
        assert_eq!(p.step(0, Show::Always, NONE, O, false), Out { far: 1.0, moving: false });
        assert_eq!(Part::default().step(0, Show::Always, NONE, HideOptions { slide_ms: 0, ..O }, true).far, 1.0);
    }

    #[test]
    fn sees_games_and_covering_windows() {
        let screen = (0, 0, 2560, 1440);
        let game = Over { rect: screen, full: true };
        let chat = Over { rect: (100, 100, 500, 500), full: false };
        let large = Over { rect: (0, 0, 2560, 1400), full: false };
        assert!(full_screen(&[game], screen) && full_screen(&[chat, game], screen));
        assert!(!full_screen(&[large, game], screen) && !full_screen(&[chat], screen) && !full_screen(&[], screen));
        // One on the other screen is no reason to hide here.
        assert!(!full_screen(&[Over { rect: (2560, 0, 5120, 1440), full: true }], screen));
        assert!(covered(&[chat], (400, 400, 900, 900)) && !covered(&[chat], (500, 100, 900, 900)));
    }
}
