//! Text that can be read on whatever is behind it. What lies under a line of text is measured,
//! picture included, as it is cut and scaled on the dock. Black or white is taken, whichever is
//! better there, and where neither is enough the text gets a soft shade of its own.

use super::layout::RectF;
use super::pixels::Pixels;
use super::scene::Plate;
use crate::colour::{contrast, Colour};

/// The contrast that text needs (WCAG AA).
pub const ENOUGH: f32 = 4.5;
/// How solid the shade is. Even on pure white a shade of 0.6 brings white text over `ENOUGH`.
pub const SHADE: f32 = 0.62;

/// One background, with where it lies.
pub struct Layer<'a> {
    pub plate: &'a Plate,
    pub rect: RectF,
    /// Its picture, once that is there.
    pub picture: Option<&'a Pixels>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ink {
    pub colour: [u8; 3],
    /// The text needs a shade behind it, of the other colour.
    pub shade: bool,
}

/// Over nothing at all white is the better guess: most desktops are dark.
pub const PLAIN: Ink = Ink { colour: [255; 3], shade: false };

/// The colour of a picture at a point, as the compositor lays it into `rect`: it fills that and
/// what is too much hangs over on both sides alike. As it is kept, with its alpha multiplied in.
fn picture_at(p: &Pixels, rect: RectF, x: f32, y: f32) -> Option<[u8; 4]> {
    let (w, h) = (p.width as f32, p.height as f32);
    let by = ((rect.2 - rect.0) / w).max((rect.3 - rect.1) / h);
    if by.is_nan() || by <= 0.0 {
        return None;
    }
    let at = |v: f32, middle: f32, len: f32| (((v - middle) / by + len / 2.0).max(0.0) as u32).min(len as u32 - 1);
    let (px, py) = (at(x, (rect.0 + rect.2) / 2.0, w), at(y, (rect.1 + rect.3) / 2.0, h));
    let i = ((py * p.width + px) * 4) as usize;
    p.data.get(i..i + 4).map(|c| [c[0], c[1], c[2], c[3]])
}

/// What one sees at a point with `behind` below everything.
fn seen(layers: &[Layer], x: f32, y: f32, behind: [u8; 3]) -> [u8; 3] {
    layers.iter().filter(|l| x >= l.rect.0 && x < l.rect.2 && y >= l.rect.1 && y < l.rect.3).fold(behind, |under, l| {
        let size = ((l.rect.2 - l.rect.0).round() as i32, (l.rect.3 - l.rect.1).round() as i32);
        let back: Colour = l.plate.back.at((x - l.rect.0) as i32, (y - l.rect.1) as i32, size);
        let under = back.over(under);
        match l.picture.and_then(|p| picture_at(p, l.rect, x, y)) {
            // Blue first, and multiplied already.
            Some([b, g, r, a]) => std::array::from_fn(|i| ([r, g, b][i] as u32 + under[i] as u32 * (255 - a as u32) / 255).min(255) as u8),
            None => under,
        }
    })
}

/// The ink for text in `area`, over these backgrounds from the bottom up. What is behind the dock
/// is not known, so both black and white are reckoned with.
pub fn over(layers: &[Layer], area: RectF) -> Ink {
    if layers.is_empty() {
        return PLAIN;
    }
    // One look is enough at what is the same everywhere.
    let same = layers.iter().all(|l| l.picture.is_none() && matches!(l.plate.back, crate::colour::Fill::Plain(_)));
    let (across, down) = if same { (1, 1) } else { (24, 8) };
    let (w, h) = (area.2 - area.0, area.3 - area.1);
    let point = |n: usize, of: usize, from: f32, len: f32| from + (n as f32 + 0.5) / of as f32 * len;
    let points = (0..down).flat_map(|y| (0..across).map(move |x| (x, y)));
    let backs: Vec<[u8; 3]> = points.flat_map(|(x, y)| [[0; 3], [255; 3]].map(|b| seen(layers, point(x, across, area.0, w), point(y, down, area.1, h), b))).collect();
    // A few specks may be worse: a letter is read by the rest of it.
    let mostly = |ink: [u8; 3]| {
        let mut all: Vec<f32> = backs.iter().map(|b| contrast(ink, *b)).collect();
        all.sort_by(f32::total_cmp);
        all[all.len() / 20]
    };
    let (white, black) = (mostly([255; 3]), mostly([0; 3]));
    let colour = if white >= black { [255; 3] } else { [0; 3] };
    // A plain background is the user's own choice of colour. A picture is not all one colour.
    Ink { colour, shade: white.max(black) < ENOUGH && layers.iter().any(|l| l.picture.is_some()) }
}

/// Whether a light sign stands out more than a dark one from every one of these colours: the
/// worst of them decides.
pub fn light_on(backs: &[[u8; 3]]) -> bool {
    let worst = |ink: [u8; 3]| backs.iter().map(|b| contrast(ink, *b)).fold(f32::MAX, f32::min);
    worst([255; 3]) >= worst([0; 3])
}

/// A soft patch the size of a drawing, solid under the text in its middle and gone at the sides.
pub fn shade(width: u32, height: u32, text: (f32, f32), soft: f32, ink: [u8; 3]) -> Pixels {
    let light = if ink[0] > 127 { 0.0 } else { 255.0 };
    let past = |v: u32, whole: u32, inner: f32| ((v as f32 + 0.5 - whole as f32 / 2.0).abs() - inner / 2.0).max(0.0);
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let away = past(x, width, text.0).hypot(past(y, height, text.1));
            let rest = (1.0 - away / soft.max(0.5)).clamp(0.0, 1.0);
            let alpha = SHADE * rest * rest * (3.0 - 2.0 * rest);
            let v = (light * alpha).round() as u8;
            data.extend([v, v, v, (255.0 * alpha).round() as u8]);
        }
    }
    Pixels { width, height, data }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colour::Fill;

    fn plate(c: [u8; 4]) -> Plate {
        Plate::plain(Fill::Plain(Colour(c)), 0.0)
    }

    /// The left half in one colour and the right half in another.
    fn halves(a: [u8; 4], b: [u8; 4]) -> Pixels {
        Pixels { width: 100, height: 10, data: (0..1000).flat_map(|i| if i % 100 < 50 { a } else { b }).collect() }
    }

    const WHITE: [u8; 4] = [255; 4];
    const BLACK: [u8; 4] = [0, 0, 0, 255];

    #[test]
    fn the_part_under_the_text_counts() {
        let (p, back) = (halves(WHITE, BLACK), plate([40, 40, 40, 255]));
        let layers = [Layer { plate: &back, rect: (0.0, 0.0, 1000.0, 100.0), picture: Some(&p) }];
        assert_eq!(over(&layers, (50.0, 20.0, 300.0, 80.0)), Ink { colour: [0; 3], shade: false });
        assert_eq!(over(&layers, (700.0, 20.0, 950.0, 80.0)), Ink { colour: [255; 3], shade: false });
        // Half on each: neither colour can be read on all of it.
        assert!(over(&layers, (400.0, 20.0, 600.0, 80.0)).shade);
    }

    #[test]
    fn a_picture_is_cut_as_the_compositor_does_it() {
        // Drawn ten times as high as wide, only the middle of its width is seen.
        let mut p = halves(WHITE, WHITE);
        p.data.chunks_exact_mut(4).enumerate().filter(|(i, _)| (40..60).contains(&(i % 100))).for_each(|(_, c)| c.copy_from_slice(&BLACK));
        let back = plate([255; 4]);
        let layers = [Layer { plate: &back, rect: (0.0, 0.0, 10.0, 100.0), picture: Some(&p) }];
        assert_eq!(over(&layers, (0.0, 0.0, 10.0, 100.0)).colour, [255; 3]);
    }

    #[test]
    fn without_a_picture_it_is_as_before() {
        assert_eq!(over(&[], (0.0, 0.0, 10.0, 10.0)), PLAIN);
        for c in [[250, 250, 250, 255], [20, 20, 20, 255], [0x1a, 0x1b, 0x1e, 0x8c]] {
            let back = plate(c);
            let ink = over(&[Layer { plate: &back, rect: (0.0, 0.0, 50.0, 50.0), picture: None }], (10.0, 10.0, 40.0, 40.0));
            assert_eq!(ink, Ink { colour: Fill::Plain(Colour(c)).ink().0, shade: false });
        }
    }

    #[test]
    fn what_is_on_top_counts_and_a_clear_picture_lets_through() {
        let (white, black) = (plate([255; 4]), plate([0, 0, 0, 255]));
        let clear = halves([0; 4], [0; 4]);
        let at = (0.0, 0.0, 50.0, 50.0);
        let layers = [Layer { plate: &white, rect: at, picture: None }, Layer { plate: &black, rect: at, picture: Some(&clear) }];
        assert_eq!(over(&layers, at), Ink { colour: [255; 3], shade: false });
    }

    #[test]
    fn a_sign_takes_the_tone_that_stands_out_from_all_that_is_behind_it() {
        assert!(light_on(&[[0x10, 0x20, 0x60]]) && !light_on(&[[0xff, 0xe0, 0x80]]));
        // One pale colour among dark ones is enough for a dark sign: white would be lost on it.
        assert!(light_on(&[[0, 0, 0x80], [0x30, 0, 0]]) && !light_on(&[[0, 0, 0x80], [0xff, 0xf0, 0xa0]]));
        // Windows' four colours: white is weak on the yellow and the green.
        assert!(!light_on(&super::super::scene::WINDOWS));
        assert!(light_on(&[]), "over nothing at all, as text");
    }

    #[test]
    fn the_shade_makes_any_picture_readable_and_ends_softly() {
        for (ink, worst) in [([255u8; 3], 255.0f32), ([0; 3], 0.0)] {
            let p = shade(80, 40, (40.0, 16.0), 12.0, ink);
            let at = |x: u32, y: u32| p.data[((y * 80 + x) * 4) as usize..][..4].to_vec();
            for (x, y) in [(40, 20), (21, 13), (58, 27)] {
                let c = at(x, y);
                let seen = (c[0] as f32 + worst * (255.0 - c[3] as f32) / 255.0).round() as u8;
                assert!(contrast(ink, [seen; 3]) >= ENOUGH, "{ink:?} at {x},{y}: {seen}");
            }
            assert_eq!(at(0, 0)[3], 0);
            assert!((1..150).contains(&at(66, 20)[3]));
        }
    }
}