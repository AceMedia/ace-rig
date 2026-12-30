//! The Recycle Bin, drawn here: a can with a lid, a rolled rim, ribs and two handles. The bin is
//! the shape itself, with nothing behind it. The colours of the Start key go round in it, so it
//! comes in parts that lie on each other: a line around it, the shape the colours are seen
//! through, and the light and shade on them. In one flat colour it is a single picture.
//!
//! It is drawn anew for every size, with its rims and sides on whole pixels. Small ones have less
//! on them: no ribs and handles under 20 pixels, and nothing fine under 40.

use super::pixels::Pixels;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// Solid where the bin is.
    Fill,
    /// White and black over it, more or less clear.
    Relief,
    DarkLine,
    LightLine,
    /// All of it in one tone, with the line and with its ribs cut out.
    Light,
    Dark,
}

const PARTS: [(Part, [&str; 2]); 6] = [
    (Part::Fill, ["mark:bin:fill", "mark:bin:full:fill"]),
    (Part::Relief, ["mark:bin:relief", "mark:bin:full:relief"]),
    (Part::DarkLine, ["mark:bin:line:dark", "mark:bin:full:line:dark"]),
    (Part::LightLine, ["mark:bin:line", "mark:bin:full:line"]),
    (Part::Light, ["mark:bin", "mark:bin:full"]),
    (Part::Dark, ["mark:bin:dark", "mark:bin:full:dark"]),
];

/// The name a part goes by among the pictures.
pub fn name(part: Part, full: bool) -> &'static str {
    PARTS[part as usize].1[full as usize]
}

pub fn part_of(name: &str) -> Option<(Part, bool)> {
    PARTS.iter().find_map(|(part, names)| names.iter().position(|n| *n == name).map(|full| (*part, full == 1)))
}

/// The whole drawing is 1 by 1.
struct Shape {
    /// How far a point is outside, below zero inside.
    away: Box<dyn Fn(f32, f32) -> f32>,
    /// Left, top, right and bottom of a box that has all of it, so that the rest of the drawing
    /// need not ask: it is made between two frames of a dock that grows.
    all: [f32; 4],
}
type Point = (f32, f32);

fn shape(all: [f32; 4], away: impl Fn(f32, f32) -> f32 + 'static) -> Shape {
    Shape { away: Box::new(away), all }
}

/// One thing drawn, over what is there already.
enum Step {
    /// How light it is: 0 is the colour itself, 1 white and -1 black.
    Lay(Shape, f32),
    /// Takes away what is there, for a gap.
    Cut(Shape),
}
use Step::{Cut, Lay};

/// A box by its left, top, right and bottom.
fn block(l: f32, t: f32, r: f32, b: f32, round: f32) -> Shape {
    let (mid, half) = (((l + r) / 2.0, (t + b) / 2.0), ((r - l) / 2.0, (b - t) / 2.0));
    let round = round.min(half.0).min(half.1);
    shape([l, t, r, b], move |x, y| {
        let (qx, qy) = ((x - mid.0).abs() - half.0 + round, (y - mid.1).abs() - half.1 + round);
        qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - round
    })
}

/// A shape with straight sides that bulges everywhere, its corners in clockwise order.
fn sides(corners: &[Point], round: f32) -> Shape {
    let n = corners.len();
    let way = |i: usize| {
        let (a, b) = (corners[i % n], corners[(i + 1) % n]);
        let (x, y) = (b.0 - a.0, b.1 - a.1);
        let len = x.hypot(y);
        (x / len, y / len)
    };
    // Each corner goes in by the rounding, which is added again all round.
    let inner: Vec<Point> = (0..n)
        .map(|i| {
            let (a, b, at) = (way(i + n - 1), way(i), corners[i]);
            let (p, q) = ((at.0 - a.1 * round, at.1 + a.0 * round), (at.0 - b.1 * round, at.1 + b.0 * round));
            let t = ((q.0 - p.0) * b.1 - (q.1 - p.1) * b.0) / (a.0 * b.1 - a.1 * b.0);
            (p.0 + a.0 * t, p.1 + a.1 * t)
        })
        .collect();
    let ends = corners.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |a, c| [a[0].min(c.0), a[1].min(c.1), a[2].max(c.0), a[3].max(c.1)]);
    shape(ends, move |x, y| {
        let (mut near, mut inside) = (f32::MAX, true);
        for (i, a) in inner.iter().enumerate() {
            let b = inner[(i + 1) % inner.len()];
            let (vx, vy, px, py) = (b.0 - a.0, b.1 - a.1, x - a.0, y - a.1);
            let t = ((px * vx + py * vy) / (vx * vx + vy * vy)).clamp(0.0, 1.0);
            near = near.min((px - vx * t).hypot(py - vy * t));
            inside &= vx * py - vy * px >= 0.0;
        }
        (if inside { -near } else { near }) - round
    })
}

/// The upper half of an ellipse.
fn dome(wide: f32, high: f32) -> Shape {
    shape([-wide, -high, wide, 0.004], move |x, y| {
        let (k, slope) = ((x / wide).hypot(y / high), (x / wide / wide).hypot(y / high / high).max(1e-6));
        (k * (k - 1.0) / slope).max(y - 0.004)
    })
}

fn both(a: Shape, b: Shape) -> Shape {
    let (p, q) = (a.all, b.all);
    shape([p[0].min(q[0]), p[1].min(q[1]), p[2].max(q[2]), p[3].max(q[3])], move |x, y| (a.away)(x, y).min((b.away)(x, y)))
}

fn without(a: Shape, b: Shape) -> Shape {
    shape(a.all, move |x, y| (a.away)(x, y).max(-(b.away)(x, y)))
}

/// The part of a shape above a line, or below it.
fn above(a: Shape, line: f32) -> Shape {
    shape(a.all, move |x, y| (a.away)(x, y).max(y - line))
}

fn below(a: Shape, line: f32) -> Shape {
    shape(a.all, move |x, y| (a.away)(x, y).max(line - y))
}

/// A little larger all round.
fn wider(a: Shape, by: f32) -> Shape {
    let [l, t, r, b] = a.all;
    shape([l - by, t - by, r + by, b + by], move |x, y| (a.away)(x, y) - by)
}

/// Turned by so many degrees, made larger or smaller, and put at a place.
fn placed(a: Shape, at: Point, turn: f32, scale: f32) -> Shape {
    let (sin, cos) = turn.to_radians().sin_cos();
    let [l, t, r, b] = a.all;
    let ends = [(l, t), (r, t), (l, b), (r, b)].map(|(x, y)| (at.0 + (x * cos - y * sin) * scale, at.1 + (x * sin + y * cos) * scale));
    let all = ends.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |a, c| [a[0].min(c.0), a[1].min(c.1), a[2].max(c.0), a[3].max(c.1)]);
    shape(all, move |x, y| {
        let (x, y) = ((x - at.0) / scale, (y - at.1) / scale);
        (a.away)(x * cos + y * sin, y * cos - x * sin) * scale
    })
}

/// How light the rims are, and how dark what lies in the shade.
const RIM: f32 = 0.3;
const RIB: f32 = -0.42;
const SHADED: f32 = -0.12;

/// The drawing for one size, from the back to the front.
fn steps(side: u32, full: bool) -> Vec<Step> {
    let px = side as f32;
    let at = |v: f32| (v * px).round() / px;
    let wide = |v: f32| (v * px).round().max(1.0) / px;
    let (small, fine) = (side < 20, side >= 40);

    let (gap, top, foot, rim) = (wide(0.026), at(0.4), at(0.945), wide(0.07));
    let left = at(if small { 0.12 } else { 0.18 });
    let right = 1.0 - left;
    let body_left = left + wide(0.028);
    // How much narrower the body is at its foot.
    let lean = if fine { 0.062 } else { wide(0.05) };
    let body = || below(sides(&[(body_left, top), (1.0 - body_left, top), (1.0 - body_left - lean, foot), (body_left + lean, foot)], if small { 0.05 } else { 0.035 }), top + rim / 2.0);

    let mut all = Vec::new();
    if fine {
        let t = wide(0.044);
        let ring = |mid: f32| without(block(mid - 0.078, 0.512, mid + 0.078, 0.688, 0.045), block(mid - 0.078 + t, 0.512 + t, mid + 0.078 - t, 0.688 - t, 0.018));
        let out = 0.5 - left + 0.018;
        all.extend([Lay(both(ring(0.5 - out), ring(0.5 + out)), SHADED), Cut(wider(body(), gap * 0.7))]);
    } else if !small {
        let (from, to, t) = (at(0.52), at(0.68), wide(0.06));
        all.push(Lay(both(block(left - t, from, left + t, to, 0.02), block(right - t, from, right + t, to, 0.02)), SHADED));
    }
    all.push(Lay(body(), 0.0));
    if !small {
        // As many pixels wide as leave the same on both sides of the middle one.
        let odd = side % 2;
        let mut rib = (px * 0.062).round() as u32;
        if side < 64 {
            rib = if rib % 2 == odd { rib } else { rib + 1 }.max(2 - odd);
        }
        let rib = rib as f32 / px;
        let (places, apart): (&[f32], f32) = match side {
            0..28 => (&[-1.0, 1.0], at(0.12)),
            28..64 => (&[-1.0, 0.0, 1.0], at(0.15)),
            _ => (&[-1.0, 0.0, 1.0], 0.15),
        };
        let (from, to) = (top + rim + wide(0.075), at(foot - wide(0.07) - wide(0.055)));
        for i in places {
            // They lean as the sides do, where there are enough pixels for that.
            let (mid, k) = (0.5 + i * apart, if side < 64 { 0.0 } else { -i * 0.017 });
            let round = if side < 64 { 0.006 } else { rib * 0.45 };
            all.push(Lay(sides(&[(mid - rib / 2.0 - k, from), (mid + rib / 2.0 - k, from), (mid + rib / 2.0 + k, to), (mid - rib / 2.0 + k, to)], round), RIB));
        }
        let in_by = body_left + lean - wide(0.02);
        all.push(Lay(block(in_by, foot - wide(0.055), 1.0 - in_by, foot, 0.03), RIM));
    }

    // The lid, with the middle of its lower rim's top at 0, 0.
    let brim = wide(0.06);
    let half = 0.5 - left + wide(0.035);
    let lid = |mid: Point, turn: f32, scale: f32| {
        const HIGH: f32 = 0.165;
        let t = wide(0.045);
        let knob = if small { block(-0.09, -HIGH - 0.055, 0.09, -HIGH + 0.05, 0.02) } else { without(block(-0.088, -HIGH - 0.07, 0.088, -HIGH + 0.05, 0.045), block(-0.088 + t, -HIGH - 0.07 + t, 0.088 - t, -HIGH + 0.05, 0.014)) };
        let mut parts = vec![(knob, if small { 0.0 } else { SHADED }), (dome(half - 0.035, HIGH), 0.0)];
        if fine {
            parts.push((sides(&[(-0.215, -0.03), (-0.135, -0.125), (-0.105, -0.125), (-0.16, -0.03)], 0.012), 0.35));
        }
        parts.push((block(-half, 0.0, half, brim, 0.03), RIM));
        parts.into_iter().map(move |(s, tone)| (placed(s, mid, turn, scale), tone)).collect::<Vec<_>>()
    };
    if full {
        // What is in it stands behind the rim.
        let mut pile = |corners: &[Point], round: f32, tone: f32, folds: &[(&[Point], f32)]| {
            let part = |c: &[Point], r: f32| above(sides(c, r), top + rim / 2.0);
            all.extend([Cut(wider(part(corners, round), if fine { 0.012 } else { 0.0 })), Lay(part(corners, round), tone)]);
            all.extend(folds.iter().map(|(c, tone)| Lay(part(c, 0.003), *tone)));
        };
        let (mid, turn, scale) = if fine {
            pile(&[(0.215, 0.46), (0.225, 0.345), (0.3, 0.3), (0.46, 0.3), (0.53, 0.36), (0.53, 0.46)], 0.02, 0.45, &[(&[(0.3, 0.3), (0.46, 0.3), (0.39, 0.352)], 0.62)]);
            // A sheet with its corner folded.
            pile(&[(0.485, 0.46), (0.545, 0.175), (0.668, 0.201), (0.735, 0.292), (0.7, 0.46)], 0.006, 0.86, &[(&[(0.668, 0.201), (0.735, 0.292), (0.648, 0.273)], 0.45)]);
            // One that is crumpled up.
            pile(&[(0.655, 0.46), (0.655, 0.372), (0.7, 0.318), (0.775, 0.322), (0.815, 0.375), (0.805, 0.46)], 0.014, 0.62, &[(&[(0.7, 0.318), (0.775, 0.322), (0.735, 0.372)], 0.82), (&[(0.735, 0.372), (0.815, 0.375), (0.805, 0.46), (0.755, 0.46)], 0.4)]);
            ((0.375, 0.225), -24.0, 0.84)
        } else {
            pile(&[(0.22, 0.5), (0.24, 0.34), (0.36, 0.32), (0.42, 0.5)], 0.02, 0.5, &[]);
            pile(&[(0.64, 0.5), (0.65, 0.31), (0.72, 0.27), (0.8, 0.31), (0.79, 0.5)], 0.02, 0.5, &[]);
            pile(&[(at(0.4), 0.5), (0.47, 0.2), (0.66, 0.24), (0.64, 0.5)], 0.01, 0.8, &[]);
            ((0.4, 0.235), -21.0, 0.86)
        };
        let whole = lid(mid, turn, scale).into_iter().map(|p| p.0).reduce(both);
        all.extend(whole.map(|s| Cut(wider(s, gap))));
        all.extend(lid(mid, turn, scale).into_iter().map(|(s, tone)| Lay(s, tone)));
    } else {
        all.extend(lid((0.5, top - gap - brim), 0.0, 1.0).into_iter().map(|(s, tone)| Lay(s, tone)));
    }
    all.push(Lay(block(left, top, right, top + rim, rim / 2.0), RIM));
    all
}

/// The bin at one size, before it is taken apart.
pub struct Drawing {
    pub side: u32,
    pub full: bool,
    /// For each pixel how solid it is, how light times that, how solid without the ribs, and how
    /// solid the line around it is.
    data: Vec<[f32; 4]>,
}

pub fn draw(side: u32, full: bool) -> Drawing {
    let side = side.max(1);
    let steps = steps(side, full);
    let px = side as f32;
    // The line goes round softly: most of it in its first width, and a trace in the second.
    let line = (px / 72.0).max(1.0);
    let fine = if side < 40 { 2 } else { 1 };
    // Further away than this nothing is seen of a shape or its line.
    let near_by = (line * 2.0 + 2.0) / px;
    let mut data = Vec::with_capacity((side * side) as usize);
    for y in 0..side {
        for x in 0..side {
            let mut sum = [0.0f32; 4];
            for n in 0..fine * fine {
                let part = |v: u32, n: u32| (v as f32 + (n as f32 + 0.5) / fine as f32) / px;
                let (u, v) = (part(x, n % fine), part(y, n / fine));
                let (mut solid, mut light, mut flat, mut near) = (0.0f32, 0.0f32, 0.0f32, f32::MAX);
                for step in &steps {
                    let (Lay(s, _) | Cut(s)) = step;
                    let [l, t, r, b] = s.all;
                    if u < l - near_by || u > r + near_by || v < t - near_by || v > b + near_by {
                        continue;
                    }
                    let away = (s.away)(u, v) * px;
                    let cover = (0.5 - away * fine as f32).clamp(0.0, 1.0);
                    let rest = 1.0 - cover;
                    (solid, light, flat) = (solid * rest, light * rest, flat * rest);
                    match step {
                        Cut(_) => near = near.max(-away),
                        Lay(_, tone) => {
                            near = near.min(away);
                            (solid, light) = (solid + cover, light + cover * tone);
                            if *tone > RIB {
                                flat += cover;
                            }
                        }
                    }
                }
                let within = |reach: f32| (reach + 0.5 - near).clamp(0.0, 1.0);
                let round = 0.48 * within(line) + 0.14 * within(line * 2.0);
                [solid, light, flat, round].iter().zip(&mut sum).for_each(|(v, s)| *s += v / (fine * fine) as f32);
            }
            data.push(sum);
        }
    }
    Drawing { side, full, data }
}

impl Drawing {
    pub fn picture(&self, part: Part) -> Pixels {
        // The tones of the Start sign and its line.
        const LIGHT: f32 = 0xf3 as f32;
        const DARK: f32 = 0x12 as f32;
        let of = |[solid, light, flat, line]: &[f32; 4]| {
            // How bright it is, with its alpha multiplied in, and that alpha.
            let (tone, alpha) = match part {
                Part::Fill => (255.0 * solid, *solid),
                Part::Relief => (255.0 * light.max(0.0), light.abs()),
                // Not under the bin itself, or it would be seen through one that is pale.
                Part::DarkLine | Part::LightLine => {
                    let line = if *solid > 0.995 { 0.0 } else { *line };
                    ((if part == Part::LightLine { LIGHT } else { 16.0 }) * line, line)
                }
                Part::Light | Part::Dark => {
                    let (ink, other) = if part == Part::Light { (LIGHT, 16.0) } else { (DARK, 245.0) };
                    let line = line * (1.0 - flat);
                    (ink * flat + other * line, flat + line)
                }
            };
            let [tone, alpha] = [tone, alpha * 255.0].map(|v| v.round().clamp(0.0, 255.0) as u8);
            let tone = tone.min(alpha);
            [tone, tone, tone, alpha]
        };
        Pixels { width: self.side, height: self.side, data: self.data.iter().flat_map(of).collect() }
    }
}

#[cfg(test)]
mod tests {
    use super::super::ink::light_on;
    use super::super::scene::{TURN_FROM, WINDOWS};
    use super::*;
    use crate::colour::contrast;

    fn at(p: &Pixels, x: f32, y: f32) -> [u8; 4] {
        let on = |v: f32| (v * p.width as f32) as u32;
        p.data[((on(y) * p.width + on(x)) * 4) as usize..][..4].try_into().unwrap()
    }

    #[test]
    fn every_part_has_its_own_name() {
        for (n, (part, _)) in PARTS.iter().enumerate() {
            assert_eq!(*part as usize, n);
            for full in [false, true] {
                assert_eq!(part_of(name(*part, full)), Some((*part, full)));
            }
        }
        assert_eq!((part_of("bin:full"), part_of("mark:start"), part_of("app:a")), (None, None, None));
    }

    #[test]
    fn it_is_a_can_with_nothing_behind_it() {
        for side in [16, 24, 32, 33, 48, 51, 96, 256] {
            for full in [false, true] {
                let p = draw(side, full).picture(Part::Fill);
                assert_eq!((p.width, p.height), (side, side));
                // The corners are clear, and so is the room beside its foot.
                for (x, y) in [(0.02, 0.02), (0.98, 0.02), (0.02, 0.98), (0.98, 0.98), (0.1, 0.9), (0.9, 0.9)] {
                    assert_eq!(at(&p, x, y)[3], 0, "{side} {full} {x} {y}");
                }
                // The body is solid, and narrower at its foot than at its rim.
                assert_eq!(at(&p, 0.5, 0.6)[3], 255);
                let wide = |y: f32| (0..side).filter(|x| at(&p, (*x as f32 + 0.5) / side as f32, y)[3] > 127).count();
                assert!(wide(0.86) < wide(0.44) && wide(0.86) * 2 > side as usize / 2, "{side}: {} under {}", wide(0.86), wide(0.44));
                assert!(p.data.chunks_exact(4).all(|c| c[0] == c[3] && c[1] == c[3] && c[2] == c[3]));
            }
        }
    }

    #[test]
    fn it_is_the_same_on_both_sides_when_its_lid_is_on() {
        for side in [16, 24, 25, 32, 33, 40, 48, 96] {
            let p = draw(side, false).picture(Part::Fill);
            for y in 0..side {
                for x in 0..side / 2 {
                    let of = |x: u32| p.data[((y * side + x) * 4 + 3) as usize];
                    assert!(of(x).abs_diff(of(side - 1 - x)) < 3, "{side}: {x} {y}");
                }
            }
        }
    }

    #[test]
    fn full_and_empty_differ_above_the_rim_and_only_there() {
        for side in [16, 24, 32, 48, 96, 256] {
            let (empty, full) = (draw(side, false), draw(side, true));
            for part in [Part::Fill, Part::Relief, Part::Light] {
                let (a, b) = (empty.picture(part), full.picture(part));
                let rows = |p: &Pixels, from: f32, to: f32| p.data[(from * side as f32).ceil() as usize * side as usize * 4..(to * side as f32) as usize * side as usize * 4].to_vec();
                assert_eq!(rows(&a, 0.52, 1.0), rows(&b, 0.52, 1.0), "{side} {part:?}");
            }
            let (a, b) = (empty.picture(Part::Light), full.picture(Part::Light));
            let off = a.data.chunks_exact(4).zip(b.data.chunks_exact(4)).filter(|(a, b)| a[0].abs_diff(b[0]) > 60).count();
            assert!(off * 100 > (side * side * 5) as usize, "{side}: {off}");
        }
        // The paper is much lighter than the bin.
        let relief = draw(96, true).picture(Part::Relief);
        assert!(at(&relief, 0.6, 0.3)[0] > 200);
    }

    #[test]
    fn ribs_are_left_out_where_they_would_smudge() {
        let ribs = |side: u32| {
            let p = draw(side, false).picture(Part::Relief);
            // Black and more than a little: along a line through the middle of the body.
            let dark: Vec<bool> = (0..side).map(|x| { let c = at(&p, (x as f32 + 0.5) / side as f32, 0.66); c[0] == 0 && c[3] > 60 }).collect();
            dark.windows(2).filter(|w| !w[0] && w[1]).count()
        };
        assert_eq!([16, 24, 32, 48, 96, 256].map(ribs), [0, 2, 3, 3, 3, 3]);
        // In one colour they are cut out, with the line's tone in them.
        let flat = draw(96, false).picture(Part::Light);
        assert!(at(&flat, 0.5, 0.65)[0] < 40 && at(&flat, 0.43, 0.65) == [0xf3, 0xf3, 0xf3, 255]);
    }

    /// The colour of the bin at a point before any light and shade, as `Painter::tile` has it.
    fn colour(u: f32, v: f32) -> [f32; 3] {
        let along = |t: f32| ((t - TURN_FROM) / (1.0 - 2.0 * TURN_FROM)).clamp(0.0, 1.0);
        let (one, two) = (along((u + v) / 2.0), along((1.0 - u + v) / 2.0));
        let (c, a) = if two < 0.5 { (WINDOWS[1], 1.0 - two * 2.0) } else { (WINDOWS[3], two * 2.0 - 1.0) };
        [0, 1, 2].map(|n| (WINDOWS[0][n] as f32 * (1.0 - one) + WINDOWS[2][n] as f32 * one) * (1.0 - a) + c[n] as f32 * a)
    }

    /// The bin over a background, all its parts together.
    fn over(drawing: &Drawing, back: impl Fn(u32, u32) -> [u8; 3]) -> Vec<[u8; 3]> {
        let line = if light_on(&WINDOWS) { Part::LightLine } else { Part::DarkLine };
        let [line, fill, relief] = [line, Part::Fill, Part::Relief].map(|p| drawing.picture(p));
        let side = drawing.side;
        (0..side * side)
            .map(|i| {
                let (x, y) = (i % side, i / side);
                let of = |p: &Pixels| { let c = &p.data[i as usize * 4..][..4]; (c[0] as f32, c[3] as f32 / 255.0) };
                let hue = colour((x as f32 + 0.5) / side as f32, (y as f32 + 0.5) / side as f32);
                let ((l, la), (_, fa), (r, ra)) = (of(&line), of(&fill), of(&relief));
                let below = back(x, y);
                [0, 1, 2].map(|n| {
                    let v = l + below[n] as f32 * (1.0 - la);
                    let v = hue[n] * fa + v * (1.0 - fa);
                    (r + v * (1.0 - ra)).round() as u8
                })
            })
            .collect()
    }

    #[test]
    fn it_is_seen_on_dark_and_on_light() {
        for side in [32, 48, 96] {
            for full in [false, true] {
                let drawing = draw(side, full);
                for back in [[0u8; 3], [0x20, 0x22, 0x26], [0xf0, 0xf1, 0xf3], [255; 3], [0xff, 0xb9, 0]] {
                    let px = over(&drawing, |_, _| back);
                    // In each row that the bin is in, its left edge or the line there stands out.
                    let rows = (side * 55 / 100)..(side * 90 / 100);
                    for y in rows {
                        let best = (0..side / 2).map(|x| contrast(px[(y * side + x) as usize], back)).fold(0.0, f32::max);
                        // On the very yellow that it has itself, the line alone has to do.
                        let enough = if back == WINDOWS[2] { 2.5 } else { 3.0 };
                        assert!(best > enough, "{side} {full} on {back:?}, row {y}: {best}");
                    }
                }
            }
        }
    }

    #[test]
    fn leaving_out_what_is_far_away_changes_nothing() {
        for side in [24, 51, 96] {
            for full in [false, true] {
                for step in steps(side, full) {
                    let (Lay(s, _) | Cut(s)) = step;
                    // Nothing of a shape is outside the box it says it is in.
                    for i in 0..side * side * 4 {
                        let (x, y) = (((i % (side * 2)) as f32 + 0.5) / side as f32 / 2.0, ((i / (side * 2)) as f32 + 0.5) / side as f32 / 2.0);
                        let inside = x > s.all[0] - 1e-4 && y > s.all[1] - 1e-4 && x < s.all[2] + 1e-4 && y < s.all[3] + 1e-4;
                        assert!(inside || (s.away)(x, y) > 0.0, "{side} {full}: {x} {y} {:?}", s.all);
                    }
                }
            }
        }
    }

    /// How long one takes, which has to be a small part of a frame. For a release build.
    #[test]
    #[ignore]
    fn says_how_long_it_takes() {
        for side in [32, 48, 64, 80, 96, 160, 256] {
            let time = |full| (0..9).map(|_| { let t = std::time::Instant::now(); std::hint::black_box(draw(side, full)); t.elapsed() }).min().unwrap();
            println!("BIN {side}: empty {:?}, full {:?}", time(false), time(true));
        }
    }

    /// Draws a sheet of all sizes on dark, light and a landscape, the small ones larger as well,
    /// into the PNG file that `BIN_PICTURE` names.
    #[test]
    #[ignore]
    fn draws_a_sheet() {
        let to = std::env::var("BIN_PICTURE").unwrap();
        let (part, row) = (740u32, 290u32);
        let (wide, high) = (part * 3, row * 3);
        let land = |x: u32, y: u32| {
            let (x, y) = (x as f32, (y % row) as f32);
            let hill = |from: f32, a: f32, b: f32| from + (x * a).sin() * 32.0 + (x * b).sin() * 11.0;
            match y {
                y if y > hill(240.0, 0.017, 0.09) => [38, 62, 40],
                y if y > hill(170.0, 0.021, 0.053) => [92, 120, 96],
                y => [120 + (y * 0.35) as u8, 165 + (y * 0.13) as u8, 215 - (y * 0.13) as u8],
            }
        };
        let back = |x: u32, y: u32| match x / part {
            0 => [0x20, 0x22, 0x26],
            1 => [0xf0, 0xf1, 0xf3],
            _ => land(x, y),
        };
        let mut sheet: Vec<[u8; 4]> = (0..wide * high).map(|i| { let [r, g, b] = back(i % wide, i / wide); [r, g, b, 255] }).collect();
        for column in 0..3 {
            for full in [false, true] {
                let mut lay = |side: u32, left: u32, top: u32, k: u32| {
                    let (left, top) = (left + column * part, top + full as u32 * row);
                    let px = over(&draw(side, full), |x, y| back(left + x * k, top + y * k));
                    for y in 0..side * k {
                        for x in 0..side * k {
                            let [r, g, b] = px[(y / k * side + x / k) as usize];
                            sheet[((top + y) * wide + left + x) as usize] = [r, g, b, 255];
                        }
                    }
                };
                lay(256, 10, 16, 1);
                let (mut small, mut large) = (285, 285);
                for side in [96, 48, 32, 24, 16] {
                    lay(side, small, 16, 1);
                    small += side + 16;
                }
                for side in [48, 32, 24, 16] {
                    lay(side, large, 130, 3);
                    large += side * 3 + 14;
                }
                // The sign alone, light on dark and dark on light.
                for (n, side) in [96u32, 48, 32, 24, 16].into_iter().enumerate() {
                    let p = draw(side, full).picture(if column == 1 { Part::Dark } else { Part::Light });
                    let (left, top) = (column * part + 20 + full as u32 * 360 + [0, 110, 170, 215, 250][n], row * 2 + 30);
                    for y in 0..side {
                        for x in 0..side {
                            let c = &p.data[((y * side + x) * 4) as usize..][..4];
                            let to = &mut sheet[((top + y) * wide + left + x) as usize];
                            (0..3).for_each(|n| to[n] = (c[n] as f32 + to[n] as f32 * (1.0 - c[3] as f32 / 255.0)).round() as u8);
                        }
                    }
                }
            }
        }
        std::fs::write(to, crate::debug_link::png(wide, high, &sheet.concat())).unwrap();
    }
}