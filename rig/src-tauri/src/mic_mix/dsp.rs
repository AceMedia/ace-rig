//! What is done to the voice: gain, a high-pass, a gate, a compressor, a reverb where it is
//! asked for, the monitor level, and a limiter that is always on.
//!
//! All of it runs on the audio thread. Everything it needs is made in `Chain::new`; from then on
//! nothing here allocates, locks or waits.

use super::room::{Howl, Room, Singing};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// Nothing goes out louder than this: 6 dB below full scale, so that a howl or a knock on the
/// microphone stays bearable and there is room left for the music.
pub const CEILING: f32 = 0.5;
/// What goes above it is let down at once and comes back over about this long.
const LIMIT_RELEASE: f32 = 0.1;
/// How long the monitor level takes to get most of the way to a new value, and up from silence.
const LEVEL_SECS: f32 = 0.08;
/// The gate closes this far below the level it opens at, so that it does not flutter.
const GATE_GAP: f32 = 0.5;
const GATE_HOLD: f32 = 0.15;

pub fn from_db(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

pub fn to_db(gain: f32) -> f32 {
    20.0 * gain.max(1e-9).log10()
}

/// Numbers that small are silence, and very slow to reckon with.
pub(super) fn flush(x: f32) -> f32 {
    if x.abs() < 1e-15 {
        0.0
    } else {
        x
    }
}

/// The part of the way to go for each sample, to be most of the way there after `secs`.
pub(super) fn pace(secs: f32, rate: f32) -> f32 {
    1.0 - (-1.0 / (secs * rate)).exp()
}

/// The controls as the chain takes them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Values {
    /// Of the microphone, as a factor.
    pub gain: f32,
    /// How loud the voice is played back, as a factor.
    pub monitor: f32,
    /// The level the gate opens at, as a factor. 0 is no gate.
    pub gate: f32,
    /// 0 is no compressor and 1 the most.
    pub squeeze: f32,
    /// 0 is no reverb.
    pub reverb: f32,
    /// Played on speakers, which the microphone hears.
    pub speakers: bool,
    /// How far the music goes down while somebody sings, in dB.
    pub duck: f32,
}

/// The controls on their way to the audio thread, and the levels on their way back. Each is a
/// number by itself, so nobody waits for anybody.
pub struct Shared {
    gain: AtomicU32,
    monitor: AtomicU32,
    gate: AtomicU32,
    squeeze: AtomicU32,
    reverb: AtomicU32,
    speakers: AtomicU32,
    duck: AtomicU32,
    /// How far the music is to be down now, in dB.
    down: AtomicU32,
    /// How loud the others on this output play, from 0 to 1. Not a number where nobody knows.
    others: AtomicU32,
    /// Goes up while the audio thread is at work.
    beat: AtomicU32,
    /// How often a howl was turned down, by half each time.
    howls: AtomicU32,
    in_peak: AtomicU32,
    in_rms: AtomicU32,
    reduction: AtomicU32,
    out_peak: AtomicU32,
    /// Seconds a sample waits between the two devices.
    pub(super) wait: AtomicU32,
}

/// What the page's meters show. Levels are in dB below full scale.
#[derive(serde::Serialize, Clone, Copy, Debug, PartialEq)]
pub struct Levels {
    pub in_peak: f32,
    pub in_rms: f32,
    pub out_peak: f32,
    /// How far the compressor and the limiter hold it down, in dB.
    pub reduction: f32,
    /// How far the music is down, in dB.
    pub duck: f32,
}

fn put(at: &AtomicU32, v: f32) {
    at.store(v.to_bits(), Relaxed);
}

/// Bits of numbers from 0 up sort as the numbers do.
fn raise(at: &AtomicU32, v: f32) {
    at.fetch_max(v.max(0.0).to_bits(), Relaxed);
}

impl Default for Shared {
    fn default() -> Self {
        let o = || AtomicU32::new(0);
        Shared { gain: o(), monitor: o(), gate: o(), squeeze: o(), reverb: o(), speakers: o(), duck: o(), down: o(), others: AtomicU32::new(f32::NAN.to_bits()), beat: o(), howls: o(), in_peak: o(), in_rms: o(), reduction: o(), out_peak: o(), wait: o() }
    }
}

impl Shared {
    pub fn set(&self, v: Values) {
        put(&self.gain, v.gain);
        put(&self.monitor, v.monitor);
        put(&self.gate, v.gate);
        put(&self.squeeze, v.squeeze);
        put(&self.reverb, v.reverb);
        self.speakers.store(v.speakers as u32, Relaxed);
        put(&self.duck, v.duck);
    }

    pub fn values(&self) -> Values {
        let get = |a: &AtomicU32| f32::from_bits(a.load(Relaxed));
        Values { gain: get(&self.gain), monitor: get(&self.monitor), gate: get(&self.gate), squeeze: get(&self.squeeze), reverb: get(&self.reverb), speakers: self.speakers.load(Relaxed) != 0, duck: get(&self.duck) }
    }

    /// The levels since it was last asked.
    pub fn levels(&self) -> Levels {
        let take = |a: &AtomicU32| f32::from_bits(a.swap(0, Relaxed));
        let db = |v: f32| to_db(v).max(-90.0);
        Levels { in_peak: db(take(&self.in_peak)), in_rms: db(f32::from_bits(self.in_rms.load(Relaxed))), out_peak: db(take(&self.out_peak)), reduction: take(&self.reduction), duck: self.down() }
    }

    pub fn down(&self) -> f32 {
        f32::from_bits(self.down.load(Relaxed))
    }

    pub fn beat(&self) -> u32 {
        self.beat.load(Relaxed)
    }

    pub fn howls(&self) -> u32 {
        self.howls.load(Relaxed)
    }

    pub fn howl(&self) {
        self.howls.fetch_add(1, Relaxed);
    }

    /// Whoever moved the level has heard the howl.
    pub fn forget_howls(&self) {
        self.howls.store(0, Relaxed);
    }

    /// How loud the others play.
    pub fn hear(&self, others: Option<f32>) {
        put(&self.others, others.unwrap_or(f32::NAN));
    }

    /// Nobody sings where nothing runs.
    pub fn rest(&self) {
        put(&self.down, 0.0);
    }
}

/// Takes away rumble below 80 Hz, 12 dB for each octave.
struct HighPass {
    b0: f64,
    b1: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl HighPass {
    fn new(rate: f32) -> Self {
        let w = 2.0 * std::f64::consts::PI * 80.0 / rate as f64;
        let alpha = w.sin() / std::f64::consts::SQRT_2;
        let a0 = 1.0 + alpha;
        HighPass { b0: (1.0 + w.cos()) / 2.0 / a0, b1: -(1.0 + w.cos()) / a0, a1: -2.0 * w.cos() / a0, a2: (1.0 - alpha) / a0, z1: 0.0, z2: 0.0 }
    }

    fn run(&mut self, x: f32) -> f32 {
        let small = |v: f64| if v.abs() < 1e-18 { 0.0 } else { v };
        let x = x as f64;
        let y = self.b0 * x + self.z1;
        self.z1 = small(self.b1 * x - self.a1 * y + self.z2);
        self.z2 = small(self.b0 * x - self.a2 * y);
        y as f32
    }
}

/// Shuts the microphone while nobody sings.
struct Gate {
    level: f32,
    fall: f32,
    open: bool,
    hold: u32,
    held: u32,
    gain: f32,
    up: f32,
    down: f32,
}

impl Gate {
    fn new(rate: f32) -> Self {
        Gate { level: 0.0, fall: 1.0 - pace(0.03, rate), open: false, hold: (GATE_HOLD * rate) as u32, held: 0, gain: 0.0, up: pace(0.002, rate), down: pace(0.05, rate) }
    }

    fn run(&mut self, x: f32, opens: f32) -> f32 {
        self.level = flush((self.level * self.fall).max(x.abs()));
        if opens <= 0.0 || self.level >= opens {
            self.open = true;
            self.held = self.hold;
        } else if self.level >= opens * GATE_GAP {
            // Between the two it stays as it is.
        } else if self.held > 0 {
            self.held -= 1;
        } else {
            self.open = false;
        }
        if self.open {
            self.gain += (1.0 - self.gain) * self.up;
            if self.gain > 0.9999 {
                self.gain = 1.0;
            }
        } else {
            self.gain -= self.gain * self.down;
            if self.gain < 1e-5 {
                self.gain = 0.0;
            }
        }
        x * self.gain
    }
}

/// From where the compressor works, how hard, and what it gives back, for one knob from 0 to 1.
#[derive(Clone, Copy, Debug)]
pub struct Curve {
    pub threshold: f32,
    pub ratio: f32,
    pub makeup: f32,
}

impl Curve {
    const KNEE: f32 = 6.0;

    pub fn new(amount: f32) -> Self {
        let a = amount.clamp(0.0, 1.0);
        if a == 0.0 {
            return Curve { threshold: 0.0, ratio: 1.0, makeup: 0.0 };
        }
        let (threshold, ratio) = (-12.0 - 12.0 * a, 1.0 + 3.0 * a);
        // Half of what it takes from the loudest sound there can be.
        Curve { threshold, ratio, makeup: -threshold * (1.0 - 1.0 / ratio) / 2.0 }
    }

    /// How many dB to take from a sound of `level` dB.
    pub fn takes(&self, level: f32) -> f32 {
        let (over, slope) = (level - self.threshold, 1.0 - 1.0 / self.ratio);
        if over <= -Self::KNEE / 2.0 {
            0.0
        } else if over < Self::KNEE / 2.0 {
            slope * (over + Self::KNEE / 2.0).powi(2) / (2.0 * Self::KNEE)
        } else {
            slope * over
        }
    }
}

struct Compressor {
    level: f32,
    fall: f32,
    /// What it does now, in dB.
    now: f32,
    attack: f32,
    release: f32,
}

impl Compressor {
    fn new(rate: f32) -> Self {
        Compressor { level: 0.0, fall: 1.0 - pace(0.06, rate), now: 0.0, attack: pace(0.005, rate), release: pace(0.12, rate) }
    }

    fn run(&mut self, x: f32, c: &Curve) -> f32 {
        self.level = flush((self.level * self.fall).max(x.abs()));
        let to = if c.ratio > 1.0 { c.makeup - c.takes(to_db(self.level)) } else { 0.0 };
        self.now += (to - self.now) * if to < self.now { self.attack } else { self.release };
        if c.ratio <= 1.0 && self.now.abs() < 0.001 {
            self.now = 0.0;
            return x;
        }
        x * from_db(self.now)
    }
}

/// A small room: eight combs and four all-passes a side, after Schroeder and Moorer.
struct Reverb {
    combs: [[Comb; 8]; 2],
    passes: [[Delay; 4]; 2],
    wet: f32,
    step: f32,
}

struct Delay {
    line: Vec<f32>,
    at: usize,
}

impl Delay {
    fn new(len: f32) -> Self {
        Delay { line: vec![0.0; (len as usize).max(1)], at: 0 }
    }

    fn next(&mut self) {
        self.at += 1;
        if self.at == self.line.len() {
            self.at = 0;
        }
    }

    fn all_pass(&mut self, x: f32) -> f32 {
        let old = self.line[self.at];
        self.line[self.at] = flush(x + old * 0.5);
        self.next();
        old - x
    }
}

struct Comb {
    delay: Delay,
    soft: f32,
}

impl Comb {
    fn run(&mut self, x: f32) -> f32 {
        let old = self.delay.line[self.delay.at];
        self.soft = flush(old * 0.65 + self.soft * 0.35);
        self.delay.line[self.delay.at] = flush(x + self.soft * 0.8);
        self.delay.next();
        old
    }
}

impl Reverb {
    fn new(rate: f32) -> Self {
        // Lengths at 44.1 kHz that have no common echo; the right side a little longer.
        let len = |n: usize, side: usize| (n + side * 23) as f32 * rate / 44_100.0;
        let combs = |side| [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617].map(|n| Comb { delay: Delay::new(len(n, side)), soft: 0.0 });
        let passes = |side| [556, 441, 341, 225].map(|n| Delay::new(len(n, side)));
        Reverb { combs: [combs(0), combs(1)], passes: [passes(0), passes(1)], wet: 0.0, step: pace(0.05, rate) }
    }

    /// Adds the room to both sides. Off, it does not touch them.
    fn run(&mut self, x: f32, to: f32) -> (f32, f32) {
        if to == 0.0 && self.wet == 0.0 {
            return (x, x);
        }
        self.wet += (to - self.wet) * self.step;
        if to == 0.0 && self.wet < 1e-4 {
            // Empty, so that what was sung now does not come back when it is next turned on.
            self.wet = 0.0;
            for side in &mut self.combs {
                side.iter_mut().for_each(|c| {
                    c.delay.line.fill(0.0);
                    c.soft = 0.0;
                });
            }
            self.passes.iter_mut().flatten().for_each(|p| p.line.fill(0.0));
            return (x, x);
        }
        let side = |s: usize, me: &mut Self| {
            let sum: f32 = me.combs[s].iter_mut().map(|c| c.run(x * 0.03)).sum();
            me.passes[s].iter_mut().fold(sum, |v, p| p.all_pass(v))
        };
        let (l, r) = (side(0, self), side(1, self));
        (x + l * self.wet, x + r * self.wet)
    }
}

/// Never lets anything over the ceiling. It has no look-ahead, which would add delay.
struct Limiter {
    gain: f32,
    release: f32,
}

impl Limiter {
    fn run(&mut self, l: f32, r: f32) -> (f32, f32) {
        // Not a number, from whatever cause, is silence.
        let sound = |v: f32| if v.is_finite() { v } else { 0.0 };
        let (l, r) = (sound(l), sound(r));
        let top = l.abs().max(r.abs());
        self.gain += (1.0 - self.gain) * self.release;
        if top * self.gain > CEILING {
            self.gain = CEILING / top;
        } else if self.gain > 0.99999 {
            self.gain = 1.0;
        }
        ((l * self.gain).clamp(-CEILING, CEILING), (r * self.gain).clamp(-CEILING, CEILING))
    }
}

/// However loud the room is, a voice this loud always gets through the gate.
const LOUDEST: f32 = 0.08;
/// Quieter than this is not singing, whatever the gate lets through.
const FAINT: f32 = 0.0056;

pub struct Chain {
    gain: f32,
    level: f32,
    step: f32,
    high_pass: HighPass,
    gate: Gate,
    compressor: Compressor,
    reverb: Reverb,
    limiter: Limiter,
    room: Room,
    /// It is in use. Turned on again it listens anew.
    in_room: bool,
    singing: Singing,
    howl: Howl,
    rate: f32,
    square: f32,
    square_step: f32,
}

impl Chain {
    pub fn new(rate: u32) -> Self {
        let rate = rate as f32;
        Chain {
            gain: 0.0,
            // The voice comes up from silence.
            level: 0.0,
            step: pace(LEVEL_SECS, rate),
            high_pass: HighPass::new(rate),
            gate: Gate::new(rate),
            compressor: Compressor::new(rate),
            reverb: Reverb::new(rate),
            limiter: Limiter { gain: 1.0, release: pace(LIMIT_RELEASE, rate) },
            room: Room::new(rate),
            in_room: false,
            singing: Singing::new(rate),
            howl: Howl::new(rate),
            rate,
            square: 0.0,
            square_step: pace(0.1, rate),
        }
    }

    /// `voice` in, `left` and `right` out, all of one length.
    pub fn run(&mut self, voice: &[f32], left: &mut [f32], right: &mut [f32], shared: &Shared) {
        let v = shared.values();
        let curve = Curve::new(v.squeeze);
        if v.speakers && !self.in_room {
            self.room = Room::new(self.rate);
        }
        self.in_room = v.speakers;
        let monitor = v.monitor * 0.5f32.powi(shared.howls().min(30) as i32);
        let others = f32::from_bits(shared.others.load(Relaxed));
        let (mut down, mut howling) = (shared.down(), false);
        let (mut in_peak, mut out_peak, mut least) = (0f32, 0f32, 0f32);
        for ((x, l), r) in voice.iter().zip(left.iter_mut()).zip(right.iter_mut()) {
            self.gain += (v.gain - self.gain) * self.step;
            self.level = flush(self.level + (monitor - self.level) * self.step);
            let raw = if x.is_finite() { x.clamp(-4.0, 4.0) } else { 0.0 };
            let x = raw * self.gain;
            in_peak = in_peak.max(x.abs());
            self.square = flush(self.square + (x * x - self.square) * self.square_step);
            let plain = self.high_pass.run(x);
            // On speakers there is always a gate, and it goes by what the room sounds like.
            let room = if v.speakers { self.room.run(self.gate.level, others, down, self.gate.open) } else { 0.0 };
            let opens = if room.is_finite() { v.gate.max(room.min(LOUDEST)) } else { room };
            let x = self.gate.run(plain, opens);
            // The music is not taken for a voice, even where it is loud enough for the gate.
            let sung = self.singing.run(x, FAINT.max(v.gate * 2.0).max(room * 1.4));
            down = v.duck * sung;
            let x = self.compressor.run(x, &curve);
            let (a, b) = self.reverb.run(x, v.reverb);
            (*l, *r) = self.limiter.run(a * self.level, b * self.level);
            out_peak = out_peak.max(l.abs()).max(r.abs());
            howling |= self.howl.run(raw, plain, l.abs().max(r.abs()), self.limiter.gain, v.speakers);
            let made_up = if self.gate.open { (curve.makeup - self.compressor.now).max(0.0) } else { 0.0 };
            least = least.max(made_up - to_db(self.limiter.gain));
        }
        if howling {
            shared.howl();
        }
        put(&shared.down, down);
        shared.beat.fetch_add(1, Relaxed);
        raise(&shared.in_peak, in_peak);
        raise(&shared.out_peak, out_peak);
        raise(&shared.reduction, least);
        put(&shared.in_rms, self.square.max(0.0).sqrt());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;
    pub const PLAIN: Values = Values { gain: 1.0, monitor: 1.0, gate: 0.0, squeeze: 0.0, reverb: 0.0, speakers: false, duck: 0.0 };

    fn sine(hz: f32, level: f32, secs: f32) -> Vec<f32> {
        (0..(RATE as f32 * secs) as usize).map(|i| level * (2.0 * std::f64::consts::PI * hz as f64 * i as f64 / RATE as f64).sin() as f32).collect()
    }

    fn noise(level: f32, n: usize) -> Vec<f32> {
        let mut seed = 7u32;
        (0..n)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed as f32 / u32::MAX as f32 * 2.0 - 1.0) * level
            })
            .collect()
    }

    fn through(chain: &mut Chain, v: Values, voice: &[f32]) -> (Vec<f32>, Vec<f32>, Shared) {
        let shared = Shared::default();
        shared.set(v);
        let (mut l, mut r) = (vec![9.0; voice.len()], vec![9.0; voice.len()]);
        // In blocks of the kind a device asks for.
        for ((x, l), r) in voice.chunks(441).zip(l.chunks_mut(441)).zip(r.chunks_mut(441)) {
            chain.run(x, l, r, &shared);
            // A tone of a test is just what a howl is.
            shared.forget_howls();
        }
        (l, r, shared)
    }

    fn peak(v: &[f32]) -> f32 {
        v.iter().fold(0.0, |m, x| m.max(x.abs()))
    }

    fn end(v: &[f32]) -> &[f32] {
        &v[v.len() - RATE as usize / 5..]
    }

    fn near(a: f32, b: f32, by: f32) {
        assert!((a - b).abs() <= by, "{a} is not {b}");
    }

    #[test]
    fn gain_and_level_are_what_was_asked() {
        let voice = sine(1000.0, 0.05, 2.0);
        for (gain, monitor) in [(0.0, 0.0), (6.0, 0.0), (12.0, -6.0), (-12.0, 0.0)] {
            let (l, r, shared) = through(&mut Chain::new(RATE), Values { gain: from_db(gain), monitor: from_db(monitor), ..PLAIN }, &voice);
            near(to_db(peak(end(&l))), to_db(0.05) + gain + monitor, 0.1);
            assert_eq!(l, r);
            let levels = shared.levels();
            near(levels.in_peak, to_db(0.05) + gain, 0.1);
            near(levels.in_rms, to_db(0.05) + gain - 3.01, 0.15);
            assert_eq!(shared.levels().in_peak, -90.0, "a peak is told once");
        }
    }

    #[test]
    fn it_comes_up_from_silence() {
        let (l, ..) = through(&mut Chain::new(RATE), PLAIN, &sine(1000.0, 0.3, 1.0));
        assert!(peak(&l[..240]) < 0.002, "{}", peak(&l[..240]));
        assert!(peak(&l[..2400]) < peak(end(&l)) * 0.6);
    }

    #[test]
    fn rumble_goes_and_the_voice_stays() {
        let at = |hz| to_db(peak(end(&through(&mut Chain::new(RATE), PLAIN, &sine(hz, 0.2, 2.0)).0)) / 0.2);
        near(at(80.0), -3.0, 0.3);
        assert!(at(20.0) < -23.0);
        near(at(250.0), 0.0, 0.2);
        near(at(5000.0), 0.0, 0.05);
        let (l, ..) = through(&mut Chain::new(RATE), PLAIN, &vec![0.3; RATE as usize]);
        assert!(peak(end(&l)) < 1e-4, "a constant offset goes too");
    }

    #[test]
    fn the_gate_opens_for_a_voice_and_shuts_on_a_hum() {
        let v = Values { gate: from_db(-50.0), ..PLAIN };
        let mut chain = Chain::new(RATE);
        let hum = sine(200.0, from_db(-60.0), 1.0);
        assert_eq!(peak(end(&through(&mut chain, v, &hum).0)), 0.0);
        let sung = through(&mut chain, v, &sine(400.0, 0.2, 0.5)).0;
        assert!(peak(&sung[..RATE as usize / 100]) > 0.1, "open within 10 ms");
        near(peak(end(&sung)), 0.2, 0.005);
        // Held a moment, then shut, and shut completely.
        let after = through(&mut chain, v, &[hum.clone(), hum.clone()].concat()).0;
        assert!(peak(&after[..RATE as usize / 10]) > from_db(-62.0));
        assert_eq!(peak(end(&after)), 0.0);
        // A level between opening and closing keeps it as it was: shut here, open after a voice.
        let between = sine(400.0, from_db(-53.0), 1.0);
        assert_eq!(peak(end(&through(&mut chain, v, &between).0)), 0.0);
        through(&mut chain, v, &sine(400.0, 0.2, 0.2));
        near(to_db(peak(end(&through(&mut chain, v, &between).0))), -53.0, 0.2);
        // And without a gate the hum is heard.
        near(to_db(peak(end(&through(&mut chain, PLAIN, &hum).0))), -60.0, 0.3);
    }

    #[test]
    fn the_compressor_keeps_its_ratio() {
        for amount in [0.3, 1.0] {
            let c = Curve::new(amount);
            assert_eq!(c.takes(c.threshold - 10.0), 0.0);
            let rise = |level| level - c.takes(level);
            near((rise(-2.0) - rise(-6.0)) * c.ratio, 4.0, 1e-4);
            // No step at either end of the knee.
            for at in [c.threshold - 3.0, c.threshold + 3.0] {
                near(c.takes(at - 0.001), c.takes(at + 0.001), 0.002);
            }
            // The same through the chain, played quietly so that the limiter has no part in it.
            let out = |db: f32| to_db(peak(end(&through(&mut Chain::new(RATE), Values { squeeze: amount, monitor: 0.1, ..PLAIN }, &sine(1000.0, from_db(db), 2.0)).0))) + 20.0;
            near(out(-2.0) - out(-8.0), 6.0 / c.ratio, 0.35);
            near(out(-50.0), -50.0 + c.makeup, 0.35);
        }
        assert_eq!(Curve::new(0.0).takes(0.0), 0.0);
        assert!(Curve::new(1.0).makeup < 10.0, "never a leap in loudness");
    }

    #[test]
    fn nothing_goes_over_the_ceiling() {
        let loud = Values { gain: from_db(30.0), monitor: 1.0, gate: 0.0, squeeze: 1.0, reverb: 1.0, ..PLAIN };
        let mut chain = Chain::new(RATE);
        let mut voice = noise(1.0, RATE as usize);
        voice.extend(sine(440.0, 4.0, 1.0));
        voice.extend([0.0; 4800]);
        voice.extend([4.0, -4.0, f32::MAX, f32::MIN, f32::INFINITY, f32::NAN, f32::NEG_INFINITY]);
        voice.extend(sine(110.0, 1.0, 0.5));
        let (l, r, shared) = through(&mut chain, loud, &voice);
        assert!(l.iter().chain(&r).all(|v| v.is_finite() && v.abs() <= CEILING), "{}", peak(&l));
        assert!(shared.levels().reduction > 10.0);
        // The first knock after a silence, too, with the level already up.
        let mut chain = Chain::new(RATE);
        through(&mut chain, loud, &vec![0.0; RATE as usize]);
        assert!(peak(&through(&mut chain, loud, &[1.0; 64]).0) <= CEILING);
        // And it lets go again.
        let calm = Values { monitor: 1.0, ..PLAIN };
        through(&mut chain, calm, &vec![0.0; RATE as usize * 2]);
        near(peak(end(&through(&mut chain, calm, &sine(1000.0, 0.2, 1.0)).0)), 0.2, 0.004);
    }

    #[test]
    fn without_reverb_the_voice_is_bit_for_bit_dry() {
        let mut reverb = Reverb::new(RATE as f32);
        for x in noise(0.7, 5000) {
            assert_eq!(reverb.run(x, 0.0), (x, x));
        }
        // On, both sides get a room of their own that dies away.
        let mut tail = Vec::new();
        for i in 0..RATE * 3 {
            tail.push(reverb.run(if i < 2400 { 0.5 * ((i as f32) * 0.05).sin() } else { 0.0 }, 0.4));
        }
        let ring: Vec<f32> = tail[4800..9600].iter().map(|t| t.0).collect();
        assert!(peak(&ring) > 0.001 && peak(&ring) < 0.5, "{}", peak(&ring));
        assert!(tail[4800..9600].iter().any(|t| t.0 != t.1));
        assert!(tail[tail.len() - 100..].iter().all(|t| t.0.abs() < 1e-4));
        // Off again, it fades, and from then on it is dry to the bit once more.
        for x in noise(0.7, RATE as usize) {
            reverb.run(x, 0.0);
        }
        for x in noise(0.7, 5000) {
            assert_eq!(reverb.run(x, 0.0), (x, x));
        }
    }

    #[test]
    fn an_impulse_dies_away_to_true_silence() {
        let mut chain = Chain::new(RATE);
        let v = Values { reverb: 0.5, squeeze: 0.5, ..PLAIN };
        through(&mut chain, v, &vec![0.0; 9600]);
        let mut hit = vec![0.0; RATE as usize * 12];
        hit[0] = 1.0;
        let (l, r, _) = through(&mut chain, v, &hit);
        assert!(l.iter().chain(&r).all(|x| x.is_finite() && !x.is_subnormal()));
        assert_eq!(peak(end(&l)), 0.0);
        assert!(!chain.square.is_subnormal() && chain.reverb.combs.iter().flatten().all(|c| !c.soft.is_subnormal()));
        // Silence in is silence out, from the start.
        let (l, r, _) = through(&mut Chain::new(RATE), v, &vec![0.0; 9600]);
        assert!(l.iter().chain(&r).all(|x| *x == 0.0));
    }
}
