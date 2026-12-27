//! What the colour picker answers with: one colour, or a gradient. Kept as the page writes it,
//! "#rrggbb", "#rrggbbaa", or { angle, stops: [{ at, colour }] }, so files stay readable.
//!
//! For whoever draws with it: `Fill::at` gives the colour at a place, `Fill::shows` whether
//! there is anything to draw at all, and `Fill::ink` text that can be read on it.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

/// Red, green, blue and how solid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colour(pub [u8; 4]);

impl Colour {
    pub const fn rgb(c: [u8; 3]) -> Colour {
        Colour([c[0], c[1], c[2], 255])
    }

    /// "#rrggbb" or "#rrggbbaa" and nothing else.
    pub fn read(text: &str) -> Option<Colour> {
        let digits = text.strip_prefix('#').filter(|d| matches!(d.len(), 6 | 8) && d.bytes().all(|b| b.is_ascii_hexdigit()))?;
        let part = |n: usize| digits.get(n * 2..n * 2 + 2).map_or(Some(255), |d| u8::from_str_radix(d, 16).ok());
        Some(Colour([part(0)?, part(1)?, part(2)?, part(3)?]))
    }

    pub fn write(self) -> String {
        let [r, g, b, a] = self.0;
        if a == 255 {
            format!("#{r:02x}{g:02x}{b:02x}")
        } else {
            format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
        }
    }

    pub fn parts(self) -> [u8; 3] {
        [self.0[0], self.0[1], self.0[2]]
    }

    /// `part` of the way to `to`.
    fn towards(self, to: Colour, part: f32) -> Colour {
        Colour(std::array::from_fn(|i| (self.0[i] as f32 + (to.0[i] as f32 - self.0[i] as f32) * part).round() as u8))
    }

    /// This over a solid colour.
    pub fn over(self, behind: [u8; 3]) -> [u8; 3] {
        let solid = self.0[3] as f32 / 255.0;
        std::array::from_fn(|i| (self.0[i] as f32 * solid + behind[i] as f32 * (1.0 - solid)).round() as u8)
    }
}

pub fn contrast(a: [u8; 3], b: [u8; 3]) -> f32 {
    let light = |c: [u8; 3]| {
        let [r, g, b] = c.map(|v| {
            let v = v as f32 / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    /// Percent of the way.
    pub at: u8,
    pub colour: Colour,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Fill {
    Plain(Colour),
    /// The angle is as in CSS: 0 goes up, 90 to the right. At least two stops, in order.
    Gradient { angle: u16, stops: Vec<Stop> },
}

pub const MOST_STOPS: usize = 8;

impl Fill {
    pub fn read(v: &Value) -> Option<Fill> {
        if let Some(text) = v.as_str() {
            return Colour::read(text).map(Fill::Plain);
        }
        let list = v.get("stops")?.as_array().filter(|l| (2..=MOST_STOPS).contains(&l.len()))?;
        let number = |v: Option<&Value>, most: f64| v.and_then(Value::as_f64).filter(|n| (0.0..=most).contains(n)).map(|n| n.round());
        let mut stops = list.iter().map(|s| Some(Stop { at: number(s.get("at"), 100.0)? as u8, colour: Colour::read(s.get("colour")?.as_str()?)? })).collect::<Option<Vec<_>>>()?;
        stops.sort_by_key(|s| s.at);
        Some(Fill::Gradient { angle: number(v.get("angle"), 360.0)? as u16 % 360, stops })
    }

    pub fn write(&self) -> Value {
        match self {
            Fill::Plain(c) => Value::String(c.write()),
            Fill::Gradient { angle, stops } => serde_json::json!({
                "angle": angle,
                "stops": stops.iter().map(|s| serde_json::json!({ "at": s.at, "colour": s.colour.write() })).collect::<Vec<_>>(),
            }),
        }
    }

    fn along(&self, part: f32) -> Colour {
        let stops = match self {
            Fill::Plain(c) => return *c,
            Fill::Gradient { stops, .. } => stops,
        };
        let at = part.clamp(0.0, 1.0) * 100.0;
        let next = stops.iter().position(|s| s.at as f32 >= at);
        match next {
            None => stops.last().map_or(Colour([0; 4]), |s| s.colour),
            Some(0) => stops[0].colour,
            Some(n) => {
                let (a, b) = (stops[n - 1], stops[n]);
                a.colour.towards(b.colour, (at - a.at as f32) / (b.at as f32 - a.at as f32).max(0.001))
            }
        }
    }

    /// The colour in the middle of pixel (x, y) of a piece of this size, as CSS draws it.
    #[allow(dead_code)]
    pub fn at(&self, x: i32, y: i32, size: (i32, i32)) -> Colour {
        let Fill::Gradient { angle, .. } = self else { return self.along(0.0) };
        let (sin, cos) = (*angle as f32).to_radians().sin_cos();
        let (w, h) = (size.0.max(1) as f32, size.1.max(1) as f32);
        let long = (w * sin).abs() + (h * cos).abs();
        let far = (x as f32 + 0.5 - w / 2.0) * sin - (y as f32 + 0.5 - h / 2.0) * cos;
        self.along(far / long + 0.5)
    }

    /// False when it is quite clear. A border of nothing is no border.
    #[allow(dead_code)]
    pub fn shows(&self) -> bool {
        match self {
            Fill::Plain(c) => c.0[3] > 0,
            Fill::Gradient { stops, .. } => stops.iter().any(|s| s.colour.0[3] > 0),
        }
    }

    /// White or black, whichever can be read better on all of it, whatever is behind, and the
    /// contrast at the worst place. Text needs 4.5.
    #[allow(dead_code)]
    pub fn ink(&self) -> ([u8; 3], f32) {
        let steps = if matches!(self, Fill::Plain(_)) { 0 } else { 32 };
        let backs: Vec<[u8; 3]> = (0..=steps).map(|n| self.along(n as f32 / steps.max(1) as f32)).flat_map(|c| [c.over([0; 3]), c.over([255; 3])]).collect();
        let worst = |ink: [u8; 3]| backs.iter().map(|b| contrast(ink, *b)).fold(f32::MAX, f32::min);
        let (white, black) = (worst([255; 3]), worst([0; 3]));
        if white >= black { ([255; 3], white) } else { ([0; 3], black) }
    }
}

impl Serialize for Fill {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.write().serialize(s)
    }
}

impl<'de> Deserialize<'de> for Fill {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Fill, D::Error> {
        Fill::read(&Value::deserialize(d)?).ok_or_else(|| serde::de::Error::custom("that is not a colour"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn two(angle: u16) -> Fill {
        Fill::read(&json!({ "angle": angle, "stops": [{ "at": 100, "colour": "#ffffff" }, { "at": 0, "colour": "#000000" }] })).unwrap()
    }

    #[test]
    fn reads_what_it_writes_and_nothing_else() {
        for v in [json!("#12abef"), json!("#12abef80"), json!("#00000000"), two(45).write()] {
            assert_eq!(Fill::read(&v).unwrap().write(), v);
            assert_eq!(serde_json::from_value::<Fill>(v.clone()).unwrap(), Fill::read(&v).unwrap());
        }
        assert_eq!(Colour::read("#12ABEFff").unwrap().write(), "#12abef");
        let stop = json!({ "at": 0, "colour": "#000000" });
        for bad in [json!(null), json!("red"), json!("#123"), json!("#12345g"), json!("#+12345"), json!("#ééé"), json!({}), json!({ "angle": 0, "stops": [stop] }), json!({ "angle": 0, "stops": vec![&stop; 9] }), json!({ "angle": -1, "stops": [stop, stop] }), json!({ "angle": 0, "stops": [stop, { "at": 101, "colour": "#000000" }] })] {
            assert_eq!(Fill::read(&bad), None, "{bad}");
        }
    }

    #[test]
    fn a_gradient_runs_the_way_css_does() {
        let at = |f: &Fill, x, y| f.at(x, y, (100, 100)).0[0];
        let right = two(90);
        assert!(at(&right, 0, 50) < 3 && at(&right, 99, 50) > 252 && (at(&right, 50, 0) as i32 - 128).abs() < 3);
        let up = two(0);
        assert!(at(&up, 50, 99) < 3 && at(&up, 50, 0) > 252);
        // From corner to corner.
        let slant = two(135);
        assert!(at(&slant, 0, 0) < 3 && at(&slant, 99, 99) > 252);
        // Two stops at one place make a hard edge, and nothing divides by zero.
        let hard = Fill::read(&json!({ "angle": 90, "stops": [{ "at": 50, "colour": "#000000" }, { "at": 50, "colour": "#ffffff" }] })).unwrap();
        assert_eq!((at(&hard, 10, 0), at(&hard, 90, 0)), (0, 255));
        assert_eq!(hard.at(0, 0, (0, 0)).0[3], 255);
    }

    #[test]
    fn clear_means_nothing_to_draw() {
        let plain = |t: &str| Fill::Plain(Colour::read(t).unwrap());
        assert!(!plain("#ff00ff00").shows() && plain("#ff00ff01").shows());
        assert!(two(0).shows());
    }

    #[test]
    fn text_on_any_solid_colour_can_be_read() {
        for r in (0..=255).step_by(17) {
            for g in (0..=255).step_by(17) {
                for b in (0..=255).step_by(17) {
                    let (_, c) = Fill::Plain(Colour([r as u8, g as u8, b as u8, 255])).ink();
                    assert!(c >= 4.5, "{r} {g} {b}: {c}");
                }
            }
        }
        // From black to white there is none, and that is said.
        assert!(two(0).ink().1 < 4.5);
        assert!(Fill::Plain(Colour([255, 255, 255, 0])).ink().1 < 4.5);
    }
}