//! Gaming modes: small sets of things Ace Rig can already do and undo, turned on together.
//!
//! Every change is written down before it is made: what it was, and what the mode made of it.
//! Leaving a mode puts back only what still is as the mode left it, so what the user changed by
//! hand meanwhile stays. The notes are a file, so a mode that a crash cut short is put back when
//! Ace Rig next starts. A mode never outlives Ace Rig.
//!
//! The game watch may lower WSL's limits as well. Its change lies on top of ours: while it is
//! there, a mode reads and changes what the watch will put back, not what is in force.

use crate::{data_dir, game, monitors, pause, power, switches, AppState};
use serde::{Deserialize, Deserializer, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};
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
    /// Brightness of every screen that lets Windows set it, in percent. None leaves it alone.
    pub brightness: Option<u32>,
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

fn clean(m: Mode, like: &Mode) -> Mode {
    clean_with(m, like, pause::OFFERED)
}

/// The modes as they may leave this PC. What a mode does with WSL names a profile of this PC,
/// so that stays.
pub fn shared(modes: &[Mode]) -> Vec<Mode> {
    modes.iter().cloned().map(|m| Mode { wsl: String::new(), profile: String::new(), ..m }).collect()
}

/// Takes what modes from elsewhere do, for the modes that are here. Each keeps its own say over
/// WSL.
pub fn take(now: &mut [Mode], from: &serde_json::Value) {
    let from: Vec<Mode> = from.as_array().into_iter().flatten().filter_map(|m| serde_json::from_value(m.clone()).ok()).collect();
    for slot in now.iter_mut() {
        if let Some(m) = from.iter().find(|m| m.id == slot.id) {
            *slot = clean(Mode { wsl: slot.wsl.clone(), profile: slot.profile.clone(), ..m.clone() }, slot);
        }
    }
}

/// After the saved modes were changed from elsewhere: the one in force takes it over. It may
/// wait for WSL, so not on a thread that must answer.
pub fn refresh(app: &AppHandle) {
    let (active, by) = {
        let j = locked(&JOURNAL);
        (j.mode.clone(), j.by.clone())
    };
    if active.is_empty() {
        let _ = app.emit("modes", ());
    } else if let Err(e) = change(app, &active, &by, true) {
        log(&e);
    }
}

fn clean_with(mut m: Mode, like: &Mode, can_pause: bool) -> Mode {
    (m.id, m.name) = (like.id.clone(), like.name.clone());
    if !power::MODES.iter().any(|p| p.0 == m.power) {
        m.power.clear();
    }
    if m.wsl != "profile" && !(m.wsl == "pause" && can_pause) {
        m.wsl.clear();
    }
    m.brightness = m.brightness.map(|b| b.min(100));
    m
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Entry {
    pub item: String,
    pub before: String,
    pub set: String,
    /// When it was noted. None for one from before a restart.
    #[serde(skip)]
    pub at: Option<Instant>,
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
    /// Whether a value can never be put back, such as a power plan that has been deleted.
    fn lost(&self, _item: &str, _value: &str) -> bool {
        false
    }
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
        _ if item.starts_with(monitors::ITEM) => "Screen brightness",
        _ => item,
    }
}

/// Puts back what the mode in force changed. Answers with what could not be done as asked. What
/// cannot be read or written now stays noted, for the next time.
pub fn leave(b: &dyn Bench, j: &mut Journal) -> Vec<String> {
    leave_but(b, j, &|_| false)
}

/// The same for all but the items that `keep` names, which stay changed and noted.
fn leave_but(b: &dyn Bench, j: &mut Journal, keep: &dyn Fn(&str) -> bool) -> Vec<String> {
    let mut notes = Vec::new();
    j.mode.clear();
    j.by.clear();
    let mut later = Vec::new();
    while let Some(e) = j.entries.pop() {
        if keep(&e.item) {
            later.insert(0, e);
            continue;
        }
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
            if b.lost(&e.item, &e.before) {
                notes.push(format!("{name}: the one from before is no longer on this PC, so it stays as it is."));
            } else {
                notes.push(format!("{name} is not back yet: {why}"));
                later.insert(0, e);
            }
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
    let notes = leave(b, j);
    begin(b, j, id, by, steps, notes)
}

/// What a mode does to WSL waits until it is next turned on: nobody expects a choice in a list to
/// stop or squeeze what is running at that moment.
fn waits(item: &str) -> bool {
    item.starts_with("wsl_")
}

/// The mode in force has been edited: all of it but its say over WSL is turned on afresh.
/// `plan` is asked once the old way of it is undone, as the PC is by then.
pub fn redo(b: &dyn Bench, j: &mut Journal, plan: &dyn Fn() -> (Vec<(String, String)>, Vec<String>)) -> Result<Vec<String>, String> {
    let (id, by) = (j.mode.clone(), j.by.clone());
    let mut notes = leave_but(b, j, &waits);
    let (steps, skipped) = plan();
    notes.extend(skipped);
    let steps: Vec<_> = steps.into_iter().filter(|(i, _)| !waits(i)).collect();
    begin(b, j, &id, &by, &steps, notes)
}

fn begin(b: &dyn Bench, j: &mut Journal, id: &str, by: &str, steps: &[(String, String)], mut notes: Vec<String>) -> Result<Vec<String>, String> {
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
        j.entries.push(Entry { item: item.clone(), before: before.clone(), set: want.clone(), at: Some(Instant::now()) });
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

fn is_screen(item: &str) -> bool {
    item.starts_with(monitors::ITEM)
}

/// The same on the way out, where time is short: a screen that does not answer must not keep the
/// power mode and the rest from going back, so the screens come last.
pub fn leave_in_a_hurry(b: &dyn Bench, j: &mut Journal) {
    leave_but(b, j, &is_screen);
    leave(b, j);
}

/// No mode is on, but a screen has not gone back to its brightness.
fn owed(j: &Journal) -> Vec<String> {
    if j.mode.is_empty() { j.entries.iter().filter_map(|e| e.item.strip_prefix(monitors::ITEM)).map(String::from).collect() } else { Vec::new() }
}

/// The user has changed this by hand, so leaving the mode must not touch it. A mode may have come
/// in between, and what it noted after that stays.
pub fn forget(b: &dyn Bench, j: &mut Journal, item: &str, at: Instant) {
    let n = j.entries.len();
    j.entries.retain(|e| e.item != item || e.at.is_some_and(|t| t > at));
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
        let running = || crate::wsl_known(&st);
        match item {
            "plan" => power::plan().map(Some).ok_or_else(|| "Windows does not say which plan is in force.".into()),
            "mode@ac" => power::read_mode(false).map(Some),
            "mode@dc" => power::read_mode(true).map(Some),
            "game_mode" | "keep_awake" => Ok(Some(on_off(switches::state(item)))),
            "wallpaper" => Ok(Some(if HOLD_WALLPAPER.load(Ordering::SeqCst) { HELD } else { MOVES }.into())),
            "wsl_limits" | "wsl_pause" if running().is_none() => Err("Ace Rig has not looked at WSL yet.".into()),
            "wsl_limits" if running() == Some(false) => Ok(None),
            "wsl_limits" => crate::base_caps(&st).map(|c| Some(caps_text(c))),
            "wsl_pause" if running() == Some(false) => Ok(None),
            "wsl_pause" => Ok(Some(on_off(locked(&PAUSE).on()))),
            _ if item.starts_with(monitors::ITEM) => monitors::mode_read(&item[monitors::ITEM.len()..]),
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
            _ if item.starts_with(monitors::ITEM) => monitors::mode_write(&item[monitors::ITEM.len()..], value),
            _ => Err("unknown item".into()),
        }
    }

    fn save(&self, j: &Journal) -> Result<(), String> {
        save_file(&file(), j)
    }

    fn lost(&self, item: &str, value: &str) -> bool {
        item == "plan" && crate::win::power_plans().is_ok_and(|p| plan_lost(p.iter().map(|p| p.guid.as_str()), value))
    }
}

/// An empty list is Windows not saying, not every plan being gone.
fn plan_lost<'a>(plans: impl Iterator<Item = &'a str>, value: &str) -> bool {
    let plans: Vec<_> = plans.collect();
    !plans.is_empty() && !plans.iter().any(|g| g.eq_ignore_ascii_case(value))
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

/// Adds the brightness of the screens that are here now. Asked last, as screens are slow.
fn with_screens(m: &Mode, (mut steps, mut notes): (Vec<(String, String)>, Vec<String>)) -> (Vec<(String, String)>, Vec<String>) {
    if let Some(b) = m.brightness {
        let screens = monitors::mode_steps(b);
        if screens.is_empty() {
            notes.push("Screen brightness was left alone: none of the screens lets Windows set it.".into());
        }
        steps.extend(screens);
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
    change(app, id, by, false)
}

/// `edited` is for the mode in force after its settings changed.
fn change(app: &AppHandle, id: &str, by: &str, edited: bool) -> Result<(), String> {
    let mode = if id.is_empty() { None } else { Some(find(app, id).ok_or_else(|| format!("unknown mode: {id}"))?) };
    crate::wait_for_wsl_state(app, Duration::from_secs(8));
    let mut j = locked(&JOURNAL);
    if QUITTING.load(Ordering::SeqCst) {
        return Ok(());
    }
    let pc = Pc(app);
    let result = match mode {
        // Turned off or changed for another in the meantime.
        Some(_) if edited && j.mode != id => return Ok(()),
        Some(m) if edited => redo(&pc, &mut j, &|| with_screens(&m, plan_of(&m, &power::state(), false, None))),
        None => Ok(leave(&pc, &mut j)),
        Some(m) => {
            // What it takes is worked out after the old mode is gone, as the PC is by then.
            let mut notes = leave(&pc, &mut j);
            let st = app.state::<AppState>();
            let running = crate::wsl_up(&st);
            let caps = if m.wsl == "profile" && running { crate::profile_caps(&st, &m.profile) } else { None };
            let (steps, skipped) = with_screens(&m, plan_of(&m, &power::state(), running, caps));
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
    keep_trying(app);
    result.map(|_| ())
}

static TRYING: AtomicBool = AtomicBool::new(false);
const LOOK: Duration = Duration::from_secs(5);
const TRY_AGAIN: Duration = Duration::from_secs(60);

/// A screen that was off, unplugged or silent goes back to its brightness once it answers. Runs
/// only while one is owed that: it tries when the screens change, and once a minute.
fn keep_trying(app: &AppHandle) {
    if owed(&locked(&JOURNAL)).is_empty() || TRYING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let mut tried = Instant::now();
        loop {
            std::thread::sleep(LOOK);
            let ids = {
                let j = locked(&JOURNAL);
                let ids = owed(&j);
                if ids.is_empty() || QUITTING.load(Ordering::SeqCst) {
                    // While the notes are held, so that whoever adds one starts this again.
                    TRYING.store(false, Ordering::SeqCst);
                    return;
                }
                ids
            };
            if !monitors::changed() && tried.elapsed() < TRY_AGAIN {
                continue;
            }
            // Without the notes, or a mode could not be chosen meanwhile.
            monitors::wake(&ids);
            tried = Instant::now();
            let mut j = locked(&JOURNAL);
            if owed(&j).is_empty() || QUITTING.load(Ordering::SeqCst) {
                continue;
            }
            let notes = leave_but(&Pc(&app), &mut j, &|i| !is_screen(i));
            let done = owed(&j).len() < ids.len();
            drop(j);
            if done {
                log("a screen has its own brightness back");
            }
            let mut shown = locked(&NOTES);
            shown.retain(|n| !n.starts_with(item_name(monitors::ITEM)));
            shown.extend(notes);
            drop(shown);
            let _ = app.emit("modes", ());
        }
    });
}

/// The user changed this from Ace Rig just now, outside the modes.
pub fn by_hand(app: &AppHandle, items: &[&str]) {
    by_hand_at(app, items, Instant::now());
}

pub fn by_hand_at(app: &AppHandle, items: &[&str], at: Instant) {
    let mut j = locked(&JOURNAL);
    for i in items {
        forget(&Pc(app), &mut j, i, at);
    }
}

/// A mode with a say over WSL is on, so the game watch need not ask as well.
pub fn has_wsl(app: &AppHandle) -> bool {
    // The sampler asks, and must not wait while a mode is being changed.
    let Ok(j) = JOURNAL.try_lock() else { return false };
    let id = j.mode.clone();
    drop(j);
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
        crate::wait_for_wsl_state(&app, Duration::from_secs(30));
        for name in paused.lines().filter(|n| crate::wsl::valid_name(n)) {
            // The script let it go when Ace Rig ended. This is for one that was killed as well.
            // It asks first whether the distro is running, so it starts none.
            let _guard = crate::live_lock();
            if let Err(e) = pause::Linux::sweep(&pause::Live, name) {
                log(&format!("{name} after a pause: {e}"));
                // Shown as paused, with Resume to try again.
                locked(&PAUSE).adopt(name);
            }
        }
        forget_pause();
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
        keep_trying(&app);
    });
}

/// On the way out: the mode is put back, and WSL goes on. Not for ever: what is not done in time
/// is done at the next start, and a pause ends by itself when our end of the pipe closes.
pub fn stop(app: &AppHandle) {
    let (send, done) = std::sync::mpsc::channel();
    let app = app.clone();
    std::thread::spawn(move || {
        // What is frozen goes on first: the rest may have to wait for a mode that is changing.
        let first = !QUITTING.swap(true, Ordering::SeqCst);
        let _ = resume_now(&app);
        if first {
            leave_in_a_hurry(&Pc(&app), &mut locked(&JOURNAL));
        }
        let _ = send.send(());
    });
    let _ = done.recv_timeout(Duration::from_secs(5));
}

// ---------- pausing WSL ----------

fn paused_file() -> std::path::PathBuf {
    data_dir().join("wsl-paused.txt")
}

static LEFT_OUT: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The note that something is paused goes once nothing is.
fn forget_pause() {
    if !locked(&PAUSE).on() {
        let _ = std::fs::remove_file(paused_file());
    }
}

fn pause_now(app: &AppHandle) -> Result<(), String> {
    if !pause::OFFERED {
        return Err("Pausing WSL is not offered in this version.".into());
    }
    let (distros, left_out) = pause::split(&crate::wsl::list_distros());
    if distros.is_empty() && !left_out.is_empty() {
        return Err(format!("Only {} is running, which Ace Rig does not pause.", left_out.join(" and ")));
    }
    *locked(&LEFT_OUT) = left_out.clone();
    // A command of ours inside WSL would be frozen with the rest, so none may be on its way.
    let _guard = crate::live_lock();
    let mut p = locked(&PAUSE);
    if QUITTING.load(Ordering::SeqCst) {
        return Err("Ace Rig is closing.".into());
    }
    if !p.on() {
        std::fs::create_dir_all(data_dir()).and_then(|_| std::fs::write(paused_file(), distros.join("\n"))).map_err(|e| format!("WSL was not paused, because that could not be noted: {e}"))?;
    }
    let result = p.pause(&pause::Live, &distros);
    if !p.on() {
        let _ = std::fs::remove_file(paused_file());
    }
    game::log(&data_dir(), &format!("wsl pause: {} programs, {} services, left out {left_out:?}, {result:?}", p.programs, p.services));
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
        if !p.on() {
            let _ = std::fs::remove_file(paused_file());
        }
        game::log(&data_dir(), &format!("wsl resume before a stop: {result:?}"));
    }
}

/// A distro, or all of WSL, has been stopped, and with it whatever was still frozen there.
pub fn stopped(distro: Option<&str>) {
    let mut p = locked(&PAUSE);
    if p.on() {
        p.ended(distro);
        drop(p);
        forget_pause();
    }
}

/// Now and then: notices when a pause has ended by itself, as when WSL was stopped elsewhere.
pub fn check(app: &AppHandle, wsl_running: bool) {
    let Ok(mut p) = PAUSE.try_lock() else { return };
    // What did not answer to Resume waits for the next one, unless WSL has gone altogether.
    if !p.on() || p.held_alive() && (wsl_running || p.stuck().is_empty()) {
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
    /// Did not go on when asked to, so Resume is to be pressed again.
    pub stuck: Vec<String>,
    /// Running, but not paused with the rest: they belong to another program, or are version 1.
    pub left_out: Vec<String>,
}

/// None while a pause or a resume is on its way.
pub fn paused() -> Option<Paused> {
    let p = PAUSE.try_lock().ok()?;
    Some(Paused { on: p.on(), programs: p.programs, services: p.services, secs: p.since.map_or(0, |s| s.elapsed().as_secs()), stuck: p.stuck(), left_out: locked(&LEFT_OUT).clone() })
}

pub fn wsl_pause(app: &AppHandle, on: bool) -> Result<(), String> {
    if on {
        pause_now(app)?;
    } else {
        resume_now(app)?;
    }
    // Chosen by hand, so a mode that did the same no longer undoes it. The notes may be in use by
    // a mode that is changing, which is no reason to keep the answer waiting.
    let (app, at) = (app.clone(), Instant::now());
    std::thread::spawn(move || by_hand_at(&app, &["wsl_pause"], at));
    Ok(())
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

/// The mode that is on, or "", and all of them by id and name. None while one is being changed.
pub fn short(app: &AppHandle) -> Option<(String, Vec<(String, String)>)> {
    let on = JOURNAL.try_lock().ok()?.mode.clone();
    let all = app.state::<AppState>().settings.lock().unwrap().modes.iter().map(|m| (m.id.clone(), m.name.clone())).collect();
    Some((on, all))
}

/// Saves what a mode does. One that is on takes it over at once, apart from its say over WSL.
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
        return change(app, &id, &by, true);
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
        /// Values that no longer exist.
        lost: RefCell<Vec<String>>,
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
        fn lost(&self, _item: &str, value: &str) -> bool {
            self.lost.borrow().iter().any(|v| v == value)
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
        forget(&f, &mut j, "game_mode", Instant::now());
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

    #[test]
    fn editing_a_mode_that_is_on_leaves_wsl_as_it_is() {
        // Not paused, and "Pause" is passed over in the list.
        let (f, mut j) = (Fake::new(), Journal::default());
        let was = f.now.borrow().clone();
        enter(&f, &mut j, "gaming", "vodka", &steps(&GAMING)).unwrap();
        redo(&f, &mut j, &|| {
            assert_eq!(f.get("mode@ac"), "balanced", "asked after the old way is undone");
            (steps(&[("mode@ac", "efficiency"), ("wsl_pause", "on")]), vec![])
        })
        .unwrap();
        assert_eq!((f.get("wsl_pause").as_str(), f.get("mode@ac").as_str(), f.get("game_mode").as_str()), ("off", "efficiency", "off"));
        assert_eq!((j.mode.as_str(), j.by.as_str()), ("gaming", "vodka"));
        leave(&f, &mut j);
        assert_eq!(*f.now.borrow(), was);
        // Limited, and that is taken out of the mode: it stays, and leaving still puts it back.
        enter(&f, &mut j, "gaming", "", &steps(&[("wsl_limits", "4 threads, 8 GB"), ("game_mode", "on")])).unwrap();
        redo(&f, &mut j, &|| (steps(&[("keep_awake", "on")]), vec![])).unwrap();
        assert_eq!((f.get("wsl_limits").as_str(), f.get("game_mode").as_str(), f.get("keep_awake").as_str()), ("4 threads, 8 GB", "off", "on"));
        assert!(f.disk.borrow().as_ref().unwrap().entries.iter().any(|e| e.item == "wsl_limits"));
        leave(&f, &mut j);
        assert_eq!(*f.now.borrow(), was);
    }

    #[test]
    fn a_power_plan_that_was_deleted_is_let_go_of_once() {
        let (f, mut j) = (Fake::new(), Journal::default());
        enter(&f, &mut j, "quiet", "", &steps(&[("plan", "balanced plan")])).unwrap();
        f.stuck.borrow_mut().push("plan".into());
        f.lost.borrow_mut().push("high".into());
        assert!(leave(&f, &mut j)[0].contains("no longer on this PC"));
        assert!(j.entries.is_empty() && leave(&f, &mut j).is_empty());
        assert!(plan_lost(["a", "b"].into_iter(), "c") && !plan_lost(["a", "C"].into_iter(), "c") && !plan_lost([].into_iter(), "c"));
    }

    /// WSL not having been looked at yet is an error from `read`, not "stopped".
    #[test]
    fn limits_wait_for_the_first_look_at_wsl() {
        let (f, mut j) = (Fake::new(), Journal::default());
        enter(&f, &mut j, "gaming", "", &steps(&[("wsl_limits", "4 threads, 8 GB")])).unwrap();
        f.gone.borrow_mut().push("wsl_limits".into());
        leave(&f, &mut j);
        assert_eq!(j.entries.len(), 1);
        let (known, asks) = (include_str!("lib.rs"), include_str!("modes.rs"));
        assert!(known.contains("fn wsl_known(") && asks.contains("running().is_none() => Err("));
    }

    #[test]
    fn each_screen_goes_back_to_its_own_brightness() {
        let (f, mut j) = (Fake::new(), Journal::default());
        f.set("screen:a", "100");
        f.set("screen:b", "62");
        enter(&f, &mut j, "quiet", "", &steps(&[("screen:a", "40"), ("screen:b", "52")])).unwrap();
        // One is unplugged when the mode goes. It waits, and is put back when it is there again.
        f.gone.borrow_mut().push("screen:b".into());
        let notes = leave(&f, &mut j);
        assert!(notes[0].starts_with("Screen brightness is not back yet"));
        assert_eq!((f.get("screen:a").as_str(), j.entries.len()), ("100", 1));
        f.gone.borrow_mut().clear();
        leave(&f, &mut j);
        assert_eq!((f.get("screen:b").as_str(), j.entries.len()), ("62", 0));
        assert!(defaults().iter().all(|m| m.brightness.is_none()), "left alone unless chosen");
        assert_eq!(clean(Mode { brightness: Some(400), ..Mode::default() }, &defaults()[0]).brightness, Some(100));
    }

    #[test]
    fn a_change_by_hand_forgets_only_what_was_noted_before_it() {
        let (f, mut j) = (Fake::new(), Journal::default());
        f.set("screen:a", "70");
        // The slider, then a mode right after it. The word of the slider comes last.
        let slid = Instant::now();
        std::thread::sleep(Duration::from_millis(2));
        enter(&f, &mut j, "quiet", "", &steps(&[("screen:a", "20")])).unwrap();
        forget(&f, &mut j, "screen:a", slid);
        assert_eq!(j.entries.len(), 1);
        leave(&f, &mut j);
        assert_eq!(f.get("screen:a"), "70");
        // Moved while the mode is on, or after a restart, it is the user's.
        enter(&f, &mut j, "quiet", "", &steps(&[("screen:a", "20")])).unwrap();
        forget(&f, &mut j, "screen:a", Instant::now());
        assert!(j.entries.is_empty());
        j.entries.push(Entry { item: "screen:a".into(), before: "70".into(), set: "20".into(), at: None });
        forget(&f, &mut j, "screen:a", slid);
        assert!(j.entries.is_empty());
    }

    #[test]
    fn a_silent_screen_is_owed_its_brightness_and_nothing_else_waits_for_it() {
        let (f, mut j) = (Fake::new(), Journal::default());
        f.set("screen:a", "100");
        let mut all = steps(&GAMING);
        all.push(("screen:a".into(), "30".into()));
        enter(&f, &mut j, "gaming", "", &all).unwrap();
        assert!(owed(&j).is_empty(), "not while a mode is on");
        // Ace Rig is stopped right when the screen's turn comes: the rest is back.
        *f.dies_after.borrow_mut() = Some(GAMING.len() as u32);
        leave_in_a_hurry(&f, &mut j);
        assert_eq!((f.get("mode@ac").as_str(), f.get("game_mode").as_str(), f.get("screen:a").as_str()), ("balanced", "off", "30"));
        *f.dies_after.borrow_mut() = None;
        let mut j = f.disk.borrow().clone().unwrap();
        j.entries.retain(|e| is_screen(&e.item));
        assert_eq!((owed(&j), j.entries.len()), (vec!["a".to_string()], 1));
        // It does not answer, then it does. What else is noted is not touched by that.
        j.entries.push(Entry { item: "game_mode".into(), before: "on".into(), set: "off".into(), at: None });
        f.gone.borrow_mut().push("screen:a".into());
        leave_but(&f, &mut j, &|i| !is_screen(i));
        assert_eq!((owed(&j).len(), j.entries.len()), (1, 2));
        f.gone.borrow_mut().clear();
        assert!(leave_but(&f, &mut j, &|i| !is_screen(i)).is_empty());
        assert_eq!((f.get("screen:a").as_str(), f.get("game_mode").as_str(), owed(&j).len(), j.entries.len()), ("100", "off", 0, 1));
    }

    #[test]
    fn a_pause_is_only_kept_while_it_is_offered() {
        let like = &defaults()[0];
        let m = Mode { wsl: "pause".into(), ..like.clone() };
        assert_eq!(clean_with(m.clone(), like, false).wsl, "");
        assert_eq!(clean_with(m, like, true).wsl, "pause");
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
        let j = Journal { mode: "gaming".into(), by: String::new(), entries: vec![Entry { item: "plan".into(), before: "a".into(), set: "b".into(), at: None }] };
        save_file(&path, &j).unwrap();
        assert_eq!(load_file(&path), j);
        save_file(&path, &Journal::default()).unwrap();
        save_file(&path, &Journal::default()).unwrap();
        assert!(!path.exists() && load_file(&path) == Journal::default());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
