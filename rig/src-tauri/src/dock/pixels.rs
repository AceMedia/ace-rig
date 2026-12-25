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

const LARGEST: u32 = 1024;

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
        let i = tauri::image::Image::from_bytes(png).ok()?;
        Pixels::from_rgba(i.width(), i.height(), i.rgba())
    }

    /// A picture from Windows. Old icons come without any alpha at all, which would make them
    /// invisible: they are solid.
    pub fn from_windows(width: u32, height: u32, mut data: Vec<u8>) -> Option<Pixels> {
        if width == 0 || height == 0 || width > LARGEST || height > LARGEST || data.len() != (width * height * 4) as usize {
            return None;
        }
        if data.chunks_exact(4).all(|p| p[3] == 0) {
            if data.iter().all(|v| *v == 0) {
                return None;
            }
            data.chunks_exact_mut(4).for_each(|p| p[3] = 255);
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
}
