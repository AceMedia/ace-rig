//! Gaming modes: small sets of things Ace Rig can already do and undo, turned on together.
//!
//! Every change is written down before it is made: what it was, and what the mode made of it.
//! Leaving a mode puts back only what still is as the mode left it, so what the user changed by
//! hand meanwhile stays. The notes are a file, so a mode that a crash cut short is put back when
//! Ace Rig next starts. A mode never outlives Ace Rig.
//!
//! The game watch may lower WSL's limits as well. Its change lies on top of ours: while it is
//! there, a mode reads and changes what the watch will put back, not what is in force.

use crate::{data_dir, game, pause, power, switches, AppState};
use serde::{Deserialize, Deserializer, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

/// What one mode does. Anything left out is left alone.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Mode {
    pub id: String,
    pub name: String,
    /// "efficiency", "balanced", "performance", or empty.
    pub power: String,
    pub game_mode: bool,
    pub keep_awake: bool,
    pub hold_wallpaper: bool,
    /// "profile" (the limits of `profile`, without a restart), "pause", or empty.
    pub wsl: String,
    pub profile: String,
}

pub fn defaults() -> Vec<Mode> {
    vec![
        Mode { id: "gaming".into(), name: "Gaming".into(), power: "performance".into(), game_mode: true, keep_awake: true, hold_wallpaper: true, ..Mode::default() },
        Mode { id: "quiet".into(), name: "Quiet".into(), power: "efficiency".into(), hold_wallpaper: true, ..Mode::default() },
    ]
}

/// The saved modes. Ours are always there, and nothing unreadable costs the other settings.
pub fn lenient<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Mode>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    let saved: Vec<Mode> = value.as_array().into_iter().flatten().filter_map(|m| serde_json::from_value(m.clone()).ok()).collect();
    Ok(defaults().into_iter().map(|m| saved.iter().find(|s| s.id == m.id).cloned().map_or(m.clone(), |s| clean(s, &m))).collect())
}

fn clean(mut m: Mode, like: &Mode) -> Mode {
    (m.id, m.name) = (like.id.clone(), like.name.clone());
    if !power::MODES.iter().any(|p| p.0 == m.power) {
        m.power.clear();
    }
    if m.wsl != "pause" && m.wsl != "profile" {
        m.wsl.clear();
    }
    m
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Entry {
    pub item: String,
    pub before: String,
    pub set: String,
}

/// What is in force, as it is saved.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Journal {
    /// The mode in force, or empty.
    pub mode: String,
    /// The game whose rule turned it on, or empty when the user did.
    pub by: String,
    pub entries: Vec<Entry>,
}

/// The PC, as far as a mode is concerned. A stand-in takes its place in the tests.
pub trait Bench {
    /// What an item is now. None when it does not exist at the moment, such as WSL's limits
    /// while WSL is stopped. An error means it cannot be told now but may be later.
    fn read(&self, item: &str) -> Result<Option<String>, String>;
    fn write(&self, item: &str, value: &str) -> Result<(), String>;
    fn save(&self, j: &Journal) -> Result<(), String>;
}

pub fn item_name(item: &str) -> &str {
    match item {
        "plan" => "Power plan",
        "mode@ac" => "Power mode",
        "mode@dc" => "Power mode on battery",
        "game_mode" => "Windows Game Mode",
        "keep_awake" => "Keep awake",
        "wallpaper" => "Live wallpaper",
        "wsl_limits" => "WSL limits",
        "wsl_pause" => "WSL pause",
        _ => item,
    }
}

/// Puts back what the mode in force changed. Answers with what could not be done as asked. What
/// cannot be read or written now stays noted, for the next time.
pub fn leave(b: &dyn Bench, j: &mut Journal) -> Vec<String> {
    let mut notes = Vec::new();
    j.mode.clear();
    j.by.clear();
    let mut later = Vec::new();
    while let Some(e) = j.entries.pop() {
        let name = item_name(&e.item);
        let outcome = match b.read(&e.item) {
            Err(why) => Err(why),
            Ok(Some(now)) if now == e.set => b.write(&e.item, &e.before),
            Ok(Some(now)) => {
                if now != e.before {
                    notes.push(format!("{name}: changed since, so it stays as it is."));
                }
                Ok(())
            }
            Ok(None) => Ok(()),
        };
        if let Err(why) = outcome {
            notes.push(format!("{name} is not back yet: {why}"));
            later.insert(0, e);
        }
        let rest = Journal { entries: j.entries.iter().chain(&later).cloned().collect(), ..j.clone() };
        let _ = b.save(&rest);
    }
    j.entries = later;
    let _ = b.save(j);
    notes
}

/// Leaves the mode in force and does what `steps` says instead. Only an unwritable note stops
/// it: without one, nothing could be put back.
pub fn enter(b: &dyn Bench, j: &mut Journal, id: &str, by: &str, steps: &[(String, String)]) -> Result<Vec<String>, String> {
    let mut notes = leave(b, j);
    (j.mode, j.by) = (id.to_string(), by.to_string());
    if let Err(e) = b.save(j) {
        j.mode.clear();
        j.by.clear();
        return Err(format!("Nothing was changed, because what to put back could not be saved: {e}"));
    }
    for (item, want) in steps {
        let name = item_name(item);
        // Still waiting to be put back from last time: the first value is the one to go back to.
        let old = j.entries.iter().position(|e| e.item == *item).map(|i| j.entries.remove(i));
        let now = match b.read(item) {
            Ok(Some(now)) => now,
            other => {
                notes.push(match other {
                    Err(why) => format!("{name} was left alone: {why}"),
                    _ => format!("{name} was left alone: WSL is not running."),
                });
                j.entries.extend(old);
                continue;
            }
        };
        if now == *want {
            j.entries.extend(old);
            continue;
        }
        let before = old.as_ref().filter(|o| o.set == now).map_or(now.clone(), |o| o.before.clone());
        j.entries.push(Entry { item: item.clone(), before: before.clone(), set: want.clone() });
        if let Err(e) = b.save(j) {
            j.entries.pop();
            notes.push(format!("{name} was left alone: {e}"));
            continue;
        }
        let wrote = b.write(item, want);
        // Windows or WSL may settle on something near to what was asked.
        let settled = b.read(item).ok().flatten().unwrap_or_else(|| want.clone());
        if let Err(why) = wrote {
            notes.push(format!("{name}: {why}"));
        }
        if settled == before {
            j.entries.pop();
        } else if let Some(e) = j.entries.last_mut() {
            e.set = settled;
        }
        let _ = b.save(j);
    }
    Ok(notes)
}

/// The user has changed this by hand, so leaving the mode must not touch it.
pub fn forget(b: &dyn Bench, j: &mut Journal, item: &str) {
    let n = j.entries.len();
    j.entries.retain(|e| e.item != item);
    if j.entries.len() != n {
        let _ = b.save(j);
    }
}

// ---------- the real PC ----------

static JOURNAL: Mutex<Journal> = Mutex::new(Journal { mode: String::new(), by: String::new(), entries: Vec::new() });
static NOTES: Mutex<Vec<String>> = Mutex::new(Vec::new());
static HOLD_WALLPAPER: AtomicBool = AtomicBool::new(false);
static QUITTING: AtomicBool = AtomicBool::new(false);
static PAUSE: Mutex<pause::Pause> = Mutex::new(pause::Pause::new());

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn file() -> std::path::PathBuf {
    data_dir().join("mode.json")
}

/// Written beside the old one and then swapped, so that a crash leaves one or the other.
fn save_file(path: &std::path::Path, j: &Journal) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    if j.mode.is_empty() && j.entries.is_empty() {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        };
    }
    let next = path.with_extension("new");
    std::fs::write(&next, serde_json::to_string(j).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&next, path).map_err(|e| e.to_string())
}

fn load_file(path: &std::path::Path) -> Journal {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

struct Pc<'a>(&'a AppHandle);

const HELD: &str = "held still";
const MOVES: &str = "as set";

fn on_off(on: bool) -> String {
    if on { "on" } else { "off" }.into()
}

fn caps_text((cpus, cap): (Option<u32>, Option<u32>)) -> String {
    let n = |v: Option<u32>| v.map_or("-".to_string(), |v| v.to_string());
    format!("{} threads, {} GB", n(cpus), n(cap))
}

fn parse_caps(s: &str) -> Option<(Option<u32>, Option<u32>)> {
    let mut w = s.split_whitespace();
    let mut n = || w.by_ref().find(|x| *x == "-" || x.chars().all(|c| c.is_ascii_digit())).map(|x| x.parse().ok());
    Some((n()?, n()?))
}

impl Bench for Pc<'_> {
    fn read(&self, item: &str) -> Result<Option<String>, String> {
        let st = self.0.state::<AppState>();
        let running = || crate::wsl_up(&st);
        match item {
            "plan" => power::plan().map(Some).ok_or_else(|| "Windows does not say which plan is in force.".into()),
            "mode@ac" => power::read_mode(false).map(Some),
            "mode@dc" => power::read_mode(true).map(Some),
            "game_mode" | "keep_awake" => Ok(Some(on_off(switches::state(item)))),
            "wallpaper" => Ok(Some(if HOLD_WALLPAPER.load(Ordering::SeqCst) { HELD } else { MOVES }.into())),
            "wsl_limits" if !running() => Ok(None),
            "wsl_limits" => crate::base_caps(&st).map(|c| Some(caps_text(c))),
            "wsl_pause" if !running() => Ok(None),
            "wsl_pause" => Ok(Some(on_off(locked(&PAUSE).on()))),
            _ => Err("unknown item".into()),
        }
    }

    fn write(&self, item: &str, value: &str) -> Result<(), String> {
        let st = self.0.state::<AppState>();
        match item {
            "plan" => power::set_plan(value),
            "mode@ac" => power::set_mode(value, false),
            "mode@dc" => power::set_mode(value, true),
            "game_mode" | "keep_awake" => switches::set(item, value == "on"),
            "wallpaper" => {
                HOLD_WALLPAPER.store(value == HELD, Ordering::SeqCst);
                Ok(())
            }
            "wsl_limits" => crate::set_base_caps(&st, parse_caps(value).ok_or("unreadable limits")?),
            "wsl_pause" if value == "on" => pause_now(self.0),
            "wsl_pause" => resume_now(self.0),
            _ => Err("unknown item".into()),
        }
    }

    fn save(&self, j: &Journal) -> Result<(), String> {
        save_file(&file(), j)
    }
}

/// What a mode comes to on this PC now, and what it has to leave out.
fn plan_of(m: &Mode, power: &power::PowerState, wsl_running: bool, caps: Option<(Option<u32>, Option<u32>)>) -> (Vec<(String, String)>, Vec<String>) {
    let (mut steps, mut notes) = (Vec::new(), Vec::new());
    if !m.power.is_empty() {
        match power::steps(&m.power, power) {
            Ok(s) => steps.extend(s),
            Err(why) => notes.push(format!("Power mode was left alone: {why}")),
        }
    }
    for (on, item, value) in [(m.game_mode, "game_mode", "on"), (m.keep_awake, "keep_awake", "on"), (m.hold_wallpaper, "wallpaper", HELD)] {
        if on {
            steps.push((item.into(), value.into()));
        }
    }
    // Nothing to say where WSL is stopped: there is nothing to make smaller or to pause.
    if wsl_running {
        match (m.wsl.as_str(), caps) {
            ("pause", _) => steps.push(("wsl_pause".into(), "on".into())),
            ("profile", Some(c)) => steps.push(("wsl_limits".into(), caps_text(c))),
            ("profile", None) => notes.push(format!("WSL limits were left alone: there is no profile called {}, or WSL did not answer.", m.profile)),
            _ => {}
        }
    }
    (steps, notes)
}

fn find(app: &AppHandle, id: &str) -> Option<Mode> {
    app.state::<AppState>().settings.lock().unwrap().modes.iter().find(|m| m.id == id).cloned()
}

fn log(text: &str) {
    game::log(&data_dir(), &format!("mode: {text}"));
}

/// Turns a mode on, or the one in force off when `id` is empty.
pub fn choose(app: &AppHandle, id: &str, by: &str) -> Result<(), String> {
    let mode = if id.is_empty() { None } else { Some(find(app, id).ok_or_else(|| format!("unknown mode: {id}"))?) };
    let mut j = locked(&JOURNAL);
    if QUITTING.load(Ordering::SeqCst) {
        return Ok(());
    }
    let pc = Pc(app);
    let result = match mode {
        None => Ok(leave(&pc, &mut j)),
        Some(m) => {
            // What it takes is worked out after the old mode is gone, as the PC is by then.
            let mut notes = leave(&pc, &mut j);
            let st = app.state::<AppState>();
            let running = crate::wsl_up(&st);
            let caps = if m.wsl == "profile" && running { crate::profile_caps(&st, &m.profile) } else { None };
            let (steps, skipped) = plan_of(&m, &power::state(), running, caps);
            notes.extend(skipped);
            enter(&pc, &mut j, id, by, &steps).map(|n| {
                notes.extend(n);
                notes
            })
        }
    };
    let changed: Vec<_> = j.entries.iter().map(|e| format!("{} {} -> {}", e.item, e.before, e.set)).collect();
    drop(j);
    log(&format!("{}{}: {}", if id.is_empty() { "off" } else { id }, if by.is_empty() { String::new() } else { format!(" for {by}") }, changed.join(", ")));
    let told = match &result {
        Ok(n) => n.clone(),
        Err(e) => vec![e.clone()],
    };
    for n in &told {
        log(n);
    }
    *locked(&NOTES) = told;
    let _ = app.emit("modes", ());
    result.map(|_| ())
}

/// The user changed this from Ace Rig, outside the modes.
pub fn by_hand(app: &AppHandle, items: &[&str]) {
    let mut j = locked(&JOURNAL);
    for i in items {
        forget(&Pc(app), &mut j, i);
    }
}

/// A mode with a say over WSL is on, so the game watch need not ask as well.
pub fn has_wsl(app: &AppHandle) -> bool {
    let id = locked(&JOURNAL).mode.clone();
    find(app, &id).is_some_and(|m| !m.wsl.is_empty())
}

/// A game's rule turns a mode on, unless the user has already chosen one.
pub fn game_started(app: &AppHandle, game: &str, id: &str) {
    if locked(&JOURNAL).mode.is_empty() {
        let _ = choose(app, id, game);
    }
}

/// The game has closed: its mode goes, unless the user has chosen another since.
pub fn game_closed(app: &AppHandle, game: &str) {
    let by = locked(&JOURNAL).by.clone();
    if !by.is_empty() && by == game {
        let _ = choose(app, "", "");
    }
}

pub fn holds_wallpaper() -> bool {
    HOLD_WALLPAPER.load(Ordering::SeqCst)
}

/// Puts back what a crash or a restart of the PC cut short.
pub fn start(app: &AppHandle) {
    let left = load_file(&file());
    let paused = std::fs::read_to_string(paused_file()).unwrap_or_default();
    if left == Journal::default() && paused.is_empty() {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        // Until the sampler has seen whether WSL runs.
        std::thread::sleep(Duration::from_secs(3));
        for name in paused.lines().filter(|n| crate::wsl::valid_name(n)) {
            // The script let it go when Ace Rig ended. This is for one that was killed as well.
            if crate::wsl::list_distros().iter().any(|d| d.name == name && d.state == "Running") {
                let _guard = crate::live_lock();
                if let Err(e) = pause::Linux::sweep(&pause::Live, name) {
                    log(&format!("{name} after a pause: {e}"));
                }
            }
        }
        let _ = std::fs::remove_file(paused_file());
        let mut j = locked(&JOURNAL);
        if QUITTING.load(Ordering::SeqCst) || !j.mode.is_empty() || left == Journal::default() {
            return;
        }
        *j = left;
        log(&format!("putting back {} after Ace Rig ended while it was on", if j.mode.is_empty() { "a mode" } else { &j.mode }));
        let notes = leave(&Pc(&app), &mut j);
        drop(j);
        *locked(&NOTES) = notes;
        let _ = app.emit("modes", ());
    });
}

/// On the way out: the mode is put back, and WSL goes on. Not for ever: what is not done in time
/// is done at the next start, and a pause ends by itself when our end of the pipe closes.
pub fn stop(app: &AppHandle) {
    let (send, done) = std::sync::mpsc::channel();
    let app = app.clone();
    std::thread::spawn(move || {
        {
            let mut j = locked(&JOURNAL);
            if !QUITTING.swap(true, Ordering::SeqCst) {
                leave(&Pc(&app), &mut j);
            }
        }
        let _ = resume_now(&app);
        let _ = send.send(());
    });
    let _ = done.recv_timeout(Duration::from_secs(5));
}

// ---------- pausing WSL ----------

fn paused_file() -> std::path::PathBuf {
    data_dir().join("wsl-paused.txt")
}

fn pause_now(app: &AppHandle) -> Result<(), String> {
    let distros = crate::wsl::list_distros().into_iter().filter(|d| d.state == "Running").map(|d| d.name).collect::<Vec<_>>();
    if let Some(odd) = distros.iter().find(|d| !crate::wsl::valid_name(d)) {
        return Err(format!("{odd} has a name Ace Rig does not pass on."));
    }
    // A command of ours inside WSL would be frozen with the rest, so none may be on its way.
    let _guard = crate::live_lock();
    let mut p = locked(&PAUSE);
    if QUITTING.load(Ordering::SeqCst) {
        return Err("Ace Rig is closing.".into());
    }
    std::fs::create_dir_all(data_dir()).and_then(|_| std::fs::write(paused_file(), distros.join("\n"))).map_err(|e| format!("WSL was not paused, because that could not be noted: {e}"))?;
    let result = p.pause(&pause::Live, &distros);
    if result.is_err() {
        let _ = std::fs::remove_file(paused_file());
    }
    game::log(&data_dir(), &format!("wsl pause: {} programs, {} services, {result:?}", p.programs, p.services));
    drop(p);
    let _ = app.emit("modes", ());
    result
}

fn resume_now(app: &AppHandle) -> Result<(), String> {
    let mut p = locked(&PAUSE);
    if !p.on() {
        return Ok(());
    }
    let result = p.resume(&pause::Live);
    if result.is_ok() {
        let _ = std::fs::remove_file(paused_file());
    }
    game::log(&data_dir(), &format!("wsl resume: {result:?}"));
    drop(p);
    let _ = app.emit("modes", ());
    result
}

/// Before WSL or a distro is stopped: what is frozen could not end tidily. Stops go ahead even
/// if this fails, as WSL can end frozen programs too.
pub fn before_stop() {
    let mut p = locked(&PAUSE);
    if p.on() {
        let result = p.resume(&pause::Live);
        let _ = std::fs::remove_file(paused_file());
        game::log(&data_dir(), &format!("wsl resume before a stop: {result:?}"));
    }
}

/// Now and then: notices when a pause has ended by itself, as when WSL was stopped elsewhere.
pub fn check(app: &AppHandle, wsl_running: bool) {
    let Ok(mut p) = PAUSE.try_lock() else { return };
    if !p.on() || p.held_alive() {
        return;
    }
    if !wsl_running {
        // Nothing to thaw, and asking would start WSL again.
        *p = pause::Pause::new();
        let _ = std::fs::remove_file(paused_file());
        drop(p);
        let _ = app.emit("modes", ());
        return;
    }
    drop(p);
    let app = app.clone();
    std::thread::spawn(move || {
        if locked(&PAUSE).check(&pause::Live) {
            log("the pause of WSL ended by itself");
            let _ = std::fs::remove_file(paused_file());
            let _ = app.emit("modes", ());
        }
    });
}

#[derive(Serialize, Clone, Debug)]
pub struct Paused {
    pub on: bool,
    pub programs: u32,
    pub services: u32,
    pub secs: u64,
}

/// None while a pause or a resume is on its way.
pub fn paused() -> Option<Paused> {
    let p = PAUSE.try_lock().ok()?;
    Some(Paused { on: p.on(), programs: p.programs, services: p.services, secs: p.since.map_or(0, |s| s.elapsed().as_secs()) })
}

pub fn wsl_pause(app: &AppHandle, on: bool) -> Result<(), String> {
    // Chosen by hand, so a mode that did the same no longer undoes it.
    by_hand(app, &["wsl_pause"]);
    if on {
        pause_now(app)
    } else {
        resume_now(app)
    }
}

// ---------- what the windows show ----------

#[derive(Serialize, Clone, Debug)]
pub struct Change {
    name: String,
    before: String,
    set: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct ModesState {
    active: String,
    by: String,
    /// A mode is being turned on or off right now.
    busy: bool,
    modes: Vec<Mode>,
    changed: Vec<Change>,
    notes: Vec<String>,
}

pub fn state(app: &AppHandle) -> ModesState {
    let modes = app.state::<AppState>().settings.lock().unwrap().modes.clone();
    let j = JOURNAL.try_lock().ok().map(|j| j.clone());
    let busy = j.is_none();
    let j = j.unwrap_or_default();
    let changed = j.entries.iter().map(|e| Change { name: item_name(&e.item).into(), before: e.before.clone(), set: e.set.clone() }).collect();
    ModesState { active: j.mode, by: j.by, busy, modes, changed, notes: locked(&NOTES).clone() }
}

/// Saves what a mode does. One that is on is turned on afresh with it.
pub fn edit(app: &AppHandle, mode: Mode) -> Result<(), String> {
    let id = mode.id.clone();
    {
        let st = app.state::<AppState>();
        let mut s = st.settings.lock().unwrap();
        let mut next = s.clone();
        let slot = next.modes.iter_mut().find(|m| m.id == id).ok_or_else(|| format!("unknown mode: {id}"))?;
        *slot = clean(mode, &slot.clone());
        crate::store_settings(&next)?;
        *s = next.clone();
        drop(s);
        let _ = app.emit("settings", next);
    }
    let (active, by) = {
        let j = locked(&JOURNAL);
        (j.mode.clone(), j.by.clone())
    };
    if active == id {
        return choose(app, &id, &by);
    }
    let _ = app.emit("modes", ());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::power::Kind;
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    /// A PC in memory. `gone` cannot be read now, `stuck` cannot be written.
    #[derive(Default)]
    struct Fake {
        now: RefCell<BTreeMap<String, String>>,
        disk: RefCell<Option<Journal>>,
        gone: RefCell<Vec<String>>,
        stuck: RefCell<Vec<String>>,
        full: bool,
        /// Stops working after this many writes, as a crash would.
        dies_after: RefCell<Option<u32>>,
    }
    impl Fake {
        fn new() -> Fake {
            let f = Fake::default();
            for (k, v) in [("plan", "high"), ("mode@ac", "balanced"), ("mode@dc", "balanced"), ("game_mode", "off"), ("keep_awake", "off"), ("wallpaper", MOVES), ("wsl_limits", "- threads, - GB"), ("wsl_pause", "off")] {
                f.set(k, v);
            }
            f
        }
        fn set(&self, k: &str, v: &str) {
            self.now.borrow_mut().insert(k.into(), v.into());
        }
        fn get(&self, k: &str) -> String {
            self.now.borrow()[k].clone()
        }
        fn dead(&self) -> bool {
            *self.dies_after.borrow() == Some(0)
        }
    }
    impl Bench for Fake {
        fn read(&self, item: &str) -> Result<Option<String>, String> {
            if self.gone.borrow().iter().any(|g| g == item) {
                return Err("later".into());
            }
            Ok(self.now.borrow().get(item).cloned())
        }
        fn write(&self, item: &str, value: &str) -> Result<(), String> {
            if self.dead() {
                return Err("dead".into());
            }
            if self.stuck.borrow().iter().any(|g| g == item) {
                return Err("refused".into());
            }
            if let Some(n) = self.dies_after.borrow_mut().as_mut() {
                *n -= 1;
            }
            self.set(item, value);
            Ok(())
        }
        fn save(&self, j: &Journal) -> Result<(), String> {
            if self.full {
                return Err("disk full".into());
            }
            if !self.dead() {
                *self.disk.borrow_mut() = Some(j.clone());
            }
            Ok(())
        }
    }
    fn steps(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }
    const GAMING: [(&str, &str); 4] = [("mode@ac", "performance"), ("game_mode", "on"), ("keep_awake", "on"), ("wallpaper", HELD)];

    #[test]
    fn leaving_puts_everything_back() {
        let (f, mut j) = (Fake::new(), Journal::default());
        let was = f.now.borrow().clone();
        f.set("keep_awake", "off");
        assert!(enter(&f, &mut j, "gaming", "", &steps(&GAMING)).unwrap().is_empty());
        assert_eq!((f.get("mode@ac").as_str(), f.get("game_mode").as_str(), j.entries.len()), ("performance", "on", 4));
        assert!(leave(&f, &mut j).is_empty());
        assert_eq!((&*f.now.borrow(), &j), (&was, &Journal::default()));
        assert_eq!(f.disk.borrow().as_ref(), Some(&Journal::default()));
    }

    #[test]
    fn what_was_already_so_is_not_ours_to_undo() {
        let (f, mut j) = (Fake::new(), Journal::default());
        f.set("keep_awake", "on");
        enter(&f, &mut j, "gaming", "", &steps(&GAMING)).unwrap();
        leave(&f, &mut j);
        assert_eq!(f.get("keep_awake"), "on");
    }

    #[test]
    fn changes_by_hand_stay() {
        let (f, mut j) = (Fake::new(), Journal::default());
        enter(&f, &mut j, "gaming", "", &steps(&GAMING)).unwrap();
        // One in Windows Settings, one from Ace Rig that ends up where the mode had it.
        f.set("mode@ac", "efficiency");
        forget(&f, &mut j, "game_mode");
        let notes = leave(&f, &mut j);
        assert_eq!((f.get("mode@ac").as_str(), f.get("game_mode").as_str(), f.get("keep_awake").as_str()), ("efficiency", "on", "off"));
        assert_eq!(notes, ["Power mode: changed since, so it stays as it is."]);
    }

    #[test]
    fn a_crash_at_any_moment_can_be_put_back() {
        for n in 0..=4 {
            let (f, mut j) = (Fake::new(), Journal::default());
            let was = f.now.borrow().clone();
            *f.dies_after.borrow_mut() = Some(n);
            let _ = enter(&f, &mut j, "gaming", "", &steps(&GAMING));
            drop(j);
            // The next Ace Rig has only the file.
            *f.dies_after.borrow_mut() = None;
            let mut j = f.disk.borrow().clone().unwrap_or_default();
            leave(&f, &mut j);
            assert_eq!(*f.now.borrow(), was, "after {n} changes");
        }
        // The same while a mode is being left.
        for n in 0..=4 {
            let (f, mut j) = (Fake::new(), Journal::default());
            let was = f.now.borrow().clone();
            enter(&f, &mut j, "gaming", "", &steps(&GAMING)).unwrap();
            *f.dies_after.borrow_mut() = Some(n);
            leave(&f, &mut j);
            *f.dies_after.borrow_mut() = None;
            let mut j = f.disk.borrow().clone().unwrap();
            leave(&f, &mut j);
            assert_eq!(*f.now.borrow(), was, "left after {n}");
        }
    }

    #[test]
    fn from_one_mode_to_another_and_back_to_the_start() {
        let (f, mut j) = (Fake::new(), Journal::default());
        let was = f.now.borrow().clone();
        enter(&f, &mut j, "gaming", "", &steps(&GAMING)).unwrap();
        enter(&f, &mut j, "quiet", "", &steps(&[("plan", "balanced plan"), ("mode@ac", "efficiency")])).unwrap();
        assert_eq!((f.get("plan").as_str(), f.get("mode@ac").as_str(), f.get("game_mode").as_str(), j.mode.as_str()), ("balanced plan", "efficiency", "off", "quiet"));
        leave(&f, &mut j);
        assert_eq!(*f.now.borrow(), was);
    }

    #[test]
    fn what_cannot_be_put_back_yet_waits_and_keeps_its_first_value() {
        let (f, mut j) = (Fake::new(), Journal::default());
        enter(&f, &mut j, "gaming", "", &steps(&GAMING)).unwrap();
        f.gone.borrow_mut().push("mode@ac".into());
        assert!(leave(&f, &mut j)[0].contains("is not back yet"));
        assert_eq!((j.mode.as_str(), j.entries.len()), ("", 1));
        f.gone.borrow_mut().clear();
        f.stuck.borrow_mut().push("mode@ac".into());
        // Asked for something else while the old value cannot be written.
        let notes = enter(&f, &mut j, "gaming", "", &steps(&GAMING)).unwrap();
        assert!(notes[0].contains("refused"));
        f.stuck.borrow_mut().clear();
        leave(&f, &mut j);
        assert_eq!((f.get("mode@ac").as_str(), j.entries.len()), ("balanced", 0));
    }

    #[test]
    fn nothing_changes_without_a_note_of_it() {
        let (f, mut j) = (Fake { full: true, ..Fake::new() }, Journal::default());
        let was = f.now.borrow().clone();
        assert!(enter(&f, &mut j, "gaming", "", &steps(&GAMING)).unwrap_err().contains("Nothing was changed"));
        assert_eq!((&*f.now.borrow(), j), (&was, Journal::default()));
    }

    #[test]
    fn a_refused_change_is_said_and_forgotten() {
        let (f, mut j) = (Fake::new(), Journal::default());
        f.stuck.borrow_mut().push("game_mode".into());
        let notes = enter(&f, &mut j, "gaming", "", &steps(&GAMING)).unwrap();
        assert_eq!((notes, j.entries.len()), (vec!["Windows Game Mode: refused".to_string()], 3));
    }

    /// The game watch's change lies on top. `crate::under_watch` decides which value is ours.
    #[test]
    fn with_the_game_watch_in_either_order() {
        let mode = (Some(4), Some(8));
        let start = (None, None);
        // The mode, then a game's rule, then the mode goes, then the game closes.
        let (mut in_force, mut kept) = (start, None);
        crate::under_watch(&mut in_force, &mut kept, mode);
        kept = Some(in_force);
        in_force = (Some(2), Some(4));
        assert_eq!(kept.unwrap_or(in_force), mode, "the mode still sees its own value");
        crate::under_watch(&mut in_force, &mut kept, start);
        assert_eq!(in_force, (Some(2), Some(4)), "the game keeps what its rule gave it");
        in_force = kept.take().unwrap();
        assert_eq!(in_force, start);
        // The game first.
        kept = Some(in_force);
        in_force = (Some(2), Some(4));
        crate::under_watch(&mut in_force, &mut kept, mode);
        in_force = kept.take().unwrap();
        assert_eq!(in_force, mode, "the mode takes over when the game closes");
        crate::under_watch(&mut in_force, &mut kept, start);
        assert_eq!(in_force, start);
    }

    #[test]
    fn what_a_mode_comes_to_here() {
        let [gaming, quiet] = <[Mode; 2]>::try_from(defaults()).unwrap();
        let fast = power::tests::sample(Kind::Performance);
        let (s, n) = plan_of(&gaming, &fast, true, None);
        assert_eq!((s, n), (steps(&GAMING[1..]), vec![]));
        let (s, _) = plan_of(&quiet, &fast, true, None);
        assert_eq!(s[0], ("plan".to_string(), power::BALANCED_PLAN.to_string()));
        let paused = Mode { wsl: "pause".into(), ..Mode::default() };
        assert_eq!(plan_of(&paused, &fast, true, None).0, steps(&[("wsl_pause", "on")]));
        assert_eq!(plan_of(&paused, &fast, false, None), (vec![], vec![]));
        let small = Mode { wsl: "profile".into(), profile: "Gaming".into(), ..Mode::default() };
        assert_eq!(plan_of(&small, &fast, true, Some((Some(4), None))).0, steps(&[("wsl_limits", "4 threads, - GB")]));
        assert_eq!(plan_of(&small, &fast, true, None).1.len(), 1);
    }

    #[test]
    fn no_mode_touches_wsl_unless_it_is_told_to() {
        assert!(defaults().iter().all(|m| m.wsl.is_empty()));
    }

    #[test]
    fn caps_as_text() {
        for c in [(None, None), (Some(4), None), (None, Some(8)), (Some(16), Some(24))] {
            assert_eq!(parse_caps(&caps_text(c)), Some(c));
        }
        assert_eq!(parse_caps("nonsense"), None);
    }

    #[test]
    fn saved_modes_are_brought_into_shape() {
        #[derive(Deserialize)]
        struct S {
            #[serde(deserialize_with = "lenient")]
            modes: Vec<Mode>,
        }
        let read = |t: &str| serde_json::from_str::<S>(t).unwrap().modes;
        for t in [r#"{"modes":null}"#, r#"{"modes":[]}"#, r#"{"modes":[{"id":"evil"}]}"#, r#"{"modes":[{"id":"gaming","power":7}]}"#] {
            assert_eq!(read(t), defaults(), "{t}");
        }
        let m = read(r#"{"modes":[{"id":"quiet","name":"X","power":"turbo","wsl":"delete","keep_awake":true}]}"#);
        assert_eq!(m[1], Mode { id: "quiet".into(), name: "Quiet".into(), keep_awake: true, ..Mode::default() });
    }

    #[test]
    fn the_note_file_comes_and_goes() {
        let path = std::env::temp_dir().join(format!("acerig-mode-{}", std::process::id())).join("mode.json");
        let j = Journal { mode: "gaming".into(), by: String::new(), entries: vec![Entry { item: "plan".into(), before: "a".into(), set: "b".into() }] };
        save_file(&path, &j).unwrap();
        assert_eq!(load_file(&path), j);
        save_file(&path, &Journal::default()).unwrap();
        save_file(&path, &Journal::default()).unwrap();
        assert!(!path.exists() && load_file(&path) == Journal::default());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
