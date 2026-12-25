//! What an icon tells beside its picture: the jump of an app that starts or wants attention, and
//! the number and the progress that its windows have in their titles.
//!
//! Windows has no public way to read the badges and the progress that apps give to its taskbar:
//! those go to Explorer and stay there. Window titles are open to all, and many apps write both
//! at the front of them: "(3) Chat", "45% complete".

use super::apps::Window;
use std::collections::HashMap;

/// One jump, up and down again.
pub const JUMP_MS: u64 = 600;
/// An app that wants attention jumps this often, and then its mark stays.
const CALLS: u64 = 3;
/// An app that has no window by then has none to show, or did not start.
const LONGEST_MS: u64 = 9_000;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Until {
    /// It has more windows than this.
    Window(usize),
    Time(u64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Jump {
    pub app: String,
    since: u64,
    until: Until,
}

impl Jump {
    /// Until the app has a window that was not there before.
    pub fn starts(app: &str, windows: usize, now: u64) -> Jump {
        Jump { app: app.into(), since: now, until: Until::Window(windows) }
    }

    pub fn calls(app: &str, now: u64) -> Jump {
        Jump { app: app.into(), since: now, until: Until::Time(now + CALLS * JUMP_MS) }
    }

    /// How high it is, 0 to 1. None once it is over, which is always on the ground.
    pub fn height(&self, now: u64) -> Option<f32> {
        let gone = now.saturating_sub(self.since);
        let end = match self.until {
            Until::Window(_) => self.since + LONGEST_MS.next_multiple_of(JUMP_MS),
            Until::Time(t) => t,
        };
        (now < end).then(|| {
            // As something thrown: fast at the ground and slow at the top.
            let t = (gone % JUMP_MS) as f32 / JUMP_MS as f32;
            4.0 * t * (1.0 - t)
        })
    }

    /// The app has this many windows now. When its new one is there it lands and stays down.
    pub fn sees(&mut self, windows: usize, now: u64) {
        if matches!(self.until, Until::Window(before) if windows > before) {
            let gone = now.saturating_sub(self.since);
            self.until = Until::Time(self.since + gone.next_multiple_of(JUMP_MS));
        }
    }
}

/// The number at the front of a title: "(3) Chat". One elsewhere may be a part of a name.
pub fn count_in(title: &str) -> u32 {
    let inside = title.trim_start().strip_prefix(['(', '[']).and_then(|t| t.split_once([')', ']']));
    match inside {
        Some((n, rest)) if (1..=4).contains(&n.trim_end_matches('+').len()) && !rest.trim().is_empty() => n.trim_end_matches('+').parse().unwrap_or(0),
        _ => 0,
    }
}

/// The percentage at the front of a title, as the windows that copy or convert have it.
pub fn percent_in(title: &str) -> Option<u8> {
    let (n, rest) = title.trim_start().split_once('%')?;
    // Another sign after it belongs to a name, as in "50%-club".
    let ends = rest.is_empty() || rest.starts_with([' ', ',', ':', ')', '\u{a0}']);
    let whole = n.trim_end().split(['.', ',']).next()?;
    let digits = (1..=3).contains(&whole.len()) && n.trim_end().bytes().all(|b| b.is_ascii_digit() || b == b'.' || b == b',');
    whole.parse().ok().filter(|p| ends && digits && *p <= 100)
}

/// Which windows are really getting on with something. A percentage that never moves is a name,
/// such as that of a page about "50% off".
#[derive(Default)]
pub struct Ways {
    first: HashMap<isize, (u8, bool)>,
}

impl Ways {
    /// How far an app is, by the window of it that has the longest way to go.
    pub fn look(&mut self, windows: &[Window]) {
        self.first.retain(|id, _| windows.iter().any(|w| w.id == *id && percent_in(&w.title).is_some()));
        for w in windows {
            let Some(now) = percent_in(&w.title) else { continue };
            let (first, moved) = self.first.entry(w.id).or_insert((now, false));
            *moved |= *first != now;
        }
    }

    pub fn of(&self, windows: &[&Window]) -> Option<u8> {
        windows.iter().filter(|w| self.first.get(&w.id).is_some_and(|f| f.1)).filter_map(|w| percent_in(&w.title)).filter(|p| *p < 100).min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_starting_app_jumps_until_its_window_is_there_and_lands() {
        let mut j = Jump::starts("a", 1, 1000);
        assert_eq!(j.height(1000), Some(0.0));
        assert_eq!(j.height(1000 + JUMP_MS / 2), Some(1.0));
        j.sees(1, 1700);
        assert!(j.height(5000).is_some());
        // In the middle of the second jump.
        j.sees(2, 1900);
        assert!(j.height(1900).unwrap() > 0.9 && j.height(2190).unwrap() < 0.1);
        assert_eq!(j.height(2200), None);
        // One that never opens anything does not jump for ever, and ends on the ground.
        let j = Jump::starts("a", 0, 0);
        let end = (0..20_000).find(|t| j.height(*t).is_none()).unwrap();
        assert!((9_000..9_700).contains(&end) && j.height(end - 1).unwrap() < 0.01);
    }

    #[test]
    fn attention_is_three_jumps() {
        let mut j = Jump::calls("a", 50);
        j.sees(9, 60);
        assert!(j.height(50 + 3 * JUMP_MS - 1).is_some() && j.height(50 + 3 * JUMP_MS).is_none());
    }

    #[test]
    fn reads_a_count_only_at_the_front() {
        for (t, n) in [("(3) Chat", 3), ("[12] Mail", 12), (" (99+) Feed", 99), ("(3)", 0), ("Report (3).docx", 0), ("(Draft) x", 0), ("(20251) x", 0), ("() x", 0), ("", 0), ("(-1) x", 0)] {
            assert_eq!(count_in(t), n, "{t}");
        }
    }

    #[test]
    fn progress_is_a_percentage_that_moves() {
        for (t, p) in [("45% complete", Some(45)), ("7.5% - Encode", Some(7)), ("45 % abgeschlossen", Some(45)), ("100%", Some(100)), ("50%-club", None), ("101% x", None), ("Sale 50% off", None), ("% x", None), ("a5% x", None)] {
            assert_eq!(percent_in(t), p, "{t}");
        }
        let win = |id, t: &str| Window { id, title: t.into(), ..Window::default() };
        let mut ways = Ways::default();
        let of = |ways: &Ways, all: &[Window]| ways.of(&all.iter().collect::<Vec<_>>());
        let first = [win(1, "50% off everything"), win(2, "10% complete"), win(3, "80% complete")];
        ways.look(&first);
        assert_eq!(of(&ways, &first), None);
        let next = [win(1, "50% off everything"), win(2, "12% complete"), win(3, "90% complete")];
        ways.look(&next);
        assert_eq!(of(&ways, &next), Some(12));
        let done = [win(2, "100% complete")];
        ways.look(&done);
        assert_eq!(of(&ways, &done), None);
        // A number that comes back begins anew.
        ways.look(&[]);
        ways.look(&next);
        assert_eq!(of(&ways, &next), None);
    }
}