//! What singing into speakers needs, and what turning the music down needs: how loud the room is
//! at the microphone, whether somebody sings, and whether a howl is building up.
//!
//! All of it runs on the audio thread and is as careful as the rest of the chain. It only tells;
//! the music itself is turned down by `duck`, on a thread of its own.
//!
//! None of this is echo cancellation. The microphone goes on hearing the speakers, and some of
//! the room is always in the mix.

use super::dsp::{flush, from_db, pace, to_db};
use std::f32::consts::PI;

/// How far above the room a voice has to be to open the gate, in dB.
const ABOVE: f32 = 9.0;
/// It listens this long to a quiet room, and again to the first music, before it lets anything
/// through.
const LISTENS: f32 = 1.0;
/// The others play nothing worth hearing.
const NOTHING: f32 = -60.0;
/// What was loud is remembered for a while, falling this many dB in a second. It is the same for
/// the music and for the microphone, which hears it a little later.
const FALLS: f32 = 30.0;

/// How loud the microphone gets without anybody singing. Windows says how loud the others play,
/// so what is learned is how much of that arrives at the microphone, and music that starts or
/// swells is known for what it is. Where Windows does not say, it goes by the microphone alone,
/// which music with quiet moments can fool.
pub struct Room {
    /// The microphone where nothing plays, in dB.
    quiet: f32,
    /// The microphone over the music, in dB, once some was heard.
    share: Option<f32>,
    /// The part of it that no voice had a hand in. It falls slowly: a stretch of bass, which a
    /// microphone hardly hears, says nothing about what comes after it.
    sure: f32,
    /// How long music has been heard.
    heard: f32,
    /// How long the music has been down, and how loud the microphone and the music were as that
    /// began. If the microphone gets quieter with the music, that is what it heard.
    since: f32,
    onset: (f32, f32),
    loudest: f32,
    music: f32,
    mic: f32,
    quiet_left: f32,
    music_left: f32,
    /// How long the music has been back up.
    up: f32,
    every: u32,
    count: u32,
    dt: f32,
    /// The level from which on it is a voice, as a factor.
    opens: f32,
}

impl Room {
    pub fn new(rate: f32) -> Self {
        let every = (rate / 200.0) as u32;
        Room { quiet: 0.0, share: None, sure: -200.0, heard: 0.0, since: 0.0, onset: (-90.0, -90.0), loudest: -90.0, music: -90.0, mic: -90.0, quiet_left: LISTENS, music_left: LISTENS, up: 1.0, every, count: 0, dt: every as f32 / rate, opens: f32::INFINITY }
    }

    /// `level` is what the gate goes by and `others` how loud the others play, or no number.
    /// `down` is how far they are down, in dB. Infinite while it still listens.
    pub fn run(&mut self, level: f32, others: f32, down: f32, open: bool) -> f32 {
        self.count += 1;
        if self.count < self.every {
            return self.opens;
        }
        self.count = 0;
        let dt = self.dt;
        let now = to_db(level).max(-90.0);
        let known = others.is_finite();
        self.mic = now.max(self.mic - FALLS * dt);
        self.music = if known { to_db(others).max(-90.0).max(self.music - FALLS * dt) } else { -90.0 };
        self.up = if down > 0.5 { 0.0 } else { self.up + dt };
        let plays = known && self.music > NOTHING;

        // The first second counts by its quietest moment, so that somebody who sings already is
        // shut out no longer than until the next breath.
        if self.quiet_left > 0.0 {
            self.quiet_left -= dt;
            self.quiet = self.quiet.min(self.mic);
        } else if !plays {
            let full = self.mic + if known { 0.0 } else { down };
            self.quiet = full.clamp(self.quiet - 20.0 * dt, self.quiet + if open { 1.0 } else { 6.0 } * dt);
        } else {
            self.quiet = self.mic.max(self.quiet - 20.0 * dt).min(self.quiet);
        }
        if plays {
            let share = self.mic - self.music;
            if self.music_left > 0.0 {
                self.music_left -= dt;
                // Its first moment is on its way through the air still.
                if self.music_left < LISTENS * 0.7 {
                    self.share = Some(self.share.map_or(share, |s| s.min(share)));
                }
            } else if let Some(s) = &mut self.share {
                // Whether Windows says how loud a program is before or after it was turned down
                // is not written anywhere. So meanwhile it never gets lower than is sure.
                let ducked = self.up < 0.5;
                self.heard += dt;
                if !ducked && !open {
                    // At first what was learned may still have been a voice.
                    let fall = if self.heard < 10.0 { 20.0 } else { 2.5 };
                    self.sure = share.clamp(self.sure.max(*s - 40.0) - fall * dt, self.sure.max(*s - 40.0) + 6.0 * dt);
                }
                let rise = if ducked { 0.5 } else if open { 1.0 } else { 6.0 };
                *s = share.clamp((*s - 20.0 * dt).max(self.sure.min(*s)), *s + rise * dt);
                self.since = if down > 0.5 { self.since + dt } else { 0.0 };
                if down <= 0.5 {
                    (self.onset, self.loudest) = ((self.mic, self.music), -90.0);
                } else if (0.15..0.4).contains(&self.since) {
                    self.loudest = self.loudest.max(now);
                } else if (0.4..0.4 + dt).contains(&self.since) && down > 5.0 && self.loudest < self.onset.0 - 0.6 * down && self.loudest > self.onset.0 - down - 6.0 {
                    // Had it gone further down than the music, it was a short sound that is over.
                    self.sure = self.sure.max(self.onset.0 - self.onset.1);
                    *s = s.max(self.sure);
                }
            }
        }
        let listens = self.quiet_left > 0.0 || plays && self.music_left > 0.0;
        let music = self.share.filter(|_| plays).map_or(-90.0, |s| s + self.music);
        self.opens = if listens { f32::INFINITY } else { from_db(self.quiet.max(music) + ABOVE) };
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

/// Points of a spectrum. At about 12 kHz that is 85 ms, taken every 43 ms.
const POINTS: usize = 1024;
const HOP: usize = POINTS / 2;
/// So long for a tone that stands alone, for one with music around it, and for a limiter that
/// gets no rest, in seconds.
const ALONE: f32 = 0.8;
const AMONG: f32 = 2.0;
const PRESSED: f32 = 3.0;
/// In a room it may get there by a few steps, so less is enough.
const PRESSED_ROOM: f32 = 1.5;
/// And for a sound that stays just as loud, where several tones howl at once.
const EVEN: f32 = 3.0;

/// Tells a howl from a voice. A howl is one tone that stands out by far, does not waver and does
/// not get quieter; a held note has overtones, and the voice moves about. What is not one tone
/// but keeps pressing against the limiter, or against the top of what the microphone can hear,
/// without a breath counts as well, and so does what stays just as loud all the time.
pub struct Howl {
    // The sound at about 12 kHz, which is enough for this.
    skip: u32,
    sum: f32,
    count: u32,
    hz: f32,
    ring: Box<[f32; POINTS]>,
    at: usize,
    new: usize,
    window: Box<[f32; POINTS]>,
    turns: Box<[(f32, f32); POINTS / 2]>,
    re: Box<[f32; POINTS]>,
    im: Box<[f32; POINTS]>,
    loud: f32,
    /// The least the limiter took since the last look, as a factor.
    limit: f32,
    /// The loudest the microphone was, as it came.
    raw: f32,
    /// In points of the spectrum.
    pitch: f32,
    level: f32,
    steady: u32,
    /// So many of them stood alone.
    alone: u32,
    pressed: u32,
    /// By the limiter alone.
    limited: u32,
    square: f32,
    /// How loud what is played is over all of `even`, in dB.
    mean: f32,
    even: u32,
    /// How loud the microphone was when that was taken for a howl, and how long ago. A howl gets
    /// quieter when it is turned down. A fan does not, and is
    /// not taken for one again unless it gets louder.
    mic: f32,
    asked: Option<(f32, u32)>,
    fan: f32,
}

impl Howl {
    pub fn new(rate: f32) -> Self {
        let skip = (rate / 12_000.0).round().max(1.0) as u32;
        let around = |i: usize| 2.0 * PI * i as f32 / POINTS as f32;
        Howl {
            skip,
            sum: 0.0,
            count: 0,
            hz: rate / skip as f32,
            ring: Box::new([0.0; POINTS]),
            at: 0,
            new: 0,
            window: Box::new(std::array::from_fn(|i| 0.5 - 0.5 * around(i).cos())),
            turns: Box::new(std::array::from_fn(|i| (around(i).cos(), -around(i).sin()))),
            re: Box::new([0.0; POINTS]),
            im: Box::new([0.0; POINTS]),
            loud: 0.0,
            limit: 0.0,
            raw: 0.0,
            pitch: 0.0,
            level: -90.0,
            steady: 0,
            alone: 0,
            pressed: 0,
            limited: 0,
            square: 0.0,
            mean: 0.0,
            even: 0,
            mic: 0.0,
            asked: None,
            fan: -200.0,
        }
    }

    /// `raw` is the microphone as it came and `x` after its gain, `out` what is played and
    /// `limit` what the limiter leaves of it. True once for each howl it is sure of.
    pub fn run(&mut self, raw: f32, x: f32, out: f32, limit: f32, speakers: bool) -> bool {
        self.loud = self.loud.max(out.abs());
        self.limit = self.limit.max(limit);
        self.raw = self.raw.max(raw.abs());
        self.square += out * out;
        self.mic += x * x;
        self.sum += x;
        self.count += 1;
        if self.count < self.skip {
            return false;
        }
        self.ring[self.at] = self.sum / self.skip as f32;
        (self.sum, self.count) = (0.0, 0);
        self.at = (self.at + 1) % POINTS;
        self.new += 1;
        if self.new < HOP {
            return false;
        }
        self.new = 0;
        // Quieter than this it does nobody harm yet.
        let heard = self.loud > 0.01;
        self.pressed = if heard && (self.limit < 0.7 || self.raw > 0.95) { self.pressed + 1 } else { 0 };
        self.limited = if heard && self.limit < 0.7 { self.limited + 1 } else { 0 };
        let level = to_db((self.square / (HOP as f32 * self.skip as f32)).sqrt());
        if level > -38.0 && (self.even == 0 || (level - self.mean).abs() < 1.5) {
            self.even += 1;
            self.mean += (level - self.mean) / self.even as f32;
        } else {
            self.even = 0;
        }
        let mic = to_db((self.mic / (HOP as f32 * self.skip as f32)).sqrt());
        if let Some((was, looks)) = &mut self.asked {
            *looks += 1;
            if *looks as f32 * HOP as f32 / self.hz > 1.0 {
                if mic > *was - 3.0 {
                    self.fan = self.fan.max(mic);
                }
                self.asked = None;
            }
        }
        (self.loud, self.limit, self.raw, self.square, self.mic) = (0.0, 0.0, 0.0, 0.0, 0.0);
        if heard {
            self.look();
        } else {
            (self.steady, self.alone) = (0, 0);
        }
        let lasted = |n: u32, secs: f32| n as f32 * HOP as f32 / self.hz >= secs;
        let certain = lasted(self.alone, ALONE) || lasted(self.steady, AMONG) || lasted(self.pressed, PRESSED) || speakers && lasted(self.limited, PRESSED_ROOM);
        let even = mic > self.fan + 3.0 && lasted(self.even, EVEN);
        if even && !certain {
            self.asked = Some((mic, 0));
        }
        let sure = certain || even;
        if sure {
            (self.steady, self.alone, self.pressed, self.limited, self.even) = (0, 0, 0, 0, 0);
        }
        sure
    }

    /// Whether one tone stands out, and is the one of the last look.
    fn look(&mut self) {
        for i in 0..POINTS {
            self.re[(i as u32).reverse_bits() as usize >> (32 - POINTS.trailing_zeros())] = self.ring[(self.at + i) % POINTS] * self.window[i];
        }
        self.im.fill(0.0);
        let mut half = 1;
        while half < POINTS {
            for from in (0..POINTS).step_by(half * 2) {
                for k in 0..half {
                    let (c, s) = self.turns[k * (POINTS / 2 / half)];
                    let (a, b) = (from + k, from + k + half);
                    let (r, i) = (self.re[b] * c - self.im[b] * s, self.re[b] * s + self.im[b] * c);
                    (self.re[b], self.im[b]) = (self.re[a] - r, self.im[a] - i);
                    (self.re[a], self.im[a]) = (self.re[a] + r, self.im[a] + i);
                }
            }
            half *= 2;
        }
        let power = |i: usize| self.re[i] * self.re[i] + self.im[i] * self.im[i];
        let (mut all, mut top, mut best) = (0f32, 0f32, 0usize);
        for i in 4..POINTS / 2 - 3 {
            let p = power(i);
            all += p;
            if p > top {
                (top, best) = (p, i);
            }
        }
        if best < 6 || top < 1e-12 {
            (self.steady, self.alone) = (0, 0);
            return;
        }
        let tone: f32 = (best - 2..=best + 2).map(power).sum();
        let rest = (all - tone).max(0.0);
        // Between the points, as the window has it.
        let (l, m, r) = (power(best - 1).max(1e-20).ln(), top.ln(), power(best + 1).max(1e-20).ln());
        let pitch = best as f32 + (0.5 * (l - r) / (l - 2.0 * m + r).min(-1e-6)).clamp(-0.5, 0.5);
        let level = 0.5 * to_db(tone);
        let same = self.steady == 0 || (pitch - self.pitch).abs() < (0.004 * self.pitch).max(0.1);
        if tone > 10.0 * rest && level > self.level - 1.5 && same {
            self.steady += 1;
            self.pitch += (pitch - self.pitch) / self.steady as f32;
            self.alone = if tone > 300.0 * rest { self.alone + 1 } else { 0 };
        } else {
            (self.steady, self.alone) = (0, 0);
        }
        self.level = level;
    }
}
#[cfg(test)]
mod tests {
    use super::*;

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
        for i in 0..ms(100) {
            s.run(tone(i), 0.01);
        }
        let gap = (0..ms(300)).map(|_| s.run(0.0, 0.01)).fold(1f32, f32::min);
        assert!(gap > 0.9, "{gap}");
    }

    fn howls(secs: f32, f: impl Fn(f32) -> f32) -> usize {
        let mut h = Howl::new(RATE);
        (0..(secs * RATE) as usize)
            .filter(|i| {
                let x = f(*i as f32 / RATE);
                h.run(x, x, x, 1.0, false)
            })
            .count()
    }

    fn sine(hz: f32, t: f32) -> f32 {
        (2.0 * std::f64::consts::PI * hz as f64 * t as f64).sin() as f32
    }

    #[test]
    fn a_steady_tone_is_a_howl_and_a_voice_is_not() {
        // Music of a kind: chords that change, with a beat.
        let song = |t: f32| {
            let step = [1.0, 1.335, 1.122, 1.498][(t * 2.0) as usize % 4];
            [196.0, 247.0, 294.0, 587.0].iter().map(|hz| sine(hz * step, t)).sum::<f32>() * 0.25 * (-4.0 * (t * 2.0).fract()).exp()
        };
        for hz in [250.0, 440.0, 1_000.0, 2_700.0, 5_100.0] {
            assert!(howls(1.2, |t| 0.3 * sine(hz, t)) >= 1, "{hz}");
            assert!(howls(3.0, |t| 0.3 * sine(hz, t) + 0.1 * song(t)) >= 1, "{hz} with music");
        }
        // A held note, with overtones: straight, with vibrato, and an "oo" that has hardly any.
        let voice = |t: f32, bend: f32, over: f32| {
            let p = 2.0 * std::f64::consts::PI * 220.0 * t as f64 + (bend * sine(5.5, t)) as f64;
            // As loud as breath has it.
            0.3 * (1.0 + 0.3 * sine(0.7, t)) * (p.sin() + over as f64 * (2.0 * p).sin() + over as f64 * 0.6 * (3.0 * p).sin()) as f32
        };
        assert_eq!(howls(8.0, |t| voice(t, 0.0, 0.4)), 0);
        assert_eq!(howls(8.0, |t| voice(t, 1.2, 0.4)), 0);
        assert_eq!(howls(8.0, |t| voice(t, 1.2, 0.05)), 0);
        assert_eq!(howls(8.0, |t| 0.4 * song(t)), 0);
        assert_eq!(howls(8.0, |_| 0.0), 0);
        // A fan is turned down once at the most, and does not stop the mix.
        let seed = std::cell::Cell::new(9u32);
        let fan = howls(60.0, |_| {
            seed.set(seed.get().wrapping_mul(1_664_525).wrapping_add(1_013_904_223));
            (seed.get() as f32 / u32::MAX as f32 - 0.5) * 0.3
        });
        assert!(fan <= 1, "{fan}");
        // One that dies away, or cannot be heard, is left alone.
        assert_eq!(howls(5.0, |t| 0.3 * (-6.0 * t).exp() * sine(700.0, t)), 0);
        assert_eq!(howls(5.0, |t| 0.005 * sine(700.0, t)), 0);
    }

    /// Runs the room and the singing over what the microphone hears, 200 times a second. `f` gets
    /// the time and how far the music is down, and says how loud the microphone is, how loud
    /// Windows says the others are, and whether somebody sings. Returns the share of the time
    /// that the music was down while nobody sang (or had just), and while somebody did.
    fn evening(secs: f32, depth: f32, f: impl Fn(f32, f32) -> (f32, f32, bool)) -> (f32, f32) {
        // One sample stands for 5 ms.
        let (mut room, mut singing) = (Room { every: 1, dt: 0.005, ..Room::new(RATE) }, Singing::new(200.0));
        let (mut down, mut open, mut last) = (0f32, false, -9f32);
        let (mut wrong, mut quiet, mut right, mut sung) = (0, 0, 0, 0);
        for i in 0..(secs * 200.0) as usize {
            let t = i as f32 * 0.005;
            let (mic, others, sings) = f(t, down);
            let opens = room.run(mic, others, down, open);
            open = mic >= if open { opens * 0.5 } else { opens };
            down = depth * singing.run(if open { mic } else { 0.0 }, opens * 1.4);
            if sings {
                sung += 1;
                right += (down > depth * 0.8) as u32;
                last = t;
            } else if t - last > 1.5 {
                quiet += 1;
                wrong += (down > 0.5) as u32;
            }
        }
        (wrong as f32 / quiet.max(1) as f32, right as f32 / sung.max(1) as f32)
    }

    #[test]
    fn music_does_not_turn_itself_down_and_a_voice_does() {
        // Beats of a quarter second with `dip` dB between them, 3 s of silence twice a minute,
        // and a chorus that is 8 dB louder.
        let song = |t: f32, dip: f32| {
            if t < 3.0 || (t % 30.0) < 3.0 {
                return 0.0;
            }
            from_db(if t % 20.0 > 12.0 { 0.0 } else { -8.0 } - dip * (t * 4.0).fract())
        };
        for dip in [5.0, 15.0, 25.0] {
            // Quiet and very loud at the microphone.
            for at in [-45.0, -30.0, -15.0] {
                // Windows may say how loud they are before or after they are turned down.
                for after in [true, false] {
                    let hears = |t: f32, down: f32| {
                        let late = song(t - 0.04, dip) * from_db(at - down);
                        (late + from_db(-60.0), song(t, dip) * if after { from_db(-down) } else { 1.0 })
                    };
                    let (wrong, _) = evening(120.0, 12.0, |t, down| {
                        let (mic, others) = hears(t, down);
                        (mic, others, false)
                    });
                    assert!(wrong < 0.01, "dips of {dip}, at {at}, {after}: down {wrong} of the time");
                    // Phrases of 4 s with a breath between them, 12 dB over the loudest music.
                    let (wrong, right) = evening(120.0, 12.0, |t, down| {
                        let (mic, others) = hears(t, down);
                        let sings = t > 40.0 && t < 80.0 && t % 5.0 < 4.0;
                        (mic.max(if sings { from_db(at + 12.0) } else { 0.0 }), others, sings)
                    });
                    assert!(wrong < 0.03 && right > 0.8, "dips of {dip}, at {at}, {after}: down {wrong} without and {right} with a voice");
                }
            }
        }
    }

    #[test]
    fn a_change_in_the_music_is_no_voice_for_long() {
        // How much of the music reaches the microphone hangs on what is played: bass hardly does.
        let bass = |t: f32| match t {
            _ if t < 15.0 => 20.0,
            _ if (t % 30.0) < 6.0 => 20.0,
            // Kick against voices, twice a second.
            _ if (t % 0.5) < 0.2 => 12.0,
            _ => 0.0,
        };
        for after in [true, false] {
            let hears = |t: f32, down: f32| (from_db(-25.0 - bass(t) - down) + from_db(-60.0), 0.5 * if after { from_db(-down) } else { 1.0 });
            let (wrong, _) = evening(120.0, 12.0, |t, down| {
                let (mic, others) = hears(t, down);
                (mic, others, false)
            });
            assert!(wrong < 0.08, "{after}: down {wrong} of the time");
            let (_, right) = evening(120.0, 12.0, |t, down| {
                let (mic, others) = hears(t, down);
                let sings = t > 40.0 && t < 80.0 && t % 5.0 < 4.0;
                (mic.max(if sings { from_db(-12.0) } else { 0.0 }), others, sings)
            });
            assert!(right > 0.75, "{after}: down {right} with a voice");
        }
    }

    #[test]
    fn somebody_who_sings_from_the_start_is_let_in_after_a_breath() {
        for others in [0.0, 0.5, f32::NAN] {
            let mut room = Room { every: 1, dt: 0.005, ..Room::new(RATE) };
            let mut first = None;
            for i in 0..2_000 {
                let t = i as f32 * 0.005;
                let mic = from_db(if t % 3.0 < 2.4 { -25.0 } else { -50.0 });
                if mic >= room.run(mic, others, 0.0, first.is_some()) && first.is_none() {
                    first = Some(t);
                }
            }
            assert!(first.is_some_and(|t| t < 3.5), "{others}: {first:?}");
        }
    }
}