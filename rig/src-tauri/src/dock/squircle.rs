//! The outline of a squircle: a rectangle whose corners ease into its sides, as on Apple devices.
//! A round corner turns all at once where the side ends. This one begins to turn earlier and
//! gently, so no place is seen where the side stops and the corner starts.

pub type Point = (f32, f32);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Line(Point),
    /// A cubic curve: its two control points and where it ends.
    Curve(Point, Point, Point),
}

/// A closed shape, drawn clockwise from `start`.
#[derive(Clone, Debug, PartialEq)]
pub struct Outline {
    pub start: Point,
    pub steps: Vec<Step>,
}

/// How far from the corner the turn begins along each side, in parts of the radius.
pub const REACH: f32 = 1.528_665;

/// One corner as three curves, in parts of the radius: how far back from the corner along the
/// side it comes in on, and how far on along the side it leaves by. These are the numbers of the
/// rounded rectangles of iOS 7 and later.
const CORNER: [[(f32, f32); 3]; 3] = [
    [(1.088_493, 0.0), (0.868_407, 0.0), (0.631_494, 0.074_911)],
    [(0.372_824, 0.169_060), (0.169_060, 0.372_824), (0.074_911, 0.631_494)],
    [(0.0, 0.868_407), (0.0, 1.088_493), (0.0, REACH)],
];

/// The radius that is drawn: on a short side it is smaller, so that two corners just meet.
pub fn fitted(width: f32, height: f32, radius: f32) -> f32 {
    radius.min(width.min(height) / 2.0 / REACH).max(0.0)
}

/// The outline of a shape of this size with its top left corner at 0, 0.
pub fn outline(width: f32, height: f32, radius: f32) -> Outline {
    let r = fitted(width, height, radius);
    // Each corner, the way the side runs that comes in to it and the way of the one that leaves.
    let corners = [((width, 0.0), (1.0, 0.0), (0.0, 1.0)), ((width, height), (0.0, 1.0), (-1.0, 0.0)), ((0.0, height), (-1.0, 0.0), (0.0, -1.0)), ((0.0, 0.0), (0.0, -1.0), (1.0, 0.0))];
    let mut steps = Vec::with_capacity(16);
    for (at, come, leave) in corners {
        let point = |(back, on): (f32, f32)| (at.0 - come.0 * back * r + leave.0 * on * r, at.1 - come.1 * back * r + leave.1 * on * r);
        steps.push(Step::Line(point((REACH, 0.0))));
        steps.extend(CORNER.iter().map(|c| Step::Curve(point(c[0]), point(c[1]), point(c[2]))));
    }
    Outline { start: (REACH * r, 0.0), steps }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Points all along the outline, many on each curve.
    fn points(o: &Outline) -> Vec<Point> {
        let mut all = vec![o.start];
        for s in &o.steps {
            let from = *all.last().unwrap();
            match *s {
                Step::Line(to) => all.push(to),
                Step::Curve(a, b, to) => all.extend((1..=64).map(|n| {
                    let t = n as f32 / 64.0;
                    let u = 1.0 - t;
                    let mix = |p: f32, a: f32, b: f32, q: f32| u * u * u * p + 3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t * q;
                    (mix(from.0, a.0, b.0, to.0), mix(from.1, a.1, b.1, to.1))
                })),
            }
        }
        all
    }

    #[test]
    fn the_outline_stays_inside_and_touches_the_middle_of_each_side() {
        for (w, h, r) in [(300.0, 68.0, 20.0), (68.0, 300.0, 20.0), (200.0, 200.0, 60.0), (40.0, 30.0, 100.0), (120.0, 52.0, 0.0)] {
            let o = outline(w, h, r);
            let all = points(&o);
            assert!(all.iter().all(|p| p.0 >= -0.001 && p.1 >= -0.001 && p.0 <= w + 0.001 && p.1 <= h + 0.001), "{w} {h} {r}");
            assert_eq!(all.first(), all.last(), "closed");
            // Each side is still straight, or the corners just meet, at its middle.
            for mid in [(w / 2.0, 0.0), (w, h / 2.0), (w / 2.0, h), (0.0, h / 2.0)] {
                let on = all.windows(2).any(|p| {
                    let (a, b) = (p[0], p[1]);
                    let cross = (b.0 - a.0) * (mid.1 - a.1) - (b.1 - a.1) * (mid.0 - a.0);
                    cross.abs() < 0.01 && mid.0 >= a.0.min(b.0) - 0.01 && mid.0 <= a.0.max(b.0) + 0.01 && mid.1 >= a.1.min(b.1) - 0.01 && mid.1 <= a.1.max(b.1) + 0.01
                });
                assert!(on, "{w} {h} {r}: {mid:?}");
            }
        }
    }

    #[test]
    fn the_outline_is_the_same_on_every_side() {
        let (w, h) = (240.0, 90.0);
        let all = points(&outline(w, h, 24.0));
        let has = |p: Point| all.iter().any(|q| (q.0 - p.0).abs() < 0.01 && (q.1 - p.1).abs() < 0.01);
        assert!(all.iter().all(|p| has((w - p.0, p.1)) && has((p.0, h - p.1))));
        // And along both sides of a corner.
        let square = points(&outline(100.0, 100.0, 24.0));
        assert!(square.iter().all(|p| square.iter().any(|q| (q.0 - p.1).abs() < 0.01 && (q.1 - p.0).abs() < 0.01)));
    }

    #[test]
    fn a_corner_turns_earlier_and_is_fuller_than_a_round_one() {
        let r = 40.0;
        let o = outline(400.0, 300.0, r);
        // The top side ends well before a round corner of this radius would begin.
        assert!((o.start.0 - REACH * r).abs() < 0.001 && o.start.0 > r * 1.5);
        assert_eq!(o.steps[0], Step::Line((400.0 - REACH * r, 0.0)));
        // Half way round the top left corner, where a round one is r * (1 - 1 / sqrt 2) from
        // both sides, this one is nearer to the corner of the rectangle.
        let all = points(&o);
        let mid = all.iter().filter(|p| p.0 < r && p.1 < r).min_by(|a, b| (a.0 - a.1).abs().total_cmp(&(b.0 - b.1).abs())).unwrap();
        let round = r * (1.0 - std::f32::consts::FRAC_1_SQRT_2);
        assert!((mid.0 - mid.1).abs() < 0.01 && mid.0 < round && mid.0 > round * 0.9, "{mid:?} {round}");
    }

    #[test]
    fn on_a_short_side_the_corners_are_smaller_and_meet() {
        assert_eq!(fitted(300.0, 68.0, 20.0), 20.0);
        let r = fitted(300.0, 40.0, 100.0);
        assert!((r * REACH - 20.0).abs() < 0.001);
        let o = outline(300.0, 40.0, 100.0);
        // The right side has no straight part left.
        assert!(matches!((o.steps[3], o.steps[4]), (Step::Curve(_, _, a), Step::Line(b)) if (a.1 - b.1).abs() < 0.001 && (a.1 - 20.0).abs() < 0.001));
        // Nothing at all is a plain rectangle.
        assert!(points(&outline(50.0, 20.0, 0.0)).iter().all(|p| [0.0, 50.0].contains(&p.0) && [0.0, 20.0].contains(&p.1)));
    }
}
