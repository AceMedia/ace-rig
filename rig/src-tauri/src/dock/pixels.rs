//! Pictures as the compositor takes them, and the soft edges drawn around a shape.

use crate::colour::Colour;

/// Blue, green, red, alpha, with the colours already multiplied by the alpha.
#[derive(Clone, PartialEq)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl std::fmt::Debug for Pixels {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Pixels({}x{})", self.width, self.height)
    }
}

/// The width and height that a PNG says it has. None for anything else.
pub fn png_size(start: &[u8]) -> Option<(u32, u32)> {
    let number = |at: usize| start.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
    (start.starts_with(b"\x89PNG\r\n\x1a\n") && start.get(12..16)? == b"IHDR").then_some((number(16)?, number(20)?))
}

/// Whether a picture of this size may be unpacked at all: 64 million points, as 8000 by 8000.
pub fn fits_in_memory(size: (u32, u32)) -> bool {
    const MOST: u64 = 64_000_000;
    size.0 as u64 * size.1 as u64 <= MOST
}

const LARGEST: u32 = 1024;
/// A picture behind a whole strip may be larger than an icon.
pub const WIDEST: u32 = 2048;

impl Pixels {
    /// From red, green, blue, alpha as picture files have it. None if the sizes do not agree.
    pub fn from_rgba(width: u32, height: u32, rgba: &[u8]) -> Option<Pixels> {
        if width == 0 || height == 0 || width > LARGEST || height > LARGEST || rgba.len() != (width * height * 4) as usize {
            return None;
        }
        let part = |v: u8, a: u8| ((v as u32 * a as u32 + 127) / 255) as u8;
        let data = rgba.chunks_exact(4).flat_map(|p| [part(p[2], p[3]), part(p[1], p[3]), part(p[0], p[3]), p[3]]).collect();
        Some(Pixels { width, height, data })
    }

    pub fn from_png(png: &[u8]) -> Option<Pixels> {
        // Said at its start, so a small file that unpacks to gigabytes is never unpacked.
        png_size(png).filter(|s| (1..=LARGEST).contains(&s.0) && (1..=LARGEST).contains(&s.1))?;
        let i = tauri::image::Image::from_bytes(png).ok()?;
        Pixels::from_rgba(i.width(), i.height(), i.rgba())
    }

    /// A picture from Windows. Old icons come without any alpha at all, which would make them
    /// invisible: they are solid. And most icons come with their colours not multiplied by their
    /// alpha yet. Taken as they are, every point of a soft edge would shine at full strength, and
    /// the edge would be a hard and bright one in steps.
    pub fn from_windows(width: u32, height: u32, mut data: Vec<u8>) -> Option<Pixels> {
        if width == 0 || height == 0 || width > WIDEST || height > WIDEST || data.len() != (width * height * 4) as usize {
            return None;
        }
        if data.chunks_exact(4).all(|p| p[3] == 0) {
            if data.iter().all(|v| *v == 0) {
                return None;
            }
            data.chunks_exact_mut(4).for_each(|p| p[3] = 255);
        }
        // Once multiplied no colour is above its alpha, but for what rounding does.
        if data.chunks_exact(4).any(|p| p[..3].iter().any(|v| *v > p[3].saturating_add(2))) {
            data.chunks_exact_mut(4).for_each(|p| {
                let alpha = p[3] as u32;
                p[..3].iter_mut().for_each(|v| *v = ((*v as u32 * alpha + 127) / 255) as u8);
            });
        }
        Some(Pixels { width, height, data })
    }
}

/// A soft edge around a rounded shape, as nine parts to stretch: the corners keep their size and
/// the rest is stretched between them. Its middle is left out, so nothing darkens a see-through
/// background from behind.
pub struct Halo {
    pub pixels: Pixels,
    /// How far each part reaches in from the outside.
    pub inset: u32,
    /// How far the picture reaches out around the shape.
    pub out: u32,
}

/// `size` is how far it reaches out, `radius` that of the shape.
pub fn halo(size: f32, radius: f32, colour: Colour) -> Halo {
    let out = size.ceil().max(1.0) as u32;
    // The corner of the shape, and as much inside it as the softness needs.
    let inset = out + (radius.ceil() as u32).max(1);
    let side = inset * 2 + 1;
    let [r, g, b, a] = colour.0;
    let mut data = Vec::with_capacity((side * side * 4) as usize);
    let half = side as f32 / 2.0;
    // The shape lies `out` in from every side.
    let flat = half - out as f32 - radius;
    for y in 0..side {
        for x in 0..side {
            let (qx, qy) = ((x as f32 + 0.5 - half).abs() - flat, (y as f32 + 0.5 - half).abs() - flat);
            // Below zero inside the shape, also when it has no round corners.
            let away = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius;
            let part = if away <= -1.0 {
                0.0
            } else {
                // Falls off quickly at first, and to nothing at the end.
                let rest = (1.0 - away.max(0.0) / size.max(0.5)).clamp(0.0, 1.0);
                rest * rest * (away + 1.0).min(1.0)
            };
            let alpha = a as f32 * part;
            let c = |v: u8| (v as f32 * alpha / 255.0).round() as u8;
            data.extend([c(b), c(g), c(r), alpha.round() as u8]);
        }
    }
    Halo { pixels: Pixels { width: side, height: side, data }, inset, out }
}

/// Grain to lay over a background: a tile that is put side by side. `strength` is in percent.
pub fn grain(strength: u32) -> Pixels {
    const SIDE: u32 = 128;
    // At full strength a speck still lets most of what is below through.
    let most = strength.min(100) * 72 / 100;
    let mut state = 0x9e37_79b9u32;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state >> 8
    };
    let specks = (0..SIDE * SIDE).flat_map(|_| {
        let (light, alpha) = (next() & 1 == 1, (next() % (most + 1)) as u8);
        // Multiplied already: a light speck is as strong as its alpha, a dark one is nothing.
        let v = if light { alpha } else { 0 };
        [v, v, v, alpha]
    });
    Pixels { width: SIDE, height: SIDE, data: specks.collect() }
}

/// The housing of Ace Rig's own keys as a frame of nine parts: a light line round a black rim,
/// with corners in steps. `unit` is the size of one step.
pub struct Frame {
    pub pixels: Pixels,
    /// How far each part reaches in from the outside.
    pub inset: u32,
    /// How far in the background begins. It lies under the rim, so its corners are not seen.
    pub under: u32,
}

pub fn cassette(unit: u32) -> Frame {
    const LINE: [u8; 4] = [0xa2, 0x9e, 0x9c, 0xff];
    const RIM: [u8; 4] = [0x0a, 0x08, 0x08, 0xff];
    // How far the outside is cut back in each row from the top, in steps, and the inside likewise.
    const OUTER: [u32; 3] = [3, 1, 1];
    const INNER: [u32; 2] = [2, 1];
    const THICK: u32 = 3;
    const CORNER: u32 = 6;
    let unit = unit.max(1);
    let steps = CORNER * 2 + 1;
    let cut = |cuts: &[u32], row: u32| cuts.get(row as usize).copied().unwrap_or(0);
    // Whether a step lies in a shape that is cut back at its corners.
    let inside = |cuts: &[u32], from: u32, x: u32, y: u32| {
        let (x, y) = (x.min(steps - 1 - x), y.min(steps - 1 - y));
        x >= from && y >= from && x - from >= cut(cuts, y - from) && y - from >= cut(cuts, x - from)
    };
    let side = steps * unit;
    let at = |x: u32, y: u32| {
        if !inside(&OUTER, 0, x, y) || inside(&INNER, THICK, x, y) {
            [0; 4]
        } else if inside(&OUTER, 1, x, y) {
            RIM
        } else {
            LINE
        }
    };
    let data = (0..side * side).flat_map(|i| at(i % side / unit, i / side / unit)).collect();
    Frame { pixels: Pixels { width: side, height: side, data }, inset: CORNER * unit, under: 2 * unit }
}

/// The colour a picture is remembered by: the strongest hue in it, or its middle grey when it has
/// none. None for a picture with nothing in it.
pub fn main_colour(p: &Pixels) -> Option<[u8; 3]> {
    const HUES: usize = 12;
    let mut sums = [[0f32; 4]; HUES + 1];
    for px in p.data.chunks_exact(4).filter(|px| px[3] > 128) {
        let whole = |v: u8| (v as f32 * 255.0 / px[3] as f32).min(255.0);
        let (r, g, b) = (whole(px[2]), whole(px[1]), whole(px[0]));
        let (high, low) = (r.max(g).max(b), r.min(g).min(b));
        let range = high - low;
        let hue = if range < 1.0 {
            0.0
        } else if high == r {
            ((g - b) / range).rem_euclid(6.0)
        } else if high == g {
            (b - r) / range + 2.0
        } else {
            (r - g) / range + 4.0
        };
        let add = |s: &mut [f32; 4], by: f32| [r, g, b, 1.0].iter().zip(s).for_each(|(v, s)| *s += v * by);
        // A strong colour counts more than a large pale sky, and black counts little.
        let strong = range / high.max(1.0) * (high / 255.0);
        add(&mut sums[(hue / 6.0 * HUES as f32) as usize % HUES], strong * strong);
        add(&mut sums[HUES], 1.0);
    }
    let all = sums[HUES];
    if all[3] == 0.0 {
        return None;
    }
    let best = sums[..HUES].iter().copied().fold([0f32; 4], |a, b| if b[3] > a[3] { b } else { a });
    // Less than this and the picture is as good as grey.
    let from = if best[3] > all[3] * 0.01 { best } else { all };
    Some([0, 1, 2].map(|i| (from[i] / from[3]).round() as u8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_multiplied_and_swapped() {
        let p = Pixels::from_rgba(2, 1, &[255, 128, 0, 128, 10, 20, 30, 255]).unwrap();
        assert_eq!(p.data, [0, 64, 128, 128, 30, 20, 10, 255]);
        assert!(Pixels::from_rgba(2, 1, &[0; 4]).is_none() && Pixels::from_rgba(0, 0, &[]).is_none());
        assert!(Pixels::from_png(b"not a picture").is_none());
    }

    #[test]
    fn an_old_icon_without_alpha_is_solid() {
        let p = Pixels::from_windows(1, 2, vec![1, 2, 3, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(p.data, [1, 2, 3, 255, 0, 0, 0, 255]);
        assert!(Pixels::from_windows(1, 1, vec![0; 4]).is_none());
    }

    #[test]
    fn a_soft_edge_from_windows_is_multiplied_once() {
        // Red at half strength, as icons come, beside a solid point and nothing.
        let p = Pixels::from_windows(3, 1, vec![0, 0, 255, 128, 9, 8, 7, 255, 0, 0, 0, 0]).unwrap();
        assert_eq!(p.data, [0, 0, 128, 128, 9, 8, 7, 255, 0, 0, 0, 0]);
        // One that is multiplied already, and is off by rounding, stays as it is.
        let done = vec![0, 0, 129, 128, 9, 8, 7, 255, 0, 0, 0, 0];
        assert_eq!(Pixels::from_windows(3, 1, done.clone()).unwrap().data, done);
    }

    #[test]
    fn a_shadow_fades_out_and_leaves_the_middle_free() {
        for radius in [0.0, 20.0] {
            let h = halo(24.0, radius, Colour([10, 20, 30, 200]));
            let side = h.pixels.width;
            assert_eq!(side, h.inset * 2 + 1);
            let alpha = |x: u32, y: u32| h.pixels.data[((y * side + x) * 4 + 3) as usize];
            let mid = side / 2;
            assert_eq!((alpha(mid, mid), alpha(0, 0)), (0, 0), "{radius}");
            // Strongest beside the shape, then always less.
            let beside = alpha(h.out - 1, mid);
            assert!(beside > 150, "{beside}");
            assert!((1..h.out).all(|x| alpha(x - 1, mid) <= alpha(x, mid)));
            // Premultiplied: no colour is stronger than its alpha.
            assert!(h.pixels.data.chunks_exact(4).all(|p| p[..3].iter().all(|v| *v <= p[3].max(1))));
        }
    }

    #[test]
    fn grain_is_even_and_as_strong_as_asked() {
        assert!(grain(0).data.iter().all(|v| *v == 0));
        let g = grain(100);
        assert_eq!(g, grain(100), "the same each time");
        assert!(g.data.chunks_exact(4).all(|p| p[3] <= 72 && (p[0] == p[3] || p[0] == 0)), "multiplied by its alpha");
        // As much light as dark, so the background keeps its colour.
        let (light, all) = g.data.chunks_exact(4).fold((0u32, 0u32), |(l, a), p| (l + p[0] as u32, a + p[3] as u32));
        assert!((light as f32 / all as f32 - 0.5).abs() < 0.03, "{light} of {all}");
    }

    #[test]
    fn the_cassette_has_stepped_corners_and_an_open_middle() {
        for unit in [1, 3] {
            let f = cassette(unit);
            let side = f.pixels.width;
            let at = |x: u32, y: u32| f.pixels.data[((y * side + x) * 4 + 3) as usize];
            assert_eq!(side, f.inset * 2 + unit);
            assert_eq!((at(0, 0), at(side - 1, side - 1), at(side / 2, side / 2)), (0, 0, 0));
            assert_eq!((at(side / 2, 0), at(0, side / 2), at(side / 2, side - 1)), (255, 255, 255));
            // Under the rim, so no corner of the background shows outside it.
            assert_eq!(at(f.under, f.under), 255);
            for y in 0..side {
                for x in 0..side {
                    assert_eq!(at(x, y), at(side - 1 - x, y));
                    assert_eq!(at(x, y), at(y, x));
                    // Below the rim and inside it there is nothing left open.
                    let within = x.min(side - 1 - x) >= f.under && y.min(side - 1 - y) >= f.under;
                    assert!(within || at(x, y) == 255 || x.min(side - 1 - x) < 3 * unit && y.min(side - 1 - y) < 3 * unit);
                }
            }
        }
    }

    #[test]
    fn a_png_says_how_large_it_is_before_it_is_unpacked() {
        let head = |w: u32, h: u32| [b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".as_slice(), &w.to_be_bytes(), &h.to_be_bytes()].concat();
        assert_eq!(png_size(&head(48, 60_000)), Some((48, 60_000)));
        assert!(Pixels::from_png(&head(60_000, 60_000)).is_none());
        assert!(!fits_in_memory((60_000, 60_000)) && !fits_in_memory((u32::MAX, u32::MAX)) && fits_in_memory((7680, 4320)));
        for other in [b"".as_slice(), b"\x89PNG\r\n\x1a\n", &head(1, 1)[..20], b"GIF89a, which is long enough to hold a size"] {
            assert_eq!(png_size(other), None);
        }
        let real = include_bytes!("../../icons/32x32.png");
        assert_eq!(png_size(real), Some((32, 32)));
        assert_eq!(Pixels::from_png(real).unwrap().width, 32);
    }
    #[test]
    fn a_picture_is_remembered_by_its_strongest_colour() {
        let of = |parts: &[(usize, [u8; 3])]| {
            let rgba: Vec<u8> = parts.iter().flat_map(|(n, c)| std::iter::repeat_n([c[0], c[1], c[2], 255], *n)).flatten().collect();
            main_colour(&Pixels::from_rgba((rgba.len() / 4) as u32, 1, &rgba).unwrap())
        };
        // A little red on much pale grey blue.
        assert_eq!(of(&[(90, [200, 205, 210]), (20, [220, 30, 30])]), Some([220, 30, 30]));
        assert_eq!(of(&[(10, [40, 40, 40]), (10, [60, 60, 60])]), Some([50, 50, 50]));
        assert_eq!(main_colour(&Pixels { width: 1, height: 1, data: vec![0; 4] }), None);
    }
}