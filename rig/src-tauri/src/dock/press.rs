//! How an item goes down under a press and comes up again. Only numbers in and out, so it is
//! tested without a window. How many pixels that is, `scene` knows.

/// All the way down takes this long, in milliseconds, and all the way up this long.
const DOWN_MS: f32 = 40.0;
const UP_MS: f32 = 90.0;
/// A quick tap is over before the next frame, and a finger's comes down and up at once. It is
/// down for this long all the same, or nobody would see it.
const SEEN_MS: u64 = 80;

/// One press on one item.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sink {
    since: u64,
    clock: u64,
    /// 0 is in its place, 1 all the way down.
    far: f32,
}

impl Sink {
    pub fn new(now: u64) -> Sink {
        Sink { since: now, clock: now, far: 0.0 }
    }

    /// One step. `held` is whether it is still being pressed. Gives how far down it is, or None
    /// once it is up again and over. Without `animate` it is down or up at once.
    pub fn step(&mut self, held: bool, now: u64, animate: bool) -> Option<f32> {
        let down = held || now < self.since + SEEN_MS;
        let passed = now.saturating_sub(self.clock) as f32;
        self.clock = self.clock.max(now);
        self.far = match (down, animate) {
            (true, true) => (self.far + passed / DOWN_MS).min(1.0),
            (false, true) => (self.far - passed / UP_MS).max(0.0),
            (down, false) => f32::from(u8::from(down)),
        };
        (down || self.far > 0.0).then_some(self.far)
    }

    /// Whether the next frame will show it elsewhere. Held all the way down, nothing moves.
    pub fn moves(&self, held: bool) -> bool {
        !held || self.far < 1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_goes_down_stays_there_and_comes_up() {
        let mut s = Sink::new(1000);
        assert_eq!(s.step(true, 1000, true), Some(0.0));
        assert!(s.moves(true));
        let half = s.step(true, 1020, true).unwrap();
        assert!(half > 0.4 && half < 0.6);
        assert_eq!(s.step(true, 1050, true), Some(1.0));
        assert!(!s.moves(true), "held still, no frame is asked for");
        assert_eq!(s.step(true, 9000, true), Some(1.0));
        // Let go, it comes up bit by bit and then it is over.
        assert!(s.moves(false));
        let up = s.step(false, 9030, true).unwrap();
        assert!(up > 0.5 && up < 1.0);
        assert_eq!(s.step(false, 9200, true), None);
    }

    #[test]
    fn a_quick_tap_is_seen_too() {
        let mut s = Sink::new(1000);
        assert_eq!(s.step(false, 1000, true), Some(0.0));
        assert_eq!(s.step(false, 1045, true), Some(1.0));
        assert!(s.step(false, 1100, true).is_some_and(|f| f < 1.0));
        assert_eq!(s.step(false, 1200, true), None);
    }

    #[test]
    fn with_animations_off_it_is_down_or_up() {
        let mut s = Sink::new(1000);
        assert_eq!(s.step(true, 1000, false), Some(1.0));
        assert_eq!(s.step(true, 2000, false), Some(1.0));
        assert_eq!(s.step(false, 2001, false), None);
    }

    #[test]
    fn a_frame_that_began_before_the_press_does_no_harm() {
        let mut s = Sink::new(1000);
        assert_eq!(s.step(true, 990, true), Some(0.0));
        assert_eq!(s.step(true, 1040, true), Some(1.0));
    }
}
