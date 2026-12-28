//! How icons grow under the pointer over time: quickly up and more slowly down, so that a trail
//! of larger icons follows the pointer. Only numbers in and out, so it is tested without a window.

use super::layout::{Laid, Strip};

/// Closer than this to where it is going, a size is there. So every move ends.
const NEAR: f32 = 0.25;

/// How long growing takes and how long getting small again, in milliseconds. 0 is at once.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Times {
    pub up: u32,
    pub down: u32,
}

/// Moves each size towards its goal for `passed` milliseconds: fast at first and then gently.
/// After the whole of its time a size has gone 95% of its way. True while one is still moving.
pub fn ease(sizes: &mut [f32], goals: &[f32], passed: f32, t: Times) -> bool {
    let mut moving = false;
    for (now, goal) in sizes.iter_mut().zip(goals) {
        let whole = if *goal > *now { t.up } else { t.down } as f32;
        let left = if whole <= 0.0 { 0.0 } else { (-3.0 * passed.max(0.0) / whole).exp() };
        *now = goal + (*now - goal) * left;
        if (*now - goal).abs() < NEAR {
            *now = *goal;
        } else {
            moving = true;
        }
    }
    moving
}

/// The growth of one group: how much longer each of its items is drawn at this moment.
#[derive(Clone, Debug, Default)]
pub struct Swell {
    /// One for each item, and the overflow button last.
    more: Vec<f32>,
    /// Where the pointer last was along the strip, so growth goes away where it was.
    at: f32,
    on: bool,
    /// How far the row lies from its own place, after the pointer came back somewhere else.
    slip: f32,
    /// When it last moved. None at rest: the time spent there does not count.
    clock: Option<u64>,
}

impl Swell {
    /// One step. `at` is where the pointer is along the strip while it is on the group's
    /// resting place, as `Strip::over` tells it. Gives the group as it is drawn now, and whether
    /// another step has to follow with the next frame.
    pub fn step(&mut self, strip: &Strip, rest: &Laid, icons: &[bool], at: Option<f32>, now: u64, t: Times) -> (Laid, bool) {
        let n = rest.items.len() + 1;
        if self.more.len() != n {
            // Other items than before: what had grown belongs to none of them.
            *self = Swell { more: vec![0.0; n], ..Swell::default() };
        }
        if let Some(at) = at {
            if !self.on && self.more.iter().any(|m| *m != 0.0) {
                // Back before all was small again: it goes on from where it is drawn.
                let shown = strip.swollen(rest, &self.more, self.at, self.slip);
                self.slip = strip.slipped(rest, &shown, &self.more, at);
            }
            self.at = at;
        }
        self.on = at.is_some();
        let goals = if self.on { strip.swell(rest, icons, self.at) } else { vec![0.0; n] };
        // The first step only starts the clock.
        let passed = self.clock.map_or(0, |c| now.saturating_sub(c)) as f32;
        let mut moving = ease(&mut self.more, &goals, passed, t);
        moving |= ease(std::slice::from_mut(&mut self.slip), &[0.0], passed, Times { up: t.up, down: t.up });
        self.clock = moving.then_some(now);
        (strip.swollen(rest, &self.more, self.at, self.slip), moving)
    }
}

#[cfg(test)]
mod tests {
    use super::super::layout::{Group, Item};
    use super::super::model::Place;
    use super::*;
    use crate::taskbar::Edge;

    const T: Times = Times { up: 90, down: 260 };

    /// Twelve icons of 32 down the right edge, growing to 160%.
    fn strip() -> Strip {
        let items = vec![Item { len: 32.0, icon: true, spills: true }; 12];
        let groups = vec![Group { place: Place::Center, gap: 6.0, pad: 8.0, items }];
        Strip { edge: Edge::Right, screen: (0, 0, 2560, 1440), thickness: 44.0, margin: 10.0, ends: 0.0, split: 12.0, fill: false, icon: 32.0, grow: 1.6, reach: 80.0, mirrored: false, groups }
    }

    fn size(g: &Laid, n: usize) -> f32 {
        g.items[n].map(|s| s.1 - s.0).unwrap()
    }

    /// Runs for `ms` in steps of 5 ms and gives the last answer.
    fn run(w: &mut Swell, s: &Strip, rest: &Laid, at: Option<f32>, now: &mut u64, ms: u64, t: Times) -> (Laid, bool) {
        let end = *now + ms;
        let mut out = w.step(s, rest, &[true; 12], at, *now, t);
        while *now < end {
            *now += 5;
            out = w.step(s, rest, &[true; 12], at, *now, t);
        }
        out
    }

    #[test]
    fn growing_is_quicker_than_getting_small() {
        let (mut up, mut down) = ([0.0], [20.0]);
        assert!(ease(&mut up, &[20.0], 60.0, T) && ease(&mut down, &[0.0], 60.0, T));
        assert!(up[0] > 15.0 && down[0] > 9.0, "{up:?} {down:?}");
        // With the times the other way round it is the other way round.
        let (mut up, mut down) = ([0.0], [20.0]);
        ease(&mut up, &[20.0], 60.0, Times { up: 260, down: 90 });
        ease(&mut down, &[0.0], 60.0, Times { up: 260, down: 90 });
        assert!(up[0] < 11.0 && down[0] < 5.0);
    }

    #[test]
    fn a_size_gets_there_and_then_stops() {
        for (from, to, whole) in [(0.0, 19.2, 90.0), (19.2, 0.0, 260.0), (7.0, 7.1, 90.0)] {
            let mut now = [from];
            let mut steps = 0;
            let mut last = (to - from as f32).abs();
            while ease(&mut now, &[to], 5.0, T) {
                let left = (to - now[0]).abs();
                assert!(left < last, "it never goes back or past");
                last = left;
                steps += 1;
                assert!(steps < 1000);
            }
            assert_eq!(now[0], to);
            assert!(steps as f32 * 5.0 < whole * 2.0, "{steps} steps");
            // At rest nothing is left to do.
            assert!(!ease(&mut now, &[to], 5.0, T));
        }
    }

    #[test]
    fn no_time_is_at_once() {
        let mut now = [0.0, 30.0, 4.0];
        assert!(!ease(&mut now, &[19.2, 0.0, 4.0], 0.0, Times { up: 0, down: 0 }));
        assert_eq!(now, [19.2, 0.0, 4.0]);
        // Only the way that has no time.
        let mut now = [0.0, 30.0];
        assert!(ease(&mut now, &[19.2, 0.0], 0.0, Times { up: 0, down: 260 }));
        assert_eq!(now, [19.2, 30.0]);
        // And no time passed is no step.
        let mut now = [0.0];
        assert!(ease(&mut now, &[19.2], 0.0, T));
        assert_eq!(now, [0.0]);
    }

    #[test]
    fn a_trail_follows_the_pointer_and_then_it_is_at_rest() {
        let s = strip();
        let rest = s.lay().groups[0].clone();
        let mid = |n: usize| rest.items[n].map(|i| (i.0 + i.1) / 2.0);
        let (mut w, mut now) = (Swell::default(), 1000);
        let (big, moving) = run(&mut w, &s, &rest, mid(3), &mut now, 600, T);
        assert!(!moving && size(&big, 3) > 50.0 && size(&big, 8) == 32.0);
        // Quickly down to another: that one is nearly there while the first has hardly begun to go.
        let (both, moving) = run(&mut w, &s, &rest, mid(8), &mut now, 60, T);
        assert!(moving && size(&both, 8) > 46.0 && size(&both, 3) > 41.0, "{} {}", size(&both, 8), size(&both, 3));
        for pair in both.items.windows(2) {
            assert!((pair[1].unwrap().0 - pair[0].unwrap().1 - 6.0).abs() < 0.01, "the gaps stay");
        }
        let (there, moving) = run(&mut w, &s, &rest, mid(8), &mut now, 800, T);
        assert!(!moving && size(&there, 3) == 32.0 && size(&there, 8) > 50.0);
        // Off it: all of it gets small, and then it is exactly as it rests and nothing runs.
        let (going, moving) = run(&mut w, &s, &rest, None, &mut now, 100, T);
        assert!(moving && size(&going, 8) > 34.0 && size(&going, 8) < 50.0);
        assert_eq!(run(&mut w, &s, &rest, None, &mut now, 800, T), (rest.clone(), false));
        assert_eq!(w.step(&s, &rest, &[true; 12], None, now + 60_000, T), (rest.clone(), false));
    }

    #[test]
    fn time_spent_at_rest_does_not_count() {
        let s = strip();
        let rest = s.lay().groups[0].clone();
        let at = rest.items[5].map(|i| i.0 + 16.0);
        let mut w = Swell::default();
        assert_eq!(w.step(&s, &rest, &[true; 12], None, 0, T), (rest.clone(), false));
        // An hour later the pointer comes: the first step starts the clock and no more.
        let (first, moving) = w.step(&s, &rest, &[true; 12], at, 3_600_000, T);
        assert!(moving && first == rest);
        let (next, _) = w.step(&s, &rest, &[true; 12], at, 3_600_007, T);
        assert!(size(&next, 5) > 32.5 && size(&next, 5) < 40.0);
    }

    #[test]
    fn with_animations_off_sizes_change_at_once() {
        let s = strip();
        let rest = s.lay().groups[0].clone();
        let at = rest.items[5].map(|i| i.0 + 16.0);
        let (mut w, none) = (Swell::default(), Times { up: 0, down: 0 });
        let (big, moving) = w.step(&s, &rest, &[true; 12], at, 0, none);
        assert!(!moving && (size(&big, 5) - 32.0 * 1.6).abs() < 1.0);
        assert_eq!(w.step(&s, &rest, &[true; 12], None, 1, none), (rest.clone(), false));
    }

    #[test]
    fn coming_back_somewhere_else_does_not_jump() {
        let s = strip();
        let rest = s.lay().groups[0].clone();
        let mid = |n: usize| rest.items[n].map(|i| (i.0 + i.1) / 2.0);
        let (mut w, mut now) = (Swell::default(), 0);
        run(&mut w, &s, &rest, mid(2), &mut now, 600, T);
        let mut last = run(&mut w, &s, &rest, None, &mut now, 40, T).0;
        // Still large, and now the pointer is on the other end.
        assert!(size(&last, 2) > 42.0);
        let far = |a: &Laid, b: &Laid| a.items.iter().zip(&b.items).map(|(a, b)| (a.unwrap().0 - b.unwrap().0).abs()).fold(0.0, f32::max);
        // Put there by the new place alone, the row would be somewhere else at once.
        assert!(far(&last, &s.swollen(&rest, &w.more, mid(10).unwrap(), 0.0)) > 10.0);
        let back = w.step(&s, &rest, &[true; 12], mid(10), now, T).0;
        assert!(far(&last, &back) < 0.01, "the moment it comes back nothing has moved");
        last = back;
        for _ in 0..200 {
            now += 5;
            let next = w.step(&s, &rest, &[true; 12], mid(10), now, T).0;
            assert!(far(&last, &next) < 8.0, "a jump from {last:?} to {next:?}");
            last = next;
        }
        // And in the end it lies where it would have without the detour.
        let straight = s.grown(&rest, &[true; 12], mid(10).unwrap(), 1.0);
        assert!(last.items.iter().zip(&straight.items).all(|(a, b)| (a.unwrap().0 - b.unwrap().0).abs() < 0.01));
    }

    #[test]
    fn other_items_than_before_start_from_rest() {
        let mut s = strip();
        let rest = s.lay().groups[0].clone();
        let (mut w, mut now) = (Swell::default(), 0);
        run(&mut w, &s, &rest, rest.items[5].map(|i| i.0 + 16.0), &mut now, 600, T);
        s.groups[0].items.pop();
        let fewer = s.lay().groups[0].clone();
        assert_eq!(w.step(&s, &fewer, &[true; 11], None, now, T), (fewer.clone(), false));
    }
}
