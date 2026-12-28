//! Graphics cards: readings, and the settings their driver offers.
//!
//! One thread owns the driver connection (`backend`), so nothing here is shared between
//! threads and a slow driver cannot hold up the interface. `Engine` decides what may be
//! changed and is tested against a made-up card; `windows` and `adlx` talk to the real one.
//!
//! No clock or voltage is ever changed. A power or fan change is a trial: the earlier values
//! are saved to disk first, and they come back after 15 seconds unless the user keeps the
//! change. If Ace Rig or the PC stops during a trial, they come back at the next start.
//!
//! A driver may answer before it has acted, or report a timeout and act later. So one look is
//! never the last word: the earlier values are always written back, whatever the driver says
//! is set, and the saved copy goes only once they have held for a while.

#[cfg(windows)]
mod adlx;
#[cfg(windows)]
mod windows;

use crate::controls::{Control, Kind, Pending};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, sync_channel, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const TRIAL: Duration = Duration::from_secs(15);
/// Between attempts to put values back when the driver would not take them.
const AGAIN: Duration = Duration::from_secs(5);
/// The same once it looks hopeless, as when the card is no longer there.
const SELDOM: Duration = Duration::from_secs(30);
/// Between looks at values that seem to be back.
const LOOK: Duration = Duration::from_secs(2);
/// How long the earlier values must hold, after the last write, to count as back.
const HOLD: Duration = Duration::from_secs(10);
/// The same when the driver never accepted a write: they may just never have changed.
const HOLD_REFUSED: Duration = Duration::from_secs(30);
/// How long a change is given to show in what the driver says.
const SHOWS: Duration = Duration::from_secs(2);
/// Failed attempts after which the user may give up on putting values back.
const STUCK: u32 = 3;
/// Longer than any answer the driver should need.
const PATIENCE: Duration = Duration::from_secs(15);
const POWER_FAN: &str = "Power and fan";

/// Load is a percentage. A missing reading is None, never 0; a 0 is a real 0, such as a fan
/// that has stopped.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Metrics {
    pub load: Option<f64>,
    pub temp_c: Option<f64>,
    pub hotspot_c: Option<f64>,
    pub mem_temp_c: Option<f64>,
    pub power_w: Option<f64>,
    pub core_mhz: Option<f64>,
    pub mem_mhz: Option<f64>,
    pub vram_used_mb: Option<f64>,
    pub vram_total_mb: Option<f64>,
    pub fan_rpm: Option<f64>,
    pub voltage_mv: Option<f64>,
    /// Frames a second of the game in front, where the card counts them.
    pub fps: Option<f64>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Adapter {
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub driver: String,
    pub metrics: Metrics,
    pub controls: Vec<Control>,
    pub note: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct GpuState {
    pub adapters: Vec<Adapter>,
    pub pending: Option<Pending>,
}

/// Why the driver did not do something.
#[derive(Debug)]
#[cfg_attr(not(windows), allow(dead_code))]
enum Fault {
    /// It said no.
    Refused(String),
    /// It went away: a crash, an update or a card that left. Start again.
    Gone(String),
}
#[cfg_attr(not(windows), allow(dead_code))]
impl Fault {
    fn text(&self) -> String {
        match self {
            Fault::Refused(s) | Fault::Gone(s) => s.clone(),
        }
    }
}

/// The cards, real or made up. Values handed to `write` have been checked.
trait Backend {
    fn adapters(&mut self) -> Vec<Adapter>;
    fn metrics(&mut self) -> Vec<(String, Metrics)>;
    fn write(&mut self, adapter: &str, id: &str, value: &Value) -> Result<(), String>;
    fn reset(&mut self, adapter: &str) -> Result<(), String>;
    /// The clock, which the made-up card runs by hand.
    fn now(&self) -> Instant {
        Instant::now()
    }
    fn pause(&mut self, d: Duration) {
        std::thread::sleep(d);
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
fn control(id: &str, label: &str, help: &str, group: &str, kind: Kind, value: Option<Value>, default: Option<Value>) -> Control {
    Control {
        id: id.into(),
        label: label.into(),
        help: help.into(),
        group: group.into(),
        kind,
        // Without knowing the value now there is no way back, so it is not offered.
        locked: value.is_none().then(|| "The driver did not say what this is set to.".to_string()),
        value: value.unwrap_or(Value::Null),
        default: default.unwrap_or(Value::Null),
        confirm: false,
        needs: String::new(),
    }
}

// ---------- the fan curve ----------

/// (°C, lowest fan speed in %). Straight lines between; the last speed holds above it.
const FLOOR: [[f64; 2]; 5] = [[60.0, 0.0], [70.0, 25.0], [80.0, 40.0], [90.0, 60.0], [100.0, 80.0]];

#[cfg_attr(not(windows), allow(dead_code))]
fn curve_help() -> String {
    let steps: Vec<String> = FLOOR[1..].iter().map(|[t, s]| format!("{s}% at {t}°C")).collect();
    format!(
        "How fast the fans turn at each temperature. The speed may never fall as it gets hotter. To protect the card it must be at least {}, or what the driver's own curve gives if that is less.",
        steps.join(", ")
    )
}

fn speed_at(curve: &[[f64; 2]], t: f64) -> f64 {
    let Some(next) = curve.iter().position(|p| p[0] >= t) else { return curve.last().map_or(0.0, |p| p[1]) };
    if next == 0 {
        return curve[0][1];
    }
    let ([t0, s0], [t1, s1]) = (curve[next - 1], curve[next]);
    s0 + (s1 - s0) * (t - t0) / (t1 - t0)
}

fn points_of(v: &Value) -> Option<Vec<[f64; 2]>> {
    serde_json::from_value(v.clone()).ok()
}

/// The least a driver's own curve must give to be believed. One that gives less is blank or
/// misread, and must not take the floor away.
const BELIEVABLE: [[f64; 2]; 5] = [[60.0, 0.0], [70.0, 15.0], [80.0, 25.0], [90.0, 40.0], [100.0, 60.0]];

fn believable(curve: &[[f64; 2]], x_max: f64) -> bool {
    !curve.is_empty()
        && curve.windows(2).all(|w| w[1][0] > w[0][0] && w[1][1] >= w[0][1])
        && (60..=(x_max.max(100.0) as i32)).map(f64::from).all(|t| speed_at(curve, t) + 0.5 >= speed_at(&BELIEVABLE, t))
}

/// Refuses a curve that could let the card run hot.
fn check_curve(curve: &[[f64; 2]], normal: Option<&[[f64; 2]]>, x_max: f64, y_max: f64) -> Result<(), String> {
    let normal = normal.filter(|n| believable(n, x_max));
    if normal == Some(curve) {
        return Ok(());
    }
    for w in curve.windows(2) {
        if w[1][0] <= w[0][0] {
            return Err("Each point of the fan curve must be at a higher temperature than the one before.".into());
        }
        if w[1][1] < w[0][1] {
            return Err("The fan speed may not fall as the card gets hotter.".into());
        }
    }
    // Every whole degree, and past the last point, where its speed holds.
    for t in (FLOOR[0][0] as i32)..=(x_max.max(100.0) as i32) {
        let t = f64::from(t);
        let own = normal.map_or(f64::INFINITY, |n| speed_at(n, t));
        let floor = speed_at(&FLOOR, t).min(own).min(y_max);
        if speed_at(curve, t) + 0.5 < floor {
            return Err(format!("At {t}°C the fan must run at {floor:.0}% or more, to protect the card. This curve gives {:.0}%.", speed_at(curve, t)));
        }
    }
    Ok(())
}

/// The value in the form the driver takes, or why it cannot be used.
fn check_value(c: &Control, value: &Value) -> Result<Value, String> {
    let wrong = || format!("That is not a value for {}.", c.label);
    match &c.kind {
        Kind::Toggle => value.as_bool().map(Value::from).ok_or_else(wrong),
        Kind::Range { min, max, step, unit } => {
            let v = value.as_f64().ok_or_else(wrong)?;
            if v < *min || v > *max {
                return Err(format!("{} goes from {min} to {max}{unit}.", c.label));
            }
            let v = (min + ((v - min) / step).round() * step).min(*max);
            Ok(Value::from(v.round() as i64))
        }
        Kind::Curve { x_min, x_max, y_min, y_max, points, .. } => {
            let mut curve = points_of(value).ok_or_else(wrong)?;
            if curve.len() != *points {
                return Err(format!("{} needs {points} points.", c.label));
            }
            for p in &mut curve {
                *p = [p[0].round(), p[1].round()];
                if p[0] < *x_min || p[0] > *x_max || p[1] < *y_min || p[1] > *y_max {
                    return Err(format!("{} goes from {x_min} to {x_max}°C and from {y_min} to {y_max}%.", c.label));
                }
            }
            check_curve(&curve, points_of(&c.default).as_deref(), *x_max, *y_max)?;
            Ok(serde_json::json!(curve))
        }
        _ => Err(wrong()),
    }
}

/// 5 and 5.0 are the same setting.
fn same(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64(), a.as_array(), b.as_array()) {
        (Some(a), Some(b), ..) => (a - b).abs() < 0.5,
        (.., Some(a), Some(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b)),
        _ => a == b,
    }
}

fn show(v: &Value) -> String {
    match v {
        Value::Bool(b) => if *b { "on" } else { "off" }.into(),
        Value::Null => "nothing".into(),
        Value::Array(_) => "a different curve".into(),
        v => v.to_string(),
    }
}

// ---------- trials ----------

/// On disk from before a trial's first write until the earlier values have held, or the user
/// has kept the change.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Record {
    adapter: String,
    id: String,
    label: String,
    /// Every power and fan setting as it was: changing one can move another.
    before: Vec<(String, Value)>,
    /// What was asked for.
    #[serde(default)]
    tried: Value,
    /// The earlier values were written back and seen; only a late change could follow.
    #[serde(default)]
    returned: bool,
}

struct Trial {
    record: Record,
    phase: Phase,
}

#[derive(Clone, Copy)]
enum Phase {
    /// The user has until then to keep it.
    Running(Instant),
    Back(Back),
}

/// The earlier values are going back.
#[derive(Clone, Copy)]
struct Back {
    next: Instant,
    /// The trial's own setting was written back and the driver accepted that.
    written: bool,
    /// Since when they have all been in place, or since the last write if that is later.
    held: Option<Instant>,
    /// As of the last look.
    in_place: bool,
    failed: u32,
    /// From an earlier run that had already seen them in place.
    was_done: bool,
}

impl Back {
    fn new(now: Instant) -> Self {
        Back { next: now, written: false, held: None, in_place: false, failed: 0, was_done: false }
    }
    fn stuck(&self) -> bool {
        !self.in_place && self.failed >= STUCK
    }
}

/// Fully on disk before it returns: the next thing to happen may be a crash.
fn save<T: Serialize>(path: &Path, what: &T) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let temp = path.with_extension("tmp");
    let mut f = std::fs::File::create(&temp)?;
    f.write_all(&serde_json::to_vec_pretty(what)?)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(temp, path)
}

/// What is saved there, if anything. A file that cannot be read is set aside, not lost.
fn load<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>, ()> {
    let Some(raw) = std::fs::read(path).ok().filter(|raw| !raw.is_empty()) else { return Ok(None) };
    serde_json::from_slice(&raw).map(Some).map_err(|_| {
        let _ = std::fs::rename(path, path.with_extension("unreadable"));
    })
}

fn value_in<'a>(all: &'a [Control], id: &str) -> Option<&'a Value> {
    all.iter().find(|c| c.id == id).map(|c| &c.value)
}

/// The saved values that are not in place.
fn astray(r: &Record, now: &[Control]) -> Vec<(String, Value)> {
    r.before.iter().filter(|(id, v)| !value_in(now, id).is_some_and(|n| same(n, v))).cloned().collect()
}

fn key(adapter: &str, id: &str) -> String {
    format!("{adapter}|{id}")
}

struct Engine<B: Backend> {
    backend: B,
    file: PathBuf,
    trial: Option<Trial>,
    /// How the settings that are not trials were before Ace Rig first changed each, by
    /// "card|setting". The driver tells no defaults for them.
    before: BTreeMap<String, Value>,
    before_file: PathBuf,
    /// What to tell the user about each card, from the last change. "" is for no one card.
    said: HashMap<String, String>,
}

impl<B: Backend> Engine<B> {
    fn new(backend: B, file: PathBuf) -> Self {
        let before_file = file.with_file_name("gpu-before.json");
        let mut unread = Vec::new();
        let trial = load::<Record>(&file).unwrap_or_else(|_| {
            unread.push("Ace Rig stopped during a power or fan trial and could not read the earlier values. Check them in the graphics driver's own app.");
            None
        });
        let before = load(&before_file).unwrap_or_else(|_| {
            unread.push("The list of how the graphics settings were before Ace Rig changed them could not be read, so they cannot be put back from here.");
            None
        });
        let now = backend.now();
        let trial = trial.map(|record| Trial { phase: Phase::Back(Back { was_done: record.returned, ..Back::new(now) }), record });
        let said = if unread.is_empty() { HashMap::new() } else { HashMap::from([(String::new(), unread.join(" "))]) };
        let mut e = Engine { backend, file, trial, before: before.unwrap_or_default(), before_file, said };
        e.tick();
        e
    }

    fn due(&self) -> Option<Instant> {
        self.trial.as_ref().map(|t| match t.phase {
            Phase::Running(until) => until,
            Phase::Back(b) => b.next,
        })
    }

    /// Time until `tick` has something to do.
    fn wait(&self) -> Option<Duration> {
        self.due().map(|d| d.saturating_duration_since(self.backend.now()))
    }

    fn tick(&mut self) {
        if self.due().is_some_and(|d| self.backend.now() >= d) {
            let _ = self.put_back();
        }
    }

    /// Reads the card's settings until they are as hoped or the time for that is up, and
    /// gives the last answer.
    fn look(&mut self, adapter: &str, hoped: impl Fn(&[Control]) -> bool) -> Option<Vec<Control>> {
        let start = self.backend.now();
        loop {
            let seen = self.controls(adapter);
            if seen.as_deref().is_some_and(&hoped) || self.backend.now().saturating_duration_since(start) >= SHOWS {
                return seen;
            }
            self.backend.pause(Duration::from_millis(200));
        }
    }

    /// One step of putting the earlier values back: writes what is not in place, and the
    /// trial's own setting at least once whatever the driver says it is. Ok when they are
    /// all in place now, which later steps go on to confirm.
    fn put_back(&mut self) -> Result<(), String> {
        // Copied, not taken: the trial must survive anything that goes wrong in here.
        let Some(Trial { record, phase }) = &self.trial else { return Ok(()) };
        let mut r = record.clone();
        let mut b = match phase {
            Phase::Back(b) => *b,
            Phase::Running(_) => Back::new(self.backend.now()),
        };
        let was_in_place = b.in_place;
        let mut fault = None;
        let mut seen = self.controls(&r.adapter);
        if b.was_done {
            // Whatever is set now was set since, unless the trial's own value landed late.
            match seen.as_deref().map(|c| value_in(c, &r.id)) {
                None | Some(Some(Value::Null)) => seen = None,
                Some(Some(v)) if same(v, &r.tried) => b.was_done = false,
                _ => {
                    self.finish();
                    return Ok(());
                }
            }
        }
        // Twice, as putting one back can move another.
        for _ in 0..2 {
            let Some(c) = &seen else { break };
            let mut left = astray(&r, c);
            if !b.written && !left.iter().any(|(id, _)| *id == r.id) {
                left.extend(r.before.iter().filter(|(id, _)| *id == r.id).cloned());
            }
            if left.is_empty() {
                break;
            }
            for (id, v) in &left {
                match self.backend.write(&r.adapter, id, v) {
                    Ok(()) => {
                        b.written |= *id == r.id;
                        b.held = None;
                    }
                    Err(e) => fault = Some(e),
                }
            }
            seen = self.look(&r.adapter, |c| astray(&r, c).is_empty());
        }
        let now = self.backend.now();
        b.in_place = seen.as_deref().is_some_and(|c| astray(&r, c).is_empty());
        if b.in_place {
            let held = now.saturating_duration_since(*b.held.get_or_insert(now));
            if held >= if b.written { HOLD } else { HOLD_REFUSED } {
                self.finish();
                return Ok(());
            }
            if b.written && !r.returned {
                r.returned = true;
                let _ = save(&self.file, &r);
            }
            b.failed = 0;
            b.next = now + if b.written { LOOK } else { AGAIN };
            if !was_in_place {
                self.said.remove("");
                self.said.insert(r.adapter.clone(), format!("{} was not kept, so it is back as it was.", r.label));
            }
            self.trial = Some(Trial { record: r, phase: Phase::Back(b) });
            return Ok(());
        }
        if r.returned && !b.was_done {
            r.returned = false;
            let _ = save(&self.file, &r);
        }
        b.held = None;
        b.failed += 1;
        b.next = now + if b.stuck() { SELDOM } else { AGAIN };
        let e = fault.unwrap_or_else(|| if seen.is_some() { "The driver still has other values." } else { "The card is not answering." }.into());
        let way_out = if b.stuck() { " Choose Keep to stop trying and leave it as the driver has it." } else { "" };
        // A card that is not there cannot show its own message.
        let to = if seen.is_some() { r.adapter.clone() } else { String::new() };
        self.said.insert(to, format!("{} could not be put back yet: {e} Ace Rig keeps trying.{way_out}", r.label));
        self.trial = Some(Trial { record: r, phase: Phase::Back(b) });
        Err(e)
    }

    /// Forgets the trial, on disk too.
    fn finish(&mut self) {
        self.trial = None;
        // Left behind, it would undo at the next start what the user has kept. Empty is as
        // good as gone.
        if std::fs::remove_file(&self.file).is_err() && self.file.exists() {
            let _ = std::fs::write(&self.file, b"");
        }
    }

    fn controls(&mut self, adapter: &str) -> Option<Vec<Control>> {
        self.backend.adapters().into_iter().find(|a| a.id == adapter).map(|a| a.controls).filter(|c| !c.is_empty())
    }

    fn state(&mut self) -> GpuState {
        let mut adapters = self.backend.adapters();
        for (i, a) in adapters.iter_mut().enumerate() {
            for c in a.controls.iter_mut().filter(|c| c.default.is_null()) {
                if let Some(v) = self.before.get(&key(&a.id, &c.id)) {
                    c.default = v.clone();
                }
            }
            let general = self.said.get("").filter(|_| i == 0);
            let parts: Vec<&str> = [general, self.said.get(&a.id), a.note.as_ref()].into_iter().flatten().map(String::as_str).collect();
            a.note = (!parts.is_empty()).then(|| parts.join(" "));
        }
        let now = self.backend.now();
        let pending = self.trial.as_ref().and_then(|t| {
            let (label, seconds_left) = match t.phase {
                Phase::Running(until) => (t.record.label.clone(), until.saturating_duration_since(now).as_secs_f64().ceil() as u32),
                // Back as far as anyone can see; what is left is making sure.
                Phase::Back(b) if b.in_place => return None,
                Phase::Back(b) if b.stuck() => (format!("{} (it could not be put back)", t.record.label), 0),
                Phase::Back(_) => (t.record.label.clone(), 0),
            };
            Some(Pending { id: t.record.id.clone(), label, seconds_left })
        });
        GpuState { adapters, pending }
    }

    /// Writes down how settings were, for those not written down yet.
    fn remember(&mut self, adapter: &str, were: &[(&str, &Value)]) -> Result<(), String> {
        let mut all = self.before.clone();
        for (id, v) in were.iter().filter(|(_, v)| !v.is_null()) {
            all.entry(key(adapter, id)).or_insert_with(|| (*v).clone());
        }
        if all != self.before {
            save(&self.before_file, &all).map_err(|e| e.to_string())?;
            self.before = all;
        }
        Ok(())
    }

    /// Saves the way back and starts the trial. Nothing has been changed yet.
    fn begin(&mut self, adapter: &str, c: &Control, all: &[Control], want: &Value) -> Result<(), String> {
        let before = match &self.trial {
            // Earlier values that are back but not confirmed stay the ones to return to.
            Some(t) => t.record.before.clone(),
            None => {
                let known = || all.iter().filter(|c| c.confirm);
                if known().any(|c| c.value.is_null()) {
                    return Err("The driver did not say how all the power and fan settings are now, so they could not be put back. Nothing was changed.".into());
                }
                known().map(|c| (c.id.clone(), c.value.clone())).collect()
            }
        };
        let record = Record { adapter: adapter.into(), id: c.id.clone(), label: c.label.clone(), before, tried: want.clone(), returned: false };
        save(&self.file, &record).map_err(|e| format!("Could not save the earlier values, so nothing was changed: {e}"))?;
        self.trial = Some(Trial { record, phase: Phase::Running(self.backend.now() + TRIAL) });
        Ok(())
    }

    fn set(&mut self, adapter: &str, id: &str, value: &Value) -> Result<GpuState, String> {
        self.tick();
        let old = self.controls(adapter).ok_or("This graphics card has no controls here now.")?;
        let c = old.iter().find(|c| c.id == id).cloned().ok_or("This card does not offer that setting.")?;
        if let Some(why) = &c.locked {
            return Err(why.clone());
        }
        let want = check_value(&c, value)?;
        check_pair(&old, id, &want)?;
        if let Some(t) = self.trial.as_ref().filter(|_| c.confirm) {
            let mine = t.record.adapter == adapter;
            match t.phase {
                Phase::Running(_) if mine && t.record.id == id => {}
                Phase::Running(_) => return Err(format!("Keep or undo {} first.", t.record.label)),
                Phase::Back(b) if mine && b.in_place => {}
                Phase::Back(_) => return Err(format!("{} is still being put back. Try again in a moment.", t.record.label)),
            }
        }
        if same(&c.value, &want) {
            return Ok(self.state());
        }
        if c.confirm {
            self.begin(adapter, &c, &old, &want)?;
        } else {
            self.remember(adapter, &[(id, &c.value)]).map_err(|e| format!("Could not write down how it was, so nothing was changed: {e}"))?;
        }
        self.said.remove(adapter);
        self.said.remove("");
        let written = self.backend.write(adapter, id, &want);
        let new = self.look(adapter, |n| value_in(n, id).is_some_and(|v| same(v, &want)));
        let took = new.as_deref().and_then(|n| value_in(n, id)).cloned().unwrap_or(Value::Null);
        // What the driver has counts for more than what it said: it may report a timeout and
        // do it all the same.
        if !same(&took, &want) {
            let failed = match written {
                Err(e) => {
                    let rivals = rivals(&old, id, &want);
                    Some(if rivals.is_empty() { e } else { format!("{e} It may not work together with {}, which is on.", rivals.join(" or ")) })
                }
                Ok(()) if took.is_null() => Some(format!("The driver did not say what {} is set to now.", c.label)),
                Ok(()) if same(&took, &c.value) => {
                    Some(format!("The driver did not take the change: {} is still {}. The driver's own app may be managing it.", c.label, show(&c.value)))
                }
                Ok(()) => None,
            };
            if let Some(e) = failed {
                if c.confirm {
                    // It may still land, so this is undone in full like any other trial.
                    let _ = self.put_back();
                }
                return Err(e);
            }
        }
        let now = self.backend.now();
        if let Some(t) = self.trial.as_mut().filter(|_| c.confirm) {
            // Counted from when the change is really in.
            t.phase = Phase::Running(now + TRIAL);
        }
        let mut notes = Vec::new();
        if !same(&took, &want) {
            notes.push(format!("The driver set {} to {}, not {}.", c.label, show(&took), show(&want)));
        }
        let new = new.unwrap_or_default();
        let moved: Vec<(&Control, &Value)> =
            old.iter().filter(|o| o.id != id).filter_map(|o| Some((o, value_in(&new, &o.id)?))).filter(|(o, v)| !v.is_null() && !same(&o.value, v)).collect();
        notes.extend(moved.iter().map(|(o, v)| format!("The driver also changed {} to {}.", o.label, show(v))));
        let theirs: Vec<(&str, &Value)> = moved.iter().filter(|(o, _)| !o.confirm).map(|(o, _)| (o.id.as_str(), &o.value)).collect();
        if let Err(e) = self.remember(adapter, &theirs) {
            notes.push(format!("How that was before could not be written down: {e}"));
        }
        // As it was before Ace Rig, so the next change starts afresh.
        let k = key(adapter, id);
        if self.before.get(&k).is_some_and(|v| same(v, &took)) {
            let mut rest = self.before.clone();
            rest.remove(&k);
            if save(&self.before_file, &rest).is_ok() {
                self.before = rest;
            }
        }
        if !notes.is_empty() {
            self.said.insert(adapter.into(), notes.join(" "));
        }
        Ok(self.state())
    }

    /// Keeps the change on trial. When the earlier values cannot be put back at all, as after
    /// the card was swapped, this is also how the user says to leave it.
    fn keep(&mut self) -> Result<GpuState, String> {
        self.tick();
        let Some(t) = &self.trial else {
            return Err("There is nothing to keep: the time ran out and the earlier values are back.".into());
        };
        match t.phase {
            Phase::Running(_) => {}
            Phase::Back(b) if b.in_place => return Err("The time ran out, and the earlier values are back.".into()),
            Phase::Back(b) if !b.stuck() => return Err("The time ran out, and the earlier values are being put back.".into()),
            Phase::Back(_) => {
                let say = format!("Ace Rig stopped trying to put {} back. It was not restored and may still have the value that was on trial. Check it in the graphics driver's own app.", t.record.label);
                self.said.remove(&t.record.adapter);
                self.said.insert(String::new(), say);
            }
        }
        self.finish();
        Ok(self.state())
    }

    fn undo(&mut self) -> Result<GpuState, String> {
        self.put_back()?;
        Ok(self.state())
    }

    fn reset(&mut self, adapter: &str) -> Result<GpuState, String> {
        self.backend.reset(adapter)?;
        // The driver's own values are the safest there are, so a trial on this card ends with
        // them. Its change may still land late, so they are watched like any others.
        if self.trial.as_ref().is_some_and(|t| t.record.adapter == adapter) {
            let now = self.look(adapter, |c| c.iter().filter(|c| c.confirm && !c.default.is_null()).all(|c| same(&c.value, &c.default))).unwrap_or_default();
            let next = self.backend.now();
            if let Some(t) = &mut self.trial {
                for (id, v) in &mut t.record.before {
                    if let Some(c) = now.iter().find(|c| c.id == *id) {
                        let own = if c.default.is_null() { &c.value } else { &c.default };
                        if !own.is_null() {
                            *v = own.clone();
                        }
                    }
                }
                t.record.returned = false;
                let _ = save(&self.file, &t.record);
                t.phase = Phase::Back(Back { written: true, ..Back::new(next) });
            }
            let _ = self.put_back();
        }
        self.said.insert(adapter.into(), "Power, fan, clock and memory tuning are back to the driver's own. The features for games and screens were left alone.".into());
        Ok(self.state())
    }
}

/// Chill's two limits are one setting to the driver.
fn check_pair(all: &[Control], id: &str, want: &Value) -> Result<(), String> {
    let other = |id: &str| all.iter().find(|c| c.id == id).and_then(|c| c.value.as_f64());
    let v = want.as_f64().unwrap_or_default();
    match id {
        "chill_min" if other("chill_max").is_some_and(|m| v > m) => Err("Chill's lowest frame rate cannot be above its highest.".into()),
        "chill_max" if other("chill_min").is_some_and(|m| v < m) => Err("Chill's highest frame rate cannot be below its lowest.".into()),
        _ => Ok(()),
    }
}

/// The features AMD documents as not working together that are on now.
fn rivals(all: &[Control], id: &str, want: &Value) -> Vec<String> {
    const PAIRS: [(&str, &str); 5] = [("chill", "anti_lag"), ("chill", "boost"), ("rsr", "boost"), ("rsr", "sharpening"), ("rsr", "integer_scaling")];
    if want.as_bool() != Some(true) {
        return Vec::new();
    }
    // A display's setting is "display.<number>.<name>".
    let name = |id: &str| id.rsplit('.').next().unwrap_or_default().to_string();
    let own = name(id);
    let clash = |other: &str| PAIRS.iter().any(|(a, b)| (*a, *b) == (own.as_str(), other) || (*b, *a) == (own.as_str(), other));
    all.iter().filter(|c| c.value == Value::Bool(true) && clash(&name(&c.id))).map(|c| c.label.clone()).collect()
}

// ---------- the thread that owns it ----------

enum Op {
    State,
    Set(String, String, Value),
    Keep,
    Undo,
    Reset(String),
}

enum Job {
    Do(Op, Instant, SyncSender<Result<GpuState, String>>),
    Sample,
}

/// The last readings, and whether new ones are on their way.
#[derive(Default)]
struct Latest {
    at: Option<Instant>,
    asked: Option<Instant>,
    readings: Vec<(String, Metrics)>,
}
static LATEST: Mutex<Option<Latest>> = Mutex::new(None);
static WORKER: OnceLock<Sender<Job>> = OnceLock::new();

fn latest<T>(f: impl FnOnce(&mut Latest) -> T) -> T {
    f(LATEST.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Latest::default))
}

/// Does one job. A request that waited out a stuck driver is dropped: its caller was told
/// it failed, so a change must not appear later. Undoing is always right.
fn serve<B: Backend>(e: &mut Engine<B>, job: Job) {
    match job {
        Job::Do(op, sent, reply) => {
            if sent.elapsed() >= PATIENCE && !matches!(op, Op::Undo) {
                return;
            }
            let _ = reply.send(match op {
                Op::State => Ok(e.state()),
                Op::Set(a, id, v) => e.set(&a, &id, &v),
                Op::Keep => e.keep(),
                Op::Undo => e.undo(),
                Op::Reset(a) => e.reset(&a),
            });
        }
        Job::Sample => {
            let readings = e.backend.metrics();
            latest(|l| *l = Latest { at: Some(Instant::now()), asked: None, readings });
        }
    }
}

/// Starts the thread, once. Its first act is to put back a trial that was cut short.
fn worker() -> &'static Sender<Job> {
    WORKER.get_or_init(|| {
        let (tx, rx) = channel::<Job>();
        std::thread::spawn(move || {
            #[cfg(windows)]
            let backend = windows::Pc::new();
            #[cfg(not(windows))]
            let backend = Nothing;
            let mut e = Engine::new(backend, crate::data_dir().join("gpu-trial.json"));
            loop {
                let job = match e.wait() {
                    Some(d) => rx.recv_timeout(d),
                    None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
                };
                // A bug in one answer must not end the thread that puts values back.
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    e.tick();
                    if let Ok(job) = job {
                        serve(&mut e, job);
                    }
                }));
            }
        });
        tx
    })
}

fn ask(op: Op, patience: Duration) -> Result<GpuState, String> {
    let (tx, rx) = sync_channel(1);
    worker().send(Job::Do(op, Instant::now(), tx)).map_err(|_| "The graphics part of Ace Rig has stopped.".to_string())?;
    rx.recv_timeout(patience).map_err(|_| "The graphics driver is not answering.".to_string())?
}

/// Call once at start: puts back a power or fan change that was on trial when Ace Rig or the
/// PC stopped. Returns at once.
pub fn start() {
    worker();
}

/// Call when Ace Rig is closing: a trial nobody has kept is undone now, not at the next
/// start. Gives a stuck driver 3 seconds; the saved values then wait for the next start.
pub fn stop() {
    if WORKER.get().is_some() {
        let _ = ask(Op::Undo, Duration::from_secs(3));
    }
}

/// The latest readings by card, for the 1 s loop. Never waits for the driver: it returns
/// what is known and asks for the next lot. Empty until there is one, or if they are old.
pub fn sample() -> Vec<(String, Metrics)> {
    let (ask, readings) = latest(|l| {
        // Only one request at a time, so a stuck driver does not collect a queue.
        let ask = l.asked.is_none();
        if ask {
            l.asked = Some(Instant::now());
        }
        let fresh = l.at.is_some_and(|t| t.elapsed() < Duration::from_secs(12));
        (ask, if fresh { l.readings.clone() } else { Vec::new() })
    });
    if ask {
        let _ = worker().send(Job::Sample);
    }
    readings
}

#[cfg(not(windows))]
struct Nothing;
#[cfg(not(windows))]
impl Backend for Nothing {
    fn adapters(&mut self) -> Vec<Adapter> {
        Vec::new()
    }
    fn metrics(&mut self) -> Vec<(String, Metrics)> {
        Vec::new()
    }
    fn write(&mut self, _: &str, _: &str, _: &Value) -> Result<(), String> {
        Err("Graphics controls are only on Windows.".into())
    }
    fn reset(&mut self, _: &str) -> Result<(), String> {
        Err("Graphics controls are only on Windows.".into())
    }
}

// ---------- commands ----------
// Off the main thread, so a slow driver never freezes the window.

#[tauri::command(async)]
pub fn gpu_state() -> Result<GpuState, String> {
    ask(Op::State, PATIENCE)
}

#[tauri::command(async)]
pub fn gpu_set(adapter: String, id: String, value: Value) -> Result<GpuState, String> {
    ask(Op::Set(adapter, id, value), PATIENCE)
}

#[tauri::command(async)]
pub fn gpu_keep() -> Result<GpuState, String> {
    ask(Op::Keep, PATIENCE)
}

#[tauri::command(async)]
pub fn gpu_undo() -> Result<GpuState, String> {
    ask(Op::Undo, PATIENCE)
}

#[tauri::command(async)]
pub fn gpu_reset(adapter: String) -> Result<GpuState, String> {
    ask(Op::Reset(adapter), PATIENCE)
}

#[cfg(test)]
mod tests;
