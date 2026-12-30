//! What singing into speakers needs, and what turning the music down needs: how loud the room is
//! at the microphone, whether somebody sings, and whether a howl is building up.
//!
//! All of it runs on the audio thread and is as careful as the rest of the chain. It only tells;
//! the music itself is turned down by `duck`, on a thread of its own.
//!
//! None of this is echo cancellation. The microphone goes on hearing the speakers, and some of
//! the room is always in the mix.

use super::dsp::{flush, from_db, pace, to_db};

/// How far above the room a voice has to be to open the gate.
const ABOVE: f32 = 9.0;
/// However loud the room is, a voice this loud always gets through.
const LOUDEST: f32 = -22.0;
/// It listens this long before it lets anything through.
const LISTENS: f32 = 1.0;

/// How loud the music is at the microphone while nobody sings, in dB, as if it were never turned
/// down. That last part is what keeps the music from opening the gate again each time it comes
/// back up.
pub struct Room {
    db: f32,
    left: f32,
    every: u32,
    count: u32,
    dt: f32,
    /// The level the gate opens at because of it, as a factor.
    opens: f32,
}

impl Room {
    pub fn new(rate: f32) -> Self {
        let every = (rate / 200.0) as u32;
        Room { db: -90.0, left: LISTENS, every, count: 0, dt: every as f32 / rate, opens: f32::INFINITY }
    }

    /// `level` is what the gate goes by, `down` how far the music is down now, in dB.
    pub fn run(&mut self, level: f32, down: f32, open: bool) -> f32 {
        self.count += 1;
        if self.count >= self.every {
            self.count = 0;
            let full = to_db(level).max(-90.0) + down;
            if self.left > 0.0 {
                self.left -= self.dt;
                self.db = self.db.max(full);
            } else if full < self.db {
                self.db = full.max(self.db - 20.0 * self.dt);
            } else {
                // Slowly while something is let through, which may be a voice; a phrase is over
                // long before that shuts the gate on it.
                self.db = full.min(self.db + if open { 1.0 } else { 6.0 } * self.dt);
            }
            self.opens = if self.left > 0.0 { f32::INFINITY } else { from_db((self.db + ABOVE).min(LOUDEST)) };
        }
        self.opens
    }
}

/// Whether somebody sings, from 0 to 1: up in some 20 ms, held 0.4 s after the last note, and
/// back over most of a second.
pub struct Singing {
    level: f32,
    fall: f32,
    hold: u32,
    held: u32,
    now: f32,
    up: f32,
    down: f32,
}

impl Singing {
    pub fn new(rate: f32) -> Self {
        Singing { level: 0.0, fall: 1.0 - pace(0.03, rate), hold: (0.4 * rate) as u32, held: 0, now: 0.0, up: pace(0.008, rate), down: pace(0.3, rate) }
    }

    /// `x` is the voice after the gate and `from` the level that counts as singing.
    pub fn run(&mut self, x: f32, from: f32) -> f32 {
        self.level = flush((self.level * self.fall).max(x.abs()));
        // Half as loud is enough to go on, so that it does not flutter.
        if self.level >= if self.held > 0 { from * 0.5 } else { from } {
            self.held = self.hold;
        } else {
            self.held = self.held.saturating_sub(1);
        }
        if self.held > 0 {
            self.now += (1.0 - self.now) * self.up;
        } else {
            self.now -= self.now * self.down;
            if self.now < 0.001 {
                self.now = 0.0;
            }
        }
        self.now
    }
}

/// Tells a howl from a voice. A howl is one pure tone that does not waver and does not get
/// quieter; a held note has overtones, and the voice moves about. What is not one tone but keeps
/// pressing against the limiter, or against the top of what the microphone can hear, without a
/// breath counts as well.
pub struct Howl {
    // The sound at about 12 kHz, which is enough for this.
    skip: u32,
    sum: f32,
    count: u32,
    one: f64,
    two: f64,
    xx: f64,
    xy: f64,
    yy: f64,
    n: u32,
    block: u32,
    loud: f32,
    /// The least the limiter took in this block, as a factor.
    limit: f32,
    /// The loudest the microphone was, as it came.
    raw: f32,
    pitch: f64,
    level: f32,
    steady: u32,
    pressed: u32,
}

/// Blocks of 50 ms.
const BLOCK: f32 = 0.05;
const STEADY: u32 = 16;
const PRESSED_ROOM: u32 = 20;
const PRESSED: u32 = 60;

impl Howl {
    pub fn new(rate: f32) -> Self {
        let skip = (rate / 12_000.0).round().max(1.0) as u32;
        Howl { skip, sum: 0.0, count: 0, one: 0.0, two: 0.0, xx: 0.0, xy: 0.0, yy: 0.0, n: 0, block: (rate * BLOCK) as u32 / skip, loud: 0.0, limit: 0.0, raw: 0.0, pitch: 0.0, level: -90.0, steady: 0, pressed: 0 }
    }

    /// `raw` is the microphone as it came and `x` after its gain, `out` what is played and
    /// `limit` what the limiter leaves of it. True once for each howl it is sure of.
    pub fn run(&mut self, raw: f32, x: f32, out: f32, limit: f32, speakers: bool) -> bool {
        self.loud = self.loud.max(out.abs());
        self.limit = self.limit.max(limit);
        self.raw = self.raw.max(raw.abs());
        self.sum += x;
        self.count += 1;
        if self.count < self.skip {
            return false;
        }
        let x = (self.sum / self.skip as f32) as f64;
        (self.sum, self.count) = (0.0, 0);
        // One pure tone is the only sound in which each sample is a fixed share of the last,
        // less the one before that.
        let y = x + self.two;
        self.xx += self.one * self.one;
        self.xy += self.one * y;
        self.yy += y * y;
        (self.two, self.one) = (self.one, x);
        self.n += 1;
        if self.n < self.block {
            return false;
        }
        let level = to_db((self.xx / self.n as f64).sqrt() as f32);
        let c = if self.xx > 1e-12 { (self.xy / self.xx).clamp(-2.0, 2.0) } else { 2.0 };
        let left = (self.yy - c * self.xy).max(0.0);
        let pitch = (c / 2.0).acos();
        let pure = pitch > 0.03 && left < 0.04 * self.xx * (2.0 - c).powi(2);
        // Quieter than this it does nobody harm yet.
        let heard = self.loud > 0.02;
        if pure && heard && level > self.level - 1.5 && (self.steady == 0 || (pitch - self.pitch).abs() < 0.005 * self.pitch) {
            self.steady += 1;
            self.pitch += (pitch - self.pitch) / self.steady as f64;
        } else {
            self.steady = 0;
        }
        self.pressed = if heard && (self.limit < 0.7 || self.raw > 0.9) { self.pressed + 1 } else { 0 };
        self.level = level;
        (self.xx, self.xy, self.yy, self.n, self.loud, self.limit, self.raw) = (0.0, 0.0, 0.0, 0, 0.0, 0.0, 0.0);
        let sure = self.steady >= STEADY || self.pressed >= if speakers { PRESSED_ROOM } else { PRESSED };
        if sure {
            (self.steady, self.pressed) = (0, 0);
        }
        sure
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    const RATE: f32 = 48_000.0;

    #[test]
    fn singing_comes_on_fast_holds_and_goes_slowly() {
        let mut s = Singing::new(RATE);
        let ms = |n: usize| n * 48;
        let tone = |i: usize| 0.2 * (2.0 * PI * 300.0 * i as f32 / RATE).sin();
        let on: Vec<f32> = (0..ms(500)).map(|i| s.run(tone(i), 0.01)).collect();
        assert!(on[ms(10)] > 0.4 && on[ms(30)] > 0.9, "{} {}", on[ms(10)], on[ms(30)]);
        let off: Vec<f32> = (0..ms(4_000)).map(|_| s.run(0.0, 0.01)).collect();
        let at = |v: f32| off.iter().position(|x| *x < v).unwrap() / 48;
        // Some of the wait is the follower falling away from the last note.
        assert!((400..600).contains(&at(0.99)), "{}", at(0.99));
        assert!((600..1_000).contains(&(at(0.05) - at(0.99))), "{}", at(0.05) - at(0.99));
        assert_eq!(off[off.len() - 1], 0.0);
        // Without a step that could be heard.
        assert!(on.iter().chain(&off).zip(on.iter().chain(&off).skip(1)).all(|(a, b)| (a - b).abs() < 0.004));
        // A gap between two words does not let the music up.
        for i in 0..ms(100) { s.run(tone(i), 0.01); }
        let gap = (0..ms(300)).map(|_| s.run(0.0, 0.01)).fold(1f32, f32::min);
        assert!(gap > 0.9, "{gap}");
    }

    fn howls(speakers: bool, secs: f32, f: impl Fn(f32) -> f32) -> usize {
        let mut h = Howl::new(RATE);
        (0..(secs * RATE) as usize).filter(|i| { let x = f(*i as f32 / RATE); h.run(x, x, x, 1.0, speakers) }).count()
    }

    #[test]
    fn a_pure_steady_tone_is_a_howl_and_a_voice_is_not() {
        for hz in [250.0, 440.0, 1_000.0, 2_700.0, 5_100.0] {
            assert!(howls(true, 1.2, |t| 0.3 * (2.0 * PI * hz * t).sin()) >= 1, "{hz}");
        }
        // A held note, with overtones: straight, with vibrato, and an "oo" that has hardly any.
        let voice = |t: f32, bend: f32, over: f32| {
            let p = 2.0 * PI * 220.0 * t + bend * (2.0 * PI * 5.5 * t).sin();
            0.3 * (p.sin() + over * (2.0 * p).sin() + over * 0.6 * (3.0 * p).sin())
        };
        assert_eq!(howls(true, 8.0, |t| voice(t, 0.0, 0.4)), 0);
        assert_eq!(howls(true, 8.0, |t| voice(t, 1.2, 0.4)), 0);
        assert_eq!(howls(true, 8.0, |t| voice(t, 1.2, 0.05)), 0);
        assert_eq!(howls(true, 8.0, |_| 0.0), 0);
        // One that dies away, or cannot be heard, is left alone.
        assert_eq!(howls(true, 5.0, |t| 0.3 * (-6.0 * t).exp() * (2.0 * PI * 700.0 * t).sin()), 0);
        assert_eq!(howls(true, 5.0, |t| 0.01 * (2.0 * PI * 700.0 * t).sin()), 0);
    }
}
