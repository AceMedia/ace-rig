//! Whether the dock stands, and what to do when it does not: the rules, without any window.
//!
//! Windows' taskbar may only be away while `Live::stands` says so. It asks the dock itself each
//! time, so there is no second note of it that could be left behind saying yes.

use std::sync::Arc;

/// What is asked of a running dock. None of it waits.
pub trait Pulse: Send + Sync {
    /// Its threads went round lately.
    fn beats(&self, now: u64) -> bool;
    /// It has ended, or was told to.
    fn over(&self) -> bool;
    /// There is something to click on a screen that is there.
    fn usable(&self) -> bool;
    /// The shortcut that brings everything out was pressed.
    fn call(&self) {}
    /// Lets the pointer through what it may leave on the screen. It does not answer any more, so
    /// this must work without it.
    fn disarm(&self);
}

/// The one dock that counts, if there is one.
#[derive(Default)]
pub struct Live {
    one: Option<(u64, Arc<dyn Pulse>)>,
    since: u64,
    /// When it was first found late. A PC that wakes up finds everything late once.
    late: Option<u64>,
}

/// Two late readings at least this far apart are a hang.
const APART_MS: u64 = 900;

impl Live {
    pub const fn new() -> Live {
        Live { one: None, since: 0, late: None }
    }

    pub fn over(&self) -> bool {
        self.one.as_ref().is_some_and(|(_, d)| d.over())
    }

    pub fn call(&self) {
        if let Some((_, d)) = &self.one {
            d.call();
        }
    }

    pub fn put(&mut self, id: u64, dock: Arc<dyn Pulse>, now: u64) {
        (self.one, self.since, self.late) = (Some((id, dock)), now, None);
    }

    /// Windows' taskbar may be away.
    pub fn stands(&self) -> bool {
        self.one.as_ref().is_some_and(|(_, d)| !d.over() && d.usable())
    }

    /// It is there, but there is nothing on it to click.
    pub fn bare(&self) -> bool {
        self.one.as_ref().is_some_and(|(_, d)| !d.over() && !d.usable())
    }

    /// How long this one has been there, in milliseconds.
    pub fn age(&self, now: u64) -> Option<u64> {
        self.one.as_ref().map(|_| now.saturating_sub(self.since))
    }

    /// Lets go of the dock `id`, or of any. None if it is not the one any more: an old dock that
    /// ends late says nothing about the new one.
    pub fn take(&mut self, id: Option<u64>) -> Option<(u64, Arc<dyn Pulse>)> {
        self.one.take_if(|(own, _)| id.is_none_or(|i| i == *own))
    }

    /// The dock that has to be given up now, because it hangs or has ended without a word.
    pub fn lost(&mut self, now: u64) -> Option<u64> {
        let (id, dock) = self.one.as_ref()?;
        if dock.over() {
            return Some(*id);
        }
        if dock.beats(now) {
            self.late = None;
            return None;
        }
        let first = *self.late.get_or_insert(now);
        (now >= first + APART_MS).then_some(*id)
    }
}

/// Whether what is set for a time is due, and then it is set no more. Not while it may not be yet:
/// it stays set.
pub fn due(when: &mut Option<u64>, now: u64, may: bool) -> bool {
    may && when.take_if(|t| now >= *t).is_some()
}

/// How often it ended by itself. After a few times in a row it stays off until it is turned on.
#[derive(Default)]
pub struct Falls(pub(super) u32);

impl Falls {
    const MOST: u32 = 3;
    /// Standing this long, earlier falls do not count any more.
    const GOOD_MS: u64 = 10 * 60 * 1000;

    /// One more. True when it may be tried again.
    pub fn again(&mut self) -> bool {
        self.0 += 1;
        self.0 < Self::MOST
    }

    pub fn stood(&mut self, for_ms: u64) {
        if for_ms >= Self::GOOD_MS {
            self.0 = 0;
        }
    }
}

/// A note that the dock is being tried. It is taken away once it has stood for a while or was
/// turned off, so one that is there at the start says that Ace Rig went down with the dock.
pub mod note {
    use std::path::Path;

    pub const KEPT_MS: u64 = 60 * 1000;

    pub fn write(file: &Path) -> Result<(), String> {
        let done = file.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(file, std::process::id().to_string()));
        done.map_err(|e| format!("a note that it is being tried could not be written ({e})"))
    }

    pub fn there(file: &Path) -> bool {
        // Anything but a clear no counts: better without the dock than going down again.
        file.try_exists().unwrap_or(true)
    }

    pub fn clear(file: &Path) {
        let _ = std::fs::remove_file(file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};

    #[derive(Default)]
    struct Fake {
        beat: AtomicU64,
        over: AtomicBool,
        usable: AtomicBool,
    }

    impl Pulse for Fake {
        fn beats(&self, now: u64) -> bool {
            now < self.beat.load(SeqCst) + 5000
        }
        fn over(&self) -> bool {
            self.over.load(SeqCst)
        }
        fn usable(&self) -> bool {
            self.usable.load(SeqCst)
        }
        fn disarm(&self) {}
    }

    fn with(id: u64) -> (Live, Arc<Fake>) {
        let (mut live, dock) = (Live::default(), Arc::new(Fake::default()));
        dock.usable.store(true, SeqCst);
        live.put(id, dock.clone(), 0);
        (live, dock)
    }

    #[test]
    fn stands_only_with_something_to_click() {
        let (live, dock) = with(1);
        assert!(live.stands() && !live.bare());
        dock.usable.store(false, SeqCst);
        assert!(!live.stands() && live.bare());
        assert!(!Live::default().stands() && !Live::default().bare());
    }

    /// Whatever the order: one that ended before it was put, or an old one that ends late.
    #[test]
    fn never_stands_without_a_dock() {
        let (mut live, dock) = with(1);
        dock.over.store(true, SeqCst);
        assert!(!live.stands());
        assert_eq!(live.lost(0), Some(1), "ended without a word");
        assert!(live.take(Some(1)).is_some() && !live.stands());
        assert!(live.take(Some(1)).is_none(), "falls once only");
        let (mut live, _dock) = with(2);
        assert!(live.take(Some(1)).is_none());
        assert!(live.stands(), "the end of the first is not the end of the second");
        assert!(live.take(None).is_some() && live.take(None).is_none());
    }

    #[test]
    fn a_hang_is_two_late_looks() {
        let (mut live, _dock) = with(1);
        assert_eq!(live.lost(4000), None);
        assert_eq!((live.lost(5000), live.lost(5100), live.lost(6000)), (None, None, Some(1)));
        // The PC slept for an hour. The dock goes round again before the second look.
        let (mut live, awake) = with(1);
        assert_eq!(live.lost(3_600_000), None);
        awake.beat.store(3_600_500, SeqCst);
        assert_eq!(live.lost(3_601_000), None);
        assert_eq!(live.lost(3_606_000), None, "and it starts to count anew");
        assert_eq!(live.lost(3_607_000), Some(1));
    }

    #[test]
    fn no_new_try_while_the_old_one_is_there() {
        let mut at = Some(2000);
        assert!(!due(&mut at, 1999, true) && !due(&mut at, 60_000, false));
        assert!(due(&mut at, 60_001, true), "as soon as it has gone");
        assert!(!due(&mut at, 60_002, true), "once");
    }

    #[test]
    fn gives_up_after_three_falls_in_a_row() {
        let mut f = Falls::default();
        assert_eq!([f.again(), f.again(), f.again()], [true, true, false]);
        let mut f = Falls::default();
        assert!(f.again() && f.again());
        f.stood(5 * 60 * 1000);
        assert!(!f.again(), "five minutes are not enough");
        let mut f = Falls::default();
        assert!(f.again() && f.again());
        f.stood(10 * 60 * 1000);
        assert!(f.again());
    }

    #[test]
    fn a_note_left_behind_is_found() {
        let file = std::env::temp_dir().join(format!("ace-dock-note-{}", std::process::id())).join("dock-trying");
        assert!(!note::there(&file));
        note::write(&file).unwrap();
        assert!(note::there(&file));
        note::clear(&file);
        assert!(!note::there(&file));
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }
}
