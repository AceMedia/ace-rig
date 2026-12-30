//! Turning the music down while somebody sings, and always back up.
//!
//! The other programs on the output are turned down one by one, by the volumes of Windows' own
//! mixer: the main volume would take the voice down as well. Windows remembers those volumes for
//! each program, so one that is left low stays low. That is the one thing that must not happen,
//! and most of this file is about it:
//!
//! - What a program's volume was is on disk before it is turned down, and stays there until it is
//!   back. Without that, nothing is turned down.
//! - It is put back when the singing ends, when the mix ends however it ends, and at the end of
//!   Ace Rig. After a crash it is put back at the next start.
//! - A program that closed while it was low, or whose device was unplugged, is waited for.
//! - A volume that somebody else changes meanwhile is theirs, and is not touched again. The
//!   volumes given here are never near a whole percent, which is what every mixer gives, so the
//!   two are told apart even after a crash.
//!
//! The audio thread only says how far down the music is to be. All of this is on a thread of its
//! own, which nobody waits for. It also tells the audio thread how loud the others play.

use super::dsp::{from_db, Shared};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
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
    /// Of the program on this output. Windows remembers one volume by this, the last that any of
    /// its streams was given, and a new stream starts with it.
    pub id: String,
    /// It makes sound now.
    pub sounding: bool,
    /// Ace Rig's own, which is never turned down.
    pub ours: bool,
    /// It ended and began again under the same name since the last look.
    pub again: bool,
}

/// Windows' mixer. A stand-in takes its place in the tests.
pub trait Sessions {
    /// Which output is meant from now on.
    fn aim(&mut self, output: &str);
    /// What is there now, on that output or on all of them. None when Windows does not say.
    fn look(&mut self, everywhere: bool) -> Option<Vec<Found>>;
    fn get(&self, key: &str) -> Option<f32>;
    fn set(&self, key: &str, to: f32) -> bool;
    /// How loud the others play now, from 0 to 1, or None where Windows does not say.
    fn peak(&self) -> Option<f32>;
}

/// What is on disk about a stream that is low.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Kept {
    key: String,
    id: String,
    /// Its volume before it was turned down.
    base: f32,
    /// Other streams of the program that were there with it, and so have volumes of their own.
    #[serde(default)]
    others: Vec<String>,
    /// When, in seconds since 1970.
    at: u64,
}

/// The volume to give for this one: a third of a percent or more away from any whole percent.
fn marked(v: f32) -> f32 {
    let percent = v * 100.0;
    (percent.floor() + 0.35 + 0.3 * percent.fract()) / 100.0
}

fn is_marked(v: f32) -> bool {
    (0.33..0.67).contains(&(v * 100.0).fract())
}

/// Whether this volume is one that was given here on the way down from `base`, and not one
/// somebody chose.
fn is_low(v: f32, base: f32) -> bool {
    v < base && v > base * from_db(-DEEPEST) - SAME && is_marked(v)
}

pub trait Store {
    /// None when there is something that cannot be read now.
    fn load(&self) -> Option<Vec<Kept>>;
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
    /// When it was last low.
    low: Option<u64>,
}

impl Held {
    /// It is low, or was a moment ago: a new stream of the same program may still have started
    /// with that volume, and a program that has just closed may have left it behind.
    fn lately(&self, now: u64) -> bool {
        !self.theirs && (self.set < self.base || self.low.is_some_and(|t| now.saturating_sub(t) <= LATELY))
    }
}

const LATELY: u64 = 3;
/// How long something on disk is waited for: a month.
const MONTH: u64 = 30 * 24 * 3600;

pub struct Ducker<S: Sessions, K: Store> {
    sessions: S,
    store: K,
    held: Vec<Held>,
    /// Turned down and gone before they were put back.
    lost: Vec<Kept>,
    /// Each stream of the last look, with its program.
    seen: HashMap<String, String>,
    /// None until it could be read: what is there must not be written over.
    on_disk: Option<Vec<Kept>>,
    /// It is to be down now.
    down: bool,
    /// What is on disk is what it should be.
    safe: bool,
}

impl<S: Sessions, K: Store> Ducker<S, K> {
    pub fn new(sessions: S, store: K, now: u64) -> Self {
        let mut d = Ducker { sessions, store, held: Vec::new(), lost: Vec::new(), seen: HashMap::new(), on_disk: None, down: false, safe: true };
        d.read(now);
        d
    }

    fn read(&mut self, now: u64) {
        if self.on_disk.is_some() {
            return;
        }
        if let Some(all) = self.store.load() {
            self.on_disk = Some(all.clone());
            self.lost.extend(all.into_iter().filter(|k| now.saturating_sub(k.at) < MONTH && (0.0..=1.0).contains(&k.base)));
        }
    }

    /// Something is still to be put back.
    pub fn waits(&self) -> bool {
        !self.lost.is_empty() || self.on_disk.is_none()
    }

    /// Whether what is needed could be written down, which it has to be before anything is turned
    /// down.
    pub fn safe(&self) -> bool {
        self.safe
    }

    pub fn peak(&self) -> Option<f32> {
        self.sessions.peak()
    }

    pub fn begin(&mut self, output: &str, now: u64) {
        self.end(now);
        self.sessions.aim(output);
        self.seen.clear();
        self.look(now);
    }

    fn keep(&self, h: &Held, at: u64) -> Kept {
        let mut others: Vec<String> = self.seen.iter().filter(|(key, id)| **id == h.id && **key != h.key).map(|(key, _)| key.clone()).collect();
        others.sort();
        Kept { key: h.key.clone(), id: h.id.clone(), base: h.base, others, at }
    }

    fn write(&mut self, now: u64) {
        self.read(now);
        let mut all = self.lost.clone();
        all.extend(self.held.iter().filter(|h| !h.theirs && (self.down || h.lately(now))).map(|h| self.keep(h, now)));
        let same = |a: &Kept, b: &Kept| (&a.key, a.base, &a.others) == (&b.key, b.base, &b.others);
        let Some(on_disk) = &mut self.on_disk else {
            self.safe = false;
            return;
        };
        if all.len() == on_disk.len() && all.iter().zip(on_disk.iter()).all(|(a, b)| same(a, b)) {
            self.safe = true;
            return;
        }
        self.safe = self.store.save(&all);
        if self.safe {
            *on_disk = all;
        }
    }

    /// Puts back what was lost and has turned up again, among `found`.
    fn mend(&mut self, found: &[Found]) {
        let (sessions, held) = (&self.sessions, &self.held);
        let known: Vec<String> = self.lost.iter().map(|k| k.key.clone()).collect();
        // The newest first: that is the volume Windows remembers of a program.
        self.lost.reverse();
        self.lost.retain(|k| {
            // The same stream, if it is still there. If not, any of that program that has come
            // since.
            let same = found.iter().any(|f| f.key == k.key);
            let mut left = true;
            for f in found.iter().filter(|f| if same { f.key == k.key } else { f.id == k.id }) {
                if held.iter().any(|h| h.key == f.key) {
                    continue;
                }
                // One that was there with it has a volume of its own, unless it began again and
                // took over the low one.
                if !same && k.others.contains(&f.key) && (known.contains(&f.key) || !sessions.get(&f.key).is_some_and(|v| is_low(v, k.base))) {
                    continue;
                }
                match sessions.get(&f.key) {
                    Some(v) if is_low(v, k.base) => left = !sessions.set(&f.key, k.base) && left,
                    // Somebody has chosen another volume, or it is back already.
                    Some(_) => left = false,
                    None => {}
                }
            }
            left
        });
        self.lost.reverse();
    }

    /// One that began again under its name: what it was given meanwhile went nowhere, and it began
    /// with the low volume of before. That is not somebody's choice.
    fn began_again(&mut self, found: &[Found], now: u64) {
        for f in found.iter().filter(|f| f.again) {
            let Some(h) = self.held.iter_mut().find(|h| h.key == f.key) else { continue };
            if let Some(v) = self.sessions.get(&f.key).filter(|v| h.lately(now) && is_low(*v, h.base)) {
                (h.set, h.low) = (v, Some(now));
            }
        }
    }

    /// Sees who plays now: every half second, so that a program that starts in the middle of a
    /// song comes down too.
    pub fn look(&mut self, now: u64) {
        let Some(found) = self.sessions.look(false) else { return };
        self.began_again(&found, now);
        self.mend(&found);
        for f in &found {
            if self.held.iter().any(|h| h.key == f.key) {
                continue;
            }
            let Some(v) = self.sessions.get(&f.key) else { continue };
            // A new stream of a program that is low starts as low. What it goes back to is what
            // the other one goes back to: the one it is most like, if there are several.
            let near = |h: &&Held| ((h.set - v).abs() * 1e6) as u32;
            let from = self.held.iter().filter(|h| h.id == f.id && h.lately(now) && is_low(v, h.base)).min_by_key(near).map(|h| h.base);
            let base = from.filter(|_| !self.seen.contains_key(&f.key));
            if f.ours {
                if let Some(base) = base {
                    self.sessions.set(&f.key, base);
                }
            } else if base.is_some() || f.sounding {
                self.held.push(Held { key: f.key.clone(), id: f.id.clone(), base: base.unwrap_or(v), set: v, theirs: false, low: base.map(|_| now) });
            }
        }
        let (stay, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut self.held).into_iter().partition(|h| found.iter().any(|f| f.key == h.key));
        self.held = stay;
        for h in gone {
            self.lose(h, now);
        }
        self.seen = found.into_iter().map(|f| (f.key, f.id)).collect();
        self.write(now);
    }

    /// One that has gone took its low volume with it, unless another stream of the same program is
    /// put back after it: then that is the volume Windows remembers.
    fn lose(&mut self, h: Held, now: u64) {
        if h.lately(now) && !self.held.iter().any(|o| o.id == h.id && !o.theirs && o.low.is_some()) {
            self.lost.retain(|k| k.key != h.key);
            self.lost.push(self.keep(&h, now));
        }
    }

    /// The music is to be `down` dB down now.
    pub fn step(&mut self, down: f32, now: u64) {
        let down = if down.is_finite() { down.clamp(0.0, DEEPEST) } else { 0.0 };
        let mut changed = self.down != (down > 0.0);
        self.down = down > 0.0;
        for h in &mut self.held {
            let Some(v) = self.sessions.get(&h.key) else { continue };
            if (v - h.set).abs() > SAME {
                (h.base, h.set, h.theirs, h.low) = (v, v, self.down, None);
                changed = true;
            } else if !self.down && h.theirs {
                h.theirs = false;
            }
        }
        if changed && self.down {
            self.write(now);
        }
        // What could not be written down is not turned down, and what is down goes back up.
        let gain = if self.safe { from_db(-down) } else { 1.0 };
        for h in &mut self.held {
            let low = marked(h.base * gain);
            let to = if gain == 1.0 || h.theirs || low >= h.base { h.base } else { low };
            if to < h.base {
                h.low = Some(now);
            }
            if to != h.set && (to == h.base || (to - h.set).abs() > 0.0005) && self.sessions.set(&h.key, to) {
                h.set = to;
            }
        }
    }

    /// Everything back as it was, now.
    pub fn end(&mut self, now: u64) {
        // Twice, for one that starts in between with the low volume of another.
        for _ in 0..2 {
            if !self.held.is_empty() {
                self.look(now);
                self.step(0.0, now);
            }
        }
        for h in std::mem::take(&mut self.held) {
            // Back and still there. All others are waited for.
            if h.set != h.base || self.sessions.get(&h.key).is_none() {
                self.lose(h, now);
            }
        }
        self.write(now);
    }

    /// Looks on every output for what is still to be put back.
    pub fn search(&mut self, now: u64) {
        self.read(now);
        self.lost.retain(|k| now.saturating_sub(k.at) < MONTH);
        if let Some(found) = self.sessions.look(true) {
            self.began_again(&found, now);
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
    fn load(&self) -> Option<Vec<Kept>> {
        match std::fs::read_to_string(&self.0) {
            // It is written whole, so what makes no sense is not from here.
            Ok(t) => Some(serde_json::from_str(&t).unwrap_or_default()),
            Err(e) => matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::InvalidData).then(Vec::new),
        }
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

type Thread = (mpsc::Sender<Say>, std::thread::JoinHandle<()>);
static THREAD: Mutex<Option<Thread>> = Mutex::new(None);
/// Ace Rig is on its way out, and nothing starts any more.
static OVER: AtomicBool = AtomicBool::new(false);
static TROUBLE: AtomicBool = AtomicBool::new(false);

/// How often the volumes are moved, and how often it looks who plays.
const TURN: Duration = Duration::from_millis(15);
const LOOK: Duration = Duration::from_millis(500);
const SEARCH: Duration = Duration::from_secs(5);
/// An audio thread that is silent for this long is not saying that anybody sings.
const DEAD: Duration = Duration::from_millis(300);

fn file() -> PathBuf {
    crate::data_dir().join("mic-duck.json")
}

fn tell(say: Say) -> bool {
    let mut at = THREAD.lock().unwrap_or_else(|e| e.into_inner());
    let say = match &*at {
        Some((tx, _)) => match tx.send(say) {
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
    *at = spawn(rx).map(|thread| (tx, thread));
    at.is_some()
}

#[cfg(windows)]
fn spawn(rx: mpsc::Receiver<Say>) -> Option<std::thread::JoinHandle<()>> {
    std::thread::Builder::new()
        .name("mic-mix-duck".into())
        .spawn(move || {
            let _com = super::os::Com::new();
            run(Ducker::new(super::sessions::Mixer::default(), File(file()), clock()), rx);
        })
        .ok()
}

#[cfg(not(windows))]
fn spawn(_rx: mpsc::Receiver<Say>) -> Option<std::thread::JoinHandle<()>> {
    None
}

/// The mix it works for. However this ends, the audio thread is told that nobody listens to the
/// others any more.
struct For(Arc<Shared>);

impl Drop for For {
    fn drop(&mut self) {
        self.0.hear(None);
    }
}

fn run<S: Sessions, K: Store>(mut d: Ducker<S, K>, rx: mpsc::Receiver<Say>) {
    let mut on: Option<For> = None;
    let mut searched = Instant::now();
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
                on = Some(For(shared));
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
        let Some(For(shared)) = &on else {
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
        shared.hear(d.peak());
        if looked.elapsed() >= LOOK || (down > 0.0 && !was_down) {
            looked = Instant::now();
            d.look(clock());
        }
        was_down = down > 0.0;
        d.step(down, clock());
        // What was lost may turn up on another output.
        if d.waits() && searched.elapsed() >= SEARCH {
            searched = Instant::now();
            d.search(clock());
        }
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
        *at = spawn(rx).map(|thread| (tx, thread));
    }
}

/// Everything back up, and the thread over. Safe to call more than once.
pub fn stop() {
    OVER.store(true, SeqCst);
    let Some((tx, _)) = THREAD.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    let (done, wait) = mpsc::channel();
    if tx.send(Say::Quit(done)).is_ok() {
        let _ = wait.recv_timeout(Duration::from_secs(2));
    }
}

/// What the running mix wants: the output it plays on and where it says how far down, or None.
/// True when the thread has been told.
pub fn want(on: Option<(String, Arc<Shared>)>) -> bool {
    if OVER.load(SeqCst) {
        return true;
    }
    match on {
        Some((output, shared)) => tell(Say::On(output, shared)),
        None => {
            tell(Say::Off);
            true
        }
    }
}

/// The thread is there. It is not if it failed, which put all volumes back.
pub fn alive() -> bool {
    OVER.load(SeqCst) || THREAD.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|(_, t)| !t.is_finished())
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

    struct One {
        id: String,
        volume: f32,
        sounding: bool,
        output: String,
        ours: bool,
        again: bool,
    }

    #[derive(Default)]
    struct World {
        all: BTreeMap<String, One>,
        /// What Windows remembers of each program.
        remembers: BTreeMap<String, f32>,
        disk: Vec<Kept>,
        full: bool,
        locked: bool,
        blind: bool,
        /// Volumes cannot be set, as on a device that is going.
        stuck: bool,
        /// Each volume that was set, and what was on disk by then.
        sets: Vec<(String, f32, Vec<Kept>)>,
        aim: String,
    }

    #[derive(Clone, Default)]
    struct Fake(Rc<RefCell<World>>);

    impl Fake {
        /// `spotify#2` is the second stream of `spotify`. It starts as loud as Windows remembers,
        /// or at `volume`.
        fn add(&self, key: &str, volume: f32) {
            let id = key.split('#').next().unwrap().to_string();
            let mut w = self.0.borrow_mut();
            let volume = *w.remembers.entry(id.clone()).or_insert(volume);
            w.all.insert(key.into(), One { id, volume, sounding: true, output: "phones".into(), ours: false, again: false });
        }
        fn with(&self, key: &str, f: impl FnOnce(&mut One)) {
            f(self.0.borrow_mut().all.get_mut(key).unwrap());
        }
        fn hand(&self, key: &str, volume: f32) {
            let mut w = self.0.borrow_mut();
            let s = w.all.get_mut(key).unwrap();
            s.volume = volume;
            let id = s.id.clone();
            w.remembers.insert(id, volume);
        }
        fn at(&self, key: &str) -> f32 {
            self.0.borrow().all[key].volume
        }
        fn gone(&self, key: &str) {
            self.0.borrow_mut().all.remove(key);
        }
        fn disk(&self) -> usize {
            self.0.borrow().disk.len()
        }
        /// As after a crash and a new start.
        fn again(&self, now: u64) -> Ducker<Fake, Fake> {
            let mut d = Ducker::new(self.clone(), self.clone(), now);
            d.search(now);
            d
        }
    }

    impl Sessions for Fake {
        fn aim(&mut self, output: &str) {
            self.0.borrow_mut().aim = output.into();
        }
        fn look(&mut self, everywhere: bool) -> Option<Vec<Found>> {
            let w = self.0.borrow();
            (!w.blind).then(|| w.all.iter().filter(|(_, s)| everywhere || w.aim == s.output).map(|(k, s)| Found { key: k.clone(), id: s.id.clone(), sounding: s.sounding, ours: s.ours, again: s.again }).collect())
        }
        fn get(&self, key: &str) -> Option<f32> {
            self.0.borrow().all.get(key).map(|s| s.volume)
        }
        fn set(&self, key: &str, to: f32) -> bool {
            let mut w = self.0.borrow_mut();
            if w.stuck {
                return false;
            }
            let disk = w.disk.clone();
            w.sets.push((key.into(), to, disk));
            let Some(s) = w.all.get_mut(key) else { return false };
            s.volume = to;
            let id = s.id.clone();
            w.remembers.insert(id, to);
            true
        }
        fn peak(&self) -> Option<f32> {
            None
        }
    }

    impl Store for Fake {
        fn load(&self) -> Option<Vec<Kept>> {
            let w = self.0.borrow();
            (!w.locked).then(|| w.disk.clone())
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
    fn down(d: &mut Ducker<Fake, Fake>, depth: f32, now: u64) {
        for i in 0..=5 {
            d.step(depth * i as f32 / 5.0, now);
        }
    }

    fn near(a: f32, base: f32, db: f32) -> bool {
        (a - base * from_db(-db)).abs() < 0.005
    }

    #[test]
    fn a_volume_given_here_is_never_one_that_somebody_chose() {
        for percent in 0..=100 {
            assert!(!is_marked(percent as f32 / 100.0), "{percent}");
        }
        let mut last = 0.0;
        for i in 0..=10_000 {
            let v = i as f32 / 10_000.0;
            assert!(is_marked(marked(v)) && (marked(v) - v).abs() < 0.0036 && marked(v) >= last, "{v}");
            last = marked(v);
        }
    }

    #[test]
    fn everything_comes_down_and_goes_back_to_the_very_same_volume() {
        let (w, mut d) = with(&[("spotify", 0.723_456_7), ("firefox", 1.0), ("quiet", 0.031), ("off", 0.0)]);
        assert!(w.0.borrow().sets.is_empty() && w.disk() == 0, "looking changes nothing");
        for t in 0..3 {
            down(&mut d, 12.0, t * 10);
            assert!(near(w.at("firefox"), 1.0, 12.0) && near(w.at("spotify"), 0.723_456_7, 12.0));
            for i in (0..=9).rev() {
                d.step(12.0 * i as f32 / 10.0, t * 10 + 1);
            }
            assert_eq!((w.at("spotify"), w.at("firefox"), w.at("quiet"), w.at("off")), (0.723_456_7, 1.0, 0.031, 0.0));
            // Once it has been back for a while there is nothing to go back to.
            d.look(t * 10 + 9);
            assert_eq!(w.disk(), 0);
        }
        // Nothing was ever low that was not on disk by then.
        for (key, to, disk) in &w.0.borrow().sets {
            let k = disk.iter().find(|k| k.key == *key).expect("on disk first");
            assert!(is_low(*to, k.base) || *to == k.base, "{key} {to} {k:?}");
        }
        down(&mut d, 24.0, 100);
        d.end(100);
        assert_eq!((w.at("spotify"), w.disk()), (0.723_456_7, 0));
    }

    #[test]
    fn one_that_starts_in_the_middle_of_a_song_comes_down_too() {
        let (w, mut d) = with(&[("spotify", 0.8)]);
        down(&mut d, 12.0, 0);
        for key in ["vlc", "silent", "tv", "rig"] {
            w.add(key, 0.5);
        }
        w.with("silent", |s| s.sounding = false);
        w.with("tv", |s| s.output = "other".into());
        w.with("rig", |s| s.ours = true);
        d.look(0);
        d.step(12.0, 0);
        assert!(near(w.at("vlc"), 0.5, 12.0));
        assert_eq!((w.at("silent"), w.at("tv"), w.at("rig")), (0.5, 0.5, 0.5));
        d.step(0.0, 0);
        assert_eq!((w.at("vlc"), w.at("spotify")), (0.5, 0.8));
    }

    #[test]
    fn a_second_stream_of_a_program_that_is_low_goes_back_with_it() {
        // Found while the others are low, just after they went back, or only at the end.
        for when in 0..3 {
            let (w, mut d) = with(&[("firefox#1", 0.8)]);
            down(&mut d, 12.0, 0);
            w.add("firefox#2", 1.0);
            w.with("firefox#2", |s| s.sounding = false);
            // Ace Rig's own pages may be of the same kind as another program's.
            w.add("firefox#3", 1.0);
            w.with("firefox#3", |s| s.ours = true);
            assert!(near(w.at("firefox#2"), 0.8, 12.0));
            match when {
                0 => {
                    d.look(0);
                    d.step(12.0, 0);
                    assert!(near(w.at("firefox#2"), 0.8, 12.0), "not down twice");
                    d.step(0.0, 1);
                }
                1 => {
                    d.step(0.0, 1);
                    d.look(1);
                    d.step(0.0, 1);
                }
                _ => d.end(1),
            }
            assert_eq!((w.at("firefox#1"), w.at("firefox#2"), w.at("firefox#3")), (0.8, 0.8, 0.8), "{when}");
        }
    }

    #[test]
    fn streams_of_one_program_keep_their_own_volumes() {
        let two = || {
            let (w, mut d) = with(&[("game#a", 0.8), ("game#b", 0.3)]);
            w.hand("game#b", 0.3);
            d.end(0);
            d.begin("phones", 0);
            down(&mut d, 12.0, 0);
            (w, d)
        };
        let (w, d) = two();
        std::mem::forget(d);
        w.again(9);
        assert_eq!((w.at("game#a"), w.at("game#b"), w.disk()), (0.8, 0.3, 0), "after a crash");
        // One of them closes while it is low. The other stays down, and goes back to its own.
        let (w, mut d) = two();
        w.gone("game#b");
        d.look(1);
        d.step(12.0, 1);
        assert!(near(w.at("game#a"), 0.8, 12.0));
        d.step(0.0, 2);
        d.look(2);
        assert_eq!(w.at("game#a"), 0.8);
        d.look(9);
        assert!(!d.waits() && w.disk() == 0 && w.0.borrow().remembers["game"] == 0.8);
    }

    #[test]
    fn a_volume_changed_by_hand_stays() {
        let (w, mut d) = with(&[("spotify", 0.8), ("vlc", 0.6)]);
        down(&mut d, 12.0, 0);
        w.hand("spotify", 0.4);
        for i in (0..=5).rev() {
            d.step(12.0 * i as f32 / 5.0, 0);
            assert_eq!(w.at("spotify"), 0.4);
        }
        assert_eq!(w.at("vlc"), 0.6);
        // It is what the next song starts from and goes back to.
        down(&mut d, 6.0, 1);
        assert!(near(w.at("spotify"), 0.4, 6.0));
        d.step(0.0, 1);
        assert_eq!(w.at("spotify"), 0.4);
        // Changed between two phrases, and in the last moment before the end.
        w.hand("vlc", 0.3);
        down(&mut d, 6.0, 2);
        w.hand("spotify", 1.0);
        d.end(2);
        assert_eq!((w.at("vlc"), w.at("spotify"), w.disk()), (0.3, 1.0, 0));
    }

    #[test]
    fn after_a_crash_it_is_put_back_at_the_next_start() {
        // Killed at every point of the way down and up.
        for at in 1..=10 {
            let (w, mut d) = with(&[("spotify", 0.8), ("vlc", 0.6), ("firefox", 0.5), ("gone", 0.7)]);
            down(&mut d, 12.0, 0);
            d.step(1.2 * at as f32, 0);
            std::mem::forget(d);
            // What somebody chose since then stays, also between the two volumes.
            w.hand("vlc", 0.4);
            w.hand("firefox", 0.9);
            w.gone("gone");
            // Killed once more before anything was found.
            std::mem::forget(Ducker::new(w.clone(), w.clone(), 30));
            let mut d = w.again(60);
            assert_eq!((w.at("spotify"), w.at("vlc"), w.at("firefox")), (0.8, 0.4, 0.9));
            assert!(d.waits(), "for the one that is not there");
            w.add("gone", 1.0);
            assert!(w.at("gone") < 0.7);
            d.search(70);
            assert_eq!((w.at("gone"), d.waits(), w.disk()), (0.7, false, 0));
        }
        // A crash while nobody sang leaves nothing to do, whatever was chosen since.
        let (w, d) = with(&[("spotify", 0.8)]);
        std::mem::forget(d);
        w.hand("spotify", 0.5);
        w.0.borrow_mut().sets.clear();
        w.again(60);
        assert!(w.0.borrow().sets.is_empty() && w.at("spotify") == 0.5);
    }

    #[test]
    fn a_program_or_a_device_that_goes_while_low_is_waited_for() {
        let (w, mut d) = with(&[("spotify", 0.8)]);
        down(&mut d, 12.0, 0);
        w.gone("spotify");
        d.look(0);
        d.end(0);
        assert!(d.waits() && w.disk() == 1);
        // Started again while the mix is on once more, it is right before it is turned down.
        d.begin("phones", 0);
        w.add("spotify", 1.0);
        d.look(0);
        assert_eq!((w.at("spotify"), d.waits()), (0.8, false));
        // The mix moves to another output. The first comes back, and is put right from there.
        down(&mut d, 12.0, 5);
        let low = w.at("spotify");
        w.gone("spotify");
        d.begin("speakers", 5);
        w.add("spotify", 1.0);
        assert_eq!(w.at("spotify"), low);
        d.look(6);
        d.search(6);
        assert_eq!((w.at("spotify"), d.waits()), (0.8, false));
        // Opened again and changed by hand before it was found, it is left alone.
        d.begin("phones", 10);
        down(&mut d, 12.0, 10);
        w.gone("spotify");
        d.end(10);
        w.add("spotify", 1.0);
        w.hand("spotify", 0.5);
        d.search(11);
        assert_eq!((w.at("spotify"), d.waits()), (0.5, false));
        // Closed in the moment after it went back, it is not taken for granted either.
        d.begin("phones", 20);
        down(&mut d, 12.0, 20);
        d.step(0.0, 20);
        w.gone("spotify");
        d.look(20);
        w.0.borrow_mut().remembers.insert("spotify".into(), marked(0.2));
        w.add("spotify", 1.0);
        d.look(21);
        assert_eq!(w.at("spotify"), 0.5);
        // Forgotten after a month.
        down(&mut d, 12.0, 30);
        w.gone("spotify");
        d.end(30);
        d.search(MONTH + 31);
        assert!(!d.waits() && w.disk() == 0);
    }

    #[test]
    fn a_device_that_takes_its_time_to_go_is_not_forgotten() {
        let (w, mut d) = with(&[("spotify", 0.8)]);
        down(&mut d, 12.0, 0);
        w.0.borrow_mut().stuck = true;
        for now in 1..20 {
            d.step(0.0, now);
            d.look(now);
        }
        assert_eq!(w.disk(), 1);
        w.0.borrow_mut().blind = true;
        d.end(5_000);
        assert_eq!(w.disk(), 1);
        (w.0.borrow_mut().stuck, w.0.borrow_mut().blind) = (false, false);
        d.search(5_001);
        assert_eq!((w.at("spotify"), w.disk()), (0.8, 0));
    }

    #[test]
    fn two_streams_that_go_together_both_come_back_to_their_own() {
        let (w, mut d) = with(&[("game#a", 0.8), ("game#b", 0.3)]);
        w.hand("game#b", 0.3);
        d.step(0.0, 0);
        down(&mut d, 12.0, 1);
        let low = (w.at("game#a"), w.at("game#b"));
        let gone = std::mem::take(&mut w.0.borrow_mut().all);
        d.look(1);
        d.end(1);
        assert_eq!(w.disk(), 2);
        w.0.borrow_mut().all = gone;
        assert_eq!((w.at("game#a"), w.at("game#b")), low);
        d.search(9);
        assert_eq!((w.at("game#a"), w.at("game#b"), w.disk()), (0.8, 0.3, 0));
    }

    #[test]
    fn a_stream_that_was_there_all_along_says_nothing_about_one_that_went() {
        // Also after a crash, when only the file knows.
        for (crash, again) in [(false, false), (true, false), (false, true), (true, true)] {
            let (w, mut d) = with(&[("game#a", 0.8), ("game#b", 0.8)]);
            w.with("game#b", |s| s.sounding = false);
            d.end(0);
            d.begin("phones", 0);
            down(&mut d, 12.0, 0);
            w.gone("game#a");
            let mut d = if crash {
                std::mem::forget(d);
                w.again(5)
            } else {
                d.look(1);
                d.search(5);
                d
            };
            assert!(d.waits() && w.at("game#b") == 0.8);
            // Unless it began again, with the volume that the other left behind.
            if again {
                w.gone("game#b");
                w.add("game#b", 1.0);
                assert!(w.at("game#b") < 0.3);
                d.search(6);
                assert_eq!((w.at("game#b"), d.waits()), (0.8, false));
                continue;
            }
            w.add("game#c", 1.0);
            assert!(w.at("game#c") < 0.3);
            d.search(6);
            assert_eq!((w.at("game#c"), d.waits()), (0.8, false));
        }
    }

    #[test]
    fn a_stream_that_began_again_under_its_name_goes_back_too() {
        let (w, mut d) = with(&[("spotify", 0.8)]);
        down(&mut d, 12.0, 0);
        let low = w.at("spotify");
        d.step(0.0, 1);
        // All of that went to the old one, and the new one is still low.
        // Whichever look sees it first.
        for everywhere in [false, true] {
            w.with("spotify", |s| (s.volume, s.again) = (low, true));
            if everywhere { d.search(1) } else { d.look(1) }
            w.with("spotify", |s| s.again = false);
            d.step(0.0, 1);
            assert_eq!(w.at("spotify"), 0.8);
        }
    }

    #[test]
    fn nothing_is_turned_down_that_could_not_be_written_down() {
        let w = Fake::default();
        w.add("spotify", 0.8);
        w.0.borrow_mut().full = true;
        let mut d = Ducker::new(w.clone(), w.clone(), 0);
        d.begin("phones", 0);
        down(&mut d, 12.0, 0);
        assert!(!d.safe() && w.at("spotify") == 0.8);
        w.0.borrow_mut().full = false;
        d.look(0);
        down(&mut d, 12.0, 0);
        assert!(d.safe() && w.at("spotify") < 0.3);
        // The disk fills up while it is low: what was written still holds, and all goes up.
        w.0.borrow_mut().full = true;
        w.add("vlc", 0.5);
        d.look(0);
        d.step(12.0, 0);
        assert_eq!((w.at("spotify"), w.at("vlc")), (0.8, 0.5));
    }

    #[test]
    fn a_file_that_cannot_be_read_now_is_not_written_over() {
        let (w, mut d) = with(&[("spotify", 0.8), ("vlc", 0.5)]);
        down(&mut d, 12.0, 0);
        std::mem::forget(d);
        w.0.borrow_mut().locked = true;
        let mut d = Ducker::new(w.clone(), w.clone(), 1);
        assert!(d.waits());
        w.with("spotify", |s| s.output = "other".into());
        d.begin("phones", 1);
        let low = w.at("vlc");
        down(&mut d, 6.0, 1);
        assert_eq!((w.at("vlc"), w.disk(), d.safe()), (low, 2, false));
        w.0.borrow_mut().locked = false;
        d.step(0.0, 2);
        d.end(2);
        d.search(2);
        assert_eq!((w.at("spotify"), w.at("vlc")), (0.8, 0.5));
    }

    #[test]
    fn a_windows_that_says_nothing_changes_nothing() {
        let (w, mut d) = with(&[("spotify", 0.8)]);
        down(&mut d, 12.0, 0);
        w.0.borrow_mut().blind = true;
        d.look(0);
        d.step(0.0, 0);
        assert_eq!(w.at("spotify"), 0.8);
        down(&mut d, 12.0, 5);
        d.end(5);
        assert_eq!(w.at("spotify"), 0.8);
    }

    #[test]
    fn dropped_for_whatever_reason_it_puts_everything_back() {
        let (w, mut d) = with(&[("spotify", 0.8)]);
        down(&mut d, 24.0, 0);
        drop(d);
        assert_eq!(w.at("spotify"), 0.8);
        let (w, mut d) = with(&[("spotify", 0.8)]);
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            down(&mut d, 24.0, 0);
            panic!("on purpose");
        }));
        assert_eq!(w.at("spotify"), 0.8);
    }

    #[test]
    fn a_broken_file_is_no_reason_to_change_a_volume() {
        let dir = std::env::temp_dir().join(format!("ace-duck-{}", std::process::id()));
        let f = File(dir.join("mic-duck.json"));
        assert!(f.load() == Some(vec![]) && f.save(&[]));
        let one = Kept { key: "a#1".into(), id: "a".into(), base: 0.723_456_7, others: vec!["a#2".into()], at: 5 };
        assert!(f.save(&[one.clone()]) && f.load() == Some(vec![one]));
        std::fs::write(&f.0, "[{").unwrap();
        assert_eq!(f.load(), Some(vec![]));
        assert!(f.save(&[]) && !f.0.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}