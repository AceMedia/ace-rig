//! Graphics cards: readings, and the settings their driver offers.
//!
//! One thread owns the driver connection (`backend`), so nothing here is shared between
//! threads and a slow driver cannot hold up the interface. `Engine` decides what may be
//! changed and is tested against a made-up card; `windows` and `adlx` talk to the real one.
//!
//! No clock or voltage is ever changed. A power or fan change is a trial: the earlier values
//! are saved to disk first, and they come back after 15 seconds unless the user keeps the
//! change. If Ace Rig or the PC stops during a trial, they come back at the next start.

#[cfg(windows)]
mod adlx;
#[cfg(windows)]
mod windows;

use crate::controls::{Control, Kind, Pending};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, sync_channel, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const TRIAL: Duration = Duration::from_secs(15);
/// Between attempts to put values back when the driver would not take them.
const AGAIN: Duration = Duration::from_secs(5);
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

/// Refuses a curve that could let the card run hot.
fn check_curve(curve: &[[f64; 2]], normal: Option<&[[f64; 2]]>, x_max: f64, y_max: f64) -> Result<(), String> {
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

/// On disk for as long as a trial runs.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Record {
    adapter: String,
    id: String,
    label: String,
    /// Every power and fan setting as it was: changing one can move another.
    before: Vec<(String, Value)>,
}

struct Trial {
    record: Record,
    /// When the earlier values go back.
    due: Instant,
    /// Time ran out, or a trial from an earlier run: only putting back is left.
    over: bool,
}

/// Fully on disk before it returns: the next thing to happen may be a crash.
fn save_record(path: &Path, r: &Record) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let temp = path.with_extension("tmp");
    let mut f = std::fs::File::create(&temp)?;
    f.write_all(&serde_json::to_vec_pretty(r)?)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(temp, path)
}

struct Engine<B: Backend> {
    backend: B,
    file: PathBuf,
    trial: Option<Trial>,
    /// What to tell the user about each card, from the last change. "" is for no one card.
    said: HashMap<String, String>,
}

impl<B: Backend> Engine<B> {
    fn new(backend: B, file: PathBuf, now: Instant) -> Self {
        let mut said = HashMap::new();
        let raw = std::fs::read(&file).ok().filter(|raw| !raw.is_empty());
        let trial = raw.and_then(|raw| match serde_json::from_slice::<Record>(&raw) {
            Ok(record) => Some(Trial { record, due: now, over: true }),
            Err(_) => {
                let _ = std::fs::rename(&file, file.with_extension("unreadable"));
                said.insert(String::new(), "Ace Rig stopped during a power or fan trial and could not read the earlier values. Check them in the graphics driver's own app.".into());
                None
            }
        });
        let mut e = Engine { backend, file, trial, said };
        e.tick(now);
        e
    }

    /// Time until `tick` has something to do.
    fn wait(&self, now: Instant) -> Option<Duration> {
        self.trial.as_ref().map(|t| t.due.saturating_duration_since(now))
    }

    fn tick(&mut self, now: Instant) {
        if self.trial.as_ref().is_some_and(|t| now >= t.due) {
            let _ = self.put_back(now);
        }
    }

    /// Puts the earlier values back. The trial and its file go only once the driver has them.
    fn put_back(&mut self, now: Instant) -> Result<(), String> {
        let Some(t) = &mut self.trial else { return Ok(()) };
        t.over = true;
        t.due = now + AGAIN;
        let r = t.record.clone();
        let result = self.restore(&r);
        let say = match &result {
            Ok(()) => {
                self.finish();
                format!("{} was not kept, so it is back as it was.", r.label)
            }
            Err(e) => format!("{} could not be put back yet: {e} Ace Rig keeps trying.", r.label),
        };
        self.said.insert(r.adapter, say);
        result
    }

    /// The saved values the card does not have now.
    fn astray(&mut self, r: &Record) -> Result<Vec<(String, Value)>, String> {
        let now = self.controls(&r.adapter).ok_or("The card is not answering.")?;
        Ok(r.before.iter().filter(|(id, v)| !now.iter().any(|c| c.id == *id && same(&c.value, v))).cloned().collect())
    }

    fn restore(&mut self, r: &Record) -> Result<(), String> {
        let mut fault = None;
        // Twice, as putting one back can move another.
        for _ in 0..2 {
            for (id, v) in self.astray(r)? {
                if let Err(e) = self.backend.write(&r.adapter, &id, &v) {
                    fault = Some(e);
                }
            }
        }
        if self.astray(r)?.is_empty() {
            return Ok(());
        }
        Err(fault.unwrap_or_else(|| "The driver kept other values.".into()))
    }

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

    fn state(&mut self, now: Instant) -> GpuState {
        let mut adapters = self.backend.adapters();
        for (i, a) in adapters.iter_mut().enumerate() {
            let general = self.said.get("").filter(|_| i == 0);
            let parts: Vec<&str> = [general, self.said.get(&a.id), a.note.as_ref()].into_iter().flatten().map(String::as_str).collect();
            a.note = (!parts.is_empty()).then(|| parts.join(" "));
        }
        let pending = self.trial.as_ref().map(|t| Pending {
            id: t.record.id.clone(),
            label: t.record.label.clone(),
            seconds_left: if t.over { 0 } else { t.due.saturating_duration_since(now).as_secs_f64().ceil() as u32 },
        });
        GpuState { adapters, pending }
    }

    fn set(&mut self, adapter: &str, id: &str, value: &Value, now: Instant) -> Result<GpuState, String> {
        self.tick(now);
        let old = self.controls(adapter).ok_or("This graphics card has no controls here now.")?;
        let c = old.iter().find(|c| c.id == id).cloned().ok_or("This card does not offer that setting.")?;
        if let Some(why) = &c.locked {
            return Err(why.clone());
        }
        let want = check_value(&c, value)?;
        check_pair(&old, id, &want)?;
        if c.confirm {
            match &self.trial {
                Some(t) if t.over => return Err(format!("{} is still being put back. Try again in a moment.", t.record.label)),
                Some(t) if t.record.id != id || t.record.adapter != adapter => return Err(format!("Keep or undo {} first.", t.record.label)),
                _ => {}
            }
        }
        if same(&c.value, &want) {
            return Ok(self.state(now));
        }
        let fresh = c.confirm && self.trial.is_none();
        if fresh {
            let known: Vec<&Control> = old.iter().filter(|c| c.confirm).collect();
            if known.iter().any(|c| c.value.is_null()) {
                return Err("The driver did not say how all the power and fan settings are now, so they could not be put back. Nothing was changed.".into());
            }
            let before = known.iter().map(|c| (c.id.clone(), c.value.clone())).collect();
            let record = Record { adapter: adapter.into(), id: id.into(), label: c.label.clone(), before };
            save_record(&self.file, &record).map_err(|e| format!("Could not save the earlier values, so nothing was changed: {e}"))?;
            self.trial = Some(Trial { record, due: now + TRIAL, over: false });
        }
        self.said.remove(adapter);
        self.said.remove("");
        let written = self.backend.write(adapter, id, &want);
        let new = self.controls(adapter);
        let took = new.as_ref().and_then(|n| n.iter().find(|x| x.id == id)).map(|x| x.value.clone());
        let unchanged = took.as_ref().is_some_and(|v| same(v, &c.value));
        if fresh && unchanged {
            // It never took hold, but something beside it may have moved.
            self.put_back(now)?;
            self.said.remove(adapter);
        } else if let Some(t) = self.trial.as_mut().filter(|_| c.confirm) {
            t.due = now + TRIAL;
        }
        if let Err(e) = written {
            let rivals = rivals(&old, id, &want);
            return Err(if rivals.is_empty() { e } else { format!("{e} It may not work together with {}, which is on.", rivals.join(" or ")) });
        }
        if unchanged {
            return Err(format!("The driver did not take the change: {} is still {}. The driver's own app may be managing it.", c.label, show(&c.value)));
        }
        let mut notes = Vec::new();
        match &took {
            None | Some(Value::Null) => notes.push(format!("{} was sent, but the driver did not say what it took.", c.label)),
            Some(v) if !same(v, &want) => notes.push(format!("The driver set {} to {}, not {}.", c.label, show(v), show(&want))),
            _ => {}
        }
        notes.extend(new.iter().flatten().filter(|n| n.id != id).filter_map(|n| {
            let was = old.iter().find(|o| o.id == n.id)?;
            (!same(&was.value, &n.value) && !n.value.is_null()).then(|| format!("The driver also changed {} to {}.", n.label, show(&n.value)))
        }));
        if !notes.is_empty() {
            self.said.insert(adapter.into(), notes.join(" "));
        }
        Ok(self.state(now))
    }

    fn keep(&mut self, now: Instant) -> Result<GpuState, String> {
        self.tick(now);
        match &self.trial {
            None => Err("There is nothing to keep: the time ran out and the earlier values are back.".into()),
            Some(t) if t.over => Err("The time ran out, and the earlier values are being put back.".into()),
            Some(_) => {
                self.finish();
                Ok(self.state(now))
            }
        }
    }

    fn undo(&mut self, now: Instant) -> Result<GpuState, String> {
        if self.trial.is_some() {
            self.put_back(now)?;
        }
        Ok(self.state(now))
    }

    fn reset(&mut self, adapter: &str, now: Instant) -> Result<GpuState, String> {
        self.backend.reset(adapter)?;
        // The driver's own values are the safest there are, so a trial on this card ends.
        if self.trial.as_ref().is_some_and(|t| t.record.adapter == adapter) {
            self.finish();
        }
        self.said.insert(adapter.into(), "Power, fan, clock and memory tuning are back to the driver's own. The features for games and screens were left alone.".into());
        Ok(self.state(now))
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
            let now = Instant::now();
            let _ = reply.send(match op {
                Op::State => Ok(e.state(now)),
                Op::Set(a, id, v) => e.set(&a, &id, &v, now),
                Op::Keep => e.keep(now),
                Op::Undo => e.undo(now),
                Op::Reset(a) => e.reset(&a, now),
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
            let mut e = Engine::new(backend, crate::data_dir().join("gpu-trial.json"), Instant::now());
            loop {
                let job = match e.wait(Instant::now()) {
                    Some(d) => rx.recv_timeout(d),
                    None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
                };
                // A bug in one answer must not end the thread that puts values back.
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    e.tick(Instant::now());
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
#[allow(dead_code)]
pub fn start() {
    worker();
}

/// Call when Ace Rig is closing: a trial nobody has kept is undone now, not at the next
/// start. Gives a stuck driver 3 seconds; the saved values then wait for the next start.
#[allow(dead_code)]
pub fn stop() {
    if WORKER.get().is_some() {
        let _ = ask(Op::Undo, Duration::from_secs(3));
    }
}

/// The latest readings by card, for the 1 s loop. Never waits for the driver: it returns
/// what is known and asks for the next lot. Empty until there is one, or if they are old.
#[allow(dead_code)]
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
