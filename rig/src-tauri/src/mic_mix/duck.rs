//! Turning the music down while somebody sings, and always back up.
//!
//! The other programs on the output are turned down one by one, by the volumes of Windows' own
//! mixer: the main volume would take the voice down as well. Windows remembers those volumes for
//! each program, so one that is left low stays low. That is the one thing that must not happen,
//! and most of this file is about it:
//!
//! - What a program's volume was is on disk before it is first turned down. Without that, nothing
//!   is.
//! - It is put back when the singing ends, when the mix ends however it ends, and at the end of
//!   Ace Rig. After a crash it is put back at the next start.
//! - A program that closed while it was low, or whose device was unplugged, is waited for.
//! - A volume that somebody else changes meanwhile is theirs, and is not touched again.
//!
//! The audio thread only says how far down the music is to be. All of this is on a thread of its
//! own, which nobody waits for.

use super::dsp::{from_db, Shared};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The furthest the music goes down, in dB.
pub const DEEPEST: f32 = 24.0;
/// Volumes this close are the same: half a percent of the whole.
const SAME: f32 = 0.005;

/// One program's sound on one output.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// Of this one stream, for as long as it lives.
    pub key: String,
    /// Of the program on this output. Windows remembers its volume by this.
    pub id: String,
    /// It makes sound now.
    pub sounding: bool,
}

/// Windows' mixer. A stand-in takes its place in the tests.
pub trait Sessions {
    /// Which output is meant from now on. None is all of them.
    fn aim(&mut self, output: Option<&str>);
    /// What is there now, without Ace Rig's own. None when Windows does not say.
    fn look(&mut self) -> Option<Vec<Found>>;
    fn get(&self, key: &str) -> Option<f32>;
    fn set(&self, key: &str, to: f32) -> bool;
}

/// What is on disk about a program.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Kept {
    id: String,
    /// Its volume before it was turned down.
    base: f32,
    /// The lowest it was given.
    low: f32,
    /// When, in seconds since 1970.
    at: u64,
}

impl Kept {
    /// Whether this volume is one that it was given, and not one somebody chose since.
    fn is_ours(&self, v: f32) -> bool {
        v < self.base - SAME / 5.0 && v > self.low - SAME
    }
}

pub trait Store {
    fn load(&self) -> Vec<Kept>;
    fn save(&self, all: &[Kept]) -> bool;
}

struct Held {
    key: String,
    id: String,
    base: f32,
    /// What it was last given, or found at.
    set: f32,
    /// Somebody else changed it while it was low.
    theirs: bool,
}

/// How long something on disk is waited for: a month.
const MONTH: u64 = 30 * 24 * 3600;

pub struct Ducker<S: Sessions, K: Store> {
    sessions: S,
    store: K,
    held: Vec<Held>,
    /// Turned down and gone before they were put back.
    lost: Vec<Kept>,
    seen: HashSet<String>,
    on_disk: Vec<Kept>,
    depth: f32,
    /// What is on disk is what it should be.
    safe: bool,
}

impl<S: Sessions, K: Store> Ducker<S, K> {
    pub fn new(sessions: S, store: K, now: u64) -> Self {
        let mut lost = store.load();
        lost.retain(|k| now.saturating_sub(k.at) < MONTH && k.base.is_finite() && (0.0..=1.0).contains(&k.base) && k.low.is_finite());
        Ducker { sessions, store, held: Vec::new(), on_disk: lost.clone(), lost, seen: HashSet::new(), depth: 0.0, safe: true }
    }

    /// Something is still to be put back.
    pub fn waits(&self) -> bool {
        !self.lost.is_empty()
    }

    /// Whether the last look could be written down, which it has to be before anything is
    /// turned down.
    pub fn safe(&self) -> bool {
        self.safe
    }

    pub fn begin(&mut self, output: &str, now: u64) {
        self.end(now);
        self.sessions.aim(Some(output));
        self.seen.clear();
        self.look(now);
    }

    fn write(&mut self, now: u64) {
        let low = from_db(-self.depth);
        let mut all = self.lost.clone();
        for h in self.held.iter().filter(|h| !h.theirs) {
            // Of several streams of one program the loudest counts: that is what it goes back to.
            match all.iter_mut().find(|k| k.id == h.id) {
                Some(k) => (k.base, k.low) = (k.base.max(h.base), k.low.min(h.base * low)),
                None => all.push(Kept { id: h.id.clone(), base: h.base, low: h.base * low, at: now }),
            }
        }
        let same = |a: &Kept, b: &Kept| a.id == b.id && a.base == b.base && a.low == b.low;
        if self.safe && all.len() == self.on_disk.len() && all.iter().zip(&self.on_disk).all(|(a, b)| same(a, b)) {
            return;
        }
        self.safe = self.store.save(&all);
        if self.safe {
            self.on_disk = all;
        }
    }

    /// Puts back what was lost and has turned up again, among `found`.
    fn mend(&mut self, found: &[Found]) {
        let sessions = &self.sessions;
        self.lost.retain(|k| {
            let mut left = true;
            for f in found.iter().filter(|f| f.id == k.id) {
                match sessions.get(&f.key) {
                    Some(v) if k.is_ours(v) => left = !sessions.set(&f.key, k.base) && left,
                    // Somebody has chosen another volume, or it is back already.
                    Some(_) => left = false,
                    None => {}
                }
            }
            left
        });
    }

    /// Sees who plays now: every half second, so that a program that starts in the middle of a
    /// song comes down too.
    pub fn look(&mut self, now: u64) {
        let Some(found) = self.sessions.look() else { return };
        self.mend(&found);
        for f in &found {
            if self.held.iter().any(|h| h.key == f.key) {
                continue;
            }
            let Some(v) = self.sessions.get(&f.key) else { continue };
            // A new stream of a program that is low now starts as low, because Windows
            // remembers. What it goes back to is what the other one goes back to.
            let low = from_db(-self.depth);
            let from = self.held.iter().find(|h| h.id == f.id && !h.theirs && h.set < h.base - SAME / 5.0).map(|h| Kept { id: f.id.clone(), base: h.base, low: h.base * low, at: now });
            let base = from.filter(|k| !self.seen.contains(&f.key) && k.is_ours(v)).map(|k| k.base);
            if base.is_some() || f.sounding {
                self.held.push(Held { key: f.key.clone(), id: f.id.clone(), base: base.unwrap_or(v), set: v, theirs: false });
            }
        }
        // One that has gone took its low volume with it.
        let (stay, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut self.held).into_iter().partition(|h| found.iter().any(|f| f.key == h.key));
        self.held = stay;
        for h in gone {
            self.lose(h, now);
        }
        self.seen = found.into_iter().map(|f| f.key).collect();
        self.write(now);
    }

    fn lose(&mut self, h: Held, now: u64) {
        if !h.theirs && h.set < h.base {
            let low = h.set.min(h.base * from_db(-self.depth));
            match self.lost.iter_mut().find(|k| k.id == h.id) {
                Some(k) => (k.base, k.low, k.at) = (k.base.max(h.base), k.low.min(low), now),
                None => self.lost.push(Kept { id: h.id, base: h.base, low, at: now }),
            }
        }
    }

    /// The music is to be `down` dB down now, of `depth` at the most.
    pub fn step(&mut self, down: f32, depth: f32, now: u64) {
        let depth = depth.clamp(0.0, DEEPEST);
        let down = if down.is_finite() { down.clamp(0.0, depth) } else { 0.0 };
        let mut changed = depth > self.depth;
        // Never less than what is on disk while anything is low by the old amount.
        if changed || self.held.iter().all(|h| h.set == h.base) {
            self.depth = depth;
        }
        for h in &mut self.held {
            let Some(v) = self.sessions.get(&h.key) else { continue };
            if (v - h.set).abs() > SAME {
                (h.base, h.set, h.theirs) = (v, v, down > 0.0);
                changed = true;
            } else if down == 0.0 && h.theirs {
                h.theirs = false;
                changed = true;
            }
        }
        if changed {
            self.write(now);
        }
        // What could not be written down is not turned down, and what is down goes back up.
        let gain = if self.safe { from_db(-down) } else { 1.0 };
        for h in &mut self.held {
            let to = if down == 0.0 || h.theirs || gain == 1.0 { h.base } else { h.base * gain };
            if to != h.set && (to == h.base || (to - h.set).abs() > 0.0005) && self.sessions.set(&h.key, to) {
                h.set = to;
            }
        }
    }

    /// Everything back as it was, now.
    pub fn end(&mut self, now: u64) {
        for mut h in std::mem::take(&mut self.held) {
            if h.theirs || h.set == h.base {
                continue;
            }
            match self.sessions.get(&h.key) {
                Some(v) if (v - h.set).abs() > SAME => continue,
                Some(_) if self.sessions.set(&h.key, h.base) => h.set = h.base,
                _ => {}
            }
            self.lose(h, now);
        }
        self.write(now);
        self.depth = 0.0;
    }

    /// Looks on every output for what is still to be put back.
    pub fn search(&mut self, now: u64) {
        self.lost.retain(|k| now.saturating_sub(k.at) < MONTH);
        self.sessions.aim(None);
        if let Some(found) = self.sessions.look() {
            self.mend(&found);
        }
        self.write(now);
    }
}

impl<S: Sessions, K: Store> Drop for Ducker<S, K> {
    fn drop(&mut self) {
        self.end(clock());
    }
}

fn clock() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// The file that says what is to be put back.
pub struct File(pub PathBuf);

impl Store for File {
    fn load(&self) -> Vec<Kept> {
        std::fs::read_to_string(&self.0).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    /// Whole or not at all: written beside it first.
    fn save(&self, all: &[Kept]) -> bool {
        if all.is_empty() {
            return match std::fs::remove_file(&self.0) {
                Ok(()) => true,
                Err(e) => e.kind() == std::io::ErrorKind::NotFound,
            };
        }
        let new = self.0.with_extension("new");
        let write = || -> std::io::Result<()> {
            use std::io::Write;
            if let Some(dir) = self.0.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let mut f = std::fs::File::create(&new)?;
            f.write_all(&serde_json::to_vec(all)?)?;
            f.sync_all()?;
            drop(f);
            std::fs::rename(&new, &self.0)
        };
        write().is_ok()
    }
}

enum Say {
    On(String, Arc<Shared>),
    Off,
    Quit(mpsc::Sender<()>),
}

static THREAD: Mutex<Option<mpsc::Sender<Say>>> = Mutex::new(None);
static TROUBLE: AtomicBool = AtomicBool::new(false);

/// How often the volumes are moved, and how often it looks who plays.
const TURN: Duration = Duration::from_millis(15);
const LOOK: Duration = Duration::from_millis(500);
/// An audio thread that is silent for this long is not saying that anybody sings.
const DEAD: Duration = Duration::from_millis(300);

fn file() -> PathBuf {
    crate::data_dir().join("mic-duck.json")
}

fn tell(say: Say) -> bool {
    let mut at = THREAD.lock().unwrap_or_else(|e| e.into_inner());
    let say = match &*at {
        Some(tx) => match tx.send(say) {
            Ok(()) => return true,
            Err(mpsc::SendError(say)) => say,
        },
        None => say,
    };
    // Nothing runs, so there is nothing to end.
    if !matches!(say, Say::On(..)) {
        return false;
    }
    let (tx, rx) = mpsc::channel();
    let _ = tx.send(say);
    if spawn(rx) {
        *at = Some(tx);
        return true;
    }
    false
}

#[cfg(windows)]
fn spawn(rx: mpsc::Receiver<Say>) -> bool {
    std::thread::Builder::new()
        .name("mic-mix-duck".into())
        .spawn(move || {
            let _com = super::os::Com::new();
            run(Ducker::new(super::sessions::Mixer::default(), File(file()), clock()), rx);
        })
        .is_ok()
}

#[cfg(not(windows))]
fn spawn(_rx: mpsc::Receiver<Say>) -> bool {
    false
}

fn run<S: Sessions, K: Store>(mut d: Ducker<S, K>, rx: mpsc::Receiver<Say>) {
    let mut on: Option<Arc<Shared>> = None;
    let (mut looked, mut beat, mut alive, mut was_down, mut searches) = (Instant::now(), 0, Instant::now(), false, 0u32);
    loop {
        let wait = match &on {
            Some(_) => TURN,
            // Often at first, for a program that was only just closed or a device just unplugged.
            None if d.waits() => Duration::from_secs(if searches < 40 { 3 } else { 30 }),
            None => Duration::from_secs(3600),
        };
        match rx.recv_timeout(wait) {
            Ok(Say::On(output, shared)) => {
                d.begin(&output, clock());
                (looked, alive, was_down, searches) = (Instant::now(), Instant::now(), false, 0);
                beat = shared.beat();
                on = Some(shared);
            }
            Ok(Say::Off) => {
                d.end(clock());
                on = None;
                TROUBLE.store(false, SeqCst);
            }
            Ok(Say::Quit(done)) => {
                drop(d);
                let _ = done.send(());
                return;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
        let Some(shared) = &on else {
            if d.waits() {
                d.search(clock());
                searches = searches.saturating_add(1);
            }
            continue;
        };
        if shared.beat() != beat {
            (beat, alive) = (shared.beat(), Instant::now());
        }
        let down = if alive.elapsed() < DEAD { shared.down() } else { 0.0 };
        if looked.elapsed() >= LOOK || (down > 0.0 && !was_down) {
            looked = Instant::now();
            d.look(clock());
        }
        was_down = down > 0.0;
        d.step(down, shared.values().duck, clock());
        TROUBLE.store(!d.safe(), SeqCst);
    }
}

/// Puts back what an earlier run did not, if there is anything.
pub fn start() {
    let mut at = THREAD.lock().unwrap_or_else(|e| e.into_inner());
    if at.is_none() && file().exists() {
        let (tx, rx) = mpsc::channel();
        // Wakes it for its first search.
        let _ = tx.send(Say::Off);
        if spawn(rx) {
            *at = Some(tx);
        }
    }
}

/// Everything back up, and the thread over. Safe to call more than once.
pub fn stop() {
    let Some(tx) = THREAD.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    let (done, wait) = mpsc::channel();
    if tx.send(Say::Quit(done)).is_ok() {
        let _ = wait.recv_timeout(Duration::from_secs(2));
    }
}

/// What the running mix wants: the output it plays on and where it says how far down, or None.
/// True when the thread has been told.
pub fn want(on: Option<(String, Arc<Shared>)>) -> bool {
    match on {
        Some((output, shared)) => tell(Say::On(output, shared)),
        None => {
            tell(Say::Off);
            true
        }
    }
}

/// The music cannot be turned down, because its volumes could not be written down first.
pub fn trouble() -> bool {
    TROUBLE.load(SeqCst)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::rc::Rc;

    #[derive(Default)]
    struct World {
        /// Key: program, volume, sounding, output.
        all: BTreeMap<String, (String, f32, bool, String)>,
        /// What Windows remembers of each program.
        remembers: BTreeMap<String, f32>,
        disk: Vec<Kept>,
        full: bool,
        blind: bool,
        /// Each volume that was set, and what was on disk by then.
        sets: Vec<(String, f32, Vec<Kept>)>,
        aim: Option<String>,
    }

    #[derive(Clone, Default)]
    struct Fake(Rc<RefCell<World>>);

    impl Fake {
        fn add(&self, key: &str, volume: f32) {
            let id = key.split('#').next().unwrap().to_string();
            let mut w = self.0.borrow_mut();
            let v = w.remembers.get(&id).copied().unwrap_or(volume);
            w.remembers.insert(id.clone(), v);
            w.all.insert(key.into(), (id, v, true, "phones".into()));
        }
        fn hand(&self, key: &str, volume: f32) {
            let mut w = self.0.borrow_mut();
            let s = w.all.get_mut(key).unwrap();
            s.1 = volume;
            let id = s.0.clone();
            w.remembers.insert(id, volume);
        }
        fn at(&self, key: &str) -> f32 {
            self.0.borrow().all[key].1
        }
        fn gone(&self, key: &str) {
            self.0.borrow_mut().all.remove(key);
        }
    }

    impl Sessions for Fake {
        fn aim(&mut self, output: Option<&str>) {
            self.0.borrow_mut().aim = output.map(Into::into);
        }
        fn look(&mut self) -> Option<Vec<Found>> {
            let w = self.0.borrow();
            (!w.blind).then(|| w.all.iter().filter(|(_, s)| w.aim.as_ref().is_none_or(|a| *a == s.3)).map(|(k, s)| Found { key: k.clone(), id: s.0.clone(), sounding: s.2 }).collect())
        }
        fn get(&self, key: &str) -> Option<f32> {
            self.0.borrow().all.get(key).map(|s| s.1)
        }
        fn set(&self, key: &str, to: f32) -> bool {
            let mut w = self.0.borrow_mut();
            let disk = w.disk.clone();
            w.sets.push((key.into(), to, disk));
            let Some(s) = w.all.get_mut(key) else { return false };
            s.1 = to;
            let id = s.0.clone();
            w.remembers.insert(id, to);
            true
        }
    }

    impl Store for Fake {
        fn load(&self) -> Vec<Kept> {
            self.0.borrow().disk.clone()
        }
        fn save(&self, all: &[Kept]) -> bool {
            let mut w = self.0.borrow_mut();
            if !w.full {
                w.disk = all.to_vec();
            }
            !w.full
        }
    }

    fn with(programs: &[(&str, f32)]) -> (Fake, Ducker<Fake, Fake>) {
        let w = Fake::default();
        programs.iter().for_each(|(k, v)| w.add(k, *v));
        let mut d = Ducker::new(w.clone(), w.clone(), 0);
        d.begin("phones", 0);
        (w, d)
    }

    /// Down over a few turns, as the envelope has it.
    fn down(d: &mut Ducker<Fake, Fake>, depth: f32) {
        for i in 0..=5 {
            d.step(depth * i as f32 / 5.0, depth, 0);
        }
    }

    #[test]
    fn everything_comes_down_and_goes_back_to_the_very_same_volume() {
        let (w, mut d) = with(&[("spotify", 0.723_456_7), ("firefox", 1.0), ("quiet", 0.031)]);
        assert!(w.0.borrow().sets.is_empty(), "looking changes nothing");
        for _ in 0..3 {
            down(&mut d, 12.0);
            assert!((w.at("firefox") - from_db(-12.0)).abs() < 1e-4 && (w.at("spotify") - 0.723_456_7 * from_db(-12.0)).abs() < 1e-4);
            for i in (0..=9).rev() {
                d.step(12.0 * i as f32 / 10.0, 12.0, 0);
            }
            assert_eq!((w.at("spotify"), w.at("firefox"), w.at("quiet")), (0.723_456_7, 1.0, 0.031));
        }
        // Nothing was ever lower than what was on disk by then.
        for (key, to, disk) in &w.0.borrow().sets {
            let k = disk.iter().find(|k| k.id == *key).expect("on disk first");
            assert!(k.is_ours(*to) || *to == k.base, "{key} {to} {k:?}");
        }
        down(&mut d, 24.0);
        d.end(0);
        assert_eq!((w.at("spotify"), w.0.borrow().disk.len()), (0.723_456_7, 0));
    }

    #[test]
    fn one_that_starts_in_the_middle_of_a_song_comes_down_too() {
        let (w, mut d) = with(&[("spotify", 0.8)]);
        down(&mut d, 12.0);
        w.add("vlc", 0.5);
        w.0.borrow_mut().all.insert("silent".into(), ("silent".into(), 0.9, false, "phones".into()));
        w.0.borrow_mut().all.insert("tv".into(), ("tv".into(), 0.9, true, "other".into()));
        d.look(0);
        d.step(12.0, 12.0, 0);
        assert!((w.at("vlc") - 0.5 * from_db(-12.0)).abs() < 1e-4);
        assert_eq!((w.at("silent"), w.at("tv")), (0.9, 0.9), "not one that is silent, or on another output");
        d.step(0.0, 12.0, 0);
        assert_eq!((w.at("vlc"), w.at("spotify")), (0.5, 0.8));
    }

    #[test]
    fn a_second_stream_of_a_program_that_is_low_goes_back_with_it() {
        let (w, mut d) = with(&[("firefox#1", 0.8)]);
        down(&mut d, 12.0);
        // Windows starts it as low as the other one is.
        w.add("firefox#2", 1.0);
        assert!(w.at("firefox#2") < 0.3);
        w.0.borrow_mut().all.get_mut("firefox#2").unwrap().2 = false;
        d.look(0);
        d.step(12.0, 12.0, 0);
        assert!(w.at("firefox#2") > 0.15, "not down twice");
        d.step(0.0, 12.0, 0);
        assert_eq!((w.at("firefox#1"), w.at("firefox#2")), (0.8, 0.8));
    }

    #[test]
    fn a_volume_changed_by_hand_stays() {
        let (w, mut d) = with(&[("spotify", 0.8), ("vlc", 0.6)]);
        down(&mut d, 12.0);
        w.hand("spotify", 0.4);
        for i in (0..=5).rev() {
            d.step(12.0 * i as f32 / 5.0, 12.0, 0);
            assert_eq!(w.at("spotify"), 0.4);
        }
        assert_eq!(w.at("vlc"), 0.6);
        // It is what the next song starts from and goes back to.
        down(&mut d, 6.0);
        assert!((w.at("spotify") - 0.4 * from_db(-6.0)).abs() < 1e-4);
        d.step(0.0, 6.0, 0);
        assert_eq!(w.at("spotify"), 0.4);
        // Changed between two phrases, and in the last moment before the end.
        w.hand("vlc", 0.3);
        down(&mut d, 6.0);
        w.hand("spotify", 1.0);
        d.end(0);
        assert_eq!((w.at("vlc"), w.at("spotify")), (0.3, 1.0));
    }

    #[test]
    fn after_a_crash_it_is_put_back_at_the_next_start() {
        let (w, mut d) = with(&[("spotify", 0.8), ("vlc", 0.6), ("firefox", 0.5), ("gone", 0.7)]);
        down(&mut d, 12.0);
        // Nothing more is done, as when the program is killed.
        std::mem::forget(d);
        w.hand("vlc", 0.9);
        w.hand("firefox", 0.01);
        w.gone("gone");
        let mut d = Ducker::new(w.clone(), w.clone(), 60);
        d.search(60);
        assert_eq!((w.at("spotify"), w.at("vlc"), w.at("firefox")), (0.8, 0.9, 0.01), "what somebody chose since then stays");
        assert!(d.waits(), "for the one that is not there");
        w.add("gone", 1.0);
        assert!(w.at("gone") < 0.2);
        d.search(70);
        assert_eq!((w.at("gone"), d.waits(), w.0.borrow().disk.len()), (0.7, false, 0));
        // A crash while nobody sang leaves nothing to do.
        let (w, d) = with(&[("spotify", 0.8)]);
        std::mem::forget(d);
        w.0.borrow_mut().sets.clear();
        Ducker::new(w.clone(), w.clone(), 60).search(60);
        assert!(w.0.borrow().sets.is_empty() && w.0.borrow().disk.is_empty());
    }

    #[test]
    fn a_program_or_a_device_that_goes_while_low_is_waited_for() {
        let (w, mut d) = with(&[("spotify", 0.8)]);
        down(&mut d, 12.0);
        w.gone("spotify");
        d.look(0);
        d.end(0);
        assert!(d.waits() && w.0.borrow().disk.len() == 1);
        // Started again while the mix is on once more, it is right before it is turned down.
        d.begin("phones", 0);
        w.add("spotify", 1.0);
        d.look(0);
        assert_eq!((w.at("spotify"), d.waits()), (0.8, false));
        down(&mut d, 12.0);
        // Forgotten after a month.
        w.gone("spotify");
        d.end(0);
        d.search(MONTH + 1);
        assert!(!d.waits() && w.0.borrow().disk.is_empty());
    }

    #[test]
    fn nothing_is_turned_down_that_could_not_be_written_down() {
        let w = Fake::default();
        w.add("spotify", 0.8);
        w.0.borrow_mut().full = true;
        let mut d = Ducker::new(w.clone(), w.clone(), 0);
        d.begin("phones", 0);
        down(&mut d, 12.0);
        assert!(!d.safe() && w.at("spotify") == 0.8);
        w.0.borrow_mut().full = false;
        d.look(0);
        down(&mut d, 12.0);
        assert!(d.safe() && w.at("spotify") < 0.3);
        // The disk fills up while it is low: what was written still holds, and all goes up.
        w.0.borrow_mut().full = true;
        w.add("vlc", 0.5);
        d.look(0);
        d.step(12.0, 12.0, 0);
        assert_eq!((w.at("spotify"), w.at("vlc")), (0.8, 0.5));
    }

    #[test]
    fn a_windows_that_says_nothing_changes_nothing() {
        let (w, mut d) = with(&[("spotify", 0.8)]);
        down(&mut d, 12.0);
        w.0.borrow_mut().blind = true;
        d.look(0);
        d.step(0.0, 12.0, 0);
        assert_eq!(w.at("spotify"), 0.8);
    }

    #[test]
    fn dropped_for_whatever_reason_it_puts_everything_back() {
        let (w, mut d) = with(&[("spotify", 0.8)]);
        down(&mut d, 24.0);
        drop(d);
        assert_eq!(w.at("spotify"), 0.8);
        let (w, mut d) = with(&[("spotify", 0.8)]);
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            down(&mut d, 24.0);
            panic!("on purpose");
        }));
        assert_eq!(w.at("spotify"), 0.8);
    }

    #[test]
    fn a_depth_changed_while_it_is_low_is_on_disk_first() {
        let (w, mut d) = with(&[("spotify", 0.8)]);
        down(&mut d, 6.0);
        d.step(20.0, 20.0, 0);
        assert!(w.0.borrow().disk[0].is_ours(w.at("spotify")));
        // Shallower again, and killed: still known for ours.
        d.step(3.0, 3.0, 0);
        std::mem::forget(d);
        Ducker::new(w.clone(), w.clone(), 1).search(1);
        assert_eq!(w.at("spotify"), 0.8);
    }

    #[test]
    fn a_broken_file_is_no_reason_to_change_a_volume() {
        let dir = std::env::temp_dir().join(format!("ace-duck-{}", std::process::id()));
        let f = File(dir.join("mic-duck.json"));
        assert!(f.load().is_empty() && f.save(&[]));
        let one = Kept { id: "a".into(), base: 0.723_456_7, low: 0.1, at: 5 };
        assert!(f.save(&[one.clone()]) && f.load() == [one]);
        std::fs::write(&f.0, "[{").unwrap();
        assert!(f.load().is_empty());
        assert!(f.save(&[]) && !f.0.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
