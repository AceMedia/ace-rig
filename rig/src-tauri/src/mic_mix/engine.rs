//! What starts, moves and stops the mix. It asks Windows through `Layer`, for which the tests
//! have a stand-in, and is told the time, so nothing here waits.

use super::dsp::{Levels, Shared};
use super::{MicMix, Mode};
use serde::Serialize;
use std::sync::{atomic::Ordering::Relaxed, Arc};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side {
    Input,
    Output,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Device {
    pub id: String,
    pub name: String,
    /// The sound card, or the program that plays the part of one.
    pub adapter: String,
    /// What Windows and its name make it out to be, where they say. Many a USB headset calls
    /// itself speakers, so this only ever suggests.
    pub looks: Option<Mode>,
}

/// Why it is quieter than it was set.
#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// The level was set for another output, or for the other mode.
    Output,
    /// It started with Ace Rig.
    Start,
    /// It howled.
    Howl,
}

/// Why a device could not be opened, or stopped.
#[derive(Clone, Debug, PartialEq)]
pub enum Fault {
    /// It was unplugged, or Windows changed it. It may be back in a moment.
    Lost,
    /// Another program has it to itself.
    Busy(Side),
    /// Windows does not let programs hear the microphone.
    Denied,
    Other(String),
}

/// A running mix. Dropping it stops it and lets go of both devices.
pub trait Session: Send {
    /// Why it has stopped by itself, if it has.
    fn ended(&self) -> Option<Fault>;
    /// What the sound waits for beyond the bridge, in seconds.
    fn beyond(&self) -> f32;
}

pub trait Layer: Send {
    /// The devices that are there now.
    fn list(&self, side: Side) -> Vec<Device>;
    /// The one Windows uses by default.
    fn usual(&self, side: Side) -> Option<Device>;
    /// Whether Windows plays this microphone back itself.
    fn listens(&self, input: &Device) -> bool;
    fn open(&self, input: &Device, output: &Device, steady: bool, shared: Arc<Shared>) -> Result<Box<dyn Session>, Fault>;
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    #[default]
    Off,
    On,
    /// A device went away and it is looking for the next one.
    Moving,
}

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct State {
    pub phase: Phase,
    /// The names of what is in use.
    pub input: String,
    pub output: String,
    /// From the microphone to the headphones, without what the devices themselves add.
    pub latency_ms: Option<f32>,
    /// Windows plays the same microphone back as well, which makes an echo.
    pub windows_listens: bool,
    /// The level it is played at until that is next moved, where that is not the one it is set to.
    pub held_low: Option<u8>,
    pub held_why: Option<Why>,
    pub mode: Mode,
    /// What the output in use looks like, which may be wrong.
    pub suggested: Option<Mode>,
    /// The music is not turned down, because the volumes to go back to could not be saved.
    pub duck_trouble: bool,
    /// Why it is not running, where that is not because it was switched off.
    pub error: String,
    /// Stands for the output in use and the mode: what a level is set for.
    pub output_id: String,
}

struct Live {
    session: Box<dyn Session>,
    input: Device,
    output: Device,
}

pub struct Engine<L: Layer> {
    layer: L,
    set: MicMix,
    shared: Arc<Shared>,
    live: Option<Live>,
    /// Until when it looks for a device after losing one.
    until: Option<u64>,
    /// When it lost one lately.
    losses: Vec<u64>,
    looked: u64,
    tried: u64,
    /// It has run since it was last started.
    ran: bool,
    /// It started by itself, and nobody has touched the level since.
    alone: bool,
    held: bool,
    /// It howled in an earlier run, and nobody has touched the level since.
    howled: bool,
    /// When it howled in this one.
    howls: Vec<u64>,
    state: State,
}

/// How long Windows gets to say what takes the place of a device that went, in ms.
const PATIENCE: u64 = 5_000;
const RETRY: u64 = 250;
const LOOK: u64 = 1_000;
/// So many howls within a minute and it is stopped.
const ENOUGH: usize = 3;
const MINUTE: u64 = 60_000;

/// What a level is for: headphones and speakers on one socket are two different things.
pub fn key(output: &str, mode: Mode) -> String {
    if mode == Mode::Speakers { format!("{output}#speakers") } else { output.into() }
}

/// More losses than this within `SPAN` and it gives up.
const LOSSES: usize = 5;
const SPAN: u64 = 30_000;

/// Inputs that are not a microphone but what an output plays.
const LOOPS: [&str; 12] = ["missaggio stereo", "mixagem estéreo", "mistura estéreo", "stereo mix", "stereomix", "what u hear", "what you hear", "wave out mix", "mixage stéréo", "mixage stereo", "mezcla estéreo", "loopback"];

/// Whether this input is fed by that output, as far as their names tell: a sound card's own
/// "Stereo Mix", or the two ends of one virtual cable. Playing it there would go round for ever.
pub fn loops(input: &Device, output: &Device) -> bool {
    let (name, one, other) = (input.name.to_lowercase(), input.adapter.to_lowercase(), output.adapter.to_lowercase());
    let same = one == other || one.is_empty() || other.is_empty();
    same && (LOOPS.iter().any(|l| name.contains(l)) || ["virtual cable", "virtual audio cable", "vb-audio", "voicemeeter"].iter().any(|c| one.contains(c)))
}

impl<L: Layer> Engine<L> {
    pub fn new(layer: L, set: MicMix) -> Self {
        let state = State { mode: set.mode, ..State::default() };
        Engine { layer, set, shared: Arc::default(), live: None, until: None, losses: Vec::new(), looked: 0, tried: 0, ran: false, alone: false, held: false, howled: false, howls: Vec::new(), state }
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn running(&self) -> bool {
        self.live.is_some()
    }

    /// Whether `tick` has anything to look after.
    pub fn busy(&self) -> bool {
        self.live.is_some() || self.until.is_some()
    }

    /// The output whose other sounds are to go down while somebody sings, and what says how far.
    /// On speakers also just to hear how loud they are.
    pub fn ducks(&self) -> Option<(String, Arc<Shared>)> {
        self.live.as_ref().filter(|_| self.set.duck > 0.0 || self.set.mode == Mode::Speakers).map(|l| (l.output.id.clone(), self.shared.clone()))
    }

    pub fn levels(&self) -> Levels {
        self.shared.levels()
    }

    /// `by_itself` is at the start of Ace Rig, when nobody may be wearing the headphones: it is
    /// held low until the level is next moved.
    pub fn start(&mut self, now: u64, by_itself: bool) {
        if self.busy() {
            return;
        }
        self.losses.clear();
        (self.alone, self.ran) = (by_itself, false);
        self.howled |= self.shared.howls() > 0;
        self.forget();
        // At sign-in the devices may still be on their way.
        let wait = by_itself.then_some(now + 4 * PATIENCE);
        self.open(now, wait);
    }

    pub fn stop(&mut self) {
        self.close();
        self.until = None;
        self.state = self.off();
    }

    fn forget(&mut self) {
        self.shared.forget_howls();
        self.howls.clear();
    }

    fn off(&self) -> State {
        State { mode: self.set.mode, ..State::default() }
    }

    /// Whether the level that is set was set for this output.
    fn meant_for(&self, output: &Device) -> bool {
        self.set.level_for == key(&output.id, self.set.mode)
    }

    fn holds(&self, here: Option<bool>) -> bool {
        self.howled || self.set.monitor > self.set.mode.low() && (self.alone || here == Some(false))
    }

    /// How loud it is to be played, before what a howl takes off.
    fn level(&self) -> u8 {
        match (self.held, self.howled) {
            (false, _) => self.set.monitor,
            // Quieter than what howled, however low that was.
            (_, true) => (self.set.monitor / 2).min(self.set.mode.low()),
            _ => self.set.monitor.min(self.set.mode.low()),
        }
    }

    /// `level` says that the monitor level is what was moved, even if to what it was before.
    pub fn set(&mut self, set: MicMix, level: bool, now: u64) {
        let was = std::mem::replace(&mut self.set, set);
        if self.set.level_for.is_empty() {
            self.set.level_for = was.level_for.clone();
        }
        // A level that was moved for the headphones may arrive when it already plays on the
        // speakers. It says nothing about those.
        let here = self.live.as_ref().map(|l| self.meant_for(&l.output));
        let moved = level && here != Some(false);
        if moved {
            self.alone = false;
            // Moved while nothing plays, it says nothing about what howled.
            self.howled = here.is_none() && (self.howled || self.shared.howls() > 0);
        }
        self.held = self.holds(here);
        self.shared.set(self.set.values(self.level()));
        if moved {
            // Only now, or the old level would come back for a moment.
            self.forget();
        }
        self.state.mode = self.set.mode;
        self.tell();
        if self.busy() && (&was.input, &was.output, was.steady) != (&self.set.input, &self.set.output, self.set.steady) {
            self.close();
            self.open(now, None);
        }
    }

    pub fn tick(&mut self, now: u64) {
        if let Some(until) = self.until {
            if now >= self.tried + RETRY {
                self.open(now, Some(until));
            }
            return;
        }
        let Some(live) = &self.live else { return };
        if let Some(fault) = live.session.ended() {
            self.close();
            self.losses.retain(|t| t + SPAN > now);
            self.losses.push(now);
            if self.losses.len() > LOSSES {
                return self.fail("The sound devices kept dropping out, so the mix was stopped.".into());
            }
            return match fault {
                Fault::Lost => self.open(now, Some(now + PATIENCE)),
                other => self.fail(why(other)),
            };
        }
        self.state.latency_ms = Some(self.latency(live));
        let howls = self.shared.howls() as usize;
        self.howls.resize(howls, now);
        if howls >= ENOUGH && self.howls[howls - ENOUGH] + MINUTE > now {
            return self.fail("It went on howling after it was turned down twice, so the mix was stopped. Turn the speakers down or move the microphone away from them, then start it again. It will come in quietly.".into());
        }
        self.tell();
        let Some(live) = &self.live else { return };
        if now >= self.looked + LOOK {
            self.looked = now;
            let moved = |chosen: &str, side, at: &Device| chosen.is_empty() && self.layer.usual(side).is_some_and(|d| d.id != at.id);
            if moved(&self.set.input, Side::Input, &live.input) || moved(&self.set.output, Side::Output, &live.output) {
                self.close();
                self.open(now, Some(now + PATIENCE));
            } else {
                self.state.windows_listens = self.layer.listens(&live.input);
            }
        }
    }

    fn latency(&self, live: &Live) -> f32 {
        let secs = f32::from_bits(self.shared.wait.load(Relaxed)) + live.session.beyond();
        // Half a millisecond is all the page shows, and all that is worth telling it about.
        (secs * 2_000.0).round() / 2.0
    }

    /// Says how loud it is really played, and why.
    fn tell(&mut self) {
        if !self.busy() {
            return;
        }
        let howls = self.shared.howls();
        let level = self.level();
        // Half as loud is that much less on the slider.
        let heard = (level as f32 * 0.5f32.powf(howls as f32 / 2.0)).round() as u8;
        self.state.held_low = (self.held || howls > 0).then_some(heard);
        self.state.held_why = match () {
            _ if howls > 0 || self.held && self.howled => Some(Why::Howl),
            _ if !self.held => None,
            _ if self.alone => Some(Why::Start),
            _ => Some(Why::Output),
        };
        self.state.output_id = self.live.as_ref().map(|l| key(&l.output.id, self.set.mode)).unwrap_or_default();
    }

    fn close(&mut self) {
        self.live = None;
        self.shared.rest();
        // What the meters last saw is over.
        self.shared.levels();
    }

    fn fail(&mut self, error: String) {
        self.close();
        self.until = None;
        self.state = State { error, ..self.off() };
    }

    fn pick(&self, side: Side) -> Result<Device, (Fault, String)> {
        let (chosen, what) = match side {
            Side::Input => (&self.set.input, "microphone"),
            Side::Output => (&self.set.output, "output"),
        };
        if chosen.is_empty() {
            let none = if side == Side::Input { "Windows has no microphone to use." } else { "Windows has nothing to play sound on." };
            return self.layer.usual(side).ok_or((Fault::Lost, none.into()));
        }
        // One that was chosen by name is not swapped for another.
        let gone = |fault| (fault, format!("The chosen {what} is not connected."));
        self.layer.list(side).into_iter().find(|d| d.id == *chosen).ok_or_else(|| gone(if !self.ran { Fault::Lost } else { Fault::Other(String::new()) }))
    }

    /// Opens the devices as they are now. Until `until` a device that is not there is waited
    /// for.
    fn open(&mut self, now: u64, until: Option<u64>) {
        self.tried = now;
        let found = self.pick(Side::Input).and_then(|i| Ok((i, self.pick(Side::Output)?)));
        let (input, output) = match found {
            Ok(both) => both,
            Err((fault, words)) => return self.wait_or_fail(now, until, fault, words),
        };
        if loops(&input, &output) {
            return self.fail(format!("{} is what {} plays, not a microphone. Mixing it back in would go round and round and howl, so it was not started. Choose a microphone.", input.name, output.name));
        }
        // The first level there is was made for headphones.
        if self.set.level_for.is_empty() {
            self.set.level_for = output.id.clone();
        }
        // Held where nobody has chosen how loud it is to be on this output.
        self.held = self.holds(Some(self.meant_for(&output)));
        self.shared.set(self.set.values(self.level()));
        self.shared.wait.store(0, Relaxed);
        match self.layer.open(&input, &output, self.set.steady, self.shared.clone()) {
            Ok(session) => {
                self.ran = true;
                (self.until, self.looked) = (None, now);
                self.state = State {
                    phase: Phase::On,
                    input: input.name.clone(),
                    output: output.name.clone(),
                    latency_ms: None,
                    windows_listens: self.layer.listens(&input),
                    suggested: output.looks,
                    ..self.off()
                };
                self.live = Some(Live { session, input, output });
                self.tell();
            }
            Err(fault) => {
                let words = why(fault.clone());
                self.wait_or_fail(now, until, fault, words);
            }
        }
    }

    fn wait_or_fail(&mut self, now: u64, until: Option<u64>, fault: Fault, words: String) {
        match until {
            Some(t) if fault == Fault::Lost && now < t => {
                self.until = until;
                self.state = State { phase: Phase::Moving, ..self.off() };
                self.tell();
            }
            _ => self.fail(words),
        }
    }
}

fn why(fault: Fault) -> String {
    match fault {
        Fault::Lost => "The sound device went away.".into(),
        Fault::Busy(Side::Input) => "Another app has the microphone to itself. Close it there, or turn off exclusive use for the microphone in Windows' sound settings.".into(),
        Fault::Busy(Side::Output) => "Another app has the output to itself. Close it there, or turn off exclusive use for it in Windows' sound settings.".into(),
        Fault::Denied => "Windows does not let apps hear the microphone. Allow it in Settings, under Privacy and security, Microphone, with \"Let desktop apps access your microphone\".".into(),
        Fault::Other(words) => words,
    }
}

#[cfg(test)]
mod tests {
    use super::super::LOW;
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct World {
        inputs: Vec<Device>,
        outputs: Vec<Device>,
        usual_in: String,
        usual_out: String,
        listens: bool,
        /// What the next openings answer. Empty is that they work.
        refuse: Vec<Fault>,
        ended: Option<Fault>,
        /// `microphone>output`, for each time one was opened.
        opened: Vec<String>,
        steady: bool,
        at_once: usize,
        most_at_once: usize,
    }

    #[derive(Clone)]
    struct Fake(Arc<Mutex<World>>);
    struct FakeSession(Arc<Mutex<World>>);

    impl Drop for FakeSession {
        fn drop(&mut self) {
            self.0.lock().unwrap().at_once -= 1;
        }
    }

    impl Session for FakeSession {
        fn ended(&self) -> Option<Fault> {
            self.0.lock().unwrap().ended.clone()
        }
        fn beyond(&self) -> f32 {
            0.01
        }
    }

    impl Layer for Fake {
        fn list(&self, side: Side) -> Vec<Device> {
            let w = self.0.lock().unwrap();
            if side == Side::Input { w.inputs.clone() } else { w.outputs.clone() }
        }
        fn usual(&self, side: Side) -> Option<Device> {
            let id = { let w = self.0.lock().unwrap(); if side == Side::Input { w.usual_in.clone() } else { w.usual_out.clone() } };
            self.list(side).into_iter().find(|d| d.id == id)
        }
        fn listens(&self, _: &Device) -> bool {
            self.0.lock().unwrap().listens
        }
        fn open(&self, input: &Device, output: &Device, steady: bool, shared: Arc<Shared>) -> Result<Box<dyn Session>, Fault> {
            let mut w = self.0.lock().unwrap();
            w.opened.push(format!("{}>{}", input.id, output.id));
            if !w.refuse.is_empty() {
                return Err(w.refuse.remove(0));
            }
            shared.wait.store(0.0125f32.to_bits(), Relaxed);
            (w.steady, w.ended) = (steady, None);
            w.at_once += 1;
            w.most_at_once = w.most_at_once.max(w.at_once);
            drop(w);
            Ok(Box::new(FakeSession(self.0.clone())))
        }
    }

    fn device(id: &str, adapter: &str) -> Device {
        Device { id: id.into(), name: format!("The {id}"), adapter: adapter.into(), looks: (id == "speakers").then_some(Mode::Speakers) }
    }

    fn engine(set: MicMix) -> (Engine<Fake>, Arc<Mutex<World>>) {
        let world = World {
            inputs: vec![device("mic", "Card"), device("webcam", "Webcam")],
            outputs: vec![device("phones", "Card"), device("speakers", "Card")],
            usual_in: "mic".into(),
            usual_out: "phones".into(),
            ..World::default()
        };
        let world = Arc::new(Mutex::new(world));
        (Engine::new(Fake(world.clone()), set), world)
    }

    fn loud() -> MicMix {
        MicMix { monitor: 80, ..MicMix::default() }
    }

    #[test]
    fn starts_when_asked_and_lets_go_when_stopped() {
        let (mut e, w) = engine(MicMix::default());
        e.tick(0);
        assert!(!e.busy() && w.lock().unwrap().opened.is_empty(), "never by itself");
        e.start(0, false);
        assert_eq!((e.state().phase, e.state().input.as_str(), e.state().output.as_str(), e.state().held_low), (Phase::On, "The mic", "The phones", None));
        e.tick(100);
        assert_eq!(e.state().latency_ms, Some(22.5));
        e.start(200, false);
        assert_eq!(w.lock().unwrap().opened, ["mic>phones"], "once is enough");
        e.stop();
        assert_eq!((e.state(), w.lock().unwrap().at_once), (&State::default(), 0));
        e.start(300, false);
        drop(e);
        assert_eq!(w.lock().unwrap().at_once, 0, "nor is anything held at the end");
    }

    #[test]
    fn says_when_windows_plays_the_microphone_back_too() {
        let (mut e, w) = engine(MicMix::default());
        w.lock().unwrap().listens = true;
        e.start(0, false);
        assert!(e.state().windows_listens);
        w.lock().unwrap().listens = false;
        e.tick(1_500);
        assert!(!e.state().windows_listens, "gone once it is switched off");
    }

    #[test]
    fn follows_the_default_and_comes_in_low_on_another_output() {
        let (mut e, w) = engine(loud());
        e.start(0, false);
        w.lock().unwrap().usual_in = "webcam".into();
        e.tick(1_100);
        assert_eq!((e.state().input.as_str(), e.state().held_low), ("The webcam", None), "the same headphones");
        w.lock().unwrap().usual_out = "speakers".into();
        e.tick(1_200);
        assert_eq!(e.state().output, "The phones", "looked a moment ago");
        e.tick(2_200);
        assert_eq!((e.state().output.as_str(), e.state().held_low), ("The speakers", Some(LOW)));
        assert_eq!(e.shared.values().monitor, (LOW as f32 / 100.0).powi(2));
        // Another setting leaves it low. Moving the level does not.
        e.set(MicMix { gain: 3.0, ..loud() }, false, 2_300);
        assert_eq!(e.state().held_low, Some(LOW));
        e.set(MicMix { monitor: 60, level_for: "speakers".into(), ..loud() }, true, 2_400);
        assert_eq!((e.state().held_low, e.shared.values().monitor), (None, 0.6f32.powi(2)));
        // From then on that is the output the level is for, also after a stop.
        e.stop();
        e.start(2_500, false);
        assert_eq!(e.state().held_low, None);
        assert_eq!(w.lock().unwrap().opened, ["mic>phones", "webcam>phones", "webcam>speakers", "webcam>speakers"]);
        assert_eq!(w.lock().unwrap().most_at_once, 1, "one is closed before the next is opened");
    }

    #[test]
    fn a_level_set_for_headphones_is_not_used_on_speakers_after_a_new_start() {
        let (mut e, w) = engine(loud());
        e.start(0, false);
        w.lock().unwrap().usual_out = "speakers".into();
        e.tick(1_100);
        assert_eq!(e.state().held_low, Some(LOW));
        e.stop();
        e.start(1_200, false);
        assert_eq!((e.state().output.as_str(), e.state().held_low), ("The speakers", Some(LOW)));
        // Moved to the very value it had, it is as loud as that.
        e.set(MicMix { level_for: "phones".into(), ..loud() }, true, 1_250);
        assert_eq!(e.state().held_low, Some(LOW), "that was meant for the headphones");
        e.set(MicMix { level_for: "speakers".into(), ..loud() }, true, 1_300);
        assert_eq!((e.state().held_low, e.shared.values().monitor), (None, 0.8f32 * 0.8));
        // Back on the headphones the level is now the speakers' own. And what is in the
        // settings counts from the first start on.
        let (mut e, _) = engine(MicMix { level_for: "speakers".into(), ..loud() });
        e.start(0, false);
        assert_eq!(e.state().held_low, Some(LOW));
    }

    #[test]
    fn a_chosen_device_stays_whatever_the_default_does() {
        let (mut e, w) = engine(MicMix { input: "mic".into(), output: "phones".into(), ..loud() });
        e.start(0, false);
        (w.lock().unwrap().usual_in, w.lock().unwrap().usual_out) = ("webcam".into(), "speakers".into());
        e.tick(5_000);
        assert_eq!(w.lock().unwrap().opened, ["mic>phones"]);
        // Unplugged, it stops and says so, and does not go to the speakers.
        w.lock().unwrap().outputs.remove(0);
        w.lock().unwrap().ended = Some(Fault::Lost);
        e.tick(5_100);
        assert_eq!((e.state().phase, e.state().error.as_str()), (Phase::Off, "The chosen output is not connected."));
        assert!(!e.busy());
    }

    #[test]
    fn headphones_that_are_unplugged_hand_over_to_the_new_default() {
        let (mut e, w) = engine(loud());
        e.start(0, false);
        {
            let mut w = w.lock().unwrap();
            w.outputs.remove(0);
            w.ended = Some(Fault::Lost);
        }
        e.tick(100);
        // Windows has not said yet what comes next.
        assert_eq!((e.state().phase, e.running()), (Phase::Moving, false));
        e.tick(200);
        w.lock().unwrap().usual_out = "speakers".into();
        e.tick(400);
        assert_eq!((e.state().phase, e.state().output.as_str(), e.state().held_low), (Phase::On, "The speakers", Some(LOW)));
        // With nothing left it stops, in a while, with the reason.
        {
            let mut w = w.lock().unwrap();
            w.inputs.clear();
            w.ended = Some(Fault::Lost);
        }
        e.tick(1_000);
        assert_eq!(e.state().phase, Phase::Moving);
        e.tick(6_100);
        assert_eq!((e.state().phase, e.state().error.as_str()), (Phase::Off, "Windows has no microphone to use."));
    }

    #[test]
    fn a_device_that_changes_its_format_is_opened_again() {
        let (mut e, w) = engine(MicMix { input: "mic".into(), ..loud() });
        e.start(0, false);
        w.lock().unwrap().ended = Some(Fault::Lost);
        e.tick(100);
        assert_eq!((e.state().phase, e.state().held_low), (Phase::On, None));
        // Over and over is another matter.
        for t in 2..20 {
            w.lock().unwrap().ended = Some(Fault::Lost);
            e.tick(t * 100);
        }
        assert!(e.state().phase == Phase::Off && e.state().error.contains("kept dropping out"));
        assert_eq!(w.lock().unwrap().opened.len(), 1 + LOSSES);
    }

    #[test]
    fn a_device_in_use_or_forbidden_is_a_plain_message() {
        for (fault, words) in [(Fault::Busy(Side::Input), "microphone to itself"), (Fault::Busy(Side::Output), "output to itself"), (Fault::Denied, "Privacy"), (Fault::Other("Odd.".into()), "Odd."), (Fault::Lost, "went away")] {
            let (mut e, w) = engine(MicMix::default());
            w.lock().unwrap().refuse = vec![fault];
            e.start(0, false);
            assert!(e.state().error.contains(words), "{}", e.state().error);
            assert_eq!((e.state().phase, e.busy()), (Phase::Off, false));
            // And it can be tried again.
            e.start(100, false);
            assert_eq!((e.state().phase, e.state().error.as_str()), (Phase::On, ""));
        }
        // Taken while it runs.
        let (mut e, w) = engine(MicMix::default());
        e.start(0, false);
        w.lock().unwrap().refuse = vec![Fault::Busy(Side::Output)];
        w.lock().unwrap().ended = Some(Fault::Lost);
        e.tick(100);
        assert!(e.state().error.contains("output to itself") && !e.busy());
    }

    #[test]
    fn an_input_that_is_the_output_is_refused() {
        let mix = Device { id: "mix".into(), name: "Stereo Mix (Realtek Audio)".into(), adapter: "Realtek Audio".into(), looks: None };
        let on = |adapter: &str| Device { id: "o".into(), name: "Speakers".into(), adapter: adapter.into(), looks: None };
        assert!(loops(&mix, &on("Realtek Audio")));
        assert!(loops(&mix, &on("")), "not known, so not risked");
        assert!(!loops(&mix, &on("USB headset")), "another card's");
        assert!(!loops(&device("mic", "Realtek Audio"), &on("Realtek Audio")));
        let cable = Device { id: "c".into(), name: "CABLE Output (VB-Audio Virtual Cable)".into(), adapter: "VB-Audio Virtual Cable".into(), looks: None };
        assert!(loops(&cable, &on("VB-Audio Virtual Cable")) && !loops(&cable, &on("Realtek Audio")));

        let (mut e, w) = engine(MicMix { input: "mix".into(), ..MicMix::default() });
        w.lock().unwrap().inputs.push(Device { adapter: "Card".into(), ..mix });
        e.start(0, false);
        assert!(e.state().error.contains("howl") && !e.busy());
        assert!(w.lock().unwrap().opened.is_empty());
    }

    #[test]
    fn another_choice_while_it_runs_moves_it_across() {
        let (mut e, w) = engine(loud());
        e.set(MicMix { gain: 2.0, ..loud() }, false, 0);
        assert!(!e.busy(), "a setting does not start it");
        e.start(0, false);
        e.set(MicMix { output: "speakers".into(), ..loud() }, false, 100);
        assert_eq!((e.state().output.as_str(), e.state().held_low), ("The speakers", Some(LOW)));
        e.set(MicMix { output: "speakers".into(), steady: true, ..loud() }, false, 200);
        assert!(w.lock().unwrap().steady);
        assert_eq!(w.lock().unwrap().opened, ["mic>phones", "mic>speakers", "mic>speakers"]);
        e.stop();
        e.set(loud(), false, 300);
        assert!(!e.busy());
    }

    #[test]
    fn with_ace_rig_it_waits_for_the_devices_and_starts_low() {
        let (mut e, w) = engine(loud());
        w.lock().unwrap().usual_out = String::new();
        e.start(0, true);
        assert_eq!(e.state().phase, Phase::Moving);
        w.lock().unwrap().usual_out = "phones".into();
        e.tick(9_000);
        assert_eq!((e.state().phase, e.state().held_low), (Phase::On, Some(LOW)));
        // Started by hand it is as loud as it was set.
        e.stop();
        e.start(10_000, false);
        assert_eq!((e.state().held_low, e.shared.values().monitor), (None, 0.8f32 * 0.8));
    }

    #[test]
    fn speakers_start_low_and_never_get_the_level_of_the_headphones() {
        let room = |set: MicMix| MicMix { mode: Mode::Speakers, ..set };
        let low = Mode::Speakers.low();
        assert!(low < LOW);
        // Even the first time, and with the level it comes with.
        let (mut e, w) = engine(room(MicMix::default()));
        e.start(0, false);
        assert_eq!((e.state().held_low, e.state().held_why, e.state().mode), (Some(low), Some(Why::Output), Mode::Speakers));
        assert!(e.shared.values().speakers && e.state().suggested.is_none());
        let seen = e.state().output_id.clone();
        e.set(room(MicMix { monitor: 25, level_for: seen.clone(), ..loud() }), true, 100);
        assert_eq!((e.state().held_low, e.state().held_why), (None, None));
        // The same socket, but headphones now, and back.
        e.set(MicMix { level_for: seen.clone(), ..loud() }, false, 200);
        assert_eq!((e.state().held_low, e.state().mode), (Some(LOW), Mode::Headphones));
        e.set(MicMix { level_for: "phones".into(), ..loud() }, true, 300);
        assert_eq!(e.state().held_low, None);
        e.set(room(MicMix { level_for: "phones".into(), ..loud() }), false, 400);
        assert_eq!(e.state().held_low, Some(low));
        // Suggested, never taken by itself.
        w.lock().unwrap().usual_out = "speakers".into();
        e.set(loud(), false, 500);
        e.tick(2_000);
        assert_eq!((e.state().suggested, e.state().mode), (Some(Mode::Speakers), Mode::Headphones));
    }

    #[test]
    fn a_howl_is_told_and_the_third_stops_the_mix() {
        let (mut e, _) = engine(loud());
        e.start(0, false);
        e.shared.howl();
        e.tick(100);
        assert_eq!((e.state().held_low, e.state().held_why, e.state().phase), (Some(57), Some(Why::Howl), Phase::On));
        // Another setting does not bring it back. Moving the level does.
        e.set(MicMix { gain: 3.0, ..loud() }, false, 150);
        assert_eq!(e.state().held_low, Some(57));
        e.set(MicMix { monitor: 50, level_for: "phones".into(), ..loud() }, true, 200);
        assert_eq!((e.state().held_low, e.shared.howls()), (None, 0));
        // A new opening of the device forgets nothing.
        e.shared.howl();
        e.set(MicMix { steady: true, ..loud() }, false, 250);
        assert_eq!(e.state().held_why, Some(Why::Howl));
        e.shared.howl();
        e.shared.howl();
        e.tick(300);
        assert!(!e.busy() && e.state().error.contains("howling"));
        // Started again as it is, it is quiet.
        e.start(400, false);
        assert_eq!((e.state().held_low, e.state().held_why), (Some(LOW), Some(Why::Howl)));
        e.set(MicMix { level_for: "phones".into(), ..loud() }, true, 500);
        assert_eq!(e.state().held_low, None);
        // One that was stopped by hand has howled as well, and a low level goes lower.
        e.set(MicMix { monitor: 10, level_for: "phones".into(), ..loud() }, true, 600);
        e.shared.howl();
        e.stop();
        e.start(700, false);
        assert_eq!((e.state().held_low, e.shared.values().monitor), (Some(5), 0.05f32.powi(2)));
        // Nor does a level that was moved while nobody could hear it.
        e.stop();
        e.set(MicMix { monitor: 79, ..loud() }, true, 750);
        e.start(800, false);
        assert_eq!(e.state().held_low, Some(LOW));
        e.set(MicMix { monitor: 10, level_for: "phones".into(), ..loud() }, true, 850);
        e.shared.howl();
        e.tick(900);
        // Now and then in the course of an evening is no reason to stop.
        for i in 1..=5 {
            e.shared.howl();
            e.tick(1_000 + i * 40_000);
        }
        assert!(e.busy() && e.state().held_low == Some(1), "{:?}", e.state());
    }

    #[test]
    fn the_music_goes_down_only_where_the_mix_plays() {
        let (mut e, w) = engine(MicMix { duck: 9.0, ..loud() });
        assert!(e.ducks().is_none());
        e.start(0, false);
        assert_eq!(e.ducks().unwrap().0, "phones");
        e.set(MicMix { duck: 9.0, output: "speakers".into(), mode: Mode::Speakers, ..loud() }, false, 100);
        assert_eq!(e.ducks().unwrap().0, "speakers", "the device, not what the level is for");
        w.lock().unwrap().ended = Some(Fault::Lost);
        w.lock().unwrap().refuse = vec![Fault::Lost];
        e.tick(200);
        assert!(e.ducks().is_none() && e.busy() && e.shared.down() == 0.0);
        e.tick(500);
        assert!(e.ducks().is_some());
        e.set(MicMix { output: "speakers".into(), ..loud() }, false, 600);
        assert!(e.ducks().is_none());
        e.set(MicMix { duck: 9.0, output: "speakers".into(), ..loud() }, false, 700);
        e.stop();
        assert!(e.ducks().is_none());
    }

    #[test]
    fn stopping_while_it_looks_for_a_device_ends_the_search() {
        let (mut e, w) = engine(loud());
        e.start(0, false);
        w.lock().unwrap().ended = Some(Fault::Lost);
        w.lock().unwrap().usual_out = String::new();
        e.tick(100);
        assert!(e.busy());
        e.stop();
        w.lock().unwrap().usual_out = "phones".into();
        e.tick(1_000);
        assert!(!e.busy() && w.lock().unwrap().opened.len() == 1);
    }
}
