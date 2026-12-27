//! Brightness and contrast of the screens themselves.
//!
//! An external screen is asked over its cable (DDC/CI) through Windows' monitor configuration
//! calls, a laptop's own panel through WMI. Both are slow, and some screens answer late, wrongly
//! or never. So each screen has a thread of its own that nobody waits for longer than they say,
//! writes come a few times a second at most, and only the newest value counts. A screen that
//! fails twice is left alone until someone asks to look again.
//!
//! Never used: the calls that save settings in the screen for good, reset it, or change its
//! input or power.

use crate::{modes, quick};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, WebviewWindow};

#[derive(Deserialize, Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum What {
    Brightness,
    Contrast,
}
const BOTH: [What; 2] = [What::Brightness, What::Contrast];

/// In the screen's own numbers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level {
    pub min: u32,
    pub now: u32,
    pub max: u32,
}

impl Level {
    /// None where the screen gives a range that nothing can be set in.
    fn sound(self) -> Option<Level> {
        (self.max > self.min).then(|| Level { now: self.now.clamp(self.min, self.max), ..self })
    }
    fn at(&self, percent: u32) -> u32 {
        self.min + (((self.max - self.min) as u64 * percent.min(100) as u64 + 50) / 100) as u32
    }
    fn percent(&self, value: u32) -> u32 {
        let whole = (self.max - self.min) as u64;
        (((value.clamp(self.min, self.max) - self.min) as u64 * 100 + whole / 2) / whole) as u32
    }
}

/// One screen. Any call may take seconds.
pub trait Screen: Send {
    fn read(&mut self, what: What) -> Result<Level, String>;
    fn write(&mut self, what: What, value: u32) -> Result<(), String>;
    /// Why neither can be read, for the user.
    fn why_not(&mut self) -> String;
}

pub struct Found {
    /// The same for the same screen on the same socket, also after a restart.
    pub id: String,
    pub name: String,
    pub laptop: bool,
    pub screen: Box<dyn Screen>,
}

/// Where the screens come from. A stand-in takes its place in the tests.
pub trait Wires: Send + Sync {
    /// Changes when screens come or go, and after a sleep. Cheap: asks no screen.
    fn mark(&self) -> String;
    fn list(&self) -> Vec<Found>;
}

#[derive(Clone, Copy)]
pub struct Pace {
    /// Between two writes to one screen.
    write: Duration,
    /// From the last write to reading back.
    settle: Duration,
    /// After this a screen counts as not answering.
    stuck: Duration,
}
const PACE: Pace = Pace { write: Duration::from_millis(250), settle: Duration::from_millis(350), stuck: Duration::from_secs(4) };

/// A value to set, and when the user asked for it. None when a mode did.
type Want = (u32, Option<Instant>);
/// Called when something is known: the screen, and when the user asked for the brightness it has
/// just been given.
type Told = Arc<dyn Fn(&str, Option<Instant>) + Send + Sync>;

// ---------- one screen ----------

#[derive(Default)]
struct State {
    levels: [Option<Level>; 2],
    /// The newest value asked for.
    want: [Option<Want>; 2],
    /// The value that is on its way to the screen.
    going: [Option<u32>; 2],
    /// To be read, or read again.
    read: bool,
    /// It has been read once.
    known: bool,
    busy: Option<Instant>,
    wrote: Option<Instant>,
    looked: Option<Instant>,
    fails: u32,
    /// Left alone until asked again.
    resting: bool,
    note: String,
    closed: bool,
}

impl State {
    /// What it was last asked to be, until that is there.
    fn heading(&self, what: What) -> Option<u32> {
        self.want[what as usize].map(|w| w.0).or(self.going[what as usize])
    }
}

struct Lane {
    id: String,
    name: String,
    laptop: bool,
    state: Mutex<State>,
    bell: Condvar,
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

enum Job {
    Read,
    Write(What, u32, Option<Instant>),
}

const TWICE: u32 = 2;

impl Lane {
    fn begin(f: Found, pace: Pace, told: Told, want: [Option<Want>; 2]) -> Arc<Lane> {
        let lane = Arc::new(Lane { id: f.id, name: f.name, laptop: f.laptop, state: Mutex::new(State { read: true, want, ..State::default() }), bell: Condvar::new() });
        let (mine, screen) = (lane.clone(), f.screen);
        std::thread::spawn(move || mine.run(screen, pace, told));
        lane
    }

    /// Sleeps until there is something to do. None when the lane is closed.
    fn next(&self, pace: Pace) -> Option<Job> {
        let mut s = locked(&self.state);
        s.busy = None;
        self.bell.notify_all();
        loop {
            if s.closed {
                return None;
            }
            let since = s.wrote.map_or(Duration::MAX, |w| w.elapsed());
            let wanted = BOTH.into_iter().find(|w| s.want[*w as usize].is_some()).filter(|_| s.known);
            let (job, wait) = match wanted {
                Some(_) if since < pace.write => (None, pace.write - since),
                Some(w) => {
                    let (value, user) = s.want[w as usize].take().unwrap_or_default();
                    s.going[w as usize] = Some(value);
                    (Some(Job::Write(w, value, user)), Duration::ZERO)
                }
                None if s.read && since < pace.settle => (None, pace.settle - since),
                None if s.read => {
                    s.read = false;
                    (Some(Job::Read), Duration::ZERO)
                }
                None => (None, Duration::from_secs(3600)),
            };
            if job.is_some() {
                s.busy = Some(Instant::now());
                return job;
            }
            s = self.bell.wait_timeout(s, wait).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    fn run(&self, mut screen: Box<dyn Screen>, pace: Pace, told: Told) {
        while let Some(job) = self.next(pace) {
            let mut by_user = None;
            match job {
                Job::Read => self.look(screen.as_mut()),
                Job::Write(what, value, user) => {
                    let done = screen.write(what, value);
                    let mut s = locked(&self.state);
                    s.wrote = Some(Instant::now());
                    s.going[what as usize] = None;
                    match done {
                        Ok(()) => {
                            s.fails = 0;
                            s.note.clear();
                            s.read = true;
                            if let Some(l) = s.levels[what as usize].as_mut() {
                                l.now = value;
                            }
                            by_user = user.filter(|_| what == What::Brightness);
                        }
                        Err(why) => {
                            // Once more, unless something newer is waiting anyway.
                            s.want[what as usize].get_or_insert((value, user));
                            self.failed(&mut s, &why);
                        }
                    }
                }
            }
            told(&self.id, by_user);
        }
    }

    /// Reads again what may be old: the screen's own buttons change it too.
    fn renew(&self, older: Duration) {
        let mut s = locked(&self.state);
        if s.known && !s.resting && s.looked.is_none_or(|l| l.elapsed() > older) {
            s.read = true;
            self.bell.notify_all();
        }
    }

    fn look(&self, screen: &mut dyn Screen) {
        let known = {
            let mut s = locked(&self.state);
            s.looked = Some(Instant::now());
            s.known
        };
        let mut got = BOTH.map(|w| screen.read(w));
        if !known {
            // The first question after a sleep or a new cable often goes unanswered.
            for w in BOTH {
                if got[w as usize].is_err() {
                    got[w as usize] = screen.read(w);
                }
            }
            let levels = got.map(|r| r.ok().and_then(Level::sound));
            let note = if levels == [None, None] { screen.why_not() } else { String::new() };
            let mut s = locked(&self.state);
            (s.levels, s.known, s.resting) = (levels, true, !note.is_empty());
            if s.resting {
                s.want = [None, None];
            }
            s.note = note;
            return;
        }
        let mut s = locked(&self.state);
        let mut why = None;
        for (w, r) in BOTH.into_iter().zip(got) {
            // One that was never offered is no failure.
            let Some(old) = s.levels[w as usize] else { continue };
            match r.map(|l| l.sound()) {
                Ok(Some(l)) => s.levels[w as usize] = Some(l),
                Ok(None) => s.levels[w as usize] = Some(old),
                Err(e) => why = Some(e),
            }
        }
        match why {
            Some(e) => {
                s.read = true;
                s.wrote = Some(Instant::now());
                self.failed(&mut s, &e);
            }
            None => s.fails = 0,
        }
    }

    fn failed(&self, s: &mut State, why: &str) {
        s.fails += 1;
        if s.fails >= TWICE {
            (s.resting, s.read, s.want) = (true, false, [None, None]);
            s.note = format!("{} did not answer twice, so it is left alone until you look again. {why}", self.name).trim_end().to_string();
        }
    }

    /// Asks for a value. Answers at once: the thread sees to it.
    fn want(&self, what: What, user: Option<Instant>, value: impl FnOnce(&Level, u32) -> u32) -> Result<(), String> {
        let mut s = locked(&self.state);
        if s.resting {
            return Err(s.note.clone());
        }
        let Some(l) = s.levels[what as usize] else { return Err(format!("{} does not offer this.", self.name)) };
        let from = s.heading(what).unwrap_or(l.now);
        s.want[what as usize] = Some((value(&l, from).clamp(l.min, l.max), user));
        self.bell.notify_all();
        Ok(())
    }

    fn stuck(&self, pace: Pace) -> bool {
        locked(&self.state).busy.is_some_and(|b| b.elapsed() > pace.stuck)
    }

    /// Waits until nothing is left to do, for as long as it says at most.
    fn settled(&self, limit: Duration) -> bool {
        let begun = Instant::now();
        let mut s = locked(&self.state);
        while s.read || s.busy.is_some() || s.want.iter().any(Option::is_some) {
            let left = limit.saturating_sub(begun.elapsed());
            if left.is_zero() {
                return false;
            }
            s = self.bell.wait_timeout(s, left).unwrap_or_else(|e| e.into_inner()).0;
        }
        true
    }

    fn close(&self) -> [Option<Want>; 2] {
        let mut s = locked(&self.state);
        s.closed = true;
        self.bell.notify_all();
        std::mem::take(&mut s.want)
    }

    fn view(&self, pace: Pace) -> View {
        let stuck = self.stuck(pace);
        let s = locked(&self.state);
        let show = |w: What| s.levels[w as usize].map(|l| Shown { percent: l.percent(s.heading(w).unwrap_or(l.now)), min: l.min, max: l.max });
        View {
            id: self.id.clone(),
            name: self.name.clone(),
            laptop: self.laptop,
            brightness: show(What::Brightness),
            contrast: show(What::Contrast),
            reading: !s.known && !stuck,
            resting: s.resting || stuck,
            note: if stuck { format!("{} is not answering.", self.name) } else { s.note.clone() },
        }
    }
}

// ---------- all of them ----------

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Shown {
    /// Of the range the screen gives. What was asked for last, or else what the screen last said.
    percent: u32,
    min: u32,
    max: u32,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct View {
    id: String,
    name: String,
    laptop: bool,
    /// None where the screen does not offer it.
    brightness: Option<Shown>,
    contrast: Option<Shown>,
    reading: bool,
    resting: bool,
    note: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Board {
    screens: Vec<View>,
    /// Screens are being looked for, or have not all answered yet.
    reading: bool,
}

struct Desk {
    wires: Box<dyn Wires>,
    pace: Pace,
    told: Told,
    lanes: Mutex<Vec<Arc<Lane>>>,
    /// How the screens were when they were last looked for.
    mark: Mutex<Option<String>>,
    looking: AtomicBool,
}

impl Desk {
    fn new(wires: Box<dyn Wires>, pace: Pace, told: Told) -> Arc<Desk> {
        Arc::new(Desk { wires, pace, told, lanes: Mutex::new(Vec::new()), mark: Mutex::new(None), looking: AtomicBool::new(false) })
    }

    /// Looks for the screens if they changed since, or when asked `again`. One look at a time,
    /// on a thread of its own, since Windows may keep that waiting too.
    fn fresh(self: &Arc<Desk>, again: bool) {
        let mark = self.wires.mark();
        {
            let mut last = locked(&self.mark);
            if !again && last.as_ref() == Some(&mark) || self.looking.swap(true, Ordering::SeqCst) {
                return;
            }
            *last = Some(mark);
        }
        let desk = self.clone();
        std::thread::spawn(move || {
            // Before the old ones are closed, so that a slider is not without its screen.
            let found = desk.wires.list();
            let mut lanes = locked(&desk.lanes);
            let mut old = std::mem::take(&mut *lanes);
            for f in found {
                let at = old.iter().position(|l| l.id == f.id);
                let was = at.map(|i| old.remove(i));
                lanes.push(match was {
                    // A second thread would only get stuck behind it.
                    Some(l) if l.stuck(desk.pace) => l,
                    was => {
                        let want = was.map_or([None, None], |l| l.close());
                        Lane::begin(f, desk.pace, desk.told.clone(), want)
                    }
                });
            }
            old.iter().for_each(|l| {
                l.close();
            });
            drop(lanes);
            desk.looking.store(false, Ordering::SeqCst);
            (desk.told)("", None);
        });
    }

    fn lanes(&self) -> Vec<Arc<Lane>> {
        locked(&self.lanes).clone()
    }

    fn board(&self) -> Board {
        let screens: Vec<View> = self.lanes().iter().map(|l| l.view(self.pace)).collect();
        Board { reading: self.looking.load(Ordering::SeqCst) || screens.iter().any(|s| s.reading), screens }
    }

    /// The screens once they have been found and read, or what there is of them at the limit.
    fn ready(self: &Arc<Desk>, limit: Duration) -> Vec<Arc<Lane>> {
        self.fresh(false);
        let begun = Instant::now();
        while self.looking.load(Ordering::SeqCst) && begun.elapsed() < limit {
            std::thread::sleep(Duration::from_millis(10));
        }
        let lanes = self.lanes();
        for l in &lanes {
            l.settled(limit.saturating_sub(begun.elapsed()));
        }
        lanes
    }

    /// Sets one screen, or every screen that can when `id` is None.
    fn set(&self, id: Option<&str>, what: What, user: bool, value: impl Fn(&Level, u32) -> u32) -> Result<(), String> {
        let user = user.then(Instant::now);
        let lanes = self.lanes();
        let mut why = "None of the screens lets Windows change this.".to_string();
        let mut done = false;
        for l in lanes.iter().filter(|l| id.is_none_or(|id| l.id == id)) {
            match l.want(what, user, &value) {
                Ok(()) => done = true,
                Err(e) => why = e,
            }
        }
        if done {
            Ok(())
        } else {
            Err(why)
        }
    }

    // For the gaming modes, in the screen's own numbers.

    fn read_now(self: &Arc<Desk>, id: &str, limit: Duration) -> Result<u32, String> {
        let lanes = self.ready(limit);
        // A screen that is off or unplugged may be back later.
        let l = lanes.iter().find(|l| l.id == id).ok_or("that screen is not connected now")?;
        {
            // Its own buttons may have changed it since.
            let mut s = locked(&l.state);
            if s.resting {
                return Err(s.note.clone());
            }
            s.read = true;
            l.bell.notify_all();
        }
        if !l.settled(limit) {
            return Err(format!("{} is not answering", l.name));
        }
        let s = locked(&l.state);
        if s.resting {
            return Err(s.note.clone());
        }
        // It offered this once, or nothing would ask. Then no answer means later, never "nothing there".
        s.levels[What::Brightness as usize].map(|v| v.now).ok_or_else(|| format!("{} did not say how bright it is", l.name))
    }

    /// Whether the screens have changed since they were last looked for.
    fn changed(&self) -> bool {
        locked(&self.mark).as_ref() != Some(&self.wires.mark())
    }

    /// Asks everything anew if one of these screens was given up on, or never said how bright it is.
    fn wake(self: &Arc<Desk>, ids: &[String], limit: Duration) {
        let lanes = self.ready(limit);
        let silent = |l: &Arc<Lane>| {
            let s = locked(&l.state);
            s.resting || s.levels[What::Brightness as usize].is_none()
        };
        if lanes.iter().any(|l| ids.contains(&l.id) && silent(l)) {
            self.fresh(true);
            self.ready(limit);
        }
    }

    fn write_now(&self, id: &str, value: u32, limit: Duration) -> Result<(), String> {
        self.set(Some(id), What::Brightness, false, |_, _| value)?;
        let l = self.lanes().into_iter().find(|l| l.id == id).ok_or("that screen is not connected now")?;
        if !l.settled(limit) {
            return Err(format!("{} is not answering", l.name));
        }
        let s = locked(&l.state);
        if s.resting {
            Err(s.note.clone())
        } else {
            Ok(())
        }
    }
}

/// A part of the desktop, for whatever wants a window on one screen and no other.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Place {
    /// The same id its first screen has in the list of screens: it outlasts a restart.
    pub id: String,
    pub name: String,
    /// Left, top, right and bottom of the whole screen, in pixels.
    pub rect: (i32, i32, i32, i32),
    /// The same without the taskbar and whatever else has taken a strip.
    pub work: (i32, i32, i32, i32),
    pub main: bool,
}

/// Every part of the desktop that is there now. Asks no screen anything.
pub fn places() -> Vec<Place> {
    os::places()
}

// ---------- the app's side ----------

static DESK: OnceLock<Arc<Desk>> = OnceLock::new();
const NOT_YET: &str = "Ace Rig has not looked at the screens yet.";

/// Asks no screen anything yet: that waits until something wants to know.
pub fn start(app: &AppHandle) {
    let app = app.clone();
    let told: Told = Arc::new(move |id, by_user| {
        if let Some(at) = by_user {
            // The notes may be in use by a mode that waits for this very screen.
            let (app, item) = (app.clone(), format!("{ITEM}{id}"));
            std::thread::spawn(move || modes::by_hand_at(&app, &[&item], at));
        }
        if let Some(d) = DESK.get() {
            let _ = app.emit("monitors", d.board());
        }
    });
    let _ = DESK.set(Desk::new(os::wires(), PACE, told));
}

async fn off_thread<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

/// What is known now. The rest follows as the event "monitors". `again` asks every screen anew.
#[tauri::command]
pub async fn monitors_state(again: bool) -> Result<Board, String> {
    off_thread(move || {
        let d = DESK.get().ok_or(NOT_YET)?;
        d.fresh(again);
        d.lanes().iter().for_each(|l| l.renew(Duration::from_secs(5)));
        Ok(d.board())
    })
    .await
}

/// `id` None is all screens together, each in its own range.
#[tauri::command]
pub async fn monitors_set(window: WebviewWindow, id: Option<String>, what: What, percent: u32) -> Result<Board, String> {
    quick::from_our_controls(window.label())?;
    off_thread(move || {
        let d = DESK.get().ok_or(NOT_YET)?;
        // Never through an old connection, which may lead to another screen by now.
        if d.changed() {
            d.ready(Duration::from_secs(3));
        }
        d.set(id.as_deref(), what, true, |l, _| l.at(percent))?;
        Ok(d.board())
    })
    .await
}

const STEP: u32 = 10;

/// For the shortcuts: every screen a step brighter or darker. Never waits long.
pub fn step(brighter: bool) -> Result<(), String> {
    let d = DESK.get().ok_or(NOT_YET)?;
    std::thread::spawn(move || {
        d.ready(Duration::from_secs(3));
        let _ = d.set(None, What::Brightness, true, |l, now| one_step(l, now, brighter));
    });
    Ok(())
}

fn one_step(l: &Level, now: u32, brighter: bool) -> u32 {
    let p = l.percent(now);
    l.at(if brighter { p + STEP } else { p.saturating_sub(STEP) })
}

/// The gaming modes note each screen as an item of its own: `screen:` and its id.
pub const ITEM: &str = "screen:";
const MODE_WAIT: Duration = Duration::from_secs(2);

/// What a mode has to set for this brightness, for each screen that can.
pub fn mode_steps(percent: u32) -> Vec<(String, String)> {
    let Some(d) = DESK.get() else { return Vec::new() };
    d.ready(Duration::from_secs(4)).iter().filter_map(|l| Some((format!("{ITEM}{}", l.id), locked(&l.state).levels[0]?.at(percent).to_string()))).collect()
}

pub fn mode_read(id: &str) -> Result<Option<String>, String> {
    DESK.get().ok_or(NOT_YET)?.read_now(id, MODE_WAIT).map(|v| Some(v.to_string()))
}

/// For what a mode could not put back yet.
pub fn changed() -> bool {
    DESK.get().is_some_and(|d| d.changed())
}

/// Before that is tried again. May take a while.
pub fn wake(ids: &[String]) {
    if let Some(d) = DESK.get() {
        d.wake(ids, Duration::from_secs(8));
    }
}

pub fn mode_write(id: &str, value: &str) -> Result<(), String> {
    DESK.get().ok_or(NOT_YET)?.write_now(id, value.parse().map_err(|_| "unreadable brightness")?, MODE_WAIT)
}

// ---------- Windows ----------

#[cfg(windows)]
mod os {
    use super::*;
    use std::collections::HashMap;
    use windows_sys::Win32::Devices::Display::*;
    use windows_sys::Win32::Foundation::{LPARAM, RECT};
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW};
    use windows_sys::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTime;

    pub fn wires() -> Box<dyn Wires> {
        Box::new(Cables { begun: (Instant::now(), awake()), slept: Mutex::new((Duration::ZERO, 0)) })
    }

    struct Cables {
        begun: (Instant, Duration),
        /// How long the PC has slept so far, and how often.
        slept: Mutex<(Duration, u32)>,
    }

    /// Time the PC has been on, without its sleep.
    fn awake() -> Duration {
        let mut t = 0u64;
        unsafe { QueryUnbiasedInterruptTime(&mut t) };
        Duration::from_nanos(t.saturating_mul(100))
    }

    fn text(wide: &[u16]) -> String {
        String::from_utf16_lossy(&wide[..wide.iter().position(|c| *c == 0).unwrap_or(wide.len())])
    }

    /// Every part of the desktop: its handle and what Windows calls it, such as \\.\DISPLAY1.
    fn parts() -> Vec<(isize, String)> {
        unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> i32 {
            let mut info: MONITORINFOEXW = std::mem::zeroed();
            info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
            if GetMonitorInfoW(m, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO) != 0 {
                (*(out as *mut Vec<(isize, String)>)).push((m as isize, text(&info.szDevice)));
            }
            1
        }
        let mut all: Vec<(isize, String)> = Vec::new();
        unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(each), &mut all as *mut _ as LPARAM) };
        all
    }

    struct Named {
        name: String,
        path: String,
        laptop: bool,
    }

    /// The screens behind each part of the desktop, by their real names. More than one when they
    /// show the same picture.
    fn names() -> HashMap<String, Vec<Named>> {
        let mut out: HashMap<String, Vec<Named>> = HashMap::new();
        unsafe {
            let (mut np, mut nm) = (0, 0);
            if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm) != 0 {
                return out;
            }
            let mut paths: Vec<DISPLAYCONFIG_PATH_INFO> = vec![std::mem::zeroed(); np as usize];
            let mut modes: Vec<DISPLAYCONFIG_MODE_INFO> = vec![std::mem::zeroed(); nm as usize];
            if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), std::ptr::null_mut()) != 0 {
                return out;
            }
            for p in &paths[..(np as usize).min(paths.len())] {
                let mut source: DISPLAYCONFIG_SOURCE_DEVICE_NAME = std::mem::zeroed();
                source.header = DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, size: std::mem::size_of_val(&source) as u32, adapterId: p.sourceInfo.adapterId, id: p.sourceInfo.id };
                let mut target: DISPLAYCONFIG_TARGET_DEVICE_NAME = std::mem::zeroed();
                target.header = DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, size: std::mem::size_of_val(&target) as u32, adapterId: p.targetInfo.adapterId, id: p.targetInfo.id };
                if DisplayConfigGetDeviceInfo(&mut source.header) != 0 || DisplayConfigGetDeviceInfo(&mut target.header) != 0 {
                    continue;
                }
                let laptop = [DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED].contains(&target.outputTechnology);
                out.entry(text(&source.viewGdiDeviceName)).or_default().push(Named { name: text(&target.monitorFriendlyDeviceName), path: text(&target.monitorDevicePath), laptop });
            }
        }
        out
    }

    pub fn places() -> Vec<Place> {
        type Seen = (String, RECT, RECT, bool);
        unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> i32 {
            let mut info: MONITORINFOEXW = std::mem::zeroed();
            info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
            if GetMonitorInfoW(m, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO) != 0 {
                // 1 is MONITORINFOF_PRIMARY.
                (*(out as *mut Vec<Seen>)).push((text(&info.szDevice), info.monitorInfo.rcMonitor, info.monitorInfo.rcWork, info.monitorInfo.dwFlags & 1 != 0));
            }
            1
        }
        let mut all: Vec<Seen> = Vec::new();
        unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(each), &mut all as *mut _ as LPARAM) };
        let mut names = names();
        let tuple = |r: RECT| (r.left, r.top, r.right, r.bottom);
        all.into_iter()
            .map(|(device, rect, work, main)| {
                // As `list` names the first screen of this part.
                let who = names.remove(&device).and_then(|v| v.into_iter().next());
                let laptop = who.as_ref().is_some_and(|w| w.laptop);
                let id = who.as_ref().map(|w| w.path.clone()).filter(|p| !p.is_empty()).unwrap_or_else(|| format!("{device}/0"));
                let name = who.map(|w| w.name).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| if laptop { "Built-in screen" } else { "Screen" }.into());
                Place { id, name, rect: tuple(rect), work: tuple(work), main }
            })
            .collect()
    }

    /// After a swap the handles and Windows' own names may be as before, but not the paths.
    fn mark_of(parts: &[(isize, String)], names: &HashMap<String, Vec<Named>>, sleeps: u32) -> String {
        let paths = |device: &String| names.get(device).into_iter().flatten().map(|n| n.path.as_str()).collect::<Vec<_>>();
        format!("{:?} {sleeps}", parts.iter().map(|(m, d)| (m, d, paths(d))).collect::<Vec<_>>())
    }

    #[cfg(test)]
    #[test]
    fn a_swap_of_cables_is_a_change() {
        let parts = [(1, "D1".to_string()), (2, "D2".to_string())];
        let on = |a: &str, b: &str| HashMap::from([("D1", a), ("D2", b)].map(|(d, p)| (d.to_string(), vec![Named { name: "Dell".into(), path: p.into(), laptop: false }])));
        assert_eq!(mark_of(&parts, &on("x", "y"), 0), mark_of(&parts, &on("x", "y"), 0));
        assert_ne!(mark_of(&parts, &on("x", "y"), 0), mark_of(&parts, &on("y", "x"), 0));
        assert_ne!(mark_of(&parts, &on("x", "y"), 0), mark_of(&parts, &on("x", "y"), 1));
    }

    impl Wires for Cables {
        fn mark(&self) -> String {
            let mut s = locked(&self.slept);
            let now = self.begun.0.elapsed().saturating_sub(awake().saturating_sub(self.begun.1));
            if now > s.0 + Duration::from_secs(3) {
                *s = (now, s.1 + 1);
            }
            mark_of(&parts(), &names(), s.1)
        }

        fn list(&self) -> Vec<Found> {
            let mut names = names();
            let mut out = Vec::new();
            for (m, device) in parts() {
                let mut named = names.remove(&device).unwrap_or_default().into_iter();
                let mut n = 0;
                let mut cables: Vec<PHYSICAL_MONITOR> = Vec::new();
                unsafe {
                    if GetNumberOfPhysicalMonitorsFromHMONITOR(m as HMONITOR, &mut n) != 0 {
                        cables = vec![std::mem::zeroed(); n as usize];
                        if GetPhysicalMonitorsFromHMONITOR(m as HMONITOR, n, cables.as_mut_ptr()) == 0 {
                            cables.clear();
                        }
                    }
                }
                let mut cables = cables.into_iter().map(|c| Cable(c.hPhysicalMonitor as isize));
                // Windows lists both in the same order.
                for i in 0.. {
                    let (who, cable) = (named.next(), cables.next());
                    if who.is_none() && cable.is_none() {
                        break;
                    }
                    let laptop = who.as_ref().is_some_and(|w| w.laptop);
                    let path = who.as_ref().map(|w| w.path.clone()).filter(|p| !p.is_empty());
                    let name = who.map(|w| w.name).filter(|n| !n.trim().is_empty());
                    let screen: Box<dyn Screen> = match (laptop, cable) {
                        (true, _) => Box::new(super::panel_wmi::Panel { path: path.clone().unwrap_or_default() }),
                        (_, Some(c)) => Box::new(c),
                        _ => Box::new(Cable(0)),
                    };
                    out.push(Found { id: path.unwrap_or_else(|| format!("{device}/{i}")), name: name.unwrap_or_else(|| if laptop { "Built-in screen" } else { "Screen" }.into()), laptop, screen });
                }
            }
            out
        }
    }

    /// A screen on a cable, by the handle Windows gave for it. 0 is none.
    struct Cable(isize);

    impl Cable {
        fn done(ok: i32) -> Result<(), String> {
            if ok != 0 {
                Ok(())
            } else {
                Err(format!("Windows said: {}", std::io::Error::last_os_error()))
            }
        }
    }

    impl Screen for Cable {
        fn read(&mut self, what: What) -> Result<Level, String> {
            let (mut min, mut now, mut max) = (0, 0, 0);
            let ask = if what == What::Brightness { GetMonitorBrightness } else { GetMonitorContrast };
            Self::done(unsafe { ask(self.0 as _, &mut min, &mut now, &mut max) })?;
            Ok(Level { min, now, max })
        }
        fn write(&mut self, what: What, value: u32) -> Result<(), String> {
            let set = if what == What::Brightness { SetMonitorBrightness } else { SetMonitorContrast };
            Self::done(unsafe { set(self.0 as _, value) })
        }
        /// This question takes a screen about two seconds, so it is only asked when nothing works.
        fn why_not(&mut self) -> String {
            let (mut can, mut colours) = (0, 0);
            if unsafe { GetMonitorCapabilities(self.0 as _, &mut can, &mut colours) } == 0 {
                "It does not answer over DDC/CI, which is how Windows talks to a screen. Many screens can turn DDC/CI off in their own menu, so look there. Some adapters and docks do not pass it on.".into()
            } else if can & (MC_CAPS_BRIGHTNESS | MC_CAPS_CONTRAST) == 0 {
                "It lets Windows change neither its brightness nor its contrast. Use the screen's own buttons.".into()
            } else {
                "It offers brightness or contrast, but did not say how they are set. Look again in a moment.".into()
            }
        }
    }

    impl Drop for Cable {
        fn drop(&mut self) {
            if self.0 != 0 {
                unsafe { DestroyPhysicalMonitor(self.0 as _) };
            }
        }
    }
}

/// A laptop's own panel. Windows' brightness slider does the same and moves with it.
#[cfg(windows)]
mod panel_wmi {
    use super::*;
    use windows::core::{w, BSTR, HRESULT};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoSetProxyBlanket, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE};
    use windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::System::Wmi::*;

    const ANSWER_MS: i32 = 3000;

    pub struct Panel {
        /// As Windows names the device: \\?\DISPLAY#LGD0555#4&1d2f#{guid}
        pub path: String,
    }

    /// The same screen as WMI names it: DISPLAY\LGD0555\4&1d2f_0
    pub fn same(path: &str, instance: &str) -> bool {
        let mut p = path.trim_start_matches(r"\\?\").split('#');
        let (Some(a), Some(b), Some(c)) = (p.next(), p.next(), p.next()) else { return false };
        instance.to_ascii_uppercase().starts_with(&format!(r"{a}\{b}\{c}").to_ascii_uppercase())
    }

    fn with<T>(f: impl FnOnce(&IWbemServices) -> windows::core::Result<T>) -> Result<T, String> {
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        let r = (|| unsafe {
            let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
            let none = BSTR::new();
            let wmi = locator.ConnectServer(&BSTR::from(r"root\wmi"), &none, &none, &none, WBEM_FLAG_CONNECT_USE_MAX_WAIT.0, &none, None)?;
            CoSetProxyBlanket(&wmi, RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE, None, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE)?;
            f(&wmi)
        })();
        if com {
            unsafe { CoUninitialize() };
        }
        r.map_err(|e| format!("Windows said: {}", e.message()))
    }

    /// This panel's entry in a class, or the only active one.
    fn find(wmi: &IWbemServices, class: &str, path: &str) -> windows::core::Result<IWbemClassObject> {
        unsafe {
            let all = wmi.ExecQuery(&BSTR::from("WQL"), &BSTR::from(format!("SELECT * FROM {class} WHERE Active = TRUE")), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None)?;
            let mut list = Vec::new();
            loop {
                let (mut one, mut n) = ([None], 0);
                all.Next(ANSWER_MS, &mut one, &mut n).ok()?;
                let Some(o) = one[0].take().filter(|_| n == 1) else { break };
                let mut name = VARIANT::default();
                o.Get(w!("InstanceName"), 0, &mut name, None, None)?;
                list.push((BSTR::try_from(&name).unwrap_or_default().to_string(), o));
            }
            let at = list.iter().position(|(n, _)| same(path, n)).or((list.len() == 1).then_some(0));
            at.map(|i| list.swap_remove(i).1).ok_or_else(|| windows::core::Error::new(HRESULT(WBEM_E_NOT_FOUND.0), "there is no entry for this screen"))
        }
    }

    impl Screen for Panel {
        fn read(&mut self, what: What) -> Result<Level, String> {
            if what == What::Contrast {
                return Err("A built-in screen has no contrast of its own.".into());
            }
            with(|wmi| unsafe {
                let mut now = VARIANT::default();
                find(wmi, "WmiMonitorBrightness", &self.path)?.Get(w!("CurrentBrightness"), 0, &mut now, None, None)?;
                Ok(Level { min: 0, now: u32::try_from(&now)?, max: 100 })
            })
        }

        fn write(&mut self, _: What, value: u32) -> Result<(), String> {
            with(|wmi| unsafe {
                let class = BSTR::from("WmiMonitorBrightnessMethods");
                let mut path = VARIANT::default();
                find(wmi, "WmiMonitorBrightnessMethods", &self.path)?.Get(w!("__PATH"), 0, &mut path, None, None)?;
                let (mut def, mut takes) = (None, None);
                wmi.GetObject(&class, WBEM_FLAG_RETURN_WBEM_COMPLETE, None, Some(&mut def), None)?;
                let missing = || windows::core::Error::new(HRESULT(WBEM_E_NOT_FOUND.0), "Windows cannot set this screen");
                def.ok_or_else(missing)?.GetMethod(w!("WmiSetBrightness"), 0, &mut takes, &mut None)?;
                let args = takes.ok_or_else(missing)?.SpawnInstance(0)?;
                args.Put(w!("Timeout"), 0, &VARIANT::from(0i32), 0)?;
                args.Put(w!("Brightness"), 0, &VARIANT::from(value.min(100) as u8), 0)?;
                wmi.ExecMethod(&BSTR::try_from(&path)?, &BSTR::from("WmiSetBrightness"), WBEM_FLAG_RETURN_WBEM_COMPLETE, None, &args, None, None)
            })
        }

        fn why_not(&mut self) -> String {
            "Windows cannot change the brightness of this built-in screen. A missing graphics driver is the usual reason.".into()
        }
    }
}

#[cfg(not(windows))]
mod os {
    use super::*;
    struct NoScreens;
    impl Wires for NoScreens {
        fn mark(&self) -> String {
            String::new()
        }
        fn list(&self) -> Vec<Found> {
            Vec::new()
        }
    }
    pub fn wires() -> Box<dyn Wires> {
        Box::new(NoScreens)
    }
    pub fn places() -> Vec<Place> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What one stand-in screen does and was told. Shared by all handles to it.
    struct Fake {
        levels: Mutex<[Option<Level>; 2]>,
        writes: Mutex<Vec<(What, u32, Instant)>>,
        reads: Mutex<u32>,
        /// This many of the next calls fail.
        fail: Mutex<u32>,
        hang: Mutex<Duration>,
    }
    impl Fake {
        fn new(b: Option<Level>, c: Option<Level>) -> Arc<Fake> {
            Arc::new(Fake { levels: Mutex::new([b, c]), writes: Mutex::default(), reads: Mutex::default(), fail: Mutex::default(), hang: Mutex::default() })
        }
        fn call(&self) -> Result<(), String> {
            let hang = *locked(&self.hang);
            std::thread::sleep(hang);
            let mut f = locked(&self.fail);
            if *f > 0 {
                *f -= 1;
                return Err("no answer".into());
            }
            Ok(())
        }
        fn now(&self, w: What) -> u32 {
            locked(&self.levels)[w as usize].unwrap().now
        }
    }
    struct Handle(Arc<Fake>);
    impl Screen for Handle {
        fn read(&mut self, what: What) -> Result<Level, String> {
            *locked(&self.0.reads) += 1;
            self.0.call()?;
            locked(&self.0.levels)[what as usize].ok_or("not offered".into())
        }
        fn write(&mut self, what: What, value: u32) -> Result<(), String> {
            locked(&self.0.writes).push((what, value, Instant::now()));
            self.0.call()?;
            locked(&self.0.levels)[what as usize].as_mut().unwrap().now = value;
            Ok(())
        }
        fn why_not(&mut self) -> String {
            "it is off in its own menu".into()
        }
    }

    #[derive(Clone, Default)]
    struct Shelf(Arc<Mutex<Vec<(String, Arc<Fake>)>>>);
    impl Wires for Shelf {
        fn mark(&self) -> String {
            locked(&self.0).iter().map(|s| s.0.as_str()).collect::<Vec<_>>().join(",")
        }
        fn list(&self) -> Vec<Found> {
            locked(&self.0).iter().map(|(id, f)| Found { id: id.clone(), name: format!("Dell {id}"), laptop: false, screen: Box::new(Handle(f.clone())) }).collect()
        }
    }

    const QUICK: Pace = Pace { write: Duration::from_millis(60), settle: Duration::from_millis(80), stuck: Duration::from_millis(400) };
    const LONG: Duration = Duration::from_secs(5);
    const fn level(min: u32, now: u32, max: u32) -> Option<Level> {
        Some(Level { min, now, max })
    }

    fn desk(screens: &[(&str, &Arc<Fake>)]) -> (Arc<Desk>, Shelf, Arc<Mutex<Vec<(String, bool)>>>) {
        let shelf = Shelf(Arc::new(Mutex::new(screens.iter().map(|(n, f)| (n.to_string(), (*f).clone())).collect())));
        let heard = Arc::new(Mutex::new(Vec::new()));
        let h = heard.clone();
        let d = Desk::new(Box::new(shelf.clone()), QUICK, Arc::new(move |id: &str, at: Option<Instant>| locked(&h).push((id.to_string(), at.is_some()))));
        d.ready(LONG);
        (d, shelf, heard)
    }

    #[test]
    fn percent_of_any_range() {
        for (min, max) in [(0, 100), (0, 255), (20, 80), (0, 1), (0, 65535), (0, u32::MAX)] {
            let l = Level { min, now: min, max };
            assert_eq!((l.at(0), l.at(100), l.at(900), l.percent(min), l.percent(max)), (min, max, max, 0, 100));
            if max - min >= 100 {
                assert!((0..=100).all(|p| l.percent(l.at(p)) == p), "{min}..{max}");
            }
        }
        assert_eq!(Level { min: 5, now: 5, max: 5 }.sound(), None);
        assert_eq!(Level { min: 0, now: 300, max: 100 }.sound(), level(0, 100, 100));
        let l = Level { min: 0, now: 95, max: 100 };
        assert_eq!((one_step(&l, 95, true), one_step(&l, 5, false), one_step(&l, 50, false)), (100, 0, 40));
    }

    #[test]
    fn a_drag_writes_a_few_times_and_ends_on_the_last_value() {
        let f = Fake::new(level(0, 100, 100), level(0, 50, 100));
        let (d, _, heard) = desk(&[("a", &f)]);
        let begun = Instant::now();
        for p in (0..=90).rev() {
            d.set(None, What::Brightness, true, |l, _| l.at(p)).unwrap();
            // What is shown is what was asked for, at once.
            assert_eq!(d.board().screens[0].brightness.as_ref().unwrap().percent, p);
            std::thread::sleep(Duration::from_millis(3));
        }
        assert!(d.lanes()[0].settled(LONG));
        let w = locked(&f.writes).clone();
        assert_eq!((w.last().unwrap().1, f.now(What::Brightness)), (0, 0));
        assert!(w.len() as u128 <= begun.elapsed().as_millis() / 60 + 1, "{} writes", w.len());
        assert!(w.windows(2).all(|p| p[1].2 - p[0].2 >= Duration::from_millis(55)));
        assert!(locked(&heard).iter().any(|h| *h == ("a".into(), true)));
    }

    #[test]
    fn what_the_screen_made_of_it_is_what_is_shown() {
        struct Coarse(u32);
        impl Screen for Coarse {
            fn read(&mut self, w: What) -> Result<Level, String> {
                if w == What::Brightness { Ok(Level { min: 0, now: self.0, max: 100 }) } else { Err("no".into()) }
            }
            fn write(&mut self, _: What, v: u32) -> Result<(), String> {
                self.0 = v / 25 * 25;
                Ok(())
            }
            fn why_not(&mut self) -> String {
                String::new()
            }
        }
        let l = Lane::begin(Found { id: "x".into(), name: "x".into(), laptop: false, screen: Box::new(Coarse(100)) }, QUICK, Arc::new(|_, _| {}), [None, None]);
        assert!(l.settled(LONG));
        l.want(What::Brightness, None, |l, _| l.at(60)).unwrap();
        assert!(l.settled(LONG));
        assert_eq!(l.view(QUICK).brightness.unwrap().percent, 50);
        assert!(l.view(QUICK).contrast.is_none() && l.want(What::Contrast, None, |l, _| l.max).is_err());
        l.close();
    }

    #[test]
    fn all_together_each_in_its_own_range() {
        let (a, b, none) = (Fake::new(level(0, 0, 255), None), Fake::new(level(20, 20, 80), level(0, 1, 10)), Fake::new(None, None));
        let (d, ..) = desk(&[("a", &a), ("b", &b), ("c", &none)]);
        d.set(None, What::Brightness, true, |l, _| l.at(50)).unwrap();
        d.ready(LONG);
        assert_eq!((a.now(What::Brightness), b.now(What::Brightness), b.now(What::Contrast)), (128, 50, 1));
        let board = d.board();
        assert!(!board.reading && board.screens[2].note.contains("off in its own menu") && board.screens[2].resting);
        assert!(locked(&none.writes).is_empty());
        assert!(d.set(Some("c"), What::Brightness, true, |l, _| l.max).is_err());
    }

    #[test]
    fn two_failures_and_it_is_left_alone_until_asked_again() {
        let f = Fake::new(level(0, 100, 100), None);
        let (d, ..) = desk(&[("a", &f)]);
        // Once is forgiven, and the value still gets there.
        *locked(&f.fail) = 1;
        d.set(None, What::Brightness, true, |l, _| l.at(40)).unwrap();
        d.ready(LONG);
        assert_eq!((f.now(What::Brightness), d.board().screens[0].resting), (40, false));
        *locked(&f.fail) = 1000;
        d.set(None, What::Brightness, true, |l, _| l.at(70)).unwrap();
        d.ready(LONG);
        let n = locked(&f.writes).len();
        assert!(d.board().screens[0].resting && d.board().screens[0].note.contains("until you look again"));
        assert!(d.set(None, What::Brightness, true, |l, _| l.at(80)).is_err());
        std::thread::sleep(QUICK.settle * 3);
        assert_eq!(locked(&f.writes).len(), n);
        *locked(&f.fail) = 0;
        d.fresh(true);
        d.ready(LONG);
        assert!(!d.board().screens[0].resting);
        d.set(None, What::Brightness, true, |l, _| l.at(80)).unwrap();
        d.ready(LONG);
        assert_eq!(f.now(What::Brightness), 80);
    }

    #[test]
    fn a_screen_that_hangs_holds_up_nobody() {
        let (bad, good) = (Fake::new(level(0, 100, 100), None), Fake::new(level(0, 100, 100), None));
        let (d, ..) = desk(&[("bad", &bad), ("good", &good)]);
        *locked(&bad.hang) = Duration::from_millis(1500);
        let begun = Instant::now();
        d.set(None, What::Brightness, true, |l, _| l.at(10)).unwrap();
        assert!(begun.elapsed() < Duration::from_millis(100));
        assert!(d.write_now("good", 30, Duration::from_millis(800)).is_ok());
        assert!(d.write_now("bad", 30, Duration::from_millis(300)).unwrap_err().contains("not answering"));
        std::thread::sleep(QUICK.stuck);
        assert!(d.board().screens[0].note.contains("not answering"));
        // Looking again starts no second thread on it.
        let lane = d.lanes()[0].clone();
        d.fresh(true);
        while d.looking.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(Arc::ptr_eq(&lane, &d.lanes()[0]) && !Arc::ptr_eq(&d.lanes()[1], &lane));
    }

    #[test]
    fn screens_come_and_go() {
        let (a, b) = (Fake::new(level(0, 100, 100), None), Fake::new(level(0, 100, 100), None));
        let (d, shelf, _) = desk(&[("a", &a)]);
        let reads = *locked(&a.reads);
        d.ready(LONG);
        assert_eq!(*locked(&a.reads), reads, "nothing changed, so nothing is asked");
        *locked(&shelf.0) = vec![("b".into(), b.clone())];
        d.ready(LONG);
        assert_eq!(d.board().screens.iter().map(|s| s.id.clone()).collect::<Vec<_>>(), ["b"]);
        assert!(d.read_now("a", LONG).unwrap_err().contains("not connected"));
        assert_eq!(d.read_now("b", LONG), Ok(100));
        // Its own buttons.
        locked(&b.levels)[0].as_mut().unwrap().now = 35;
        assert_eq!(d.read_now("b", LONG), Ok(35));
    }

    #[test]
    fn a_screen_that_keeps_its_brightness_to_itself_is_asked_again() {
        // After a sleep the contrast answers and the brightness does not.
        let f = Fake::new(None, level(0, 50, 100));
        let (d, ..) = desk(&[("a", &f)]);
        assert!(d.read_now("a", LONG).unwrap_err().contains("did not say"));
        d.wake(&["b".into()], LONG);
        locked(&f.levels)[0] = level(0, 20, 100);
        assert!(d.read_now("a", LONG).is_err(), "another screen is no reason to ask this one");
        d.wake(&["a".into()], LONG);
        assert_eq!(d.read_now("a", LONG), Ok(20));
        // One that has been given up on is asked again too, but one that is well is not.
        *locked(&f.fail) = 1000;
        assert!(d.read_now("a", LONG).is_err());
        *locked(&f.fail) = 0;
        assert!(d.board().screens[0].resting && d.read_now("a", LONG).is_err());
        d.wake(&["a".into()], LONG);
        assert_eq!(d.read_now("a", LONG), Ok(20));
        let lane = d.lanes()[0].clone();
        d.wake(&["a".into()], LONG);
        assert!(Arc::ptr_eq(&lane, &d.lanes()[0]));
    }

    #[test]
    fn a_mode_does_not_count_as_the_user() {
        let f = Fake::new(level(0, 100, 100), None);
        let (d, _, heard) = desk(&[("a", &f)]);
        d.write_now("a", 40, LONG).unwrap();
        assert!(locked(&heard).iter().all(|h| !h.1));
    }

    #[cfg(windows)]
    #[test]
    fn a_built_in_screen_is_found_by_its_two_names() {
        let path = r"\\?\DISPLAY#LGD0555#4&1d2f&0&UID8388688#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}";
        assert!(panel_wmi::same(path, r"DISPLAY\LGD0555\4&1D2F&0&UID8388688_0"));
        assert!(!panel_wmi::same(path, r"DISPLAY\DEL41A8\5&1&0_0") && !panel_wmi::same("", "x"));
    }

    /// Only the calls that read and set the two levels: none that saves, resets or switches.
    #[test]
    fn never_touches_what_lasts() {
        let me = include_str!("monitors.rs").split("mod tests").next().unwrap();
        for bad in ["SaveCurrentMonitorSettings", "SaveCurrentSettings", "RestoreMonitorFactory", "DegaussMonitor", "SetVCPFeature", "SetMonitorColorTemperature", "SetDisplayConfig", "WmiRevertToPolicy"] {
            assert!(!me.contains(bad), "{bad}");
        }
    }

    /// Asks the real screens what they offer. Changes nothing.
    #[cfg(windows)]
    #[test]
    #[ignore = "asks the real screens"]
    fn read_these_screens() {
        for mut f in os::wires().list() {
            println!("{} {} laptop {}: {:?} {:?}", f.name, f.id, f.laptop, f.screen.read(What::Brightness), f.screen.read(What::Contrast));
        }
    }
}
