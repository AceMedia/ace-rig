//! Pictures at the size they are shown at, and how much there really is to see in one.
//!
//! Windows and browsers hand out icons of 256 points that were once 16 and were only stretched.
//! `detail` finds those out, so that a better one can take their place, and `resized` brings a
//! picture to the very size it is drawn at.

use super::pixels::Pixels;

/// The size an app's picture is asked for: the largest that icons are made in.
pub const LARGEST: u32 = 256;

/// The sizes a picture may have been stretched from. Above these a stretched one looks well.
const STEPS: [u32; 6] = [16, 20, 24, 32, 48, 64];

/// Pictures that change their size are drawn anew only every so many points.
const STEP: u32 = 8;

/// The size a picture is drawn at to be shown at `shown`. At rest that is the very same, so
/// nothing is scaled any more. One that grows is drawn a little larger and scaled from there.
pub fn drawn(shown: f32) -> u32 {
    let near = shown.round();
    if near < 1.0 {
        1
    } else if (shown - near).abs() < 0.02 {
        near as u32
    } else {
        (shown.ceil() as u32).next_multiple_of(STEP)
    }
}

/// Which points of `from` make each of `to`, and how much of each: a cubic curve, as wide as the
/// step is when it gets smaller, so that none is left out.
fn shares(from: u32, to: u32) -> Vec<(usize, Vec<f32>)> {
    let step = from as f32 / to as f32;
    let wide = step.max(1.0);
    let curve = |x: f32| match x.abs() {
        x if x < 1.0 => (1.5 * x - 2.5) * x * x + 1.0,
        x if x < 2.0 => ((-0.5 * x + 2.5) * x - 4.0) * x + 2.0,
        _ => 0.0,
    };
    (0..to)
        .map(|i| {
            let mid = (i as f32 + 0.5) * step - 0.5;
            let first = (mid - 2.0 * wide).ceil().max(0.0) as usize;
            let last = ((mid + 2.0 * wide).floor() as usize).min(from as usize - 1);
            let mut parts: Vec<f32> = (first..=last).map(|n| curve((n as f32 - mid) / wide)).collect();
            let sum: f32 = parts.iter().sum();
            parts.iter_mut().for_each(|p| *p /= sum);
            (first, parts)
        })
        .collect()
}

/// A picture at another size.
pub fn resized(p: &Pixels, width: u32, height: u32) -> Pixels {
    let (width, height) = (width.max(1), height.max(1));
    if (width, height) == (p.width, p.height) {
        return p.clone();
    }
    // Across first, then down.
    let mut rows = vec![[0f32; 4]; (width * p.height) as usize];
    let across = shares(p.width, width);
    for (from, to) in p.data.chunks_exact(p.width as usize * 4).zip(rows.chunks_exact_mut(width as usize)) {
        for ((first, parts), out) in across.iter().zip(to) {
            for (share, px) in parts.iter().zip(from[first * 4..].chunks_exact(4)) {
                (0..4).for_each(|c| out[c] += share * px[c] as f32);
            }
        }
    }
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    let mut line = vec![[0f32; 4]; width as usize];
    for (first, parts) in shares(p.height, height) {
        line.fill([0.0; 4]);
        for (share, row) in parts.iter().zip(rows[first * width as usize..].chunks_exact(width as usize)) {
            for (out, px) in line.iter_mut().zip(row) {
                (0..4).for_each(|c| out[c] += share * px[c]);
            }
        }
        for px in &line {
            // The curve goes a little too far at a hard edge. No colour may be above its alpha.
            let alpha = px[3].round().clamp(0.0, 255.0);
            data.extend([0, 1, 2].map(|c| px[c].round().clamp(0.0, alpha) as u8));
            data.push(alpha as u8);
        }
    }
    Pixels { width, height, data }
}

/// A picture no larger than `most`, for keeping.
pub fn within(p: Pixels, most: u32) -> Pixels {
    let side = p.width.max(p.height);
    if side <= most {
        return p;
    }
    let part = |v: u32| (v as f32 * most as f32 / side as f32).round() as u32;
    resized(&p, part(p.width), part(p.height))
}

/// Asked for a large icon of a program that only has small ones, Windows puts the small one in
/// the middle of a large thin frame. This is what is in the frame, as large as it was made, and
/// any other picture as it is.
pub fn unframed(p: Pixels) -> Pixels {
    let side = p.width;
    if side != p.height || side < 128 {
        return p;
    }
    let (line, middle) = (side / 25, side * 90 / 256);
    let seen = |x: u32, y: u32| p.data[((y * side + x) * 4 + 3) as usize] > 0;
    // The frame has all four sides, so a line from any edge to the middle crosses it.
    let half = side / 2;
    let framed = [(0..line).any(|n| seen(n, half)), (0..line).any(|n| seen(side - 1 - n, half)), (0..line).any(|n| seen(half, n)), (0..line).any(|n| seen(half, side - 1 - n))];
    if framed.contains(&false) {
        return p;
    }
    let mut reach = 0;
    for y in 0..side {
        for x in 0..side {
            let inside = x.min(y).min(side - 1 - x).min(side - 1 - y);
            if inside < line || !seen(x, y) {
                continue;
            }
            if inside < middle {
                return p;
            }
            reach = reach.max(half - inside);
        }
    }
    if reach == 0 {
        return p;
    }
    let own = [32, 48, 64].into_iter().find(|s| reach * 2 <= *s).unwrap_or(side - middle * 2);
    let from = (side - own) / 2;
    let data = (from..from + own).flat_map(|y| p.data[((y * side + from) * 4) as usize..][..(own * 4) as usize].iter().copied()).collect();
    Pixels { width: own, height: own, data }
}

/// How far apart two pictures of one size are, in parts of how much there is to see in the first.
fn apart(a: &Pixels, b: &Pixels) -> f32 {
    let mut mean = [0f64; 4];
    let count = (a.width * a.height).max(1) as f64;
    a.data.chunks_exact(4).for_each(|p| (0..4).for_each(|c| mean[c] += p[c] as f64 / count));
    let (mut off, mut all) = (0f64, 0f64);
    for (p, q) in a.data.chunks_exact(4).zip(b.data.chunks_exact(4)) {
        for c in 0..4 {
            off += (p[c] as f64 - q[c] as f64).powi(2);
            all += (p[c] as f64 - mean[c]).powi(2);
        }
    }
    if all <= 0.0 { 0.0 } else { (off / all).sqrt() as f32 }
}

/// How many points across there really are in a picture: less than its width when it was made
/// larger from a small one. Such a picture loses nothing by being made that small again.
pub fn detail(p: &Pixels) -> u32 {
    /// Less than this is what rounding and another way of stretching make of it.
    const SAME: f32 = 0.06;
    let side = p.width.max(p.height);
    let lossless = |n: u32| {
        let (w, h) = ((p.width * n).div_ceil(side), (p.height * n).div_ceil(side));
        apart(p, &resized(&resized(p, w, h), p.width, p.height)) < SAME
    };
    // Something smaller than twice its size is not worth the name of stretched.
    STEPS.into_iter().filter(|n| n * 2 <= side).find(|n| lossless(*n)).unwrap_or(side)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A red key with a white sign on nothing, as web apps have them, with hard edges.
    pub fn key(side: u32) -> Pixels {
        let part = |v: u32| (v as f32 + 0.5) / side as f32;
        let at = |x: f32, y: f32| match () {
            _ if (0.4..0.4 + 0.3 * (1.0 - (y - 0.5).abs() / 0.18)).contains(&x) && (y - 0.5).abs() < 0.18 => [255, 255, 255, 255],
            _ if (0.05..0.95).contains(&x) && (0.2..0.8).contains(&y) => [30, 10, 250, 255],
            _ => [0; 4],
        };
        Pixels { width: side, height: side, data: (0..side * side).flat_map(|i| at(part(i % side), part(i / side))).collect() }
    }

    fn alpha(p: &Pixels, x: u32, y: u32) -> u8 {
        p.data[((y * p.width + x) * 4 + 3) as usize]
    }

    #[test]
    fn a_picture_at_rest_is_drawn_at_its_very_size() {
        assert_eq!([drawn(32.0), drawn(47.999), drawn(37.0), drawn(16.0)], [32, 48, 37, 16]);
        // One that grows takes a few sizes on its way and never one below what is seen.
        assert_eq!([drawn(32.4), drawn(39.9), drawn(40.3), drawn(51.2)], [40, 40, 48, 56]);
        assert!((1..2000).map(|n| n as f32 * 0.13).all(|v| drawn(v) as f32 >= v - 0.03));
        assert_eq!(drawn(0.0), 1);
    }

    #[test]
    fn resizing_keeps_what_there_is_and_stays_multiplied() {
        let big = key(256);
        for (w, h) in [(16, 16), (32, 32), (51, 51), (40, 20), (300, 300)] {
            let small = resized(&big, w, h);
            assert_eq!((small.width, small.height, small.data.len()), (w, h, (w * h * 4) as usize));
            assert!(small.data.chunks_exact(4).all(|p| p[..3].iter().all(|v| *v <= p[3])), "{w}");
            // The key is there, solid, and nothing is above it.
            assert_eq!((alpha(&small, w / 5, h / 2), alpha(&small, w / 2, 0)), (255, 0), "{w}");
        }
        assert_eq!(resized(&big, 256, 256), big);
        // One colour stays that colour.
        let flat = Pixels { width: 7, height: 5, data: [10, 20, 30, 200].repeat(35) };
        assert_eq!(resized(&flat, 3, 9).data, [10, 20, 30, 200].repeat(27));
    }

    #[test]
    fn no_line_is_lost_when_a_picture_gets_much_smaller() {
        // Lines one point wide with one clear between them, eight times smaller: half of each.
        let data = (0..256u32 * 256).flat_map(|i| [if i % 2 == 0 { 255 } else { 0 }; 4]).collect();
        let small = resized(&Pixels { width: 256, height: 256, data }, 32, 32);
        let inner = (2..30).flat_map(|y| (2..30).map(move |x| (x, y)));
        assert!(inner.clone().all(|(x, y)| (120..=136).contains(&alpha(&small, x, y))), "{:?}", inner.map(|(x, y)| alpha(&small, x, y)).max());
    }

    #[test]
    fn a_stretched_picture_is_found_out() {
        assert_eq!(detail(&key(256)), 256);
        assert_eq!(detail(&key(144)), 144);
        for from in [16, 32, 48] {
            let stretched = resized(&key(from), 256, 256);
            assert!((16..=from * 2).contains(&detail(&stretched)), "{from}: {}", detail(&stretched));
        }
        assert_eq!(detail(&key(32)), 32, "small, but not stretched");
        // Nothing to see is no reason to fall over.
        assert_eq!(detail(&Pixels { width: 256, height: 256, data: vec![0; 256 * 256 * 4] }), 16);
    }

    #[test]
    fn a_small_icon_is_taken_out_of_windows_frame() {
        let put = |side: u32, small: &Pixels, frame: bool| {
            let from = (side - small.width) / 2;
            let data = (0..side * side).flat_map(|i| {
                let (x, y) = (i % side, i / side);
                let edge = x.min(y).min(side - 1 - x).min(side - 1 - y);
                match (x.checked_sub(from), y.checked_sub(from)) {
                    (Some(x), Some(y)) if x < small.width && y < small.width => small.data[((y * small.width + x) * 4) as usize..][..4].try_into().unwrap(),
                    _ if frame && (1..4).contains(&edge) => [200; 4],
                    _ => [0; 4],
                }
            });
            Pixels { width: side, height: side, data: data.collect() }
        };
        for own in [32, 48] {
            assert_eq!(unframed(put(256, &key(own), true)), key(own));
            // Without a frame it is an icon with much room around it, and stays that.
            assert_eq!(unframed(put(256, &key(own), false)).width, 256);
        }
        for whole in [key(256), put(256, &key(200), true), key(48)] {
            assert_eq!(unframed(whole.clone()), whole);
        }
        // A frame with nothing in it.
        let empty = put(256, &Pixels { width: 2, height: 2, data: vec![0; 16] }, true);
        assert_eq!(unframed(empty.clone()), empty);
    }

    #[test]
    fn a_picture_is_kept_no_larger_than_needed() {
        let wide = Pixels { width: 400, height: 100, data: vec![255; 160_000] };
        let kept = within(wide, 100);
        assert_eq!((kept.width, kept.height), (100, 25));
        assert_eq!(within(key(48), 100).width, 48);
    }
}