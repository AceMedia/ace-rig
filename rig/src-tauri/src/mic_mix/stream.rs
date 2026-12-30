//! From the microphone's samples to those of the headphones: their formats, and the bridge
//! between two devices that each keep time by a clock of their own.
//!
//! The two never run at quite the same speed, even where both say 48000 Hz. So the bridge reads
//! the voice a hair faster or slower, to keep the wait between them short and always the same.
//! As with the chain, all memory is taken in `new` and nothing here allocates afterwards.

use super::dsp::{Chain, Shared};
use std::sync::{atomic::Ordering::Relaxed, Arc};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    F32,
    I16,
    /// Three bytes a sample.
    I24,
    /// Four bytes a sample, of which the upper 24 bits may be all there is.
    I32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Format {
    pub kind: Kind,
    pub rate: u32,
    pub channels: usize,
}

impl Kind {
    pub fn bytes(self) -> usize {
        match self {
            Kind::I16 => 2,
            Kind::I24 => 3,
            Kind::F32 | Kind::I32 => 4,
        }
    }

    fn read(self, b: &[u8]) -> f32 {
        match self {
            Kind::F32 => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            Kind::I16 => i16::from_le_bytes([b[0], b[1]]) as f32 / 32_768.0,
            Kind::I24 => (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f32 / 8_388_608.0,
            Kind::I32 => (i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64 / 2_147_483_648.0) as f32,
        }
    }

    fn write(self, v: f32, b: &mut [u8]) {
        let whole = |top: f64| (v as f64 * top).round().clamp(-top, top - 1.0) as i32;
        match self {
            Kind::F32 => b.copy_from_slice(&v.to_le_bytes()),
            Kind::I16 => b.copy_from_slice(&(whole(32_768.0) as i16).to_le_bytes()),
            Kind::I24 => b.copy_from_slice(&whole(8_388_608.0).to_le_bytes()[..3]),
            Kind::I32 => b.copy_from_slice(&whole(2_147_483_648.0).to_le_bytes()),
        }
    }
}

impl Format {
    pub fn frame(&self) -> usize {
        self.kind.bytes() * self.channels
    }

    /// From a `WAVEFORMATEX` as Windows lays it out, with what follows it. None for a format
    /// that is not known here.
    pub fn parse(b: &[u8]) -> Option<Format> {
        let short = |at: usize| Some(u16::from_le_bytes([*b.get(at)?, *b.get(at + 1)?]));
        let (mut tag, channels, bits, align) = (short(0)?, short(2)? as usize, short(14)?, short(12)? as usize);
        let rate = u32::from_le_bytes([*b.get(4)?, *b.get(5)?, *b.get(6)?, *b.get(7)?]);
        if tag == 0xFFFE {
            // The format's own name follows; it starts with the tag it would have had.
            const REST: [u8; 14] = [0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71];
            if b.get(26..40)? != REST {
                return None;
            }
            tag = short(24)?;
        }
        let kind = match (tag, bits) {
            (3, 32) => Kind::F32,
            (1, 16) => Kind::I16,
            (1, 24) => Kind::I24,
            (1, 32) => Kind::I32,
            _ => return None,
        };
        let f = Format { kind, rate, channels };
        ((1..=32).contains(&channels) && (8_000..=768_000).contains(&rate) && align == f.frame()).then_some(f)
    }
}

/// Parts of a sample that the filter knows. In between it goes in a straight line.
const PHASES: usize = 256;
/// The bridge reads no more than this much faster or slower: under a tenth of a semitone.
const MOST: f64 = 0.005;
/// How much of an error in the wait is put right in each second.
const PULL: f64 = 0.25;
/// Late by more than this, it leaves some out rather than catching up slowly.
const TOO_LATE: f64 = 0.02;
/// The room that a rough device can earn itself, in seconds.
const MOST_SPARE: f64 = 0.04;
/// After this long without a gap that room is slowly given back, so that a few hiccups in an
/// evening do not add up to a delay that is heard.
const CALM: f64 = 60.0;
/// About how long giving it back takes.
const GIVE_BACK: f64 = 120.0;
/// The same for the room that several gaps in a row have earned.
const GIVE_MORE: f64 = 900.0;

/// Between the microphone's clock and the headphones'. Places are counted in samples of the
/// microphone since the start; `now` is any clock that goes evenly, in seconds.
pub struct Bridge {
    kept: Vec<f32>,
    mask: u64,
    /// How many samples have come in.
    written: u64,
    /// Where it reads next.
    at: f64,
    /// Samples of the microphone for one of the headphones, before any correction.
    step: f64,
    rate_in: f64,
    rate_out: f64,
    /// Samples each side of a place that the filter needs.
    half: usize,
    filter: Vec<f32>,
    fed: f64,
    chunk: f64,
    spare: f64,
    /// What `spare` goes back to. It goes up only where one gap soon follows another.
    least: f64,
    /// What it was made with.
    first: f64,
    gap_at: f64,
    running: bool,
    drift: f64,
    last: f32,
    /// A step in the sound that is being smoothed over.
    mend: f32,
    pub gaps: u32,
}

impl Bridge {
    /// `chunk` is how much the microphone hands over at once and `spare` what is kept in hand
    /// for when it is late, both in seconds.
    pub fn new(rate_in: u32, rate_out: u32, chunk: f64, spare: f64) -> Self {
        let step = rate_in as f64 / rate_out as f64;
        // Going down in rate, what the lower one cannot hold is filtered out, which takes a
        // longer filter.
        let half = (16.0 * step.max(1.0)).ceil() as usize;
        let cut = 0.46 * (1.0 / step).min(1.0);
        let mut filter = Vec::with_capacity((PHASES + 1) * half * 2);
        for phase in 0..=PHASES {
            let from = filter.len();
            for k in 0..half * 2 {
                let x = (k as f64) - (half as f64 - 1.0) - phase as f64 / PHASES as f64;
                let t = std::f64::consts::PI * x / half as f64;
                let window = if x.abs() >= half as f64 { 0.0 } else { 0.42 + 0.5 * t.cos() + 0.08 * (2.0 * t).cos() };
                let sinc = if x == 0.0 { 2.0 * cut } else { (2.0 * std::f64::consts::PI * cut * x).sin() / (std::f64::consts::PI * x) };
                filter.push((sinc * window) as f32);
            }
            let sum: f32 = filter[from..].iter().sum();
            filter[from..].iter_mut().for_each(|v| *v /= sum);
        }
        let size = (rate_in as usize).max(half * 8).next_power_of_two();
        Bridge {
            kept: vec![0.0; size],
            mask: size as u64 - 1,
            written: 0,
            at: 0.0,
            step,
            rate_in: rate_in as f64,
            rate_out: rate_out as f64,
            half,
            filter,
            fed: 0.0,
            chunk,
            spare,
            least: spare,
            first: spare,
            gap_at: f64::NEG_INFINITY,
            running: false,
            drift: 0.0,
            last: 0.0,
            mend: 0.0,
            gaps: 0,
        }
    }

    pub fn feed(&mut self, voice: &[f32], now: f64) {
        for v in voice {
            self.kept[(self.written & self.mask) as usize] = *v;
            self.written += 1;
        }
        self.fed = now;
    }

    /// How long a sample is meant to wait here, in seconds.
    pub fn wait(&self) -> f64 {
        self.chunk + self.spare + self.half as f64 / self.rate_in
    }

    fn sample(&self) -> f32 {
        let (whole, part) = (self.at.floor(), self.at.fract() * PHASES as f64);
        let (row, lean, n) = (part as usize, part.fract() as f32, self.half * 2);
        let (a, b) = (&self.filter[row * n..][..n], &self.filter[(row + 1) * n..][..n]);
        let first = (whole as i64 + 1 - self.half as i64) as u64;
        let mut sum = 0.0;
        for k in 0..n {
            sum += self.kept[(first.wrapping_add(k as u64) & self.mask) as usize] * (a[k] + (b[k] - a[k]) * lean);
        }
        sum
    }

    /// Fills `out` with the voice, or with silence where there is none yet.
    pub fn read(&mut self, out: &mut [f32], now: f64) {
        let long = (now - self.fed).max(0.0);
        // Where the microphone is by now, though it has not handed that over yet.
        let head = self.written as f64 + long * self.rate_in;
        let (take, wait) = (out.len() as f64 * self.step, self.wait() * self.rate_in);
        if self.running && head - (self.at + take) - wait > TOO_LATE * self.rate_in {
            self.running = false;
        }
        if !self.running {
            let from = head - wait - take;
            if from >= 0.0 && from + take + self.half as f64 + 1.0 <= self.written as f64 {
                (self.at, self.running, self.drift) = (from, true, 0.0);
                self.mend = self.last - self.sample();
            }
        }
        let mut done = 0;
        if self.running {
            let off = (head - (self.at + take) - wait) / self.rate_in;
            self.drift += (off - self.drift) * (out.len() as f64 / self.rate_out / 0.5).min(1.0);
            let step = self.step * (1.0 + (self.drift * PULL).clamp(-MOST, MOST));
            while done < out.len() && self.at + self.half as f64 + 1.0 <= self.written as f64 {
                out[done] = self.sample() + self.mend;
                self.mend *= 0.97;
                self.at += step;
                done += 1;
            }
            if done > 0 {
                self.last = out[done - 1];
            }
            if now - self.gap_at > CALM {
                let long = out.len() as f64 / self.rate_out;
                self.least -= (self.least - self.first) * long / GIVE_MORE;
                self.spare -= (self.spare - self.least) * long / GIVE_BACK;
            }
            if done < out.len() {
                // It ran dry. This device needs more in hand.
                self.running = false;
                self.gaps += 1;
                if now - self.gap_at < CALM * 3.0 {
                    self.least = self.spare;
                }
                self.gap_at = now;
                self.spare = (self.spare * 1.3 + 0.0005).min(MOST_SPARE.max(self.spare));
            }
        }
        if self.mend.abs() < 1e-7 {
            self.mend = 0.0;
        }
        for v in &mut out[done..] {
            self.last *= 0.97;
            if self.last.abs() < 1e-7 {
                self.last = 0.0;
            }
            *v = self.last;
        }
    }
}

/// How long the fade at the end takes, in seconds.
const FADE: f32 = 0.015;

/// Everything between the two devices.
pub struct Pump {
    bridge: Bridge,
    chain: Chain,
    shared: Arc<Shared>,
    from: Format,
    to: Format,
    mono: Vec<f32>,
    left: Vec<f32>,
    right: Vec<f32>,
    ending: bool,
    fade: f32,
    /// Silence still to come after the fade, so that the fade is heard out.
    after: usize,
}

impl Pump {
    /// `most` is the largest number of frames handed over at once, either way. `queue` is how
    /// many frames wait at the headphones.
    pub fn new(from: Format, to: Format, chunk: f64, spare: f64, most: usize, queue: usize, shared: Arc<Shared>) -> Self {
        let most = most.max(1);
        Pump {
            bridge: Bridge::new(from.rate, to.rate, chunk, spare),
            chain: Chain::new(to.rate),
            shared,
            from,
            to,
            mono: vec![0.0; most],
            left: vec![0.0; most],
            right: vec![0.0; most],
            ending: false,
            fade: 1.0,
            after: queue,
        }
    }

    /// What the microphone heard. None is silence.
    pub fn captured(&mut self, data: Option<&[u8]>, frames: usize, now: f64) {
        let (size, kind) = (self.from.frame(), self.from.kind);
        // A stereo microphone is heard as one. More channels than two are not a voice.
        let voices = self.from.channels.min(2);
        let mut done = 0;
        while done < frames {
            let n = (frames - done).min(self.mono.len());
            match data {
                Some(d) => {
                    for (frame, out) in d[done * size..(done + n) * size].chunks_exact(size).zip(&mut self.mono) {
                        let sum: f32 = (0..voices).map(|c| kind.read(&frame[c * kind.bytes()..])).sum();
                        *out = if sum.is_finite() { sum.clamp(-8.0, 8.0) / voices as f32 } else { 0.0 };
                    }
                }
                None => self.mono[..n].fill(0.0),
            }
            self.bridge.feed(&self.mono[..n], now);
            done += n;
        }
    }

    /// Fills whole frames for the headphones.
    pub fn play(&mut self, out: &mut [u8], now: f64) {
        let (size, kind, width) = (self.to.frame(), self.to.kind, self.to.kind.bytes());
        let frames = (out.len() / size).min(self.mono.len());
        self.bridge.read(&mut self.mono[..frames], now);
        self.chain.run(&self.mono[..frames], &mut self.left[..frames], &mut self.right[..frames], &self.shared);
        let down = 1.0 / (FADE * self.to.rate as f32);
        for (i, frame) in out.chunks_exact_mut(size).enumerate() {
            let (mut l, mut r) = if i < frames { (self.left[i], self.right[i]) } else { (0.0, 0.0) };
            if self.ending {
                if self.fade > 0.0 {
                    self.fade = (self.fade - down).max(0.0);
                } else {
                    self.after = self.after.saturating_sub(1);
                }
                (l, r) = (l * self.fade, r * self.fade);
            }
            if self.to.channels == 1 {
                kind.write((l + r) / 2.0, frame);
            } else {
                for (c, b) in frame.chunks_exact_mut(width).enumerate() {
                    kind.write([l, r].get(c).copied().unwrap_or(0.0), b);
                }
            }
        }
        self.shared.wait.store((self.bridge.wait() as f32).to_bits(), Relaxed);
    }

    /// Begins the fade at the end.
    pub fn end(&mut self) {
        self.ending = true;
    }

    pub fn ended(&self) -> bool {
        self.ending && self.fade == 0.0 && self.after == 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wake {
    /// One of the devices has something, or wants it.
    Sound,
    /// Nothing for a while: `IDLE_MS`.
    Idle,
    Stop,
}

pub const IDLE_MS: u32 = 200;
/// A device that has done nothing for this long, in seconds, is taken to be gone.
const SILENT: f64 = 3.0;
/// The fade at the end is given this long to be heard, whatever the output does.
const LAST: f64 = 0.25;

/// The two devices of a running mix. A stand-in takes their place in the tests.
pub trait Ends {
    type Fault;
    fn wait(&mut self) -> Wake;
    /// Any clock that goes evenly, in seconds.
    fn now(&self) -> f64;
    /// Hands over all that the microphone has. False when that was nothing.
    fn capture(&mut self, pump: &mut Pump) -> Result<bool, Self::Fault>;
    /// Fills what room there is at the headphones. False when there was none.
    fn play(&mut self, pump: &mut Pump) -> Result<bool, Self::Fault>;
    /// The devices have gone quiet for good.
    fn silent(&self) -> Self::Fault;
}

/// The audio thread's whole life. None when it was asked to stop.
pub fn run<E: Ends>(ends: &mut E, pump: &mut Pump) -> Option<E::Fault> {
    let began = ends.now();
    // Each device by itself: one that has stopped is not covered for by the other.
    let (mut heard, mut played) = (began, began);
    // When the end began, and why, where nobody asked for it.
    let (mut ending, mut why) = (None::<f64>, None);
    loop {
        if ends.wait() == Wake::Stop && ending.is_none() {
            pump.end();
            ending = Some(ends.now());
        }
        // Without a microphone there is still a fade to play.
        if why.is_none() {
            match ends.capture(pump) {
                Ok(true) => heard = ends.now(),
                Ok(false) => {}
                Err(fault) => {
                    pump.end();
                    ending = ending.or(Some(ends.now()));
                    why = Some(fault);
                }
            }
        }
        match ends.play(pump) {
            Ok(true) => played = ends.now(),
            Ok(false) => {}
            Err(fault) => return Some(why.unwrap_or(fault)),
        }
        let now = ends.now();
        if pump.ended() || ending.is_some_and(|t| now - t > LAST) {
            return why;
        }
        if ending.is_none() && now - heard.min(played) > SILENT {
            return Some(ends.silent());
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::mic_mix::dsp::{Values, CEILING};
    use std::f64::consts::PI;

    const F48: Format = Format { kind: Kind::F32, rate: 48_000, channels: 2 };

    /// The bytes Windows gives for a format, plain or with a name after it.
    fn wave(tag: u16, f: Format, bits: u16, extended: bool) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend((if extended { 0xFFFE } else { tag }).to_le_bytes());
        b.extend((f.channels as u16).to_le_bytes());
        b.extend(f.rate.to_le_bytes());
        b.extend((f.rate * f.frame() as u32).to_le_bytes());
        b.extend((f.frame() as u16).to_le_bytes());
        b.extend(bits.to_le_bytes());
        b.extend((if extended { 22u16 } else { 0 }).to_le_bytes());
        if extended {
            b.extend([24, 0, 3, 0, 0, 0]);
            b.extend(tag.to_le_bytes());
            b.extend([0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71]);
        }
        b
    }

    #[test]
    fn reads_the_formats_windows_gives() {
        for (tag, bits, kind) in [(3, 32, Kind::F32), (1, 16, Kind::I16), (1, 24, Kind::I24), (1, 32, Kind::I32)] {
            for extended in [false, true] {
                let f = Format { kind, rate: 44_100, channels: 2 };
                assert_eq!(Format::parse(&wave(tag, f, bits, extended)), Some(f));
            }
        }
        let ok = wave(3, F48, 32, true);
        assert!(Format::parse(&ok[..30]).is_none(), "cut short");
        assert!(Format::parse(&[]).is_none());
        let mut odd = ok.clone();
        odd[39] = 0;
        assert!(Format::parse(&odd).is_none(), "a format of someone's own");
        assert!(Format::parse(&wave(3, Format { channels: 0, ..F48 }, 32, false)).is_none());
        assert!(Format::parse(&wave(1, F48, 8, false)).is_none());
    }

    #[test]
    fn samples_keep_their_value_in_every_format() {
        for (kind, off) in [(Kind::F32, 0.0), (Kind::I16, 1.0 / 32_768.0), (Kind::I24, 1.0 / 8_388_608.0), (Kind::I32, 1e-7)] {
            for v in [0.0, 0.5, -0.5, 0.123_456, -0.987_654, 1.0, -1.0] {
                let mut b = [0u8; 4];
                kind.write(v, &mut b[..kind.bytes()]);
                assert!((kind.read(&b) - v).abs() <= off, "{kind:?} {v} {}", kind.read(&b));
            }
            // Too loud stops at the top and does not turn over.
            let mut b = [0u8; 4];
            kind.write(3.0, &mut b[..kind.bytes()]);
            assert!(kind.read(&b) > 0.99);
        }
    }

    /// Runs a bridge for `secs`, with clocks that are `ppm` apart from what they say, packets
    /// that come up to `late` seconds late, and returns what came out.
    fn cross(rate_in: u32, rate_out: u32, secs: f64, ppm: f64, late: f64, voice: impl Fn(f64) -> f32) -> (Vec<f32>, Bridge, f64) {
        let period = 0.01;
        let (n_in, n_out) = ((rate_in as f64 * period).round() as usize, (rate_out as f64 * period).round() as usize);
        let mut b = Bridge::new(rate_in, rate_out, period, 0.0025);
        let every = n_in as f64 / (rate_in as f64 * (1.0 + ppm * 1e-6));
        let (mut out, mut next, mut n, mut k) = (Vec::new(), every, 0u64, 0usize);
        let mut most = 0f64;
        for tick in 0..(secs / period) as usize {
            let now = 0.0037 + tick as f64 * n_out as f64 / rate_out as f64;
            while next + late * ((k * 7 % 5) as f64 / 4.0) <= now {
                let packet: Vec<f32> = (0..n_in).map(|i| voice((n + i as u64) as f64 / rate_in as f64)).collect();
                b.feed(&packet, next + late * ((k * 7 % 5) as f64 / 4.0));
                n += n_in as u64;
                k += 1;
                next = (k + 1) as f64 * every;
            }
            let mut block = vec![9.0; n_out];
            b.read(&mut block, now);
            if tick as f64 * period > secs / 2.0 {
                most = most.max((b.written as f64 + (now - b.fed) * b.rate_in - b.at) / b.rate_in);
            }
            out.extend(block);
        }
        (out, b, most)
    }

    /// Times the sound goes up through nothing in a second, and how far it is from a clean sine.
    fn pitch(v: &[f32], rate: u32) -> f64 {
        let ups: Vec<f64> = v.windows(2).enumerate().filter(|(_, w)| w[0] < 0.0 && w[1] >= 0.0).map(|(i, w)| i as f64 + (-w[0] / (w[1] - w[0])) as f64).collect();
        (ups.len() - 1) as f64 / (ups[ups.len() - 1] - ups[0]) * rate as f64
    }

    /// What is left when the best sine of that pitch is taken out, against that sine, in dB.
    fn dirt(v: &[f32], rate: u32, hz: f64) -> f64 {
        let (mut s, mut c) = (0.0, 0.0);
        let at = |i: usize| 2.0 * PI * hz * i as f64 / rate as f64;
        v.iter().enumerate().for_each(|(i, x)| {
            s += *x as f64 * at(i).sin();
            c += *x as f64 * at(i).cos();
        });
        let (s, c) = (2.0 * s / v.len() as f64, 2.0 * c / v.len() as f64);
        let left: f64 = v.iter().enumerate().map(|(i, x)| (*x as f64 - s * at(i).sin() - c * at(i).cos()).powi(2)).sum::<f64>() / v.len() as f64;
        10.0 * (left / ((s * s + c * c) / 2.0)).log10()
    }

    #[test]
    fn keeps_the_pitch_and_the_length_at_every_rate() {
        for (a, b) in [(48_000, 48_000), (44_100, 48_000), (48_000, 44_100), (16_000, 48_000), (96_000, 48_000), (48_000, 192_000), (192_000, 44_100)] {
            let (out, bridge, _) = cross(a, b, 4.0, 0.0, 0.0, |t| (0.5 * (2.0 * PI * 1000.0 * t).sin()) as f32);
            let rest = &out[b as usize * 2..];
            assert!((pitch(rest, b) - 1000.0).abs() < 0.2, "{a} to {b}: {}", pitch(rest, b));
            assert!(rest.iter().fold(0f32, |m, v| m.max(v.abs())) < 0.505);
            let quiet = dirt(&rest[..b as usize / 5], b, pitch(&rest[..b as usize / 5], b));
            assert!(quiet < -60.0, "{a} to {b}: {quiet}");
            assert_eq!((out.len(), bridge.gaps), (b as usize * 4, 0));
            // As much was read as was written, but for what waits.
            let wait = (bridge.written as f64 - bridge.at) / a as f64;
            assert!(wait > 0.0 && wait < bridge.wait() + 0.011, "{a} to {b}: {wait}");
        }
    }

    #[test]
    fn what_the_lower_rate_cannot_hold_is_taken_out() {
        let (out, ..) = cross(96_000, 48_000, 2.0, 0.0, 0.0, |t| (0.5 * (2.0 * PI * 30_000.0 * t).sin()) as f32);
        assert!(out[48_000..].iter().all(|v| v.abs() < 0.002));
    }

    #[test]
    fn clocks_that_drift_apart_never_run_dry_or_pile_up() {
        for ppm in [-300.0, 300.0] {
            let (out, bridge, most) = cross(48_000, 48_000, 60.0, ppm, 0.001, |t| (0.5 * (2.0 * PI * 440.0 * t).sin()) as f32);
            assert_eq!(bridge.gaps, 0, "{ppm}");
            assert!(most < bridge.wait() + 0.004, "{ppm}: waits {most}");
            let end = &out[out.len() - 9600..];
            assert!((pitch(end, 48_000) - 440.0).abs() < 0.8);
            assert!(dirt(end, 48_000, pitch(end, 48_000)) < -45.0, "{ppm}: {}", dirt(end, 48_000, pitch(end, 48_000)));
        }
    }

    #[test]
    fn a_rough_device_earns_itself_more_room_and_then_plays_on() {
        let (_, bridge, _) = cross(48_000, 48_000, 20.0, 0.0, 0.025, |t| (0.5 * (2.0 * PI * 440.0 * t).sin()) as f32);
        assert!(bridge.gaps > 0 && bridge.gaps < 12, "{}", bridge.gaps);
        assert!(bridge.spare > 0.0025 && bridge.spare <= MOST_SPARE);
    }

    #[test]
    fn room_that_was_earned_is_given_back_after_a_calm_spell() {
        // One hiccup, and then five close together, which take longer to be forgotten.
        for (hiccups, ticks) in [(1, 60_000), (5, 400_000)] {
            let mut b = Bridge::new(8_000, 8_000, 0.01, 0.0025);
            let mut out = [0.0; 80];
            for tick in 0..ticks {
                let missed = tick >= 6_000 && tick < 6_000 + hiccups * 200 && tick % 200 < 5;
                if !missed {
                    b.feed(&[0.1; 80], tick as f64 * 0.01);
                }
                b.read(&mut out, tick as f64 * 0.01 + 0.002);
                if tick == 7_100 {
                    assert!(b.gaps == hiccups as u32 && b.spare > 0.0035, "{} {}", b.gaps, b.spare);
                }
            }
            assert!(b.gaps == hiccups as u32 && b.spare < 0.0031, "{} {}", b.gaps, b.spare);
        }
    }

    #[test]
    fn a_microphone_that_stops_fades_to_silence_without_a_click() {
        let mut b = Bridge::new(48_000, 48_000, 0.01, 0.0025);
        let tone = |i: usize| (0.5 * (2.0 * PI * 200.0 * i as f64 / 48_000.0).sin()) as f32;
        let mut out = Vec::new();
        for tick in 0..100 {
            if tick < 50 || tick >= 70 {
                b.feed(&(0..480).map(|i| tone(tick * 480 + i)).collect::<Vec<_>>(), tick as f64 * 0.01);
            }
            let mut block = [9.0; 480];
            b.read(&mut block, tick as f64 * 0.01 + 0.003);
            out.extend(block);
        }
        assert!(out.windows(2).all(|w| (w[1] - w[0]).abs() < 0.04), "{:?}", out.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0f32, f32::max));
        assert!(out[55 * 480..70 * 480].iter().all(|v| *v == 0.0));
        assert!(out[90 * 480..].iter().any(|v| *v > 0.45), "and it comes back");
    }

    fn values(monitor: f32) -> Arc<Shared> {
        let s = Arc::new(Shared::default());
        s.set(Values { gain: 1.0, monitor, gate: 0.0, squeeze: 0.0, reverb: 0.0, speakers: false, duck: 0.0 });
        s
    }

    fn sung(f: Format, frames: std::ops::Range<usize>, hz: f64) -> Vec<u8> {
        let mut b = vec![0; frames.len() * f.frame()];
        for (i, s) in b.chunks_exact_mut(f.kind.bytes()).enumerate() {
            f.kind.write((0.3 * (2.0 * PI * hz * (frames.start + i / f.channels) as f64 / f.rate as f64).sin()) as f32, s);
        }
        b
    }

    /// The devices, kept in step by a clock of the test's own.
    struct Fake {
        from: Format,
        to: Format,
        turn: usize,
        stop_at: usize,
        lost_at: usize,
        /// Neither device says anything.
        deaf: bool,
        /// The output takes nothing any more, while the microphone goes on.
        stuck: bool,
        shared: Arc<Shared>,
        heard: Vec<u8>,
    }

    impl Ends for Fake {
        type Fault = &'static str;
        fn wait(&mut self) -> Wake {
            self.turn += 1;
            // Its tone is just what a howl is.
            self.shared.forget_howls();
            match self.turn {
                t if t == self.stop_at => Wake::Stop,
                _ if self.deaf => Wake::Idle,
                _ => Wake::Sound,
            }
        }
        fn now(&self) -> f64 {
            self.turn as f64 * if self.deaf { IDLE_MS as f64 / 1000.0 } else { 0.01 }
        }
        fn capture(&mut self, pump: &mut Pump) -> Result<bool, &'static str> {
            if self.deaf {
                return Ok(false);
            }
            if self.turn >= self.lost_at {
                return Err("lost");
            }
            let n = self.from.rate as usize / 100;
            pump.captured(Some(&sung(self.from, self.turn * n..(self.turn + 1) * n, 500.0)), n, self.turn as f64 * 0.01);
            Ok(true)
        }
        fn play(&mut self, pump: &mut Pump) -> Result<bool, &'static str> {
            if self.deaf || self.stuck {
                return Ok(false);
            }
            let mut out = vec![0xAA; self.to.rate as usize / 100 * self.to.frame()];
            pump.play(&mut out, self.turn as f64 * 0.01 + 0.002);
            self.heard.extend(out);
            Ok(true)
        }
        fn silent(&self) -> &'static str {
            "silent"
        }
    }

    fn go(from: Format, to: Format, stop_at: usize, lost_at: usize, deaf: bool) -> (Option<&'static str>, Fake) {
        go_with(from, to, stop_at, lost_at, deaf, false)
    }

    fn go_with(from: Format, to: Format, stop_at: usize, lost_at: usize, deaf: bool, stuck: bool) -> (Option<&'static str>, Fake) {
        let shared = values(1.0);
        let mut pump = Pump::new(from, to, 0.01, 0.0025, 480, 480, shared.clone());
        let mut fake = Fake { from, to, turn: 0, stop_at, lost_at, deaf, stuck, shared, heard: Vec::new() };
        (run(&mut fake, &mut pump), fake)
    }

    fn channel(f: Format, b: &[u8], c: usize) -> Vec<f32> {
        b.chunks_exact(f.frame()).map(|x| f.kind.read(&x[c * f.kind.bytes()..])).collect()
    }

    #[test]
    fn one_microphone_is_heard_in_both_ears_whatever_the_formats() {
        let never = usize::MAX;
        for from in [Format { kind: Kind::I16, rate: 44_100, channels: 1 }, Format { kind: Kind::I24, rate: 48_000, channels: 2 }, Format { kind: Kind::F32, rate: 96_000, channels: 4 }] {
            for to in [F48, Format { kind: Kind::I16, rate: 48_000, channels: 6 }, Format { kind: Kind::I32, rate: 44_100, channels: 1 }] {
                let (fault, fake) = go(from, to, 200, never, false);
                assert_eq!(fault, None);
                let left = channel(to, &fake.heard, 0);
                let mid = &left[to.rate as usize..to.rate as usize * 3 / 2];
                assert!((pitch(mid, to.rate) - 500.0).abs() < 1.0, "{from:?} {to:?} {}", pitch(mid, to.rate));
                let top = mid.iter().fold(0f32, |m, v| m.max(v.abs()));
                assert!((top - 0.3).abs() < 0.01, "{top}");
                for c in 1..to.channels {
                    let other = channel(to, &fake.heard, c);
                    assert!(if c == 1 { other == left } else { other.iter().all(|v| *v == 0.0) });
                }
                // It ends in a fade that is played out, without a click.
                assert!(left[left.len() - to.rate as usize / 100..].iter().all(|v| *v == 0.0));
                assert!(left.windows(2).all(|w| (w[1] - w[0]).abs() < 0.03));
                assert!(fake.turn < 210);
            }
        }
    }

    #[test]
    fn a_device_that_goes_ends_the_run_with_its_reason() {
        let never = usize::MAX;
        let (fault, fake) = go(F48, F48, never, 50, false);
        assert_eq!(fault, Some("lost"));
        // The voice is faded out first, and not cut off.
        let left = channel(F48, &fake.heard, 0);
        assert!(left.iter().any(|v| v.abs() > 0.1) && left[left.len() - 480..].iter().all(|v| *v == 0.0));
        assert!(left.windows(2).all(|w| (w[1] - w[0]).abs() < 0.03));
        let (fault, fake) = go(F48, F48, never, never, true);
        assert!(fault == Some("silent") && (15..=17).contains(&fake.turn), "{}", fake.turn);
        // Asked to stop with devices that say nothing, it does not wait for them.
        assert!(go(F48, F48, 3, never, true).1.turn <= 5);
        // The same with an output that is stuck while the microphone goes on.
        let (fault, fake) = go_with(F48, F48, 50, never, false, true);
        assert!(fault.is_none() && fake.turn < 80, "{}", fake.turn);
        assert_eq!(go_with(F48, F48, never, never, false, true).0, Some("silent"));
    }

    #[test]
    fn a_howl_stays_under_the_ceiling() {
        // The headphones are heard by the microphone, louder each time round.
        let shared = values(1.0);
        shared.set(Values { gain: 20.0, monitor: 1.0, gate: 0.0, squeeze: 1.0, reverb: 0.0, speakers: false, duck: 0.0 });
        let mut pump = Pump::new(F48, F48, 0.01, 0.0025, 480, 480, shared);
        let mut air = sung(F48, 0..480, 700.0);
        for tick in 0..500 {
            pump.captured(Some(&air), 480, tick as f64 * 0.01);
            pump.play(&mut air, tick as f64 * 0.01 + 0.002);
            assert!(channel(F48, &air, 0).iter().all(|v| v.abs() <= CEILING));
        }
    }

    /// Speakers and a microphone in one room: what is played comes back after `delay` blocks of
    /// 10 ms, `gain` times as loud, and with `tone` most of it at one pitch, as rooms have it.
    /// Returns how loud each block was played, and how many howls were turned down.
    fn in_a_room(gain: f32, tone: bool, speakers: bool, secs: usize) -> (Vec<f32>, u32) {
        let shared = values(1.0);
        shared.set(Values { gain: 1.0, monitor: 0.25, gate: 0.0, squeeze: 0.0, reverb: 0.0, speakers, duck: 0.0 });
        let one = Format { channels: 1, ..F48 };
        let mut pump = Pump::new(one, one, 0.01, 0.0025, 480, 480, shared.clone());
        let mut air = std::collections::VecDeque::from(vec![vec![0f32; 480]; 3]);
        let (mut loud, mut seed, mut a, mut b) = (Vec::new(), 5u32, 0f32, 0f32);
        // Rings at 900 Hz.
        let (w, q) = (2.0 * std::f32::consts::PI * 900.0 / 48_000.0, 0.995f32);
        for tick in 0..secs * 100 {
            let mut heard = air.pop_front().unwrap();
            for v in &mut heard {
                *v *= gain * 4.0;
                if tone {
                    let y = *v * (1.0 - q) * 2.0 * w.sin() + 2.0 * q * w.cos() * a - q * q * b;
                    (b, a) = (a, y);
                    *v = y;
                }
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *v += (seed as f32 / u32::MAX as f32 - 0.5) * 0.002;
                // Louder than this no microphone hears.
                *v = v.clamp(-1.0, 1.0);
                // Somebody sings a moment, which is what sets it off.
                if (150..180).contains(&tick) {
                    *v += 0.05;
                    *v += 0.1 * (tick as f32 * 480.0 * w).sin();
                }
            }
            let bytes: Vec<u8> = heard.iter().flat_map(|v| v.to_le_bytes()).collect();
            pump.captured(Some(&bytes), 480, tick as f64 * 0.01);
            let mut out = vec![0; 1920];
            pump.play(&mut out, tick as f64 * 0.01 + 0.002);
            let out = channel(one, &out, 0);
            loud.push(out.iter().fold(0f32, |m, v| m.max(v.abs())));
            air.push_back(out);
        }
        (loud, shared.howls())
    }

    #[test]
    fn a_howl_is_turned_down_until_it_stops() {
        for tone in [true, false] {
            for speakers in [true, false] {
                // A little too much, much too much, and far too much.
                for gain in [1.3, 3.0, 40.0] {
                    let (loud, howls) = in_a_room(gain, tone, speakers, 16);
                    assert!(loud.iter().all(|v| *v <= CEILING));
                    let end = loud[1_500..].iter().fold(0f32, |m, v| m.max(*v));
                    assert!(end < 0.03, "gain {gain}, one tone {tone}, speakers {speakers}: ends at {end} after {howls}");
                }
                // Below one it dies away by itself, and nothing is touched.
                assert_eq!(in_a_room(0.6, tone, speakers, 6).1, 0, "one tone {tone}, speakers {speakers}");
            }
        }
    }

    #[test]
    fn music_from_the_speakers_does_not_keep_turning_itself_down() {
        // The microphone hears music that beats four times a second, at first and then 10 dB
        // louder, always as far down as the duck has it, a little late. Then somebody sings.
        let shared = values(0.1);
        shared.set(Values { gain: 1.0, monitor: 0.1, gate: 0.003, squeeze: 0.0, reverb: 0.0, speakers: true, duck: 12.0 });
        let one = Format { channels: 1, ..F48 };
        let mut pump = Pump::new(one, one, 0.01, 0.0025, 480, 480, shared.clone());
        let mut late = std::collections::VecDeque::from(vec![0f32; 8]);
        let mut downs = Vec::new();
        for tick in 0..7_000usize {
            late.push_back(shared.down());
            let music = crate::mic_mix::dsp::from_db(-late.pop_front().unwrap()) * if tick < 2_000 { 0.02 } else { 0.063 };
            let beat = 0.6 + 0.4 * (tick % 25 < 8) as u32 as f32;
            let sings = (6_000..6_400).contains(&tick);
            let bytes: Vec<u8> = (0..480).flat_map(|i| {
                let t = (tick * 480 + i) as f64 / 48_000.0;
                let song = [311.0, 523.0, 1_250.0].iter().map(|hz| (2.0 * PI * hz * t).sin()).sum::<f64>() as f32 / 3.0;
                let voice = if sings { 0.4 * ((2.0 * PI * 220.0 * t).sin() + 0.5 * (2.0 * PI * 440.0 * t).sin()) as f32 } else { 0.0 };
                (song * music * beat + voice).to_le_bytes()
            }).collect();
            pump.captured(Some(&bytes), 480, tick as f64 * 0.01);
            pump.play(&mut vec![0; 1920], tick as f64 * 0.01 + 0.002);
            downs.push(shared.down());
        }
        assert!(downs[..2_000].iter().all(|d| *d == 0.0), "steady music does nothing");
        // A louder chorus may do it for a moment, but not on and on.
        assert!(downs[3_500..6_000].iter().all(|d| *d < 0.5), "{:?}", downs[3_500..6_000].iter().fold(0f32, |m, v| m.max(*v)));
        assert!(downs[6_020..6_400].iter().all(|d| *d > 11.0), "a voice above it does, all the way");
        assert!(downs[6_600..].iter().all(|d| *d < 0.5));
        assert_eq!(shared.howls(), 0);
    }

    #[test]
    fn nothing_is_allocated_while_it_plays() {
        let shared = values(1.0);
        shared.set(Values { gain: 2.0, monitor: 1.0, gate: 0.01, squeeze: 0.5, reverb: 0.3, speakers: true, duck: 12.0 });
        let from = Format { kind: Kind::I16, rate: 44_100, channels: 2 };
        let mut pump = Pump::new(from, F48, 0.01, 0.0025, 480, 480, shared.clone());
        let (voice, mut out) = (sung(from, 0..1323, 300.0), vec![0; 480 * F48.frame()]);
        let before = crate::mic_mix::count::made();
        for tick in 0..300 {
            // Packets missed, too many at once, and silence, so that every path is walked.
            match tick % 97 {
                90 => {}
                91 => pump.captured(Some(&voice), 1323, tick as f64 * 0.01),
                92 => pump.captured(None, 441, tick as f64 * 0.01),
                _ => pump.captured(Some(&voice[..441 * from.frame()]), 441, tick as f64 * 0.01),
            }
            pump.play(&mut out, tick as f64 * 0.01 + 0.002);
            if tick == 200 {
                shared.set(Values { gain: 1.0, monitor: 0.2, gate: 0.0, squeeze: 0.0, reverb: 0.0, speakers: false, duck: 0.0 });
            }
        }
        pump.end();
        pump.play(&mut out, 3.0);
        assert_eq!(crate::mic_mix::count::made(), before);
    }
}
