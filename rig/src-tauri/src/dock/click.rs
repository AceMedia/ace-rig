//! The click of a dock item under a press: the same sound as the controls in Ace Rig's window,
//! made here from the same sums (`click` in ui/sound.js), as a small sound file in memory.
//!
//! The dock's drawing thread must never wait, so the settings are read and the sound is played on
//! a small thread of its own.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const RATE: u32 = 48_000;
/// What comes before the samples in a WAV file.
const HEADER: usize = 44;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Way {
    Down,
    Up,
}

struct Shape {
    /// In seconds.
    long: f64,
    seed: u32,
    high: f64,
    low: f64,
    gain: f64,
}

impl Way {
    fn shape(self) -> Shape {
        match self {
            Way::Down => Shape { long: 0.029, seed: 43, high: 1370.0, low: 620.0, gain: 0.066 },
            Way::Up => Shape { long: 0.022, seed: 91, high: 2140.0, low: 1090.0, gain: 0.045 },
        }
    }
}

/// The sound as numbers from -1 to 1, sample for sample that of the window's controls.
fn wave(way: Way) -> Vec<f64> {
    let Shape { long, mut seed, high, low, gain } = way.shape();
    let turn = std::f64::consts::TAU;
    let mut last = 0.0;
    (0..(RATE as f64 * long).ceil() as u32)
        .map(|i| {
            let t = i as f64 / RATE as f64;
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = seed as f64 / 2_147_483_648.0 - 1.0;
            let tick = (noise - last) * 0.28 * (-t * 580.0).exp();
            last = noise;
            let high = (turn * high * t).sin() * 0.32 * (-t * 305.0).exp();
            let low = (turn * low * t).sin() * 0.3 * (-t * 205.0).exp();
            (tick + high + low) * (t * 2400.0).min(1.0) * ((long - t) * 1800.0).min(1.0) * gain
        })
        .collect()
}

/// One sample at so many percent of its level. Too loud is cut off and never turns round.
fn sample(v: f64, percent: u32) -> i16 {
    (v * percent as f64 / 100.0 * i16::MAX as f64).round().clamp(i16::MIN as f64, i16::MAX as f64) as i16
}

/// A whole WAV file: one channel of 16 bits.
fn wav(samples: &[f64], percent: u32) -> Vec<u8> {
    let bytes = samples.len() as u32 * 2;
    let mut out = Vec::with_capacity(HEADER + bytes as usize);
    out.extend(b"RIFF");
    out.extend((HEADER as u32 - 8 + bytes).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    // Plain samples, one channel.
    out.extend([1u16, 1].iter().flat_map(|v| v.to_le_bytes()));
    out.extend([RATE, RATE * 2].iter().flat_map(|v| v.to_le_bytes()));
    out.extend([2u16, 16].iter().flat_map(|v| v.to_le_bytes()));
    out.extend(b"data");
    out.extend(bytes.to_le_bytes());
    out.extend(samples.iter().flat_map(|v| sample(*v, percent).to_le_bytes()));
    out
}

/// How long a sound may take to begin once Windows has been asked for it.
const STARTING: Duration = Duration::from_millis(60);
/// A click this late is not played: too late is worse than not at all.
const STALE: Duration = Duration::from_millis(250);

/// How long the way up still has to wait: a new sound ends the one before it, and a quick tap
/// would cut off its own way down.
fn wait(way: Way, since_down: Option<Duration>) -> Duration {
    // Windows takes a moment to begin a sound after it is asked to, so the way down gets that too.
    let whole = Duration::from_secs_f64(Way::Down.shape().long) + STARTING;
    match (way, since_down) {
        (Way::Up, Some(gone)) => whole.saturating_sub(gone),
        _ => Duration::ZERO,
    }
}

/// Reads how loud it is to be, in percent, or None for silence. It may wait.
type Level = Box<dyn FnOnce() -> Option<u32> + Send>;

/// Plays one click soon and does not wait for it.
pub fn play(way: Way, level: impl FnOnce() -> Option<u32> + Send + 'static) {
    static PLAYER: OnceLock<Option<Sender<(Way, Level, Instant)>>> = OnceLock::new();
    let player = PLAYER.get_or_init(|| {
        let (to, from) = mpsc::channel();
        std::thread::Builder::new().name("dock-click".into()).spawn(move || run(from)).ok().map(|_| to)
    });
    if let Some(player) = player {
        let _ = player.send((way, Box::new(level), Instant::now()));
    }
}

fn run(from: Receiver<(Way, Level, Instant)>) {
    // Windows goes on reading a sound after the call, so none is ever let go of. There is one for
    // each way and level that was used, of about 3 KB.
    let mut made: HashMap<(Way, u32), &'static [u8]> = HashMap::new();
    let mut down: Option<Instant> = None;
    for (way, level, asked) in from {
        let Some(percent) = level().map(|p| p.clamp(25, 400)) else { continue };
        // The settings or the sound device may have kept this waiting.
        if asked.elapsed() > STALE {
            continue;
        }
        let file = *made.entry((way, percent)).or_insert_with(|| Box::leak(wav(&wave(way), percent).into_boxed_slice()));
        std::thread::sleep(wait(way, down.map(|d| d.elapsed())));
        sound(file);
        if way == Way::Down {
            down = Some(Instant::now());
        }
    }
}

/// Without a sound device this does nothing, and there is no sound of Windows' own instead.
#[cfg(not(test))]
fn sound(file: &'static [u8]) {
    use windows::core::PCWSTR;
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
    // With SND_MEMORY the name is the place of the file in memory.
    let _ = unsafe { PlaySoundW(PCWSTR(file.as_ptr().cast()), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT) };
}

/// Tests are silent.
#[cfg(test)]
fn sound(_: &'static [u8]) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn samples(file: &[u8]) -> Vec<i16> {
        file[HEADER..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect()
    }

    #[test]
    fn the_file_says_what_is_in_it() {
        for (way, long) in [(Way::Down, 1392), (Way::Up, 1056)] {
            let f = wav(&wave(way), 100);
            let four = |at: usize| u32::from_le_bytes(f[at..at + 4].try_into().unwrap());
            let two = |at: usize| u16::from_le_bytes(f[at..at + 2].try_into().unwrap());
            assert_eq!((&f[0..4], &f[8..16], &f[36..40]), (&b"RIFF"[..], &b"WAVEfmt "[..], &b"data"[..]));
            assert_eq!(f.len(), HEADER + long * 2);
            assert_eq!((four(4) as usize, four(40) as usize, four(16)), (f.len() - 8, long * 2, 16));
            assert_eq!((two(20), two(22), four(24), four(28), two(32), two(34)), (1, 1, 48_000, 96_000, 2, 16));
        }
    }

    #[test]
    fn it_is_the_sound_of_the_controls() {
        // What the sums in ui/sound.js give at the same places.
        for (way, are, loudest) in [(Way::Down, [0, 4, 679, -176, 254, 227, 47], 1362), (Way::Up, [0, 20, 19, -99, -569, 519, 60], 900)] {
            let s = samples(&wav(&wave(way), 100));
            assert_eq!([0, 1, 10, 20, 40, 100, 500].map(|i| s[i]), are, "{way:?}");
            assert_eq!(s.iter().map(|v| v.abs()).max(), Some(loudest));
        }
    }

    #[test]
    fn twice_as_loud_is_twice_each_sample() {
        assert_eq!((sample(0.25, 100), sample(0.25, 200), sample(-0.25, 200)), (8192, 16384, -16384));
        let (one, two) = (samples(&wav(&wave(Way::Down), 100)), samples(&wav(&wave(Way::Down), 200)));
        assert!(one.iter().zip(&two).all(|(a, b)| (*a as i32 * 2 - *b as i32).abs() <= 1), "but for the rounding");
    }

    #[test]
    fn too_loud_is_cut_off() {
        assert_eq!((sample(0.5, 400), sample(-0.5, 400)), (i16::MAX, i16::MIN));
        assert_eq!(samples(&wav(&[0.9, -0.9], 200)), [i16::MAX, i16::MIN]);
        // The click itself never comes near that, at any level there is.
        for way in [Way::Down, Way::Up] {
            assert!(samples(&wav(&wave(way), 400)).iter().all(|v| v.unsigned_abs() < 8000));
        }
    }

    #[test]
    fn a_quick_tap_does_not_cut_off_its_way_down() {
        let ms = Duration::from_millis;
        assert_eq!(wait(Way::Up, Some(ms(9))), ms(80));
        assert_eq!(wait(Way::Up, Some(ms(500))), ms(0));
        assert_eq!((wait(Way::Up, None), wait(Way::Down, Some(ms(1)))), (ms(0), ms(0)));
    }
}
