//! Mic mix: hearing yourself sing along with whatever plays on this PC.
//!
//! The microphone goes to the headphones by a short way of Ace Rig's own, and Windows mixes it
//! with the music there. Windows' "Listen to this device" does the same with so long a delay
//! that it sounds like an echo, and doing it twice sounds worse still, so the page says when that
//! is on for the same microphone. Ace Rig does not switch it off by itself.
//!
//! While somebody sings the other programs on the same output can be turned down (`duck`), and on
//! speakers it listens for the room and for a howl (`room`).
//!
//! `dsp` is what is done to the voice, `stream` how it gets from one device's clock to the
//! other's, `os` and `sessions` the Windows half, and `engine` what starts, moves and stops it.
//! All but the Windows half are tested without a sound device.

mod dsp;
mod duck;
mod engine;
#[cfg(windows)]
mod os;
mod room;
#[cfg(windows)]
mod sessions;
mod stream;

use crate::AppState;
use dsp::Values;
use engine::{Engine, State};
use serde::{Deserialize, Serialize};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

/// Where the mix is heard. The owner says so; what a device looks like only suggests it.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Headphones,
    /// In a room where the microphone hears it too.
    Speakers,
}

impl Mode {
    /// What the monitor level may be where nobody has chosen it for this output.
    pub fn low(self) -> u8 {
        if self == Mode::Speakers { LOW_IN_A_ROOM } else { LOW }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct MicMix {
    /// Windows' name for the microphone, or empty for the one Windows uses by default.
    pub input: String,
    /// The same for what it is played on.
    pub output: String,
    /// How loud the voice is played back, from 0 to 100.
    pub monitor: u8,
    /// The output that level was set for. On another one it is held low at first.
    pub level_for: String,
    /// Added to the microphone, in dB.
    pub gain: f32,
    pub gate: bool,
    /// The level the gate opens at, in dB below full scale.
    pub gate_level: f32,
    /// From 0 to 100.
    pub compressor: u8,
    pub reverb: bool,
    /// From 0 to 100.
    pub reverb_amount: u8,
    /// Keeps more sound in hand, for a device that crackles.
    pub steady: bool,
    pub mode: Mode,
    /// How far the music goes down while somebody sings, in dB. 0 leaves other programs alone,
    /// which is how it starts: their volumes are not Ace Rig's to move until it is asked to.
    pub duck: f32,
    /// Starts when Ace Rig does.
    pub with_rig: bool,
}

impl Default for MicMix {
    fn default() -> Self {
        MicMix { input: String::new(), output: String::new(), monitor: 30, level_for: String::new(), gain: 0.0, gate: true, gate_level: -50.0, compressor: 30, reverb: false, reverb_amount: 25, steady: false, mode: Mode::Headphones, duck: 0.0, with_rig: false }
    }
}

/// What the monitor level may be after a move to another output that nobody chose, where the
/// level that was right for headphones may be far too loud.
pub const LOW: u8 = 20;
const LOW_IN_A_ROOM: u8 = 12;

impl MicMix {
    /// Within bounds, whatever was sent or is in the file.
    pub fn tidy(mut self) -> Self {
        let within = |v: f32, low: f32, high: f32, or: f32| if v.is_finite() { v.clamp(low, high) } else { or };
        self.monitor = self.monitor.min(100);
        self.compressor = self.compressor.min(100);
        self.reverb_amount = self.reverb_amount.min(100);
        self.gain = within(self.gain, -12.0, 30.0, 0.0);
        self.gate_level = within(self.gate_level, -70.0, -20.0, -50.0);
        self.duck = within(self.duck, 0.0, duck::DEEPEST, 0.0);
        for id in [&mut self.input, &mut self.output, &mut self.level_for] {
            if id.len() > 300 || id.contains('\0') {
                id.clear();
            }
        }
        self
    }

    fn values(&self, held_low: bool) -> Values {
        let share = |v: u8| v as f32 / 100.0;
        let monitor = if held_low { self.monitor.min(self.mode.low()) } else { self.monitor };
        Values {
            gain: dsp::from_db(self.gain),
            // Even steps to the ear, up to the voice as it came.
            monitor: share(monitor).powi(2),
            gate: if self.gate { dsp::from_db(self.gate_level) } else { 0.0 },
            squeeze: share(self.compressor),
            reverb: if self.reverb { share(self.reverb_amount) } else { 0.0 },
            speakers: self.mode == Mode::Speakers,
            duck: self.duck,
        }
    }
}

/// For the settings file: what is wrong in it is left as it is by default, and the rest is kept.
pub fn lenient<'de, D: serde::Deserializer<'de>>(d: D) -> Result<MicMix, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    let mut all = MicMix::default();
    for (name, value) in v.as_object().into_iter().flatten() {
        let mut one = serde_json::to_value(&all).unwrap_or_default();
        one[name.as_str()] = value.clone();
        if let Ok(good) = serde_json::from_value(one) {
            all = good;
        }
    }
    Ok(all.tidy())
}

enum Ask {
    /// By itself, at the start of Ace Rig, or because somebody pressed the key.
    Start { by_itself: bool, reply: Option<mpsc::Sender<State>> },
    Stop(mpsc::Sender<State>),
    /// And whether it was the monitor level that was moved.
    Set(MicMix, bool),
    /// A page shows the meters. It says so again every few seconds.
    Watch,
    Quit(mpsc::Sender<()>),
}

/// The thread that starts and stops the mix. It is made when it is first needed.
static WORKER: Mutex<Option<mpsc::Sender<Ask>>> = Mutex::new(None);
static NOW: Mutex<Option<State>> = Mutex::new(None);

/// Held from the first to the last of a change, so that two never pass each other on their way
/// to the file and to the mix.
static ORDER: Mutex<()> = Mutex::new(());

/// Between two looks at the meters: 25 a second, or a little fewer.
const METER: Duration = Duration::from_millis(40);
/// A page that has said nothing for this long is not looking any more.
const WATCHED: Duration = Duration::from_secs(5);

/// The settings with what a slider that is still being moved has changed. None is as saved.
static LIVE: Mutex<Option<MicMix>> = Mutex::new(None);

fn saved(app: &AppHandle) -> MicMix {
    app.state::<AppState>().settings.lock().unwrap().mic_mix.clone()
}

fn live(app: &AppHandle) -> MicMix {
    LIVE.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_else(|| saved(app))
}

/// How it is while the mix has not been needed yet.
fn untouched(app: &AppHandle) -> State {
    State { mode: live(app).mode, ..State::default() }
}

#[cfg(windows)]
fn worker(app: &AppHandle) -> mpsc::Sender<Ask> {
    let mut at = WORKER.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(tx) = &*at {
        return tx.clone();
    }
    let (tx, rx) = mpsc::channel();
    let (app, set) = (app.clone(), live(app));
    let _ = std::thread::Builder::new().name("mic-mix".into()).spawn(move || work(app, Engine::new(os::Windows::new(), set), rx));
    *at = Some(tx.clone());
    tx
}

#[cfg(not(windows))]
fn worker(_app: &AppHandle) -> mpsc::Sender<Ask> {
    mpsc::channel().0
}

fn work<L: engine::Layer>(app: AppHandle, mut engine: Engine<L>, rx: mpsc::Receiver<Ask>) {
    let began = Instant::now();
    let ms = || began.elapsed().as_millis() as u64;
    let (mut told, mut watched, mut metered) = (State::default(), None::<Instant>, Instant::now());
    let mut ducked: Option<String> = None;
    loop {
        let looking = engine.running() && watched.is_some_and(|t| t.elapsed() < WATCHED);
        // With the mix off it sleeps until somebody asks for something.
        let ask = if looking {
            rx.recv_timeout(METER.saturating_sub(metered.elapsed()))
        } else if engine.busy() {
            rx.recv_timeout(Duration::from_millis(150))
        } else {
            rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected)
        };
        let mut answer = None;
        match ask {
            Ok(Ask::Start { by_itself, reply }) => {
                engine.start(ms(), by_itself);
                answer = reply;
            }
            Ok(Ask::Stop(reply)) => {
                engine.stop();
                answer = Some(reply);
            }
            Ok(Ask::Set(set, level)) => engine.set(set, level, ms()),
            Ok(Ask::Watch) => watched = Some(Instant::now()),
            Ok(Ask::Quit(done)) => {
                drop(engine);
                let _ = done.send(());
                return;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
        engine.tick(ms());
        let ducks = engine.ducks();
        let on = ducks.as_ref().map(|(output, _)| output.clone());
        if on != ducked && duck::want(ducks) {
            ducked = on;
        }
        let mut state = engine.state().clone();
        state.duck_trouble = ducked.is_some() && duck::trouble();
        if state != told {
            told = state;
            *NOW.lock().unwrap_or_else(|e| e.into_inner()) = Some(told.clone());
            let _ = app.emit("mic-mix", &told);
        }
        if let Some(reply) = answer {
            let _ = reply.send(told.clone());
        }
        if looking && metered.elapsed() >= METER {
            metered = Instant::now();
            let mut levels = engine.levels();
            if told.duck_trouble {
                levels.duck = 0.0;
            }
            let _ = app.emit("mic-meter", levels);
        }
    }
}

/// Starts the mix only where the owner chose that it starts with Ace Rig. A volume that was left
/// low by a crash is put back either way.
pub fn start(app: &AppHandle) {
    duck::start();
    if saved(app).with_rig {
        let _ = worker(app).send(Ask::Start { by_itself: true, reply: None });
    }
}

/// Puts the volumes back and lets go of the devices. Safe to call more than once.
pub fn stop() {
    // First, because a device may take its time and Windows may not wait for all of it.
    duck::stop();
    let Some(tx) = WORKER.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    let (done, wait) = mpsc::channel();
    if tx.send(Ask::Quit(done)).is_ok() {
        let _ = wait.recv_timeout(Duration::from_secs(2));
    }
    // In case it was just being started.
    duck::stop();
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Named {
    /// What the choice is sent back as.
    id: String,
    name: String,
    /// The one Windows uses by default.
    usual: bool,
    /// For an output: what it looks like, which may be wrong.
    suggested: Option<Mode>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct Devices {
    inputs: Vec<Named>,
    outputs: Vec<Named>,
}

/// What can be chosen from. Looks only: no device is opened.
#[tauri::command(async)]
pub fn mic_mix_devices(window: WebviewWindow) -> Result<Devices, String> {
    crate::quick::from_our_controls(window.label())?;
    #[cfg(windows)]
    {
        use engine::{Layer, Side};
        let layer = os::Windows::new();
        let list = |side| {
            let usual = layer.usual(side).map(|d| d.id);
            layer.list(side).into_iter().map(|d| Named { usual: usual.as_ref() == Some(&d.id), id: d.id, name: d.name, suggested: d.looks.filter(|_| side == Side::Output) }).collect()
        };
        Ok(Devices { inputs: list(Side::Input), outputs: list(Side::Output) })
    }
    #[cfg(not(windows))]
    Ok(Devices::default())
}

#[tauri::command]
pub fn mic_mix_settings(app: AppHandle, window: WebviewWindow) -> Result<MicMix, String> {
    crate::quick::from_our_controls(window.label())?;
    Ok(live(&app))
}

/// The output that a level set now is for: the one the page saw in use as it was moved. With
/// none in use nobody has heard it, so it stays with the output it was for before (`kept`), and
/// only without one is it for what the mix would start on.
fn output_for(set: &MicMix, heard: String, kept: String, usual: impl FnOnce() -> String) -> String {
    if let Some(id) = [heard, kept].into_iter().find(|id| !id.is_empty()) {
        return id;
    }
    let id = if set.output.is_empty() { usual() } else { set.output.clone() };
    // On speakers a level that nobody has heard is not taken for one that was chosen.
    if set.mode == Mode::Speakers { String::new() } else { id }
}

/// What was changed, on top of what it was. A name or a value that is none is an error, and
/// nothing is changed then.
fn changed(was: &MicMix, change: &serde_json::Map<String, serde_json::Value>) -> Result<MicMix, String> {
    let mut all = serde_json::to_value(was).map_err(|e| e.to_string())?;
    for (name, value) in change {
        if name == "level_for" || all.get(name).is_none() {
            return Err(format!("Mic mix has no setting called {name}."));
        }
        all[name.as_str()] = value.clone();
    }
    serde_json::from_value::<MicMix>(all).map(MicMix::tidy).map_err(|e| format!("That is not a value for the mic mix: {e}"))
}

fn usual_output() -> String {
    #[cfg(windows)]
    return engine::Layer::usual(&os::Windows::new(), engine::Side::Output).map(|d| d.id).unwrap_or_default();
    #[cfg(not(windows))]
    String::new()
}

/// Changes the settings named in `change` and leaves the others, so that two windows can each move
/// their own. Takes effect at once. `keep` is false while a slider is still being moved, which
/// leaves the settings file alone. `heard` goes with a change of `monitor`: the `output_id` of the
/// state that the page showed as it was moved. Every window is told with `mic-mix-settings`.
#[tauri::command(async)]
pub fn mic_mix_change(app: AppHandle, window: WebviewWindow, change: serde_json::Map<String, serde_json::Value>, keep: bool, heard: Option<String>) -> Result<MicMix, String> {
    crate::quick::from_our_controls(window.label())?;
    let _order = ORDER.lock().unwrap_or_else(|e| e.into_inner());
    let level = change.contains_key("monitor");
    let mut new = changed(&live(&app), &change)?;
    if level {
        new.level_for = output_for(&new, heard.unwrap_or_default(), new.level_for.clone(), usual_output);
        new = new.tidy();
    }
    if keep {
        let st = app.state::<AppState>();
        let mut s = st.settings.lock().unwrap();
        let before = std::mem::replace(&mut s.mic_mix, new.clone());
        if let Err(e) = crate::store_settings(&s) {
            s.mic_mix = before;
            return Err(e);
        }
    }
    *LIVE.lock().unwrap_or_else(|e| e.into_inner()) = Some(new.clone());
    let _ = app.emit("mic-mix-settings", &new);
    // Where it has not run yet there is nobody to tell: it reads the settings when it starts.
    if let Some(tx) = &*WORKER.lock().unwrap_or_else(|e| e.into_inner()) {
        let _ = tx.send(Ask::Set(new.clone(), level));
    }
    Ok(new)
}

#[tauri::command]
pub fn mic_mix_state(app: AppHandle, window: WebviewWindow) -> Result<State, String> {
    crate::quick::from_our_controls(window.label())?;
    Ok(NOW.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_else(|| untouched(&app)))
}

fn answer(rx: mpsc::Receiver<State>) -> Result<State, String> {
    rx.recv_timeout(Duration::from_secs(12)).map_err(|_| "The sound devices are not answering.".into())
}

/// Answers once it runs, or with the reason it does not in the state's `error`.
#[tauri::command(async)]
pub fn mic_mix_start(app: AppHandle, window: WebviewWindow) -> Result<State, String> {
    crate::quick::from_our_controls(window.label())?;
    let (tx, rx) = mpsc::channel();
    let _ = worker(&app).send(Ask::Start { by_itself: false, reply: Some(tx) });
    answer(rx)
}

#[tauri::command(async)]
pub fn mic_mix_stop(app: AppHandle, window: WebviewWindow) -> Result<State, String> {
    crate::quick::from_our_controls(window.label())?;
    let (tx, rx) = mpsc::channel();
    let sent = WORKER.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|w| w.send(Ask::Stop(tx)).is_ok());
    if sent {
        answer(rx)
    } else {
        Ok(untouched(&app))
    }
}

/// The page shows the meters: `mic-meter` comes for the next few seconds while the mix runs.
#[tauri::command]
pub fn mic_mix_watch(window: WebviewWindow) -> Result<(), String> {
    crate::quick::from_our_controls(window.label())?;
    if let Some(tx) = &*WORKER.lock().unwrap_or_else(|e| e.into_inner()) {
        let _ = tx.send(Ask::Watch);
    }
    Ok(())
}

/// Counts what each thread of the tests allocates, to show that the audio thread does not.
#[cfg(test)]
pub mod count {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;

    thread_local!(static MADE: Cell<u64> = const { Cell::new(0) });
    struct Counting;
    #[global_allocator]
    static ALL: Counting = Counting;

    fn one() {
        let _ = MADE.try_with(|n| n.set(n.get() + 1));
    }

    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, l: Layout) -> *mut u8 {
            one();
            System.alloc(l)
        }
        unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
            one();
            System.dealloc(p, l)
        }
        unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
            one();
            System.alloc_zeroed(l)
        }
        unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
            one();
            System.realloc(p, l, n)
        }
    }

    pub fn made() -> u64 {
        MADE.with(Cell::get)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_off_low_and_dry_until_told_otherwise() {
        let d = MicMix::default();
        assert!(!d.with_rig && !d.reverb && !d.steady && d.input.is_empty() && d.output.is_empty());
        let v = d.values(false);
        assert_eq!((v.reverb, v.gain), (0.0, 1.0));
        assert!(v.duck == 0.0 && !v.speakers);
        assert!(v.monitor < 0.1, "{}", v.monitor);
        assert_eq!(State::default().phase, engine::Phase::Off);
        // Held low, a loud choice is not heard and a quiet one stays as it is.
        let loud = MicMix { monitor: 100, ..d.clone() };
        assert_eq!(loud.values(false).monitor, 1.0);
        assert!(loud.values(true).monitor < 0.05);
        assert_eq!(MicMix { monitor: 5, ..d }.values(true).monitor, 0.05f32.powi(2));
    }

    #[test]
    fn settings_without_it_or_wrong_in_part_still_load() {
        let old: crate::Settings = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
        assert_eq!(old.mic_mix, MicMix::default());
        for text in [r#"{"mic_mix":7}"#, r#"{"mic_mix":null}"#, r#"{"mic_mix":{}}"#, r#"{"mic_mix":{"monitor":"loud","later":[1]}}"#] {
            let s: crate::Settings = serde_json::from_str(text).unwrap();
            assert_eq!(s.mic_mix, MicMix::default(), "{text}");
        }
        let s: crate::Settings = serde_json::from_str(r#"{"mic_mix":{"monitor":250,"gain":900,"gate":"yes","gate_level":-300,"reverb":true,"compressor":12,"mode":"cinema","duck":-3}}"#).unwrap();
        assert_eq!(s.mic_mix, MicMix { gain: 30.0, gate_level: -70.0, reverb: true, compressor: 12, monitor: 100, ..MicMix::default() });
        // And back as it was written.
        let mut all = crate::Settings::default();
        all.mic_mix = MicMix { input: "{0.0.1.00000000}.{a}".into(), monitor: 55, gain: 6.5, with_rig: true, mode: Mode::Speakers, duck: 9.0, ..MicMix::default() };
        let back: crate::Settings = serde_json::from_str(&serde_json::to_string(&all).unwrap()).unwrap();
        assert_eq!(back.mic_mix, all.mic_mix);
    }

    #[test]
    fn a_level_is_for_the_output_it_was_heard_on() {
        let of = |heard: &str, chosen: &str, kept: &str, mode| output_for(&MicMix { output: chosen.into(), mode, ..MicMix::default() }, heard.into(), kept.into(), || "usual".into());
        let phones = Mode::Headphones;
        assert_eq!(of("speakers", "phones", "phones", phones), "speakers");
        assert_eq!(of("", "speakers", "phones", phones), "phones", "moved while nothing plays");
        assert_eq!((of("", "speakers", "", phones), of("", "", "", phones)), ("speakers".into(), "usual".into()));
        assert_eq!(of("", "", "", Mode::Speakers), "", "still held low there at first");
    }

    #[test]
    fn a_change_leaves_the_rest_as_it_is() {
        let map = |text: &str| serde_json::from_str(text).unwrap();
        let was = MicMix { reverb: true, monitor: 55, level_for: "phones".into(), ..MicMix::default() };
        let new = changed(&was, &map(r#"{"duck":12,"mode":"speakers"}"#)).unwrap();
        assert_eq!(new, MicMix { duck: 12.0, mode: Mode::Speakers, ..was.clone() });
        assert_eq!(changed(&was, &map(r#"{"duck":99}"#)).unwrap().duck, duck::DEEPEST);
        for bad in [r#"{"volume":1}"#, r#"{"monitor":"loud"}"#, r#"{"mode":"cinema"}"#, r#"{"level_for":"x"}"#] {
            assert!(changed(&was, &map(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn numbers_that_are_none_are_put_right() {
        let t = MicMix { gain: f32::NAN, gate_level: f32::INFINITY, input: "x".repeat(400), ..MicMix::default() }.tidy();
        assert_eq!(t, MicMix::default());
    }

    /// The wallpaper may show something from elsewhere, and has no business with a microphone.
    #[test]
    fn every_command_is_for_our_own_windows() {
        let text = include_str!("mod.rs").replace('\r', "");
        let mut seen = 0;
        for command in text.split("\n#[tauri::command").skip(1) {
            let body = command.split_once(" {\n").unwrap().1.trim_start();
            assert!(body.starts_with("crate::quick::from_our_controls(window.label())?;"), "{command}");
            seen += 1;
        }
        assert_eq!(seen, 7);
        let save = include_str!("../lib.rs").split_once("fn save_settings(").unwrap().1;
        assert!(save[..save.find("store_settings(").unwrap()].contains("s.mic_mix = now.mic_mix.clone();"), "a window's old copy must not undo it");
    }
}
