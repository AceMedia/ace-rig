//! The sign of the Recycle Bin, drawn here as the Start key's is: light or dark, with a thin line
//! of the other tone around it, so that it is seen on a tile whose colours go round. The tile
//! itself is the Start key's own.
//!
//! Empty it is a line round nothing, and the tile's colours are seen in it. Full it is solid,
//! with its lid pushed up by what is in it.

use super::pixels::Pixels;

/// How far a point is outside a shape, below zero inside it.
type Shape = Box<dyn Fn(f32, f32) -> f32>;

/// A box with round corners by its middle and half its size, turned by `turn` degrees.
fn slab(mid: (f32, f32), half: (f32, f32), round: f32, turn: f32) -> Shape {
    let (sin, cos) = turn.to_radians().sin_cos();
    Box::new(move |x, y| {
        let (x, y) = (x - mid.0, y - mid.1);
        let (x, y) = (x * cos + y * sin, y * cos - x * sin);
        let (qx, qy) = (x.abs() - half.0 + round, y.abs() - half.1 + round);
        qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - round
    })
}

/// The body of the bin, narrower at its foot, `by` smaller all round.
fn body(top: f32, by: f32) -> Shape {
    const FOOT: f32 = 0.88;
    const ROUND: f32 = 0.05;
    let (top, foot) = (top + by + ROUND, FOOT - by - ROUND);
    let half = move |y: f32| 0.29 - 0.12 * (y - 0.32) - by - ROUND;
    Box::new(move |x, y| {
        // Its sides lean so little that the way out is as good as straight across.
        let (qx, qy) = ((x - 0.5).abs() - half(y.clamp(top, foot)), (top - y).max(y - foot));
        qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - ROUND
    })
}

fn both(all: Vec<Shape>) -> Shape {
    Box::new(move |x, y| all.iter().map(|s| s(x, y)).fold(f32::MAX, f32::min))
}

fn without(a: Shape, b: Shape) -> Shape {
    Box::new(move |x, y| a(x, y).max(-b(x, y)))
}

/// The whole sign on a square of 1 by 1.
fn shape(full: bool) -> Shape {
    const LINE: f32 = 0.085;
    if full {
        let slot = |x: f32| slab((x, 0.67), (0.032, 0.115), 0.032, 0.0);
        let solid = without(body(0.45, 0.0), both(vec![slot(0.41), slot(0.59)]));
        // Two squares, the sign of Start's, look out from under the lid.
        let things = [slab((0.36, 0.33), (0.085, 0.085), 0.015, -14.0), slab((0.6, 0.315), (0.085, 0.085), 0.015, 11.0)];
        let lid = [slab((0.5, 0.155), (0.33, 0.042), 0.03, -9.0)];
        both([solid].into_iter().chain(things).chain(lid).collect())
    } else {
        let open = without(body(0.32, 0.0), body(0.32 - LINE, LINE));
        both(vec![open, slab((0.5, 0.245), (0.35, 0.045), 0.035, 0.0), slab((0.5, 0.155), (0.12, 0.05), 0.035, 0.0)])
    }
}

pub fn mark(side: u32, full: bool, light: bool) -> Pixels {
    let shape = shape(full);
    // The same tones and the same line as the Start sign has.
    let (ink, other): (f32, f32) = if light { (0xf3 as f32, 16.0) } else { (0x12 as f32, 245.0) };
    let line = (side as f32 / 40.0).max(1.0);
    let mut data = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let part = |v: u32| (v as f32 + 0.5) / side as f32;
            let away = shape(part(x), part(y)) * side as f32;
            let within = |reach: f32| (reach + 0.5 - away).clamp(0.0, 1.0);
            let solid = within(0.0);
            // The line, then less than half as much once more, under the sign itself.
            let round = 0.25 * within(line * 2.0) + 0.35 * within(line);
            let alpha = solid + round * (1.0 - solid);
            let v = (ink * solid + other * round * (1.0 - solid)).round() as u8;
            data.extend([v, v, v, (alpha * 255.0).round() as u8]);
        }
    }
    Pixels { width: side, height: side, data }
}
#[cfg(test)]
mod tests {
    use super::super::scene::{Back, Start, WINDOWS};
    use super::super::sharp::resized;
    use super::*;
    use crate::colour::contrast;

    fn at(p: &Pixels, x: f32, y: f32) -> [u8; 4] {
        let on = |v: f32| (v * p.width as f32) as u32;
        p.data[((on(y) * p.width + on(x)) * 4) as usize..][..4].try_into().unwrap()
    }

    #[test]
    fn empty_is_open_and_full_is_solid_with_something_on_top() {
        for (light, ink) in [(true, 0xf3), (false, 0x12)] {
            let (empty, full) = (mark(96, false, light), mark(96, true, light));
            let solid = [ink, ink, ink, 255];
            // The sides and the foot of the bin are there either way.
            for p in [&empty, &full] {
                for (x, y) in [(0.29, 0.6), (0.71, 0.6), (0.5, 0.84)] {
                    assert_eq!(at(p, x, y), solid, "{light} {x} {y}");
                }
                assert!([(0.02, 0.02), (0.98, 0.98), (0.02, 0.6)].iter().all(|(x, y)| at(p, *x, *y)[3] == 0));
                assert!(p.data.chunks_exact(4).all(|c| c[0] <= c[3] && c[0] == c[1] && c[1] == c[2]), "multiplied, and no colour");
            }
            // Its middle is clear when it is empty, so the tile is seen in it.
            assert_eq!((at(&empty, 0.5, 0.55)[3], at(&full, 0.5, 0.55)), (0, solid));
            // Things look out between the lid and the bin only when there are any.
            assert_eq!((at(&full, 0.36, 0.33), at(&full, 0.6, 0.31)), (solid, solid));
            let much = |p: &Pixels| p.data.chunks_exact(4).filter(|c| c[..] == solid).count();
            assert!(much(&full) as f32 > much(&empty) as f32 * 1.2, "{} {}", much(&full), much(&empty));
        }
    }

    #[test]
    fn the_two_are_told_apart_at_the_smallest_size() {
        // On a strip of 16 the sign on its tile is this small.
        let small = |full| resized(&mark(64, full, false), 12, 12);
        let (empty, full) = (small(false), small(true));
        let off = empty.data.chunks_exact(4).zip(full.data.chunks_exact(4)).filter(|(a, b)| a[3].abs_diff(b[3]) > 80).count();
        assert!(off >= 12, "{off} of 144");
    }

    #[test]
    fn there_is_a_line_of_the_other_tone_around_it() {
        for full in [false, true] {
            for (light, ink) in [(true, 255u32), (false, 0)] {
                let p = mark(96, full, light);
                // Over the worst there is for it, the same tone as itself.
                let over = |c: [u8; 4]| [(c[0] as u32 + ink * (255 - c[3] as u32) / 255) as u8; 3];
                // Just outside its left side, and well inside that.
                let row = |x: u32| -> [u8; 4] { p.data[((58 * 96 + x) * 4) as usize..][..4].try_into().unwrap() };
                let edge = (0..96).find(|x| row(*x)[3] == 255 && row(*x + 1)[3] == 255).unwrap();
                let (sign, line) = (over(row(edge + 2)), over(row(edge - 2)));
                assert!(contrast(sign, line) > 2.5, "{full} {light}: {sign:?} beside {line:?}");
            }
        }
    }

    /// Both on the tile as it is at the start of a turn, and at the sizes they are shown at. With
    /// `BIN_PICTURE` set to a file name it is kept as a PNG.
    #[test]
    fn stands_out_from_its_tile() {
        let look = Start { back: Back::Windows, turn_ms: 0, light: None, radius: 0 };
        assert_eq!(look.back, Back::Windows);
        let light = super::super::ink::light_on(&WINDOWS);
        let sizes = [256u32, 96, 48, 32, 16];
        let (wide, high) = (2 * (256 + 16), sizes.iter().map(|s| s + 16).sum::<u32>());
        let mut sheet = vec![[0x20u8, 0x22, 0x26, 255]; (wide * high) as usize];
        let mut top = 8;
        for side in sizes {
            let edge = (side as f32 * 0.14).round() as u32;
            for full in [false, true] {
                let sign = resized(&mark(256, full, light), side - edge * 2, side - edge * 2);
                let left = 8 + full as u32 * (256 + 16);
                let corner = slab((0.5, 0.5), (0.5, 0.5), 0.25, 0.0);
                for y in 0..side {
                    for x in 0..side {
                        let (u, v) = ((x as f32 + 0.5) / side as f32, (y as f32 + 0.5) / side as f32);
                        let inside = (0.5 - corner(u, v) * side as f32).clamp(0.0, 1.0);
                        // The two blends of `paint`, one over the other.
                        let (one, two) = ((u + v) / 2.0, (1.0 - u + v) / 2.0);
                        let (c, a) = if two < 0.5 { (WINDOWS[1], 1.0 - two * 2.0) } else { (WINDOWS[3], two * 2.0 - 1.0) };
                        let mut px = [0, 1, 2].map(|n| (WINDOWS[0][n] as f32 * (1.0 - one) + WINDOWS[2][n] as f32 * one) * (1.0 - a) + c[n] as f32 * a);
                        if let (Some(sx), Some(sy)) = (x.checked_sub(edge), y.checked_sub(edge)) {
                            if sx < sign.width && sy < sign.width {
                                let s = &sign.data[((sy * sign.width + sx) * 4) as usize..][..4];
                                px = px.map(|p| s[0] as f32 + p * (1.0 - s[3] as f32 / 255.0));
                            }
                        }
                        let to = &mut sheet[((top + y) * wide + left + x) as usize];
                        (0..3).for_each(|n| to[n] = (px[n] * inside + to[n] as f32 * (1.0 - inside)).round() as u8);
                    }
                }
                // The side of the bin beside the tile next to it.
                let near = |u: f32, v: f32| sheet[((top + (v * side as f32) as u32) * wide + left + (u * side as f32) as u32) as usize];
                let (on, off) = (near(0.346, 0.57), near(0.1, 0.57));
                assert!(side < 48 || contrast([on[0], on[1], on[2]], [off[0], off[1], off[2]]) > 4.5, "{side} {full}: {on:?} on {off:?}");
            }
            top += side + 16;
        }
        if let Ok(to) = std::env::var("BIN_PICTURE") {
            std::fs::write(to, crate::debug_link::png(wide, high, &sheet.concat())).unwrap();
        }
    }
}